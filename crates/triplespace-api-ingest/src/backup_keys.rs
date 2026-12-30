//! The backup key set's record (0103 A3, A5): a `config` record of kind `backup-keys`,
//! code `set`, in the instance `config` partition, holding the keys' public halves and the
//! threshold. The instance's `owner` registers or replaces it (`PUT /backup-keys`, the
//! instance right `ts-backup-keys`), or, on an instance with no owner account, the operator
//! through `triplespace backup-key register`. A new set applies to the backups made after
//! it; each backup names the record's offset, so an older backup keeps the set it was made
//! under.

use scatter_ingest::IngestError;
use scatter_integrity::backup_key::KeySet;
use scatter_log::body::Body;
use scatter_log::cbor::Value;
use scatter_log::header::CONFIG_PARTITION;
use scatter_log::registry::{PAYLOAD_CONFIG, config_key};
use scatter_log::store::Draft;
use scatter_log_postgres::PgClient;
use scatter_projection::{Budget, Pipeline};
use tokio_postgres::GenericClient;

use crate::PgIngest;
use triplespace_projections::{PgCx, common};

/// The record's kind.
pub const KIND: &str = "backup-keys";

/// The record's code: one set at a time.
pub const CODE: &str = "set";

/// The set in force, with the offset of the record that registered it, which a backup
/// names, and who registered it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// The set.
    pub set: KeySet,
    /// The offset of its record in the instance `config` partition.
    pub offset: u64,
    /// The actor whose record it is.
    pub actor: String,
}

/// The set in force, or `None` when none has been registered: the newest of its records
/// that still has its content, read from the log, since a backup is made whatever state the
/// views are in (0013 A133).
///
/// # Errors
///
/// The store's, or a record whose content is not a set.
pub async fn current<C: PgClient>(client: &C) -> Result<Option<Registered>, String> {
    let records =
        scatter_log_postgres::log::read_by_key(client, CONFIG_PARTITION, &config_key(KIND, CODE))
            .await
            .map_err(|e| e.to_string())?;
    let Some((offset, record)) = records
        .into_iter()
        .rev()
        .find(|(_, r)| !r.body().content().is_erased())
    else {
        return Ok(None);
    };
    let Some(config) = common::content(&record)? else {
        return Ok(None);
    };
    Ok(Some(Registered {
        set: KeySet::from_json(&common::to_jsonb(&config)).map_err(|e| e.to_string())?,
        offset,
        actor: common::attested(&record).actor.unwrap_or_default(),
    }))
}

/// Whether the instance has an owner account: a member of the primary tenant's `owner`
/// group (0046 §1). Without one, the operator registers the set through the command line.
///
/// # Errors
///
/// The store's.
pub async fn has_owner<C: GenericClient>(client: &C) -> Result<bool, String> {
    let Some(primary) = triplespace_projections::tenants::primary(client)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(false);
    };
    triplespace_projections::queries::actors::has_owner(client, &primary)
        .await
        .map_err(|e| e.to_string())
}

/// Appends the record that registers `set`, as `actor`, in the caller's unit of work, and
/// returns its offset.
///
/// # Errors
///
/// The store's or a projection's.
pub async fn register(
    store: &PgIngest,
    pipeline: &Pipeline<PgIngest>,
    cx: &mut PgCx,
    set: &KeySet,
    actor: &str,
    comment: Option<&str>,
    now: u64,
) -> Result<u64, IngestError> {
    let draft = Draft {
        appended_at: now,
        payload_type: PAYLOAD_CONFIG.into(),
        key: Some(config_key(KIND, CODE)),
        revid: None,
        logid: None,
        page_id: None,
        body: Body::core(
            &Value::from_json(&set.to_json()),
            &comment.map_or(Value::Null, Value::text),
            &Value::map(vec![(Value::text("actor"), Value::text(actor))]),
        )
        .map_err(|e| IngestError::Store(format!("body: {e}")))?,
    };
    let (record, _) = scatter_ingest::write::append_projected(
        store,
        pipeline,
        cx,
        CONFIG_PARTITION,
        draft,
        Budget::NONE,
    )
    .await?;
    Ok(record.header().offset)
}
