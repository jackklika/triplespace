//! What an undeletion leaves as it was, and who may undelete (09 §4.3, §5.3; 0023 A31).

use super::battery::ok;
use super::erasure::{drain, rebuilds_alike};
use super::moves::{moderated, save};
use super::put_back::{ask_revert, reverted, run_job};
use super::*;

/// 09 §4.3 (0023 A31): the revisions a partial undeletion keeps back are hidden for the
/// deletion group, and one that was suppressed stays suppressed: its text for the
/// suppression group alone, before and after a rebuild, and the parts the suppression had
/// left are hidden with it. A revision that is hidden whole is left as it is, so that an
/// administrator who may not suppress can still restore the others.
#[tokio::test(flavor = "multi_thread")]
async fn a_partial_undeletion_leaves_a_suppression() {
    const TEXT: &str = "Zzsuppressed";
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    let (database, app, mut alice, token, _anon) = moderated("keptsuppressed").await;
    let t = enc(&token);
    let mut bob = account(&alice.router, "Bob", "bob-secret-1234").await;
    grant(&app, "Bob", "sysop").await;
    let bt = enc(&bob.csrf().await);
    // What a reader is given of the first revision of a page: the text, and whether it is
    // said to be hidden and suppressed.
    let given = async |c: &mut Client, revid: u64| {
        let r = c
            .api(&format!(
                "action=query&prop=revisions&revids={revid}&rvslots=main\
                 &rvprop=ids%7Cuser%7Ccomment%7Ccontent"
            ))
            .await;
        let row = r["query"]["pages"][0]["revisions"][0].clone();
        (
            r.to_string().contains(TEXT),
            row["texthidden"] == true,
            row["userhidden"] == true,
            row["suppressed"] == true,
        )
    };
    for (title, hide) in [
        ("Project:Half", "content"),
        ("Project:Whole", "content%7Ccomment%7Cuser"),
    ] {
        let held = save(&mut alice, &token, title, TEXT).await;
        let kept = save(&mut alice, &token, title, "Second.").await;
        let back = save(&mut alice, &token, title, "Third.").await;
        let r = alice
            .api_post(&format!(
                "action=revisiondelete&type=revision&ids={held}&hide={hide}&suppress=yes&token={t}"
            ))
            .await;
        assert_eq!(r["revisiondelete"]["items"][0]["status"], "Success", "{r}");
        let r = alice
            .api_post(&format!("action=delete&title={title}&token={t}"))
            .await;
        ok(&r);
        // One who may not suppress adds nothing to a suppression.
        let restore = format!("action=undelete&title={title}&revisions={back}&token=");
        let r = bob.api_post(&format!("{restore}{bt}")).await;
        if hide == "content" {
            assert_eq!(r["error"]["code"], "permissiondenied", "{r}");
            let r = alice.api_post(&format!("{restore}{t}")).await;
            assert_eq!(ok(&r)["undelete"]["ts-kept"], json!([held, kept]), "{r}");
        } else {
            assert_eq!(ok(&r)["undelete"]["ts-kept"], json!([held, kept]), "{r}");
        }
        assert_eq!(
            given(&mut bob, held).await,
            (false, true, true, true),
            "{title}: outside the suppression group"
        );
        assert_eq!(
            given(&mut alice, held).await,
            (true, true, true, true),
            "{title}: the suppression group"
        );
        assert_eq!(
            given(&mut bob, kept).await,
            (false, true, true, false),
            "{title}: kept back for the deletion group"
        );
    }
    drain(&database).await;
    rebuilds_alike(&database).await;
}

/// 09 §5.3 (0023 A31): whoever reads what was deleted, by the deletion group's membership
/// or by a group that includes it, may undelete an entity as they may a page, with the
/// right to; so may a job's revert that they ask for.
#[tokio::test(flavor = "multi_thread")]
async fn an_owner_undeletes_an_entity() {
    if admin_config().is_none() {
        eprintln!("TRIPLESPACE_TEST_DATABASE_URL is not set; skipping");
        return;
    }
    // Alice owns the wiki, and is in neither its deletion group nor its suppression group.
    let (_database, app, mut alice) = instance("ownerundeletes").await;
    let token = alice.csrf().await;
    let t = enc(&token);
    save(&mut alice, &token, "Project:Gone", "Text.").await;
    let q = item(&mut alice, "Goner", &t).await;
    for title in ["Project:Gone".to_string(), format!("Item:{q}")] {
        let r = alice
            .api_post(&format!("action=delete&title={title}&token={t}"))
            .await;
        ok(&r);
        let r = alice
            .api_post(&format!("action=undelete&title={title}&token={t}"))
            .await;
        assert!(r.get("error").is_none(), "{title}: {r}");
    }
    let r = alice
        .api_post(&format!(
            "action=delete&title=Item:{q}&batch=sweep&token={t}"
        ))
        .await;
    let batch = ok(&r)["batch"].as_u64().unwrap_or_else(|| panic!("{r}"));
    let revert = ask_revert(&mut alice, &token, batch).await;
    run_job(&app).await;
    assert_eq!(reverted(&mut alice, revert).await, (1, Vec::new()));
    let e = alice.api(&format!("action=wbgetentities&ids={q}")).await;
    assert_eq!(e["entities"][&q]["labels"]["en"]["value"], "Goner", "{e}");
}
