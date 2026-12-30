//! What an erasure takes from the queues and the followers' rows (01 §5; 03 §9.9; 0126 A57,
//! A58). The battery (`battery.rs`) erases once the worker has caught up, so what waits in
//! a queue at that moment is held here.

use scatter_projection::Backend as _;

use super::erasure::{drain, erase, record_of};
use super::*;

/// The report projection's waiting rows of the tenant, as `(key, attempts)`.
async fn report_work(db: &tokio_postgres::Client) -> Vec<(String, i32)> {
    db.query(
        "SELECT key, attempts FROM ops.projection_work
         WHERE projection = 'report' AND tenant = $1 ORDER BY id",
        &[&TENANT],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| (r.get(0), r.get(1)))
    .collect()
}

/// The tenant's report entries, one string per row.
async fn entries(db: &tokio_postgres::Client) -> Vec<String> {
    db.query(
        "SELECT concat_ws('|', report, scope, key, sort_value, detail)
         FROM view.report_entry WHERE tenant = $1 ORDER BY 1",
        &[&TENANT],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| r.get(0))
    .collect()
}

/// Writes `text` as the page `title` and gives the revision's ID.
async fn edit(c: &mut Client, token: &str, title: &str, text: &str) -> u64 {
    let e = c
        .api_post(&format!(
            "action=edit&title={}&text={}&token={}",
            enc(title),
            enc(text),
            enc(token)
        ))
        .await;
    e["edit"]["newrevid"]
        .as_u64()
        .unwrap_or_else(|| panic!("{e}"))
}

/// 0126 §2 (A57); 03 §9.6, §9.9: the report projection's rows name the titles and the
/// categories to compute again. An erasure of a page's text finds the tenant's rows as
/// they wait, those a worker gave up on included, and puts one row that computes every
/// report again in their place, so that the queue names nothing only the erased text did.
/// The error a row of any projection keeps can quote what it met, so its text goes too,
/// and that the row failed, and how often, stays. The reports come out as a rebuild makes
/// them.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_waiting_for_the_worker_names_nothing_of_an_erased_text() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice) = instance("queuedreports").await;
    grant(&app, "Alice", "suppress").await;
    let at = alice.csrf().await;
    let db = direct(&database).await;
    triplespace_projections::reports::rebuild(app.pool(), TENANT)
        .await
        .unwrap();
    drain(&database).await;
    let first = edit(
        &mut alice,
        &at,
        "Project:Queued",
        "See [[Project:Zzlink]]. [[Category:Zzcat]]",
    )
    .await;
    edit(&mut alice, &at, "Project:Queued", "Clean.").await;
    // A row the worker gave up on, and one of another projection that failed once, each
    // with an error that quotes the text.
    let parked = db
        .execute(
            "UPDATE ops.projection_work SET attempts = 100, failed_at = now(),
                    last_error = 'reports: no page \"Zzlink\"'
             WHERE projection = 'report' AND tenant = $1 AND key LIKE 'title:%Zzlink'",
            &[&TENANT],
        )
        .await
        .unwrap();
    assert!(
        parked > 0,
        "the link's title waits: {:?}",
        report_work(&db).await
    );
    db.execute(
        "INSERT INTO ops.projection_work
             (projection, tenant, partition, \"offset\", key, attempts, failed_at, last_error)
         VALUES ('entity', $1, 0, 0, 'Q1', 100, now(), 'entity: bad link \"Zzlink\"')",
        &[&TENANT],
    )
    .await
    .unwrap();
    let waiting = report_work(&db).await;
    for named in ["Zzlink", "Zzcat"] {
        assert!(
            waiting.iter().any(|(key, _)| key.contains(named)),
            "{waiting:?}"
        );
    }

    let record = record_of(&mut alice, first).await;
    let r = erase(
        &mut alice,
        record,
        json!({"reason": "privacy", "authority": "ticket:1", "token": at}),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    // Before any worker runs.
    common::held_only(&database, &["Zzlink", "Zzcat"], &[], "after the erasure").await;
    assert_eq!(report_work(&db).await, [("tenant".to_string(), 0)]);
    let failed = db
        .query_one(
            "SELECT attempts, failed_at IS NOT NULL, last_error FROM ops.projection_work
             WHERE projection = 'entity' AND tenant = $1 AND attempts > 0",
            &[&TENANT],
        )
        .await
        .unwrap();
    assert_eq!(failed.get::<_, i32>(0), 100);
    assert!(failed.get::<_, bool>(1));
    assert!(failed.get::<_, Option<String>>(2).is_some());
    drain(&database).await;
    assert_eq!(report_work(&db).await, []);
    let kept = entries(&db).await;
    triplespace_projections::reports::rebuild(app.pool(), TENANT)
        .await
        .unwrap();
    assert_eq!(entries(&db).await, kept, "as a rebuild makes them");
}

/// 0126 §2 (A57): the same while a worker holds the rows. The erasure waits for the worker's
/// unit of work, and a worker that failed and records its error once the erasure is done
/// finds no row of those keys to write it on.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_a_worker_holds_is_taken_by_an_erasure() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice) = instance("heldreports").await;
    grant(&app, "Alice", "suppress").await;
    let at = alice.csrf().await;
    let db = direct(&database).await;
    triplespace_projections::reports::rebuild(app.pool(), TENANT)
        .await
        .unwrap();
    drain(&database).await;
    let first = edit(&mut alice, &at, "Project:Held", "See [[Project:Zzlink]].").await;
    edit(&mut alice, &at, "Project:Held", "Clean.").await;
    let record = record_of(&mut alice, first).await;

    let worker = triplespace_projections::PgBackend::new(app.pool().clone());
    let mut cx = worker.begin().await.unwrap();
    let claimed = worker
        .claim(&mut cx, "report", TENANT, 100, 8)
        .await
        .unwrap();
    assert!(claimed.iter().any(|q| q.work.key.contains("Zzlink")));
    let mut other = Client {
        router: alice.router.clone(),
        cookie: alice.cookie.clone(),
    };
    let body = json!({"reason": "privacy", "authority": "ticket:1", "token": at});
    let erasing = tokio::spawn(async move { erase(&mut other, record, body).await });
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert!(!erasing.is_finished(), "the erasure waits for the worker");
    worker.rollback(cx).await.unwrap();
    let r = erasing.await.unwrap();
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let ids: Vec<u64> = claimed.iter().map(|q| q.id).collect();
    let mut cx = worker.begin().await.unwrap();
    worker
        .fail(&mut cx, &ids, "reports: no page \"Zzlink\"")
        .await
        .unwrap();
    worker.commit(cx).await.unwrap();
    common::held_only(&database, &["Zzlink"], &[], "after the worker's error").await;
    assert_eq!(report_work(&db).await, [("tenant".to_string(), 0)]);
}

/// The rejects a follower's row holds, as text.
async fn open_rejects(db: &tokio_postgres::Client, tenant: &str, name: &str) -> String {
    db.query_one(
        "SELECT coalesce(job::text, '') FROM ops.repo_cursor WHERE tenant = $1 AND name = $2",
        &[&tenant, &name],
    )
    .await
    .unwrap()
    .get(0)
}

/// A follower's jobs with one rejected line each: the day's open job and the day before's,
/// still compacting.
fn jobs_with_rejects(open: &str, closing: &str) -> Value {
    let job = |id: u64, reason: &str| {
        json!({"id": id, "day": 20_000 + id, "counts": {"created": 0, "merged": 0,
               "unchanged": 0, "rejected": 1}, "batches": 1, "rows": 1, "late": 0, "stale": 0,
               "rejected_total": 1, "rejects": [{"line": 1, "reason": reason}]})
    };
    json!({
        "open": job(2, open),
        "closing": {"job": job(1, closing), "partition": 7, "to": 10, "at": 5, "removed": 0},
    })
}

/// 0126 §2 (A58); 0092 §3: the rejects a follower keeps in its row until its day closes go
/// with an erasure, in its unit of work. An erasure in a tenant reaches the rows of the
/// tenant's entity sources, and a takedown in a mirror the row of that mirror's follower;
/// neither reaches the other's, and the counts stand.
#[tokio::test]
async fn an_erasure_takes_the_open_rejects_of_the_followers_it_concerns() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice) =
        instance_mirroring("openrejects", None, vec!["internetdomains".into()]).await;
    // A version of the test's own: the dump's file is named by it, and the tests run at once.
    super::erasure::mirror_sync(
        &database,
        "20261011",
        super::erasure::mirror_dump("Taken down", 71),
        true,
    )
    .await;
    app.work_until_idle(100_000).await.unwrap();
    grant(&app, "Alice", "suppress").await;
    let at = alice.csrf().await;
    let db = direct(&database).await;
    for (tenant, kind, name, open, closing) in [
        ("", "provider", "internetdomains", "Zzmirror1", "Zzmirror2"),
        ("", "provider", "wikidata", "Zzother1", "Zzother2"),
        (TENANT, "source", "lb", "Zzsource1", "Zzsource2"),
    ] {
        db.execute(
            "INSERT INTO ops.repo_cursor (tenant, kind, name, job) VALUES ($1, $2, $3, $4)
             ON CONFLICT (tenant, kind, name) DO UPDATE SET job = EXCLUDED.job",
            &[&tenant, &kind, &name, &jobs_with_rejects(open, closing)],
        )
        .await
        .unwrap();
    }
    let first = edit(&mut alice, &at, "Project:Beside", "First.").await;
    edit(&mut alice, &at, "Project:Beside", "Second.").await;
    let record = record_of(&mut alice, first).await;
    let r = erase(
        &mut alice,
        record,
        json!({"reason": "privacy", "authority": "ticket:1", "token": at}),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let mine = open_rejects(&db, TENANT, "lb").await;
    assert!(!mine.contains("Zzsource"), "{mine}");
    assert!(mine.contains("\"rejected_total\": 1"), "{mine}");
    let theirs = open_rejects(&db, "", "internetdomains").await;
    assert!(
        theirs.contains("Zzmirror1") && theirs.contains("Zzmirror2"),
        "{theirs}"
    );

    let r = alice
        .rest(
            "POST",
            "/entity/XDQ21/mirror/erase",
            Some(json!({"reason": "legal", "authority": "notice:7", "token": at})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let theirs = open_rejects(&db, "", "internetdomains").await;
    assert!(!theirs.contains("Zzmirror"), "{theirs}");
    assert!(theirs.contains("\"rejected_total\": 1"), "{theirs}");
    let other = open_rejects(&db, "", "wikidata").await;
    assert!(
        other.contains("Zzother1") && other.contains("Zzother2"),
        "{other}"
    );
}

/// The clock a follower of [`Paced`] runs by: microseconds added to the present.
static AHEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn paced_now() -> u64 {
    triplespace_cli::common::now() + AHEAD.load(std::sync::atomic::Ordering::SeqCst)
}

/// A source of batches of one rejected change each, that takes an entity of the mirror
/// down while the batch before is written and saved: what a running follower holds in
/// memory is then older than the takedown.
struct Paced {
    client: Client,
    database: String,
    token: String,
    read: u32,
}

impl Paced {
    /// Waits until the follower's row holds `text`.
    async fn saved(&self, text: &str) -> Result<String, scatter_ingest::IngestError> {
        let db = direct(&self.database).await;
        for _ in 0..500 {
            let row = open_rejects(&db, "", "internetdomains").await;
            if row.contains(text) {
                return Ok(row);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Err(scatter_ingest::IngestError::Store(format!(
            "the follower's row never held {text}"
        )))
    }

    async fn take_down(&mut self, id: &str) {
        let body = json!({"reason": "legal", "authority": "notice:7", "token": self.token});
        let path = format!("/entity/{id}/mirror/erase");
        let r = self.client.rest("POST", &path, Some(body)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    }
}

impl scatter_ingest::ChangeSource<triplespace_api_ingest::PgIngest> for Paced {
    type Position = triplespace_api_ingest::follow::Saved;
    type Saver = triplespace_api_ingest::follow::Saver;

    async fn next(
        &mut self,
    ) -> Result<(scatter_ingest::ChangeBatch, Self::Position), scatter_ingest::IngestError> {
        self.read += 1;
        let reject = |reason: &str| scatter_ingest::SyncItem::Rejected {
            upstream_id: "Q90".into(),
            reason: reason.into(),
        };
        let mut batch = scatter_ingest::ChangeBatch::default();
        match self.read {
            1 => batch.items = vec![reject("Zzheld1")],
            // The first line is saved, and in memory; the takedown takes the row's.
            2 => {
                self.saved("Zzheld1").await?;
                self.take_down("XDQ21").await;
                batch.items = vec![reject("Zzheld2")];
            }
            // Read after the takedown: kept, but for what is said of the entity taken
            // down, whose key is held (01 §5.4).
            3 => {
                batch.items = vec![
                    reject("Zzheld3"),
                    scatter_ingest::SyncItem::Rejected {
                        upstream_id: "Q21".into(),
                        reason: "Zzheldkey".into(),
                    },
                ];
            }
            4 => {
                let row = self.saved("Zzheld3").await?;
                assert!(!row.contains("Zzheld1"), "written back: {row}");
                assert!(!row.contains("Zzheldkey"), "a held key's line: {row}");
                // The next takedown comes as the day ends: the lines the follower holds
                // are about to become the day's record of rejected lines.
                self.take_down("XDQ22").await;
                AHEAD.fetch_add(86_400_000_000, std::sync::atomic::Ordering::SeqCst);
                batch.caught_up = true;
            }
            _ => batch.caught_up = true,
        }
        let at = triplespace_api_ingest::follow::Saved::at(paced_now() / 1_000_000);
        Ok((batch, at))
    }

    async fn state(&mut self) -> Result<scatter_ingest::FollowState, scatter_ingest::IngestError> {
        Ok(triplespace_api_ingest::follow::position(
            &direct(&self.database).await,
            "",
            triplespace_api_ingest::follow::KIND_PROVIDER,
            "internetdomains",
        )
        .await?
        .state)
    }

    fn saver(&self) -> Self::Saver {
        triplespace_api_ingest::follow::Saver::new(
            "",
            triplespace_api_ingest::follow::KIND_PROVIDER,
            "internetdomains",
            paced_now,
        )
    }
}

/// 0126 §2 (A58); 0092 A8, A10: a running follower holds its open rejects in memory as
/// well. A takedown while it runs empties its row, and the follower drops its own copy at
/// its next save instead of writing it back, and before the day's close writes it to the
/// log. What it rejects afterwards it keeps, but for a line about the entity taken down,
/// and the day's counts stand.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_follower_drops_the_rejects_an_erasure_took() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice) =
        instance_mirroring("heldrejects", None, vec!["internetdomains".into()]).await;
    super::erasure::mirror_sync(
        &database,
        "20261012",
        super::erasure::mirror_dump("Taken down", 71),
        true,
    )
    .await;
    app.work_until_idle(100_000).await.unwrap();
    grant(&app, "Alice", "suppress").await;
    let token = alice.csrf().await;
    let operator = triplespace_cli::common::farm_at(&database)
        .await
        .unwrap()
        .operator()
        .to_string();
    let mut source = Paced {
        client: Client {
            router: alice.router.clone(),
            cookie: alice.cookie.clone(),
        },
        database: database.clone(),
        token,
        read: 0,
    };
    let out = Box::pin(scatter_ingest::run_follow(
        app.store(),
        app.pipeline(),
        "",
        "internetdomains",
        scatter_ingest::write::Attestation::by(&operator),
        &mut source,
        scatter_providers::Registry::default_registry(),
        paced_now,
        10,
        true,
    ))
    .await
    .unwrap();
    // The line about the held key is no reject: nothing was taken from it.
    assert_eq!(
        (out.batches, out.counts.rejected, out.counts.unchanged),
        (4, 3, 1)
    );
    common::held_only(
        &database,
        &["Zzheld1", "Zzheld2", "Zzheld3", "Zzheldkey"],
        &[],
        "once the day has closed",
    )
    .await;
    let counts: Value = direct(&database)
        .await
        .query_one(
            "SELECT counts FROM view.job WHERE tenant = '' AND status = 'finished'
                AND params->'follow' = 'true'::jsonb",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(counts["rejected"], 3, "{counts}");
}
