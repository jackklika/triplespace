//! The erasure battery's hidings (03 §9.11 step 2, hide; 0126 §3): one test for each kind
//! of target a hiding is written on through a served route. Each plants the marker test's
//! fixtures open ([`super::battery::plant`]), sends that test's reads with no credential
//! ([`fill`]), and then hides through the route that writes the ACL record on a live
//! instance, so that the record reaches the dispatch of a hiding (03 §9.10); none writes a
//! row of `view.acl` itself.
//!
//! **What a hiding is held to.** The log and the tables that are filtered when they are
//! read keep what is hidden, so each marker is still in a column of `log`, and of `view`
//! where it was, after the hiding ([`seen_first`]): there is no search of the stores for
//! what a hiding left. What is held is step 4 ([`outputs_gone`]): every answer that held a
//! marker carried a tag the hiding queued, and no read with no credential answers with one
//! again, from when the hiding answers: the outputs a worker brings up to date, the
//! stored reports and the update stream, wait for it no more than the others do (0126
//! A51). Where the item is hidden, the item its statement is projected onto and the other
//! member of that one's cluster no longer name it (0126 A49, A50). A reader the
//! restriction admits is still answered, which each test holds by a read as the owner;
//! the test of a record's parts holds it for each part by [`Read`] (0126 A63).
//!
//! The kinds of target with a test here are in [`HIDDEN`], and those with none in
//! [`NOT_HIDDEN`], each with the request that would write one and the refusal it meets,
//! so that the day a route serves one that test fails. Each test says which answers its
//! hiding reached by the tenant's tag alone, and which by no tag ([`found`]), both ways.

use super::battery::{
    ALL, COMMENTS, FILE, FIRSTS, Filled, InL1, Planted, Reached, TenantTag, fill, fill_about,
    fill_withholding, ok, outputs_gone, plant, purge_mark, queued_since, seen_first, tags_of,
};
use super::erasure::drain;
use super::marker::{
    self, FILE_TEXT, FIRST_BODY, FIRST_CATEGORY, FIRST_LINK, Hiding, ITEM_ALIAS, ITEM_DESCRIPTION,
    ITEM_EXTERNAL, ITEM_FIRST_DESC, ITEM_FIRST_LABEL, ITEM_LABEL, ITEM_SUMMARY, ITEM_VALUE,
    MESSAGE_BODY, REPLY_TEXT, SEALED_BODY, SEALED_CATEGORY, SEALED_SECOND, SEALED_SUMMARY,
    SEALED_TITLE, SEALED_WANTED, SEALED_WORD, SUB_BODY, SUB_TITLE, THREAD_LINK, THREAD_SUBJECT,
    THREAD_TEXT,
};
use super::*;
use scatter_actors::acl::Target;
use std::collections::BTreeSet;
use triplespace_db::stores::{Act, Allowance};

/// Every text of the page and of the subpage it encloses.
const PAGE: &[&str] = &[
    SEALED_TITLE,
    FIRST_BODY,
    FIRST_LINK,
    FIRST_CATEGORY,
    SEALED_BODY,
    SEALED_WORD,
    SEALED_SECOND,
    SEALED_WANTED,
    SEALED_CATEGORY,
    SEALED_SUMMARY,
    SUB_TITLE,
    SUB_BODY,
];

/// What a deletion hides of the page: its texts and its revisions' summaries. Its title
/// stays, in the public log's event of the deletion and in its subpage's title, and the
/// subpage is no part of it.
const DELETED: &[&str] = &[
    FIRST_BODY,
    FIRST_LINK,
    FIRST_CATEGORY,
    SEALED_BODY,
    SEALED_WORD,
    SEALED_SECOND,
    SEALED_WANTED,
    SEALED_CATEGORY,
    SEALED_SUMMARY,
];

/// Every text of the thread a talk page encloses: its subject, its opening post, the
/// title that post links to, and the reply.
const THREAD: &[&str] = &[THREAD_SUBJECT, THREAD_TEXT, THREAD_LINK, REPLY_TEXT];

/// Every text of the item.
const ITEM: &[&str] = &[
    ITEM_FIRST_LABEL,
    ITEM_FIRST_DESC,
    ITEM_LABEL,
    ITEM_DESCRIPTION,
    ITEM_ALIAS,
    ITEM_VALUE,
    ITEM_EXTERNAL,
    ITEM_SUMMARY,
];

/// The reason of a block, which is the comment of its log event.
const EVENT_REASON: &str = "hideeventreason9181";
/// An account whose name a block hides, and what it wrote under it.
const HIDE_USER: &str = "Hidename9182";
const HIDE_ALIAS: &str = "Hidealias9183";
/// A set made confidential with its members.
const HIDE_SET: &str = "Hideset9184";
/// An account that writes one revision of the page and does nothing else, so that every
/// answer about the page that names it names it as that revision's user.
const REV_USER: &str = "Hiderev9185";
/// The summary of an item's change set, in the test of a deleted entity's history.
const GONE_SUMMARY: &str = "gonesummary9186";
/// The label and the description of the other local member of an item's cluster.
pub(super) const TWIN_LABEL: &str = "Twinlabel9187";
pub(super) const TWIN_DESC: &str = "twindescription9188";

/// The kinds of ACL target a served route writes a hiding on, each with the test of it
/// here. With [`NOT_HIDDEN`] it names every kind there is
/// ([`every_kind_of_target_is_hidden_or_named`]).
const HIDDEN: &[(&str, &str)] = &[
    (
        "page",
        "a_page_made_confidential_is_in_no_answer, a_talk_page_made_confidential_is_in_no_answer, \
         a_deleted_page_is_in_no_answer",
    ),
    (
        "entity",
        "an_entity_made_confidential_is_in_no_answer, a_deleted_entity_is_in_no_answer, \
         a_hidden_member_of_a_cluster_is_in_no_answer_about_the_others",
    ),
    ("record", "the_hidden_parts_of_a_record_are_in_no_answer"),
    ("actor", "a_hidden_name_is_in_no_answer"),
    ("namespace", "a_namespace_made_confidential_is_in_no_answer"),
    ("tenant", "a_wiki_made_private_is_in_no_answer"),
    ("set", "a_set_made_confidential_is_in_no_answer"),
];

/// The kinds of target no hiding is tested on, why, and the request that would write one
/// with the code it is refused with: `PUT` of a path under the REST root, or a form of
/// `action=revisiondelete`. The last is no kind of its own: it is the record of an
/// upload, whose ACL would hide a file's version.
const NOT_HIDDEN: &[(&str, &str, &str, &str)] = &[
    (
        "graph",
        "graph ACLs are deferred (09 §4.6): no route writes one",
        "/acl/graph/wikibase",
        "ts-not-supported",
    ),
    (
        "statement",
        "no route writes an ACL on a statement, and nothing reads one",
        "/acl/statement/Q1$00000000-0000-0000-0000-000000000000",
        "ts-not-supported",
    ),
    (
        "property",
        "no route writes an ACL on a property, and nothing reads one",
        "/acl/property/P1",
        "ts-not-supported",
    ),
    (
        "blob",
        "an ACL on a file's bytes is a takedown, an act of its own at instance scope with \
         tests of its own (`upload`), and this route writes none",
        "/acl/blob/1",
        "ts-not-supported",
    ),
    (
        "record of an upload",
        "hiding a file's version waits on files: `type=oldimage` is not served",
        "action=revisiondelete&type=oldimage&ids=1&hide=content",
        "ts-not-supported",
    ),
];

/// The kind of a target, as its key names it. The match names every variant, so a kind
/// added to the model does not compile here until it is given a name, which
/// [`every_kind_of_target_is_hidden_or_named`] then asks [`HIDDEN`] or [`NOT_HIDDEN`] for.
fn kind_of(target: &Target) -> &'static str {
    match target {
        Target::Graph(_) => "graph",
        Target::Namespace(_) => "namespace",
        Target::Page(_) => "page",
        Target::Entity(_) => "entity",
        Target::Statement(_) => "statement",
        Target::Property(_) => "property",
        Target::Record { .. } => "record",
        Target::Actor(_) => "actor",
        Target::Blob(_) => "blob",
        Target::Tenant(_) => "tenant",
        Target::Set(_) => "set",
    }
}

/// A key of each kind of target, as a record of the log is keyed.
const KEYS: &[&str] = &[
    "acl:graph:wikibase",
    "acl:namespace:4",
    "acl:page:7",
    "acl:entity:Q1",
    "acl:statement:Q1$00000000-0000-0000-0000-000000000000",
    "acl:property:P1",
    "acl:record:1:2",
    "acl:actor:actor:1",
    "acl:blob:1",
    "acl:tenant:lbwiki",
    "acl:set:1",
];

/// 0126 §3; 03 §9.11 step 2, hide: every kind of ACL target is one a test here hides
/// through a served route, or one named with why none does; neither list names a kind
/// the model does not have, and none is in both.
#[test]
fn every_kind_of_target_is_hidden_or_named() {
    let kinds: BTreeSet<&str> = KEYS
        .iter()
        .map(|key| kind_of(&Target::parse(key).unwrap_or_else(|e| panic!("{key}: {e}"))))
        .collect();
    assert_eq!(kinds.len(), KEYS.len(), "a kind has two keys, or none");
    let hidden: BTreeSet<&str> = HIDDEN.iter().map(|(kind, _)| *kind).collect();
    let named: BTreeSet<&str> = NOT_HIDDEN
        .iter()
        .map(|(kind, _, _, _)| *kind)
        .filter(|kind| *kind != "record of an upload")
        .collect();
    assert!(
        hidden.is_disjoint(&named),
        "hidden and named as not: {:?}",
        hidden.intersection(&named).collect::<Vec<_>>()
    );
    let both: BTreeSet<&str> = hidden.union(&named).copied().collect();
    assert_eq!(
        both, kinds,
        "the kinds a test hides or names, against the kinds of target there are"
    );
}

/// 0126 §3; 03 §9.11 step 2, hide: each kind of target of [`NOT_HIDDEN`] still has no
/// route that writes a hiding on it. The owner asks for each and is refused with the code
/// listed, so that this fails the day a route serves one, and its kind then needs a test.
#[tokio::test(flavor = "multi_thread")]
async fn a_kind_with_no_hiding_has_no_route() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (_, app, mut alice) = instance("hidenoroute").await;
    grant(&app, "Alice", "suppress").await;
    grant(&app, "Alice", "board").await;
    let at = alice.csrf().await;
    for (kind, _, request, code) in NOT_HIDDEN {
        if let Some(form) = request.strip_prefix("action=") {
            let r = alice
                .api_post(&format!("action={form}&reason=test&token={}", enc(&at)))
                .await;
            assert_eq!(r["error"]["code"], *code, "{kind}: {r}");
        } else {
            let path: String = request.split('/').map(enc).collect::<Vec<_>>().join("/");
            let r = alice
                .rest(
                    "PUT",
                    &path,
                    Some(json!({"restrictions": {"read": {"group": "board"}}, "token": at})),
                )
                .await;
            assert_eq!(r.body["code"], *code, "{kind}: {} {}", r.status, r.body);
            assert_eq!(r.status, StatusCode::BAD_REQUEST, "{kind}: {}", r.body);
        }
    }
}

/// One read with no credential, of a path of the Action API's.
async fn open(b: &Battery, query: &str) -> marker::Got {
    let uri = format!("/w/api.php?{query}&format=json");
    let got = marker::ask(&b.alice.router, None, "GET", &uri, None).await;
    assert_ne!(got.status, 429, "{uri}");
    got
}

/// Fails unless the owner, whom every restriction of these tests admits, is answered
/// `marker` by `query`: a hiding hides from those it does not admit, and from no one
/// else.
async fn admitted(b: &mut Battery, query: &str, marker: &str) {
    let v = b.alice.api(query).await;
    assert!(
        v.to_string()
            .to_lowercase()
            .contains(&marker.to_lowercase()),
        "a reader the restriction admits is not answered `{marker}` by {query}: {v}"
    );
}

/// Steps 3 and 4 of a hiding of `markers` (03 §9.11). The log and the tables read through
/// a filter keep each marker, before the queues are consumed and after; every answer of
/// step 1 that held one carried a tag the hiding queued, and no read with no credential
/// answers with one again ([`outputs_gone`]).
async fn hidden(
    b: &Battery,
    filled: &Filled,
    markers: &[&'static str],
    tags: &BTreeSet<String>,
    tenant_tag: TenantTag,
    in_l1: InL1,
) -> Reached {
    seen_first(&b.database, markers).await;
    let reached = outputs_gone(b, filled, markers, tags, Act::Hide, tenant_tag, in_l1).await;
    match in_l1 {
        InL1::Gone => assert!(
            reached.purged > 0,
            "no answer that held a marker carried a subject's tag the hiding queued"
        ),
        InL1::Unreachable(_) => assert!(
            !reached.by_tenant.is_empty(),
            "no answer that held a marker was reached by the tenant's tag alone, which a \
             hiding of the whole tenant's answers queues"
        ),
    }
    seen_first(&b.database, markers).await;
    reached
}

/// The answers about one subject that hold another entity's label, which are not tagged
/// with it (03 §10.3): no tag of the hidden entity's own reaches one. A confidential
/// restriction reaches them by the tenant's tag (0126 A53); an ordinary deletion leaves
/// them to a proxy's `s-maxage`, as the battery's `UNPURGED_KNOWN` lists.
const LABEL_READERS: &[&str] = &["GET /wiki/Special:EntityData/{file}", "action=parse"];

/// What a hiding found, exactly: the answers only the tenant's tag reached, and those no
/// queued tag did. A hiding that stops leaving one, or leaves another, fails here: so an
/// answer about a hidden thing that no longer carries a tag of its own is not passed over
/// because the tenant's reached it.
fn found(reached: &Reached, by_tenant: &[&'static str], unpurged: &[&'static str]) {
    assert_eq!(
        reached
            .by_tenant
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        by_tenant.iter().copied().collect::<BTreeSet<_>>(),
        "the answers the tenant's tag alone reached"
    );
    assert_eq!(
        reached.known,
        unpurged.iter().copied().collect::<BTreeSet<_>>(),
        "the answers no tag of the hiding reached"
    );
}

/// The entities that show the item's statement as theirs: the item it is part of, onto
/// which an inverse rule projects it, and the other member of that one's cluster.
fn shown_by(p: &Planted) -> [&str; 2] {
    [&p.whole, marker::LOADED_OPEN]
}

/// The battery's instance with the fixtures planted open, and the owner in `board`, the
/// group every restriction of these tests admits.
async fn planted(name: &str) -> (Battery, Planted) {
    let mut b = instance_for_battery(name).await;
    let p = plant(&mut b).await;
    grant(&b.app, "Alice", "board").await;
    (b, p)
}

/// The query that reads the page's current text.
fn page_text(p: &Planted) -> String {
    format!(
        "action=query&prop=revisions&rvprop=content&rvslots=main&pageids={}",
        p.page
    )
}

/// 0126 §3; 03 §9.11 step 2, hide, a page: a page made confidential to a group by
/// `action=protect` is, with the subpage it encloses, in no answer to a reader with no
/// account; every answer that held a text of either carried a tag the restriction queued;
/// the log and the views keep them, and the group reads them. An export job's file that
/// a reader outside the group wrote while the page was open is still that reader's to
/// fetch, which the registry allows a hiding until `export.keep_days` (0126 A20): the
/// test asks the registry, and fails if the file holds the page and its entry does not
/// say so.
///
/// 0127 §2 (A14): the tags queued are the page's and that of the subpage it encloses, and
/// each answer of `GET /record/{partition}/{offset}` for a record written to one of them
/// carries that page's tag. The first run of this test found the subpage's answers and
/// the records' under no queued tag. This page is the home of no thread: the threads a
/// restricted page encloses are [`a_talk_page_made_confidential_is_in_no_answer`]'s.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_made_confidential_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidepage").await;
    let db = direct(&b.database).await;
    // An export of the page by a reader who will not be in the group.
    let mut erin = account(&b.alice.router, "Erin", "erin-secret-1234").await;
    let jobs = marker::exports(&mut erin, &b.database, &b.app, &p.fixtures.sealed).await;
    let file = format!("/w/rest.php/triplespace/v0/export/{}", jobs[0]);
    let fetch = async |b: &Battery, erin: &Client| {
        marker::ask(&b.alice.router, erin.cookie.as_deref(), "GET", &file, None).await
    };
    let got = fetch(&b, &erin).await;
    assert_eq!(got.status, 200, "{}", got.text);
    assert!(got.text.contains(SEALED_BODY), "the file holds the page");

    let filled = fill(&mut b, &p, PAGE).await;
    let tags = tags_of(&b.database, &[], &[p.page, p.sub]).await;
    marker::hide(
        &mut b.alice,
        &db,
        &Hiding::Protect {
            title: p.fixtures.sealed.clone(),
            protections: "read=board",
            talk: false,
        },
    )
    .await;
    let reached = hidden(&b, &filled, PAGE, &tags, TenantTag::Queued, InL1::Gone).await;
    found(&reached, &[], &[]);
    admitted(&mut b, &page_text(&p), SEALED_BODY).await;

    // The reader outside the group no longer reads the page, and still fetches the file.
    let outside = erin.api(&page_text(&p)).await;
    assert!(
        !outside.to_string().contains(SEALED_BODY),
        "a reader outside the group is answered the page: {outside}"
    );
    let got = fetch(&b, &erin).await;
    let outputs = triplespace_db::stores::outputs().unwrap();
    let allowance = outputs
        .iter()
        .find(|o| o.name == "export-files")
        .expect("the registry's entry of an export job's files")
        .may_hold_after(Act::Hide);
    if got.status == 200 && got.text.contains(SEALED_BODY) {
        assert!(
            matches!(allowance, Allowance::Until(_)),
            "an export's file holds a page hidden since, which its entry does not allow"
        );
        eprintln!("battery: `{SEALED_BODY}` is still in {file} (export-files, {allowance:?})");
    } else {
        assert_eq!(
            allowance,
            Allowance::Nothing,
            "a hiding now takes an export's file ({}): its entry is to say so",
            got.status
        );
    }
}

/// 0126 §3; 03 §9.11 step 2, hide, a page that is the home of a thread: a talk page made
/// confidential to a group by `PUT /acl/page/{id}` hides the thread homed on it (09
/// §4.4). The thread's subject, its posts and the title a post links to are in no answer
/// to a reader with no account; each answer that held one carried a tag the restriction
/// queued; the group reads the thread.
///
/// 0127 §2 (A14): the restriction is written on the talk page, and the thread is a page
/// of its own whose answers carry its own tag, so the restriction queues the thread's
/// tag with the talk page's. That is held twice: the thread's tag is in the queue, and
/// an answer of step 1 that held a text of the thread carried the thread's tag and not
/// the talk page's, which step 4 then needs queued.
///
/// 0047 §4.5 (A47); 21 §2.5: the stored reports are recomputed for the thread as for its
/// home. The first run of this test found Special:WantedPages still listing the title
/// that only the thread's post links to, after the worker had run.
#[tokio::test(flavor = "multi_thread")]
async fn a_talk_page_made_confidential_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidetalk").await;
    let db = direct(&b.database).await;
    let talk = p.fixtures.talk_id;
    let filled = fill(&mut b, &p, THREAD).await;
    let (talk_tag, thread_tag) = (format!("page:{talk}"), format!("page:{}", p.thread));
    let by_thread_alone = filled
        .seen
        .iter()
        .filter(|s| !s.held.is_empty())
        .filter(|s| s.tags.contains(&thread_tag) && !s.tags.contains(&talk_tag))
        .count();
    assert!(
        by_thread_alone > 0,
        "no answer that held a text of the thread carried the thread's tag without the \
         talk page's, so nothing here needs the thread's tag queued"
    );
    let tags = tags_of(&b.database, &[], &[talk, p.thread]).await;
    marker::hide(&mut b.alice, &db, &Hiding::Page { id: talk }).await;
    let queued = queued_since(&db, filled.since).await;
    assert!(
        queued.contains(&talk_tag) && queued.contains(&thread_tag),
        "a restriction on a thread's home queues the home's tag and the thread's: {queued:?}"
    );
    let reached = hidden(&b, &filled, THREAD, &tags, TenantTag::Queued, InL1::Gone).await;
    found(&reached, &[], &[]);
    let own = b
        .alice
        .rest("GET", &format!("/thread/{}", p.thread), None)
        .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    let own = own.body.to_string();
    assert!(
        own.contains(THREAD_SUBJECT) && own.contains(THREAD_TEXT) && own.contains(REPLY_TEXT),
        "a reader the restriction admits is not answered the thread: {own}"
    );
}

/// 0126 §3; 09 §4.4; 0127 A15: a confidential restriction on a page that takes its talk
/// page with it (`talk`) hides the talk page and the threads it is home to, whose answers
/// carry their own tags and not the subject's: each is queued, and no read with no
/// credential answers with a text of the thread again.
#[tokio::test(flavor = "multi_thread")]
async fn a_talk_page_taken_with_its_page_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidetaken").await;
    let db = direct(&b.database).await;
    let talk = p.fixtures.talk_id;
    let info = b
        .alice
        .api("action=query&prop=info&titles=Project:Hush")
        .await;
    let subject = info["query"]["pages"][0]["pageid"]
        .as_u64()
        .unwrap_or_else(|| panic!("the thread's subject page: {info}"));
    assert_ne!(subject, talk);
    let filled = fill(&mut b, &p, THREAD).await;
    let (talk_tag, thread_tag) = (format!("page:{talk}"), format!("page:{}", p.thread));
    let tags = tags_of(&b.database, &[], &[subject, talk, p.thread]).await;
    let at = b.alice.csrf().await;
    let r = b
        .alice
        .rest(
            "PUT",
            &format!("/acl/page/{subject}"),
            Some(json!({"restrictions": {"read": {"group": "board"}},
                "talk": true, "token": at})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["acl"]["talk"], true, "{}", r.body);
    let queued = queued_since(&db, filled.since).await;
    assert!(
        queued.contains(&talk_tag) && queued.contains(&thread_tag),
        "a restriction that takes the talk page queues its tag and its thread's: {queued:?}"
    );
    let reached = hidden(&b, &filled, THREAD, &tags, TenantTag::Queued, InL1::Gone).await;
    found(&reached, &[], &[]);
}

/// 0126 §3; 03 §9.11 step 2, hide, a page deleted: `action=delete` hides a page's texts
/// and its revisions' summaries from a reader with no account, in every answer, with a tag
/// queued for each answer that held one; its title stays in the public log, and the
/// deleted revisions stay in the log and the views, for those who may read them. It is
/// suggested to nobody from when the deletion answers, a list L1 kept before it included
/// (0126 A52).
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_page_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidedeleted").await;
    let db = direct(&b.database).await;
    // 0020 §1 (A26): the page's history by its target alone, while the page is live.
    let history = format!(
        "/w/rest.php/triplespace/v0/activity?target=page%3A{}",
        p.page
    );
    let got = marker::ask(&b.alice.router, None, "GET", &history, None).await;
    assert_eq!(got.status, 200, "{}", got.text);
    assert!(
        got.text.contains("\"kind\":\"edit\"") && got.text.contains(SEALED_SUMMARY),
        "a live page's history, read with no account, holds its revisions' rows: {}",
        got.text
    );
    let suggest = format!(
        "/w/rest.php/triplespace/v0/suggest?q={}&language=en",
        &SEALED_TITLE[..7]
    );
    let router = b.alice.router.clone();
    let suggested = || marker::ask(&router, None, "GET", &suggest, None);
    // The whole title: the subpage, which the deletion leaves, begins with it.
    let title = format!("{}\"", SEALED_TITLE.to_lowercase());
    let got = suggested().await;
    assert!(got.text.contains(&title), "{}", got.text);
    let filled = fill(&mut b, &p, DELETED).await;
    let tags = tags_of(&b.database, &[], &[p.page]).await;
    marker::hide(
        &mut b.alice,
        &db,
        &Hiding::Delete {
            title: p.fixtures.sealed.clone(),
        },
    )
    .await;
    let got = suggested().await;
    assert_eq!(got.status, 200, "{}", got.text);
    assert!(!got.text.contains(&title), "{}", got.text);
    let reached = hidden(&b, &filled, DELETED, &tags, TenantTag::Kept, InL1::Gone).await;
    found(&reached, &[], &[]);
    // 0020 §1 (A26); 16 §4.1: the page's history by its target alone, which passes no gate of
    // a route of its own. The first run of this test found it answering everyone with
    // the deleted revisions' rows, their summaries among them. A reader with no account
    // is now answered the deletion's event and no change row; one who may read deleted
    // revisions, the rows as before.
    let got = marker::ask(&b.alice.router, None, "GET", &history, None).await;
    assert_eq!(got.status, 200, "{}", got.text);
    assert!(
        got.text.contains("\"action\":\"delete\"") && !got.text.contains("\"kind\":\"edit\""),
        "a deleted page's history, read with no account: {}",
        got.text
    );
    let left: Vec<&&str> = DELETED
        .iter()
        .filter(|m| got.text.contains(&m.to_lowercase()))
        .collect();
    assert!(
        left.is_empty(),
        "a deleted page's history, read with no account, holds {left:?}: {}",
        got.text
    );
    let own = b
        .alice
        .rest("GET", &format!("/activity?target=page%3A{}", p.page), None)
        .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert!(
        own.body.to_string().contains(SEALED_SUMMARY),
        "one who may read deleted revisions is answered their rows: {}",
        own.body
    );
    admitted(
        &mut b,
        &format!(
            "action=query&prop=deletedrevisions&drvprop=content%7Ccomment&drvslots=main&titles={}",
            enc(&p.fixtures.sealed)
        ),
        SEALED_BODY,
    )
    .await;
}

/// 0126 §3; 03 §9.11 step 2, hide, an entity: an item made confidential to a group by
/// `PUT /acl/entity/{id}` is in no answer to a reader with no account, the update
/// stream's stored deltas among them, which held its label before; every answer that held
/// a text of it carried a tag the restriction queued; the group reads it.
///
/// 0126 §2 (A49); 06 §7.2: nor is its ID in an answer about the item its statement is
/// projected onto, or about the other member of that one's cluster, from when the
/// restriction answers, with L1 on as with it off; and each of their answers carried a
/// tag the restriction queued. The answers about others that hold its label, the RDF of
/// an item that refers to it and the render of a page that links to it, are reached by
/// the tenant's tag alone (0126 A53).
#[tokio::test(flavor = "multi_thread")]
async fn an_entity_made_confidential_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hideentity").await;
    let db = direct(&b.database).await;
    let filled = fill_withholding(&mut b, &p, ITEM, &p.item, &shown_by(&p)).await;
    assert!(
        filled.exercised.contains("update-stream"),
        "the stream held the item before the restriction: {:?}",
        filled.exercised
    );
    let tags = tags_of(&b.database, &[&p.item, &p.whole, marker::LOADED_OPEN], &[]).await;
    marker::hide(&mut b.alice, &db, &Hiding::Entity { id: p.item.clone() }).await;
    let reached = hidden(&b, &filled, ITEM, &tags, TenantTag::Queued, InL1::Gone).await;
    found(&reached, LABEL_READERS, &[]);
    admitted(
        &mut b,
        &format!("action=wbgetentities&ids={}", p.item),
        ITEM_LABEL,
    )
    .await;
}

/// 0126 §3; 03 §9.11 step 2, hide, an entity deleted: `action=delete` hides an item from a
/// reader with no account in every answer, the stream's and those about the items its
/// statement is projected onto among them, as a confidential restriction does. It is
/// ordinary and reversible, so it does not queue the tenant's tag (0126 A53): the
/// answers about others that hold its label stay with a proxy to their `s-maxage`, which
/// is the ceiling the registry's entry of `cache-l2` says is left.
///
/// 0126 A50; 09 §6.2: the first run of this test found three answers that a confidential
/// item had left and a deleted one had not: its description by `describe` of
/// `GET /labels`, its label beside the deletion's event in `GET /activity`, and a
/// suggestion list kept before the deletion.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_entity_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidedeletedentityall").await;
    let db = direct(&b.database).await;
    let filled = fill_withholding(&mut b, &p, ITEM, &p.item, &shown_by(&p)).await;
    let tags = tags_of(&b.database, &[&p.item, &p.whole, marker::LOADED_OPEN], &[]).await;
    marker::hide(
        &mut b.alice,
        &db,
        &Hiding::Delete {
            title: format!("Item:{}", p.item),
        },
    )
    .await;
    let reached = hidden(&b, &filled, ITEM, &tags, TenantTag::Kept, InL1::Gone).await;
    found(&reached, &[], LABEL_READERS);
}

/// A local item minted as the same thing as the source's [`marker::LOADED`], with a label
/// and a description of its own: the two are one cluster, and the answers about the
/// source's item give the local one's body, which they share (04 §4.4).
async fn twin_of_loaded(b: &mut Battery) -> String {
    let t = enc(&b.alice.csrf().await);
    let data = json!({
        "labels": {"fr": {"language": "fr", "value": TWIN_LABEL}},
        "descriptions": {"en": {"language": "en", "value": TWIN_DESC}},
    });
    let made = b
        .alice
        .api_post(&format!(
            "action=wbeditentity&new=item&data={}&ts-sameas={}&token={t}",
            enc(&data.to_string()),
            marker::LOADED
        ))
        .await;
    drain(&b.database).await;
    ok(&made)["entity"]["id"]
        .as_str()
        .expect("the item minted")
        .to_string()
}

/// 0126 §2 (A49); 04 §4.4; 09 §9.7: a member of a cluster that a restriction hides leaves
/// it, and the other members held what it says in the body they share. The restriction on
/// a local item takes its label and its description out of every answer about the source's
/// item it is the same thing as, from when it answers, the stream's among them, and each
/// of those answers carried a tag it queued.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_member_of_a_cluster_is_in_no_answer_about_the_others() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidemember").await;
    let db = direct(&b.database).await;
    let twin = twin_of_loaded(&mut b).await;
    let markers = [TWIN_LABEL, TWIN_DESC];
    let filled = fill_about(&mut b, &p, &markers, &[marker::LOADED]).await;
    let about = format!("entity:{}", marker::LOADED);
    let shared = filled
        .seen
        .iter()
        .filter(|s| s.tags.contains(&about) && s.held.contains(TWIN_LABEL))
        .count();
    assert!(
        shared >= 3,
        "each read of the other member held the label before: {shared}"
    );
    let tags = tags_of(&b.database, &[&twin, marker::LOADED], &[]).await;
    marker::hide(&mut b.alice, &db, &Hiding::Entity { id: twin.clone() }).await;
    let reached = hidden(&b, &filled, &markers, &tags, TenantTag::Queued, InL1::Gone).await;
    found(&reached, &[], &[]);
    admitted(
        &mut b,
        &format!("action=wbgetentities&ids={twin}"),
        TWIN_LABEL,
    )
    .await;
}

/// 0126 §2 (A51); 02 §6.3: a restriction written before restrictions withdrew what derived
/// from their target left the stream's stored deltas of the other member of its cluster
/// with what it says. The migration begins a new epoch for the tenant: the cursor from
/// before is refused, no stored delta holds the hidden text, and what is public is read
/// again. It leaves alone a stream whose tenant restricts no entity and no set.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_from_before_its_restrictions_withdrew_begins_again() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, _) = planted("hidebefore").await;
    let db = direct(&b.database).await;
    let twin = twin_of_loaded(&mut b).await;
    let migration = triplespace_db::MIGRATIONS
        .iter()
        .find(|m| m.name == "0092_stream_hidden")
        .expect("the migration");
    let state = || async {
        let r = db
            .query_one(
                "SELECT epoch, horizon, filled FROM ops.tenant_epoch WHERE tenant = $1",
                &[&TENANT],
            )
            .await
            .unwrap();
        (r.get::<_, i64>(0), r.get::<_, i64>(1), r.get::<_, bool>(2))
    };
    let before = state().await;
    assert!(before.2, "the stream is on and filled");
    db.batch_execute(migration.sql).await.unwrap();
    assert_eq!(state().await, before, "nothing is restricted yet");

    let read = format!(
        "/w/rest.php/triplespace/v0/updates?from={}%3A{}&limit=1000",
        before.0, before.1
    );
    let router = b.alice.router.clone();
    let stream = || marker::ask(&router, None, "GET", &read, None);
    assert!(stream().await.text.contains(&TWIN_LABEL.to_lowercase()));
    db.batch_execute(&format!(
        "CREATE TEMP TABLE stored AS SELECT * FROM view.rdf_delta WHERE entity_id = '{}'",
        marker::LOADED
    ))
    .await
    .unwrap();
    marker::hide(&mut b.alice, &db, &Hiding::Entity { id: twin }).await;
    drain(&b.database).await;
    assert!(!stream().await.text.contains(&TWIN_LABEL.to_lowercase()));
    // The rows of the other member as a server from before this left them.
    db.batch_execute(
        "UPDATE view.rdf_delta d
            SET deleted = s.deleted, inserted = s.inserted, retracted = s.retracted
           FROM stored s WHERE s.seq = d.seq",
    )
    .await
    .unwrap();
    assert!(stream().await.text.contains(&TWIN_LABEL.to_lowercase()));

    db.batch_execute(migration.sql).await.unwrap();
    assert!(!state().await.2, "a fill is waited for");
    assert!(!stream().await.text.contains(&TWIN_LABEL.to_lowercase()));
    drain(&b.database).await;
    let after = state().await;
    assert!(after.2 && after.0 > before.0, "a new epoch: {after:?}");
    assert_eq!(stream().await.status, 410);
    let held: i64 = db
        .query_one(
            "SELECT count(*) FROM view.rdf_delta
              WHERE position(convert_to($1, 'UTF8') IN inserted) > 0
                 OR position(convert_to($1, 'UTF8') IN deleted) > 0",
            &[&TWIN_LABEL],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(held, 0);
}

/// 0020 §1 (A26); 16 §4.1: an entity's history by its target alone (`GET
/// /activity?target=entity:{id}`), as [`a_deleted_page_is_in_no_answer`] holds a page's.
/// While the item is live a reader with no account is answered its change sets' rows;
/// once it is deleted, the deletion's event and no change row, and no summary; one who
/// may read deleted revisions, the rows as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_entitys_history_by_its_target_is_the_deletion_groups() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice) = instance("hidedeletedentity").await;
    let t = enc(&alice.csrf().await);
    let data = enc(r#"{"labels":{"en":{"language":"en","value":"Gone item"}}}"#);
    let r = alice
        .api_post(&format!(
            "action=wbeditentity&new=item&data={data}&summary={GONE_SUMMARY}&token={t}"
        ))
        .await;
    let id = ok(&r)["entity"]["id"]
        .as_str()
        .expect("the item")
        .to_string();
    drain(&database).await;
    let history = format!("/w/rest.php/triplespace/v0/activity?target=entity%3A{id}");
    let got = marker::ask(&alice.router, None, "GET", &history, None).await;
    assert_eq!(got.status, 200, "{}", got.text);
    assert!(
        got.text.contains("\"kind\":\"edit\"") && got.text.contains(GONE_SUMMARY),
        "a live item's history, read with no account, holds its change sets' rows: {}",
        got.text
    );
    let r = alice
        .api_post(&format!(
            "action=delete&title=Item:{id}&reason=ordinary&token={t}"
        ))
        .await;
    ok(&r);
    drain(&database).await;
    let got = marker::ask(&alice.router, None, "GET", &history, None).await;
    assert_eq!(got.status, 200, "{}", got.text);
    assert!(
        got.text.contains("\"action\":\"delete\"")
            && !got.text.contains("\"kind\":\"edit\"")
            && !got.text.contains(GONE_SUMMARY),
        "a deleted item's history, read with no account: {}",
        got.text
    );
    let own = alice
        .rest("GET", &format!("/activity?target=entity%3A{id}"), None)
        .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert!(
        own.body.to_string().contains(GONE_SUMMARY),
        "one who may read deleted revisions is answered their rows: {}",
        own.body
    );
}

/// The names of the dumps a reader with no account is listed.
async fn dumps_listed(b: &Battery) -> Vec<String> {
    let mut anon = Client {
        router: b.alice.router.clone(),
        cookie: None,
    };
    let listed = anon.send("GET", "/dumps/", None, None, &[]).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    listed.body["dumps"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", listed.body))
        .iter()
        .map(|d| d["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Every object of `v`, at any depth, whose `revid` is `rev`: a list's row of a revision.
fn rows_of<'a>(v: &'a Value, rev: u64, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(o) => {
            if o.get("revid").and_then(Value::as_u64) == Some(rev) {
                out.push(v);
            }
            for child in o.values() {
                rows_of(child, rev, out);
            }
        }
        Value::Array(a) => {
            for child in a {
                rows_of(child, rev, out);
            }
        }
        _ => {}
    }
}

/// A revision with a hidden part, and how it is read: by `prop=revisions` and by its
/// record (09 §6.2; 0126 A63).
struct Read {
    revid: u64,
    /// The `rvprop` that asks for the part.
    props: &'static str,
    /// The flags `prop=revisions` sets for what is hidden.
    flags: &'static [&'static str],
    /// The fields it gives to those the part is left to, and to nobody else.
    fields: &'static [&'static str],
    /// The words those fields hold.
    words: Vec<String>,
    /// `{partition}/{offset}`.
    record: String,
    /// The record's hidden parts, by index.
    parts: &'static [usize],
}

impl Read {
    async fn user(owner: &mut Client, revid: u64) -> Self {
        Self::of(
            owner,
            revid,
            "ids%7Cuser%7Cuserid",
            &["userhidden"],
            &["user", "userid"],
            &[2],
        )
        .await
        .saying(&[&REV_USER.to_lowercase()])
    }

    async fn text(owner: &mut Client, revid: u64, words: [&str; 2]) -> Self {
        Self::of(
            owner,
            revid,
            "ids%7Ccomment%7Cparsedcomment%7Ccontent",
            &["texthidden", "commenthidden"],
            &["comment", "parsedcomment", "slots"],
            &[0, 1, 3],
        )
        .await
        .saying(&words)
    }

    async fn entity(owner: &mut Client, revid: u64, word: &str) -> Self {
        Self::of(
            owner,
            revid,
            "ids%7Ccontent",
            &["texthidden"],
            &["slots"],
            &[0],
        )
        .await
        .saying(&[word])
    }

    async fn of(
        owner: &mut Client,
        revid: u64,
        props: &'static str,
        flags: &'static [&'static str],
        fields: &'static [&'static str],
        parts: &'static [usize],
    ) -> Self {
        let (partition, offset) = super::erasure::record_of(owner, revid).await;
        Self {
            revid,
            props,
            flags,
            fields,
            words: Vec::new(),
            record: format!("{partition}/{offset}"),
            parts,
        }
    }

    fn saying(mut self, words: &[&str]) -> Self {
        self.words = words.iter().map(|w| w.to_lowercase()).collect();
        self
    }

    /// The revision's row in `prop=revisions` and the record, as `c` is answered.
    async fn ask(&self, c: &mut Client) -> (Reply, Value, Reply) {
        let uri = format!(
            "/w/api.php?action=query&prop=revisions&revids={}&rvprop={}&rvslots=main&format=json&formatversion=2",
            self.revid, self.props
        );
        let list = c.send("GET", &uri, None, None, &[]).await;
        let mut rows = Vec::new();
        rows_of(&list.body, self.revid, &mut rows);
        assert_eq!(rows.len(), 1, "{}", list.body);
        let row = rows[0].clone();
        let record = c
            .rest("GET", &format!("/record/{}", self.record), None)
            .await;
        assert_eq!(record.status, StatusCode::OK, "{}", record.body);
        (list, row, record)
    }

    fn state(record: &Reply, part: usize) -> Option<&str> {
        record.body["parts"]
            .as_array()
            .and_then(|p| p.get(part))
            .and_then(|p| p["state"].as_str())
    }

    /// Fails unless `c` is told that the parts are hidden and nothing of them.
    async fn withheld(&self, c: &mut Client, who: &str) {
        let (list, row, record) = self.ask(c).await;
        for flag in self.flags {
            assert_eq!(row[*flag], true, "{who}: {row}");
        }
        for field in self.fields {
            assert!(row.get(*field).is_none(), "{who}: `{field}` in {row}");
        }
        for said in [list.body.to_string(), record.body.to_string()] {
            let said = said.to_lowercase();
            for w in &self.words {
                assert!(!said.contains(w), "{who}: `{w}` in {said}");
            }
        }
        for part in self.parts {
            let state = Self::state(&record, *part);
            assert!(
                matches!(state, None | Some("withheld" | "erased")),
                "{who}: part {part} is {state:?}: {}",
                record.body
            );
        }
    }

    /// Fails unless `c` is given the parts, flagged as hidden, in answers no shared cache
    /// may keep; and unless the record's bytes alone, which cannot say that a part is
    /// hidden, still withhold it.
    async fn left(&self, c: &mut Client, who: &str) {
        let (list, row, record) = self.ask(c).await;
        for name in self.flags.iter().chain(self.fields) {
            assert!(row.get(*name).is_some(), "{who}: no `{name}` in {row}");
        }
        let said = row.to_string().to_lowercase();
        for w in &self.words {
            assert!(said.contains(w), "{who}: no `{w}` in {said}");
        }
        if row.get("slots").is_some() {
            assert_eq!(row["slots"]["main"]["texthidden"], true, "{who}: {row}");
        }
        for part in self.parts.iter().filter(|i| {
            record.body["parts"]
                .as_array()
                .is_some_and(|p| **i < p.len())
        }) {
            assert_eq!(
                Self::state(&record, *part),
                Some("hidden"),
                "{who}: {}",
                record.body
            );
            assert!(
                !record.body["parts"][*part]["value"].is_null(),
                "{who}: {}",
                record.body
            );
        }
        for (what, r) in [("prop=revisions", &list), ("the record", &record)] {
            let cache = r
                .headers
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            assert!(
                cache.contains("private")
                    && !cache.contains("public")
                    && !cache.contains("s-maxage"),
                "{who}: {what} is kept by `{cache}`"
            );
        }
        let bytes = c
            .send(
                "GET",
                &format!("{REST}/record/{}", self.record),
                None,
                None,
                &[(header::ACCEPT, "application/cbor")],
            )
            .await;
        assert_eq!(
            bytes
                .headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/cbor"),
            "{who}: {}",
            bytes.body
        );
        let said = bytes.body.to_string().to_lowercase();
        for w in &self.words {
            assert!(!said.contains(w), "{who}: `{w}` in the record's bytes");
        }
    }
}

/// The lists that show a revision among the tenant's others, read with no account. An
/// answer of one names an account for more than one reason, its own creation among them,
/// so the whole answer says nothing of one revision: its row is read.
const LISTS: &[(&str, &str)] = &[
    (
        "list=recentchanges",
        "/w/api.php?action=query&list=recentchanges&rcprop=ids%7Cuser&rclimit=500&format=json",
    ),
    ("GET /activity", "/w/rest.php/triplespace/v0/activity"),
];

/// The reads that ask for an account's rows: `{name}` is the account's name. Read with no
/// account. `prop=revisions` with `rvuser` is not among them: it compares the name it is
/// given with an actor's key, and so lists nothing, before a hiding as after.
const BY_ACCOUNT: &[(&str, &str)] = &[
    (
        "list=usercontribs",
        "/w/api.php?action=query&list=usercontribs&ucuser={name}&ucprop=ids&uclimit=500&format=json",
    ),
    (
        "list=recentchanges by rcuser",
        "/w/api.php?action=query&list=recentchanges&rcuser={name}&rcprop=ids&rclimit=500&format=json",
    ),
];
/// The read that asks for every row but an account's.
const NOT_BY_ACCOUNT: (&str, &str) = (
    "list=recentchanges by rcexcludeuser",
    "/w/api.php?action=query&list=recentchanges&rcexcludeuser={name}&rcprop=ids&rclimit=500&format=json",
);

/// What the lists say of revision `rev` and the account `name`, read with no account.
struct Rows {
    /// For each of [`LISTS`], how many rows it has of the revision, and how many of them
    /// name the account.
    lists: Vec<(&'static str, usize, usize)>,
    /// For each of [`BY_ACCOUNT`], how many rows of the revision a read of the
    /// account's rows has.
    by_account: Vec<(&'static str, usize)>,
    /// How many a read of every row but the account's has ([`NOT_BY_ACCOUNT`]).
    without: usize,
}

async fn rows_naming(b: &Battery, rev: u64, name: &str) -> Rows {
    let mut anon = Client {
        router: b.alice.router.clone(),
        cookie: None,
    };
    let lower = name.to_lowercase();
    let mut lists = Vec::new();
    for (list, uri) in LISTS {
        let r = anon.send("GET", uri, None, None, &[]).await;
        assert_eq!(r.status, StatusCode::OK, "{list}: {}", r.body);
        let mut rows = Vec::new();
        rows_of(&r.body, rev, &mut rows);
        let naming = rows
            .iter()
            .filter(|row| row.to_string().to_lowercase().contains(&lower))
            .count();
        lists.push((*list, rows.len(), naming));
    }
    let mut asked: Vec<(&'static str, usize)> = Vec::new();
    for (list, uri) in BY_ACCOUNT.iter().chain([&NOT_BY_ACCOUNT]) {
        let uri = uri.replace("{name}", name);
        let r = anon.send("GET", &uri, None, None, &[]).await;
        assert_eq!(r.status, StatusCode::OK, "{list}: {}", r.body);
        assert!(r.body.get("error").is_none(), "{list}: {}", r.body);
        let mut rows = Vec::new();
        rows_of(&r.body, rev, &mut rows);
        asked.push((*list, rows.len()));
    }
    let without = asked
        .pop()
        .expect("the read of every row but the account's")
        .1;
    Rows {
        lists,
        by_account: asked,
        without,
    }
}

/// 0126 §2 (A62); 09 §6.3: a block's reason is the comment of its log event, so hiding that
/// comment (`action=revisiondelete` with `type=logging`) withholds the reason wherever a
/// block is told: from `list=blocks`, for a reader with no account and a logged-in one
/// alike, and from the blocked account's own `uiprop=blockinfo`. Each says that it is
/// hidden. An administrator, to whose group the hiding leaves it, is still told it, with
/// the flag; once it is suppressed, only the suppression group is. Who set the block is
/// the event's user, and is withheld the same way. A part shown again is told again.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn a_hidden_reason_is_told_by_no_read_of_a_block() {
    // What a reader is told of the block: its reason, who set it, and the two flags.
    type Told = (Option<String>, Option<String>, bool, bool);
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (_database, app, mut alice) = instance("hidereason").await;
    let t = enc(&alice.csrf().await);
    let mut blocked = account(&alice.router, "Blockee", "blockee-secret-1234").await;
    let mut reader = account(&alice.router, "Reader", "reader-secret-1234").await;
    let mut sysop = account(&alice.router, "Keeper", "keeper-secret-1234").await;
    grant(&app, "Alice", "sysop").await;
    grant(&app, "Alice", "suppress").await;
    grant(&app, "Keeper", "sysop").await;
    let mut anon = Client {
        router: alice.router.clone(),
        cookie: None,
    };
    let r = alice
        .api_post(&format!(
            "action=block&user=Blockee&reason={EVENT_REASON}&token={t}"
        ))
        .await;
    let event = ok(&r)["block"]["id"].as_u64().expect("the block's log ID");

    let told = |b: &Value, names: [&str; 4]| -> Told {
        let text = |k: &str| b[k].as_str().map(str::to_owned);
        (
            text(names[0]),
            text(names[1]),
            b[names[2]] == true,
            b[names[3]] == true,
        )
    };
    let listed = async |c: &mut Client| {
        let r = c.api("action=query&list=blocks&bkusers=Blockee").await;
        let blocks = r["query"]["blocks"].as_array().cloned().unwrap_or_default();
        assert_eq!(blocks.len(), 1, "{r}");
        told(&blocks[0], ["reason", "by", "ts-reason-hidden", "byhidden"])
    };
    let own = async |c: &mut Client| {
        let r = c.api("action=query&meta=userinfo&uiprop=blockinfo").await;
        let u = &r["query"]["userinfo"];
        assert_eq!(u["blockid"], event, "{r}");
        // `uiprop=blockinfo` has no flag for a hidden blocker: it says nothing of one.
        told(
            u,
            [
                "blockreason",
                "blockedby",
                "ts-blockreason-hidden",
                "blockedbyhidden",
            ],
        )
    };
    let hide = async |c: &mut Client, what: &str| {
        let r = c
            .api_post(&format!(
                "action=revisiondelete&type=logging&ids={event}&{what}&reason=test&token={t}"
            ))
            .await;
        assert!(r.get("error").is_none(), "{what}: {r}");
    };
    let whole: Told = (
        Some(EVENT_REASON.into()),
        Some("Alice".into()),
        false,
        false,
    );
    let flagged: Told = (Some(EVENT_REASON.into()), Some("Alice".into()), true, false);
    let withheld: Told = (Some(String::new()), Some("Alice".into()), true, false);
    for c in [&mut anon, &mut reader, &mut sysop, &mut alice] {
        assert_eq!(listed(c).await, whole, "before");
    }
    assert_eq!(own(&mut blocked).await, whole, "before");

    hide(&mut alice, "hide=comment").await;
    for c in [&mut anon, &mut reader, &mut blocked] {
        assert_eq!(listed(c).await, withheld, "hidden");
    }
    assert_eq!(
        own(&mut blocked).await,
        withheld,
        "hidden, of the blocked account"
    );
    for c in [&mut sysop, &mut alice] {
        assert_eq!(
            listed(c).await,
            flagged,
            "hidden, left to the deletion group"
        );
    }

    hide(&mut alice, "hide=user").await;
    let nobody: Told = (Some(String::new()), None, true, true);
    let both: Told = (Some(EVENT_REASON.into()), Some("Alice".into()), true, true);
    for c in [&mut anon, &mut reader] {
        assert_eq!(listed(c).await, nobody, "who set it is hidden");
    }
    assert_eq!(
        own(&mut blocked).await,
        (Some(String::new()), None, true, false),
        "who set it is hidden, of the blocked account"
    );
    assert_eq!(listed(&mut sysop).await, both);

    // Suppressed, it is left to the suppression group alone.
    hide(&mut alice, "hide=comment&suppress=yes").await;
    assert_eq!(listed(&mut sysop).await, nobody, "suppressed");
    assert_eq!(listed(&mut anon).await, nobody, "suppressed");
    assert_eq!(listed(&mut alice).await, both, "suppressed");

    hide(&mut alice, "show=comment%7Cuser&suppress=no").await;
    for c in [&mut anon, &mut reader, &mut sysop, &mut alice] {
        assert_eq!(listed(c).await, whole, "shown again");
    }
    assert_eq!(own(&mut blocked).await, whole, "shown again");
}

/// 0126 §3; 03 §9.11 step 2, hide, a record: `action=revisiondelete` hides the summary of
/// an item's change sets and of a page's revisions, the content of the first change set
/// and the text of the first revision, the comment of a log event, and the user of a
/// revision. No summary, text or reason is in an answer to a reader with no account
/// afterwards, each answer that held one carried a tag the hiding queued, and the log
/// and the views keep what they said.
///
/// The hidden user is held apart, since the account keeps its name and no marker stands
/// for "this revision is its": the revision is the only thing an account of its own
/// wrote, and afterwards no answer about the page that named the account names it, no
/// list's row of the revision does, a read of the account's rows does not hold the
/// revision and a read of every row but its keeps it (0020 §1 (A27)).
///
/// The group the hiding leaves a part to reads it: `prop=revisions` and
/// `GET /record/{partition}/{offset}` answer the owner with it, flagged as hidden, in an
/// answer no shared cache may keep, and answer a reader with no account and a logged-in
/// one without the right as before. A suppressed part is left to the suppression group
/// and not to an administrator, and an erased one to nobody (09 §6.2; 0023 §5; 0126 A63).
///
/// And the dumps (09 §9.7; 0118 A6): the registry says a hiding withdraws them, with no
/// more said (`outputs.toml`, `dumps`), and what is built is narrower, which is held here
/// and not read from the registry (0126 A46): a dump taken while the parts were public is
/// still listed after they are hidden from all but administrators, and is withdrawn once
/// one of them is suppressed.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn the_hidden_parts_of_a_record_are_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hiderecord").await;
    let dumps = std::env::temp_dir().join(format!("ts-hiderecord-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dumps);
    b.app.set_dumps_dir(dumps.clone());
    let at = b.alice.csrf().await;
    let t = enc(&at);
    // A log event with a comment everyone reads: a block, and its reason.
    let _blocked = account(&b.alice.router, "Blockee", "blockee-secret-1234").await;
    let r = b
        .alice
        .api_post(&format!(
            "action=block&user=Blockee&reason={EVENT_REASON}&token={t}"
        ))
        .await;
    let event = ok(&r)["block"]["id"].as_u64().expect("the block's log ID");
    // A revision of the page by an account that does nothing else, whose user is hidden.
    let mut writer = account(&b.alice.router, REV_USER, "hiderev-secret-1234").await;
    let wt = writer.csrf().await;
    let r = writer
        .api_post(&format!(
            "action=edit&pageid={}&appendtext=%20More.&token={}",
            p.page,
            enc(&wt)
        ))
        .await;
    let last = ok(&r)["edit"]["newrevid"]
        .as_u64()
        .expect("the revision's ID");
    drain(&b.database).await;
    // A dump taken while everything is public. It is named by the second it shows.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    triplespace_cli::dump::run(triplespace_cli::dump::Dump {
        database: b.database.clone(),
        replica: None,
        tenant: TENANT.into(),
        dir: dumps.clone(),
        keep: Some(7),
    })
    .await
    .expect("the dump");
    let taken = dumps_listed(&b).await;
    assert_eq!(taken.len(), 1, "{taken:?}");
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;

    let markers: Vec<&'static str> = COMMENTS
        .iter()
        .chain(FIRSTS)
        .copied()
        .chain([EVENT_REASON])
        .collect();
    // The reads are recorded with the author's name too. It is no marker of the hiding:
    // the account keeps its name, and what is hidden is that the revision is its.
    let with_name: Vec<&'static str> = markers.iter().copied().chain([REV_USER]).collect();
    let filled = fill(&mut b, &p, &with_name).await;
    let tags = tags_of(&b.database, &[&p.item], &[p.page]).await;
    // Every answer about the page that named the account: it wrote that one revision of
    // it, so each named it as the revision's user.
    let page_tag = format!("page:{}", p.page);
    let named: Vec<marker::Probe> = filled
        .seen
        .iter()
        .filter(|s| s.held.contains(REV_USER) && s.tags.contains(&page_tag))
        .map(|s| marker::Probe {
            key: s.key.clone(),
            uri: s.uri.clone(),
        })
        .collect();
    assert!(
        !named.is_empty(),
        "no answer about the page names the revision's author before"
    );
    eprintln!(
        "battery: {} answers about the page name the revision's author: {:?}",
        named.len(),
        named
            .iter()
            .map(|p| p.key.as_str())
            .collect::<BTreeSet<_>>()
    );
    let rows = rows_naming(&b, last, REV_USER).await;
    for (list, rows, naming) in &rows.lists {
        assert!(
            *rows > 0 && rows == naming,
            "{list} has {rows} rows of the revision before, {naming} with its author"
        );
    }
    for (list, rows) in &rows.by_account {
        assert_eq!(
            *rows, 1,
            "{list} lists the revision as the account's before"
        );
    }
    assert_eq!(
        rows.without, 0,
        "every row but the account's holds the revision before"
    );
    let user_of = format!("action=query&prop=revisions&revids={last}&rvprop=ids%7Cuser");
    let before = open(&b, &user_of).await;
    assert!(
        before
            .text
            .contains(&format!("\"user\":\"{}\"", REV_USER.to_lowercase())),
        "the revision names its author before: {}",
        before.text
    );

    let ids = |revs: &[u64]| {
        revs.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("%7C")
    };
    let hides = [
        ("revision", ids(&p.fixtures.entity_revs), "comment"),
        ("revision", ids(&p.fixtures.sealed_revs), "comment"),
        ("revision", p.item_first.to_string(), "content"),
        ("revision", p.page_first.to_string(), "content"),
        ("logging", event.to_string(), "comment"),
        ("revision", last.to_string(), "user"),
    ];
    for (kind, ids, part) in &hides {
        let r = b
            .alice
            .api_post(&format!(
                "action=revisiondelete&type={kind}&ids={ids}&hide={part}&reason=test&token={t}"
            ))
            .await;
        assert!(r.get("error").is_none(), "{kind} {ids} {part}: {r}");
    }
    // 09 §9.7: hidden from all but administrators, the parts withdraw no dump.
    assert_eq!(
        dumps_listed(&b).await,
        taken,
        "a hiding that is no suppression withdrew the dump taken before it"
    );
    let reached = hidden(&b, &filled, &markers, &tags, TenantTag::Kept, InL1::Gone).await;
    found(&reached, &[], &[]);
    let after = open(&b, &user_of).await;
    assert!(
        after.text.contains("\"userhidden\"") && !after.text.contains("\"user\":"),
        "the revision's user is hidden: {}",
        after.text
    );
    // The hidden user, in every read: no answer about the page that named the account
    // names it now; no list's row of the revision does; and the account's own
    // contributions do not list the revision.
    let name = marker::Marks {
        tokens: vec![REV_USER],
        ids: Vec::new(),
    };
    let still: Vec<String> = marker::read_open(&b.alice.router, &named, &name)
        .await
        .iter()
        .filter(|s| !s.held.is_empty())
        .map(|s| format!("{} {}", s.key, s.uri))
        .collect();
    assert!(
        still.is_empty(),
        "answers about the page that still name the user of the revision: {still:#?}"
    );
    // 0020 §1 (A27): a read of the account's rows does not hold the revision, which
    // would say whose it is, and a read of every row but the account's keeps it. The
    // first run of this test found the account's contributions listing it.
    let rows = rows_naming(&b, last, REV_USER).await;
    for (list, rows, naming) in &rows.lists {
        assert_eq!(
            *naming, 0,
            "{list} names the hidden user in a row of the revision ({rows} rows)"
        );
    }
    for (list, rows) in &rows.by_account {
        assert_eq!(
            *rows, 0,
            "{list} lists the revision whose user is hidden as the account's"
        );
    }
    assert_eq!(
        rows.without, 1,
        "every row but the account's leaves out the revision whose user is hidden"
    );
    // Those the hiding leaves the parts to: the owner, who holds the deletion group's
    // rights and `suppress`, and an administrator. Neither a reader with no account nor a
    // logged-in one is given anything (`hidden` above sends every read of the former).
    let mut reader = account(&b.alice.router, "Hidereader", "hidereader-secret-1234").await;
    let mut sysop = account(&b.alice.router, "Hidesysop", "hidesysop-secret-1234").await;
    grant(&b.app, "Hidesysop", "sysop").await;
    let mut anon = Client {
        router: b.alice.router.clone(),
        cookie: None,
    };
    let user = Read::user(&mut b.alice, last).await;
    let text = Read::text(&mut b.alice, p.page_first, [FIRST_BODY, SEALED_SUMMARY]).await;
    let state = Read::entity(&mut b.alice, p.item_first, ITEM_FIRST_LABEL).await;
    let reads = [&user, &text, &state];
    for read in reads {
        read.withheld(&mut anon, "no account").await;
        read.withheld(&mut reader, "an account without the right")
            .await;
        read.left(&mut sysop, "an administrator").await;
        read.left(&mut b.alice, "the owner").await;
        read.withheld(&mut anon, "no account, after the owner read it")
            .await;
    }
    // A page of the history, not the one revision, is the same.
    let own = b
        .alice
        .api(&format!(
            "action=query&prop=revisions&pageids={}&rvprop=ids%7Cuser%7Ccomment%7Ccontent&rvslots=main&rvlimit=50",
            p.page
        ))
        .await;
    let own = own.to_string();
    assert!(
        own.contains(FIRST_BODY) && own.contains(SEALED_SUMMARY),
        "{own}"
    );

    // 09 §9.7; 0118 A6: a suppression of one of them withdraws the dump, and queues the
    // tenant's tag, which no hiding above did (0126 A53).
    let db = direct(&b.database).await;
    let since = purge_mark(&db).await;
    let r = b
        .alice
        .api_post(&format!(
            "action=revisiondelete&type=revision&ids={}&hide=content&suppress=yes&reason=test&token={t}",
            p.page_first
        ))
        .await;
    assert!(r.get("error").is_none(), "{r}");
    assert_eq!(
        dumps_listed(&b).await,
        Vec::<String>::new(),
        "a suppression left the dump taken while its record was public"
    );
    let queued = queued_since(&db, since).await;
    assert!(
        queued.contains(&format!("tenant:{TENANT}")) && queued.contains(&page_tag),
        "a suppression queues the tenant's tag beside its subject's: {queued:?}"
    );
    // A suppressed part is the suppression group's: the deletion right alone is not enough.
    text.withheld(&mut anon, "suppressed, no account").await;
    text.withheld(&mut reader, "suppressed, an account").await;
    text.withheld(&mut sysop, "suppressed, an administrator")
        .await;
    text.left(&mut b.alice, "suppressed, the suppression group")
        .await;
    // A hiding is undone by its opposite: the text and the summary are answered again.
    let r = b
        .alice
        .api_post(&format!(
            "action=revisiondelete&type=revision&ids={}&show=content%7Ccomment&suppress=no&reason=test&token={t}",
            p.page_first
        ))
        .await;
    assert!(r.get("error").is_none(), "{r}");
    let again = open(
        &b,
        &format!(
            "action=query&prop=revisions&revids={}&rvprop=ids%7Ccontent%7Ccomment&rvslots=main",
            p.page_first
        ),
    )
    .await;
    assert!(
        again.text.contains(FIRST_BODY) && again.text.contains(SEALED_SUMMARY),
        "a part shown again is answered again: {}",
        again.text
    );
    // An erased part is gone for everyone, though the hiding still stands.
    let r = b
        .alice
        .rest(
            "POST",
            &format!("/record/{}/erase", user.record),
            Some(json!({"reason": "privacy", "authority": "ticket:1", "parts": ["attestation"], "token": at})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    user.withheld(&mut b.alice, "erased, the owner").await;
    let _ = std::fs::remove_dir_all(&dumps);
}

/// What the newest texts of the page, of a file's description and of an interface's
/// message say, in their words, their links and their categories. [`SEALED_WORD`] is not
/// here: a read asks for it, and a suggestion list kept in L1 repeats what was asked for.
const SHOWN: &[&str] = &[
    SEALED_BODY,
    SEALED_SECOND,
    SEALED_WANTED,
    SEALED_CATEGORY,
    FILE_TEXT,
    MESSAGE_BODY,
];

/// 0126 §2 (A68, A69), §3; 03 §9.11 step 2, hide, the text a page shows: the newest text of
/// a page, of a file and of an interface's message is hidden by `action=revisiondelete`,
/// with the page's revision before it, which says the same.
/// No answer to a reader with no account says it, the title it links to that no page has
/// and the category it alone names among it, in the reports and the lists of links and
/// members, nor the message in place of the one the build ships. Every answer that held
/// one carried a tag the hiding queued: a list and `meta=siteinfo` carry the tenant's
/// alone, so it is queued. The group the hiding names reads the text at its revision, and
/// shown again it is everyone's.
#[tokio::test(flavor = "multi_thread")]
async fn the_hidden_texts_pages_show_are_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hideshown").await;
    let t = enc(&b.alice.csrf().await);
    let db = direct(&b.database).await;
    // Each page with the revisions that say it, the one whose text it shows last.
    let held: Vec<(i64, i64)> = db
        .query(
            "SELECT p.page_id, r.revid FROM view.page p JOIN view.entity_revision r
                 ON r.tenant = p.tenant AND r.entity_id = p.page_id::text
              WHERE p.tenant = $1
                AND (p.page_id = $2 OR p.ns = 6 AND p.title LIKE $3 || '%'
                     OR p.ns = 8 AND p.title = 'Ts-new')
              ORDER BY r.\"offset\"",
            &[
                &TENANT,
                &i64::try_from(p.page).unwrap(),
                &marker::FILE_TITLE,
            ],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let pages: BTreeSet<u64> = held
        .iter()
        .map(|(p, _)| u64::try_from(*p).unwrap())
        .collect();
    let pages: Vec<u64> = pages.into_iter().collect();
    assert_eq!((held.len(), pages.len()), (4, 3), "{held:?}");
    let revs = held
        .iter()
        .map(|(_, r)| r.to_string())
        .collect::<Vec<_>>()
        .join("%7C");
    let filled = fill(&mut b, &p, SHOWN).await;
    let tags = tags_of(&b.database, &[], &pages).await;
    let hide = |how: &str| {
        format!(
            "action=revisiondelete&type=revision&ids={revs}&{how}=content&reason=test&token={t}"
        )
    };
    let r = b.alice.api_post(&hide("hide")).await;
    assert!(r.get("error").is_none(), "{r}");
    let reached = hidden(&b, &filled, SHOWN, &tags, TenantTag::Queued, InL1::Gone).await;
    found(&reached, &[], &[]);
    let word = format!("action=query&list=search&srnamespace=*&srsearch={SEALED_WORD}");
    let r = marker::ask(
        &b.alice.router,
        None,
        "GET",
        &format!("/w/api.php?{word}&format=json&formatversion=2"),
        None,
    )
    .await;
    assert!(r.text.contains("\"totalhits\":0"), "{}", r.text);
    let of_page = format!(
        "action=query&prop=revisions&revids={}&rvprop=content&rvslots=main",
        held.iter()
            .rfind(|(id, _)| u64::try_from(*id).ok() == Some(p.page))
            .unwrap()
            .1
    );
    admitted(&mut b, &of_page, SEALED_BODY).await;
    let r = b.alice.api_post(&hide("show")).await;
    assert!(r.get("error").is_none(), "{r}");
    let again = open(&b, &page_text(&p)).await;
    assert!(again.text.contains(SEALED_BODY), "{}", again.text);
}

/// 0126 §3; 03 §9.11 step 2, hide, an actor: `action=block` with `hidename` writes an ACL
/// record on the account, which reaches the dispatch of a hiding. The name is then in no
/// answer to a reader with no account: not in the histories of the item and the page it
/// wrote to, the thread it replied in, the lists of changes, or `list=users` asked by its
/// key or its name; the suppression group still reads it.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_name_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hideactor").await;
    let mut hider = account(&b.alice.router, HIDE_USER, "hidename-secret-1234").await;
    let ht = hider.csrf().await;
    let r = hider
        .api_post(&format!(
            "action=wbsetaliases&id={}&language=en&add={HIDE_ALIAS}&token={}",
            p.item,
            enc(&ht)
        ))
        .await;
    ok(&r);
    let r = hider
        .api_post(&format!(
            "action=edit&pageid={}&appendtext=%20More.&token={}",
            p.page,
            enc(&ht)
        ))
        .await;
    ok(&r);
    let r = hider
        .rest(
            "POST",
            &format!("/thread/{}/post", p.thread),
            Some(json!({"inReplyTo": p.fixtures.post_rev, "text": "A reply.", "token": ht})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    drain(&b.database).await;
    let db = direct(&b.database).await;
    let key: String = db
        .query_one(
            "SELECT actor_key FROM view.actor WHERE tenant = $1 AND name = $2",
            &[&TENANT, &HIDE_USER],
        )
        .await
        .expect("the account's row")
        .get(0);
    let name = HIDE_USER.to_lowercase();
    // What the generator does not ask: the account by its key, which names no marker.
    let by_key = format!("action=query&list=users&ususers={}", enc(&key));
    let got = open(&b, &by_key).await;
    assert!(got.text.contains(&name), "{}", got.text);

    let filled = fill(&mut b, &p, &[HIDE_USER]).await;
    let since = purge_mark(&db).await;
    let at = enc(&b.alice.csrf().await);
    let r = b
        .alice
        .api_post(&format!(
            "action=block&user={HIDE_USER}&hidename=1&reason=test&token={at}"
        ))
        .await;
    assert_eq!(ok(&r)["block"]["hidename"], true, "{r}");
    let queued = queued_since(&db, since).await;
    assert!(
        queued.contains(&format!("actor:{key}")) && queued.contains(&format!("tenant:{TENANT}")),
        "the hiding of a name queues the account's tag and the tenant's: {queued:?}"
    );
    let reached = hidden(
        &b,
        &filled,
        &[HIDE_USER],
        &BTreeSet::new(),
        TenantTag::Queued,
        InL1::Unreachable(
            "a name is taken out of a value when it is read, and an actor's tag deletes no key",
        ),
    )
    .await;
    assert!(reached.known.is_empty(), "{:?}", reached.known);
    let got = open(&b, &by_key).await;
    assert!(
        !got.text.contains(&name),
        "`list=users` names the hidden account by its key: {}",
        got.text
    );
    admitted(&mut b, &by_key, HIDE_USER).await;
}

/// 0126 §3; 03 §9.11 step 2, hide, a namespace: `PUT /acl/namespace/4` makes every page
/// of the namespace confidential to a group. The page and its subpage are in no answer
/// to a reader with no account; the restriction queues the tenant's tag, which every
/// answer of the tenant carries, and moves its visibility epoch; the group reads the page.
#[tokio::test(flavor = "multi_thread")]
async fn a_namespace_made_confidential_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidenamespace").await;
    let db = direct(&b.database).await;
    let filled = fill(&mut b, &p, PAGE).await;
    let tags = tags_of(&b.database, &[], &[p.page, p.sub]).await;
    let at = b.alice.csrf().await;
    let r = b
        .alice
        .rest(
            "PUT",
            "/acl/namespace/4",
            Some(json!({"restrictions": {"read": {"group": "board"}}, "token": at})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let queued = queued_since(&db, filled.since).await;
    assert!(
        queued.contains("ns:4") && queued.contains(&format!("tenant:{TENANT}")),
        "a namespace's restriction queues its tag and the tenant's: {queued:?}"
    );
    let reached = hidden(
        &b,
        &filled,
        PAGE,
        &tags,
        TenantTag::Queued,
        InL1::Unreachable("a namespace's restriction moves the tenant's visibility epoch"),
    )
    .await;
    assert!(reached.known.is_empty(), "{:?}", reached.known);
    admitted(&mut b, &page_text(&p), SEALED_BODY).await;
}

/// 0126 §3; 03 §9.11 step 2, hide, the tenant: `PUT /acl/tenant/{slug}` makes the wiki
/// private. No text of the fixtures is in an answer to a reader with no account; the
/// restriction queues the tenant's tag, which every answer that held one carried; the
/// group reads the wiki as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_wiki_made_private_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hidetenant").await;
    let db = direct(&b.database).await;
    let markers: Vec<&'static str> = ALL.iter().chain(FILE).copied().collect();
    let filled = fill(&mut b, &p, &markers).await;
    let at = b.alice.csrf().await;
    let r = b
        .alice
        .rest(
            "PUT",
            &format!("/acl/tenant/{TENANT}"),
            Some(
                json!({"restrictions": {"read": {"group": "board"}}, "reason": "Private",
                "token": at}),
            ),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let queued = queued_since(&db, filled.since).await;
    assert!(
        queued.contains(&format!("tenant:{TENANT}")),
        "the tenant's restriction queues its tag: {queued:?}"
    );
    let reached = hidden(
        &b,
        &filled,
        &markers,
        &BTreeSet::new(),
        TenantTag::Queued,
        InL1::Unreachable("the tenant's restriction moves its visibility epoch"),
    )
    .await;
    assert!(reached.known.is_empty(), "{:?}", reached.known);
    admitted(
        &mut b,
        &format!("action=wbgetentities&ids={}", p.item),
        ITEM_LABEL,
    )
    .await;
    admitted(&mut b, &page_text(&p), SEALED_BODY).await;
}

/// 0126 §3; 03 §9.11 step 2, hide, a set: `POST /acl/set` makes a set confidential to a
/// group with a page and an item as its members. Neither, nor the subpage the page
/// encloses, is in an answer to a reader with no account; each answer that held a text of
/// one carried a tag the restriction queued; the group reads both.
///
/// 0127 §2 (A14): a set's restriction queues, for each member, what the member's own
/// would: the page an entity is filed under, and the subpages and threads a page
/// encloses. And 0126 §2 (A49): the item's ID leaves the answers about the item its
/// statement is projected onto, as its own restriction takes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_set_made_confidential_is_in_no_answer() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (mut b, p) = planted("hideset").await;
    let db = direct(&b.database).await;
    let markers: Vec<&'static str> = PAGE.iter().chain(ITEM).copied().collect();
    let filled = fill_withholding(&mut b, &p, &markers, &p.item, &shown_by(&p)).await;
    let tags = tags_of(
        &b.database,
        &[&p.item, &p.whole, marker::LOADED_OPEN],
        &[p.page, p.sub],
    )
    .await;
    marker::hide(
        &mut b.alice,
        &db,
        &Hiding::Set {
            name: HIDE_SET,
            members: json!([{"kind": "page", "id": p.page}, {"kind": "entity", "id": p.item}]),
        },
    )
    .await;
    let reached = hidden(&b, &filled, &markers, &tags, TenantTag::Queued, InL1::Gone).await;
    found(&reached, LABEL_READERS, &[]);
    admitted(&mut b, &page_text(&p), SEALED_BODY).await;
    admitted(
        &mut b,
        &format!("action=wbgetentities&ids={}", p.item),
        ITEM_LABEL,
    )
    .await;
}
