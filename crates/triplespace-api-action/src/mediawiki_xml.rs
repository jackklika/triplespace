//! A planned export written as MediaWiki reads it (implements 0130 §7), for every way of asking
//! for one: `POST /export`, the export job, `action=query&export`. What only
//! Triplespace has becomes what MediaWiki or Wikibase has in its place
//! ([`triplespace_rdf::portable`]); this is where that meets the discussions' wikitext
//! ([`crate::talk_text`]).

use std::future::Future;

use scatter_actors::Effective;
use scatter_providers::Registry;
use tokio_postgres::Client;
use triplespace_projections::acl_read::Hidden;
use triplespace_projections::entities::EntityProjection;
use triplespace_projections::tenants;
use triplespace_rdf::bundle::Reader;
use triplespace_rdf::portable::{self, Options, StandIns, TalkText};
use triplespace_rdf::xml::{self, BuildError, Plan};

#[allow(clippy::needless_pass_by_value)] // the shape `map_err` hands it
fn db(e: tokio_postgres::Error) -> BuildError {
    BuildError::Database(e.to_string())
}

/// The talk pages' wikitext, as a reader may see it.
pub struct Talk<'a> {
    /// The database.
    pub client: &'a Client,
    /// The tenant.
    pub tenant: &'a str,
    /// The reader.
    pub who: &'a Effective,
    /// What the reader may not know of.
    pub hidden: &'a Hidden,
}

impl TalkText for Talk<'_> {
    async fn text(&self, page: u64, is_talk: bool, upto: u64) -> Result<String, BuildError> {
        let db = |e: crate::ApiError| BuildError::Database(e.info);
        let bodies = crate::talk_text::bodies_at(
            self.client,
            self.tenant,
            self.who,
            self.hidden,
            page,
            is_talk,
            Some(upto),
        )
        .await
        .map_err(db)?;
        crate::talk_text::text_of(self.client, self.tenant, self.who, &bodies)
            .await
            .map_err(db)
    }
}

/// A planned export, and what writing it needs besides.
pub struct Planned {
    /// The plan.
    pub plan: Plan,
    /// Who it is for.
    pub reader: Reader,
    /// The tenant's table of names.
    pub registry: &'static Registry,
    /// The tenant's concept base.
    pub base: String,
    /// The time of the revisions the export adds, µs since the epoch.
    pub now: u64,
}

impl Planned {
    /// Writes the export chunk by chunk, each awaited before more is read, and none of
    /// views a rebuild has not finished (0013 A133), which may have begun since the request
    /// did: it is asked for each chunk, once it is read and before it is emitted.
    ///
    /// # Errors
    ///
    /// A database failure, a rebuild, or `emit`'s: the document then ends without its
    /// closing tag.
    pub async fn write_chunks<F, Fut>(
        &self,
        client: &Client,
        order: &EntityProjection,
        mut emit: F,
    ) -> Result<(), BuildError>
    where
        F: FnMut(Vec<u8>) -> Fut,
        Fut: Future<Output = Result<(), BuildError>>,
    {
        let views = tenants::whole(client).await.map_err(db)?;
        let tenant = self.reader.viewer.tenant.as_str();
        let mut stand_ins = StandIns::of_tenant(client, tenant, &self.base).await?;
        stand_ins
            .survey(client, &self.reader, self.registry, order, &self.plan)
            .await?;
        let talk = Talk {
            client,
            tenant,
            who: &self.reader.viewer.who,
            hidden: &self.reader.viewer.hidden,
        };
        let options = Options {
            now: self.now,
            own_ids: false,
            chunk: xml::CHUNK,
        };
        portable::write_chunks(
            client,
            &self.plan,
            &mut stand_ins,
            &talk,
            options,
            |chunk| {
                let emitted = emit(chunk);
                async move {
                    if tenants::still_whole(client, views).await.map_err(db)? {
                        emitted.await
                    } else {
                        Err(BuildError::Database(tenants::NOT_WHOLE.into()))
                    }
                }
            },
        )
        .await
        .map(|_| ())
    }

    /// The whole document in memory, for an export small enough to be part of an answer.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn document(
        &self,
        client: &Client,
        order: &EntityProjection,
    ) -> Result<Vec<u8>, BuildError> {
        let out = std::sync::Mutex::new(Vec::new());
        self.write_chunks(client, order, |chunk| {
            if let Ok(mut out) = out.lock() {
                out.extend_from_slice(&chunk);
            }
            std::future::ready(Ok(()))
        })
        .await?;
        out.into_inner().map_err(|e| BuildError::Io(e.to_string()))
    }
}
