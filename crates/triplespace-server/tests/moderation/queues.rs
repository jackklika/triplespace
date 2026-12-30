//! What an erasure takes from the queues (01 §5; 03 §9.6, §9.9; 0126 A57). The battery
//! (`battery.rs`) erases once the worker has caught up, so what waits in a queue at that
//! moment is held here.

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
