//! What the log keeps to under load and damage (01 §2.5, §8.2): revision IDs rise with
//! the offsets of a partition however many write at once (0015 A78), and a backup of a
//! partition the database has damaged is refused rather than finished (0103 A19).

use super::*;

/// 01 §2.5; 0015 A78: many edits at once, none naming its base, of one item and of foreign
/// entities each writer edits first. A later record never has a lower revision ID, and a
/// key has one page ID.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revision_ids_rise_with_the_offsets() {
    use scatter_ingest::write::{Attestation, Request, write_operation};
    use scatter_projection::Backend as _;
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice) =
        instance_mirroring("revids", None, vec!["internetdomains".into()]).await;
    let token = enc(&alice.csrf().await);
    let data = enc(r#"{"labels":{"en":{"language":"en","value":"An item"}}}"#);
    let made = alice
        .api_post(&format!(
            "action=wbeditentity&new=item&data={data}&token={token}"
        ))
        .await;
    let item = made["entity"]["id"].as_str().expect("an item").to_string();
    let farm = triplespace_cli::common::farm_at(&database).await.unwrap();
    let (store, pipeline) = triplespace_cli::common::store_sized(&database, &farm, 8).unwrap();
    let shared = std::sync::Arc::new((store, pipeline));
    let writers: Vec<_> = (0..6)
        .map(|w| {
            let (shared, item) = (shared.clone(), item.clone());
            tokio::spawn(async move {
                let (store, pipeline) = &*shared;
                let registry = scatter_providers::Registry::default_registry();
                for n in 0..25 {
                    for id in [item.clone(), format!("XDQ{}", 1000 + n)] {
                        let op = serde_json::from_value(
                            json!({"op": "add", "id": id, "labels": {"de": format!("{w} {n}")}}),
                        )
                        .unwrap();
                        let request = Request::new(
                            TENANT,
                            Attestation::by("local:7"),
                            triplespace_api_action::edit::now_micros(),
                        );
                        let mut cx = store.begin().await.unwrap();
                        write_operation(store, pipeline, &mut cx, &request, &op, registry)
                            .await
                            .unwrap();
                        store.commit(cx).await.unwrap();
                    }
                }
            })
        })
        .collect();
    for w in writers {
        w.await.unwrap();
    }
    let db = direct(&database).await;
    let row = db
        .query_one(
            "SELECT count(*), count(*) FILTER (WHERE revid <= before) FROM (
               SELECT r.revid, lag(r.revid) OVER (ORDER BY r.\"offset\") AS before
               FROM log.record r JOIN log.partition p USING (partition)
               WHERE p.name = 'local' AND p.tenant = $1 AND r.revid IS NOT NULL) x",
            &[&TENANT],
        )
        .await
        .unwrap();
    let (records, fell): (i64, i64) = (row.get(0), row.get(1));
    assert!(records >= 6 * 25 * 2, "{records} records");
    assert_eq!(fell, 0, "revision IDs that fell, of {records}");
    let split = db
        .query(
            "SELECT r.key FROM log.record r JOIN log.partition p USING (partition)
             WHERE p.name = 'local' AND p.tenant = $1
             GROUP BY r.key HAVING count(DISTINCT r.page_id) > 1",
            &[&TENANT],
        )
        .await
        .unwrap();
    assert!(split.is_empty(), "{} keys with two page IDs", split.len());
}

/// 01 §8.2; 0103 A19: a header damaged in the database, which no checkpoint covers yet,
/// stops the backup, which names the partition and leaves no finished bundle.
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_of_a_damaged_partition_is_refused() {
    use triplespace_cli::log_bundle;
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice) = instance("damaged").await;
    let token = enc(&alice.csrf().await);
    let data = enc(r#"{"labels":{"en":{"language":"en","value":"An item"}}}"#);
    let made = alice
        .api_post(&format!(
            "action=wbeditentity&new=item&data={data}&token={token}"
        ))
        .await;
    let id = made["entity"]["id"].as_str().expect("an item").to_string();
    let db = direct(&database).await;
    let row = db
        .query_one(
            "SELECT r.partition, r.\"offset\", r.header
             FROM log.record r JOIN log.partition p USING (partition)
             WHERE p.name = 'local' AND p.tenant = $1 AND r.key = $2",
            &[&TENANT, &id],
        )
        .await
        .unwrap();
    let (partition, offset): (i64, i64) = (row.get(0), row.get(1));
    let mut header = scatter_log::header::Header::decode(row.get(2)).unwrap();
    let out = std::env::temp_dir().join(format!("tsdamaged-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let export = log_bundle::Export {
        database: database.clone(),
        scope: log_bundle::Scope::Backup,
        tenant: None,
        out: out.clone(),
        without_private: true,
        blobs: None,
        blob_dir: None,
    };
    log_bundle::export(&export)
        .await
        .expect("a backup of a sound log");
    std::fs::remove_dir_all(&out).unwrap();

    // Damage to the storage, which the triggers that refuse an update (0013 A126) do not
    // see: the owner sets them aside.
    header.appended_at += 1;
    db.batch_execute("ALTER TABLE log.record DISABLE TRIGGER append_only_update")
        .await
        .unwrap();
    let n = db
        .execute(
            "UPDATE log.record SET header = $3 WHERE partition = $1 AND \"offset\" = $2",
            &[&partition, &offset, &header.encode()],
        )
        .await
        .unwrap();
    assert_eq!(n, 1);
    db.batch_execute("ALTER TABLE log.record ENABLE TRIGGER append_only_update")
        .await
        .unwrap();
    let refused = format!("{:#}", log_bundle::export(&export).await.unwrap_err());
    let id = scatter_log_postgres::ids::partition_from_db(partition);
    assert!(
        refused.contains("is damaged in the log") && refused.contains(&format!("{id:#018x}")),
        "{refused}"
    );
    assert!(
        scatter_integrity::bundle::Bundle::open(&out).is_err(),
        "no finished bundle is left"
    );
    let _ = std::fs::remove_dir_all(&out);
}
