//! The worker's consumers (03 §6.1; 0083 §3, A4): the one list every process that runs the
//! work queue builds its worker from, the server's worker tasks and `triplespace worker`
//! alike, so that neither leaves a queue unserved.

use std::sync::Arc;

use scatter_projection::{Pipeline, ProjectionError, Worker};
use triplespace_projections::backend::NEXT_ATTEMPT;

use crate::PgIngest;

/// The worker over the work queue: every projection's queued fan-out, then the tier-3
/// consumers (reports, reference counts, the update stream's deltas).
///
/// # Errors
///
/// Two consumers of one name.
pub fn worker(pipeline: &Pipeline<PgIngest>) -> Result<Worker<PgIngest>, ProjectionError> {
    Worker::new()
        .with_all(pipeline.consumers())?
        .with(Arc::new(triplespace_projections::reports::ReportConsumer))?
        .with(Arc::new(triplespace_projections::refs::RefCountConsumer))?
        .with(Arc::new(triplespace_rdf::updates::DeltaConsumer))
}

/// An item that failed as often as the worker leases one with others: parked, so that it
/// waits for an operator, or stalled, so that the worker goes on trying it by itself (03
/// §6.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parked {
    /// The queue ID.
    pub id: i64,
    /// The consumer.
    pub consumer: String,
    /// The tenant, `""` for the instance.
    pub tenant: String,
    /// The key to compute again.
    pub key: String,
    /// Failed attempts.
    pub attempts: i32,
    /// What the consumer said last.
    pub last_error: Option<String>,
    /// Whether it is stalled and not parked: what a restriction or a hiding queued for the
    /// stored reports, which are read live until it is applied (0126 A51, A75).
    pub stalled: bool,
}

/// The stalled items of a consumer for a tenant (0126 A75). Their keys are not here: a
/// report's can be a title that only a hidden text named, and `GET /version` shows this to
/// everybody but for the error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stalled {
    /// The consumer.
    pub consumer: String,
    /// The tenant, `""` for the instance.
    pub tenant: String,
    /// How many items.
    pub items: u64,
    /// The failed attempts of the one tried most.
    pub attempts: i32,
    /// Seconds since the oldest was queued.
    pub since_seconds: u64,
    /// Seconds until one of them is tried again; 0 where one is due.
    pub next_seconds: u64,
    /// What the consumer said at the latest attempt on any of them.
    pub error: String,
}

/// The stalled items of every consumer and tenant, by both.
///
/// # Errors
///
/// The database's.
pub async fn stalled(
    client: &tokio_postgres::Client,
    max_attempts: u32,
) -> Result<Vec<Stalled>, tokio_postgres::Error> {
    let rows = client
        .query(
            &format!(
                "SELECT projection, tenant, count(*), max(attempts),
                        extract(epoch FROM now() - min(queued_at))::bigint,
                        ceil(extract(epoch FROM min({NEXT_ATTEMPT}) - now()))::bigint,
                        (array_agg(last_error ORDER BY failed_at DESC NULLS LAST))[1]
                   FROM ops.projection_work
                  WHERE restricts AND attempts >= $1
                  GROUP BY projection, tenant ORDER BY projection, tenant"
            ),
            &[&attempts(max_attempts)],
        )
        .await?;
    let seconds = |n: Option<i64>| n.and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
    Ok(rows
        .iter()
        .map(|r| Stalled {
            consumer: r.get(0),
            tenant: r.get(1),
            items: seconds(r.get(2)),
            attempts: r.get(3),
            since_seconds: seconds(r.get(4)),
            next_seconds: seconds(r.get(5)),
            error: r.get::<_, Option<String>>(6).unwrap_or_default(),
        })
        .collect())
}

/// Which parked and stalled items a command names: all, or those of a consumer, a tenant
/// or a key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Which {
    /// The consumer's name.
    pub consumer: Option<String>,
    /// The tenant's slug; `""` is the instance.
    pub tenant: Option<String>,
    /// The key.
    pub key: Option<String>,
}

const FILTER: &str = "attempts >= $1
    AND ($2::text IS NULL OR projection = $2)
    AND ($3::text IS NULL OR tenant = $3)
    AND ($4::text IS NULL OR key = $4)";

fn attempts(max_attempts: u32) -> i32 {
    i32::try_from(max_attempts).unwrap_or(i32::MAX)
}

/// The parked and the stalled items `which` names, oldest first, at most `limit`.
///
/// # Errors
///
/// The database's.
pub async fn parked(
    client: &tokio_postgres::Client,
    max_attempts: u32,
    which: &Which,
    limit: i64,
) -> Result<Vec<Parked>, tokio_postgres::Error> {
    let rows = client
        .query(
            &format!(
                "SELECT id, projection, tenant, key, attempts, last_error, restricts
                   FROM ops.projection_work WHERE {FILTER} ORDER BY id LIMIT $5"
            ),
            &[
                &attempts(max_attempts),
                &which.consumer,
                &which.tenant,
                &which.key,
                &limit,
            ],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Parked {
            id: r.get(0),
            consumer: r.get(1),
            tenant: r.get(2),
            key: r.get(3),
            attempts: r.get(4),
            last_error: r.get(5),
            stalled: r.get(6),
        })
        .collect())
}

/// Puts the parked and the stalled items `which` names back in the queue, their attempts
/// forgotten, for the worker to try again; the last error is kept until the next attempt.
/// Returns how many.
///
/// # Errors
///
/// The database's.
pub async fn retry(
    client: &tokio_postgres::Client,
    max_attempts: u32,
    which: &Which,
) -> Result<u64, tokio_postgres::Error> {
    client
        .execute(
            &format!("UPDATE ops.projection_work SET attempts = 0 WHERE {FILTER}"),
            &[
                &attempts(max_attempts),
                &which.consumer,
                &which.tenant,
                &which.key,
            ],
        )
        .await
}

/// What a discard did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Discarded {
    /// Parked items removed.
    pub removed: u64,
    /// Stalled items named and kept.
    pub kept: u64,
}

/// Removes the parked items `which` names from the queue: their keys are not computed
/// until something queues them again, or the projection is rebuilt. A stalled item is not
/// removed: with it gone the stored reports would be read again, which may name what the
/// restriction that queued it hides (0126 A75).
///
/// # Errors
///
/// The database's.
pub async fn discard(
    client: &tokio_postgres::Client,
    max_attempts: u32,
    which: &Which,
) -> Result<Discarded, tokio_postgres::Error> {
    let row = client
        .query_one(
            &format!(
                "WITH removed AS (
                     DELETE FROM ops.projection_work WHERE {FILTER} AND NOT restricts RETURNING 1
                 )
                 SELECT (SELECT count(*) FROM removed),
                        (SELECT count(*) FROM ops.projection_work WHERE {FILTER} AND restricts)"
            ),
            &[
                &attempts(max_attempts),
                &which.consumer,
                &which.tenant,
                &which.key,
            ],
        )
        .await?;
    let count = |n: i64| u64::try_from(n).unwrap_or(0);
    Ok(Discarded {
        removed: count(row.get(0)),
        kept: count(row.get(1)),
    })
}
