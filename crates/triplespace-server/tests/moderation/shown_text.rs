//! What a page shows, once its text is hidden (0126 §2, A68, A69; 09 §6.3): nothing that
//! derives from the text is left for a reader to find, wherever it is listed, followed or
//! used, and all of it is there again once the text is shown.

use super::battery::purge_mark;
use super::erasure::{drain, erase, rebuilds_alike, record_of, second_tenant};
use super::moves::{ask, exported, history, moderated, move_page, save, shown, text_of_revision};
use super::*;

/// A word of the hidden texts that no other text has.
const LIBEL: &str = "zz9shown";

/// The page's revision that is its newest.
async fn newest(c: &mut Client, title: &str) -> u64 {
    history(c, title).await.last().unwrap()["revid"]
        .as_u64()
        .unwrap()
}

/// The titles a list of the Action API gives, in its order.
async fn titles(c: &mut Client, query: &str, list: &str) -> Vec<String> {
    let r = c.api(&format!("action=query&{query}")).await;
    r["query"][list]
        .as_array()
        .unwrap_or_else(|| panic!("{query}: {r}"))
        .iter()
        .map(|p| p["title"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// What a reader with no account is told of `title` and of what its text names: `Target`,
/// which it links to and redirects to, the category `Libels`, and a title no page has.
async fn told(c: &mut Client, title: &str, target: &str) -> Value {
    let info = c
        .api(&format!("action=query&prop=info&titles={}", enc(title)))
        .await["query"]["pages"][0]
        .clone();
    let followed = c
        .api(&format!(
            "action=query&prop=info&redirects=1&titles={}",
            enc(title)
        ))
        .await;
    let words = c
        .api(&format!(
            "action=query&list=search&srnamespace=4&srsearch={LIBEL}"
        ))
        .await;
    json!({
        "length": info["length"],
        "redirect": info["redirect"],
        "followed": followed["query"]["redirects"],
        "found by its words": words["query"]["searchinfo"]["totalhits"],
        "links here": titles(
            c,
            &format!("list=backlinks&bllimit=max&bltitle={}", enc(target)),
            "backlinks",
        )
        .await,
        "members": titles(
            c,
            "list=categorymembers&cmtitle=Category:Libels",
            "categorymembers",
        )
        .await,
        "wanted": c
            .api("action=query&list=querypage&qppage=Wantedpages&qplimit=max")
            .await["query"]["querypage"]["results"],
        "redirects": c
            .api("action=query&list=querypage&qppage=Listredirects&qplimit=max")
            .await["query"]["querypage"]["results"],
        "exported as a redirect": exported(c, title).await.contains("<redirect "),
    })
}

/// The rows the views keep of what the page's text says, one string each.
async fn derived(database: &str, title: &str) -> Vec<String> {
    let db = direct(database).await;
    db.query(
        "WITH p AS (SELECT * FROM view.page WHERE tenant = $1 AND ns = 4 AND title = $2)
         SELECT 'link ' || l.target_id FROM view.page_link l JOIN p
             ON l.tenant = p.tenant AND l.from_page = p.page_id
         UNION ALL
         SELECT 'category ' || c.category FROM view.page_category c JOIN p USING (tenant, page_id)
         UNION ALL
         SELECT 'redirect ' || r.target_title FROM view.redirect r JOIN p USING (tenant, page_id)
         UNION ALL
         SELECT 'length ' || p.len FROM p WHERE p.len IS NOT NULL
         UNION ALL
         SELECT 'is a redirect' FROM p WHERE p.is_redirect
         UNION ALL
         SELECT 'word ' || w.lexeme FROM p JOIN view.page_text t USING (tenant, page_id),
                LATERAL unnest(t.tsv) w
         ORDER BY 1",
        &[&TENANT, &title],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| r.get(0))
    .collect()
}

/// 0126 §2 (A69); 09 §6.3: the text a page shows is hidden, and with it what the views
/// draw from it: its links, its categories, where it redirects, its length and its words. So
/// no backlink, category member, report, redirect or export says what it said, from when
/// the hiding answers and once the worker has run, and a rebuild derives the same. Shown
/// again, every answer is as it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_text_takes_what_derives_from_it_and_brings_it_back() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, mut anon) = moderated("shownrows").await;
    save(&mut alice, &token, "Project:Target", "Here.").await;
    save(
        &mut alice,
        &token,
        "Project:Plain",
        "See [[Project:Source]].",
    )
    .await;
    // One page that is a redirect, whose text goes on after it; one that is not.
    let says = format!("{LIBEL} [[Project:Target]] [[Project:Wanted]] [[Category:Libels]]");
    for (title, text) in [
        (
            "Project:Source",
            format!("#REDIRECT [[Project:Target]]\n{says}"),
        ),
        ("Project:Article", says.clone()),
    ] {
        save(&mut alice, &token, title, "An ordinary first text.").await;
        save(&mut alice, &token, title, &text).await;
        let short = title.strip_prefix("Project:").unwrap();
        drain(&database).await;
        let before = told(&mut anon, title, "Project:Target").await;
        assert_eq!(before["length"], text.len(), "{before}");
        // A search finds no redirect.
        let found = u8::from(title != "Project:Source");
        assert_eq!(before["found by its words"], found, "{before}");
        let named = format!("Library Base:{short}");
        assert_eq!(before["links here"], json!([named]), "{before}");
        assert_eq!(before["members"], json!([named]), "{before}");
        assert_eq!(
            before["wanted"][0]["title"], "Library Base:Wanted",
            "{before}"
        );
        assert_eq!(
            before["exported as a redirect"],
            title == "Project:Source",
            "{before}"
        );
        let rows = derived(&database, short).await;
        assert!(rows.len() > 5, "{rows:?}");
        let held = newest(&mut anon, title).await;

        text_of_revision(&mut alice, &token, "hide", held).await;
        let gone = json!({
            "length": 0,
            "redirect": null,
            "followed": null,
            "found by its words": 0,
            "links here": [],
            "members": [],
            "wanted": [],
            "redirects": [],
            "exported as a redirect": false,
        });
        for c in [&mut anon, &mut alice] {
            assert_eq!(told(c, title, "Project:Target").await, gone, "{title}");
        }
        assert_eq!(
            derived(&database, short).await,
            [format!("word {}", short.to_lowercase())]
        );
        drain(&database).await;
        assert_eq!(told(&mut anon, title, "Project:Target").await, gone);
        rebuilds_alike(&database).await;
        assert_eq!(
            told(&mut anon, title, "Project:Target").await,
            gone,
            "after a rebuild"
        );
        // A page that links to it draws no redirect.
        let p = anon.api("action=parse&page=Project:Plain&prop=text").await;
        assert!(!p.to_string().contains("mw-redirect"), "{p}");

        // Hiding another part, or an older text, moves nothing.
        let first = history(&mut anon, title).await[0]["revid"]
            .as_u64()
            .unwrap();
        text_of_revision(&mut alice, &token, "hide", first).await;
        text_of_revision(&mut alice, &token, "show", first).await;
        assert_eq!(told(&mut anon, title, "Project:Target").await, gone);

        text_of_revision(&mut alice, &token, "show", held).await;
        assert_eq!(told(&mut anon, title, "Project:Target").await, before);
        assert_eq!(derived(&database, short).await, rows);
        drain(&database).await;
        assert_eq!(told(&mut anon, title, "Project:Target").await, before);
        rebuilds_alike(&database).await;
        assert_eq!(told(&mut anon, title, "Project:Target").await, before);
        // Out of the way of the next one's lists.
        save(&mut alice, &token, title, "Done.").await;
        drain(&database).await;
    }
}

/// 0126 §2 (A69): what follows a hidden text. A move keeps the text and does not index it
/// again; shown, it is indexed under the title the page has then; an edit after it is
/// indexed as any edit is, and to show the text it replaced changes nothing the page
/// shows. A text that is hidden, replaced and erased leaves the page as the edit left it.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_after_a_hidden_text_is_indexed_and_a_move_is_not() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, mut anon) = moderated("shownmoves").await;
    save(&mut alice, &token, "Project:Target", "Here.").await;
    let text = format!("{LIBEL} [[Project:Target]] [[Category:Libels]]");
    let held = save(&mut alice, &token, "Project:One", &text).await;
    drain(&database).await;
    text_of_revision(&mut alice, &token, "hide", held).await;
    let moved = move_page(&mut alice, &token, "Project:One", "Project:Two").await;
    assert_eq!(derived(&database, "Two").await, ["word two"]);
    drain(&database).await;
    rebuilds_alike(&database).await;
    assert_eq!(derived(&database, "Two").await, ["word two"]);

    // Shown at its own revision: the page, which shows it at the move, says it again.
    text_of_revision(&mut alice, &token, "show", held).await;
    let all = [
        "category Libels".to_string(),
        format!("length {}", text.len()),
        "link 4:Target".into(),
        format!("word {LIBEL}"),
        "word category".into(),
        "word libels".into(),
        "word project".into(),
        "word target".into(),
        "word two".into(),
    ];
    let rows: Vec<String> = derived(&database, "Two").await;
    for row in &all[..4] {
        assert!(rows.contains(row), "{row}: {rows:?}");
    }
    // Hidden at the move, which is a revision of the page too, it is hidden from the page.
    text_of_revision(&mut alice, &token, "hide", moved).await;
    assert_eq!(derived(&database, "Two").await, ["word two"]);
    assert_eq!(shown(&history(&mut anon, "Project:Two").await, moved), None);
    drain(&database).await;
    rebuilds_alike(&database).await;
    text_of_revision(&mut alice, &token, "show", moved).await;
    assert_eq!(derived(&database, "Two").await, rows);

    // The usual order of the two acts: the text is replaced, and what the page shows is
    // what the edit says, whatever is hidden or shown of the text before it.
    text_of_revision(&mut alice, &token, "hide", held).await;
    save(
        &mut alice,
        &token,
        "Project:Two",
        "Fixed [[Project:Other]].",
    )
    .await;
    let fixed = derived(&database, "Two").await;
    assert!(fixed.contains(&"link 4:Other".to_string()), "{fixed:?}");
    assert!(!fixed.contains(&"link 4:Target".to_string()), "{fixed:?}");
    for how in ["show", "hide"] {
        text_of_revision(&mut alice, &token, how, held).await;
        assert_eq!(derived(&database, "Two").await, fixed, "{how}");
    }
    let record = record_of(&mut alice, held).await;
    let r = erase(&mut alice, record, ask(&token)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(derived(&database, "Two").await, fixed);
    drain(&database).await;
    rebuilds_alike(&database).await;
}

/// 0126 §2 (A69): the text of a `File:` page is its description, which its uploads, newer
/// revisions of the page with no text of their own, go on showing.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_description_takes_its_links_from_a_file() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, mut anon) = moderated("shownfile").await;
    let blobs = std::env::temp_dir().join(format!("ts-shown-blobs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&blobs);
    app.set_blobs(scatter_blob::BlobStore::filesystem(&blobs).unwrap());
    save(&mut alice, &token, "Project:Target", "Here.").await;
    let text = format!("{LIBEL} [[Project:Target]] [[Category:Libels]]");
    let held = save(&mut alice, &token, "File:Shown.png", &text).await;
    let r = marker::upload(
        &mut alice,
        &token,
        "Shown.png",
        "a version",
        "",
        &marker::png(93),
    )
    .await;
    assert_eq!(r["upload"]["result"], "Success", "{r}");
    drain(&database).await;
    let links = "list=backlinks&bllimit=max&bltitle=Project:Target";
    let members = "list=categorymembers&cmtitle=Category:Libels";
    for (how, n) in [("hide", 0), ("show", 1), ("hide", 0)] {
        text_of_revision(&mut alice, &token, how, held).await;
        for _ in 0..2 {
            let l = titles(&mut anon, links, "backlinks").await;
            let m = titles(&mut anon, members, "categorymembers").await;
            assert_eq!((l.len(), m.len()), (n, n), "{how}: {l:?} {m:?}");
            drain(&database).await;
            rebuilds_alike(&database).await;
        }
    }
    let _ = std::fs::remove_dir_all(&blobs);
}

/// 0126 §2 (A68); 0095 §2: an Interface page whose text is hidden overrides no message:
/// `meta=siteinfo` and `meta=allmessages` give the message the build ships, `{{int:}}`
/// reads it in a stored page and in a text given, and a mail says it. Shown, it
/// overrides again; moved while it is hidden, it overrides neither message; and an edit
/// after it does. The answers that held it were kept by a proxy under the tenant's tag,
/// which the hiding queues, for every wiki of the farm where the primary one's page is
/// hidden.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn a_hidden_interface_message_is_used_by_nobody() {
    use triplespace_notify::mail::Texts as _;
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, mut anon) = moderated("shownmessage").await;
    let db = direct(&database).await;
    let held = save(&mut alice, &token, "Interface:Ts-new", LIBEL).await;
    save(
        &mut alice,
        &token,
        "Project:Reader",
        "It says {{int:ts-new}}.",
    )
    .await;
    drain(&database).await;
    let used = async |c: &mut Client, key: &str| -> [bool; 5] {
        let si = c.api("action=query&meta=siteinfo&siprop=triplespace").await;
        let all = c
            .api(&format!("action=query&meta=allmessages&ammessages={key}"))
            .await;
        let page = c.api("action=parse&page=Project:Reader&prop=text").await;
        let given = c
            .api(&format!(
                "action=parse&contentmodel=wikitext&prop=text&text=%7B%7Bint:{key}%7D%7D"
            ))
            .await;
        for r in [&si, &all, &page, &given] {
            assert!(r.get("error").is_none(), "{r}");
        }
        let mail = triplespace_api_action::interface::Texts::load(&db, TENANT, "en", "en")
            .await
            .unwrap()
            .get(key);
        [
            si.to_string().contains(LIBEL),
            all.to_string().contains(LIBEL),
            page.to_string().contains(LIBEL),
            given.to_string().contains(LIBEL),
            mail.contains(LIBEL),
        ]
    };
    // The messages of the instance's primary wiki are every wiki's (0095 §2).
    let mut berta = Client {
        router: second_tenant(&database, "shownmessage").await.router,
        cookie: None,
    };
    let other = async |c: &mut Client| {
        c.api("action=query&meta=siteinfo&siprop=triplespace")
            .await
            .to_string()
            .contains(LIBEL)
    };
    assert!(other(&mut berta).await, "the primary wiki's message");
    let wikis = ["tenant:beta".to_string(), format!("tenant:{TENANT}")];
    // Whether a client may use the answer again without asking, which no purge reaches.
    let unasked = async |c: &mut Client| -> [bool; 2] {
        let mut out = [false; 2];
        for (i, meta) in ["siteinfo&siprop=triplespace", "allmessages"]
            .into_iter()
            .enumerate()
        {
            let uri = format!("/w/api.php?action=query&meta={meta}&format=json");
            let r = c.send("GET", &uri, None, None, &[]).await;
            let kept = r.headers["cache-control"].to_str().unwrap();
            assert!(kept.starts_with("public, max-age="), "{kept}");
            out[i] = !kept.contains("max-age=0,");
        }
        out
    };
    let epoch = async || -> i64 {
        db.query_opt(
            "SELECT l0_epoch FROM ops.visibility_epoch WHERE tenant = 'beta'",
            &[],
        )
        .await
        .unwrap()
        .map_or(0, |r| r.get(0))
    };
    let queued = async |since: i64| -> Vec<String> {
        db.query(
            "SELECT DISTINCT tag FROM ops.purge WHERE id > $1 AND tag LIKE 'tenant:%' ORDER BY 1",
            &[&since],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect()
    };
    assert_eq!(used(&mut anon, "ts-new").await, [true; 5]);
    for _ in 0..2 {
        assert_eq!(
            unasked(&mut anon).await,
            [false; 2],
            "a message is asked for"
        );
        assert_eq!(
            unasked(&mut berta).await,
            [false; 2],
            "at the other wiki too"
        );
        let (since, kept) = (super::battery::purge_mark(&db).await, epoch().await);
        text_of_revision(&mut alice, &token, "hide", held).await;
        assert!(epoch().await > kept, "what the other wiki's L1 holds");
        assert_eq!(unasked(&mut anon).await, [true; 2], "no page's text");
        assert_eq!(used(&mut anon, "ts-new").await, [false; 5], "hidden");
        assert_eq!(used(&mut alice, "ts-new").await, [false; 5], "whoever asks");
        assert!(!other(&mut berta).await, "at the other wiki");
        assert_eq!(queued(since).await, wikis, "hidden");
        drain(&database).await;
        rebuilds_alike(&database).await;
        assert_eq!(used(&mut anon, "ts-new").await, [false; 5], "rebuilt");
        let since = super::battery::purge_mark(&db).await;
        text_of_revision(&mut alice, &token, "show", held).await;
        assert_eq!(used(&mut anon, "ts-new").await, [true; 5], "shown");
        assert_eq!(queued(since).await, wikis, "shown");
    }
    text_of_revision(&mut alice, &token, "hide", held).await;
    move_page(&mut alice, &token, "Interface:Ts-new", "Interface:Ts-login").await;
    for key in ["ts-new", "ts-login"] {
        assert!(!used(&mut anon, key).await.contains(&true), "{key}, moved");
    }
    save(&mut alice, &token, "Interface:Ts-login", "Mine").await;
    let all = anon
        .api("action=query&meta=allmessages&ammessages=ts-login")
        .await;
    assert_eq!(all["query"]["allmessages"][0]["content"], "Mine", "{all}");
}

/// 0126 §2 (A68, A69); 09 §6.3: a template whose text is hidden transcludes as a missing
/// page, and a redirect whose text is hidden leads nowhere: a transclusion through it, a
/// parse that follows it and the mark of a link to it. The pages that held them carry no
/// tag of the template's, so the tenant's is queued.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_template_and_a_hidden_redirect_are_not_followed() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, mut anon) = moderated("showntemplate").await;
    let db = direct(&database).await;
    let held = save(&mut alice, &token, "Template:Told", LIBEL).await;
    let redirect = save(
        &mut alice,
        &token,
        "Project:Way",
        "#REDIRECT [[Project:Goal]]",
    )
    .await;
    save(&mut alice, &token, "Project:Goal", "Goal reached.").await;
    save(
        &mut alice,
        &token,
        "Project:Reader",
        "{{Told}} and [[Project:Way]].",
    )
    .await;
    let text = async |c: &mut Client, query: &str| {
        c.api(&format!("action=parse&prop=text&{query}"))
            .await
            .to_string()
    };
    let p = text(&mut anon, "page=Project:Reader").await;
    assert!(p.contains(LIBEL) && p.contains("mw-redirect"), "{p}");
    let p = text(&mut anon, "page=Project:Way&redirects=1").await;
    assert!(p.contains("Goal reached"), "{p}");
    for hidden in [held, redirect] {
        let since = super::battery::purge_mark(&db).await;
        text_of_revision(&mut alice, &token, "hide", hidden).await;
        let tags = super::battery::queued_since(&db, since).await;
        assert!(tags.contains(&format!("tenant:{TENANT}")), "{tags:?}");
    }
    let p = text(&mut anon, "page=Project:Reader").await;
    assert!(!p.contains(LIBEL) && !p.contains("mw-redirect"), "{p}");
    let p = text(&mut anon, "page=Project:Way&redirects=1").await;
    assert!(!p.contains("Goal"), "{p}");
    drain(&database).await;
    rebuilds_alike(&database).await;
    for r in [held, redirect] {
        text_of_revision(&mut alice, &token, "show", r).await;
    }
    let p = text(&mut anon, "page=Project:Reader").await;
    assert!(p.contains(LIBEL) && p.contains("mw-redirect"), "{p}");
}

/// The tables whose rows a page's text makes, and what the page's own row says of it.
const DERIVED: [&str; 5] = [
    "page_link",
    "page_category",
    "redirect",
    "page_text",
    "page",
];

/// The wikis' own tags queued since `mark`, in order.
async fn wikis_told(db: &tokio_postgres::Client, mark: i64) -> Vec<String> {
    db.query(
        "SELECT DISTINCT tag FROM ops.purge WHERE id > $1 AND tag LIKE 'tenant:%' ORDER BY 1",
        &[&mark],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| r.get(0))
    .collect()
}

/// The L0 epoch of the other wiki, `beta`.
async fn epoch_of_beta(db: &tokio_postgres::Client) -> i64 {
    db.query_opt(
        "SELECT l0_epoch FROM ops.visibility_epoch WHERE tenant = 'beta'",
        &[],
    )
    .await
    .unwrap()
    .map_or(0, |r| r.get(0))
}

/// 0126 §2 (A76); 03 §9.6: a message of the instance's primary wiki is every wiki's, so
/// what takes the page of one away, or gives it back, is told to every wiki, as hiding its
/// text is (A68): a deletion, a restriction of the page or of the namespace and the end of
/// each, a suppression of a text it had, and an erasure of one or of the page. Each queues
/// every wiki's own tag and moves the L0 epoch the other wikis' L1 keeps posts under. The
/// deletion of a page that is no message is told to no wiki, and that of a message of a
/// wiki that is not the primary one to its own alone.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn a_message_taken_away_is_taken_from_every_wiki() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, _) = moderated("messagegone").await;
    grant(&app, "Alice", "board").await;
    let db = direct(&database).await;
    let held = save(&mut alice, &token, "Interface:Ts-new", LIBEL).await;
    save(&mut alice, &token, "Project:Plain", "Plain.").await;
    let mut berta = second_tenant(&database, "messagegone").await;
    let bertas = berta.csrf().await;
    save(&mut berta, &bertas, "Interface:Ts-login", "Berta's.").await;
    drain(&database).await;
    let theirs = async |c: &mut Client| -> bool {
        c.api("action=query&meta=siteinfo&siprop=triplespace")
            .await
            .to_string()
            .contains(LIBEL)
    };
    assert!(theirs(&mut berta).await, "the primary wiki's message");
    let both = ["tenant:beta".to_owned(), format!("tenant:{TENANT}")];
    let told = async |since: i64| wikis_told(&db, since).await;
    let epoch = async || epoch_of_beta(&db).await;
    let act = async |c: &mut Client, form: String| {
        let r = c.api_post(&form).await;
        assert!(r.get("error").is_none(), "{form}: {r}");
    };
    let t = enc(&token);
    let message = "title=Interface:Ts-new";

    for (what, form, says) in [
        (
            "deleted",
            format!("action=delete&{message}&token={t}"),
            false,
        ),
        ("back", format!("action=undelete&{message}&token={t}"), true),
        (
            "restricted",
            format!("action=protect&{message}&protections=read%3Dboard&token={t}"),
            false,
        ),
        (
            "open again",
            format!("action=protect&{message}&protections=read%3Dall&token={t}"),
            true,
        ),
    ] {
        let (since, kept) = (purge_mark(&db).await, epoch().await);
        act(&mut alice, form).await;
        assert_eq!(theirs(&mut berta).await, says, "{what}");
        assert_eq!(told(since).await, both, "{what}");
        assert!(
            epoch().await > kept,
            "{what}: what the other wiki's L1 holds"
        );
    }
    for (what, method, body, says) in [
        (
            "the namespace restricted",
            "PUT",
            json!({"restrictions": {"read": {"group": "board"}}, "token": token}),
            false,
        ),
        (
            "the namespace open again",
            "DELETE",
            json!({"token": token}),
            true,
        ),
    ] {
        let (since, kept) = (purge_mark(&db).await, epoch().await);
        let r = alice.rest(method, "/acl/namespace/8", Some(body)).await;
        assert_eq!(r.status, StatusCode::OK, "{what}: {}", r.body);
        assert_eq!(theirs(&mut berta).await, says, "{what}");
        assert_eq!(told(since).await, both, "{what}");
        assert!(epoch().await > kept, "{what}");
    }
    // An edit takes the libel from the message. An answer from before it can say it still:
    // an ordinary hiding of the older text leaves that, and one for privacy does not.
    let none: [String; 0] = [];
    save(&mut alice, &token, "Interface:Ts-new", "Kind.").await;
    let since = purge_mark(&db).await;
    text_of_revision(&mut alice, &token, "hide", held).await;
    assert_eq!(told(since).await, none, "an older text hidden");
    let (since, kept) = (purge_mark(&db).await, epoch().await);
    act(
        &mut alice,
        format!(
            "action=revisiondelete&type=revision&ids={held}&hide=content&suppress=yes&token={t}"
        ),
    )
    .await;
    assert_eq!(told(since).await, both, "an older text suppressed");
    assert!(epoch().await > kept, "an older text suppressed");
    // Its erasure takes it from the log, and then the page goes with all it holds.
    let mut body = ask(&token);
    body["parts"] = json!(["text"]);
    let (since, kept) = (purge_mark(&db).await, epoch().await);
    let record = record_of(&mut alice, held).await;
    let r = erase(&mut alice, record, body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(told(since).await, both, "an older text erased");
    assert!(epoch().await > kept, "an older text erased");
    let page: i64 = db
        .query_one(
            "SELECT page_id FROM view.page WHERE tenant = $1 AND title = 'Ts-new'",
            &[&TENANT],
        )
        .await
        .unwrap()
        .get(0);
    let (since, kept) = (purge_mark(&db).await, epoch().await);
    let r = alice
        .rest("POST", &format!("/page/{page}/erase"), Some(ask(&token)))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(told(since).await, both, "the page erased");
    assert!(epoch().await > kept, "the page erased");

    let (since, kept) = (purge_mark(&db).await, epoch().await);
    act(
        &mut alice,
        format!("action=delete&title=Project:Plain&token={t}"),
    )
    .await;
    assert_eq!(told(since).await, none, "a page that is no message");
    assert_eq!(epoch().await, kept);
    let form = format!(
        "action=delete&title=Interface:Ts-login&token={}",
        enc(&bertas)
    );
    act(&mut berta, form).await;
    assert_eq!(told(since).await, both[..1], "a message of its own alone");
}

/// 0126 §2 (A69): the rows of the pages whose text was hidden before the hiding took them
/// are repaired by migration `0096_hidden_text`, without a rebuild and with the feed
/// behind: those of a page whose newest revision is hidden, of one moved after it and of
/// a redirect, and not those of a page whose older revision is. Their wiki's answers are
/// purged, and as one is an interface message, the wikis' that read it.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn the_rows_of_texts_hidden_before_are_repaired() {
    const MIGRATION: &str = "0096_hidden_text";
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, mut anon) = moderated("shownbefore").await;
    let mut berta = second_tenant(&database, "shownbefore").await;
    let db = direct(&database).await;
    save(&mut alice, &token, "Project:Target", "Here.").await;
    let text = format!("{LIBEL} [[Project:Target]] [[Category:Libels]]");
    let mut held = Vec::new();
    for (title, text) in [
        ("Project:Latest", text.clone()),
        ("Project:Kept", text.clone()),
        (
            "Project:Way",
            format!("#REDIRECT [[Project:Target]]\n{text}"),
        ),
        ("Project:Older", text.clone()),
        ("Interface:Ts-new", LIBEL.to_string()),
    ] {
        held.push(save(&mut alice, &token, title, &text).await);
    }
    move_page(&mut alice, &token, "Project:Kept", "Project:Moved").await;
    save(
        &mut alice,
        &token,
        "Project:Older",
        &format!("{text} Fixed."),
    )
    .await;
    save(&mut alice, &token, "Project:Open", &text).await;
    triplespace_projections::reports::rebuild(app.pool(), TENANT)
        .await
        .expect("the reports");
    drain(&database).await;
    let pages = ["Latest", "Moved", "Way", "Older", "Open"];
    let all = async || {
        let mut out = Vec::new();
        for page in pages {
            out.push(derived(&database, page).await);
        }
        out
    };

    // As it was: every row stands after the hiding, and the feed is behind.
    for table in DERIVED {
        db.batch_execute(&format!(
            "CREATE TABLE public.was_{table} AS SELECT * FROM view.{table}"
        ))
        .await
        .unwrap();
    }
    let before = all().await;
    for revid in &held {
        text_of_revision(&mut alice, &token, "hide", *revid).await;
    }
    drain(&database).await;
    let after = all().await;
    assert_eq!(after[0], ["word latest"]);
    assert_eq!(after[1], ["word moved"]);
    assert_eq!(after[2], ["word way"]);
    assert_eq!(after[3..], before[3..]);
    for table in ["page_link", "page_category", "redirect", "page_text"] {
        db.batch_execute(&format!(
            "DELETE FROM view.{table}; INSERT INTO view.{table} SELECT * FROM public.was_{table}"
        ))
        .await
        .unwrap();
    }
    db.batch_execute(&format!(
        "UPDATE view.page p SET len = w.len, is_redirect = w.is_redirect
           FROM public.was_page w WHERE w.tenant = p.tenant AND w.page_id = p.page_id;
         CREATE TABLE public.was_activity AS SELECT * FROM view.activity;
         DELETE FROM view.activity;
         DELETE FROM ops.projection_work;
         DELETE FROM ops.migration WHERE name = '{MIGRATION}'"
    ))
    .await
    .unwrap();
    assert_eq!(all().await, before, "as an earlier version left them");

    let since = super::battery::purge_mark(&db).await;
    let mut client = direct(&database).await;
    let applied = triplespace_db::migrator()
        .apply(&mut client)
        .await
        .expect("the migration");
    assert_eq!(
        applied.applied,
        [("triplespace-db".to_string(), MIGRATION.to_string())]
    );
    assert_eq!(all().await, after, "repaired");
    let count = async |sql: &str| -> i64 { db.query_one(sql, &[]).await.unwrap().get(0) };
    assert_eq!(
        count("SELECT count(*) FROM ops.projection_work WHERE key = 'tenant'").await,
        1,
        "the reports are built again"
    );
    let own = super::battery::queued_since(&db, since).await;
    assert!(own.contains(&format!("tenant:{TENANT}")), "{own:?}");
    assert_eq!(
        own.iter().filter(|t| t.starts_with("page:")).count(),
        4,
        "{own:?}"
    );
    assert_eq!(
        count("SELECT count(*) FROM ops.purge WHERE tenant = 'beta' AND tag = 'tenant:beta'").await,
        2,
        "from the hiding and from the migration, for the other wiki"
    );

    db.batch_execute("INSERT INTO view.activity SELECT * FROM public.was_activity")
        .await
        .unwrap();
    drain(&database).await;
    rebuilds_alike(&database).await;
    assert_eq!(all().await, after, "rebuilt");
    let si = "action=query&meta=siteinfo&siprop=triplespace";
    for c in [&mut anon, &mut berta] {
        let r = c.api(si).await;
        assert!(!r.to_string().contains(LIBEL), "{r}");
    }
}

/// 0126 §2 (A80); 03 §9.6: a page that was a message of the primary wiki and has been moved
/// out of the namespace is told of as one: what the other wikis keep from before the move
/// says it. So for an erasure of a text it had and of the page, a suppression of a text,
/// and a deletion; and for a move that the change lists have not reached. A page that was
/// never one is told to no wiki.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_moved_away_is_taken_from_every_wiki_too() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, _) = moderated("messagemoved").await;
    let db = direct(&database).await;
    let mut held = Vec::new();
    for (from, to) in [
        ("Interface:Ts-one", "Project:One"),
        ("Interface:Ts-two", "Project:Two"),
        ("Interface:Ts-three", "Project:Three"),
        ("Interface:Ts-four", "Project:Four"),
        ("Interface:Ts-five", "Project:Five"),
        ("Project:Never", "Project:Plain"),
    ] {
        let revid = save(&mut alice, &token, from, LIBEL).await;
        // Through a third title, which says nothing of the first.
        move_page(&mut alice, &token, from, "Project:Between").await;
        move_page(&mut alice, &token, "Project:Between", to).await;
        save(&mut alice, &token, to, "Kind.").await;
        held.push((revid, record_of(&mut alice, revid).await));
    }
    second_tenant(&database, "messagemoved").await;
    drain(&database).await;
    let pages: Vec<i64> = db
        .query(
            "SELECT page_id FROM view.page WHERE tenant = $1 AND title = ANY($2) ORDER BY page_id",
            &[
                &TENANT,
                &vec!["One", "Two", "Three", "Four", "Five", "Plain"],
            ],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    let t = enc(&token);
    let both = ["tenant:beta".to_owned(), format!("tenant:{TENANT}")];
    let mut told = Vec::new();
    let text = |revid: u64| {
        format!(
            "action=revisiondelete&type=revision&ids={revid}&hide=content&suppress=yes&token={t}"
        )
    };
    let delete = |title: &str| format!("action=delete&title=Project:{title}&token={t}");
    let mut parts = ask(&token);
    parts["parts"] = json!(["text"]);
    let erase_of = |(partition, offset): (u64, u64)| format!("/record/{partition}/{offset}/erase");
    for (what, page, act) in [
        ("a text suppressed", 1, Ok(text(held[1].0))),
        ("the page deleted", 2, Ok(delete("Three"))),
        (
            "a text erased",
            0,
            Err((erase_of(held[0].1), parts.clone())),
        ),
        (
            "the page erased",
            3,
            Err((format!("/page/{}/erase", pages[3]), ask(&token))),
        ),
        // The change lists are behind: they hold the text's record and none of the moves.
        ("behind", 4, Err((erase_of(held[4].1), parts.clone()))),
        ("no message", 5, Err((erase_of(held[5].1), parts.clone()))),
        ("no message deleted", 5, Ok(delete("Plain"))),
    ] {
        if what == "behind" {
            db.execute(
                "DELETE FROM view.activity
                 WHERE tenant = $1 AND target_id = $2 AND log_type = 'move'",
                &[&TENANT, &pages[page].to_string()],
            )
            .await
            .unwrap();
        }
        let (since, kept) = (purge_mark(&db).await, epoch_of_beta(&db).await);
        match act {
            Ok(form) => {
                let r = alice.api_post(&form).await;
                assert!(r.get("error").is_none(), "{what}: {r}");
            }
            Err((path, body)) => {
                let r = alice.rest("POST", &path, Some(body)).await;
                assert_eq!(r.status, StatusCode::OK, "{what}: {}", r.body);
            }
        }
        told.push((
            what,
            wikis_told(&db, since).await == both,
            epoch_of_beta(&db).await > kept,
        ));
    }
    let as_told: Vec<_> = told
        .iter()
        .map(|(what, ..)| (*what, !what.starts_with("no"), !what.starts_with("no")))
        .collect();
    assert_eq!(told, as_told);
}
