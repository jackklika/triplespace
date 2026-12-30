//! `triplespace status`, `triplespace migrate` and `triplespace rebuild`: the partitions,
//! their heads, how far each is signed (01 §4.2) and every projection's lag, with the
//! migrations the database has not applied; the migrations applied; and a replay of the
//! projections from offset 0 in dependency order (0013 §7, A28).

use std::fmt::Write as _;

use anyhow::{Context, Result};
use clap::Args;
use scatter_log::header::CONFIG_PARTITION;
use scatter_log_postgres::PgLog;

use crate::common::{connect, farm_in, store};

/// `status` / `rebuild`.
#[derive(Debug, Args)]
pub struct Target {
    /// The Postgres URL.
    #[arg(long, env = "TRIPLESPACE_DATABASE_URL")]
    pub database: String,
}

/// The farm, from the log and not from the views, which a rebuild that stopped leaves
/// without one.
async fn farm_of(log: &PgLog<tokio_postgres::Client>) -> Result<triplespace_projections::Farm> {
    farm_in(log)
        .await
        .context("this database holds no instance (no `farm` record); run `instance create` first")
}

/// A partition as the registry describes it.
struct Partition {
    id: u64,
    tenant: Option<String>,
    name: String,
    size: u64,
}

async fn partitions(client: &tokio_postgres::Client) -> Result<Vec<Partition>> {
    let mut rows: Vec<Partition> = scatter_log_postgres::registry::all(client)
        .await?
        .into_iter()
        .map(|r| Partition {
            id: r.partition,
            tenant: r.tenant,
            name: r.name,
            size: r.next_offset,
        })
        .collect();
    // The instance's first, then by tenant and name.
    rows.sort_by(|a, b| {
        (a.tenant.is_some(), &a.tenant, &a.name).cmp(&(b.tenant.is_some(), &b.tenant, &b.name))
    });
    Ok(rows)
}

/// The replay order of a rebuild (03 §6.1; 0013 A116): every partition, the instance's and
/// every tenant's, as one group, replayed interleaved by append time, the order the write
/// path appended them in. A record then meets the rows other partitions' records made as it
/// did when written: a deletion in a tenant's `log` meets the page its `pages` made, a
/// tenant's edit over a mirrored entity meets the shared row as synced by then, and an
/// upstream change after the edit fans out to the tenant's overlay, so an overlay's
/// `first_seen` and `resolved_version` come out as live composition left them.
///
/// Records one transaction appended to several partitions share an append time, and replay
/// in the order the group lists the partitions: **a partition comes before those whose
/// records depend on it** (0013 A131). The instance's come before every tenant's, and
/// within each the order is what [`place`] says of the partitions' names. It never comes
/// from a partition's ID, which is random.
fn grouped(partitions: &[Partition]) -> Vec<Vec<u64>> {
    let mut ordered: Vec<&Partition> = partitions.iter().collect();
    ordered.sort_by_key(|p| (p.tenant.as_deref(), place(&p.name), p.name.as_str(), p.id));
    vec![ordered.into_iter().map(|p| p.id).collect()]
}

/// Where a partition of this name stands among those of its tenant, or of the instance, in
/// [`grouped`]'s order: after every partition its records can depend on.
fn place(name: &str) -> u8 {
    match name.split('/').next().unwrap_or(name) {
        // What every other record is read under.
        "config" => 0,
        // Who the other records name.
        "actors" | "accounts" | "logins" => 1,
        // The surrogate a keyed subject is written under, the deletion that frees the title
        // a move takes, the start of the job a load's records were written by.
        "log" => 2,
        // What was loaded from elsewhere, which the tenant's own edits lie over.
        "mirror" | "source" => 3,
        // Entities, pages and files made here.
        _ => 4,
    }
}

/// A database URL alone.
#[derive(Debug, Args)]
pub struct Database {
    /// The Postgres URL.
    #[arg(long, env = "TRIPLESPACE_DATABASE_URL")]
    pub database: String,
}

/// Applies every migration the database has not applied, in build order (0033 §4), and
/// prints each; a database an older binary created gains the tables a newer one reads.
/// Then creates any role the server lacks and gives every grant, so that a database
/// restored from a dump onto another server is whole (0013 §4; 08 §6.7). Last, a keyed type
/// registered since the instance was created gets its surrogate counter (0110 A8).
pub async fn migrate(args: Database) -> Result<()> {
    let mut client = connect(&args.database).await?;
    let applied = triplespace_db::migrator()
        .apply(&mut client)
        .await
        .context("migrate")?;
    for (c, name) in &applied.applied {
        println!("applied {c}/{name}");
    }
    println!(
        "{} applied, {} already recorded",
        applied.applied.len(),
        applied.skipped.len()
    );
    // 0013 §4: the roles are the server's, so a restored database may lack them.
    if let Some(grants) = &applied.grants {
        if !grants.created_roles.is_empty() {
            println!("created roles {}", grants.created_roles.join(", "));
        }
        println!(
            "grants given on the schemas and {} log partitions",
            grants.partitions
        );
    }
    // A keyed type registered since the instance was created has no surrogate counter yet
    // (0110 A8).
    let made = triplespace_api_ingest::PgIngest::ensure_keyed_sequences(&client)
        .await
        .context("keyed types' surrogate counters")?;
    if !made.is_empty() {
        println!("created surrogate counters for {}", made.join(", "));
    }
    if scatter_log_postgres::registry::describe(&client, CONFIG_PARTITION)
        .await?
        .is_some()
    {
        let standing = crate::signer::Standing::of(&client).await?;
        if standing != crate::signer::Standing::Here {
            println!("note: {standing}");
        }
    }
    if crate::logins::pending(&client).await? {
        println!(
            "note: credentials are still keyed by tenant accounts, or the instance has no logins \
             partition; run `triplespace logins migrate --key-file <instance key>` (0089 §15)"
        );
    }
    if applied
        .applied
        .iter()
        .any(|(_, name)| name.starts_with("0010_"))
    {
        println!(
            "note: view.graph_state and view.entity_revision are filled by writes from now on; \
             `triplespace rebuild` fills them for earlier revisions (0083 A2)"
        );
    }
    Ok(())
}

/// Prints every partition with its head, how many of its records a checkpoint or a segment
/// manifest covers (01 §4.2), and each projection's lag, and the migrations the database has
/// not applied.
pub async fn status(args: Target) -> Result<()> {
    let client = connect(&args.database).await?;
    let pending = triplespace_db::migrator()
        .pending(&client)
        .await
        .context("migrations")?;
    if !pending.is_empty() {
        println!(
            "pending migrations (run `triplespace migrate`): {}",
            pending
                .iter()
                .map(|(c, n)| format!("{c}/{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let parts = partitions(&client).await?;
    let log_store = PgLog::new(client);
    let farm = farm_of(&log_store).await?;
    let (store, pipeline) = store(&args.database, &farm)?;
    println!(
        "{:<18} {:<14} {:<24} {:>10} {:>10}  lags",
        "partition", "tenant", "graph", "head", "signed"
    );
    for p in &parts {
        let lags = pipeline.lags(&store, &log_store, p.id).await?;
        let behind: Vec<String> = lags
            .iter()
            .filter(|l| l.behind() > 0)
            .map(|l| format!("{} -{}", l.projection, l.behind()))
            .collect();
        println!(
            "{:#018x} {:<14} {:<24} {:>10} {:>10}  {}",
            p.id,
            p.tenant.as_deref().unwrap_or("(instance)"),
            p.name,
            p.size,
            scatter_log_postgres::signer::covered(log_store.client(), p.id).await?,
            if behind.is_empty() {
                "current".to_string()
            } else {
                behind.join(", ")
            }
        );
    }
    println!(
        "signing: {}",
        crate::signer::Standing::of(log_store.client()).await?
    );
    Ok(())
}

/// Replays every projection from offset 0, in replay order (03 §6.1). The views are
/// emptied first, so a replay that stops leaves them short of the log, and the error says
/// which partitions they lack and what to run (0013 A131).
pub async fn rebuild(args: Target) -> Result<()> {
    let farm = farm_of(&PgLog::new(connect(&args.database).await?)).await?;
    let done = match rebuild_database(&args.database, &farm).await {
        Ok(done) => done,
        Err(e) => {
            let left = behind(&args.database, &farm).await.ok();
            return Err(e.context(stopped(left.as_deref())));
        }
    };
    for (id, records, rows) in done {
        println!("{id:#018x}: {records} records, {rows} rows");
    }
    Ok(())
}

/// The partitions some projection has not applied to their heads, as `(tenant, name)`, in
/// replay order.
async fn behind(
    database: &str,
    farm: &triplespace_projections::Farm,
) -> Result<Vec<(Option<String>, String)>> {
    let client = connect(database).await?;
    let (store, pipeline) = store(database, farm)?;
    let parts = partitions(&client).await?;
    let log_store = PgLog::new(client);
    let mut out = Vec::new();
    for p in parts {
        let lags = pipeline.lags(&store, &log_store, p.id).await?;
        if lags.iter().any(|l| l.behind() > 0) {
            out.push((p.tenant, p.name));
        }
    }
    Ok(out)
}

/// What a rebuild that did not finish says of the state it left, and what to run (03 §6.1;
/// 0013 A131): `behind` is [`behind`]'s answer, of which the first few tenants are named,
/// or `None` when it could not be read.
fn stopped(behind: Option<&[(Option<String>, String)]>) -> String {
    const NAMED: usize = 5;
    if behind.is_some_and(<[_]>::is_empty) {
        // The views could not be emptied, or were all replayed and what follows failed.
        return "the rebuild did not finish; the log is untouched, and no view is behind it, so \
                the instance can be served as it is. Fix the cause this error names, and run \
                `triplespace rebuild` again"
            .to_string();
    }
    let mut said = "the rebuild did not finish; the log is untouched, and holds everything. The \
                    views were emptied before the replay and hold only what was replayed before \
                    it stopped: a tenant whose settings were not is answered 421 (Misdirected \
                    Request), and one whose were lacks later pages, entities and accounts. Keep \
                    the server stopped, fix the cause this error names, and run `triplespace \
                    rebuild` again, which starts over from the log; `triplespace status` lists \
                    how far each view stands"
        .to_string();
    let mut whose: Vec<(&Option<String>, Vec<String>)> = Vec::new();
    for (tenant, name) in behind.unwrap_or_default() {
        let name = format!("`{name}`");
        match whose.last_mut() {
            Some((t, names)) if *t == tenant => names.push(name),
            _ => whose.push((tenant, vec![name])),
        }
    }
    if !whose.is_empty() {
        let named: Vec<String> = whose
            .iter()
            .take(NAMED)
            .map(|(tenant, names)| {
                let names = names.join(", ");
                match tenant {
                    Some(t) => format!("tenant `{t}`: {names}"),
                    None => format!("the instance: {names}"),
                }
            })
            .collect();
        said.push_str(". Behind the log: ");
        said.push_str(&named.join("; "));
        if whose.len() > NAMED {
            let _ = write!(said, "; and {} more tenants", whose.len() - NAMED);
        }
    }
    said
}

/// Rebuilds every projection of the database at `database` from its log, in the replay
/// order of 03 §6.1, under `farm`: what `triplespace rebuild` and `triplespace restore` run.
/// Returns, per partition, the records replayed and the rows written.
///
/// # Errors
///
/// The store's or a projection's.
pub async fn rebuild_database(
    database: &str,
    farm: &triplespace_projections::Farm,
) -> Result<Vec<(u64, u64, u64)>> {
    let client = connect(database).await?;
    let (store, pipeline) = store(database, farm)?;
    let parts = partitions(&client).await?;
    let groups = grouped(&parts);
    let log_store = PgLog::new(client);
    let progress = pipeline
        .rebuild_grouped(&store, &log_store, &groups, 500)
        .await
        .context("rebuild")?;
    // Every L1 key from before the rebuild is unreachable from here (03 §9.4), and every
    // server's L0 drops what it held.
    triplespace_cache::epoch::bump(
        &connect(database).await?,
        triplespace_projections::common::L0_CHANNEL,
    )
    .await
    .context("the cache epoch")?;
    Ok(progress
        .into_iter()
        .map(|(id, p)| (id, p.records, u64::try_from(p.rows).unwrap_or(u64::MAX)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{Partition, grouped, stopped};

    fn part(id: u64, tenant: Option<&str>, name: &str) -> Partition {
        Partition {
            id,
            tenant: tenant.map(str::to_string),
            name: name.into(),
            size: 0,
        }
    }

    // 03 §6.1 (0013 A116, A131): every partition in one group, listed for records appended
    // together so that a partition comes before those whose records depend on it: the
    // instance's, then each tenant's, and in each the settings, the accounts, the log, what
    // was loaded and what was made here. The IDs, which are random, decide nothing.
    #[test]
    fn every_partition_replays_as_one_group_in_dependency_order_whatever_the_ids() {
        let expected = [
            (None, "config"),
            (None, "actors/commons"),
            (None, "logins"),
            (None, "log"),
            (None, "log/commons"),
            (None, "mirror/wikidata"),
            (None, "files/commons"),
            (None, "pages/commons"),
            (Some("cu"), "config"),
            (Some("cu"), "log"),
            (Some("cu"), "local"),
            (Some("lb"), "config"),
            (Some("lb"), "accounts"),
            (Some("lb"), "actors"),
            (Some("lb"), "log"),
            (Some("lb"), "source/mhc"),
            (Some("lb"), "local"),
            (Some("lb"), "pages"),
        ];
        let n = expected.len() as u64;
        let rising: Vec<u64> = (1..=n).collect();
        let falling: Vec<u64> = (1..=n).rev().collect();
        // Every pair of partitions has its IDs in each order.
        for ids in [rising, falling] {
            let mut parts: Vec<Partition> = expected
                .iter()
                .zip(&ids)
                .map(|((tenant, name), id)| part(*id, *tenant, name))
                .collect();
            parts.sort_by_key(|p| p.id);
            assert_eq!(grouped(&parts), vec![ids]);
        }
    }

    // 03 §6.1 (0013 A131): what a rebuild that stopped left, by tenant, a farm's many
    // tenants cut short; and nothing about emptied views where none is behind.
    #[test]
    fn a_stopped_rebuild_names_what_is_behind() {
        let part = |tenant: Option<&str>, name: &str| (tenant.map(str::to_string), name.into());
        let mut behind = vec![
            part(None, "log"),
            part(Some("t0"), "config"),
            part(Some("t0"), "pages"),
        ];
        let said = stopped(Some(&behind));
        assert!(said.contains("were emptied"), "{said}");
        assert!(
            said.ends_with(". Behind the log: the instance: `log`; tenant `t0`: `config`, `pages`"),
            "{said}"
        );
        for n in 1..=9 {
            behind.push(part(Some(&format!("t{n}")), "log"));
        }
        let said = stopped(Some(&behind));
        assert!(
            said.ends_with("tenant `t3`: `log`; and 6 more tenants"),
            "{said}"
        );
        let said = stopped(Some(&[]));
        assert!(!said.contains("emptied"), "{said}");
        assert!(stopped(None).contains("were emptied"));
    }
}
