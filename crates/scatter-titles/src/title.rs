//! A page's title in its normal form (0129 §2; 22 §1.2 rule 14; 10 §2.1).
//!
//! [`Title`] is a namespace number and the text within it, and its makers are the one
//! normalizer of a title: [`Title::normalize`], from a title as written with its prefix,
//! and [`Title::in_namespace`], from a namespace number and a text. Both end in the same
//! function, so a title has one normal form however it was reached. Text as written is a
//! `&str`, which no function that takes a `&Title` accepts.
//!
//! The normal form of a text depends on its namespace (10 §2.1). `first-letter` is applied
//! here: underscores read as spaces, runs of whitespace made one space, the ends trimmed,
//! and the first letter upper-cased unless the namespace is case-sensitive. `file-name` is
//! `first-letter` here too: its further rules refuse a name and change nothing in one, and
//! `scatter_files::FileName` keeps them. A namespace that names no normalizer (a talk
//! namespace, an entity source's) is `first-letter` by its `case`. Every other normalizer
//! (`entity-id`, a keyed type's, a resolver's) belongs to a crate this one cannot depend
//! on, so the caller passes them in as a [`Normalizers`] (22 §1.2 rule 3), which is given
//! the namespace's row and may answer with [`first_letter`] where that is the form its
//! caller compares.

use crate::{Namespace, Namespaces};

/// The normalizers of the namespaces whose rule is not `first-letter` (10 §2.1), which
/// the caller implements over the types that own them: `entity-id` over the entity ID
/// grammar, a keyed type's over its key.
pub trait Normalizers {
    /// The text of a title, trimmed and otherwise as written, in the normal form of the
    /// normalizer `namespace` names (its `normalizer`, which is neither `first-letter`
    /// nor `file-name`); `None` where the text is no title of the namespace, or the
    /// normalizer is not one the caller has.
    fn normalize(&self, namespace: &Namespace, text: &str) -> Option<String>;
}

/// No normalizer but `first-letter`: a title in a namespace with another is refused. For
/// a caller whose titles are all in the page namespaces.
#[derive(Debug, Clone, Copy, Default)]
pub struct FirstLetterOnly;

impl Normalizers for FirstLetterOnly {
    fn normalize(&self, _namespace: &Namespace, _text: &str) -> Option<String> {
        None
    }
}

/// A title in its normal form: a namespace and the text within it, with spaces.
///
/// The last of the types of 22 §1.2 rule 14 to be built, with `UserName`, `NameKey`,
/// `KeyId`, `ValueKey` and `EmailKey`: implements 0129 §2 (A11).
///
/// A function that compares titles takes a `&Title`:
///
/// ```
/// use scatter_titles::{FirstLetterOnly, Namespaces, Title};
/// fn find(_title: &Title) {}
/// let written = "project:foo_bar";
/// let title = Title::normalize(written, Namespaces::embedded(), &FirstLetterOnly).unwrap();
/// find(&title);
/// ```
///
/// and the text as written is not one:
///
/// ```compile_fail
/// use scatter_titles::{FirstLetterOnly, Namespaces, Title};
/// fn find(_title: &Title) {}
/// let written = "project:foo_bar";
/// let title = Title::normalize(written, Namespaces::embedded(), &FirstLetterOnly).unwrap();
/// find(&written);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Title {
    namespace: i32,
    text: String,
}

impl Title {
    /// A title as written, with its namespace prefix if it has one: `project:foo_bar` and
    /// `Project:Foo  bar` are one title. A leading `:` is dropped and a `#fragment` is
    /// left out. The prefix is any name `namespaces` gives a namespace (canonical, local,
    /// an alias), without regard to case and with its underscores and runs of whitespace
    /// read as one space each, as the text's are (`User__talk:x` is `User talk:X`); a
    /// prefix that names none is part of a title in the main namespace. `None` where the
    /// text is no title.
    #[must_use]
    pub fn normalize(
        input: &str,
        namespaces: &Namespaces,
        normalizers: &dyn Normalizers,
    ) -> Option<Self> {
        let s = input.trim();
        let s = s.strip_prefix(':').map_or(s, str::trim_start);
        let s = s.split_once('#').map_or(s, |(body, _)| body);
        if let Some((prefix, rest)) = s.split_once(':')
            && let Some(ns) = namespaces.by_any_name(&collapsed(prefix))
        {
            return Self::normal(ns, rest, normalizers);
        }
        Self::normal(namespaces.get(0)?, s, normalizers)
    }

    /// A title from a namespace number and a text within it, as a row or a parsed link
    /// gives them, through the same normalizer as [`Self::normalize`]. `None` where the
    /// table has no such namespace or the text is no title of it.
    #[must_use]
    pub fn in_namespace(
        namespace: i32,
        text: &str,
        namespaces: &Namespaces,
        normalizers: &dyn Normalizers,
    ) -> Option<Self> {
        Self::normal(namespaces.get(namespace)?, text, normalizers)
    }

    /// The one normalizer: the namespace's rule applied to a text.
    fn normal(ns: &Namespace, text: &str, normalizers: &dyn Normalizers) -> Option<Self> {
        let text = match ns.normalizer.as_deref() {
            None | Some("first-letter" | "file-name") => first_letter(ns, text),
            Some(_) => normalizers.normalize(ns, text.trim())?,
        };
        let bad = |c: char| matches!(c, '#' | '[' | ']' | '{' | '}' | '|' | '<' | '>');
        if text.is_empty() || text.chars().any(|c| bad(c) || c.is_control()) {
            return None;
        }
        Some(Self {
            namespace: ns.id,
            text,
        })
    }

    /// The namespace's number.
    #[must_use]
    pub fn namespace(&self) -> i32 {
        self.namespace
    }

    /// The text within the namespace, with spaces.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The title with its namespace's name in `namespaces`, the local name where the table
    /// has one: `Project:Foo bar`. A tenant's own names for the registry's namespaces (the
    /// site's name for Project) are in the table only if the caller put them there
    /// ([`Namespaces::with_names`]).
    #[must_use]
    pub fn prefixed(&self, namespaces: &Namespaces) -> String {
        if self.namespace == 0 {
            return self.text.clone();
        }
        match namespaces.get(self.namespace) {
            Some(ns) => {
                let name = ns.name.as_deref().unwrap_or(&ns.canonical);
                format!("{name}:{}", self.text)
            }
            None => format!("{}:{}", self.namespace, self.text),
        }
    }

    /// [`Self::prefixed`] as a URL spells it, with underscores for spaces and not
    /// percent-encoded: `Project:Foo_bar`.
    #[must_use]
    pub fn url(&self, namespaces: &Namespaces) -> String {
        underscored(&self.prefixed(namespaces))
    }
}

/// A title already in normal form, prefixed or not, as a URL spells it: underscores for
/// spaces. This is the one place a title's spaces become underscores; nothing reads the
/// result back as a title without normalizing it.
#[must_use]
pub fn underscored(title: &str) -> String {
    title.replace(' ', "_")
}

/// A title, or a part of one, as a URL or a form spells it, read as text: underscores as
/// spaces. The inverse of [`underscored`], and the one place a title's underscores are
/// read as spaces outside [`Title`]'s makers. It is no normalizer: nothing is trimmed,
/// folded or split, and the result is text as written, which only [`Title::normalize`]
/// and [`Title::in_namespace`] turn into a title. For text held for a reader or handed to
/// whoever normalizes it (the site, which sends it to the server), and for a bound of a
/// range of titles, which is compared with no row.
#[must_use]
pub fn spaced(text: &str) -> String {
    text.replace('_', " ")
}

/// The `first-letter` normal form of a text in a namespace (10 §2.1): underscores read as
/// spaces, runs of whitespace made one space, the ends trimmed, and the first letter
/// upper-cased unless the namespace's `case` is `case-sensitive`. [`Title`]'s makers apply
/// it to a namespace whose normalizer is `first-letter`, `file-name` or not named; a
/// [`Normalizers`] applies it where its caller compares a title of another namespace in
/// this form (the server, for a resolver's namespace).
#[must_use]
pub fn first_letter(namespace: &Namespace, text: &str) -> String {
    let text = collapsed(text);
    if namespace.case.as_deref() == Some("case-sensitive") {
        text
    } else {
        upper_first(&text)
    }
}

/// `_` as a space, whitespace runs collapsed, ends trimmed.
fn collapsed(s: &str) -> String {
    s.split(|c: char| c == '_' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn upper_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for the server's normalizers: `entity-id` upper-cases the first letter of
    /// a letter and digits, and nothing else is known.
    struct Ids;

    impl Normalizers for Ids {
        fn normalize(&self, namespace: &Namespace, text: &str) -> Option<String> {
            let mut chars = text.chars();
            let first = chars.next()?;
            let digits = chars.as_str();
            (namespace.normalizer.as_deref() == Some("entity-id")
                && first.is_ascii_alphabetic()
                && !digits.is_empty()
                && digits.chars().all(|c| c.is_ascii_digit()))
            .then(|| format!("{}{digits}", first.to_ascii_uppercase()))
        }
    }

    fn title(s: &str) -> Option<Title> {
        Title::normalize(s, Namespaces::embedded(), &Ids)
    }

    fn pair(s: &str) -> Option<(i32, String)> {
        title(s).map(|t| (t.namespace(), t.text().to_string()))
    }

    // 0129 §2; 22 §1.2 rule 14; 10 §2.1
    #[test]
    fn spellings_of_one_title_are_one_title() {
        let want = Some((4, "Foo bar".to_string()));
        for s in [
            "Project:Foo bar",
            "project:foo_bar",
            "Project:Foo  bar",
            " PROJECT : foo_ bar ",
            ":Project:Foo bar",
            "Project:Foo_bar#Section",
            "Project:\tfoo\u{a0}bar",
        ] {
            assert_eq!(pair(s), want, "{s:?}");
        }
        assert_eq!(pair("foo_bar"), Some((0, "Foo bar".into())));
        assert_eq!(pair("User_talk:harej"), Some((3, "Harej".into())));
        // A prefix's underscores and whitespace are read as the text's are.
        for s in [
            "User__talk:harej",
            "user  talk:harej",
            "User\ttalk:harej",
            "User\u{a0}talk:harej",
            " _User_ talk_ : harej",
        ] {
            assert_eq!(pair(s), Some((3, "Harej".into())), "{s:?}");
        }
        // A prefix that names no namespace is part of a main-namespace title.
        assert_eq!(pair("nope:foo"), Some((0, "Nope:foo".into())));
        // Only the first letter is changed.
        assert_eq!(pair("Project:fOO BAR"), Some((4, "FOO BAR".into())));
    }

    // 0129 §2; 22 §1.2 rule 14
    #[test]
    fn normalize_is_idempotent_and_both_makers_agree() {
        let table = Namespaces::embedded();
        for s in [
            "project:foo_bar",
            "ßtraße",
            "User talk: harej / archive_1",
            "Item:q42",
            "File:logo.PNG",
            "éa",
            "User__talk:x",
            "user  talk:x",
            "Project\ttalk:x",
        ] {
            let t = title(s).unwrap();
            assert_eq!(title(&t.prefixed(table)).as_ref(), Some(&t), "{s:?}");
            assert_eq!(title(&t.url(table)).as_ref(), Some(&t), "{s:?}");
            assert_eq!(
                Title::in_namespace(t.namespace(), t.text(), table, &Ids).as_ref(),
                Some(&t),
                "{s:?}"
            );
        }
        // The row maker normalizes what it is given.
        assert_eq!(
            Title::in_namespace(4, "foo__bar ", table, &Ids),
            title("Project:Foo bar")
        );
        assert_eq!(Title::in_namespace(99_999, "Foo", table, &Ids), None);
    }

    // 0129 §2; 10 §2.1: the case rule is the namespace's.
    #[test]
    fn a_case_sensitive_namespace_keeps_its_case() {
        let table = Namespaces::embedded()
            .with_tenant(
                [
                    Namespace {
                        case: Some("case-sensitive".into()),
                        talk: Some(3001),
                        ..own(3000, "Gadget")
                    },
                    own(3001, "Gadget talk"),
                ],
                &[],
            )
            .unwrap();
        let t = |s: &str| {
            Title::normalize(s, &table, &Ids).map(|t| (t.namespace(), t.text().to_string()))
        };
        assert_eq!(t("gadget:foo_bar"), Some((3000, "foo bar".into())));
        assert_eq!(t("Gadget talk:foo_bar"), Some((3001, "Foo bar".into())));
        assert_eq!(t("Project:foo"), Some((4, "Foo".into())));
    }

    fn own(id: i32, name: &str) -> Namespace {
        Namespace {
            id,
            canonical: name.into(),
            name: None,
            kind: crate::Kind::Pages,
            content_models: vec!["wikitext".into()],
            default_model: Some("wikitext".into()),
            default_model_rules: Vec::new(),
            normalizer: Some("first-letter".into()),
            case: None,
            subpages: false,
            talk: None,
            enabled_by: None,
            aliases: Vec::new(),
        }
    }

    // 0129 §2; 10 §2.1: a namespace's own normalizer is the caller's.
    #[test]
    fn another_normalizer_is_passed_in() {
        assert_eq!(pair("Item:q42"), Some((120, "Q42".into())));
        assert_eq!(pair("item: Q42 "), Some((120, "Q42".into())));
        assert_eq!(pair("Item:Paris"), None);
        // A talk namespace with no normalizer of its own is `first-letter`.
        assert_eq!(pair("Item talk:q42"), Some((121, "Q42".into())));
        // Without the normalizer, a title in such a namespace is refused.
        assert_eq!(
            Title::normalize("Item:Q42", Namespaces::embedded(), &FirstLetterOnly),
            None
        );
        // A normalizer the caller does not have refuses too.
        assert_eq!(pair("Domain:wikipedia.org"), None);
    }

    // 0129 §2
    #[test]
    fn what_is_no_title_is_refused() {
        for s in [
            "",
            "  ",
            "_",
            "Project:",
            "Project: _ ",
            "#Section",
            "a[b",
            "a]b",
            "a{b",
            "a}b",
            "a|b",
            "a<b",
            "a>b",
            "a\u{1}b",
        ] {
            assert_eq!(title(s), None, "{s:?}");
        }
        assert_eq!(
            Title::in_namespace(0, "a#b", Namespaces::embedded(), &Ids),
            None
        );
    }

    // 0129 §2
    #[test]
    fn a_title_is_written_with_its_namespaces_name() {
        let table = Namespaces::embedded();
        let t = title("project:foo_bar/baz qux").unwrap();
        assert_eq!(t.prefixed(table), "Project:Foo bar/baz qux");
        assert_eq!(t.url(table), "Project:Foo_bar/baz_qux");
        assert_eq!(title("foo bar").unwrap().url(table), "Foo_bar");
        // The registry's local name (0095 §1) is the one written, and is read.
        let i = title("MediaWiki:foo").unwrap();
        assert_eq!(i.prefixed(table), "Interface:Foo");
        assert_eq!(title("interface:foo"), Some(i));
        // A tenant's names, once in the table, are read and written.
        let named =
            table.with_names([(4, Some("Librarybase".to_string()), vec!["LB".to_string()])]);
        let l = Title::normalize("librarybase:foo", &named, &Ids).unwrap();
        assert_eq!(Some(&l), title("Project:Foo").as_ref());
        assert_eq!(Title::normalize("lb:foo", &named, &Ids).as_ref(), Some(&l));
        assert_eq!(
            Title::normalize("Project:foo", &named, &Ids).as_ref(),
            Some(&l)
        );
        assert_eq!(l.prefixed(&named), "Librarybase:Foo");
        assert_eq!(pair("Librarybase:foo"), Some((0, "Librarybase:foo".into())));
    }
}
