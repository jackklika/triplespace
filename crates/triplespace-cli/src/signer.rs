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
//! - **In one database** (0006 A75). The instance `config` names the database the log is
//!   signed in ([`RECORD`]), and [`Standing`] says whether this is it: a copy, which would
//!   sign a second history under the same origins, signs nothing until an operator says
//!   that the instance has moved there ([`take_over`]).
//! - **What it will not sign.** A log that does not extend its latest checkpoint: that
//!   partition is reported and left, and the others are signed.
//!
//! `triplespace checkpoint` ([`crate::log_bundle::checkpoint`]) signs the same way, at once
//! and whatever the cadence.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use ed25519_dalek::SigningKey;
use scatter_log::cbor::Value;
use scatter_log::header::CONFIG_PARTITION;
use scatter_log::registry::PAYLOAD_CONFIG;
use scatter_log_postgres::signer::{
    CHANNEL, Cadence, MANIFESTS_AT_ONCE, Place, Signed, due, place, sign,
};
use scatter_log_postgres::{PgClient, log};
use tokio_postgres::Client;
use triplespace_api_ingest::instance_act::{check_key, hold_key};
use triplespace_projections::Farm;
use triplespace_rdf::bundle::{host_of, origin_of, partition_row};

use crate::common::{draft_attested, listen, now};
use crate::tenant::{instance_founding, provision};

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

/// The key of the instance `config` record that names the database the log is signed in
/// (23 §2.2): written by `instance create`, and by [`take_over`] when the instance moves.
pub const RECORD: &str = "signer";

/// The content of a [`RECORD`] that names `place`. The system identifier is text, since
/// JSON has no number that holds it.
#[must_use]
pub fn record(place: &Place) -> serde_json::Value {
    serde_json::json!({
        "kind": RECORD,
        "system": place.system,
        "database": place.database,
        "timeline": place.timeline,
    })
}

/// Whether a database is the one the instance's log is signed in. Displayed, it says what
/// is wrong and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It is.
    Here,
    /// No record names one: the instance was created before 0006 A75.
    Unnamed,
    /// The record names another: this is a copy, or the server was recovered from a backup
    /// or failed over since.
    Elsewhere,
    /// This is a standby, where nothing can be written.
    Standby,
}

impl Standing {
    /// The standing of the database `client` is connected to, from the log.
    ///
    /// # Errors
    ///
    /// The database's, or a record that does not read.
    pub async fn of<C: PgClient>(client: &C) -> Result<Self> {
        let Some(here) = place(client).await? else {
            return Ok(Self::Standby);
        };
        let records = log::read_by_key(client, CONFIG_PARTITION, RECORD).await?;
        let Some((_, latest)) = records.last() else {
            return Ok(Self::Unnamed);
        };
        let named = latest.body().content().value()?;
        let field = |name: &str| named.as_ref().and_then(|v| v.get(name));
        let same = field("system").and_then(Value::as_text) == Some(&here.system)
            && field("database").and_then(Value::as_u64) == Some(here.database.into())
            && field("timeline").and_then(Value::as_u64) == Some(here.timeline.into());
        Ok(if same { Self::Here } else { Self::Elsewhere })
    }
}

impl std::fmt::Display for Standing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Here => "the log is signed in this database",
            Self::Unnamed => {
                "nothing is signed: the log does not say yet which database it is signed in. If \
                 this is the instance's database and not a copy of it, run `triplespace \
                 checkpoint --take-over` once (01 §4.2)"
            }
            Self::Elsewhere => {
                "nothing is signed: this is not the database the log is signed in, but a copy of \
                 it, or the same one recovered from a backup or failed over. If the instance \
                 runs here from now on, and nowhere else, run `triplespace checkpoint \
                 --take-over` (01 §4.2)"
            }
            Self::Standby => {
                "nothing is signed here: this is a standby, and the log is signed in its primary"
            }
        })
    }
}

/// Names this database as the one the log is signed in, with a [`RECORD`] attested by the
/// instance and signed by `key`, where it is not already: the operator's word that the
/// instance runs here and nowhere else. Returns whether a record was written, which is then
/// still to be projected.
///
/// # Errors
///
/// `ts-instance-key-rotated` where `key` is not the instance's current one, or the
/// database's.
pub async fn take_over(client: &mut Client, key: &SigningKey, farm: &Farm) -> Result<bool> {
    let founding = instance_founding(client).await?;
    let tx = client.transaction().await?;
    crate::common::hold_views(&tx).await?;
    hold_key(&tx, key).await?;
    if Standing::of(&tx).await? == Standing::Here {
        return Ok(false);
    }
    let here = place(&tx).await?.context("a standby cannot be signed in")?;
    let draft = draft_attested(
        PAYLOAD_CONFIG,
        RECORD,
        &record(&here),
        None,
        now(),
        provision(key, farm, &founding),
    )?;
    log::append(&tx, CONFIG_PARTITION, draft, &*crate::common::rules()).await?;
    tx.commit().await?;
    Ok(true)
}

/// Why a partition was not signed.
enum Unsigned {
    /// Nothing can be signed: the key is not the instance's, this is not the database the
    /// log is signed in, or the database failed.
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
    /// The key is not the instance's current one (`ts-instance-key-rotated`), this is not
    /// the database the log is signed in ([`Standing`]), or the database failed. What was
    /// signed before that stays signed.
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
        stands_here(&tx).await?;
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

/// Refuses where this is not the database the log is signed in.
async fn stands_here<C: PgClient>(client: &C) -> Result<()> {
    match Standing::of(client).await? {
        Standing::Here => Ok(()),
        other => Err(anyhow!("{other}")),
    }
}

/// Signs for as long as the process runs: looks every second, and at once when a job ends.
/// A connection that is lost is made again, and a database that may not be signed in is
/// looked at again each [`RETRY`], so that [`take_over`] needs no restart. What stops it is
/// said once, not at every try.
pub async fn run_forever(database: String, key: SigningKey, farm: Farm) {
    let mut signer = Signer::new(key, &farm);
    let mut said = String::new();
    loop {
        if let Err(e) = run(&database, &mut signer, &mut said).await {
            let why = format!("{e:#}");
            if why != said {
                eprintln!("signer: {why}");
                said = why;
            }
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// [`run_forever`] on one connection, until it fails. `said` is what stopped it last, and
/// is forgotten once it signs again.
async fn run(database: &str, signer: &mut Signer, said: &mut String) -> Result<()> {
    let (mut client, mut heard) = listen(database, CHANNEL).await?;
    // Said at the start, not when something is first due.
    check_key(&client, &signer.key).await?;
    stands_here(&client).await?;
    let mut asked = BTreeSet::new();
    loop {
        let (_, problems) = signer.pass(&mut client, &asked).await?;
        said.clear();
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
