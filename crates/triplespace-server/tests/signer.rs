//! The signing worker (01 §4.2; 0006 A74): the log's heads are signed as it grows, by the
//! cadence the instance sets and at once when a job ends, on the public API's role; a
//! process that outlived a rotation of the key signs nothing; and a log that no longer
//! extends what was signed is reported and left. Needs `TRIPLESPACE_TEST_DATABASE_URL`;
//! vacuous without it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use scatter_ingest::write::Attestation;
use tokio_postgres::{Client, Config, NoTls};
use triplespace_cli::log_bundle::{self, Checkpoint, Export, Scope, Signed, Verify, VerifyLevel};
use triplespace_cli::signer::{Signer, run_forever};
use triplespace_cli::{common, instance, key, settings};

const TENANT: &str = "wiki";

fn admin_config() -> Option<Config> {
    let url = std::env::var("TRIPLESPACE_TEST_DATABASE_URL").ok()?;
    Some(url.parse().expect("TRIPLESPACE_TEST_DATABASE_URL parses"))
}

fn skipped() -> bool {
    let skip = admin_config().is_none();
    if skip {
        eprintln!("skipping: TRIPLESPACE_TEST_DATABASE_URL is not set");
    }
    skip
}

async fn fresh_database(name: &str) -> String {
    // This run's own database, so that two runs on one server do not drop each other's.
    let name = &triplespace_db::scratch::name(&format!("tssigner_{name}"));
    let admin = admin_config().expect("checked by the caller");
    let (client, connection) = admin.connect(NoTls).await.expect("connect");
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let _ = client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .await;
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .expect("create database");
    triplespace_db::scratch::drop_at_thread_end(name);
    let url = std::env::var("TRIPLESPACE_TEST_DATABASE_URL").unwrap();
    url.rsplit_once('/')
        .map(|(head, _)| format!("{head}/{name}"))
        .unwrap()
}

/// An instance with its key at `triplespace.key` in a directory of its own.
struct Instance {
    database: String,
    dir: PathBuf,
    key_file: PathBuf,
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Instance {
    async fn new(name: &str) -> Self {
        let database = fresh_database(name).await;
        let dir = std::env::temp_dir().join(format!("tssigner-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pw = dir.join("owner.pw");
        std::fs::write(&pw, "owner-secret-1234\n").unwrap();
        let key_file = dir.join("triplespace.key");
        instance::run(instance::Create {
            database: database.clone(),
            key_file: key_file.clone(),
            tenant: TENANT.into(),
            base: "https://wiki.example".into(),
            name: None,
            farm_slug: "testfarm".into(),
            tenancy: "isolated".into(),
            farm_base: None,
            providers: vec![],
            adopt: None,
            owner: None,
            owner_name: "Owner".into(),
            owner_password_file: Some(pw),
        })
        .await
        .expect("instance create");
        Self {
            database,
            dir,
            key_file,
        }
    }

    async fn client(&self) -> Client {
        common::connect(&self.database).await.unwrap()
    }

    async fn signer(&self, key_file: &Path) -> Signer {
        let farm = common::farm_of(&self.client().await).await.unwrap();
        Signer::new(common::signing_key(key_file).unwrap(), &farm)
    }

    /// Sets a setting of the instance's, or for `Some` the tenant's: a record in the
    /// `config` partition of either, and for the tenant's its authority in the instance's
    /// `log`.
    async fn set(&self, tenant: Option<&str>, key: &str, value: &str) {
        settings::run(settings::Settings::Set(settings::Set {
            at: settings::Where {
                database: self.database.clone(),
                tenant: tenant.map(str::to_string),
                instance: tenant.is_none(),
                key_file: self.key_file.clone(),
            },
            key: key.into(),
            value: value.into(),
            default: false,
            lock: false,
            tenancy: false,
            summary: None,
        }))
        .await
        .expect("settings set");
    }

    /// Each partition's ID, how many records it has and how many are signed, by its tenant
    /// and name, the instance's under the empty tenant.
    async fn partitions(&self) -> BTreeMap<(String, String), (u64, u64, u64)> {
        let client = self.client().await;
        let mut out = BTreeMap::new();
        for r in scatter_log_postgres::registry::all(&client).await.unwrap() {
            let signed = scatter_log_postgres::signer::covered(&client, r.partition)
                .await
                .unwrap();
            let id = (r.tenant.unwrap_or_default(), r.name);
            out.insert(id, (r.partition, r.next_offset, signed));
        }
        out
    }

    /// The names of the `logged` partitions that hold records no checkpoint covers.
    async fn unsigned(&self) -> Vec<String> {
        self.partitions()
            .await
            .into_iter()
            .filter(|(_, (_, size, signed))| signed < size)
            .map(|((tenant, name), _)| format!("{tenant}/{name}"))
            .collect()
    }

    /// The problems `verify` finds in a backup of the instance.
    async fn problems(&self) -> Vec<String> {
        let out = self.dir.join("bundle");
        let _ = std::fs::remove_dir_all(&out);
        log_bundle::export(&Export {
            database: self.database.clone(),
            scope: Scope::Backup,
            tenant: None,
            out: out.clone(),
            without_private: true,
            blobs: None,
            blob_dir: None,
        })
        .await
        .unwrap();
        let reports = log_bundle::verify(&Verify {
            bundle: out,
            level: VerifyLevel::Bodies,
            records: false,
            keys: None,
            blobs: triplespace_cli::blobs::Depth::Presence,
            blob_dir: None,
        })
        .await
        .unwrap();
        reports
            .iter()
            .flat_map(|(p, r)| r.problems.iter().map(|e| format!("{}: {e:?}", p.origin)))
            .collect()
    }
}

/// A batch of one new item, as a job of the tenant's owner.
async fn batch(i: &Instance, label: &str) -> scatter_ingest::BatchOutcome {
    let client = i.client().await;
    let farm = common::farm_of(&client).await.unwrap();
    let owner: String = client
        .query_one(
            "SELECT actor_key FROM view.membership WHERE \"group\" = 'owner' LIMIT 1",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let (store, pipeline) = common::store(&i.database, &farm).unwrap();
    let text = format!(
        r#"{{"job":{{"source":"test","graph":"local","atomic":true}}}}
{{"op":"create","ref":"$w1","entity":{{"type":"item","id":"$w1","labels":{{"en":{{"language":"en","value":"{label}"}}}},"claims":{{}}}}}}
"#
    );
    scatter_ingest::run_batch(
        &store,
        &pipeline,
        TENANT,
        Attestation::by(&owner),
        &text,
        &scatter_wikibase_changeset::ProviderOrder::default(),
        scatter_providers::Registry::default_registry(),
        common::now(),
    )
    .await
    .unwrap()
}

// 01 §4.2; 0006 A34, A74: a pass signs what is due by the instance's settings, holding no
// more than the public API's role may.
#[tokio::test]
async fn the_log_is_signed_as_it_grows() {
    if skipped() {
        return;
    }
    let i = Instance::new("cadence").await;
    let mut worker = i.signer(&i.key_file).await;
    let mut client = i.client().await;
    client.batch_execute("SET ROLE ts_server").await.unwrap();
    let none = BTreeSet::new();

    // An operator's act on the tenant, which gives both `log` partitions a first record: a
    // partition never signed is due at once.
    i.set(Some(TENANT), "challenge.bits", "18").await;
    let unsigned = i.unsigned().await;
    assert!(
        unsigned.contains(&"wiki/config".to_string()),
        "{unsigned:?}"
    );
    let (signed, problems) = worker.pass(&mut client, &none).await.unwrap();
    assert_eq!(signed.checkpoints, unsigned.len(), "{unsigned:?}");
    assert!(problems.is_empty(), "{problems:?}");
    assert!(i.unsigned().await.is_empty());

    // What is written within the interval waits for it, unless a job that wrote it ends.
    i.set(Some(TENANT), "challenge.bits", "17").await;
    let grown = i.unsigned().await;
    assert!(grown.contains(&"wiki/config".to_string()), "{grown:?}");
    let (signed, _) = worker.pass(&mut client, &none).await.unwrap();
    assert_eq!(signed, Signed::default(), "a minute has not passed");
    let config = i.partitions().await[&(TENANT.to_string(), "config".to_string())].0;
    // One it does not have, too: a tenant may be erased before it is signed.
    let asked = BTreeSet::from([config, 0xdead_beef]);
    let (signed, problems) = worker.pass(&mut client, &asked).await.unwrap();
    assert_eq!((signed.checkpoints, problems.len()), (1, 0));
    assert!(!i.unsigned().await.contains(&"wiki/config".to_string()));
    let (signed, problems) = worker.sign_all(&mut client, &[0xdead_beef]).await.unwrap();
    assert_eq!((signed, problems.len()), (Signed::default(), 0));

    // N, then T, as the instance sets them.
    i.set(None, "integrity.checkpoint_records", "1").await;
    worker.pass(&mut client, &none).await.unwrap();
    assert!(i.unsigned().await.is_empty(), "after one record");
    i.set(None, "integrity.checkpoint_records", "4096").await;
    let (signed, _) = worker.pass(&mut client, &none).await.unwrap();
    assert_eq!(signed, Signed::default());
    i.set(None, "integrity.checkpoint_interval", "PT0S").await;
    worker.pass(&mut client, &none).await.unwrap();
    assert!(i.unsigned().await.is_empty(), "after no time");

    assert_eq!(i.problems().await, Vec::<String>::new());
}

// 01 §4.2; 0006 A36, A74: the heads a job leaves are signed when it ends, not when their
// cadence comes, and a job's unit of work that rolls back asks for nothing.
#[tokio::test]
async fn the_end_of_a_job_is_signed_at_once() {
    if skipped() {
        return;
    }
    let i = Instance::new("jobs").await;
    // So that nothing here is signed by the cadence once it has its first checkpoint.
    i.set(None, "integrity.checkpoint_interval", "PT1H").await;
    let farm = common::farm_of(&i.client().await).await.unwrap();
    let running = tokio::spawn(run_forever(
        i.database.clone(),
        common::signing_key(&i.key_file).unwrap(),
        farm,
    ));
    let settled = async |what: &str| {
        for _ in 0..100 {
            if i.unsigned().await.is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{what}: {:?} unsigned after 10 seconds", i.unsigned().await);
    };
    // The first batch gives every partition it writes a first checkpoint.
    batch(&i, "One").await;
    settled("the first batch").await;
    let before = i.partitions().await;
    batch(&i, "Two").await;
    settled("the second batch").await;
    let after = i.partitions().await;
    for name in ["local", "log"] {
        let of = (TENANT.to_string(), name.to_string());
        assert!(after[&of].2 > before[&of].2, "`{name}` was signed again");
    }
    // What no job wrote waits.
    i.set(Some(TENANT), "challenge.bits", "17").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(i.unsigned().await.contains(&"wiki/config".to_string()));
    running.abort();
    assert_eq!(i.problems().await, Vec::<String>::new());
}

// 01 §4.3; 0006 A70, A74: a process still running with the key a rotation replaced signs
// nothing with it.
#[tokio::test]
async fn a_signer_that_outlived_a_rotation_signs_nothing() {
    if skipped() {
        return;
    }
    let i = Instance::new("rotated").await;
    let mut old = i.signer(&i.key_file).await;
    let new_key = i.dir.join("new.key");
    key::rotate(&key::Rotate {
        database: i.database.clone(),
        key_file: i.key_file.clone(),
        new_key_file: new_key.clone(),
    })
    .await
    .unwrap();
    let mut client = i.client().await;
    let none = BTreeSet::new();
    let unsigned = i.unsigned().await;
    let refused = old.pass(&mut client, &none).await.unwrap_err();
    assert!(
        format!("{refused:#}").contains("ts-instance-key-rotated"),
        "{refused:#}"
    );
    assert_eq!(i.unsigned().await, unsigned);
    let mut new = i.signer(&new_key).await;
    new.pass(&mut client, &none).await.unwrap();
    assert!(i.unsigned().await.is_empty());
    assert_eq!(i.problems().await, Vec::<String>::new());
}

// 01 §4.2; 0006 A74: a log that no longer extends its checkpoint is reported, once a
// minute, and the others are signed.
#[tokio::test]
async fn a_rewritten_log_is_left_and_the_rest_signed() {
    if skipped() {
        return;
    }
    let i = Instance::new("rewritten").await;
    let mut worker = i.signer(&i.key_file).await;
    let mut client = i.client().await;
    let none = BTreeSet::new();
    worker.pass(&mut client, &none).await.unwrap();
    let config = i.partitions().await[&(TENANT.to_string(), "config".to_string())].0;
    client
        .batch_execute(&format!(
            "ALTER TABLE log.merkle_node DISABLE TRIGGER append_only_update;
             UPDATE log.merkle_node SET hash = sha256(hash) WHERE partition = {} AND level > 0;
             ALTER TABLE log.merkle_node ENABLE TRIGGER append_only_update",
            scatter_log_postgres::ids::partition_to_db(config)
        ))
        .await
        .unwrap();
    i.set(Some(TENANT), "challenge.bits", "17").await;
    i.set(None, "integrity.checkpoint_interval", "PT0S").await;
    let (signed, problems) = worker.pass(&mut client, &none).await.unwrap();
    assert!(signed.checkpoints > 0);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("partition `config` of `wiki`")
            && problems[0].contains("does not extend its checkpoint"),
        "{problems:?}"
    );
    assert_eq!(i.unsigned().await, ["wiki/config"]);
    let again = worker.pass(&mut client, &none).await.unwrap();
    assert_eq!(again, (Signed::default(), vec![]), "not at every look");
    let refused = log_bundle::checkpoint(&Checkpoint {
        database: i.database.clone(),
        key_file: i.key_file.clone(),
        tenant: None,
    })
    .await
    .unwrap_err();
    assert!(
        format!("{refused:#}").contains("`config` of `wiki`"),
        "{refused:#}"
    );
}
