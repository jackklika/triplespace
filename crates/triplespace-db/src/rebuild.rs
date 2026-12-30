//! `ops.rebuild`, the mark of a rebuild that has emptied the views and not finished (03
//! §6.1; 0013 A133).
//!
//! A rebuild empties every view in one transaction and replays the log in many. Until the
//! last of them commits, and for as long as a rebuild that stopped is not run again, the
//! views can hold a page and not yet the record that hides it, so nothing may be served
//! from them and nothing may be worked out from them. The mark says so. It is set in the
//! transaction that empties the views, so no reader sees them emptied without it, and taken
//! away once they are whole and the caches of what they held are gone.
//!
//! **What reads it.** The lookup of a request's tenant, in the statement that reads the
//! tenants (`triplespace_projections::tenants::served`), so an instance under the mark has
//! none to answer for; every unit of work ([`begin`]), so nothing is composed, written or
//! queued; every command's connection, but for those that work from the log; and the
//! server's background work, which waits.
//!
//! **Which rebuild.** Each has a name of its own ([`set`]), so that where a second begins
//! while a first is still at work, the first cannot take away the second's mark, nor go on
//! filling the views the second emptied.

use tokio_postgres::{Client, GenericClient, SimpleQueryMessage};

/// What refuses to work while the mark stands says why, and what to run.
pub const STANDING: &str = "the views are not whole: a rebuild emptied them and has not made \
                            them all again, so nothing reads them or writes to them until it \
                            has; if none is running, one stopped before its end: run \
                            `triplespace rebuild`, which starts over from the log";

/// What a rebuild says that finds the views emptied by another since.
pub const SUPERSEDED: &str = "another `triplespace rebuild` has begun since this one emptied the \
                              views, and makes them now; this one stops";

/// When the rebuild that has not finished began, as Postgres writes it; `None` where the
/// views are whole. A database without the table, one no migration has reached, has no mark.
///
/// # Errors
///
/// The database's.
pub async fn standing<C: GenericClient>(
    client: &C,
) -> Result<Option<String>, tokio_postgres::Error> {
    // Asked first, and not found out by a failure, which would end a caller's transaction.
    let made: bool = client
        .query_one("SELECT to_regclass('ops.rebuild') IS NOT NULL", &[])
        .await?
        .get(0);
    if !made {
        return Ok(None);
    }
    Ok(client
        .query_opt("SELECT started::text FROM ops.rebuild", &[])
        .await?
        .map(|r| r.get(0)))
}

/// Opens a transaction on `client` and reads the mark in it, in one round trip: the name of
/// the rebuild that has not finished, if there is one. With `hold`, which is for that
/// rebuild's own units of work, the mark is held as it is until the transaction ends, so
/// that another rebuild empties the views before this unit of work or after it.
///
/// # Errors
///
/// The database's.
pub async fn begin(client: &Client, hold: bool) -> Result<Option<String>, tokio_postgres::Error> {
    let answer = client
        .simple_query(if hold {
            "BEGIN; SELECT run FROM ops.rebuild FOR SHARE"
        } else {
            "BEGIN; SELECT run FROM ops.rebuild"
        })
        .await?;
    Ok(answer.iter().find_map(|m| match m {
        SimpleQueryMessage::Row(row) => row.get(0).map(str::to_owned),
        _ => None,
    }))
}

/// Sets the mark, in the transaction that empties the views, in place of one an earlier
/// rebuild left. Returns this rebuild's name.
///
/// # Errors
///
/// The database's.
pub async fn set<C: GenericClient>(client: &C) -> Result<String, tokio_postgres::Error> {
    Ok(client
        .query_one(
            "INSERT INTO ops.rebuild DEFAULT VALUES
             ON CONFLICT (one) DO UPDATE SET run = EXCLUDED.run, started = EXCLUDED.started
             RETURNING run::text",
            &[],
        )
        .await?
        .get(0))
}

/// Takes the mark of the rebuild `run` away: the views are whole. `false` where it is no
/// longer that rebuild's.
///
/// # Errors
///
/// The database's.
pub async fn clear<C: GenericClient>(client: &C, run: &str) -> Result<bool, tokio_postgres::Error> {
    client
        .execute("DELETE FROM ops.rebuild WHERE run::text = $1", &[&run])
        .await
        .map(|n| n > 0)
}
