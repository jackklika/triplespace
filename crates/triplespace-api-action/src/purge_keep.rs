//! The purge queue's keeping (03 §9.6; 0126 A29, A34): what deletes the rows of
//! `ops.purge` that nothing will read again.
//!
//! - A row is deleted once it is older than the instance setting `purge.keep_days` and
//!   every consumer this server runs (the purge hook, L1) has passed it. A consumer that
//!   is behind keeps the rows it has not sent, however old.
//! - A client that polls `GET /purges` keeps its own position, which the server does not
//!   know: it has to poll within the age, or purge everything it holds.
//! - The age is read at each pass, so a change needs no restart.

use std::time::Duration;

use deadpool_postgres::Pool;

/// How often the queue is pruned.
pub const EVERY: Duration = Duration::from_hours(1);

/// The registry default of `purge.keep_days`.
pub const KEEP_DAYS: u64 = 30;

/// One pass: the rows deleted.
///
/// # Errors
///
/// The database's failure, as text.
pub async fn pass(pool: &Pool, consumers: &[String]) -> Result<u64, String> {
    let client = pool.get().await.map_err(|e| e.to_string())?;
    let days = crate::version::instance_setting(&client, "purge.keep_days")
        .await
        .map_err(|e| e.to_string())?
        .and_then(|v| v.as_u64())
        .unwrap_or(KEEP_DAYS);
    triplespace_projections::purges::prune(
        &**client,
        Duration::from_secs(days.saturating_mul(86_400)),
        consumers,
    )
    .await
}

/// Runs passes for as long as the server does, for the consumers it runs. A failure is
/// reported once, and once more when it clears.
pub async fn run_forever(pool: Pool, consumers: Vec<String>) {
    let mut failing = false;
    loop {
        match pass(&pool, &consumers).await {
            Ok(_) if failing => {
                eprintln!("purge queue: pruning again");
                failing = false;
            }
            Ok(_) => {}
            Err(e) => {
                if !failing {
                    eprintln!("purge queue: {e}");
                    failing = true;
                }
            }
        }
        tokio::time::sleep(EVERY).await;
    }
}
