//! Who a request is (0013 §7, step 1): the session its cookie names or the key its bearer
//! header carries, the actor behind it from `view.actor`, the memberships and blocks in
//! force, and the effective permissions that follow (0016 §3; 0024 §3–4).

use std::collections::BTreeSet;

use scatter_actors::actor::{ActorKind, ActorStatus};
use scatter_actors::evaluate::{
    Credential, Effective, HiddenReads, Narrowing, Principal, evaluate,
};
use scatter_actors::grant::GrantRegistry;
use tokio_postgres::GenericClient;

use crate::keys::KeyAuth;
use crate::session::{self, Session};
use crate::{AccountsError, now_micros};

/// What a request carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth<'a> {
    /// Nothing.
    None,
    /// The session cookie's value.
    Cookie(&'a str),
    /// `Authorization: Bearer {key ID}.{secret}`.
    Bearer(&'a str),
}

/// The actor behind a request, as far as the store knows them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Identity {
    /// The actor key; `None` for an anonymous request.
    pub actor_key: Option<String>,
    /// The current name.
    pub name: Option<String>,
    /// The kind.
    pub kind: Option<ActorKind>,
    /// The status.
    pub status: ActorStatus,
    /// The operator, for a subsidiary.
    pub operator: Option<String>,
    /// Explicit memberships in force.
    pub groups: BTreeSet<String>,
    /// The key the request authenticated with, directly or through its session.
    pub credential: Option<KeyAuth>,
    /// The session, for a cookie request (anonymous sessions included).
    pub session: Option<Session>,
    /// The instance login the session holds (0089 §2), for a person's cookie session.
    pub login: Option<i64>,
    /// Whether the account's own block in force says `autoblock` (09 §3.5).
    pub autoblock: bool,
    /// What the account's own blocks in force remove (09 §3.3), so that a refusal can
    /// say `blocked` as MediaWiki does.
    pub blocked: BTreeSet<String>,
}

impl Identity {
    /// Whether someone is logged in.
    #[must_use]
    pub fn is_authenticated(&self) -> bool {
        self.actor_key.is_some()
    }

    /// What CSRF tokens bind to: the session ID, else the key ID (a stateless bearer
    /// request); `None` for an anonymous request without a session.
    #[must_use]
    pub fn token_binding(&self) -> Option<&str> {
        self.session
            .as_ref()
            .map(|s| s.id.as_str())
            .or(self.credential.as_ref().map(|c| c.key_id.as_str()))
    }
}

/// An identity with its permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// Who.
    pub identity: Identity,
    /// What they may do.
    pub effective: Effective,
}

/// An actor's row.
struct ActorRow {
    name: Option<String>,
    kind: ActorKind,
    status: ActorStatus,
    operator: Option<String>,
}

async fn actor<C: GenericClient>(
    client: &C,
    tenant: &str,
    actor_key: &str,
) -> Result<Option<ActorRow>, AccountsError> {
    let row = triplespace_projections::queries::actors::standing(client, tenant, actor_key).await?;
    Ok(row.map(|r| ActorRow {
        name: r.name,
        kind: parse_enum(&r.kind).unwrap_or(ActorKind::Registered),
        status: parse_enum(&r.status).unwrap_or_default(),
        operator: r.operator,
    }))
}

fn parse_enum<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

/// Memberships in force on the tenant and instance layers.
async fn groups<C: GenericClient>(
    client: &C,
    tenant: &str,
    actor_key: &str,
) -> Result<BTreeSet<String>, AccountsError> {
    let now = i64::try_from(now_micros()).unwrap_or(i64::MAX);
    Ok(
        triplespace_projections::queries::actors::groups_in_force(client, tenant, actor_key, now)
            .await?
            .into_iter()
            .collect(),
    )
}

/// What the actor's blocks remove: the union over layers; a row without `removes` is
/// all-but-read (0016 §3). And whether one of them says `autoblock`.
async fn blocked<C: GenericClient>(
    client: &C,
    tenant: &str,
    actor_key: &str,
    all: &BTreeSet<String>,
) -> Result<(BTreeSet<String>, bool), AccountsError> {
    let now = i64::try_from(now_micros()).unwrap_or(i64::MAX);
    let rows =
        triplespace_projections::queries::actors::blocks_in_force(client, tenant, actor_key, now)
            .await?;
    let mut out = BTreeSet::new();
    let mut autoblock = false;
    for (removes, auto) in rows {
        match removes {
            Some(list) => out.extend(list),
            None => out.extend(all.iter().filter(|p| *p != "read").cloned()),
        }
        autoblock |= auto;
    }
    Ok((out, autoblock))
}

/// Resolves a request's identity and permissions on a tenant.
pub async fn resolve<C: GenericClient>(
    client: &C,
    tenant: &str,
    auth: Auth<'_>,
) -> Result<Resolved, AccountsError> {
    let mut identity = Identity::default();
    match auth {
        Auth::None => {}
        Auth::Cookie(id) => {
            // Through `ops.caller_session`, which reads `private` as its owner, so that a
            // connection of the public API resolves its caller (0013 §4, A101).
            let row = client
                .query_opt(
                    "SELECT actor_key, key_id, expires, login, central, key_grants
                     FROM ops.caller_session($1, $2)",
                    &[&id, &tenant],
                )
                .await?;
            if let Some(r) = row {
                let s = session::Session {
                    id: id.to_string(),
                    tenant: tenant.to_string(),
                    actor_key: r.get(0),
                    key_id: r.get(1),
                    expires: r.get(2),
                    login: r.get(3),
                    central: r.get(4),
                };
                identity.actor_key.clone_from(&s.actor_key);
                identity.login = s.login;
                if let (Some(key_id), Some(actor_key)) = (&s.key_id, &s.actor_key) {
                    // A bot-password session carries its key's grants (0024 §4).
                    let grants: Vec<String> =
                        r.get::<_, Option<Vec<String>>>(5).unwrap_or_default();
                    identity.credential = Some(KeyAuth {
                        actor_key: actor_key.clone(),
                        key_id: key_id.clone(),
                        grants: grants.into_iter().collect(),
                    });
                }
                identity.session = Some(s);
            }
        }
        Auth::Bearer(bearer) => {
            if let Some(key) = crate::keys::caller_bearer(client, bearer).await? {
                identity.actor_key = Some(key.actor_key.clone());
                identity.credential = Some(key);
            }
        }
    }
    let grants_registry = GrantRegistry::default_registry();
    let Some(actor_key) = identity.actor_key.clone() else {
        let groups_registry = crate::groups::registry(client, tenant).await?;
        return Ok(Resolved {
            effective: evaluate(&Principal::anonymous(), &groups_registry, grants_registry),
            identity,
        });
    };
    let Some(row) = actor(client, tenant, &actor_key).await? else {
        return Err(AccountsError::NoAccount(actor_key));
    };
    identity.name.clone_from(&row.name);
    identity.kind = Some(row.kind);
    identity.status = row.status;
    identity.operator.clone_from(&row.operator);
    identity.groups = groups(client, tenant, &actor_key).await?;
    let credential = identity.credential.as_ref().map(|k| Credential {
        grants: k.grants.clone(),
    });
    let (effective, autoblock, blocked) = effective(
        client,
        tenant,
        &actor_key,
        &row,
        &identity.groups,
        credential,
    )
    .await?;
    identity.autoblock = autoblock;
    identity.blocked = blocked;
    Ok(Resolved {
        identity,
        effective,
    })
}

/// The permissions an actor's row, memberships and blocks give, narrowed by a credential.
async fn effective<C: GenericClient>(
    client: &C,
    tenant: &str,
    actor_key: &str,
    row: &ActorRow,
    groups: &BTreeSet<String>,
    credential: Option<Credential>,
) -> Result<(Effective, bool, BTreeSet<String>), AccountsError> {
    let groups_registry = crate::groups::registry_for(client, tenant, groups).await?;
    let all = groups_registry.permissions();
    let (blocked_own, autoblock) = blocked(client, tenant, actor_key, all).await?;
    let mut principal = Principal {
        kind: Some(row.kind),
        status: row.status,
        groups: groups.clone(),
        // A person's account, or a subsidiary a bureaucrat has approved by giving it the
        // bot flag (0024 A27): its operator answers for it, so it does not wait out a
        // threshold of its own.
        autoconfirmed: row.kind == ActorKind::Registered
            || (row.kind == ActorKind::Bot
                && row.status != ActorStatus::Pending
                && groups.contains(scatter_actors::group::BOT)),
        blocked: blocked_own.clone(),
        credential,
        ..Principal::default()
    };
    if let Some(op) = &row.operator {
        principal.operator_blocked = blocked(client, tenant, op, all).await?.0;
    }
    let mut effective = evaluate(
        &principal,
        &groups_registry,
        GrantRegistry::default_registry(),
    );
    // The registry knows the tenant's suppression group only where a group includes `"*"`
    // ([`crate::groups::registry_for`]). It is read here where a block or a credential
    // takes away what is suppressed and nothing else that is hidden, which no plain
    // session is.
    if let HiddenReads::NotSuppressed(group) = &mut effective.hidden_reads {
        *group = crate::groups::suppress_group(client, tenant).await?;
    }
    Ok((effective, autoblock, blocked_own))
}

/// What an account may do now in its own right, with no credential narrowing it: what a
/// notification's read check asks of its recipient (16 §5.2). `None` for an actor with no
/// row on the tenant. Work done for a request is evaluated by [`effective_under`] instead.
///
/// # Errors
///
/// A database failure.
pub async fn effective_of<C: GenericClient>(
    client: &C,
    tenant: &str,
    actor_key: &str,
) -> Result<Option<Effective>, AccountsError> {
    effective_under(client, tenant, actor_key, &Narrowing::default()).await
}

/// What an account may do now, narrowed by what a request of its had less than the account
/// (09 §9.5): the groups and blocks are those of the moment, and the credential's grants and
/// the blocks on the address are those the request was made under. `None` for an actor with
/// no row on the tenant.
///
/// # Errors
///
/// A database failure.
// implements 0118 §6 (A36)
pub async fn effective_under<C: GenericClient>(
    client: &C,
    tenant: &str,
    actor_key: &str,
    narrowing: &Narrowing,
) -> Result<Option<Effective>, AccountsError> {
    let Some(row) = actor(client, tenant, actor_key).await? else {
        return Ok(None);
    };
    let groups = groups(client, tenant, actor_key).await?;
    let (mut effective, _, _) = effective(
        client,
        tenant,
        actor_key,
        &row,
        &groups,
        narrowing.credential(),
    )
    .await?;
    if !narrowing.blocks.is_empty() {
        let suppression = crate::groups::suppress_group(client, tenant).await?;
        for block in &narrowing.blocks {
            effective.take(|p| block.takes(p), &suppression);
        }
    }
    Ok(Some(effective))
}
