//! Document pages for the Action API (0008 §4; 18 §2.3–2.4): the tenant's wikitext
//! settings, title resolution into the page namespaces, `view.page` lookups, and the
//! render pipeline that `action=parse` and the site's page views use.
//!
//! **Rendering** is the two stages of 11 §1.1: the text is expanded first by
//! `scatter-wikitext-expand`, whose host reads Template pages' latest text, since
//! expansion is part of wikitext wherever a tenant has wikitext pages (0042 A19); then
//! `scatter-wikitext` renders it. Both are pure, so the database is read
//! around them: expansion runs in rounds, the host recording the pages it did not have
//! and the next round having them, and before rendering the links the text makes are
//! extracted and their targets' existence, redirect flags and entity labels read in
//! three queries.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use scatter_titles::Namespaces;
pub use scatter_titles::Title as PageTitle;
pub use scatter_titles::underscored;
use scatter_wikitext::html::url_encode_title;
use scatter_wikitext::{Config, PageInfo, Rendered, Resolver, Title, parse_target};
use scatter_wikitext_expand::{ExpandHost, Expansion, Transcluded};
use tokio_postgres::Client;
pub use triplespace_projections::acl_read::{Held, Hidden};
use triplespace_projections::queries;

use crate::api::Ctx;
use crate::response::ApiError;

/// How many rounds of expansion fetch the pages the previous round lacked.
const EXPANSION_ROUNDS: usize = 8;

/// A tenant's site settings that pages depend on.
#[derive(Clone)]
pub struct Site {
    /// The wikitext configuration, with the site's name as Project's local name.
    pub config: Arc<Config>,
    /// `site.name`.
    pub name: String,
    /// `site.language`.
    pub lang: String,
    /// The tenant's table of names (0078 §3), which says which foreign IDs name an entity.
    pub registry: &'static scatter_providers::Registry,
    /// The tenant's namespaces: the registry's, with the tenant's own (10 §1.3 rule 4).
    pub namespaces: Arc<Namespaces>,
}

impl Site {
    /// Loads the tenant's settings.
    pub async fn load(ctx: &Ctx) -> Result<Self, ApiError> {
        let mut site = Self::load_for(ctx.db(), &ctx.tenant.slug).await?;
        site.registry = ctx.registry().await?;
        Ok(site)
    }

    /// Loads a tenant's settings outside an Action API request, with the default table of
    /// names: its providers, without the tenant's entity sources.
    pub async fn load_for(db: &tokio_postgres::Client, tenant: &str) -> Result<Self, ApiError> {
        let (settings, _) = triplespace_accounts::settings::load(db, Some(tenant)).await?;
        let name = settings
            .value("site.name")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| tenant.to_string());
        let lang = settings
            .value("site.language")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "en".into());
        let mut names = triplespace_projections::pages::TenantNames::load(db, tenant)
            .await
            .map_err(ApiError::internal)?;
        names.site_name = Some(name.clone());
        Ok(Self {
            namespaces: names.namespaces(),
            config: names.config(),
            name,
            lang,
            registry: scatter_providers::Registry::default_registry(),
        })
    }

    /// Whether a namespace holds pages on this tenant. Module and Module talk wait for
    /// Lua (`wikitext.lua`, 0043), which is not built, so they hold none yet.
    #[must_use]
    pub fn holds_pages(&self, ns: i32) -> bool {
        self.namespaces
            .get(ns)
            .is_some_and(|n| n.holds_pages(|_| false))
    }

    /// A title as `Project:Scope`, with the site's local names, from a namespace number
    /// and a text as a row gives them.
    #[must_use]
    pub fn prefixed(&self, ns: i32, title: &str) -> String {
        Title::new(ns, title).prefixed(&self.config)
    }

    /// [`Self::prefixed`] of a title in its normal form.
    #[must_use]
    pub fn prefixed_title(&self, title: &PageTitle) -> String {
        self.prefixed(title.namespace(), title.text())
    }

    /// The title a namespace number and a text name on this tenant, in its normal form
    /// (0129 §2): the text of a row, a parsed link or a record, through the one
    /// normalizer of a title with the server's [`Normalizers`]. `None` where the tenant
    /// has no such namespace or the text is no title of it.
    #[must_use]
    pub fn title(&self, ns: i32, text: &str) -> Option<PageTitle> {
        PageTitle::in_namespace(ns, text, &self.namespaces, &Normalizers(self.registry))
    }
}

/// The server's normalizers of the namespaces whose rule is not `first-letter` (10 §2.1;
/// 0129 A9), over the types that own them: `entity-id` is the entity ID grammar's
/// canonical form for an ID the tenant's table of names serves, tenant-relative IDs
/// included (`q42` and `QQQ42` are `Q42`), and a keyed
/// type's is its key's (`Wikipedia.ORG` is `wikipedia.org` under `domain`). A resolver's
/// own normalizer (`doi`, `url`) is not among them: it is applied by the resolver's lookup
/// (10 §2.1 step 3), and the title of a resolver's namespace is here in the `first-letter`
/// form by the namespace's `case`, which is the form the parser gives it and the one the
/// page lookups have always been asked with (`DOI:10.1000/x` is namespace 220,
/// `10.1000/x`). A namespace that names no normalizer (a talk namespace, an entity
/// source's) never reaches this: [`PageTitle`] applies `first-letter` to it itself. Any
/// other normalizer is unknown, and a title of its namespace is no [`PageTitle`].
#[derive(Clone, Copy)]
pub struct Normalizers<'a>(pub &'a scatter_providers::Registry);

impl scatter_titles::Normalizers for Normalizers<'_> {
    fn normalize(&self, namespace: &scatter_titles::Namespace, text: &str) -> Option<String> {
        use scatter_wikibase_ids::TriplespaceId as _;
        let normalizer = namespace.normalizer.as_deref()?;
        if namespace.kind == scatter_titles::Kind::Resolver {
            return Some(scatter_titles::first_letter(namespace, text));
        }
        if normalizer == "entity-id" {
            // An ID of these namespaces has no colon; `parse_id` would read one as a
            // title's prefix or a keyed type's.
            if text.contains(':') {
                return None;
            }
            let id = crate::modules::entities::parse_id(text).ok()?;
            crate::modules::entities::check_form(&id, self.0).ok()?;
            return Some(id.as_str().to_string());
        }
        scatter_keyed::keyed::KeyedRegistry::default_registry().by_name(normalizer)?;
        let id = crate::modules::entities::parse_id(&format!("{normalizer}:{text}")).ok()?;
        id.keyed_parts().map(|(_, key)| key.to_string())
    }
}

/// The parser's title of a title in its normal form, for the renderer and the link
/// resolver, which take the parser's own type (0129 A9).
#[must_use]
pub fn link_title(title: &PageTitle) -> Title {
    Title::new(title.namespace(), title.text())
}

/// A site named Librarybase with no namespace records of its own: for tests.
#[cfg(test)]
pub(crate) fn tests_site() -> Site {
    Site {
        config: config_for("Librarybase"),
        name: "Librarybase".into(),
        lang: "en".into(),
        registry: scatter_providers::Registry::default_registry(),
        namespaces: Arc::new(Namespaces::embedded().clone()),
    }
}

/// The wikitext configuration for a site name alone, without the tenant's namespace
/// records: for tests.
#[cfg(test)]
fn config_for(site: &str) -> Arc<Config> {
    triplespace_projections::pages::TenantNames {
        site_name: Some(site.to_string()),
        ..Default::default()
    }
    .config()
}

pub use triplespace_projections::queries::pages::Page;

/// What the caller may not read on the tenant (0056 §5; 09 §5.3): the index of the
/// request's one viewer ([`Ctx::viewer`]). Pass it to the lookups below on every read, so
/// a page a confidential restriction hides from the caller is missing, and
/// [`Hidden::NONE`] on a write, which decides with the target's own chain.
///
/// L0 holds the one answer that is safe to remember (0056 §5; 03 §12.2): that no ACL of
/// the tenant refuses this principal anything, under the tenant's L0 epoch (0014 A39). A
/// set that hides something can change with a page or thread written under a hidden
/// target, so it is not held; "nothing refuses" changes only through an ACL record, which
/// moves the epoch on. A restriction that lapses only empties a set.
pub async fn hidden(ctx: &Ctx) -> Result<Hidden, ApiError> {
    Ok(ctx.viewer().await?.hidden.clone())
}

/// Whether the tenant is private and the caller outside it (09 §4.7): every entity, page
/// and row of it is then absent for the caller.
pub async fn private_to(ctx: &Ctx) -> Result<bool, ApiError> {
    triplespace_projections::acl_read::tenant_hidden(
        ctx.db(),
        &ctx.tenant.slug,
        &ctx.caller.effective,
        scatter_actors::Timestamp(crate::edit::now_micros()),
    )
    .await
    .map_err(ApiError::internal)
}

/// The page with a title, if one exists, is not deleted and is not hidden.
pub async fn by_title(
    db: &Client,
    tenant: &str,
    hidden: &Hidden,
    title: &PageTitle,
) -> Result<Option<Page>, ApiError> {
    Ok(queries::pages::by_title(db, tenant, hidden, title).await?)
}

/// The deleted pages that had a title, newest first, for a member of their deletion
/// group: those whose chain the caller passes as `Removed` with the deletion's group among
/// its own (09 §6.2); an absent one is left out (09 §5.3). Threads and talk pages included.
pub async fn deleted_by_title(ctx: &Ctx, title: &PageTitle) -> Result<Vec<Page>, ApiError> {
    let tenant = &ctx.tenant.slug;
    let rows = queries::pages::deleted_by_title(ctx.db(), tenant, title).await?;
    let mut out = Vec::new();
    let at = scatter_actors::Timestamp(crate::edit::now_micros());
    for page in rows {
        let chain = triplespace_projections::acl_read::page_chain(ctx.db(), tenant, page.page_id)
            .await
            .map_err(ApiError::internal)?;
        let who = &ctx.caller.effective;
        match scatter_actors::read_decision(who, &chain, at) {
            scatter_actors::ReadDecision::Absent => {}
            scatter_actors::ReadDecision::Readable => out.push(page),
            scatter_actors::ReadDecision::Removed { .. } => {
                // The deletion's own group admits its members; a talk page deleted with
                // its subject is the subject's deletion.
                let admitted = chain.iter().any(|a| {
                    a.read_kind == Some(scatter_actors::ReadKind::Moderation)
                        && a.restrictions
                            .get(scatter_actors::acl::READ)
                            .and_then(|r| r.group.as_deref())
                            .is_some_and(|g| who.in_group(g))
                });
                if admitted {
                    out.push(page);
                }
            }
        }
    }
    Ok(out)
}

/// The page with an ID, if it is not deleted and not hidden.
pub async fn by_id(
    db: &Client,
    tenant: &str,
    hidden: &Hidden,
    page_id: u64,
) -> Result<Option<Page>, ApiError> {
    Ok(queries::pages::by_id(db, tenant, hidden, page_id).await?)
}

/// The page a revision belongs to, if the page is not deleted and not hidden.
pub async fn by_revid(
    db: &Client,
    tenant: &str,
    hidden: &Hidden,
    revid: u64,
) -> Result<Option<Page>, ApiError> {
    match queries::activity::page_of_revid(db, tenant, revid).await? {
        Some((_, Some(id))) => by_id(db, tenant, hidden, id).await,
        _ => Ok(None),
    }
}

/// The text of a page after a revision; `None` when the revision's text is not stored
/// (withheld or erased), is hidden (0023 §5), or the revision is not the page's. Every
/// read of a page's text by this crate comes through here but [`left_text_at`], so a
/// hidden text reaches no view, transclusion or edit base.
pub async fn text_at(
    db: &Client,
    tenant: &str,
    page_id: u64,
    revid: u64,
) -> Result<Option<String>, ApiError> {
    let found = triplespace_projections::pages::text_at(db, tenant, revid)
        .await
        .map_err(ApiError::internal)?;
    Ok(found
        .filter(|(key, _)| *key == page_id.to_string())
        .map(|(_, text)| text))
}

/// The text of a page after a revision whose text is hidden, for `prop=revisions` to give
/// a reader the hiding leaves it to (0126 A63). The caller has asked the viewer that
/// ([`triplespace_projections::acl_read::Viewer::left_parts`]), says that the text is
/// hidden, and lets no shared cache keep the answer.
pub(crate) async fn left_text_at(
    db: &Client,
    tenant: &str,
    page_id: u64,
    revid: u64,
) -> Result<Option<String>, ApiError> {
    let found = triplespace_projections::pages::stored_text_at(db, tenant, revid)
        .await
        .map_err(ApiError::internal)?;
    Ok(found
        .filter(|(key, _)| *key == page_id.to_string())
        .map(|(_, text)| text))
}

/// A page's latest text, as anyone may read it: its newest revision's that has one, which
/// on a file's page may be older than the page's newest record, an upload
/// ([`triplespace_projections::pages::latest_text`]). `None` where it is hidden or erased.
pub async fn latest_text(
    db: &Client,
    tenant: &str,
    page: &Page,
) -> Result<Option<String>, ApiError> {
    let page_id = i64::try_from(page.page_id).map_err(ApiError::internal)?;
    triplespace_projections::pages::latest_text(db, tenant, page_id)
        .await
        .map_err(ApiError::internal)
}

/// A title as the API names one, resolved for the page namespaces: `None` when it is not a
/// valid title or names an entity namespace. The parser splits the prefix, with the
/// tenant's names for its namespaces, and the title is made from the namespace and text it
/// found by [`Site::title`], so it is in the one normal form of a title (0129 §2, A9).
#[must_use]
pub fn resolve_title(site: &Site, title: &str) -> Option<PageTitle> {
    let t = parse_target(title, &site.config, &Title::new(0, ""))?.title;
    if t.interwiki.is_some() || t.text.is_empty() {
        return None;
    }
    let ns = site.namespaces.get(t.namespace)?;
    if ns.is_entity_namespace() {
        return None;
    }
    site.title(t.namespace, &t.text)
}

/// Whether a title names an entity page rather than a document page: a title in a
/// namespace that holds entities (`Item:Q42`, `Property:P3`, `Domain:wikipedia.org`), by
/// any of the tenant's names for it, whose ID is one the tenant serves: a local ID, a
/// keyed type's key, or a foreign ID of a registered provider or entity source, as an
/// entity read requires. A bare title is in the main namespace, which holds articles, so
/// `Q42` is the article titled `Q42`, not the item (10 §3.3; 0038 A17). Where a wiki's
/// main namespace held entities, as Wikidata's does, a bare ID would name the entity by
/// the same rule, since no article could share its title.
#[must_use]
pub fn names_entity(site: &Site, title: &str) -> bool {
    entity_of_title(site, title).is_some()
}

/// The entity a page title names, by [`names_entity`]'s rule: its ID, from the title's
/// text in an entity namespace however the tenant names that namespace (`Item:Q42` is
/// `Q42`, `Domain:Wikipedia.org` is `domain:wikipedia.org`).
#[must_use]
pub fn entity_of_title(site: &Site, title: &str) -> Option<scatter_wikibase_model::id::EntityId> {
    let t = parse_target(title, &site.config, &Title::new(0, ""))?.title;
    if t.interwiki.is_some() || t.text.is_empty() {
        return None;
    }
    let id = site.namespaces.get(t.namespace)?.entity_id(&t.text)?;
    crate::modules::entities::parse_id(&id)
        .ok()
        .filter(|id| crate::modules::entities::check_form(id, site.registry).is_ok())
}

// ---- rendering -----------------------------------------------------------------------

/// The expansion host: Template pages' latest text, from what the previous rounds read,
/// and the wiki's Interface pages for `{{int:}}` once a round has asked for one.
struct Host<'a> {
    site: &'a Site,
    known: HashMap<String, Option<String>>,
    misses: RefCell<Vec<(i32, String)>>,
    messages: Option<crate::interface::Overrides>,
    wants_messages: std::cell::Cell<bool>,
}

/// The page a call's name transcludes: Template is the default namespace, and a leading
/// colon means the main one; `None` for a name that is no title, or an interwiki one.
fn transcluded_title(site: &Site, name: &str) -> Option<Title> {
    let page = Title::new(scatter_titles::TEMPLATE, "");
    let t = if name.starts_with(':') {
        parse_target(name, &site.config, &page)?
    } else {
        let t = parse_target(name, &site.config, &page)?;
        if t.title.namespace == 0 {
            parse_target(&format!("Template:{name}"), &site.config, &page)?
        } else {
            t
        }
    };
    let title = t.title;
    title.interwiki.is_none().then_some(title)
}

impl ExpandHost for Host<'_> {
    fn transclude(&self, name: &str) -> Option<Transcluded> {
        let title = transcluded_title(self.site, name)?;
        let key = title.prefixed(&self.site.config);
        match self.known.get(&key) {
            Some(Some(text)) => Some(Transcluded::Found(text.clone())),
            Some(None) => Some(Transcluded::Missing(key)),
            None => {
                self.misses
                    .borrow_mut()
                    .push((title.namespace, title.text.clone()));
                Some(Transcluded::Missing(key))
            }
        }
    }

    /// `{{int:key}}` (0095 §2): the wiki's override in its own language. A page renders
    /// once for every reader, so it is the wiki's language, not the reader's; the build
    /// ships none of MediaWiki core's messages, so a key the wiki does not override is
    /// left for the renderer's chip.
    fn message(&self, key: &str) -> Option<String> {
        let Some(o) = &self.messages else {
            self.wants_messages.set(true);
            return None;
        };
        let key = crate::interface::key(key).0;
        o.message(&key, &self.site.lang, &self.site.lang)
            .map(|(text, _)| text.to_string())
    }
}

/// A page an expansion transcluded, or tried to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transclusion {
    /// Its namespace.
    pub ns: i32,
    /// Its title within it.
    pub title: String,
    /// Whether it exists.
    pub exists: bool,
}

/// The visibility of a page, from its chain, for the include rule of 0056 §6 (Rule 2).
///
/// # Errors
///
/// If the chain cannot be read.
pub async fn page_visibility(
    db: &Client,
    tenant: &str,
    page_id: u64,
) -> Result<scatter_actors::acl::Visibility, ApiError> {
    let chain = triplespace_projections::acl_read::page_chain(db, tenant, page_id)
        .await
        .map_err(ApiError::internal)?;
    let at = scatter_actors::Timestamp(crate::edit::now_micros());
    Ok(scatter_actors::acl::visibility(&chain, at))
}

/// The visibility of what is being rendered under a title, for the include rule of 0056 §6
/// (Rule 2): the page that holds the title, whoever is asking, or the title's own chain
/// when no page holds it yet (a preview of a new page).
///
/// # Errors
///
/// If a chain cannot be read.
pub async fn container_visibility(
    db: &Client,
    tenant: &str,
    site: &Site,
    title: &Title,
) -> Result<scatter_actors::acl::Visibility, ApiError> {
    if let Some(t) = site.title(title.namespace, &title.text)
        && let Some(p) = by_title(db, tenant, &Hidden::NONE, &t).await?
    {
        return page_visibility(db, tenant, p.page_id).await;
    }
    let chain = triplespace_projections::acl_read::title_chain(
        db,
        tenant,
        title.namespace,
        &title.text,
        None,
    )
    .await
    .map_err(ApiError::internal)?;
    let at = scatter_actors::Timestamp(crate::edit::now_micros());
    Ok(scatter_actors::acl::visibility(&chain, at))
}

/// Expands text for viewing the page that holds it, reading the pages it transcludes, and
/// says which pages those were, and where the page's own calls put their output.
///
/// A page transcludes as missing when the viewer may not read it (09 §5.3), and, for every
/// viewer, when it is more restricted than the page being rendered, `container`: an include
/// may not widen, since the rendered page is one for everyone who reads it (0056 §6,
/// Rule 2, for page transclusion; entities, Lua, tables and stylesheets are not built yet).
pub async fn expand(
    db: &Client,
    tenant: &str,
    site: &Site,
    hidden: &Hidden,
    container: &scatter_actors::acl::Visibility,
    text: &str,
) -> Result<(Expansion, Vec<Transclusion>), ApiError> {
    let mut host = Host {
        site,
        known: HashMap::new(),
        misses: RefCell::new(Vec::new()),
        messages: None,
        wants_messages: std::cell::Cell::new(false),
    };
    let mut expanded = scatter_wikitext_expand::expand_for_view_mapped(text, &host);
    let mut used: Vec<Transclusion> = Vec::new();
    for _ in 0..EXPANSION_ROUNDS {
        let misses: Vec<(i32, String)> = std::mem::take(&mut *host.misses.borrow_mut());
        let wants = host.wants_messages.get() && host.messages.is_none();
        if misses.is_empty() && !wants {
            break;
        }
        if wants {
            let pages = crate::interface::pages(db, tenant).await?;
            host.messages = Some(crate::interface::Overrides::from_pages(&pages));
        }
        for (ns, title) in misses {
            let key = site.prefixed(ns, &title);
            if host.known.contains_key(&key) {
                continue;
            }
            // A page of a namespace that holds no pages here transcludes as missing.
            let held = (site.holds_pages(ns) || ns == scatter_titles::TEMPLATE)
                .then(|| site.title(ns, &title))
                .flatten();
            let text = if let Some(held) = held {
                match by_title(db, tenant, hidden, &held).await? {
                    Some(p)
                        if scatter_actors::may_include(
                            container,
                            &page_visibility(db, tenant, p.page_id).await?,
                        ) =>
                    {
                        latest_text(db, tenant, &p).await?
                    }
                    _ => None,
                }
            } else {
                None
            };
            used.push(Transclusion {
                ns,
                title,
                exists: text.is_some(),
            });
            host.known.insert(key, text);
        }
        expanded = scatter_wikitext_expand::expand_for_view_mapped(text, &host);
    }
    Ok((expanded, used))
}

/// The resolver over what was read for one render.
pub struct Links {
    config: Arc<Config>,
    namespaces: Arc<Namespaces>,
    base: String,
    /// The pages that exist, each with where it redirects to, as a prefixed title,
    /// when it is a redirect whose target is known.
    pages: HashMap<(i32, String), (bool, Option<String>)>,
    entities: HashSet<String>,
    labels: HashMap<String, String>,
}

impl Resolver for Links {
    fn info(&self, t: &Title) -> PageInfo {
        if t.namespace == -1 {
            return PageInfo {
                exists: true,
                ..PageInfo::default()
            };
        }
        if let Some(id) = self
            .namespaces
            .get(t.namespace)
            .and_then(|n| n.entity_id(&t.text))
        {
            return PageInfo {
                exists: self.entities.contains(&id),
                redirect: false,
                redirect_to: None,
                label: self.labels.get(&id).cloned(),
            };
        }
        match self.pages.get(&(t.namespace, t.text.clone())) {
            Some((redirect, to)) => PageInfo {
                exists: true,
                redirect: *redirect,
                redirect_to: to.clone(),
                label: None,
            },
            None => PageInfo::default(),
        }
    }
    fn url(&self, t: &Title) -> String {
        format!("{}/wiki/{}", self.base, url_encode_title(&self.prefixed(t)))
    }
    fn missing_url(&self, t: &Title) -> String {
        format!(
            "{}/w/index.php?title={}&action=edit&redlink=1",
            self.base,
            url_encode_title(&self.prefixed(t))
        )
    }
}

impl Links {
    fn prefixed(&self, t: &Title) -> String {
        t.prefixed(&self.config)
    }

    /// Reads what the links of a text need: their targets' existence, redirects and labels.
    /// A page or an entity hidden from the viewer is a red link, as a missing one is, and
    /// its label is not read (09 §5.3).
    pub async fn read(
        db: &Client,
        tenant: &str,
        site: &Site,
        hidden: &Hidden,
        text: &str,
        page: &Title,
    ) -> Result<Self, ApiError> {
        let ex = scatter_wikitext::extract(text, &site.config, page);
        let namespaces = &*site.namespaces;
        // A parsed link's target is made a title in its normal form before it is compared
        // with a row (0129 §2, A9).
        let mut titles: Vec<PageTitle> = Vec::new();
        let mut ids: Vec<String> = Vec::new();
        for t in ex
            .links
            .iter()
            .map(|l| &l.target)
            .chain(ex.redirect.as_ref())
        {
            if t.interwiki.is_some() {
                continue;
            }
            if let Some(id) = namespaces
                .get(t.namespace)
                .and_then(|n| n.entity_id(&t.text))
            {
                ids.push(id);
            } else if let Some(title) = site.title(t.namespace, &t.text) {
                // What is no title names no page, and is a red link.
                titles.push(title);
            }
        }
        let mut pages = HashMap::new();
        for l in queries::pages::linked(db, tenant, hidden, &titles).await? {
            // Where a redirect goes, for its links' `title` (19 §5.10).
            let to = l.target.map(|(ns, title)| site.prefixed(ns, &title));
            pages.insert((l.ns, l.title), (l.is_redirect, to));
        }
        let mut entities = HashSet::new();
        let mut labels = HashMap::new();
        if !ids.is_empty() && !hidden.every_entity() {
            // The entities the viewer may read, as an entity search filters them: by ID
            // and set, by namespace and by the graph serving each (0056 §8).
            entities.extend(queries::entities::readable_among(db, tenant, hidden, &ids).await?);
            // Labels of those alone: a hidden entity's label would name it.
            let ids: Vec<&String> = ids.iter().filter(|id| entities.contains(*id)).collect();
            for (id, label) in queries::entities::labels_in(db, tenant, &ids, &site.lang).await? {
                // Wikibase writes an entity link without its own text as `label (ID)`.
                labels.insert(id.clone(), format!("{label} ({id})"));
            }
        }
        Ok(Self {
            config: site.config.clone(),
            namespaces: site.namespaces.clone(),
            base: String::new(),
            pages,
            entities,
            labels,
        })
    }
}

/// A render, with what was read to make it.
pub struct Render {
    /// The rendered page.
    pub rendered: Rendered,
    /// The pages expansion transcluded.
    pub transcluded: Vec<Transclusion>,
    /// The resolver the links were rendered with.
    pub links: Links,
}

/// Expands and renders a page's text. With `templates`, each top-level block one of the
/// page's own template calls drew carries `data-ts-template`, the template's title, and
/// `data-ts-template-at`, where the call starts in the text, in bytes (0042 §4, A22).
pub async fn render(
    db: &Client,
    tenant: &str,
    site: &Site,
    hidden: &Hidden,
    text: &str,
    page: &Title,
    templates: bool,
) -> Result<Render, ApiError> {
    // What `page` itself may be read by: an include may not widen it (0056 §6, Rule 2).
    let container = container_visibility(db, tenant, site, page).await?;
    let (expansion, transcluded) = expand(db, tenant, site, hidden, &container, text).await?;
    let text = expansion.text;
    let mut links = Links::read(db, tenant, site, hidden, &text, page).await?;
    // A page that transcluded as missing links red for every viewer, the one excluded by
    // the include rule included: a member of its group would otherwise see it exist (0056
    // §6, Rule 2: "a red link from `{{:B}}`").
    for t in transcluded.iter().filter(|t| !t.exists) {
        // A page the resolver does not hold is missing.
        links.pages.remove(&(t.ns, t.title.clone()));
    }
    let marks: Vec<scatter_wikitext::Mark> = if templates {
        expansion
            .calls
            .iter()
            .filter_map(|c| {
                let title = transcluded_title(site, &c.name)?;
                Some(scatter_wikitext::Mark {
                    range: c.output.clone(),
                    attrs: vec![
                        ("data-ts-template".to_string(), title.prefixed(&site.config)),
                        ("data-ts-template-at".to_string(), c.at.to_string()),
                    ],
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let rendered = scatter_wikitext::render_marked(&text, &site.config, &links, page, &marks);
    Ok(Render {
        rendered,
        transcluded,
        links,
    })
}

/// The one viewer of a request that has no [`Ctx`] (09 §9.2; 0118 §3): a REST handler's
/// principal on the tenant now, its index read through L0 as [`Ctx::viewer`] reads it, so
/// that the principals no ACL refuses cost no statement but the epoch's.
///
/// # Errors
///
/// The database's.
pub async fn viewer_of<C: triplespace_projections::common::Partitions>(
    app: &crate::App,
    client: &C,
    tenant: &str,
    who: &scatter_actors::Effective,
) -> Result<triplespace_projections::acl_read::Viewer, String> {
    triplespace_projections::acl_read::Viewer::build(
        &app.l0().reader(client),
        tenant,
        who,
        scatter_actors::Timestamp(crate::edit::now_micros()),
    )
    .await
}

/// How an entity is held, for its chain ([`Held`]): from the entity where the caller has
/// read it, else from the tables.
pub async fn held(
    ctx: &Ctx,
    id: &str,
    current: Option<&triplespace_projections::read::Current>,
) -> Result<Held, ApiError> {
    match current {
        Some(c) => Ok(Held::of(c)),
        None => Held::read(&ctx.reader(), &ctx.tenant.slug, id)
            .await
            .map_err(ApiError::internal),
    }
}

/// What a read of an entity may show the caller (09 §5.3, §6.2; 0056 §5): its chain
/// (the entity, its namespace, every graph that holds it, its sets, the tenant) decided
/// as a page's is. `Absent` answers as a missing entity; `Deleted` likewise for everyone
/// outside the deletion group, while members see it, as `view.entity.deleted` tells
/// lists to leave it out; `Readable` serves it.
pub async fn entity_decision(
    ctx: &Ctx,
    id: &str,
    held: &Held,
) -> Result<scatter_actors::ReadDecision, ApiError> {
    let chain =
        triplespace_projections::acl_read::entity_chain(&ctx.reader(), &ctx.tenant.slug, id, held)
            .await
            .map_err(ApiError::internal)?;
    Ok(scatter_actors::read_decision(
        &ctx.caller.effective,
        &chain,
        scatter_actors::Timestamp(crate::edit::now_micros()),
    ))
}

/// Whether the caller may read the entity at all: readable, or deleted and the caller in
/// the group (a member sees a deleted entity marked, as of a deleted page).
pub async fn entity_readable(ctx: &Ctx, id: &str, held: &Held) -> Result<bool, ApiError> {
    Ok(entity_decision(ctx, id, held).await? == scatter_actors::ReadDecision::Readable)
}

/// A target's visibility as the site's **Restricted** pill shows it (19 §1.3; 0056 §13):
/// `None` where everyone may read, else the groups a `read` restriction along the chain
/// names and the names of the sets the target is in that restrict it. Asked only for a
/// target the caller already reads, so it tells them nothing new of what it hides.
#[must_use]
pub fn visibility_of(chain: &[scatter_actors::Acl]) -> Option<serde_json::Value> {
    use scatter_actors::acl::Target;
    let at = scatter_actors::Timestamp(crate::edit::now_micros());
    let v = scatter_actors::acl::visibility(chain, at);
    if v.is_public() {
        return None;
    }
    let sets: Vec<String> = chain
        .iter()
        .filter(|a| {
            matches!(a.target, Target::Set(_)) && a.read_restrictions_at(at).next().is_some()
        })
        .filter_map(|a| a.name.clone())
        .collect();
    Some(serde_json::json!({
        "groups": v.groups.iter().collect::<Vec<_>>(),
        "sets": sets,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> Site {
        tests_site()
    }

    /// A title names an entity only in a namespace that holds entities, and only for an
    /// ID the tenant serves; a bare title is a main-namespace article, whatever its shape
    /// (10 §3.3; 0038 A17).
    #[test]
    fn only_an_entity_namespace_names_an_entity() {
        let s = site();
        for t in [
            "Item:Q42",
            "item:Q42",
            "Property:P3",
            "Domain:wikipedia.org",
            "Item:WDQ42",
        ] {
            assert!(names_entity(&s, t), "{t} names an entity");
        }
        for t in [
            "Q42",
            "P3",
            "WDQ42",
            "Stub",
            "Citing sources",
            "Main Page",
            "Project:Home",
            "Talk:Q42",
            "Item_talk:Q42",
            "Item:Paris",
            "Item:STUb",
        ] {
            assert!(!names_entity(&s, t), "{t} is not an entity title");
        }
    }

    fn title(ns: i32, text: &str) -> Option<PageTitle> {
        site().title(ns, text)
    }

    #[test]
    fn titles_resolve_into_page_namespaces() {
        let s = site();
        assert_eq!(resolve_title(&s, "project:scope"), title(4, "Scope"));
        assert_eq!(resolve_title(&s, "Librarybase:Scope"), title(4, "Scope"));
        assert_eq!(resolve_title(&s, "User_talk:Harej#x"), title(3, "Harej"));
        assert_eq!(
            resolve_title(&s, "project:scope").map(|t| (t.namespace(), t.text().to_string())),
            Some((4, "Scope".to_string()))
        );
        assert_eq!(resolve_title(&s, "Item:Q5"), None);
        assert_eq!(resolve_title(&s, "a|b"), None);
        // A resolver's namespace (0029): the title is the namespace's number and the text
        // in `first-letter` form by its `case`, as the parser gives it; the resolver's own
        // normalizer is its lookup's (0129 §2, A9; 10 §2.1).
        let pair = |t: &str| resolve_title(&s, t).map(|t| (t.namespace(), t.text().to_string()));
        assert_eq!(pair("DOI:10.1000/x"), Some((220, "10.1000/x".into())));
        assert_eq!(pair("doi:10.1000/X_y"), Some((220, "10.1000/X y".into())));
        assert_eq!(
            pair("URL:https://example.org/a_b"),
            Some((222, "https://example.org/a b".into()))
        );
        // The prefix's own underscores and spaces are read as the text's are.
        assert_eq!(pair("User__talk:x"), Some((3, "X".into())));
        assert_eq!(pair("user  talk:x"), Some((3, "X".into())));
        assert_eq!(s.prefixed(4, "Scope"), "Librarybase:Scope");
        assert_eq!(
            s.prefixed_title(&title(4, "scope").unwrap()),
            "Librarybase:Scope"
        );
        assert!(s.holds_pages(10), "Template holds pages");
        assert!(s.holds_pages(4));
        assert!(!s.holds_pages(828), "Module waits for Lua");
    }

    /// The tenant's namespace table with the names the parser's configuration reads a
    /// prefix by (the site's name for Project, `Image` for File), so that
    /// [`PageTitle::normalize`] and [`parse_target`] describe the same tenant.
    fn named(site_name: &str) -> Namespaces {
        named_by(&triplespace_projections::pages::TenantNames {
            site_name: Some(site_name.to_string()),
            ..Default::default()
        })
    }

    fn named_by(names: &triplespace_projections::pages::TenantNames) -> Namespaces {
        let source = names.source();
        names
            .namespaces()
            .with_names(source.namespaces.iter().map(|n| {
                let local = (!n.name.is_empty()).then(|| n.name.clone());
                (n.id, local, n.aliases.clone())
            }))
    }

    /// The raw targets of the `[[…]]` links in Librarybase's sample pages
    /// (`docs/samples/librarybase/parse/pages`), and the raw names of their `{{…}}` calls.
    fn sample_targets() -> (Vec<String>, Vec<String>) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/samples/librarybase/parse/pages");
        let (mut links, mut calls) = (Vec::new(), Vec::new());
        let mut dirs = vec![dir];
        let mut files = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "wiki") {
                    files.push(path);
                }
            }
        }
        for path in files {
            let text = std::fs::read_to_string(path).unwrap();
            for (open, into) in [("[[", &mut links), ("{{", &mut calls)] {
                for part in text.split(open).skip(1) {
                    let end = part.find(['|', ']', '}', '\n']).unwrap_or(part.len());
                    into.push(part[..end].to_string());
                }
            }
        }
        (links, calls)
    }

    // 0129 §2, A9; 22 §1.2 rule 14: the parser's link-target normalizer stands beside
    // `Title`'s, since `scatter-wikitext` cannot depend on `scatter-titles`; this holds
    // the two to one normal form, on Librarybase's links and on spellings of our own.
    #[test]
    fn the_parsers_link_normalizer_agrees_with_title() {
        let s = site();
        let table = named("Librarybase");
        let own = [
            "project:foo_bar",
            "Project:Foo  bar",
            "librarybase:scope",
            "LIBRARYBASE : scope",
            "Librarybase_talk:x",
            ":Category:x_y",
            "image:logo.PNG",
            "File:logo.png",
            "user talk:harej/archive_1",
            "interface:sidebar",
            "MediaWiki:sidebar",
            "template:cite_web ",
            "ßtraße",
            "éa",
            "Talk:q42",
            "Item talk:q42",
            "Nope:foo",
            " foo\tbar ",
            "Help:a#b",
            "a[b",
            "Project:",
            "",
            // A prefix with a run inside it.
            "User__talk:x",
            "user  talk:x",
            "Project\ttalk:x",
            "User\u{a0}talk:x",
            // A resolver's namespace, which is case-sensitive.
            "DOI:10.1000/x",
            "doi:10.1000/X_y",
            "URL:https://example.org/a_b",
            "url: example.org",
        ];
        let (links, _) = sample_targets();
        assert!(links.len() > 100, "the samples have links: {}", links.len());
        let raws: Vec<String> = own.iter().map(|s| (*s).to_string()).chain(links).collect();
        let (compared, refused) = agreement(&s, &table, &raws);
        assert!(
            compared > 100 && refused >= 3,
            "{compared} compared, {refused} refused"
        );
        for (raw, want) in [
            ("DOI:10.1000/x", (220, "10.1000/x")),
            ("User__talk:x", (3, "X")),
        ] {
            let t = PageTitle::normalize(raw, &table, &Normalizers(s.registry)).unwrap();
            assert_eq!((t.namespace(), t.text()), want, "{raw:?}");
        }
    }

    // 0129 §2, A9; 22 §1.2 rule 14; 10 §1.3 rule 4: the same on a tenant with namespaces
    // of its own: a case-sensitive one, one whose name has two words, and a `resolver`
    // one with no normalizer named, which is what an entity source's namespace is
    // (`source_namespaces`).
    #[test]
    fn the_parser_agrees_with_title_in_a_tenants_own_namespaces() {
        let record = |id: i32, config: serde_json::Value| {
            (
                "t".to_string(),
                "namespace".to_string(),
                id.to_string(),
                config,
            )
        };
        let names = triplespace_projections::pages::TenantNames::from_rows(
            "t",
            &[
                record(
                    3000,
                    serde_json::json!({"canonical": "Gadget", "case": "case-sensitive",
                        "aliases": ["GD"]}),
                ),
                record(3002, serde_json::json!({"canonical": "Field notes"})),
                record(
                    3004,
                    serde_json::json!({"canonical": "Catalogue", "namespace_kind": "resolver"}),
                ),
            ],
        );
        let s = Site {
            config: names.config(),
            name: "t".into(),
            lang: "en".into(),
            registry: scatter_providers::Registry::default_registry(),
            namespaces: names.namespaces(),
        };
        let table = named_by(&names);
        let raws: Vec<String> = [
            "gadget:foo_bar",
            "GD:foo",
            "Gadget talk:foo_bar",
            "gadget__talk:foo",
            "field_notes:a  b",
            "Field  notes:a",
            "field notes talk:a",
            "Field__notes_talk:a",
            "catalogue:ab_12",
            "Catalogue:Ab 12",
            "Project:foo",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        let (compared, refused) = agreement(&s, &table, &raws);
        assert_eq!((compared, refused), (raws.len(), 0));
        let pair = |t: &str| resolve_title(&s, t).map(|t| (t.namespace(), t.text().to_string()));
        assert_eq!(pair("gadget:foo_bar"), Some((3000, "foo bar".into())));
        assert_eq!(pair("Gadget talk:foo_bar"), Some((3001, "Foo bar".into())));
        assert_eq!(pair("Field  notes:a"), Some((3002, "A".into())));
        assert_eq!(pair("catalogue:ab_12"), Some((3004, "Ab 12".into())));
    }

    /// Holds [`PageTitle::normalize`] over `table`, the parser's `parse_target` over the
    /// site's configuration and [`Site::title`] of what the parser found to one answer on
    /// each of `raws`; how many were titles, and how many all three refused.
    fn agreement(s: &Site, table: &Namespaces, raws: &[String]) -> (usize, usize) {
        let page = Title::new(0, "");
        let (mut compared, mut refused) = (0, 0);
        for raw in raws {
            // What only the parser reads: character references, a link relative to its
            // page, and an interwiki prefix, which `Title` has no table of.
            if raw.contains('&') || raw.trim_start().starts_with(['/', '.']) {
                continue;
            }
            let parsed = parse_target(raw, &s.config, &page).map(|t| t.title);
            if parsed.as_ref().is_some_and(|t| t.interwiki.is_some()) {
                continue;
            }
            // A link to the page itself (`[[#x]]`) is the parser's page, not a title.
            let parsed = parsed
                .filter(|t| !t.text.is_empty())
                .filter(|t| s.namespaces.get(t.namespace).is_some());
            let entity = parsed.as_ref().is_some_and(|t| {
                s.namespaces
                    .get(t.namespace)
                    .is_some_and(scatter_titles::Namespace::is_entity_namespace)
            });
            if entity {
                // An entity namespace's text is the ID normalizer's, which the parser
                // does not apply; `resolve_title` refuses these.
                continue;
            }
            let normal = PageTitle::normalize(raw, table, &Normalizers(s.registry));
            assert_eq!(
                normal.as_ref().map(|t| (t.namespace(), t.text())),
                parsed.as_ref().map(|t| (t.namespace, t.text.as_str())),
                "{raw:?}"
            );
            // And the title the server makes from the parser's is the same title.
            assert_eq!(
                parsed.as_ref().and_then(|t| s.title(t.namespace, &t.text)),
                normal,
                "{raw:?}"
            );
            match normal {
                Some(_) => compared += 1,
                None => refused += 1,
            }
        }
        (compared, refused)
    }

    // 0129 §2, A9; 22 §1.2 rule 14: the census's normalizer of a template's name stands
    // too (`scatter-wikitext-expand` depends on no workspace crate), and gives the text
    // `Title` gives in the Template namespace.
    #[test]
    fn the_census_normalizer_agrees_with_title() {
        let s = site();
        let own = [
            "cite_web ",
            "Cite  web",
            " infobox_person",
            "ßx",
            "éa",
            "A/b_c",
        ];
        let (_, calls) = sample_targets();
        let mut compared = 0;
        for raw in own.iter().map(|s| (*s).to_string()).chain(calls) {
            // A parser function, a variable, a parameter or a call into another namespace
            // is not a Template's name.
            let plain = !raw.trim().is_empty()
                && raw
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '/' | '-' | '.'));
            if !plain {
                continue;
            }
            let uses = scatter_wikitext_expand::census::scan(&format!("{{{{{raw}}}}}"));
            let Some(name) = uses.templates.iter().next() else {
                continue;
            };
            assert_eq!(uses.templates.len(), 1, "{raw:?}");
            assert_eq!(
                s.title(scatter_titles::TEMPLATE, &raw)
                    .as_ref()
                    .map(PageTitle::text),
                Some(name.as_str()),
                "{raw:?}"
            );
            compared += 1;
        }
        assert!(
            compared > own.len(),
            "the samples have template calls: {compared}"
        );
    }

    // 0129 §2, A9; 10 §2.1: `file-name` is `first-letter` with rules that refuse a name
    // and change nothing in one, so a file name `FileName` accepts is the File title's
    // text as `Title` has it.
    #[test]
    fn a_file_name_is_the_file_titles_text() {
        for raw in ["logo.png", " my_logo .PNG", "ßa.svg", "A  b.c.jpg"] {
            let name = scatter_files::FileName::normalize(raw).unwrap();
            assert_eq!(
                title(6, raw).as_ref().map(PageTitle::text),
                Some(name.as_str()),
                "{raw:?}"
            );
        }
    }

    // 0129 §2, A9; 10 §2.1: the server's normalizers of the entity namespaces.
    #[test]
    fn an_entity_namespaces_title_takes_its_own_normalizer() {
        use scatter_titles::Normalizers as _;
        let s = site();
        let n = Normalizers(s.registry);
        let item = s.namespaces.get(120).unwrap();
        let domain = s.namespaces.get(210).unwrap();
        assert_eq!(n.normalize(item, "q42").as_deref(), Some("Q42"));
        assert_eq!(n.normalize(item, "QQQ5").as_deref(), Some("Q5"));
        assert_eq!(n.normalize(item, "Paris"), None);
        assert_eq!(n.normalize(item, "Item:Q5"), None);
        assert_eq!(
            n.normalize(domain, "Wikipedia.ORG").as_deref(),
            Some("wikipedia.org")
        );
        // A normalizer the server does not have, on a namespace that is no resolver's.
        let unknown = scatter_titles::Namespace {
            normalizer: Some("no-such-normalizer".into()),
            ..item.clone()
        };
        assert_eq!(n.normalize(&unknown, "x"), None);
        // A resolver's namespace is `first-letter` by its case, which for DOI keeps it.
        let doi = s.namespaces.get(220).unwrap();
        assert_eq!(
            n.normalize(doi, "10.1000/x_Y").as_deref(),
            Some("10.1000/x Y")
        );
        let table = named("Librarybase");
        let t = |s: &str| {
            PageTitle::normalize(s, &table, &n).map(|t| (t.namespace(), t.text().to_string()))
        };
        assert_eq!(t("item:q42"), Some((120, "Q42".into())));
        assert_eq!(t("Item:QQQ5"), Some((120, "Q5".into())));
        assert_eq!(
            t("Domain:Wikipedia.ORG"),
            Some((210, "wikipedia.org".into()))
        );
        assert_eq!(t("Item:Paris"), None);
        // The entity an entity title names is the one its normal form names.
        for name in ["Item:q42", "item:QQQ5", "Domain:Wikipedia.org"] {
            let id = entity_of_title(&s, name).unwrap();
            let title = PageTitle::normalize(name, &table, &n).unwrap();
            let ns = s.namespaces.get(title.namespace()).unwrap();
            assert_eq!(
                ns.entity_id(title.text()).as_deref(),
                Some(id.as_str()),
                "{name}"
            );
        }
    }
}
