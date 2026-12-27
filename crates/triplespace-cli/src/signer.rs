//! The signing worker (01 §4.2; 0006 A74): every partition's head and sealed segments,
//! signed with the instance key as the log grows.
//!
//! - **Where it runs.** [`run_forever`] is a task of `triplespace-server`, on a connection
//!   of its own, wherever that process runs the workers. Several may run: they share the
//!   locks, and one that finds a head signed leaves it.
//! - **When it signs.** It looks every second for a partition that has something to sign
//!   ([`scatter_log_postgres::signer::due`]): a `logged` one that has grown by
//!   `integrity.checkpoint_records` records, or whose latest checkpoint is
//!   `integrity.checkpoint_interval` old, and a `hashed` one with a sealed segment. The end
//!   of a job wakes it at once for the partitions the job wrote
//!   ([`scatter_log_postgres::signer::ask`]); should that go unheard, the interval finds them.
//! - **Under the instance key.** Each partition is signed in a transaction that holds the
//!   key ([`hold_key`]; 01 §4.3): a process that outlived a rotation signs nothing, and a
//!   tenant is not erased while its log is being signed.
//! - **What it will not sign.** A log that does not extend its latest checkpoint: that
//!   partition is reported and left, and the others are signed.
//!
//! `triplespace checkpoint` ([`crate::log_bundle::checkpoint`]) signs the same way, at once
//! and whatever the cadence.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use ed25519_dalek::SigningKey;
use scatter_log_postgres::signer::{CHANNEL, Cadence, MANIFESTS_AT_ONCE, Signed, due, sign};
use tokio_postgres::Client;
use triplespace_api_ingest::instance_act::{check_key, hold_key};
use triplespace_projections::Farm;
use triplespace_rdf::bundle::{host_of, origin_of, partition_row};

use crate::common::listen;

/// How often the worker looks for a partition that has something to sign.
const LOOK: Duration = Duration::from_secs(1);

/// How long the worker leaves a partition it could not sign, and waits after a pass that
/// failed.
pub const RETRY: Duration = Duration::from_mins(1);

/// The setting N of 01 §4.2.
const RECORDS: &str = "integrity.checkpoint_records";
/// The setting T of 01 §4.2.
const INTERVAL: &str = "integrity.checkpoint_interval";

/// The cadence the instance sets (23 §3.3), or the registry's.
///
/// # Errors
///
/// The database's.
pub async fn cadence(client: &Client) -> Result<Cadence> {
    let (settings, _) = triplespace_accounts::settings::load(client, None).await?;
    let registered = Cadence::default();
    Ok(Cadence {
        records: settings
            .value(RECORDS)
            .and_then(|v| v.as_u64())
            .unwrap_or(registered.records),
        interval: settings
            .value(INTERVAL)
            .and_then(|v| v.as_str().map(str::to_string))
            .and_then(|s| triplespace_accounts::settings::value::duration_seconds(&s))
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
            .unwrap_or(registered.interval),
    })
}

/// Why a partition was not signed.
enum Unsigned {
    /// Nothing can be signed: the key is not the instance's, or the database failed.
    Any(anyhow::Error),
    /// This partition cannot be, by what is said of it.
    This(String),
}

impl<E: Into<anyhow::Error>> From<E> for Unsigned {
    fn from(e: E) -> Self {
        Self::Any(e.into())
    }
}

/// The instance key and the partitions it signs.
#[derive(Debug)]
pub struct Signer {
    key: SigningKey,
    farm_host: String,
    /// The partitions that could not be signed, and when each is tried again.
    left: BTreeMap<u64, Instant>,
}

impl Signer {
    /// A signer for the instance `farm`, with `key`.
    #[must_use]
    pub fn new(key: SigningKey, farm: &Farm) -> Self {
        Self {
            key,
            farm_host: host_of(&farm.base),
            left: BTreeMap::new(),
        }
    }

    /// One look: signs every partition that is due by the instance's cadence, and those of
    /// `asked` that have grown. Returns what was signed, and what is wrong with each
    /// partition that could not be, which is left for [`RETRY`].
    ///
    /// # Errors
    ///
    /// The key is not the instance's current one (`ts-instance-key-rotated`), or the
    /// database failed. What was signed before that stays signed.
    pub async fn pass(
        &mut self,
        client: &mut Client,
        asked: &BTreeSet<u64>,
    ) -> Result<(Signed, Vec<String>)> {
        let now = Instant::now();
        self.left.retain(|_, until| *until > now);
        let asked: Vec<u64> = asked.iter().copied().collect();
        let mut partitions = due(client, &cadence(client).await?, &asked).await?;
        partitions.retain(|p| !self.left.contains_key(p));
        let (signed, problems) = self.sign_all(client, &partitions).await?;
        self.left
            .extend(problems.iter().map(|(p, _)| (*p, now + RETRY)));
        Ok((signed, problems.into_iter().map(|(_, why)| why).collect()))
    }

    /// Signs what each of `partitions` has unsigned, whatever the cadence. Returns what was
    /// signed, and each partition that could not be with what is wrong with it.
    ///
    /// # Errors
    ///
    /// As [`Self::pass`].
    pub async fn sign_all(
        &self,
        client: &mut Client,
        partitions: &[u64],
    ) -> Result<(Signed, Vec<(u64, String)>)> {
        let mut signed = Signed::default();
        let mut problems = Vec::new();
        for &partition in partitions {
            loop {
                match self.sign_one(client, partition).await {
                    Ok(s) => {
                        signed += s;
                        if s.manifests < MANIFESTS_AT_ONCE {
                            break;
                        }
                    }
                    Err(Unsigned::This(why)) => {
                        problems.push((partition, why));
                        break;
                    }
                    Err(Unsigned::Any(e)) => return Err(e),
                }
            }
        }
        Ok((signed, problems))
    }

    /// Signs what `partition` has unsigned, in a transaction of its own.
    async fn sign_one(&self, client: &mut Client, partition: u64) -> Result<Signed, Unsigned> {
        let tx = client.transaction().await?;
        // First, as everything the instance key signs (01 §4.3): a rotation and an erasure
        // of a tenant take the same lock, so neither runs between here and the commit.
        hold_key(&tx, &self.key).await?;
        let Some(row) = partition_row(&tx, partition)
            .await
            .map_err(|e| anyhow!(e))?
        else {
            // Its tenant was erased since the partition was found due.
            return Ok(Signed::default());
        };
        let what = if row.tenant.is_empty() {
            format!("the instance's partition `{}`", row.name)
        } else {
            format!("partition `{}` of `{}`", row.name, row.tenant)
        };
        let signed = async {
            let origin = origin_of(&tx, &row, &self.farm_host).await?;
            sign(&tx, partition, &origin, &self.key)
                .await
                .map_err(|e| e.to_string())
        }
        .await;
        match signed {
            Ok(signed) => {
                tx.commit().await?;
                Ok(signed)
            }
            Err(why) => {
                // Fails where it was the connection that did, which no other partition's
                // signing would survive either.
                tx.rollback().await?;
                Err(Unsigned::This(format!("{what}: {why}")))
            }
        }
    }
}

/// Signs for as long as the process runs: looks every second, and at once when a job ends.
/// A connection that is lost is made again.
pub async fn run_forever(database: String, key: SigningKey, farm: Farm) {
    let mut signer = Signer::new(key, &farm);
    loop {
        if let Err(e) = run(&database, &mut signer).await {
            eprintln!("signer: {e:#}");
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// [`run_forever`] on one connection, until it fails.
async fn run(database: &str, signer: &mut Signer) -> Result<()> {
    let (mut client, mut heard) = listen(database, CHANNEL).await?;
    // Said at the start, not when something is first due.
    check_key(&client, &signer.key).await?;
    let mut asked = BTreeSet::new();
    loop {
        let (_, problems) = signer.pass(&mut client, &asked).await?;
        for problem in problems {
            eprintln!("signer: {problem}");
        }
        asked.clear();
        if let Ok(payload) = tokio::time::timeout(LOOK, heard.recv()).await {
            asked.extend(payload.context("the connection closed")?.parse::<u64>());
            while let Ok(more) = heard.try_recv() {
                asked.extend(more.parse::<u64>());
            }
        }
    }
}
