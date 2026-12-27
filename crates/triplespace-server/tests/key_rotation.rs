//! Rotating the instance key (01 §4.3; 08 §2.2, §8.6; 0006 A54): `triplespace key rotate`
//! extends the instance's chain and every tenant's, a checkpoint signed before it still
//! verifies, `triplespace checkpoint` signs only with the new key, and a bundle of the
//! whole instance verifies across the rotation. Nothing breaks a chain (0006 A70): not two
//! rotations at once, not a provisioner that outlived one, not a tenant that is frozen
//! (08 §6.3; 0111 A4).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt as _;
use scatter_integrity::checkpoint::SignedCheckpoint;
use scatter_integrity::keys::KeyChain;
use scatter_log::record::Record;
use tokio_postgres::{Config, NoTls};
use tower::ServiceExt as _;
use triplespace_accounts::Secret;
use triplespace_api_action::{App, Config as ServerConfig, Mode, router_with};
use triplespace_cli::{common, instance, key, log_bundle, provision, restore, tenant};

const DB: &str = "tskeyrotation_test";
const HOST: &str = "librarybase.org";
const TENANT: &str = "lbwiki";

fn admin_config() -> Option<Config> {
    let url = std::env::var("TRIPLESPACE_TEST_DATABASE_URL").ok()?;
    Some(url.parse().expect("TRIPLESPACE_TEST_DATABASE_URL parses"))
}

async fn fresh_database(name: &str) -> String {
    // This run's own database, so that two runs on one server do not drop each other's.
    let db = &triplespace_db::scratch::name(&format!("{DB}_{name}"));
    let (client, connection) = admin_config()
        .unwrap()
        .connect(NoTls)
        .await
        .expect("connect");
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let _ = client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"))
        .await;
    client
        .batch_execute(&format!("CREATE DATABASE {db}"))
        .await
        .expect("create database");
    triplespace_db::scratch::drop_at_thread_end(db);
    let url = std::env::var("TRIPLESPACE_TEST_DATABASE_URL").unwrap();
    url.rsplit_once('/')
        .map(|(head, _)| format!("{head}/{db}"))
        .unwrap()
}

/// `GET path` at the tenant's base: the status and the body's bytes.
async fn get(router: &Router, path: &str) -> (StatusCode, Vec<u8>) {
    let mut req = Request::builder()
        .uri(path)
        .header(header::HOST, HOST)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([203, 0, 113, 9], 50000))));
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec())
}

/// The key chain `/.well-known/tlog/keys` serves.
async fn served_chain(router: &Router) -> KeyChain {
    let (status, seq) = get(router, "/.well-known/tlog/keys").await;
    assert_eq!(status, StatusCode::OK);
    let mut records = Vec::new();
    let mut left = seq.as_slice();
    while !left.is_empty() {
        let (v, used) = scatter_log::cbor::decode_prefix(left).unwrap();
        records.push(Record::from_value(&v).unwrap());
        left = &left[used..];
    }
    KeyChain::from_records(&records).expect("the served chain verifies")
}

/// The tenant's latest `config` checkpoint, as served.
async fn config_checkpoint(router: &Router) -> SignedCheckpoint {
    let (status, note) = get(router, "/.well-known/tlog/config/checkpoint").await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&note));
    SignedCheckpoint::parse(&note).unwrap()
}

/// An instance and its own directory, with its key at `old.key` there.
async fn fresh_instance(name: &str) -> (String, PathBuf, PathBuf) {
    let database = fresh_database(name).await;
    let dir = std::env::temp_dir().join(format!("tskeyrotation-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pw = dir.join("owner.pw");
    std::fs::write(&pw, "owner-secret-1234\n").unwrap();
    let old_key = dir.join("old.key");
    instance::run(instance::Create {
        database: database.clone(),
        key_file: old_key.clone(),
        tenant: TENANT.into(),
        base: format!("https://{HOST}"),
        name: Some("Library Base".into()),
        farm_slug: "testfarm".into(),
        tenancy: "isolated".into(),
        farm_base: None,
        providers: vec![],
        adopt: None,
        owner: Some(7),
        owner_name: "Alice".into(),
        owner_password_file: Some(pw),
    })
    .await
    .expect("instance create");
    (database, dir, old_key)
}

/// A provisioner holding the key of `key_file`, as `triplespace provision` holds it from
/// its start.
async fn provisioner(database: &str, key_file: &Path) -> provision::Provisioner {
    let db = common::connect(database).await.unwrap();
    provision::Provisioner {
        database: database.into(),
        accounts_database: database.into(),
        key: tenant::current_key(&db, key_file).await.unwrap(),
        auth_base: Some("https://auth.example".into()),
    }
}

/// Files a request for the owner's account.
async fn request(database: &str, ask: &provision::Ask) {
    let db = common::connect(database).await.unwrap();
    let owner = format!("{}:7", common::issuer_of(&db, TENANT).await.unwrap());
    provision::file(database, &owner, ask, None).await.unwrap();
}

/// A request for the tenant `slug`.
fn creation(slug: &str) -> provision::Ask {
    provision::Ask {
        slug: slug.into(),
        base: format!("https://{slug}.example"),
        name: Some(slug.into()),
        owner_name: "Owner".into(),
        ..Default::default()
    }
}

/// The arguments that rotate from `key_file` to `new_key_file`.
fn rotation(database: &str, key_file: &Path, new_key_file: &Path) -> key::Rotate {
    key::Rotate {
        database: database.into(),
        key_file: key_file.to_path_buf(),
        new_key_file: new_key_file.to_path_buf(),
    }
}

/// How many keys the chain of a `config` partition holds, the instance's for `None`.
async fn chain_length(database: &str, tenant: Option<&str>) -> usize {
    let db = common::connect(database).await.unwrap();
    let keys = triplespace_rdf::bundle::key_records(&db, tenant)
        .await
        .unwrap();
    KeyChain::from_records(&keys)
        .expect("the chain verifies")
        .keys()
        .len()
}

/// Backs the whole instance up to `out` and verifies the bundle, every chain included.
async fn backup_is_clean(database: &str, out: &Path) {
    log_bundle::export(&log_bundle::Export {
        database: database.into(),
        scope: log_bundle::Scope::Backup,
        tenant: None,
        out: out.to_path_buf(),
        without_private: true,
        blobs: None,
        blob_dir: None,
    })
    .await
    .unwrap();
    let reports = log_bundle::verify(&log_bundle::Verify {
        bundle: out.to_path_buf(),
        level: log_bundle::VerifyLevel::Bodies,
        records: false,
        keys: None,
        blobs: triplespace_cli::blobs::Depth::Presence,
        blob_dir: None,
    })
    .await
    .unwrap();
    for (p, r) in &reports {
        assert!(r.is_clean(), "{}: {:?}", p.origin, r.problems);
    }
}

/// Appends a record to a partition of `tenant` as the database's owner, past every check
/// but the database's own; the error's text when it is refused.
async fn append(
    database: &str,
    tenant: &str,
    graph: &str,
    payload_type: &str,
    key: &str,
) -> Result<u64, String> {
    let db = common::connect(database).await.unwrap();
    let id: i64 = db
        .query_one(
            "SELECT partition FROM log.partition WHERE tenant = $1 AND name = $2",
            &[&tenant, &graph],
        )
        .await
        .unwrap()
        .get(0);
    let actor = format!("{}:1", common::issuer_of(&db, tenant).await.unwrap());
    let draft = common::draft(
        payload_type,
        key,
        &serde_json::json!({"probe": true}),
        &actor,
        None,
        common::now(),
    )
    .unwrap();
    // Rolled back whatever happens: only the answer is wanted.
    db.batch_execute("BEGIN").await.unwrap();
    let r = scatter_log_postgres::log::append(
        &db,
        scatter_log_postgres::ids::partition_from_db(id),
        draft,
        &*triplespace_projections::attestors::Rules::shared(),
    )
    .await;
    db.batch_execute("ROLLBACK").await.unwrap();
    r.map(|a| a.offset).map_err(|e| format!("{e:?}"))
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn the_instance_key_rotates() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, dir, old_key) = fresh_instance("rotates").await;
    let new_key = dir.join("new.key");
    let app = App::new(
        triplespace_db::scratch::pools(&database, 4),
        Secret::derive(&[7u8; 32]),
        ServerConfig {
            mode: Mode::Production,
            trusted_proxies: vec![],
            dev_tenant: None,
            farm: triplespace_cli::common::farm_at(&database).await.unwrap(),
            auth_base: None,
            generator: "Triplespace test".into(),
            version: None,
        },
    )
    .unwrap();
    let router = router_with(app, triplespace_api_rest::routes());
    let checkpoint = |key_file: &std::path::Path| log_bundle::Checkpoint {
        database: database.clone(),
        key_file: key_file.to_path_buf(),
        tenant: None,
    };
    let rotate = |key_file: &Path, new_key_file: &Path| rotation(&database, key_file, new_key_file);

    // Before: one key, and a checkpoint under it.
    assert!(
        log_bundle::checkpoint(&checkpoint(&old_key))
            .await
            .unwrap()
            .checkpoints
            > 0
    );
    let origin = format!("{HOST}/log/config");
    let before = config_checkpoint(&router).await;
    let chain = served_chain(&router).await;
    assert_eq!(chain.keys().len(), 1);

    // The rotation: the instance's chain and the tenant's both take the new key.
    let rotated = key::rotate(&rotate(&old_key, &new_key)).await.unwrap();
    assert_eq!(rotated.tenants, [TENANT.to_string()]);
    assert!(new_key.exists(), "the new key is written");
    let chain = served_chain(&router).await;
    assert_eq!(chain.keys().len(), 2, "the tenant's chain is extended");
    assert_eq!(chain.current().unwrap().entry.key_id, rotated.key_id);
    // A checkpoint signed before the rotation still verifies, under the old key.
    before.verify(&origin, &chain.verifiers(&origin)).unwrap();

    // The old key no longer signs or rotates; the new one does.
    let refused = log_bundle::checkpoint(&checkpoint(&old_key))
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("not the instance's current key"),
        "{refused:#}"
    );
    let again = key::rotate(&rotate(&old_key, &dir.join("third.key")))
        .await
        .unwrap_err();
    assert!(
        again.to_string().contains("not the instance's current key"),
        "{again:#}"
    );
    let exists = key::rotate(&rotate(&new_key, &old_key)).await.unwrap_err();
    assert!(exists.to_string().contains("exists"), "{exists:#}");
    assert!(
        log_bundle::checkpoint(&checkpoint(&new_key))
            .await
            .unwrap()
            .checkpoints
            > 0
    );
    let after = config_checkpoint(&router).await;
    assert!(after.checkpoint.size > before.checkpoint.size);
    after.verify(&origin, &chain.verifiers(&origin)).unwrap();

    // A bundle of the whole instance verifies across the rotation, every chain included.
    backup_is_clean(&database, &dir.join("bundle")).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// 01 §4.3; 0006 A70: of two rotations at once one is written and the other is refused,
/// so that the chain has one record signed by each key, and still verifies.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_rotations_at_once_leave_one_chain() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, dir, old_key) = fresh_instance("twice").await;
    let files = [dir.join("a.key"), dir.join("b.key")];
    let runs = files.clone().map(|new| {
        let (database, old) = (database.clone(), old_key.clone());
        tokio::spawn(async move { key::rotate(&rotation(&database, &old, &new)).await })
    });
    let mut won = Vec::new();
    for (run, file) in runs.into_iter().zip(&files) {
        match run.await.unwrap() {
            Ok(_) => won.push(file),
            Err(e) => {
                let e = format!("{e:#}");
                assert!(e.contains("ts-instance-key-rotated"), "{e}");
                assert!(!file.exists(), "the refused rotation writes no key file");
            }
        }
    }
    assert_eq!(won.len(), 1, "one rotation is written");
    assert_eq!(chain_length(&database, None).await, 2);
    assert_eq!(chain_length(&database, Some(TENANT)).await, 2);
    // The chain goes on from the one that was written.
    key::rotate(&rotation(&database, won[0], &dir.join("c.key")))
        .await
        .unwrap();
    assert_eq!(chain_length(&database, None).await, 3);
    backup_is_clean(&database, &dir.join("bundle")).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// 01 §4.3; 0006 A70: a provisioner still running with the key a rotation replaced signs
/// nothing: the request it would have carried out waits for one with the current key.
#[tokio::test(flavor = "multi_thread")]
async fn a_provisioner_that_outlived_a_rotation_is_refused() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, dir, old_key) = fresh_instance("outlived").await;
    let outlived = provisioner(&database, &old_key).await;
    let new_key = dir.join("new.key");
    key::rotate(&rotation(&database, &old_key, &new_key))
        .await
        .unwrap();
    request(&database, &creation("beta")).await;
    let refused = format!("{:#}", outlived.pass().await.unwrap_err());
    assert!(refused.contains("ts-instance-key-rotated"), "{refused}");
    // Past the first check too, as when the rotation comes between it and the unit of
    // work: the key is checked again under the lock.
    let db = common::connect(&database).await.unwrap();
    let held = tenant::transaction(&db, async {
        Ok(triplespace_api_ingest::instance_act::hold_key(&db, &outlived.key).await?)
    })
    .await;
    assert!(held.is_err(), "the old key is not held");

    let current = provisioner(&database, &new_key).await;
    let done = current.pass().await.unwrap();
    assert_eq!(done.len(), 1, "the request was still pending");
    assert_eq!(chain_length(&database, Some("beta")).await, 1);
    // The new tenant's chain takes the next rotation, and everything verifies.
    let rotated = key::rotate(&rotation(&database, &new_key, &dir.join("third.key")))
        .await
        .unwrap();
    assert_eq!(rotated.tenants.len(), 2);
    assert_eq!(chain_length(&database, Some("beta")).await, 2);
    backup_is_clean(&database, &dir.join("bundle")).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// 01 §4.3; 0006 A70: a rotation is refused, before anything is written, while a tenant's
/// chain does not end at the key it would sign with.
#[tokio::test(flavor = "multi_thread")]
async fn a_rotation_is_refused_when_a_tenants_chain_is_behind() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, dir, old_key) = fresh_instance("behind").await;
    let (new_key, third) = (dir.join("new.key"), dir.join("third.key"));
    key::rotate(&rotation(&database, &old_key, &new_key))
        .await
        .unwrap();
    // The tenant's copy of the rotation is lost in the database.
    let db = common::connect(&database).await.unwrap();
    let n = db
        .execute(
            "DELETE FROM log.record r USING log.partition p
             WHERE p.partition = r.partition AND p.name = 'config' AND p.tenant = $1
               AND r.\"offset\" = (SELECT max(\"offset\") FROM log.record
                                 WHERE partition = p.partition AND key LIKE 'key:%')",
            &[&TENANT],
        )
        .await
        .unwrap();
    assert_eq!(n, 1);
    let refused = format!(
        "{:#}",
        key::rotate(&rotation(&database, &new_key, &third))
            .await
            .unwrap_err()
    );
    assert!(refused.contains(TENANT), "{refused}");
    assert!(refused.contains("Nothing was written"), "{refused}");
    assert!(!third.exists());
    assert_eq!(chain_length(&database, None).await, 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 08 §6.3; 0111 A4: a frozen tenant and a deleted one take the rotation's `key:` record
/// and nothing else, and 0103 A19: a restored backup freezes them again.
#[tokio::test(flavor = "multi_thread")]
async fn frozen_tenants_take_the_rotation_and_stay_frozen_when_restored() {
    use scatter_log::registry::PAYLOAD_CONFIG;
    use triplespace_api_ingest::tenant_requests::act;
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, dir, old_key) = fresh_instance("frozen").await;
    let holder = provisioner(&database, &old_key).await;
    request(&database, &creation("beta")).await;
    request(&database, &creation("gamma")).await;
    assert_eq!(holder.pass().await.unwrap().len(), 2);
    request(&database, &provision::Ask::on(act::FREEZE, "beta")).await;
    request(&database, &provision::Ask::on(act::DELETE, "gamma")).await;
    assert_eq!(holder.pass().await.unwrap().len(), 2);

    let new_key = dir.join("new.key");
    let rotated = key::rotate(&rotation(&database, &old_key, &new_key))
        .await
        .unwrap();
    assert_eq!(rotated.tenants.len(), 3, "{:?}", rotated.tenants);
    for slug in [TENANT, "beta", "gamma"] {
        assert_eq!(chain_length(&database, Some(slug)).await, 2, "{slug}");
    }
    let bundle = dir.join("bundle");
    backup_is_clean(&database, &bundle).await;
    let restored = fresh_database("frozen_restored").await;
    restore::restore(&restore::Restore {
        database: restored.clone(),
        bundle,
        shares: vec![],
        without_private: true,
        blob_dir: None,
    })
    .await
    .unwrap();

    for (which, url) in [("the instance", &database), ("the restored one", &restored)] {
        for slug in ["beta", "gamma"] {
            for (graph, payload, key) in [
                ("local", "scatter:v0/other", "probe"),
                ("config", PAYLOAD_CONFIG, "setting:probe"),
                // A key's name is not enough: elsewhere, or as another payload type.
                ("local", PAYLOAD_CONFIG, "key:probe"),
                ("config", "scatter:v0/other", "key:probe"),
            ] {
                let refused = append(url, slug, graph, payload, key).await.unwrap_err();
                assert!(
                    refused.contains("TSFRZ") || refused.contains("ts-tenant-frozen"),
                    "{which}, {slug}, {graph}, {key}: {refused}"
                );
            }
        }
        append(url, TENANT, "local", "scatter:v0/other", "probe")
            .await
            .unwrap_or_else(|e| panic!("{which}: a tenant that is not frozen takes writes: {e}"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
