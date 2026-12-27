//! Signing what a partition has not signed yet (01 §4.2; 0006 A74): the head of a `logged`
//! partition that has grown, and the manifest of every sealed segment of a `hashed` one.
//!
//! - [`due`] lists the partitions that have something to sign now: by the [`Cadence`], or
//!   because a job that wrote them has ended ([`ask`]).
//! - [`sign`] signs one, from the stored tree (01 §4.1), in the caller's transaction and
//!   under the partition's advisory lock, so that two signers never race. **It signs a head
//!   only when that head extends the latest checkpoint**, proved from the stored nodes: a
//!   log that no longer holds what its last checkpoint covers is reported, not signed again.
//!
//! Who holds the key, whether it is still the instance's, whether this database is the one
//! that is signed for ([`place`]), and what a partition's origin line is are the caller's.

use std::time::Duration;

use ed25519_dalek::SigningKey;
use scatter_integrity::checkpoint::{Checkpoint, CheckpointError, segment_origin};
use scatter_integrity::checkpoints::CheckpointStoreError;
use scatter_integrity::proof::verify_consistency;
use scatter_log::store::{Head, StoreError};

use crate::client::PgClient;
use crate::ids::{from_db, partition_from_db, partition_to_db, to_db};
use crate::{checkpoints, log, merkle, storage_error};

/// The channel on which a unit of work says, when it commits, that partitions are to be
/// signed now ([`ask`]). The payload is one partition ID, in decimal.
pub const CHANNEL: &str = "log_sign";

/// How many segment manifests one call of [`sign`] signs at most, so that a partition with
/// thousands unsigned does not hold what the caller locked for all of them.
pub const MANIFESTS_AT_ONCE: usize = 256;

/// How often a `logged` partition that is being written is signed (01 §4.2; 0006 A34):
/// after `records` more records or `interval` after its latest checkpoint, whichever comes
/// first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cadence {
    /// N: how many records may be appended before the next checkpoint.
    pub records: u64,
    /// T: how long after a checkpoint the next one is due.
    pub interval: Duration,
}

impl Default for Cadence {
    fn default() -> Self {
        Self {
            records: 4096,
            interval: Duration::from_mins(1),
        }
    }
}

/// Which database this is, told apart from its copies (01 §4.2; 0006 A75): a dump restored
/// elsewhere, a database made from this one as a template, a base backup brought up beside
/// it. A copy of the server's files taken while it was stopped, or of its disk, has the
/// same place, and nothing in the database tells the two apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The server's system identifier, which `initdb` makes at random and a base backup
    /// keeps; in decimal.
    pub system: String,
    /// The database's OID on that server.
    pub database: u32,
    /// The server's timeline, which changes when a backup is recovered or a standby is
    /// promoted.
    pub timeline: u32,
}

/// The [`Place`] of the database `client` is connected to; none on a standby, which has no
/// timeline of its own and where nothing is written, a signature included.
///
/// # Errors
///
/// The database's.
pub async fn place<C: PgClient>(client: &C) -> Result<Option<Place>, StoreError> {
    let row = client
        .query_one(
            "SELECT (SELECT system_identifier::text FROM pg_control_system()),
                    (SELECT oid FROM pg_database WHERE datname = current_database()),
                    CASE WHEN NOT pg_is_in_recovery()
                         THEN pg_walfile_name(pg_current_wal_lsn()) END",
            &[],
        )
        .await
        .map_err(|e| storage_error(&e))?;
    let segment: Option<&str> = row.get(2);
    let Some(segment) = segment else {
        return Ok(None);
    };
    // A segment file's name begins with its timeline, in eight hexadecimal digits.
    let timeline = segment
        .get(..8)
        .and_then(|t| u32::from_str_radix(t, 16).ok())
        .ok_or_else(|| StoreError::Corrupt(format!("the name of a WAL segment, `{segment}`")))?;
    Ok(Some(Place {
        system: row.get(0),
        database: row.get(1),
        timeline,
    }))
}

/// What was signed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Signed {
    /// Checkpoints signed.
    pub checkpoints: usize,
    /// Segment manifests signed.
    pub manifests: usize,
}

impl std::ops::AddAssign for Signed {
    fn add_assign(&mut self, other: Self) {
        self.checkpoints += other.checkpoints;
        self.manifests += other.manifests;
    }
}

/// Why a partition was not signed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SignError {
    /// The log refused, or its storage failed.
    #[error(transparent)]
    Log(#[from] StoreError),
    /// The checkpoint store refused, or its storage failed.
    #[error(transparent)]
    Checkpoints(#[from] CheckpointStoreError),
    /// The head does not extend the latest checkpoint: signing it would sign a fork.
    #[error(
        "its log of {head} records does not extend its checkpoint of size {signed}: what was \
         signed has been changed or removed, so no more of it is signed (01 §4.2)"
    )]
    Fork {
        /// The size of the latest checkpoint.
        signed: u64,
        /// The partition's size.
        head: u64,
    },
}

impl From<CheckpointError> for SignError {
    fn from(e: CheckpointError) -> Self {
        Self::Checkpoints(e.into())
    }
}

/// Asks the signer, when the current transaction commits, to sign `partitions` now rather
/// than when their cadence comes: what the end of a job does (01 §4.2; 0006 A36). Heard by
/// whoever listens on [`CHANNEL`]; unheard, the cadence signs them all the same.
///
/// # Errors
///
/// The database's.
pub async fn ask<C: PgClient>(client: &C, partitions: &[u64]) -> Result<(), StoreError> {
    let payloads: Vec<String> = partitions.iter().map(u64::to_string).collect();
    client
        .execute(
            "SELECT pg_notify($1, p) FROM unnest($2::text[]) AS p",
            &[&CHANNEL, &payloads],
        )
        .await
        .map_err(|e| storage_error(&e))?;
    Ok(())
}

/// The partitions that have something to sign now, ascending by ID as the database orders
/// them: a `hashed` one with a sealed segment that has no manifest; and a `logged` one that
/// has grown since its latest checkpoint, where it has none, `cadence` has come, or it is
/// among `asked`.
///
/// # Errors
///
/// The database's.
pub async fn due<C: PgClient>(
    client: &C,
    cadence: &Cadence,
    asked: &[u64],
) -> Result<Vec<u64>, StoreError> {
    let asked: Vec<i64> = asked.iter().map(|&p| partition_to_db(p)).collect();
    let records = i64::try_from(cadence.records).unwrap_or(i64::MAX);
    let interval = cadence.interval.as_secs_f64();
    let rows = client
        .query(
            "SELECT p.partition FROM log.partition p
               LEFT JOIN LATERAL (
                 SELECT k.tree_size, k.written_at FROM log.checkpoint k
                  WHERE p.integrity = 'logged' AND k.partition = p.partition
                  ORDER BY k.tree_size DESC LIMIT 1) c ON true
              WHERE CASE WHEN p.integrity = 'logged' THEN
                      p.next_offset > coalesce(c.tree_size, 0)
                      AND (c.tree_size IS NULL
                           OR p.next_offset - c.tree_size >= $1
                           OR extract(epoch FROM now() - c.written_at)::float8 >= $2
                           OR p.partition = ANY($3::bigint[]))
                    ELSE
                      (p.next_offset >> p.segment_k) > (
                        SELECT count(*) FROM log.segment_manifest m WHERE m.partition = p.partition)
                    END
              ORDER BY p.partition",
            &[&records, &interval, &asked],
        )
        .await
        .map_err(|e| storage_error(&e))?;
    Ok(rows.iter().map(|r| partition_from_db(r.get(0))).collect())
}

/// How many of `partition`'s records a signature covers: the size of a `logged` partition's
/// latest checkpoint, or the records of a `hashed` one's segments that have a manifest.
///
/// # Errors
///
/// The database's.
pub async fn covered<C: PgClient>(client: &C, partition: u64) -> Result<u64, StoreError> {
    let row = client
        .query_opt(
            "SELECT CASE WHEN p.integrity = 'logged' THEN
                      (SELECT max(c.tree_size) FROM log.checkpoint c WHERE c.partition = p.partition)
                    ELSE
                      (SELECT count(*) FROM log.segment_manifest m WHERE m.partition = p.partition)
                      << p.segment_k
                    END
               FROM log.partition p WHERE p.partition = $1",
            &[&partition_to_db(partition)],
        )
        .await
        .map_err(|e| storage_error(&e))?
        .ok_or(StoreError::NoPartition(partition))?;
    row.get::<_, Option<i64>>(0).map_or(Ok(0), from_db)
}

/// Signs what `partition` has unsigned, under `origin` with `key`: a `logged` partition's
/// head where it has grown, or the manifests of a `hashed` one's sealed segments that have
/// none, oldest first and at most [`MANIFESTS_AT_ONCE`] of them, so that a caller goes on
/// while it signs that many. Runs in the caller's transaction, whose end releases the
/// partition's advisory lock. Appends are not waited for and do not wait: the tree is read
/// at the size the partition had. The caller's commit waits for the disk, whatever the
/// server is set to, and with it every record it signs: a load's blocks do not (0013 A72),
/// and a crash that took back what was signed would leave the log to grow into a fork.
///
/// # Errors
///
/// [`SignError`]; nothing is stored then.
pub async fn sign<C: PgClient>(
    client: &C,
    partition: u64,
    origin: &str,
    key: &SigningKey,
) -> Result<Signed, SignError> {
    client
        .execute(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 0)),
                    CASE WHEN current_setting('synchronous_commit') = 'off'
                         THEN set_config('synchronous_commit', 'on', true) END",
            &[&format!("checkpoint:{partition}")],
        )
        .await
        .map_err(|e| storage_error(&e))?;
    // Read after the lock, so that what another signer has just signed is seen.
    let (head, logged) = log::signable_head(client, partition).await?;
    if logged {
        sign_head(client, partition, &head, origin, key).await
    } else {
        sign_segments(client, partition, &head, origin, key).await
    }
}

async fn sign_head<C: PgClient>(
    client: &C,
    partition: u64,
    head: &Head,
    origin: &str,
    key: &SigningKey,
) -> Result<Signed, SignError> {
    let latest = checkpoints::latest(client, partition).await?;
    if let Some(held) = latest.map(|c| c.checkpoint) {
        let fork = SignError::Fork {
            signed: held.size,
            head: head.size,
        };
        if head.size < held.size || (head.size == held.size && head.root != held.root) {
            return Err(fork);
        }
        if head.size == held.size {
            return Ok(Signed::default());
        }
        if held.size > 0 {
            let proof = merkle::consistency_proof(client, partition, held.size, head.size).await?;
            verify_consistency(held.size, head.size, &held.root, &head.root, &proof)
                .map_err(|_| fork)?;
        }
    } else if head.size == 0 {
        return Ok(Signed::default());
    }
    let checkpoint = Checkpoint {
        origin: origin.to_string(),
        size: head.size,
        root: head.root,
    }
    .sign(key)?;
    checkpoints::put(client, partition, &checkpoint).await?;
    Ok(Signed {
        checkpoints: 1,
        manifests: 0,
    })
}

async fn sign_segments<C: PgClient>(
    client: &C,
    partition: u64,
    head: &Head,
    origin: &str,
    key: &SigningKey,
) -> Result<Signed, SignError> {
    let sealed = head.segments.full_segments(head.size);
    let unsigned = client
        .query(
            "SELECT n FROM generate_series(0, $2::bigint - 1) AS n
              WHERE NOT EXISTS (SELECT 1 FROM log.segment_manifest m
                                 WHERE m.partition = $1 AND m.segment = n)
              ORDER BY n LIMIT $3",
            &[
                &partition_to_db(partition),
                &to_db(sealed)?,
                &i64::try_from(MANIFESTS_AT_ONCE).unwrap_or(i64::MAX),
            ],
        )
        .await
        .map_err(|e| storage_error(&e))?;
    for row in &unsigned {
        let n = from_db(row.get(0))?;
        // A sealed segment's own tree is one stored node: its leaves are 2^k, aligned.
        let level = u32::from(head.segments.exponent());
        let manifest = Checkpoint {
            origin: segment_origin(origin, n),
            size: head.segments.len(),
            root: merkle::subtree_root(client, partition, level, n, head.size).await?,
        }
        .sign(key)?;
        checkpoints::put_manifest(client, partition, n, &manifest).await?;
    }
    Ok(Signed {
        checkpoints: 0,
        manifests: unsigned.len(),
    })
}
