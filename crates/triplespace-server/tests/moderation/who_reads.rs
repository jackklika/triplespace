//! Who reads what is hidden (09 §6.2, §6.3; 07 §5.3; 0126 A72): the members of the group
//! the hiding names, and not where a block or the credential of the request took from them
//! the permissions such a reading is made of. One wiki holds a hiding of each kind, and each
//! reader sends every read that answers one. And who is notified of what: a hidden event
//! tells nobody (16 §5.2; 0126 A73).

use std::collections::BTreeSet;

use super::battery::ok;
use super::erasure::{drain, record_of};
use super::moves::{moderated, save};
use super::*;

const TEXT: &str = "Whotext7301";
const SUMMARY: &str = "Whosummary7302";
const WRITER: &str = "Whowriter7303";
const REASON: &str = "Whoreason7304";
const POST: &str = "Whopost7305";
const GONE: &str = "Whogone7306";
const SUPPRESSED: &str = "Whosuppressed7307";
const NAMELESS: &str = "Whonameless7308";

/// What the deletion group's hidings withhold, each by the read that answers it.
const HIDDEN: &[&str] = &[
    "a revision's text",
    "a revision's summary",
    "a revision's user",
    "a record's text",
    "a record's summary",
    "a record's user",
    "a block's reason",
    "a thread's post",
    "a deleted page's record",
];
/// What only a holder of `deletedhistory` is given of a deleted page, whatever its groups.
const HISTORY: &[&str] = &["a deleted page's revisions", "a deleted page's rows"];
/// What the suppression group's hidings withhold.
const SUPPRESSION: &[&str] = &[
    "a suppressed revision's text",
    "a suppressed record's text",
    "a suppression's event",
    "a hidden name",
];

/// Where each hidden thing is read.
struct Planted {
    /// The revision whose text, summary and user are hidden, and its record.
    held: u64,
    record: (u64, u64),
    /// The revision whose text is suppressed, and its record.
    suppressed: u64,
    suppressed_record: (u64, u64),
    thread: u64,
    /// The deleted page, and the record of its one revision.
    gone: u64,
    gone_record: (u64, u64),
}

async fn plant(alice: &mut Client, token: &str) -> Planted {
    let t = enc(token);
    save(alice, token, "Project:Who", "Clean start.").await;
    let from = at(&alice.router, [192, 0, 2, 2]);
    let mut writer = account(&from, WRITER, "writer-secret-1234").await;
    let wt = enc(&writer.csrf().await);
    let r = writer
        .api_post(&format!(
            "action=edit&title=Project:Who&text={TEXT}&summary={SUMMARY}&token={wt}"
        ))
        .await;
    let held = ok(&r)["edit"]["newrevid"].as_u64().expect("a revision");
    let suppressed = save(alice, token, "Project:Who", SUPPRESSED).await;
    save(alice, token, "Project:Who", "Clean end.").await;
    let gone_rev = save(alice, token, "Project:Gone", GONE).await;
    let gone = alice
        .api("action=query&prop=info&titles=Project:Gone")
        .await["query"]["pages"][0]["pageid"]
        .as_u64()
        .expect("the page to delete");
    let who =
        alice.api("action=query&prop=info&titles=Project:Who").await["query"]["pages"][0]["pageid"]
            .as_u64()
            .expect("the page to talk on");
    let r = alice
        .rest(
            "POST",
            "/thread",
            Some(
                json!({"target": {"kind": "page", "id": who}, "subject": "A subject",
                       "text": POST, "token": token}),
            ),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let thread = r.body["thread"].as_u64().expect("a thread");
    let post = r.body["revid"].as_u64().expect("its post");
    let planted = Planted {
        held,
        record: record_of(alice, held).await,
        suppressed,
        suppressed_record: record_of(alice, suppressed).await,
        thread,
        gone,
        gone_record: record_of(alice, gone_rev).await,
    };
    let from = at(&alice.router, [192, 0, 2, 1]);
    let _blocked = account(&from, "Whoblocked", "blocked-secret-1234").await;
    let _nameless = account(&from, NAMELESS, "nameless-secret-1234").await;
    let r = alice
        .api_post(&format!(
            "action=block&user=Whoblocked&reason={REASON}&token={t}"
        ))
        .await;
    let event = ok(&r)["block"]["id"].as_u64().expect("the block's log ID");
    for hide in [
        format!("type=revision&ids={held}&hide=content%7Ccomment%7Cuser"),
        format!("type=revision&ids={post}&hide=content"),
        format!("type=logging&ids={event}&hide=comment"),
        format!("type=revision&ids={suppressed}&hide=content&suppress=yes"),
    ] {
        let r = alice
            .api_post(&format!("action=revisiondelete&{hide}&token={t}"))
            .await;
        assert_eq!(r["revisiondelete"]["items"][0]["status"], "Success", "{r}");
    }
    let r = alice
        .api_post(&format!("action=delete&title=Project:Gone&token={t}"))
        .await;
    ok(&r);
    let r = alice
        .api_post(&format!(
            "action=block&user={NAMELESS}&expiry=infinite&hidename=1&token={t}"
        ))
        .await;
    ok(&r);
    planted
}

/// Everything hidden that `c` is told, by the names of [`HIDDEN`], [`HISTORY`] and
/// [`SUPPRESSION`].
async fn told(c: &mut Client, p: &Planted) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    let mut note = |what: &'static str, told: bool| {
        if told {
            out.insert(what);
        }
    };
    let says = |v: &Value, word: &str| v.to_string().to_lowercase().contains(&word.to_lowercase());
    let of = |rev: u64| {
        format!(
            "action=query&prop=revisions&revids={rev}&rvslots=main\
             &rvprop=ids%7Cuser%7Ccomment%7Ccontent"
        )
    };
    let r = c.api(&of(p.held)).await;
    let row = &r["query"]["pages"][0]["revisions"][0];
    assert_eq!(row["texthidden"], true, "{r}");
    note("a revision's text", says(&r, TEXT));
    note("a revision's summary", says(&r, SUMMARY));
    note("a revision's user", says(&r, WRITER));
    let r = record(c, p.record).await;
    note("a record's text", says(&r, TEXT));
    note("a record's summary", says(&r, SUMMARY));
    // The attestation names the account by its key.
    note("a record's user", r["parts"][2]["state"] == "hidden");
    let r = c.api("action=query&list=blocks&bkusers=Whoblocked").await;
    assert_eq!(
        r["query"]["blocks"][0]["ts-reason-hidden"], true,
        "the block is listed: {r}"
    );
    note("a block's reason", says(&r, REASON));
    let r = c.rest("GET", &format!("/thread/{}", p.thread), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["posts"][0]["texthidden"], true, "{}", r.body);
    note("a thread's post", says(&r.body, POST));
    let r = record(c, p.gone_record).await;
    note("a deleted page's record", says(&r, GONE));
    let r = c
        .api(
            "action=query&prop=deletedrevisions&titles=Project:Gone&drvprop=ids%7Ccontent\
             &drvslots=main",
        )
        .await;
    note("a deleted page's revisions", says(&r, GONE));
    let r = c
        .rest("GET", &format!("/activity?target=page%3A{}", p.gone), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    note(
        "a deleted page's rows",
        r.body["rows"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| !r["revid"].is_null())),
    );
    let r = c.api(&of(p.suppressed)).await;
    note("a suppressed revision's text", says(&r, SUPPRESSED));
    let r = record(c, p.suppressed_record).await;
    note("a suppressed record's text", says(&r, SUPPRESSED));
    let r = c
        .api("action=query&list=logevents&letype=suppress&lelimit=10")
        .await;
    note(
        "a suppression's event",
        r["query"]["logevents"]
            .as_array()
            .is_some_and(|e| !e.is_empty()),
    );
    let r = c.rest("GET", &format!("/actor/{NAMELESS}"), None).await;
    note("a hidden name", r.status == StatusCode::OK);
    out
}

/// A record as `GET /record` answers it.
async fn record(c: &mut Client, at: (u64, u64)) -> Value {
    let r = c
        .rest("GET", &format!("/record/{}/{}", at.0, at.1), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    r.body
}

/// The router with `with` applied to each request before it is answered.
fn changed(
    router: &Router,
    with: impl Fn(&mut Request<Body>) + Clone + Send + Sync + 'static,
) -> Router {
    router.clone().layer(tower::util::MapRequestLayer::new(
        move |mut r: Request<Body>| {
            with(&mut r);
            r
        },
    ))
}

/// The router for requests from this address: an account made through it counts against
/// that address' share of the day.
fn at(router: &Router, address: [u8; 4]) -> Router {
    changed(router, move |r| {
        r.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from((address, 50000))));
    })
}

/// An account's subsidiary in `groups`, with a key of each of `grants`: for each, a client
/// that sends the key and one that logged in with it as a bot password (07 §5.2).
async fn keyed(
    app: &App,
    operator: &mut Client,
    name: &str,
    groups: &[&str],
    grants: &[(&str, &[&str])],
) -> Vec<(Client, Client)> {
    let token = operator.csrf().await;
    let r = operator
        .rest(
            "POST",
            "/account/subsidiaries",
            Some(json!({"name": name, "token": token})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    for g in groups {
        grant(app, name, g).await;
    }
    let mut out = Vec::new();
    for (label, grants) in grants {
        let r = operator
            .rest(
                "POST",
                &format!("/account/subsidiaries/{name}/keys"),
                Some(json!({"label": label, "grants": grants, "token": token})),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
        let issued = &r.body["issued"];
        let bearer = format!("Bearer {}", issued["bearer"].as_str().expect("the key"));
        let by_key = Client {
            router: changed(&operator.router, move |r| {
                r.headers_mut()
                    .insert(header::AUTHORIZATION, bearer.parse().unwrap());
            }),
            cookie: None,
        };
        let mut by_password = Client {
            router: operator.router.clone(),
            cookie: None,
        };
        let t = by_password
            .api("action=query&meta=tokens&type=login")
            .await["query"]["tokens"]["logintoken"]
            .as_str()
            .expect("a login token")
            .to_string();
        let r = by_password
            .api_post(&format!(
                "action=login&lgname={}&lgpassword={}&lgtoken={}",
                enc(issued["login"].as_str().unwrap()),
                enc(issued["secret"].as_str().unwrap()),
                enc(&t)
            ))
            .await;
        assert_eq!(r["login"]["result"], "Success", "{r}");
        out.push((by_key, by_password));
    }
    out
}

/// 09 §6.3; 07 §5.3; 0126 A72: a hidden part, a deleted page's record, a suppression's
/// event and a hidden name are given to a full session of a member of the group the hiding
/// names, whatever that group holds by itself, and to a credential of such a member only
/// with `viewdeleted`; what is suppressed is given to no credential. A block that leaves
/// nothing but `read` takes the reading away, the account's own, its operator's and that of
/// the address alike, and one that stops edits does not. Every read asks the same.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn a_hidden_part_is_not_given_past_a_block_or_a_credentials_grants() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (_database, app, mut alice, token, mut anon) = moderated("whoreads").await;
    let p = plant(&mut alice, &token).await;
    let from = at(&alice.router, [192, 0, 2, 3]);
    let mut reader = account(&from, "Whoreader", "reader-secret-1234").await;
    let mut keeper = account(&from, "Whokeeper", "keeper-secret-1234").await;
    grant(&app, "Whokeeper", "sysop").await;
    let mut warden = account(&from, "Whowarden", "warden-secret-1234").await;
    grant(&app, "Whowarden", "sysop").await;
    grant(&app, "Whowarden", "suppress").await;
    // A member of a group that includes the deletion group and holds no permission.
    let mut auditor = account(&from, "Whoauditor", "auditor-secret-1234").await;
    grant(&app, "Whoauditor", "read-all").await;
    let mut keys = keyed(
        &app,
        &mut warden,
        "Whobot",
        &["sysop", "suppress"],
        &[("basic", &[]), ("viewing", &["viewdeleted"])],
    )
    .await
    .into_iter();
    let (mut basic, mut basic_login) = keys.next().expect("the basic key");
    let (mut viewing, mut viewing_login) = keys.next().expect("the key with viewdeleted");

    let nothing: BTreeSet<&str> = BTreeSet::new();
    let hidden: BTreeSet<&str> = HIDDEN.iter().copied().collect();
    let deleted: BTreeSet<&str> = HIDDEN.iter().chain(HISTORY).copied().collect();
    let all: BTreeSet<&str> = HIDDEN
        .iter()
        .chain(HISTORY)
        .chain(SUPPRESSION)
        .copied()
        .collect();
    let mut wrong = Vec::new();
    for (who, c, expected) in [
        ("no account", &mut anon, &nothing),
        ("an account", &mut reader, &nothing),
        ("a session of the deletion group", &mut keeper, &deleted),
        ("a session of both groups", &mut warden, &all),
        (
            "a session of a group that includes it",
            &mut auditor,
            &hidden,
        ),
        ("a key with `basic`", &mut basic, &nothing),
        ("a bot password with `basic`", &mut basic_login, &nothing),
        ("a key with `viewdeleted`", &mut viewing, &deleted),
        (
            "a bot password with `viewdeleted`",
            &mut viewing_login,
            &deleted,
        ),
    ] {
        let given = told(c, &p).await;
        if given != *expected {
            wrong.push(format!(
                "{who}: given beside what it should be {:?}, not given {:?}",
                given.difference(expected).collect::<Vec<_>>(),
                expected.difference(&given).collect::<Vec<_>>()
            ));
        }
    }

    // A block that stops edits leaves the reading, as it leaves `prop=deletedrevisions`.
    let t = enc(&token);
    let block = |how: &str| format!("action=block&reblock=1&{how}&token={t}");
    ok(&alice.api_post(&block("user=Whokeeper")).await);
    let given = told(&mut keeper, &p).await;
    if given != deleted {
        wrong.push(format!("blocked from edits: {given:?}"));
    }
    // One that leaves nothing but `read` takes it, from the account and its subsidiary.
    ok(&alice
        .api_post(&block("user=Whowarden&tsallbutread=1"))
        .await);
    for (who, c) in [
        ("a blocked session", &mut warden),
        ("a key whose operator is blocked", &mut viewing),
    ] {
        let given = told(c, &p).await;
        if !given.is_empty() {
            wrong.push(format!("{who}: {given:?}"));
        }
    }
    // And so does one on the address, for an account it holds.
    ok(&alice
        .api_post(&block("user=198.51.100.7&tsallbutread=1"))
        .await);
    let mut away = Client {
        router: at(&alice.router, [198, 51, 100, 7]),
        cookie: auditor.cookie.clone(),
    };
    let given = told(&mut away, &p).await;
    if !given.is_empty() {
        wrong.push(format!("from a blocked address: {given:?}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// 16 §5.2; 09 §6.3; 0126 A73: an event about an account whose user or comment is hidden
/// is notified to nobody. Hiding it takes the notification from the account's inbox;
/// addressing that comes to the event after the hiding, as one that is behind does,
/// delivers nothing; and an item that stands in an inbox all the same is not told when the
/// inbox is read, nor counted. Shown again, it is told.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn a_hidden_event_is_notified_to_nobody() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, _anon) = moderated("whonotified").await;
    let t = enc(&token);
    let mut bob = account(&alice.router, "Bob", "bob-secret-1234").await;
    let told = async |c: &mut Client| -> (Vec<(String, String)>, Value) {
        let r = c
            .api("action=query&meta=notifications&notprop=list%7Ccount&notlimit=50")
            .await;
        let of = &r["query"]["notifications"];
        let mut list: Vec<(String, String)> = of["list"]
            .as_array()
            .unwrap_or_else(|| panic!("{r}"))
            .iter()
            .map(|n| {
                (
                    n["type"].as_str().unwrap_or_default().to_string(),
                    n["agent"]["name"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        list.sort();
        (list, of["rawcount"].clone())
    };
    let r = alice
        .api_post(&format!("action=block&user=Bob&reason=Told&token={t}"))
        .await;
    let block = ok(&r)["block"]["id"].as_u64().expect("the block's log ID");
    let rights = alice
        .api("action=query&meta=tokens&type=userrights")
        .await["query"]["tokens"]["userrightstoken"]
        .as_str()
        .expect("a token")
        .to_string();
    let r = alice
        .api_post(&format!(
            "action=userrights&user=Bob&add=bot&reason=Told&token={}",
            enc(&rights)
        ))
        .await;
    ok(&r);
    let l = alice
        .api("action=query&list=logevents&letype=rights&leprop=ids&lelimit=1")
        .await;
    let member = l["query"]["logevents"][0]["logid"]
        .as_u64()
        .expect("the membership's log ID");
    app.catch_up_async().await.expect("addressing");
    let (whole, counted) = told(&mut bob).await;
    assert_eq!(whole.len(), 2, "{whole:?}");
    assert!(whole.iter().all(|(_, by)| by == "Alice"), "{whole:?}");
    assert_eq!(counted, 2);

    let db = direct(&database).await;
    db.batch_execute("CREATE TABLE public.kept AS SELECT * FROM private.inbox")
        .await
        .unwrap();
    for (event, part) in [(block, "user"), (member, "comment")] {
        let r = alice
            .api_post(&format!(
                "action=revisiondelete&type=logging&ids={event}&hide={part}&token={t}"
            ))
            .await;
        assert_eq!(r["revisiondelete"]["items"][0]["status"], "Success", "{r}");
    }
    drain(&database).await;
    app.catch_up_async().await.expect("the purge");
    assert_eq!(told(&mut bob).await, (Vec::new(), json!(0)), "purged");

    // Addressing that has not come to the events yet when they are hidden.
    let behind = db
        .execute(
            "UPDATE ops.projection_state SET applied_offset = 0
             WHERE projection = 'addressing' AND partition IN
                   (SELECT partition FROM log.partition WHERE tenant = $1 AND name = 'actors')",
            &[&TENANT],
        )
        .await
        .unwrap();
    assert_eq!(behind, 1);
    app.catch_up_async().await.expect("addressing again");
    let held: i64 = db
        .query_one(
            "SELECT count(*) FROM private.inbox i
             JOIN view.activity a ON a.partition = i.partition AND a.\"offset\" = i.\"offset\"
             WHERE a.tenant = $1 AND a.logid = ANY($2)",
            &[
                &TENANT,
                &[block, member]
                    .map(|id| i64::try_from(id).unwrap())
                    .to_vec(),
            ],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        told(&mut bob).await,
        (Vec::new(), json!(0)),
        "not delivered"
    );
    assert_eq!(held, 0, "no inbox holds one");

    // One that an inbox holds all the same.
    db.batch_execute(
        "DELETE FROM private.inbox;
         INSERT INTO private.inbox OVERRIDING SYSTEM VALUE SELECT * FROM public.kept",
    )
    .await
    .unwrap();
    assert_eq!(told(&mut bob).await, (Vec::new(), json!(0)), "not told");
    for (event, part) in [(block, "user"), (member, "comment")] {
        let r = alice
            .api_post(&format!(
                "action=revisiondelete&type=logging&ids={event}&show={part}&token={t}"
            ))
            .await;
        assert_eq!(r["revisiondelete"]["items"][0]["status"], "Success", "{r}");
    }
    assert_eq!(told(&mut bob).await, (whole, json!(2)), "shown again");
}
