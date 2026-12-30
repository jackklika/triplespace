//! An erasure, a restriction and a move that meet on one page or entity wait for each other
//! in one order (03 §9.10; 0126 A74), so that each is answered and none is told of a
//! deadlock: the partitions they write, then the row of the tenant's epochs, then the rows
//! of the views. Each case stops the first of the two at a row that another connection
//! holds, sends the second, and lets both go once both wait.

use super::erasure::{
    drain, erase, mirror_dump, mirror_sync, rebuilds_alike, record_of, second_tenant,
};
use super::moves::{moderated, save, text_of_revision};
use super::*;

/// Another client of the same person.
fn again(c: &Client) -> Client {
    Client {
        router: c.router.clone(),
        cookie: c.cookie.clone(),
    }
}

/// Waits until `n` connections to the database wait for a lock.
async fn waiting(db: &tokio_postgres::Client, n: i64) {
    for _ in 0..200 {
        let now: i64 = db
            .query_one(
                "SELECT count(*) FROM pg_stat_activity
                  WHERE datname = current_database() AND wait_event_type = 'Lock'",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        if now == n {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{n} connections wait for a lock");
}

/// Runs `first` until it waits for what `lock` locks, then `second` until it waits too, and
/// then lets go. Each asserts what it is answered.
async fn crossed(
    database: &str,
    lock: String,
    first: impl Future<Output = ()> + Send + 'static,
    second: impl Future<Output = ()> + Send + 'static,
) {
    let watch = direct(database).await;
    let mut holder = direct(database).await;
    let held = holder.transaction().await.unwrap();
    held.batch_execute(&lock).await.unwrap();
    let first = tokio::spawn(first);
    waiting(&watch, 1).await;
    let second = tokio::spawn(second);
    waiting(&watch, 2).await;
    held.commit().await.unwrap();
    first.await.unwrap();
    second.await.unwrap();
}

/// The lock of a record's row in the change lists.
fn activity(record: (u64, u64)) -> String {
    let partition = scatter_log_postgres::ids::partition_to_db(record.0);
    format!(
        "SELECT 1 FROM view.activity WHERE tenant = '{TENANT}' AND partition = {partition} AND \"offset\" = {} FOR UPDATE",
        record.1
    )
}

/// Erases the text of `record`, and is answered that it did.
async fn erased(mut c: Client, record: (u64, u64), token: String) {
    let body =
        json!({"parts": ["text"], "reason": "privacy", "authority": "ticket:1", "token": token});
    let r = erase(&mut c, record, body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
}

/// An instance with a page of five revisions: its database, Alice, who may erase, her token
/// and the revisions, oldest first, each with its record.
async fn a_page(name: &str) -> (String, Client, String, Vec<(u64, (u64, u64))>) {
    let (database, _app, mut alice, token, _) = moderated(name).await;
    let mut old = Vec::new();
    for text in ["One.", "Two.", "Three.", "Four.", "Five."] {
        let revid = save(&mut alice, &token, "Project:Crossed", text).await;
        old.push((revid, record_of(&mut alice, revid).await));
    }
    (database, alice, token, old)
}

/// The page ID of `title`.
async fn page_id(c: &mut Client, title: &str) -> u64 {
    let r = c
        .api(&format!("action=query&prop=info&titles={}", enc(title)))
        .await;
    r["query"]["pages"][0]["pageid"]
        .as_u64()
        .unwrap_or_else(|| panic!("{r}"))
}

/// 03 §9.10; 0126 A74: an erasure of one revision of a page and a hiding of another are
/// both answered, whichever came first. Each writes its own record's row and then the
/// page's.
#[tokio::test(flavor = "multi_thread")]
async fn an_erasure_and_a_hiding_on_one_page_are_both_answered() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, alice, token, old) = a_page("waitshide").await;
    let hide = |revid: u64| {
        let (mut c, token) = (again(&alice), token.clone());
        async move { text_of_revision(&mut c, &token, "hide", revid).await }
    };
    let erasing = erased(again(&alice), old[0].1, token.clone());
    crossed(&database, activity(old[1].1), hide(old[1].0), erasing).await;
    let erasing = erased(again(&alice), old[2].1, token.clone());
    crossed(&database, activity(old[2].1), erasing, hide(old[3].0)).await;
    drain(&database).await;
    rebuilds_alike(&database).await;
}

/// 03 §9.10; 0126 A74: a set that takes a page in writes the page's row with its members,
/// before any other step of its record, and it and an erasure on the page are both answered.
#[tokio::test(flavor = "multi_thread")]
async fn an_erasure_and_a_set_that_takes_the_page_in_are_both_answered() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, mut alice, token, old) = a_page("waitsset").await;
    let page = page_id(&mut alice, "Project:Crossed").await;
    let erasing = erased(again(&alice), old[0].1, token.clone());
    let set = async move {
        let body = json!({
            "name": "Papers", "restrictions": {"read": {"group": "suppress"}},
            "members": [{"kind": "page", "id": page}], "reason": "Papers", "token": token,
        });
        let r = alice.rest("POST", "/acl/set", Some(body)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    };
    crossed(&database, activity(old[0].1), erasing, set).await;
}

/// 10 §2.5; 03 §9.10; 0126 A74: a move over a redirect restricts the redirect and then
/// writes the page, whose partition an erasure of another page's text has: both are
/// answered.
#[tokio::test(flavor = "multi_thread")]
async fn an_erasure_and_a_move_over_a_redirect_are_both_answered() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, mut alice, token, old) = a_page("waitsmove").await;
    save(&mut alice, &token, "Project:Moved", "Moved.").await;
    let goes =
        |from: &str, to: &str| format!("action=move&from={from}&to={to}&token={}", enc(&token));
    let r = alice
        .api_post(&goes("Project:Moved", "Project:There"))
        .await;
    assert_eq!(r["move"]["redirectcreated"], true, "{r}");
    let redirect = page_id(&mut alice, "Project:Moved").await;
    let (mut c, back) = (again(&alice), goes("Project:There", "Project:Moved"));
    crossed(
        &database,
        format!(
            "SELECT 1 FROM view.page WHERE tenant = '{TENANT}' AND page_id = {redirect} FOR UPDATE"
        ),
        async move {
            let r = c.api_post(&back).await;
            assert_eq!(r["move"]["moveoverredirect"], true, "{r}");
        },
        erased(again(&alice), old[0].1, token.clone()),
    )
    .await;
}

/// 01 §5.4; 03 §9.6, §9.10; 0126 A74, A76: a restriction of a message of the primary wiki
/// moves that wiki's epoch and then every other's, and a takedown in a mirror, which every
/// wiki serves, moves them in the same order before it writes a row: both are answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_takedown_and_a_restriction_of_a_message_are_both_answered() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice) =
        instance_mirroring("waitsmirror", None, vec!["internetdomains".into()]).await;
    let dump = mirror_dump("Defamatory label", 71);
    mirror_sync(&database, "20261001", dump, true).await;
    app.work_until_idle(100_000).await.unwrap();
    let token = alice.csrf().await;
    save(&mut alice, &token, "Interface:Ts-new", "New here.").await;
    second_tenant(&database, "waitsmirror").await;
    drain(&database).await;
    let message = page_id(&mut alice, "Interface:Ts-new").await;
    let mut c = again(&alice);
    let form = format!("action=delete&title=Interface:Ts-new&token={}", enc(&token));
    crossed(
        &database,
        format!(
            "SELECT 1 FROM view.page WHERE tenant = '{TENANT}' AND page_id = {message} FOR UPDATE"
        ),
        async move {
            let r = c.api_post(&form).await;
            assert!(r.get("error").is_none(), "{r}");
        },
        async move {
            let body = json!({"reason": "legal", "authority": "notice:7", "token": token});
            let r = alice
                .rest("POST", "/entity/XDQ21/mirror/erase", Some(body))
                .await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        },
    )
    .await;
}
