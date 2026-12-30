//! `worker`: the work queue from the command line (03 §6.1; 0083 §3, A4).
//!
//! `worker run` is the standalone worker: the loop the server's `--workers` tasks run,
//! in a process of its own, for an instance whose servers run with `--workers 0`. It
//! applies every queue (each projection's fan-out, reports, reference counts, the update
//! stream's deltas); the position-based addressing step and the update stream's
//! housekeeping stay with the server. `worker status` prints what waits, what is parked
//! and what is stalled, and the partitions whose composition has stopped at a record (0083
//! A11). An item that failed as often as the worker leases one with others is **parked**,
//! and waits for an operator; one that a restriction or a hiding queued for the stored
//! reports is **stalled**, and the worker goes on trying it (0126 A75). `worker parked`
//! lists both; `worker retry` puts them back in the queue, and `worker discard` removes
//! the parked ones and refuses the stalled.

use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use scatter_projection::{Backend as _, Worker};
use triplespace_api_ingest::PgIngest;
use triplespace_api_ingest::worker::{Discarded, Which, discard, parked, retry, worker};

use crate::common::{connect, farm_of, refused_for_a_rebuild, store_sized, wait_until_whole};

/// The `worker` commands.
#[derive(Debug, Subcommand)]
pub enum WorkerCommand {
    /// Run the worker over the work queue until stopped.
    Run(Run),
    /// Print each queue's lag: what waits, what is stalled, what is parked, how old the
    /// oldest is; what stalled and why; and each partition whose composition has stopped
    /// at a record.
    Status(At),
    /// List the parked items, and the stalled ones, which the worker goes on trying.
    Parked(Parked),
    /// Put parked and stalled items back in the queue to be tried again at once.
    Retry(Named),
    /// Remove parked items from the queue. A stalled item is refused.
    ///
    /// A stalled item is what a restriction or a hiding queued for the stored reports.
    /// Until it is applied the reports are computed from what is public now; with it gone
    /// they would be read from the stored rows, which may name what is hidden. The worker
    /// goes on trying it, so what is needed is the cause of its error, which `worker
    /// status` prints.
    Discard(Named),
}

/// The database.
#[derive(Debug, Args)]
pub struct At {
    /// The Postgres URL.
    #[arg(long, env = "TRIPLESPACE_DATABASE_URL")]
    pub database: String,
}

/// `worker run`.
#[derive(Debug, Args)]
pub struct Run {
    /// The database.
    #[command(flatten)]
    pub at: At,
    /// Worker tasks; the queue's per-tenant locks share the tenants between them, and
    /// between this process and any other that runs workers.
    #[arg(long, env = "TRIPLESPACE_WORKERS", default_value_t = 2)]
    pub workers: usize,
    /// Stop once every queue is empty, rather than waiting for more work.
    #[arg(long)]
    pub until_idle: bool,
    /// How long an idle worker waits before looking again, in milliseconds.
    #[arg(long, default_value_t = 1000)]
    pub idle_ms: u64,
}

/// Which parked and stalled items.
#[derive(Debug, Args)]
pub struct Filter {
    /// Only this consumer's (`report`, `ref_count`, a projection's name).
    #[arg(long)]
    pub consumer: Option<String>,
    /// Only this tenant's; `--tenant ""` is the instance's.
    #[arg(long)]
    pub tenant: Option<String>,
    /// Only this key's.
    #[arg(long)]
    pub key: Option<String>,
}

impl Filter {
    fn which(&self) -> Which {
        Which {
            consumer: self.consumer.clone(),
            tenant: self.tenant.clone(),
            key: self.key.clone(),
        }
    }
}

/// `worker parked`.
#[derive(Debug, Args)]
pub struct Parked {
    /// The database.
    #[command(flatten)]
    pub at: At,
    /// Which items.
    #[command(flatten)]
    pub filter: Filter,
    /// At most this many, oldest first.
    #[arg(long, default_value_t = 100)]
    pub limit: i64,
}

/// `worker retry` and `worker discard`.
#[derive(Debug, Args)]
pub struct Named {
    /// The database.
    #[command(flatten)]
    pub at: At,
    /// Which items.
    #[command(flatten)]
    pub filter: Filter,
    /// Every such item, where no filter is given.
    #[arg(long)]
    pub all: bool,
}

impl Named {
    fn which(&self) -> Result<Which> {
        let which = self.filter.which();
        if which == Which::default() && !self.all {
            anyhow::bail!("name the items with --consumer, --tenant or --key, or pass --all");
        }
        Ok(which)
    }
}

/// Runs a `worker` command.
pub async fn run(command: WorkerCommand) -> Result<()> {
    match command {
        WorkerCommand::Run(args) => run_worker(&args).await,
        WorkerCommand::Status(at) => status(&at).await,
        WorkerCommand::Parked(args) => {
            let (client, max) = client_and_limit(&args.at).await?;
            let items = parked(&client, max, &args.filter.which(), args.limit).await?;
            if items.is_empty() {
                println!("nothing is parked");
            }
            for p in items {
                println!(
                    "{}\t{}\t{}\t{}\t{}\tattempts {}\t{}",
                    p.id,
                    if p.stalled { "stalled" } else { "parked" },
                    p.consumer,
                    tenant_name(&p.tenant),
                    p.key,
                    p.attempts,
                    p.last_error.as_deref().unwrap_or("")
                );
            }
            Ok(())
        }
        WorkerCommand::Retry(args) => {
            let which = args.which()?;
            let (client, max) = client_and_limit(&args.at).await?;
            let n = retry(&client, max, &which).await?;
            println!("{n} item(s) put back in the queue");
            Ok(())
        }
        WorkerCommand::Discard(args) => {
            let which = args.which()?;
            let (client, max) = client_and_limit(&args.at).await?;
            let Discarded { removed, kept } = discard(&client, max, &which).await?;
            println!("{removed} parked item(s) removed from the queue");
            if kept > 0 {
                anyhow::bail!(
                    "{kept} stalled item(s) kept: a restriction or a hiding queued them, and \
                     without them the stored reports would name what it hides. The worker goes \
                     on trying them; `worker status` prints why they fail"
                );
            }
            Ok(())
        }
    }
}

/// Prints each queue's lag, and what keeps failing and is not given up.
async fn status(at: &At) -> Result<()> {
    let client = connect(&at.database).await?;
    let farm = farm_of(&client).await?;
    let (store, pipeline) = store_sized(&at.database, &farm, 1)?;
    let max = worker(&pipeline)?.max_attempts;
    let mut cx = store.begin().await?;
    let lag = store.queue_lag(&mut cx, max).await;
    store.rollback(cx).await?;
    let mut lag = lag?;
    // The objects waiting to be destroyed are a queue among them (0126 A39).
    lag.extend(
        triplespace_projections::files::delete_lag(&client, max)
            .await
            .map_err(anyhow::Error::msg)?,
    );
    let stalled = triplespace_api_ingest::composition::stalled(&client).await?;
    let work = triplespace_api_ingest::worker::stalled(&client, max).await?;
    if lag.is_empty() {
        println!("every queue is empty");
    }
    for l in lag {
        println!(
            "{}\t{}\twaiting {}\tstalled {}\tparked {}\toldest {}s",
            l.consumer,
            tenant_name(&l.tenant),
            l.waiting,
            l.stalled,
            l.failed,
            l.oldest_seconds
        );
    }
    // What keeps failing and is not given up (0126 A75).
    for w in work {
        println!(
            "stalled\t{}\t{}\t{} item(s)\tattempts {}\tsince {}s\tnext in {}s\t{}",
            w.consumer,
            tenant_name(&w.tenant),
            w.items,
            w.attempts,
            w.since_seconds,
            w.next_seconds,
            w.error
        );
    }
    // Partitions whose composition has stopped at a record (0083 A11).
    for f in stalled {
        println!(
            "composition stopped\t{}\t{}\t{} at offset {}\tbehind {}\tattempts {}\tsince {}s\t{}",
            tenant_name(&f.tenant),
            f.name,
            f.projection,
            f.offset,
            f.behind,
            f.attempts,
            f.since_seconds,
            f.error
        );
    }
    Ok(())
}

/// A tenant as the commands print it.
fn tenant_name(tenant: &str) -> &str {
    if tenant.is_empty() {
        "(instance)"
    } else {
        tenant
    }
}

/// A connection, and the attempts after which the worker parks an item.
async fn client_and_limit(at: &At) -> Result<(tokio_postgres::Client, u32)> {
    let client = connect(&at.database).await?;
    let farm = farm_of(&client).await?;
    let (_, pipeline) = store_sized(&at.database, &farm, 1)?;
    Ok((client, worker(&pipeline)?.max_attempts))
}

/// Whether any of the worker's queues still holds an item it would apply: one leased by
/// another process counts until that process commits. Parked items do not, nor stalled
/// ones, whose next attempt may be minutes away, nor the queues of consumers this worker
/// does not run. An error reads as nothing waiting, so that `--until-idle` stops rather
/// than spins; the pass that met it reported it.
async fn waiting(store: &PgIngest, worker: &Worker<PgIngest>) -> bool {
    let Ok(mut cx) = store.begin().await else {
        return false;
    };
    let lag = store.queue_lag(&mut cx, worker.max_attempts).await;
    let _ = store.rollback(cx).await;
    lag.is_ok_and(|lag| {
        lag.iter().any(|l| {
            l.waiting > l.stalled && worker.consumers().iter().any(|c| c.name() == l.consumer)
        })
    })
}

/// The worker tasks, until every one stops: with `--until-idle` once no queue holds an
/// item to apply, whichever process holds it, otherwise never, short of a signal.
async fn run_worker(args: &Run) -> Result<()> {
    let database = args.at.database.clone();
    let farm = loop {
        let farm = async { farm_of(&connect(&database).await?).await };
        match farm.await {
            Err(e) if !args.until_idle && refused_for_a_rebuild(&e) => {
                wait_until_whole("worker", &database, &e).await?;
            }
            farm => break farm?,
        }
    };
    let tasks = args.workers.max(1);
    let (store, pipeline) = store_sized(&args.at.database, &farm, tasks + 1)?;
    let worker = std::sync::Arc::new(worker(&pipeline).context("the worker's consumers")?);
    let idle = Duration::from_millis(args.idle_ms);
    eprintln!(
        "worker: {tasks} task(s) over {} queue(s)",
        worker.consumers().len()
    );
    let mut handles = Vec::new();
    for n in 0..tasks {
        let (store, worker, until_idle) = (store.clone(), worker.clone(), args.until_idle);
        let database = database.clone();
        handles.push(tokio::spawn(async move {
            let mut applied = 0usize;
            loop {
                match worker.run_once(&store).await {
                    Ok(ran) => {
                        for f in &ran.failures {
                            eprintln!(
                                "worker {n}: {} for tenant {:?} failed on {} item(s): {}",
                                f.consumer,
                                f.tenant,
                                f.ids.len(),
                                f.error
                            );
                        }
                        applied += ran.applied;
                        if ran.idle() || (until_idle && ran.applied == 0) {
                            // A pass that applied nothing is not an empty queue: another
                            // process's workers (a server's) may hold a tenant's lock or
                            // have leased its items, which stay queued until they commit.
                            if until_idle && !waiting(&store, &worker).await {
                                return applied;
                            }
                            tokio::time::sleep(idle).await;
                        }
                    }
                    Err(e) => {
                        let e = anyhow::Error::from(e);
                        if until_idle {
                            eprintln!("worker {n}: {e}");
                            return applied;
                        }
                        // A rebuild has the views (0013 A134): said once, not at each look.
                        if !refused_for_a_rebuild(&e)
                            || wait_until_whole(&format!("worker {n}"), &database, &e)
                                .await
                                .is_err()
                        {
                            eprintln!("worker {n}: {e}");
                            tokio::time::sleep(idle).await;
                        }
                    }
                }
            }
        }));
    }
    let mut applied = 0usize;
    for h in handles {
        applied += h.await.context("a worker task")?;
    }
    println!("worker: {applied} item(s) applied; the queues are idle");
    Ok(())
}
