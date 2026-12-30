//! Titles at the site (0129 §2; 22 §1.2 rule 14): the namespace table the API told it of,
//! the [`Title`] of a title a reader typed, a title's namespace, and its talk page.
//!
//! A title a reader typed that the site compares or names a page by is a
//! [`scatter_titles::Title`], made by [`title`] over [`table`] and the site's
//! [`Normalizers`], so `foo_bar`, `Foo bar` and `foo  bar` are one page here as they are at
//! the server. A title the site only shows or hands on stays text as written; the server
//! normalizes what it is sent. A title the API answered with is the server's writing of
//! it, and its prefix is read as text; rule 14 lists what else is read by hand.

use scatter_titles::{Kind as NsKind, Namespace, Namespaces, Title};
pub use scatter_titles::{spaced, underscored};
use scatter_wikibase_model::id::EntityId;
use triplespace_client::{NamespaceName, OwnNamespace, SiteInfo};

/// The wiki's namespaces as the site knows them: the registry's, each under the names the
/// wiki gives it (`namespace_names`; 0008 A55), and the wiki's own (`own_namespaces`; 10
/// §1.3 rule 4). A title's prefix is read against it and a title is written from it, so
/// the site reads and writes a namespace as the API does (10 §3.5; 0008 A61). Project
/// and its talk namespace are under the site's name on a wiki whose API reports no name
/// for Project (a stock Wikibase), unless another namespace has that name.
#[must_use]
pub fn table(site: &SiteInfo) -> Namespaces {
    table_from(&site.own_namespaces, &site.namespace_names, &site.sitename)
}

/// [`table`] from its parts, for where no [`SiteInfo`] is at hand (the page's frame).
#[must_use]
pub fn table_from(own: &[OwnNamespace], names: &[NamespaceName], sitename: &str) -> Namespaces {
    let table = table_of(own, names);
    let name = sitename.trim();
    if name.is_empty()
        || name.contains(':')
        || names.iter().any(|n| n.id == 4)
        || table.by_any_name(name).is_some()
    {
        return table;
    }
    // A wiki whose API reports no names: Project and its talk namespace are under the
    // site's name, as the server and MediaWiki write them (10 §3.5).
    table.with_names([
        (4, Some(name.to_string()), Vec::new()),
        (5, Some(format!("{name} talk")), Vec::new()),
    ])
}

/// The name a namespace's titles are written under on this wiki: its local name, else
/// its canonical one.
fn written(ns: &Namespace) -> &str {
    ns.name.as_deref().unwrap_or(&ns.canonical)
}

/// [`table`] from its parts, without the site's name. The wiki's name for a registry
/// namespace is its local name here, which a title is written under; its canonical name
/// and its aliases are read. One of the wiki's own that the registry's rules refuse is
/// left out, as the server leaves it out.
#[must_use]
pub fn table_of(own: &[OwnNamespace], names: &[NamespaceName]) -> Namespaces {
    let mut table = Namespaces::embedded().with_names(names.iter().map(|n| {
        // The wiki's name for the namespace is the one its titles are written under, on
        // every surface (10 §3.5; 0008 A61); the canonical name and the aliases are read.
        let local = (!n.name.is_empty()).then(|| n.name.clone());
        let aliases = n
            .aliases
            .iter()
            .filter(|a| !a.is_empty())
            .cloned()
            .collect();
        (n.id, local, aliases)
    }));
    for n in own {
        let row = Namespace {
            id: n.id,
            canonical: n.canonical.clone(),
            name: None,
            kind: match n.kind.as_str() {
                "pages" => NsKind::Pages,
                "resolver" => NsKind::Resolver,
                "virtual" => NsKind::Virtual,
                _ => NsKind::Reserved,
            },
            content_models: Vec::new(),
            default_model: None,
            default_model_rules: Vec::new(),
            normalizer: None,
            case: n.case.clone(),
            subpages: false,
            talk: (n.id % 2 == 0).then_some(n.id + 1),
            enabled_by: None,
            aliases: n.aliases.clone(),
        };
        if let Ok(with) = table.with_tenant([row], &[]) {
            table = with;
        }
    }
    table
}

/// The site's normalizers of the namespaces whose rule is not `first-letter` (10 §2.1;
/// 0129 A10). `entity-id` is the ID grammar's canonical form (`q42` is `Q42`), without
/// the server's check that the wiki serves such an ID, which the site cannot make. A
/// resolver's namespace is in the `first-letter` form by its `case`, as the server's
/// titles of it are. A keyed type's key belongs to a crate the site's kit does not depend
/// on, so a title in a keyed type's namespace is no [`Title`] here: it stays text as
/// written, and the server normalizes it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Normalizers;

impl scatter_titles::Normalizers for Normalizers {
    fn normalize(&self, namespace: &Namespace, text: &str) -> Option<String> {
        if namespace.kind == NsKind::Resolver {
            return Some(scatter_titles::first_letter(namespace, text));
        }
        if namespace.normalizer.as_deref() == Some("entity-id") && !text.contains(':') {
            return EntityId::parse(text).ok().map(|id| id.as_str().to_string());
        }
        None
    }
}

/// The title a reader typed, in a URL or a form, as this wiki reads it; `None` where the
/// text is no title, or is in a namespace the site has no normalizer for.
#[must_use]
pub fn title(raw: &str, site: &SiteInfo) -> Option<Title> {
    Title::normalize(raw, &table(site), &Normalizers)
}

/// A title with its namespace's name as this wiki shows it ([`Title::prefixed`]): the
/// wiki's name for the namespace (`librarybase:Home`), which is the registry's local
/// name where the wiki gives none (`Interface:Foo`, not `MediaWiki:Foo`), else the
/// canonical name. The server writes the same name on every surface (10 §3.5).
#[must_use]
pub fn prefixed(title: &Title, table: &Namespaces) -> String {
    title.prefixed(table)
}

/// The page a reader named, written under the wiki's name ([`prefixed`]):
/// `librarybase:home`, `project:Home` and `Project:home` are `librarybase:Home` on a
/// wiki named `librarybase`, and `Project:Home` on one that fixes `Project` as the
/// namespace's name. Text that is no [`title`] is
/// returned as written, its underscores read as spaces and its ends trimmed, for the
/// server to normalize or refuse.
#[must_use]
pub fn page(raw: &str, site: &SiteInfo) -> String {
    let table = table(site);
    Title::normalize(raw, &table, &Normalizers)
        .map_or_else(|| spaced(raw).trim().to_string(), |t| prefixed(&t, &table))
}

/// Whether two titles as written name one page on this wiki: equal as [`Title`]s, or,
/// where either is none, equal as text with underscores read as spaces.
#[must_use]
pub fn same(a: &str, b: &str, site: &SiteInfo) -> bool {
    let table = table(site);
    let of = |s: &str| Title::normalize(s, &table, &Normalizers);
    match (of(a), of(b)) {
        (Some(a), Some(b)) => a == b,
        _ => spaced(a).trim() == spaced(b).trim(),
    }
}

/// The namespace a title's prefix names in a table, and the rest of the title as written;
/// `None` where there is no prefix or it names none. This reads the prefix alone, so it
/// answers for a title whose text the site cannot normalize (a keyed type's).
#[must_use]
pub fn prefix_of<'a, 't>(
    title: &'t str,
    table: &'a Namespaces,
) -> Option<(&'a Namespace, &'t str)> {
    let (prefix, rest) = title.split_once(':')?;
    if prefix.trim().is_empty() {
        return None;
    }
    Some((table.by_any_name(prefix)?, rest.trim()))
}

/// The rest of a title in the namespace numbered `id`, read by any name this wiki has for
/// it (`Benutzer:Alice` in 2 is `Alice`); `None` for a title in another namespace or none.
#[must_use]
pub fn rest_in(title: &str, id: i32, site: &SiteInfo) -> Option<String> {
    prefix_of(title, &table(site))
        .filter(|(ns, _)| ns.id == id)
        .map(|(_, rest)| rest.to_string())
}

/// A title's namespace on this wiki and the rest of it; the main namespace where the
/// prefix names none.
#[must_use]
pub fn split<'a>(title: &str, table: &'a Namespaces) -> Option<(&'a Namespace, String)> {
    if let Some((ns, rest)) = prefix_of(title, table) {
        return Some((ns, rest.to_string()));
    }
    Some((table.get(0)?, title.trim().to_string()))
}

/// A title's namespace number and canonical name in `table`, the wiki's ([`table`]): a
/// prefix is read by any name the wiki has for it, its own namespaces included (10 §1.3
/// rule 4); the main namespace where the prefix names none.
#[must_use]
pub fn namespace_of(title: &str, table: &Namespaces) -> (i32, String) {
    prefix_of(title, table).map_or((0, String::new()), |(ns, _)| (ns.id, ns.canonical.clone()))
}

/// The talk page of a title, written under the wiki's name for the talk namespace, as
/// the server writes it (10 §3.5; 0008 A61): `librarybase talk:Home` for
/// `librarybase:Home` or `Project:Home` on a wiki named `librarybase`. A title in a
/// namespace of the wiki's own has its talk namespace's where the subject holds pages
/// (10 §1.3 rule 4). A talk title is its own; `None` where the namespace has no talk
/// pages.
#[must_use]
pub fn talk_of(title: &str, site: &SiteInfo) -> Option<String> {
    let table = table(site);
    let (ns, rest) = match prefix_of(title, &table) {
        Some((ns, rest)) => (ns, rest.to_string()),
        None => (table.get(0)?, title.trim().to_string()),
    };
    if Namespaces::embedded().get(ns.id).is_none() {
        if ns.id % 2 == 1 {
            return Some(format!("{}:{rest}", written(ns)));
        }
        let talk = table.get(ns.talk?)?;
        return (ns.kind == NsKind::Pages && talk.kind == NsKind::Pages)
            .then(|| format!("{}:{rest}", written(talk)));
    }
    if ns.default_model.as_deref() == Some("triplespace-talk") {
        return Some(title.to_string());
    }
    let talk = table.get(ns.talk?)?;
    (talk.kind == NsKind::Pages).then(|| format!("{}:{rest}", written(talk)))
}

/// A special page's name from its title: `Special:Search/foo` → `Search`. The title's
/// head, before any `/`, is read as a [`Title`] of the registry, so the prefix is read in
/// any case and the name has its first letter upper-cased, as every title in a
/// `first-letter` namespace has; what follows the `/` is the page's own to read.
#[must_use]
pub fn special_name(title: &str) -> Option<String> {
    let head = title.split('/').next().unwrap_or(title);
    let t = Title::normalize(
        head,
        Namespaces::embedded(),
        &scatter_titles::FirstLetterOnly,
    )?;
    (t.namespace() == -1).then(|| t.text().to_string())
}

/// A title from a URL as the site holds it before it knows the wiki: text as written, its
/// underscores read as spaces and its ends trimmed, with a special page's head written
/// canonically (`special:search/a_b` is `Special:Search/a b`), since the site itself
/// serves those and reads the name and what follows the `/` from the title.
#[must_use]
pub fn from_url(raw: &str) -> String {
    let text = spaced(raw);
    let text = text.trim();
    let Some(name) = special_name(text) else {
        return text.to_string();
    };
    match text.split_once('/') {
        Some((_, rest)) => format!("Special:{name}/{rest}"),
        None => format!("Special:{name}"),
    }
}

/// The key of a subject page's tab on its talk page, as MediaWiki names it for the ID
/// `ca-nstab-…` (19 §5.10): `nstab-main` for the main namespace, `nstab-image` for `File:`,
/// and otherwise the namespace's canonical name in lower case, spaces as underscores
/// (`nstab-user`, `nstab-project`, `nstab-item`).
/// The wiki's own namespaces are read first, as [`namespace_of`] reads them.
#[must_use]
pub fn nstab_key(title: &str, table: &Namespaces) -> String {
    let name = match namespace_of(title, table).1.as_str() {
        "" => "main".to_string(),
        "File" => "image".to_string(),
        c => underscored(&c.to_lowercase()),
    };
    format!("nstab-{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    // 10 §1.3 rule 4: a title in the wiki's own namespace has its own talk namespace.
    #[test]
    fn own_namespaces_have_talk_pages() {
        let ns = |id, c: &str, a: &[&str], k: &str| OwnNamespace {
            id,
            canonical: c.into(),
            aliases: a.iter().map(|s| (*s).to_string()).collect(),
            kind: k.into(),
            case: None,
        };
        let own = SiteInfo {
            sitename: "Librarybase".into(),
            own_namespaces: vec![
                ns(3000, "Recipe", &["R"], "pages"),
                ns(3001, "Recipe talk", &[], "pages"),
                ns(3002, "MHC", &["mhc"], "resolver"),
                ns(3003, "MHC talk", &[], "reserved"),
            ],
            ..SiteInfo::default()
        };
        assert_eq!(
            talk_of("Recipe:Soup", &own).as_deref(),
            Some("Recipe talk:Soup")
        );
        assert_eq!(talk_of("r:Soup", &own).as_deref(), Some("Recipe talk:Soup"));
        assert_eq!(
            talk_of("Recipe talk:Soup", &own).as_deref(),
            Some("Recipe talk:Soup")
        );
        assert_eq!(talk_of("mhc:Q1", &own), None);
        // 10 §3.5; 0008 A61: the talk page is written under the wiki's name for the talk
        // namespace, whichever name the subject was given by.
        for subject in ["Project:Home", "librarybase:Home"] {
            assert_eq!(
                talk_of(subject, &own).as_deref(),
                Some("Librarybase talk:Home"),
                "{subject}"
            );
        }
        assert_eq!(
            talk_of("Main Page", &own).as_deref(),
            Some("Talk:Main Page")
        );
        let fixed = SiteInfo {
            sitename: "Librarybase".into(),
            namespace_names: vec![NamespaceName {
                id: 4,
                name: "Project".into(),
                aliases: vec!["LB".into()],
            }],
            ..SiteInfo::default()
        };
        assert_eq!(page("lb:home", &fixed), "Project:Home");
        assert_eq!(
            talk_of("Project:Home", &fixed).as_deref(),
            Some("Project talk:Home")
        );
    }

    #[test]
    fn subject_tab_keys() {
        let none = Namespaces::embedded();
        assert_eq!(nstab_key("Main Page", none), "nstab-main");
        assert_eq!(nstab_key("User:Alice", none), "nstab-user");
        assert_eq!(nstab_key("Project:Home", none), "nstab-project");
        assert_eq!(nstab_key("File:A.png", none), "nstab-image");
        let own = table_from(
            &[OwnNamespace {
                id: 3000,
                canonical: "Recipe Book".into(),
                aliases: vec!["R".into()],
                kind: "pages".into(),
                case: None,
            }],
            &[],
            "Librarybase",
        );
        // The key is the canonical name's, whatever name the wiki writes the title by.
        assert_eq!(nstab_key("Librarybase:Home", &own), "nstab-project");
        assert_eq!(nstab_key("r:Soup", &own), "nstab-recipe_book");
        assert_eq!(namespace_of("Recipe Book:Soup", &own).0, 3000);
        assert_eq!(namespace_of("Talk:Soup", &own).0, 1);
    }

    fn librarybase() -> SiteInfo {
        SiteInfo {
            sitename: "Librarybase".into(),
            mainpage: "Project:Home".into(),
            own_namespaces: vec![
                OwnNamespace {
                    id: 3000,
                    canonical: "Recipe".into(),
                    aliases: vec!["R".into()],
                    kind: "pages".into(),
                    case: Some("case-sensitive".into()),
                },
                OwnNamespace {
                    id: 3001,
                    canonical: "Recipe talk".into(),
                    aliases: Vec::new(),
                    kind: "pages".into(),
                    case: None,
                },
            ],
            namespace_names: vec![NamespaceName {
                id: 2,
                name: "Benutzer".into(),
                aliases: vec!["B".into()],
            }],
            ..SiteInfo::default()
        }
    }

    // 0129 §2; 22 §1.2 rule 14; 0008 A61: every spelling of a title is one `Title` at the
    // site, by the wiki's names for its namespaces, and is written under the wiki's name.
    #[test]
    fn spellings_of_a_title_are_one_page_at_the_site() {
        let site = librarybase();
        for s in [
            "Project:Foo bar",
            "project:foo_bar",
            "Librarybase:Foo  bar",
            " librarybase : foo_ bar ",
            ":Project:Foo_bar#Section",
        ] {
            assert_eq!(page(s, &site), "Librarybase:Foo bar", "{s:?}");
            assert_eq!(title(s, &site), title("Project:Foo bar", &site), "{s:?}");
            assert!(same(s, "Project:Foo bar", &site), "{s:?}");
        }
        assert_eq!(
            title("Project:Foo bar", &site).map(|t| t.namespace()),
            Some(4)
        );
        assert_eq!(page("benutzer:alice", &site), "Benutzer:Alice");
        assert_eq!(page("b:alice", &site), "Benutzer:Alice");
        assert_eq!(page("user:alice", &site), "Benutzer:Alice");
        // The registry's local name is the one written, as the server writes it.
        assert_eq!(page("mediawiki:foo_bar", &site), "Interface:Foo bar");
        assert_eq!(page("interface:foo_bar", &site), "Interface:Foo bar");
        assert_eq!(page("interface talk:foo", &site), "Interface talk:Foo");
        assert!(same("MediaWiki:Foo", "Interface:foo", &site));
        // A title's namespace is read by any name the wiki has for it.
        assert_eq!(
            rest_in("benutzer : Alice", 2, &site).as_deref(),
            Some("Alice")
        );
        assert_eq!(rest_in("user:Alice", 2, &site).as_deref(), Some("Alice"));
        assert_eq!(rest_in("User talk:Alice", 2, &site), None);
        assert_eq!(rest_in("Alice", 2, &site), None);
        assert_eq!(page("foo_bar", &site), "Foo bar");
        assert!(!same("Foo bar", "Project:Foo bar", &site));
        assert!(!same("Foo bar", "Foo baz", &site));
        // A namespace of the wiki's own keeps its case where it says so (10 §2.1), as
        // the server's title of it does.
        assert_eq!(page("r:soup_of the day", &site), "Recipe:soup of the day");
        assert!(!same("Recipe:soup", "Recipe:Soup", &site));
        assert_eq!(page("recipe talk:soup", &site), "Recipe talk:Soup");
        // An entity ID is in the grammar's canonical form; a resolver's title is in the
        // first-letter form by its case.
        assert_eq!(page("item:q42", &site), "Item:Q42");
        assert_eq!(page("Item:no such id", &site), "Item:no such id");
        assert_eq!(page("doi:10.1000/x", &site), "DOI:10.1000/x");
        // A keyed type's key is not the site's to normalize, and what is no title stays
        // text as written: the server normalizes or refuses it.
        assert_eq!(title("Domain:Example.ORG", &site), None);
        assert_eq!(page("Domain:Example.ORG", &site), "Domain:Example.ORG");
        assert_eq!(page(" a_[b] ", &site), "a [b]");
        assert!(same("a_[b]", "a [b]", &site));
        // The namespace is read from the prefix alone where the text is no title.
        let table = table(&site);
        assert_eq!(
            prefix_of("domain:Example.ORG", &table).map(|(n, r)| (n.id, r)),
            Some((210, "Example.ORG"))
        );
        assert_eq!(prefix_of("Nope:x", &table).map(|(n, _)| n.id), None);
        assert_eq!(prefix_of(":x", &table).map(|(n, _)| n.id), None);
    }

    // 0129 §2; 10 §3.5: a wiki whose API reports no names has Project under its site name.
    #[test]
    fn the_site_name_is_projects_name() {
        let site = SiteInfo {
            sitename: "My Wiki".into(),
            ..SiteInfo::default()
        };
        assert_eq!(page("my_wiki:home", &site), "My Wiki:Home");
        assert_eq!(page("project:home", &site), "My Wiki:Home");
        assert_eq!(page("project talk:home", &site), "My Wiki talk:Home");
        let named = SiteInfo {
            sitename: "Help".into(),
            ..SiteInfo::default()
        };
        assert_eq!(page("help:home", &named), "Help:Home");
    }

    // 0129 §2: a title from a URL is text as written, with a special page's head read
    // as a title.
    #[test]
    fn a_url_title_is_text_as_written_but_for_a_special_pages_head() {
        assert_eq!(from_url("Main_Page"), "Main Page");
        assert_eq!(from_url(" project:foo_bar "), "project:foo bar");
        assert_eq!(from_url(""), "");
        assert_eq!(
            from_url("Special:MovePage/foo_bar"),
            "Special:MovePage/foo bar"
        );
        assert_eq!(
            from_url("special:movePage/foo_bar"),
            "Special:MovePage/foo bar"
        );
        assert_eq!(from_url("SPECIAL:Search"), "Special:Search");
        // What follows the `/` is the page's own to read, whatever it holds.
        assert_eq!(from_url("Special:Search/[a]|b#c"), "Special:Search/[a]|b#c");
        assert_eq!(from_url("Special:"), "Special:");
    }

    #[test]
    fn names() {
        assert_eq!(special_name("special:Search/x").as_deref(), Some("Search"));
        assert_eq!(
            special_name("Special:Search/[a]|b").as_deref(),
            Some("Search")
        );
        assert_eq!(special_name("User:Search/Special:X").as_deref(), None);
        assert_eq!(special_name("Special:Search").as_deref(), Some("Search"));
        assert_eq!(special_name("Special:search/x").as_deref(), Some("Search"));
        assert_eq!(special_name("Special:").as_deref(), None);
        assert_eq!(special_name("Item:Q6").as_deref(), None);
    }
}
