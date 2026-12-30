//! What a thread's posts link, once the text of one is hidden (0126 §2, A76; 09 §6.3): the
//! links are those of the texts a reader is shown, wherever a list reads them, and a
//! hidden text's are there again once it is shown.

use super::battery::{purge_mark, queued_since};
use super::erasure::{a_thread, drain, erase, rebuilds_alike, record_of, thread_links};
use super::moves::{moderated, text_of_revision};
use super::queues::wanted;
use super::*;

/// How many pages a reader with no account finds that link to `Project:{title}`.
async fn linking(c: &mut Client, title: &str) -> usize {
    let r = c
        .api(&format!(
            "action=query&list=backlinks&bllimit=max&bltitle=Project:{title}"
        ))
        .await;
    r["query"]["backlinks"]
        .as_array()
        .unwrap_or_else(|| panic!("{r}"))
        .len()
}

/// Rewrites a post of the thread, and gives the edit's revision.
pub(super) async fn rewrite(
    c: &mut Client,
    token: &str,
    thread: u64,
    post: u64,
    text: &str,
) -> u64 {
    let read = c.rest("GET", &format!("/thread/{thread}"), None).await;
    let base = &read.body["base"];
    let r = c
        .rest(
            "PUT",
            &format!("/thread/{thread}/post/{post}"),
            Some(json!({"text": text, "base": base, "token": token})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    r.body["revid"].as_u64().unwrap()
}

/// 0126 §2 (A76); 09 §6.3: hiding the text a post shows takes its links, and no other
/// post's, from the lists of links and from the reports, for every layer that keeps them;
/// what is written in the thread meanwhile, and an erasure in it, brings none of them
/// back; showing the text does. A text its post no longer shows had none to take, and a
/// hidden edit does not bring back those of the text before it. A rebuild makes the same.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn a_hidden_post_takes_its_links_and_brings_them_back() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, mut anon) = moderated("hiddenpost").await;
    let db = direct(&database).await;
    let (thread, [first, libel, reply], _) = a_thread(&mut alice, &token).await;
    triplespace_projections::reports::rebuild(app.pool(), TENANT)
        .await
        .unwrap();
    drain(&database).await;
    let (target, libelled) = ("4:Target".to_owned(), "4:Libelled".to_owned());
    let links = async || thread_links(&database, thread).await;
    let epoch = async || -> i64 {
        db.query_opt(
            "SELECT l0_epoch FROM ops.visibility_epoch WHERE tenant = $1",
            &[&TENANT],
        )
        .await
        .unwrap()
        .map_or(0, |r| r.get(0))
    };
    let everywhere = format!("tenant:{TENANT}");
    let wants = |list: &[String]| list.iter().any(|t| t.ends_with(":Libelled"));
    assert_eq!(links().await, [libelled.clone(), target.clone()]);
    assert_eq!(linking(&mut anon, "Libelled").await, 1);
    assert!(wants(&wanted(&mut anon).await));

    // The lists and the reports lose it in the hiding's own unit of work, and every layer
    // that keeps a list is told: no narrower tag than the tenant's is on one.
    let (since, before) = (purge_mark(&db).await, epoch().await);
    text_of_revision(&mut alice, &token, "hide", libel).await;
    assert_eq!(links().await, std::slice::from_ref(&target));
    assert_eq!(linking(&mut anon, "Libelled").await, 0);
    assert_eq!(linking(&mut anon, "Target").await, 1);
    assert!(!wants(&wanted(&mut anon).await), "before the worker");
    assert!(queued_since(&db, since).await.contains(&everywhere));
    assert!(epoch().await > before);
    drain(&database).await;
    assert!(!wants(&wanted(&mut anon).await), "after the worker");
    rebuilds_alike(&database).await;
    assert_eq!(links().await, std::slice::from_ref(&target));

    // Nothing written in the thread while it is hidden brings it back: a post, an edit,
    // which writes every link of the thread again, and an erasure, which does too.
    let r = alice
        .rest(
            "POST",
            &format!("/thread/{thread}/post"),
            Some(json!({"inReplyTo": first, "text": "And [[Project:Third]].", "token": token})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let third = r.body["revid"].as_u64().unwrap();
    rewrite(&mut alice, &token, thread, reply, "See [[Project:Second]].").await;
    let more = ["4:Second", "4:Target", "4:Third"];
    assert_eq!(links().await, more);
    let record = record_of(&mut alice, third).await;
    let body = json!({"reason": "privacy", "authority": "ticket:3", "token": token,
        "parts": ["text"]});
    let r = erase(&mut alice, record, body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(links().await, more[..2]);
    rebuilds_alike(&database).await;
    assert_eq!(links().await, more[..2]);

    let since = purge_mark(&db).await;
    text_of_revision(&mut alice, &token, "show", libel).await;
    let shown = ["4:Libelled", "4:Second", "4:Target"];
    assert_eq!(links().await, shown);
    assert_eq!(linking(&mut anon, "Libelled").await, 1);
    assert!(wants(&wanted(&mut anon).await));
    assert!(queued_since(&db, since).await.contains(&everywhere));
    drain(&database).await;
    assert!(wants(&wanted(&mut anon).await));
    rebuilds_alike(&database).await;
    assert_eq!(links().await, shown);

    // A text its post no longer shows made none of the links, so nothing else is told.
    let edit = rewrite(&mut alice, &token, thread, libel, "[[Project:Fixed]]").await;
    let fixed = ["4:Fixed", "4:Second", "4:Target"];
    assert_eq!(links().await, fixed);
    let since = purge_mark(&db).await;
    text_of_revision(&mut alice, &token, "hide", libel).await;
    assert_eq!(links().await, fixed);
    let told = queued_since(&db, since).await;
    assert!(!told.contains(&everywhere), "{told:?}");
    assert!(told.contains(&format!("page:{thread}")), "{told:?}");
    // A hidden edit leaves its post with no text, and not with the one before it.
    text_of_revision(&mut alice, &token, "show", libel).await;
    text_of_revision(&mut alice, &token, "hide", edit).await;
    assert_eq!(links().await, more[..2]);
    rebuilds_alike(&database).await;
    assert_eq!(links().await, more[..2]);
}

/// 0126 §2 (A76): the links of posts hidden before a hiding took them are gone once
/// migration `0099_hidden_posts` has run, without a rebuild and with the feed behind, and
/// their wiki's answers are purged. Which post made a link is not to be told from the
/// tables, so the links of the thread's other posts go too, and the worker writes them
/// again. A thread with no hidden post, and one whose hidden text its post no longer
/// shows, keep theirs throughout.
#[tokio::test(flavor = "multi_thread")]
async fn the_links_of_posts_hidden_before_are_repaired() {
    const MIGRATION: &str = "0099_hidden_posts";
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, mut anon) = moderated("hiddenpostbefore").await;
    let db = direct(&database).await;
    let (hidden, [_, libel, _], _) = a_thread(&mut alice, &token).await;
    let (open, _, _) = a_thread(&mut alice, &token).await;
    let (older, [_, old, _], _) = a_thread(&mut alice, &token).await;
    rewrite(&mut alice, &token, older, old, "[[Project:Fixed]]").await;
    triplespace_projections::reports::rebuild(app.pool(), TENANT)
        .await
        .unwrap();
    drain(&database).await;
    let all = async || {
        let mut out = Vec::new();
        for thread in [hidden, open, older] {
            out.push(thread_links(&database, thread).await);
        }
        out
    };
    let before = all().await;
    assert_eq!(before[0], ["4:Libelled", "4:Target"]);

    // As it was: the links stand after the hiding, and the feed is behind.
    db.batch_execute("CREATE TABLE public.was AS SELECT * FROM view.page_link")
        .await
        .unwrap();
    for revid in [libel, old] {
        text_of_revision(&mut alice, &token, "hide", revid).await;
    }
    drain(&database).await;
    db.batch_execute(&format!(
        "DELETE FROM view.page_link; INSERT INTO view.page_link SELECT * FROM public.was;
         CREATE TABLE public.was_activity AS SELECT * FROM view.activity;
         DELETE FROM view.activity;
         DELETE FROM ops.projection_work;
         DELETE FROM ops.migration WHERE name = '{MIGRATION}'"
    ))
    .await
    .unwrap();
    assert_eq!(all().await, before, "as an earlier version left them");

    let since = purge_mark(&db).await;
    let mut client = direct(&database).await;
    let applied = triplespace_db::migrator()
        .apply(&mut client)
        .await
        .expect("the migration");
    let ours = ("triplespace-db".to_string(), MIGRATION.to_string());
    assert_eq!(applied.applied, [ours]);
    let none: [String; 0] = [];
    let at_once = all().await;
    assert_eq!(at_once[0], none);
    assert_eq!(at_once[1..], before[1..]);
    let own = queued_since(&db, since).await;
    assert_eq!(own, [format!("tenant:{TENANT}")].into());
    let names = |list: Vec<String>| list.iter().any(|t| t.ends_with(":Libelled"));
    let count = async |sql: &str| -> i64 { db.query_one(sql, &[]).await.unwrap().get(0) };
    assert_eq!(
        count("SELECT count(*) FROM ops.projection_work WHERE NOT restricts").await,
        0,
        "the reports are read live until the worker is done"
    );
    drain(&database).await;
    let repaired = all().await;
    assert_eq!(repaired[0], ["4:Target"]);
    assert_eq!(repaired[1..], before[1..]);
    // Another thread, open, names the same title still.
    assert_eq!(linking(&mut anon, "Libelled").await, 1);
    assert!(names(wanted(&mut anon).await));

    db.batch_execute("INSERT INTO view.activity SELECT * FROM public.was_activity")
        .await
        .unwrap();
    drain(&database).await;
    rebuilds_alike(&database).await;
    assert_eq!(all().await, repaired, "rebuilt");
}
