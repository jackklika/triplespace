//! What an erasure leaves in `view.activity` is what a rebuild makes of the log (01 §5.3;
//! 03 §9.10; 0126 §2, A70, A77): the marks other records set on an erased row stay while
//! those records say so, and the next revision's difference in size is counted from the
//! last text that is left.

use super::erasure::{erase, rebuilds_alike, record_of};
use super::moves::{ask, moderated, save};
use super::*;

/// A page of Alice's that Bob wrote over with `text`, and that `Alice` rolled back as a bot;
/// Bob's revision and the rollback's.
async fn rolled_back(
    alice: &mut Client,
    token: &str,
    bob: &mut Client,
    bobs: &str,
    title: &str,
    text: &str,
) -> (u64, u64) {
    save(alice, token, title, "One.").await;
    let undone = save(bob, bobs, title, text).await;
    let t = alice.api("action=query&meta=tokens&type=rollback").await;
    let rollback = t["query"]["tokens"]["rollbacktoken"].as_str().unwrap();
    let r = alice
        .api_post(&format!(
            "action=rollback&title={}&user=Bob&markbot=1&token={}",
            enc(title),
            enc(rollback)
        ))
        .await;
    let by = r["rollback"]["revid"]
        .as_u64()
        .unwrap_or_else(|| panic!("{r}"));
    (undone, by)
}

/// The recent changes as anyone reads them, by revision.
async fn changes(c: &mut Client) -> std::collections::BTreeMap<u64, Value> {
    let r = c
        .api("action=query&list=recentchanges&rcprop=ids|sizes|tags|flags&rclimit=100")
        .await;
    r["query"]["recentchanges"]
        .as_array()
        .unwrap_or_else(|| panic!("{r}"))
        .iter()
        .filter_map(|row| Some((row["revid"].as_u64()?, row.clone())))
        .collect()
}

/// Whether a row says its edit was reverted, and that it is a bot's.
fn marks(row: &Value) -> (bool, bool) {
    (
        row["tags"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t == "mw-reverted")),
        row["bot"] == json!(true),
    )
}

/// 0126 §2 (A77); 0117 §1; 01 §5.3: the erasure of an edit that was rolled back leaves it
/// marked as reverted, and as a bot's where the rollback marked it so, since the rollback
/// says it and not the edit. The revision after it no longer counts its difference from
/// the erased text, whose length that told, and neither does one after an edit nobody
/// rolled back. Where what is erased is who made the rollback, which is where it says what
/// it undid, the mark goes with it. A rebuild derives the same each time.
#[tokio::test(flavor = "multi_thread")]
async fn an_erased_edit_keeps_its_marks_and_not_its_length() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, mut anon) = moderated("activityrows").await;
    grant(&app, "Alice", "bot").await;
    let mut bob = account(&alice.router, "Bob", "bob-secret-1234").await;
    let bobs = bob.csrf().await;
    let long = "A text whose length nobody is to learn.";
    let (undone, by) =
        rolled_back(&mut alice, &token, &mut bob, &bobs, "Project:Undone", long).await;
    let (told, teller) = rolled_back(
        &mut alice,
        &token,
        &mut bob,
        &bobs,
        "Project:Untold",
        "Two two.",
    )
    .await;
    save(&mut alice, &token, "Project:Fixed", "One.").await;
    let middle = save(&mut bob, &bobs, "Project:Fixed", long).await;
    let after = save(&mut alice, &token, "Project:Fixed", "Three.").await;
    let seen = changes(&mut anon).await;
    for r in [undone, told] {
        assert_eq!(marks(&seen[&r]), (true, true), "{seen:?}");
    }
    assert_eq!(seen[&by]["oldlen"], long.len(), "{seen:?}");
    assert_eq!(seen[&after]["oldlen"], long.len(), "{seen:?}");
    rebuilds_alike(&database).await;

    for r in [undone, middle] {
        let record = record_of(&mut alice, r).await;
        let r = erase(&mut alice, record, ask(&token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    }
    let seen = changes(&mut anon).await;
    assert_eq!(marks(&seen[&undone]), (true, true), "{seen:?}");
    assert_eq!(marks(&seen[&middle]), (false, false), "{seen:?}");
    assert_eq!(seen[&by]["oldlen"], 4, "{seen:?}");
    assert_eq!(seen[&after]["oldlen"], 4, "{seen:?}");
    rebuilds_alike(&database).await;

    let record = record_of(&mut alice, teller).await;
    let mut body = ask(&token);
    body["parts"] = json!(["attestation"]);
    let r = erase(&mut alice, record, body).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let seen = changes(&mut anon).await;
    assert_eq!(marks(&seen[&told]), (false, false), "{seen:?}");
    assert_eq!(marks(&seen[&undone]), (true, true), "{seen:?}");
    rebuilds_alike(&database).await;
}

/// 0126 §2 (A77); 01 §5.3: an imported page erased whole keeps nothing of the times its
/// revisions had on their source, which their records no longer say: its rows are at the
/// time of the import, as a rebuild puts them.
#[tokio::test(flavor = "multi_thread")]
async fn an_erased_page_keeps_no_time_of_its_source() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, _app, mut alice, token, _anon) = moderated("activitytimes").await;
    let file = export_of(&[export_page(
        "Project:Dated",
        4,
        "2005-01-02T14:02:00Z",
        "Someone",
        None,
        "Dated.",
    )]);
    let r = import_file(&mut alice, &token, false, &file).await;
    let page = r["import"][0]["pageid"].as_u64().unwrap();
    let dated = async || -> i64 {
        direct(&database)
            .await
            .query_one(
                "SELECT count(*) FROM view.activity
                 WHERE tenant = $1 AND target_id = $2 AND time < '2006-01-01'",
                &[&TENANT, &page.to_string()],
            )
            .await
            .unwrap()
            .get(0)
    };
    assert_eq!(dated().await, 1);
    let r = alice
        .rest("POST", &format!("/page/{page}/erase"), Some(ask(&token)))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(dated().await, 0);
    rebuilds_alike(&database).await;
}
