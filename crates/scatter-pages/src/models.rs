//! The content-model registry, embedding `docs/registry/content-models.toml` (0041 §3).

use std::sync::OnceLock;

use serde::Deserialize;

/// The registry file, as embedded.
pub const CONTENT_MODELS_TOML: &str = include_str!("../../../docs/registry/content-models.toml");

/// Where a model's content comes from (0041 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelSource {
    /// Full text stored in each page record; editable with `action=edit`.
    Text,
    /// The fold of an entity's change sets.
    Entity,
    /// The fold of a thread's records.
    Thread,
    /// Other pages; no records of its own.
    Composite,
    /// A page's statement change sets.
    Statements,
}

/// One content model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentModel {
    /// Its ID, as `contentmodel` reports it.
    pub id: String,
    /// Where its content comes from; absent for a reserved model.
    pub source: Option<ModelSource>,
    /// MediaWiki's `contentformat`, where there is one.
    pub format: Option<String>,
    /// Who defines it: `mediawiki`, a MediaWiki extension's name, `generic` or `triplespace`.
    pub origin: String,
    /// The MediaWiki core model its content is written as for a wiki without Triplespace
    /// (0130 §2); `None` for a model MediaWiki or an extension has, which is written as itself.
    pub mediawiki: Option<String>,
    /// Whether `action=edit` can change it.
    pub direct_editing: bool,
    /// Served here (`implemented`), rather than only reserved.
    pub implemented: bool,
}

#[derive(Deserialize)]
struct Row {
    id: String,
    status: String,
    #[serde(default)]
    origin: String,
    #[serde(default)]
    mediawiki: Option<String>,
    #[serde(default)]
    source: Option<ModelSource>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    direct_editing: bool,
    #[serde(default)]
    retired: bool,
}

#[derive(Deserialize)]
struct File {
    model: Vec<Row>,
}

/// The registry.
#[derive(Debug, Clone)]
pub struct ContentModels {
    models: Vec<ContentModel>,
}

impl ContentModels {
    /// The embedded registry.
    ///
    /// # Panics
    ///
    /// If the embedded file does not parse, which its test rules out.
    #[must_use]
    pub fn embedded() -> &'static ContentModels {
        static R: OnceLock<ContentModels> = OnceLock::new();
        R.get_or_init(|| Self::parse(CONTENT_MODELS_TOML).expect("the embedded registry parses"))
    }

    /// Parses a registry file.
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let f: File = toml::from_str(text)?;
        Ok(Self {
            models: f
                .model
                .into_iter()
                .filter(|r| !r.retired)
                .map(|r| ContentModel {
                    implemented: r.status == "implemented",
                    id: r.id,
                    source: r.source,
                    format: r.format,
                    origin: r.origin,
                    mediawiki: r.mediawiki,
                    direct_editing: r.direct_editing,
                })
                .collect(),
        })
    }

    /// A model by ID.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ContentModel> {
        self.models.iter().find(|m| m.id == id)
    }

    /// What a revision of model `id` is written as for MediaWiki (implements 0130 §2): the core model
    /// the registry names, or the model itself where MediaWiki or an extension has it.
    /// An unknown model is `text`, which any wiki can hold.
    #[must_use]
    pub fn for_mediawiki(&self, id: &str) -> &str {
        match self.get(id) {
            Some(m) => m.mediawiki.as_deref().unwrap_or(&m.id),
            None => "text",
        }
    }

    /// Every model.
    pub fn iter(&self) -> impl Iterator<Item = &ContentModel> {
        self.models.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_registry_parses() {
        let r = ContentModels::embedded();
        let w = r.get("wikitext").expect("wikitext");
        assert_eq!(w.source, Some(ModelSource::Text));
        assert_eq!(w.format.as_deref(), Some("text/x-wiki"));
        assert!(w.direct_editing && w.implemented);
        assert_eq!(
            r.get("wikibase-item").and_then(|m| m.source),
            Some(ModelSource::Entity)
        );
        assert!(!r.get("css").expect("reserved").implemented);
        assert!(r.get("nonsense").is_none());
    }

    /// 0130 §2: a model that only Triplespace has says what MediaWiki holds in its place, and
    /// names a model of MediaWiki's core. A new model without one fails here.
    #[test]
    fn every_model_has_a_form_in_mediawiki() {
        let r = ContentModels::embedded();
        for m in r.iter().filter(|m| m.implemented) {
            let ours = matches!(m.origin.as_str(), "generic" | "triplespace");
            assert_eq!(
                m.mediawiki.is_some(),
                ours,
                "`{}` ({}): `mediawiki` is for the models no MediaWiki extension provides",
                m.id,
                m.origin
            );
            let held = r.get(r.for_mediawiki(&m.id)).expect("a registered model");
            assert!(
                !ours || held.origin == "mediawiki",
                "`{}` is written as `{}`, which MediaWiki's core does not have",
                m.id,
                held.id
            );
        }
        assert_eq!(r.for_mediawiki("markdown"), "text");
        assert_eq!(r.for_mediawiki("wikitext"), "wikitext");
        assert_eq!(r.for_mediawiki("Scribunto"), "Scribunto");
        assert_eq!(r.for_mediawiki("nonsense"), "text");
    }

    /// A retired model is not served: `triplespace-notation` "(was `triplespace-osm-tag`)"
    /// (0041 §3), so the old ID does not resolve.
    #[test]
    fn retired_models_are_not_served() {
        let r = ContentModels::parse(CONTENT_MODELS_TOML).expect("parses");
        assert!(r.get("triplespace-osm-tag").is_none());
        assert!(r.get("triplespace-notation").is_some());
    }
}
