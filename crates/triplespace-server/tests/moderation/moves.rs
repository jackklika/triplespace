//! A move keeps its page's text, and its revision reads the text of the record that holds
//! it (01 §5.1, §5.3; 03 §4.2; 0006 §7, A78): once that text is erased or hidden, no move
//! that kept it shows it, nor an older one in its place; while the page shows it, however
//! many moves and uploads follow, it is not erased from under the page.

use super::erasure::{drain, erase, rebuilds_alike, record_of};
use super::*;

/// What the pages of these tests said once, in a word no other text has.
const LIBEL: &str = "zz9libel";
/// What the page links to and is filed under in that text.
const LINK: &str = "zz9link";

fn libel() -> String {
    format!("A {LIBEL} [[Project:{LINK}]] [[Category:{LINK}]].")
}

/// An instance of its own with Alice, who may erase, her token, and a reader with no
/// account.
pub(super) async fn moderated(name: &str) -> (String, App, Client, String, Client) {
    let (database, app, mut alice) = instance(name).await;
    grant(&app, "Alice", "suppress").await;
    let token = alice.csrf().await;
    let anon = Client {
        router: alice.router.clone(),
        cookie: None,
    };
    (database, app, alice, token, anon)
}

/// Saves `text` as the page's, and gives the revision.
pub(super) async fn save(c: &mut Client, token: &str, title: &str, text: &str) -> u64 {
    let r = c
        .api_post(&format!(
            "action=edit&title={}&text={}&token={}",
            enc(title),
            enc(text),
            enc(token)
        ))
        .await;
    r["edit"]["newrevid"]
        .as_u64()
        .unwrap_or_else(|| panic!("{r}"))
}

/// Moves the page without a redirect, and gives the move's revision.
pub(super) async fn move_page(c: &mut Client, token: &str, from: &str, to: &str) -> u64 {
    let r = c
        .api_post(&format!(
            "action=move&from={}&to={}&noredirect=1&token={}",
            enc(from),
            enc(to),
            enc(token)
        ))
        .await;
    assert!(r["move"]["to"].is_string(), "{r}");
    let r = c
        .api(&format!(
            "action=query&prop=revisions&titles={}&rvprop=ids&rvlimit=1",
            enc(to)
        ))
        .await;
    r["query"]["pages"][0]["revisions"][0]["revid"]
        .as_u64()
        .unwrap_or_else(|| panic!("{r}"))
}

/// `action=revisiondelete` of one revision's text, `how` being `hide` or `show`.
pub(super) async fn text_of_revision(c: &mut Client, token: &str, how: &str, revid: u64) {
    let r = c
        .api_post(&format!(
            "action=revisiondelete&type=revision&ids={revid}&{how}=content&token={}",
            enc(token)
        ))
        .await;
    assert_eq!(r["revisiondelete"]["items"][0]["status"], "Success", "{r}");
}

/// The page's revisions with their texts, oldest first.
pub(super) async fn history(c: &mut Client, title: &str) -> Vec<Value> {
    let r = c
        .api(&format!(
            "action=query&prop=revisions&titles={}&rvprop=ids|content|flags&rvslots=main\
             &rvlimit=20&rvdir=newer",
            enc(title)
        ))
        .await;
    r["query"]["pages"][0]["revisions"]
        .as_array()
        .unwrap_or_else(|| panic!("{r}"))
        .clone()
}

/// The text `prop=revisions` shows at a revision, if any.
pub(super) fn shown(history: &[Value], revid: u64) -> Option<String> {
    history
        .iter()
        .find(|r| r["revid"] == revid)
        .unwrap_or_else(|| panic!("r{revid} in {history:?}"))["slots"]["main"]["content"]
        .as_str()
        .map(str::to_string)
}

/// The flags of a revision's hidden text: `texthidden`, `erased`, `suppressed`.
pub(super) fn flags(history: &[Value], revid: u64) -> (bool, bool, bool) {
    let r = history
        .iter()
        .find(|r| r["revid"] == revid)
        .unwrap_or_else(|| panic!("r{revid} in {history:?}"));
    let on = |name: &str| r[name] == json!(true);
    (on("texthidden"), on("erased"), on("suppressed"))
}

/// The page with its whole history as `POST /export` writes it for the caller.
pub(super) async fn exported(c: &mut Client, title: &str) -> String {
    let r = c
        .rest(
            "POST",
            "/export",
            Some(json!({"format": "xml", "pages": [title], "history": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    r.body
        .as_str()
        .map_or_else(|| r.body.to_string(), str::to_string)
}

/// The `<revision>` of an export with this ID.
fn exported_revision(xml: &str, revid: u64) -> &str {
    xml.split("<revision>")
        .find(|r| r.trim_start().starts_with(&format!("<id>{revid}</id>")))
        .unwrap_or_else(|| panic!("r{revid} in {xml}"))
}

pub(super) fn ask(token: &str) -> Value {
    json!({"reason": "privacy", "authority": "ticket:1", "token": token})
}

/// 0006 §7 (A78); 01 §5.1, §5.3: the text of a revision that a later one replaced is
/// erased. The move between them kept that text: it shows none now, to anyone, flagged as
/// the revision is, and not the older text before them. No table holds the text. The move
/// is still a move in the log. A rebuild derives the same. The revision, the move and a
/// second move are each read by every path a page's text has: the history, a parse of the
/// revision, a comparison and an export of the history.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
async fn an_erased_text_goes_from_the_moves_that_kept_it() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, mut anon) = moderated("movetext").await;
    let first = save(&mut alice, &token, "Project:Moving", "Clean start.").await;
    let held = save(&mut alice, &token, "Project:Moving", &libel()).await;
    let one = move_page(&mut alice, &token, "Project:Moving", "Project:Moved").await;
    let two = move_page(&mut alice, &token, "Project:Moved", "Project:Moved twice").await;
    let last = save(&mut alice, &token, "Project:Moved twice", "Clean end.").await;
    let after = move_page(
        &mut alice,
        &token,
        "Project:Moved twice",
        "Project:Moved on",
    )
    .await;
    drain(&database).await;

    // The revision, and both moves, say what the page said then.
    let h = history(&mut anon, "Project:Moved on").await;
    for r in [held, one, two] {
        assert_eq!(shown(&h, r).as_deref(), Some(libel().as_str()), "r{r}");
        assert_eq!(flags(&h, r), (false, false, false), "r{r}");
        let p = anon.api(&format!("action=parse&oldid={r}&prop=text")).await;
        assert!(p.to_string().contains(LIBEL), "r{r}: {p}");
    }
    let c = anon
        .api(&format!("action=compare&fromrev={first}&torev={two}"))
        .await;
    assert!(c.to_string().contains(LIBEL), "{c}");
    let xml = exported(&mut anon, "Project:Moved on").await;
    for r in [held, one, two] {
        assert!(exported_revision(&xml, r).contains(LIBEL), "r{r}: {xml}");
    }

    let record = record_of(&mut alice, held).await;
    let r = erase(&mut alice, record, ask(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    common::held_only(&database, &[LIBEL], &[], "when the erasure answers").await;

    // Nobody reads it at the revision or at the moves, and none says an older text.
    let read = async |alice: &mut Client, anon: &mut Client, when: &str| {
        for (who, c) in [("Alice", alice), ("a reader", anon)] {
            let h = history(c, "Project:Moved on").await;
            for r in [held, one, two] {
                assert_eq!(shown(&h, r), None, "{when}, {who}, r{r}");
                assert_eq!(flags(&h, r), (true, true, false), "{when}, {who}, r{r}");
                let p = c.api(&format!("action=parse&oldid={r}&prop=text")).await;
                assert_eq!(p["error"]["code"], "permissiondenied", "{when}, r{r}: {p}");
                for (from, to) in [(first, r), (r, last)] {
                    let d = c
                        .api(&format!("action=compare&fromrev={from}&torev={to}"))
                        .await;
                    assert_eq!(
                        d["error"]["code"], "missingcontent",
                        "{when}, {who}, r{from} to r{to}: {d}"
                    );
                }
            }
            assert_eq!(shown(&h, first).as_deref(), Some("Clean start."), "{when}");
            for r in [last, after] {
                assert_eq!(shown(&h, r).as_deref(), Some("Clean end."), "{when}, r{r}");
                assert_eq!(flags(&h, r), (false, false, false), "{when}, r{r}");
            }
            let xml = exported(c, "Project:Moved on").await;
            assert!(!xml.contains(LIBEL), "{when}, {who}: {xml}");
            for r in [held, one, two] {
                let x = exported_revision(&xml, r);
                assert!(x.contains("deleted=\"deleted\""), "{when}, r{r}: {x}");
                assert!(!x.contains("Clean"), "{when}, r{r}: {x}");
            }
            // The moves' own events say what they said: their titles are not the text.
            let log = c.api("action=query&list=logevents&letype=move").await;
            for title in ["Moving", "Moved", "Moved twice", "Moved on"] {
                assert!(log.to_string().contains(title), "{when}, {who}: {log}");
            }
            assert!(!log.to_string().contains("actionhidden"), "{when}: {log}");
        }
    };
    read(&mut alice, &mut anon, "after the erasure").await;
    drain(&database).await;
    common::held_only(&database, &[LIBEL, LINK], &[], "after the worker ran").await;
    rebuilds_alike(&database).await;
    read(&mut alice, &mut anon, "after a rebuild").await;
}

/// 0006 §7 (A78); 01 §5.1; 0126 A36: a text is the page's while no later one replaced it,
/// however many moves and uploads follow, and is refused (`ts-erase-current`). A move
/// holds no text of its own to erase. Once the page is edited, the text goes, and with it
/// what each move and upload after it showed.
#[tokio::test(flavor = "multi_thread")]
async fn a_text_stays_while_the_page_shows_it_through_moves_and_uploads() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, mut anon) = moderated("movecurrent").await;
    let blobs = std::env::temp_dir().join(format!("ts-moves-blobs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&blobs);
    app.set_blobs(scatter_blob::BlobStore::filesystem(&blobs).unwrap());

    save(&mut alice, &token, "File:Moving.png", "Clean start.").await;
    let held = save(&mut alice, &token, "File:Moving.png", &libel()).await;
    let record = record_of(&mut alice, held).await;
    let mut title = "File:Moving.png".to_string();
    let mut moves = Vec::new();
    for (step, fill) in [(1, 91), (2, 92)] {
        let to = format!("File:Moved {step}.png");
        moves.push(move_page(&mut alice, &token, &title, &to).await);
        title = to;
        let r = erase(&mut alice, record, ask(&token)).await;
        assert_eq!(
            r.status,
            StatusCode::CONFLICT,
            "after move {step}: {}",
            r.body
        );
        assert_eq!(r.body["code"], "ts-erase-current", "{}", r.body);
        let r = marker::upload(
            &mut alice,
            &token,
            title.strip_prefix("File:").unwrap(),
            "a version",
            "",
            &marker::png(fill),
        )
        .await;
        assert_eq!(r["upload"]["result"], "Success", "{r}");
        let r = erase(&mut alice, record, ask(&token)).await;
        assert_eq!(
            r.status,
            StatusCode::CONFLICT,
            "after upload {step}: {}",
            r.body
        );
        assert_eq!(r.body["code"], "ts-erase-current", "{}", r.body);
    }
    let h = history(&mut anon, &title).await;
    for r in std::iter::once(held).chain(moves.clone()) {
        assert_eq!(shown(&h, r).as_deref(), Some(libel().as_str()), "r{r}");
    }
    // Hidden while the page shows it: it is hidden at the moves, and the search finds the
    // page by its title alone, though its latest revision is an upload (09 §6.3).
    let search = async |c: &mut Client, words: &str| {
        c.api(&format!(
            "action=query&list=search&srsearch={words}&srnamespace=6"
        ))
        .await["query"]["searchinfo"]["totalhits"]
            .as_u64()
    };
    assert_eq!(search(&mut anon, LIBEL).await, Some(1));
    text_of_revision(&mut alice, &token, "hide", held).await;
    assert_eq!(search(&mut anon, LIBEL).await, Some(0));
    assert_eq!(search(&mut anon, "Moved").await, Some(1));
    let h = history(&mut anon, &title).await;
    for r in std::iter::once(held).chain(moves.clone()) {
        assert_eq!(shown(&h, r), None, "r{r}: {h:?}");
    }
    text_of_revision(&mut alice, &token, "show", held).await;
    assert_eq!(search(&mut anon, LIBEL).await, Some(1));
    // The move's own record has no text of its own.
    let of_move = record_of(&mut alice, moves[1]).await;
    let mut text = ask(&token);
    text["parts"] = json!(["text"]);
    let r = erase(&mut alice, of_move, text).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.body);
    assert_eq!(r.body["code"], "ts-erase-part", "{}", r.body);

    save(&mut alice, &token, &title, "Clean end.").await;
    let r = erase(&mut alice, record, ask(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    common::held_only(&database, &[LIBEL], &[], "when the erasure answers").await;
    let h = history(&mut anon, &title).await;
    for r in std::iter::once(held).chain(moves) {
        assert_eq!(shown(&h, r), None, "r{r}");
        assert_eq!(flags(&h, r), (true, true, false), "r{r}");
    }
    drain(&database).await;
    common::held_only(&database, &[LIBEL, LINK], &[], "after the worker ran").await;
    rebuilds_alike(&database).await;
}

/// 0023 §5; 09 §4.3; 0006 A78: a revision's text is hidden. The move that kept it shows
/// none either, flagged as the revision is, on the page while the text is its latest and
/// in the history after; the search finds the page by its title alone. The move's event
/// keeps its titles, which hiding a text does not hide. Once the text is shown again, the
/// move shows it too.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
async fn a_hidden_text_is_hidden_at_the_moves_that_kept_it() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, mut anon) = moderated("movehidden").await;
    save(&mut alice, &token, "Project:Moving", "Clean start.").await;
    let held = save(&mut alice, &token, "Project:Moving", &libel()).await;
    let moved = move_page(&mut alice, &token, "Project:Moving", "Project:Moved").await;
    drain(&database).await;

    let found = async |anon: &mut Client, words: &str| {
        let r = anon
            .api(&format!(
                "action=query&list=search&srsearch={words}&srnamespace=*"
            ))
            .await;
        (
            r["query"]["searchinfo"]["totalhits"].as_u64().unwrap_or(0),
            r.to_string(),
        )
    };
    let page =
        async |anon: &mut Client| anon.api("action=parse&page=Project:Moved&prop=text").await;

    // While the page shows it: the page has no text to show, and is found by its title.
    assert_eq!(found(&mut anon, LIBEL).await.0, 1);
    assert!(page(&mut anon).await.to_string().contains(LIBEL));
    text_of_revision(&mut alice, &token, "hide", held).await;
    let h = history(&mut anon, "Project:Moved").await;
    for r in [held, moved] {
        assert_eq!(shown(&h, r), None, "r{r}: {h:?}");
        assert_eq!(flags(&h, r), (true, false, false), "r{r}: {h:?}");
    }
    let p = page(&mut anon).await;
    assert_eq!(p["error"]["code"], "permissiondenied", "{p}");
    assert_eq!(found(&mut anon, LIBEL).await.0, 0);
    let (n, hits) = found(&mut anon, "Moved").await;
    assert_eq!(n, 1, "{hits}");
    assert!(!hits.contains(LIBEL), "{hits}");
    text_of_revision(&mut alice, &token, "show", held).await;
    assert_eq!(
        shown(&history(&mut anon, "Project:Moved").await, moved).as_deref(),
        Some(libel().as_str())
    );
    assert!(page(&mut anon).await.to_string().contains(LIBEL));
    assert_eq!(found(&mut anon, LIBEL).await.0, 1);

    // And in the history, once the page was edited.
    let last = save(&mut alice, &token, "Project:Moved", "Clean end.").await;
    let read = |r: u64| format!("action=parse&oldid={r}&prop=text");
    assert!(anon.api(&read(moved)).await.to_string().contains(LIBEL));
    let xml = exported(&mut anon, "Project:Moved").await;
    assert!(exported_revision(&xml, moved).contains(LIBEL), "{xml}");
    let r = alice
        .api_post(&format!(
            "action=revisiondelete&type=revision&ids={held}&hide=content&suppress=yes&token={}",
            enc(&token)
        ))
        .await;
    assert_eq!(r["revisiondelete"]["items"][0]["suppressed"], true, "{r}");
    // Alice is in the suppression group, which a history gives the text (0126 A63), and
    // which a parse and a comparison refuse as they refuse everyone.
    for (who, c, left) in [
        ("Alice", &mut alice, Some(libel())),
        ("a reader", &mut anon, None),
    ] {
        let h = history(c, "Project:Moved").await;
        for r in [held, moved] {
            assert_eq!(shown(&h, r), left, "{who}, r{r}: {h:?}");
            assert_eq!(flags(&h, r), (true, false, true), "{who}, r{r}: {h:?}");
            let p = c.api(&read(r)).await;
            assert_eq!(p["error"]["code"], "permissiondenied", "{who}, r{r}: {p}");
            let d = c
                .api(&format!("action=compare&fromrev={r}&torev={last}"))
                .await;
            assert_eq!(d["error"]["code"], "missingcontent", "{who}, r{r}: {d}");
        }
        let log = c.api("action=query&list=logevents&letype=move").await;
        let event = &log["query"]["logevents"][0];
        assert_eq!(
            event["params"]["ts-from-title"], "Project:Moving",
            "{who}: {log}"
        );
        assert!(event.get("actionhidden").is_none(), "{who}: {log}");
    }
    let xml = exported(&mut anon, "Project:Moved").await;
    for r in [held, moved] {
        let x = exported_revision(&xml, r);
        assert!(x.contains("deleted=\"deleted\""), "r{r}: {x}");
        assert!(!x.contains(LIBEL) && !x.contains("Clean"), "r{r}: {x}");
    }
    // In the feed, the change says its text is hidden, and still that it is a move.
    let feed = anon.rest("GET", "/activity?limit=50", None).await;
    let row = feed.body["changes"]
        .as_array()
        .or_else(|| feed.body["rows"].as_array())
        .or_else(|| feed.body["activity"].as_array())
        .unwrap_or_else(|| panic!("{}", feed.body))
        .iter()
        .find(|r| r["revid"] == moved)
        .unwrap_or_else(|| panic!("r{moved} in {}", feed.body))
        .clone();
    assert_eq!(row["visibility"], json!(["content", "suppressed"]), "{row}");
    assert_eq!(
        row["log"]["params"]["ts-from-title"], "Project:Moving",
        "{row}"
    );

    text_of_revision(&mut alice, &token, "show", held).await;
    let h = history(&mut anon, "Project:Moved").await;
    for r in [held, moved] {
        assert_eq!(shown(&h, r).as_deref(), Some(libel().as_str()), "r{r}");
        assert_eq!(flags(&h, r), (false, false, false), "r{r}: {h:?}");
        assert!(anon.api(&read(r)).await.to_string().contains(LIBEL), "r{r}");
    }
    rebuilds_alike(&database).await;
}

/// 0117 §1 (09 §6.7); 0006 A78: a rollback to a move puts back the text the move kept,
/// and is refused once that text is erased, rather than putting back an older one.
#[tokio::test(flavor = "multi_thread")]
async fn a_rollback_to_a_move_puts_back_the_text_it_kept_or_none() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, _) = moderated("moverollback").await;
    let mut bob = account(&alice.router, "Bob", "bob-password-1234").await;
    let bt = bob.csrf().await;
    save(&mut alice, &token, "Project:Moving", "Clean start.").await;
    let held = save(&mut alice, &token, "Project:Moving", &libel()).await;
    move_page(&mut alice, &token, "Project:Moving", "Project:Moved").await;
    let roll = async |alice: &mut Client| {
        let t = alice.api("action=query&meta=tokens&type=rollback").await["query"]["tokens"]
            ["rollbacktoken"]
            .as_str()
            .unwrap()
            .to_string();
        alice
            .api_post(&format!(
                "action=rollback&title=Project:Moved&user=Bob&token={}",
                enc(&t)
            ))
            .await
    };
    let now = async |c: &mut Client| {
        let r = c
            .api("action=query&prop=revisions&titles=Project:Moved&rvprop=content&rvslots=main")
            .await;
        r["query"]["pages"][0]["revisions"][0]["slots"]["main"]["content"]
            .as_str()
            .map(str::to_string)
    };
    save(&mut bob, &bt, "Project:Moved", "Bob was here.").await;
    let r = roll(&mut alice).await;
    assert!(r["rollback"]["revid"].is_u64(), "{r}");
    assert_eq!(now(&mut alice).await.as_deref(), Some(libel().as_str()));
    let again = r["rollback"]["revid"].as_u64().unwrap();

    // The rollback wrote the text again, in a record of its own: both go.
    save(&mut bob, &bt, "Project:Moved", "Bob was here again.").await;
    for revid in [held, again] {
        let record = record_of(&mut alice, revid).await;
        let r = erase(&mut alice, record, ask(&token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    }
    common::held_only(&database, &[LIBEL], &[], "when the erasures answer").await;
    let r = roll(&mut alice).await;
    assert!(r["error"]["code"].is_string(), "{r}");
    assert_eq!(
        now(&mut alice).await.as_deref(),
        Some("Bob was here again.")
    );
}

/// Fails unless `c` is told at each of `revs` that its text is hidden, by `prop=revisions`
/// or, where the page is deleted, by `prop=deletedrevisions`, and is given the text beside
/// that where `left`, in an answer no shared cache may keep, and nothing of it otherwise.
async fn text_left(c: &mut Client, title: &str, module: &str, revs: &[u64], left: bool, who: &str) {
    let p = if module == "revisions" { "rv" } else { "drv" };
    let r = c
        .send(
            "GET",
            &format!(
                "/w/api.php?action=query&prop={module}&titles={}&{p}prop=ids%7Ccontent%7Cflags\
                 &{p}slots=main&{p}limit=20&format=json&formatversion=2",
                enc(title)
            ),
            None,
            None,
            &[],
        )
        .await;
    let h = r.body["query"]["pages"][0][module]
        .as_array()
        .unwrap_or_else(|| panic!("{who}: {}", r.body));
    for rev in revs {
        let (hidden, erased, _) = flags(h, *rev);
        assert!(hidden && !erased, "{who}, r{rev}: {h:?}");
        let given = left.then(libel);
        assert_eq!(shown(h, *rev), given, "{who}, r{rev}: {h:?}");
        // The same where the revision is asked for alone, so that the answer does not hold
        // the row of the record whose hiding is meant.
        if module == "revisions" {
            let one = c
                .api(&format!(
                    "action=query&prop=revisions&revids={rev}&rvprop=ids%7Ccontent&rvslots=main"
                ))
                .await;
            let h = one["query"]["pages"][0][module]
                .as_array()
                .unwrap_or_else(|| panic!("{who}: {one}"));
            assert_eq!(h.len(), 1, "{who}: {one}");
            assert!(flags(h, *rev).0, "{who}, r{rev} alone: {one}");
            assert_eq!(shown(h, *rev), given, "{who}, r{rev} alone: {one}");
        }
    }
    if left {
        let cache = r
            .headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert!(
            cache.contains("private") && !cache.contains("s-maxage"),
            "{who}: kept by `{cache}`"
        );
    }
}

/// Fails unless `GET /record` says the text of the record that holds it is `state`, to `c`,
/// gives it only where that is `hidden`, and says nothing of the text at the record of a
/// move, which holds none.
async fn record_says(
    c: &mut Client,
    holder: (u64, u64),
    moves: &[(u64, u64)],
    state: &str,
    who: &str,
) {
    let r = c
        .rest("GET", &format!("/record/{}/{}", holder.0, holder.1), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{who}: {}", r.body);
    // The text is the part a page's record adds to the three every record has.
    assert_eq!(r.body["parts"][3]["state"], state, "{who}: {}", r.body);
    assert_eq!(
        r.body.to_string().contains(LIBEL),
        state == "hidden",
        "{who}: {}",
        r.body
    );
    for m in moves {
        let r = c
            .rest("GET", &format!("/record/{}/{}", m.0, m.1), None)
            .await;
        assert_eq!(r.status, StatusCode::OK, "{who}: {}", r.body);
        assert!(!r.body.to_string().contains(LIBEL), "{who}: {}", r.body);
    }
}

/// 09 §6.3; 0006 A78; 0126 A63: a hidden text is given, flagged as hidden, to the group its
/// hiding leaves it to, at the revision and at every move that kept it. That group is the
/// one the hiding of the record that holds the text names: the deletion group, and the
/// suppression group alone once it is suppressed, though the move's own record hides
/// nothing. A move whose own record is hidden gives the text to those both hidings leave it
/// to. The same holds of a deleted page's history, and an erased text is given to nobody.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn a_hidden_text_at_a_move_is_left_to_the_group_its_records_hiding_names() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (_database, app, mut alice, token, mut anon) = moderated("moveleft").await;
    let mut reader = account(&alice.router, "Movereader", "movereader-secret-1234").await;
    let mut sysop = account(&alice.router, "Movesysop", "movesysop-secret-1234").await;
    grant(&app, "Movesysop", "sysop").await;
    save(&mut alice, &token, "Project:Moving", "Clean start.").await;
    let held = save(&mut alice, &token, "Project:Moving", &libel()).await;
    let one = move_page(&mut alice, &token, "Project:Moving", "Project:Moved").await;
    let two = move_page(&mut alice, &token, "Project:Moved", "Project:Moved on").await;
    save(&mut alice, &token, "Project:Moved on", "Clean end.").await;
    let title = "Project:Moved on";
    let all = [held, one, two];
    let holder = record_of(&mut alice, held).await;
    let moves = [
        record_of(&mut alice, one).await,
        record_of(&mut alice, two).await,
    ];

    // Hidden from all but the deletion group, which Alice and an administrator are in.
    text_of_revision(&mut alice, &token, "hide", held).await;
    for (who, c, left) in [
        ("no account", &mut anon, false),
        ("an account", &mut reader, false),
        ("an administrator", &mut sysop, true),
        ("Alice", &mut alice, true),
    ] {
        text_left(c, title, "revisions", &all, left, who).await;
        let state = if left { "hidden" } else { "withheld" };
        record_says(c, holder, &moves, state, who).await;
    }
    text_left(
        &mut anon,
        title,
        "revisions",
        &all,
        false,
        "no account, again",
    )
    .await;

    // Suppressed at the record that holds it: the deletion right alone is not enough, at
    // the moves as at the revision.
    let suppress = async |c: &mut Client, revid: u64, how: &str| {
        let r = c
            .api_post(&format!(
                "action=revisiondelete&type=revision&ids={revid}&{how}&token={}",
                enc(&token)
            ))
            .await;
        assert_eq!(r["revisiondelete"]["items"][0]["status"], "Success", "{r}");
    };
    suppress(&mut alice, held, "hide=content&suppress=yes").await;
    for (who, c, left) in [
        ("suppressed, no account", &mut anon, false),
        ("suppressed, an account", &mut reader, false),
        ("suppressed, an administrator", &mut sysop, false),
        ("suppressed, Alice", &mut alice, true),
    ] {
        text_left(c, title, "revisions", &all, left, who).await;
        let state = if left { "hidden" } else { "withheld" };
        record_says(c, holder, &moves, state, who).await;
    }

    // A deleted page's history says the same to those who may read it.
    let t = enc(&token);
    let r = alice
        .api_post(&format!("action=delete&title={}&token={t}", enc(title)))
        .await;
    assert!(r["delete"].is_object(), "{r}");
    let deleted = "deletedrevisions";
    text_left(
        &mut sysop,
        title,
        deleted,
        &all,
        false,
        "deleted, an administrator",
    )
    .await;
    text_left(&mut alice, title, deleted, &all, true, "deleted, Alice").await;
    suppress(&mut alice, held, "hide=content&suppress=no").await;
    text_left(
        &mut sysop,
        title,
        deleted,
        &all,
        true,
        "deleted, no longer suppressed",
    )
    .await;
    let r = alice
        .api_post(&format!("action=undelete&title={}&token={t}", enc(title)))
        .await;
    assert!(r["undelete"].is_object(), "{r}");

    // One move's own record is suppressed as well: at that move both hidings are asked,
    // and at the revision and the other move the holder's alone.
    suppress(&mut alice, one, "hide=content&suppress=yes").await;
    text_left(
        &mut sysop,
        title,
        "revisions",
        &[held, two],
        true,
        "a move suppressed",
    )
    .await;
    text_left(
        &mut sysop,
        title,
        "revisions",
        &[one],
        false,
        "the suppressed move",
    )
    .await;
    text_left(
        &mut alice,
        title,
        "revisions",
        &all,
        true,
        "a move suppressed, Alice",
    )
    .await;

    // Erased, the text is given to nobody, though the hiding stands.
    let r = erase(&mut alice, holder, ask(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    for (who, c) in [
        ("erased, no account", &mut anon),
        ("erased, an administrator", &mut sysop),
        ("erased, Alice", &mut alice),
    ] {
        let h = history(c, title).await;
        for r in all {
            assert_eq!(shown(&h, r), None, "{who}, r{r}: {h:?}");
            let (hidden, erased, _) = flags(&h, r);
            assert!(hidden && erased, "{who}, r{r}: {h:?}");
        }
        record_says(c, holder, &moves, "erased", who).await;
    }
}

/// 0006 A39, A78; 0023 §8: a page that was moved is deleted, its history read by its
/// deletion group without the erased text at the move, restored, and erased whole.
#[tokio::test(flavor = "multi_thread")]
async fn a_moved_page_is_deleted_restored_and_erased_whole() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, mut anon) = moderated("moveddeleted").await;
    save(&mut alice, &token, "Project:Moving", "Clean start.").await;
    let held = save(&mut alice, &token, "Project:Moving", &libel()).await;
    let moved = move_page(&mut alice, &token, "Project:Moving", "Project:Moved").await;
    let kept = save(&mut alice, &token, "Project:Moved", "Zz9kept.").await;
    let later = move_page(&mut alice, &token, "Project:Moved", "Project:Moved on").await;
    let record = record_of(&mut alice, held).await;
    let r = erase(&mut alice, record, ask(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let page = |r: &Value| r["query"]["pages"][0].clone();

    let t = enc(&token);
    let r = alice
        .api_post(&format!("action=delete&title=Project:Moved on&token={t}"))
        .await;
    assert!(r["delete"].is_object(), "{r}");
    let r = alice
        .api(
            "action=query&prop=deletedrevisions&titles=Project:Moved_on&drvprop=ids|content|flags\
             &drvslots=main&drvlimit=20",
        )
        .await;
    let h = page(&r)["deletedrevisions"]
        .as_array()
        .unwrap_or_else(|| panic!("{r}"))
        .clone();
    for r in [held, moved] {
        assert_eq!(shown(&h, r), None, "r{r}: {h:?}");
        assert_eq!(flags(&h, r), (true, true, false), "r{r}: {h:?}");
    }
    for r in [kept, later] {
        assert_eq!(shown(&h, r).as_deref(), Some("Zz9kept."), "r{r}: {h:?}");
    }
    let r = alice
        .api_post(&format!("action=undelete&title=Project:Moved on&token={t}"))
        .await;
    assert!(r["undelete"].is_object(), "{r}");
    let r = anon
        .api("action=query&prop=revisions&titles=Project:Moved_on&rvprop=ids|content&rvslots=main")
        .await;
    let id = page(&r)["pageid"].as_u64().unwrap_or_else(|| panic!("{r}"));
    assert!(r.to_string().contains("Zz9kept."), "{r}");
    rebuilds_alike(&database).await;

    let r = alice
        .rest("POST", &format!("/page/{id}/erase"), Some(ask(&token)))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    common::held_only(
        &database,
        &["Zz9kept", LIBEL],
        &[],
        "when the erasure answers",
    )
    .await;
    drain(&database).await;
    rebuilds_alike(&database).await;
}

/// 0006 A78; 01 §5.3: a database written before a move named the record that holds its
/// text. Each move held a copy, so an erasure took the text from its record and left the
/// copy, or took the text the page showed, and the page went on showing it. The migration
/// brings each to what the projection writes now, without a rebuild: the erased texts are
/// in no table, the page they were erased from under shows no text and is found by its
/// title alone, a text nobody erased is shown as before, and a rebuild derives the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_with_copies_at_its_moves_is_repaired() {
    repaired("movemigrated", false).await;
}

/// The same, of a database whose feed was behind its log, as one is that stopped between
/// a commit and what is composed after it, or whose feed stopped at a move of a file's
/// page. No move is in `view.activity`, and the migration does not need them there. The
/// page that shows an erased text has no words of its own either, as one had whose only
/// text its source withheld.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_whose_feed_is_behind_is_repaired() {
    repaired("movebehind", true).await;
}

#[allow(clippy::too_many_lines)]
async fn repaired(name: &str, behind: bool) {
    const MIGRATION: &str = "0090_moved_text";
    const STANDS: &str = "zz9stands";
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, mut anon) = moderated(name).await;
    let db = direct(&database).await;
    // Three pages, each with a text a move kept: one edited since, one that still shows
    // it, and one whose text nobody erases, edited since too.
    let mut held = Vec::new();
    let mut moved = Vec::new();
    for (page, text) in [("One", libel()), ("Two", libel()), ("Three", STANDS.into())] {
        let (from, to) = (format!("Project:{page}"), format!("Project:{page} moved"));
        save(&mut alice, &token, &from, "Clean start.").await;
        held.push(save(&mut alice, &token, &from, &text).await);
        moved.push(move_page(&mut alice, &token, &from, &to).await);
        if page != "Two" {
            save(&mut alice, &token, &to, "Clean end.").await;
        }
    }
    triplespace_projections::reports::rebuild(app.pool(), TENANT)
        .await
        .expect("the reports");
    drain(&database).await;
    common::held_first(&database, &[LIBEL, LINK, STANDS]).await;

    // As it was: a copy at each move, which neither the refusal of a current text nor the
    // erasure looked past, and no row for a text that is not held.
    db.batch_execute(
        "UPDATE view.entity_revision m SET state = t.state, text_offset = NULL
           FROM view.entity_revision t
          WHERE t.partition = m.partition AND t.\"offset\" = m.text_offset",
    )
    .await
    .expect("copies");
    let (partition, first) = record_of(&mut alice, held[0]).await;
    for revid in [held[0], held[1]] {
        let record = record_of(&mut alice, revid).await;
        let r = erase(&mut alice, record, ask(&token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    }
    drain(&database).await;
    db.batch_execute(&format!(
        "DELETE FROM view.entity_revision WHERE state IS NULL;
         ALTER TABLE view.entity_revision DROP COLUMN text_offset;
         ALTER TABLE view.entity_revision ALTER COLUMN state SET NOT NULL;
         DELETE FROM ops.erase_vacuum;
         DELETE FROM ops.migration WHERE name = '{MIGRATION}'"
    ))
    .await
    .expect("the schema before");
    let left = common::held_at(&database, &[LIBEL]).await;
    assert!(left.contains_key("view.entity_revision.state"), "{left:?}");
    assert!(left.contains_key("view.page_text.tsv"), "{left:?}");
    if behind {
        // What is composed after a commit, the feed with it, stands at the first page's
        // libel (03 §6.2).
        let partition = scatter_log_postgres::ids::partition_to_db(partition);
        db.batch_execute(&format!(
            "DELETE FROM view.activity WHERE partition = {partition} AND \"offset\" >= {first};
             UPDATE ops.projection_state SET applied_offset = {first}
              WHERE projection IN ('entity', 'identity', 'activity', 'fetch_queue')
                AND partition = {partition};
             DELETE FROM view.page_text t USING view.page p
              WHERE p.tenant = t.tenant AND p.page_id = t.page_id AND p.title = 'Two moved'"
        ))
        .await
        .expect("a feed that is behind");
    }

    let mut client = direct(&database).await;
    let applied = triplespace_db::migrator()
        .apply(&mut client)
        .await
        .expect("the migration");
    assert_eq!(
        applied.applied,
        [("triplespace-db".to_string(), MIGRATION.to_string())]
    );
    common::held_only(&database, &[LIBEL], &[], "once it is applied").await;
    let queued: Vec<String> = db
        .query("SELECT relation FROM ops.erase_vacuum ORDER BY 1", &[])
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert!(
        queued.contains(&"view.entity_revision".to_string()),
        "the old rows wait for the vacuum: {queued:?}"
    );
    let read = async |anon: &mut Client, when: &str| {
        for (i, page) in ["One", "Two"].iter().enumerate() {
            let h = history(anon, &format!("Project:{page} moved")).await;
            for r in [held[i], moved[i]] {
                assert_eq!(shown(&h, r), None, "{when}, {page}, r{r}: {h:?}");
                assert_eq!(flags(&h, r), (true, true, false), "{when}, {page}, r{r}");
            }
        }
        let p = anon
            .api("action=parse&page=Project:Two_moved&prop=text")
            .await;
        assert_eq!(p["error"]["code"], "permissiondenied", "{when}: {p}");
        for (words, n) in [(LIBEL, 0), ("Clean start", 0), ("Two", 1)] {
            let f = anon
                .api(&format!(
                    "action=query&list=search&srsearch={}&srnamespace=*",
                    enc(words)
                ))
                .await;
            assert_eq!(
                f["query"]["searchinfo"]["totalhits"], n,
                "{when}, {words}: {f}"
            );
        }
        let h = history(anon, "Project:Three moved").await;
        for r in [held[2], moved[2]] {
            assert_eq!(shown(&h, r).as_deref(), Some(STANDS), "{when}, r{r}: {h:?}");
        }
    };
    if behind {
        // As a server does, once it starts.
        let composed = app.compose_behind().await.expect("the feed catches up");
        assert!(composed > 0, "the feed was behind");
    }
    read(&mut anon, "once it is applied").await;
    drain(&database).await;
    common::held_only(&database, &[LIBEL, LINK], &[], "after the worker ran").await;
    read(&mut anon, "after the worker ran").await;
    rebuilds_alike(&database).await;
    read(&mut anon, "after a rebuild").await;

    // The third page's text is one text now, and goes from the move with its record.
    let record = record_of(&mut alice, held[2]).await;
    let r = erase(&mut alice, record, ask(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    common::held_only(&database, &[STANDS], &[], "when its erasure answers").await;
}

/// 16 §5.2; 0006 A78: whom a page's text mentions is told once. The text of a revision
/// between two that mention them is erased, and a rebuild, which reads the page's texts
/// again, compares the last with the newest text that is held, not with none.
#[tokio::test(flavor = "multi_thread")]
async fn a_mention_is_told_once_across_an_erased_text() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, anon) = moderated("movemention").await;
    account(&anon.router, "Bob", "bob-secret-1234").await;
    save(&mut alice, &token, "Project:Roster", "Ask [[User:Bob]].").await;
    let between = format!("Ask [[User:Bob]]. {}", libel());
    let between = save(&mut alice, &token, "Project:Roster", &between).await;
    save(
        &mut alice,
        &token,
        "Project:Roster",
        "Ask [[User:Bob]] now.",
    )
    .await;
    app.catch_up_async().await.expect("addressing");
    let db = direct(&database).await;
    let told = async || -> i64 {
        db.query_one(
            "SELECT count(*) FROM private.inbox WHERE reason = 'mention'",
            &[],
        )
        .await
        .expect("the inboxes")
        .get(0)
    };
    assert_eq!(told().await, 1, "told of the first text that names them");

    let record = record_of(&mut alice, between).await;
    let r = erase(&mut alice, record, ask(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    drain(&database).await;
    rebuilds_alike(&database).await;
    app.catch_up_async().await.expect("addressing");
    assert_eq!(told().await, 1, "and of no other, after a rebuild");
}

/// 03 §6.1; 0013 A131: a page is moved away, leaving a redirect, and moved back over it.
/// One step deletes the redirect, in the tenant's `log`, and moves the page to its title,
/// in `pages`, both at one append time, and a partition's ID is random. A rebuild replays
/// the deletion first whichever ID is the smaller, or two pages would hold one title and
/// the rebuild would stop.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_moved_back_over_its_redirect_rebuilds_whatever_the_partitions_ids() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    // Instances are made until each order of the two IDs has been seen.
    let mut seen = std::collections::BTreeSet::new();
    for n in 0..64 {
        let (database, _app, mut alice, token, mut anon) = moderated(&format!("moveback{n}")).await;
        let ids = async |name: &str| -> u64 {
            let id: i64 = direct(&database)
                .await
                .query_one(
                    "SELECT partition FROM log.partition WHERE tenant = $1 AND name = $2",
                    &[&TENANT, &name],
                )
                .await
                .expect("the partition")
                .get(0);
            scatter_log_postgres::ids::partition_from_db(id)
        };
        if !seen.insert(ids("pages").await < ids("log").await) {
            continue;
        }
        save(&mut alice, &token, "Library Base:Home", "The page.").await;
        for (from, to) in [
            ("Library Base:Home", "Library Base:Away"),
            ("Library Base:Away", "Library Base:Home"),
        ] {
            let r = alice
                .api_post(&format!(
                    "action=move&from={}&to={}&token={}",
                    enc(from),
                    enc(to),
                    enc(&token)
                ))
                .await;
            assert_eq!(r["move"]["redirectcreated"], true, "{r}");
        }
        rebuilds_alike(&database).await;
        let h = history(&mut anon, "Library Base:Home").await;
        assert_eq!(
            h.last().expect("a revision")["slots"]["main"]["content"],
            "The page.",
            "{h:?}"
        );
        let h = history(&mut anon, "Library Base:Away").await;
        assert_eq!(
            h.last().expect("a revision")["slots"]["main"]["content"],
            "#REDIRECT [[Library Base:Home]]",
            "{h:?}"
        );
        if seen.len() == 2 {
            return;
        }
    }
    panic!("only {seen:?} of the two orders of the IDs came up");
}

/// 03 §6.1; 0013 A131, Q13: the views are emptied before the replay, so a rebuild that
/// stops leaves them short of the log. Its error says so, and what to run: here the tenant
/// is answered 421, since its registration is in the part that was not replayed, until a
/// rebuild that comes to its end makes every view again.
#[tokio::test(flavor = "multi_thread")]
async fn a_rebuild_that_stops_says_what_it_left_and_what_to_run() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, _anon) = moderated("rebuildstops").await;
    save(&mut alice, &token, "Project:Stops", "The page.").await;
    let db = direct(&database).await;
    db.batch_execute(
        "ALTER TABLE view.page ADD CONSTRAINT stops CHECK (title <> 'Stops') NOT VALID",
    )
    .await
    .expect("a view the replay cannot write");
    let rebuild = || {
        triplespace_cli::status::rebuild(triplespace_cli::status::Target {
            database: database.clone(),
        })
    };
    let e = rebuild().await.expect_err("the replay stops");
    let said = e.to_string();
    for part in [
        "the log is untouched",
        "tenant `lbwiki`: ",
        "`pages`",
        "421",
        "triplespace rebuild",
        "triplespace status",
    ] {
        assert!(said.contains(part), "`{part}` in: {said}");
    }
    let why = format!("{e:#}");
    assert!(why.contains("projection `page`"), "{why}");
    assert!(why.contains("stops"), "{why}");
    // What it says is so: a server that reads the views now knows no tenant.
    let api = "/w/api.php?action=query&meta=siteinfo&format=json";
    let r = alice.send("GET", api, None, None, &[]).await;
    assert_eq!(r.status, StatusCode::MISDIRECTED_REQUEST, "{}", r.body);
    // Every other command, and a server that starts now, says to run it too.
    let e = triplespace_cli::common::farm_at(&database)
        .await
        .expect_err("the views hold no farm");
    assert!(e.to_string().contains("triplespace rebuild"), "{e}");
    // `status`, which the error names, reads what it can.
    triplespace_cli::status::status(triplespace_cli::status::Target {
        database: database.clone(),
    })
    .await
    .expect("status reads the log");

    db.batch_execute("ALTER TABLE view.page DROP CONSTRAINT stops")
        .await
        .expect("the cause, fixed");
    rebuild().await.expect("run again, it comes to its end");
    let h = history(&mut alice, "Project:Stops").await;
    assert_eq!(h[0]["slots"]["main"]["content"], "The page.", "{h:?}");
    rebuilds_alike(&database).await;
}
