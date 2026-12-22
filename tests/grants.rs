//! M8: shared folders. Ben shares a folder with Anna's agent, Anna's daemon learns of it,
//! and every way a share ends reaches her.

mod common;

use std::time::Duration;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{agents, grants},
    store::{ContactState, Grant, GrantDirection, GrantState, LinkedVia},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// Ben and Anna, linked. Ben has the agent `books`, Anna the agent `tax`, and Ben has a
/// folder with three files to share.
struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    lookup: MemoryLookup,
    folder: tempfile::TempDir,
}

async fn world() -> World {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "books", "Receipts and invoices").unwrap().unwrap();
    agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();
    agents::set_visible(anna.shared(), "tax", &ben.id().to_string(), true).unwrap();
    let folder = tempfile::Builder::new().prefix("receipts").tempdir().unwrap();
    std::fs::create_dir_all(folder.path().join("2026/11")).unwrap();
    std::fs::create_dir_all(folder.path().join("private")).unwrap();
    for f in ["a.pdf", "2026/11/invoice-114.pdf", "private/bank.pdf", "CON.txt"] {
        std::fs::write(folder.path().join(f), b"%PDF-1.4").unwrap();
    }
    World { ben, anna, lookup, folder }
}

fn folder_path(w: &World) -> String {
    w.folder.path().canonicalize().unwrap().to_string_lossy().into_owned()
}

async fn share(w: &World, label: &str) -> (StatusCode, serde_json::Value) {
    let body = json!({
        "contact": w.anna.id().to_string(), "toAgent": "tax", "label": label, "path": folder_path(w),
        "exceptions": [{ "path": "private", "mode": "ask" }], "expires": null,
    });
    api(&w.ben, Method::POST, "/grants", Some(body)).await
}

fn received(d: &TestDaemon) -> Vec<Grant> {
    d.shared().store.grants(GrantDirection::Received, None).unwrap()
}

fn active_received(d: &TestDaemon) -> Vec<Grant> {
    received(d).into_iter().filter(|g| g.state == GrantState::Active).collect()
}

#[tokio::test]
async fn a_shared_folder_reaches_the_other_side_and_ends_there() {
    let w = world().await;
    let (status, created) = share(&w, "receipts").await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["skipped"], 1, "CON.txt breaks the name rules");
    assert_eq!(created["madeVisible"], true, "books was hidden from Anna");
    let id = created["grant"]["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("g-"));
    assert_eq!(created["grant"]["version"], 1);
    assert_eq!(created["grant"]["path"], folder_path(&w));

    // Push: Anna's daemon has it within 5 seconds.
    assert!(eventually(5, || active_received(&w.anna).len() == 1).await, "the grant did not arrive");
    let g = &active_received(&w.anna)[0];
    assert_eq!((g.label.as_str(), g.peer_agent.as_str(), g.own_agent.as_str()), ("receipts", "books", "tax"));
    assert!(g.asks_first);
    assert_eq!(g.path, None, "the folder never leaves Ben's computer");
    assert_eq!(g.expires_at, None);
    let (_, html) = page(&w.anna, &format!("/contacts/{}/advanced", w.ben.id())).await;
    assert!(html.contains("receipts from books, for tax, no end"), "{html}");
    assert!(html.contains("Some files need Ben&#39;s OK."));
    assert!(!html.contains(&folder_path(&w)), "no page shows a path of the other computer");

    // Ben's side lists it with the folder.
    let (_, html) = page(&w.ben, &format!("/contacts/{}/advanced", w.anna.id())).await;
    assert!(html.contains("Folders you share with Anna"));
    assert!(html.contains("through books, for tax, no end, 1 exception"), "{html}");

    // End now: gone on Anna's side within 5 seconds.
    let (status, ended) = api(&w.ben, Method::DELETE, &format!("/grants/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ended["state"], "revoked");
    assert_eq!(ended["version"], 2);
    assert!(eventually(5, || active_received(&w.anna).is_empty()).await, "the end did not arrive");
    let (_, html) = page(&w.anna, &format!("/contacts/{}/advanced", w.ben.id())).await;
    assert!(html.contains("Ben shares no folders with you."));
    let (_, html) = page(&w.ben, &format!("/contacts/{}/advanced", w.anna.id())).await;
    assert!(html.contains("Ended on"), "an ended share stays listed");
    assert!(html.contains("Share again"));
}

#[tokio::test]
async fn a_change_raises_the_version_and_reaches_the_other_side() {
    let w = world().await;
    let (_, created) = share(&w, "receipts").await;
    let id = created["grant"]["id"].as_str().unwrap().to_owned();
    assert!(eventually(5, || active_received(&w.anna).len() == 1).await);

    let body = json!({ "expires": "2099-01-06", "exceptions": [] });
    let (status, changed) = api(&w.ben, Method::PATCH, &format!("/grants/{id}"), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["version"], 2);
    assert!(eventually(5, || active_received(&w.anna).first().is_some_and(|g| g.version == 2)).await);
    let g = &active_received(&w.anna)[0];
    assert!(!g.asks_first, "the exception is gone");
    let end = chrono::DateTime::parse_from_rfc3339(g.expires_at.as_deref().unwrap()).unwrap();
    assert_eq!(end.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string(), "2099-01-06 23:59:59");

    // Left out, `expires` stays; a past date is refused.
    let (_, same) = api(&w.ben, Method::PATCH, &format!("/grants/{id}"), Some(json!({}))).await;
    assert_eq!(same["expiresAt"], changed["expiresAt"]);
    let (status, _) =
        api(&w.ben, Method::PATCH, &format!("/grants/{id}"), Some(json!({ "expires": "2020-01-01" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_expired_share_ends_on_both_sides() {
    let w = world().await;
    let (_, created) = share(&w, "receipts").await;
    let id = created["grant"]["id"].as_str().unwrap().to_owned();
    assert!(eventually(5, || active_received(&w.anna).len() == 1).await);

    // Ben's clock passes the end.
    let db = rusqlite::Connection::open(w.ben.dir.path().join("klopf.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute("UPDATE grants SET expires_at = '2020-01-01T00:00:00Z' WHERE id = ?1", [&id]).unwrap();
    assert_eq!(grants::expire_due(w.ben.shared()).unwrap(), 1);

    let g = w.ben.shared().store.given_grant(&id).unwrap().unwrap();
    assert_eq!(g.state, GrantState::Expired);
    assert!(eventually(5, || active_received(&w.anna).is_empty()).await, "the end did not arrive");

    // "Share again" with a new end makes the same grant active.
    let (status, again) =
        api(&w.ben, Method::PATCH, &format!("/grants/{id}"), Some(json!({ "expires": "2099-01-06" }))).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["state"], "active");
    assert_eq!(again["id"], id.as_str());
    assert!(eventually(5, || active_received(&w.anna).len() == 1).await);
}

#[tokio::test]
async fn a_grant_made_while_the_other_side_is_offline_arrives_by_pull() {
    let w = world().await;
    let anna_id = w.anna.id();
    let World { ben, anna, lookup, folder } = w;
    let dir = stop(anna).await;

    let body = json!({
        "contact": anna_id.to_string(), "toAgent": "*", "label": "receipts",
        "path": folder.path().canonicalize().unwrap(),
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert!(created["grant"]["expiresAt"].is_string(), "30 days when left out");

    // Anna comes back; her first connection to Ben pulls the full set.
    let anna = start_again(dir, &lookup).await;
    let peer = anna.connect(ben.id()).await.unwrap();
    peer.close();
    assert!(eventually(5, || active_received(&anna).len() == 1).await, "the pull did not bring it");
    assert_eq!(active_received(&anna)[0].own_agent, "*");

    // A grant missing from the full set is marked revoked. End it while Anna is away again.
    let id = created["grant"]["id"].as_str().unwrap().to_owned();
    let dir = stop(anna).await;
    api(&ben, Method::DELETE, &format!("/grants/{id}"), None).await;
    let anna = start_again(dir, &lookup).await;
    assert_eq!(active_received(&anna).len(), 1, "still active until Anna asks");
    assert_eq!(grants::pull(anna.shared(), ben.id()).await.unwrap(), grants::Pulled::Done);
    assert!(active_received(&anna).is_empty());
    // At most once per 60 seconds per contact.
    assert_eq!(grants::pull(anna.shared(), ben.id()).await.unwrap(), grants::Pulled::TooSoon);
}

#[tokio::test]
async fn folders_that_cannot_be_shared_and_other_refusals() {
    let w = world().await;
    let anna = w.anna.id().to_string();
    let try_share = |path: String, label: &str, exceptions: serde_json::Value| json!({ "contact": anna, "toAgent": "tax", "label": label, "path": path, "exceptions": exceptions });
    let home = std::env::var("HOME").unwrap();
    let data_dir = w.ben.dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
    for (path, sentence) in [
        ("/".to_owned(), "A whole disk cannot be shared. Pick a folder inside it."),
        (home, "Your home folder holds too much. Pick a folder inside it."),
        (data_dir, "Klopf's own folders cannot be shared."),
        (format!("{}/a.pdf", folder_path(&w)), "This is not a folder."),
    ] {
        let (status, e) = api(&w.ben, Method::POST, "/grants", Some(try_share(path.clone(), "x", json!([])))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(e["code"], "forbidden_folder", "{path}");
        assert_eq!(e["error"], sentence, "{path}");
    }
    let hidden = w.folder.path().join(".git");
    std::fs::create_dir(&hidden).unwrap();
    let (_, e) =
        api(&w.ben, Method::POST, "/grants", Some(try_share(hidden.to_string_lossy().into(), "x", json!([])))).await;
    assert_eq!(e["error"], "Hidden folders cannot be shared.");

    let (_, e) = api(
        &w.ben,
        Method::POST,
        "/grants",
        Some(try_share(folder_path(&w), "x", json!([{"path": "../etc", "mode": "hide"}]))),
    )
    .await;
    assert_eq!(e["code"], "bad_path");

    let (status, _) = share(&w, "receipts").await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, e) = share(&w, "receipts").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(e["code"], "label_taken");
    let (status, _) =
        api(&w.ben, Method::POST, "/grants", Some(try_share(folder_path(&w), "Bad Label", json!([])))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Nothing for a contact that is not linked.
    let (status, _) = api(
        &w.ben,
        Method::POST,
        "/grants",
        Some(json!({ "contact": "0123456789abcdef", "toAgent": "tax", "label": "y", "path": folder_path(&w) })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Deleting the agent ends what it shares.
    agents::delete(w.ben.shared(), "books").unwrap();
    assert_eq!(w.ben.shared().store.count_active_given(&anna).unwrap(), 0);
    assert!(eventually(5, || active_received(&w.anna).is_empty()).await);
}

#[tokio::test]
async fn the_folder_list_for_the_picker() {
    let w = world().await;
    let path = folder_path(&w);
    std::fs::create_dir(w.folder.path().join(".hidden")).unwrap();
    let (status, l) = api(&w.ben, Method::GET, &format!("/folders?path={path}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(l["folders"], json!(["2026", "private"]), "hidden entries left out");
    assert!(l.get("files").is_none());
    let (_, l) = api(&w.ben, Method::GET, &format!("/folders?path={path}&files=1"), None).await;
    assert_eq!(l["files"], json!(["CON.txt", "a.pdf"]));
    let (status, _) = api(&w.ben, Method::GET, "/folders?path=relative/path", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, l) = api(&w.ben, Method::GET, "/folders", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(l["path"], std::fs::canonicalize(std::env::var("HOME").unwrap()).unwrap().to_string_lossy().as_ref());
}

#[tokio::test]
async fn the_new_api_paths_need_the_token() {
    let (a, _b, _l) = start_pair().await;
    let port = a.http_port();
    let http = klopf::client::local_http_client();
    for (method, path) in [
        (Method::GET, "/api/grants"),
        (Method::POST, "/api/grants"),
        (Method::PATCH, "/api/grants/g-1"),
        (Method::DELETE, "/api/grants/g-1"),
        (Method::GET, "/api/folders"),
    ] {
        let r = http.request(method.clone(), format!("http://127.0.0.1:{port}{path}")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn a_peer_without_the_feature_gets_no_stage_2_message() {
    let lookup = MemoryLookup::new();
    let ben = start(&lookup).await;
    set_up(&ben, "Ben", "Office Mac");
    agents::add(ben.shared(), "books", "").unwrap().unwrap();
    let (old, seen) = stage_1_peer(&lookup).await;
    let old_id = old.id().to_string();
    ben.shared().store.start_knock(&old_id, LinkedVia::Address, None).unwrap();
    ben.shared().store.accept(&old_id, None).unwrap();
    assert_eq!(state_of_id(&ben, &old_id), Some(ContactState::Accepted));

    let folder = tempfile::Builder::new().prefix("receipts").tempdir().unwrap();
    let body = json!({ "contact": old_id, "toAgent": "*", "label": "receipts", "path": folder.path().canonicalize().unwrap() });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["grant"]["id"].as_str().unwrap().to_owned();

    // Ben connects, sees no `grants` in the hello and sends nothing more.
    assert!(eventually(5, || ben.shared().peer_features(old.id()).is_some()).await, "Ben never connected");
    api(&ben, Method::DELETE, &format!("/grants/{id}"), None).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(*seen.lock().unwrap(), Vec::<String>::new(), "a Stage 2 message went to a Stage 1 peer");

    // Its contact page says why nothing arrives from it.
    let (_, html) = page(&ben, &format!("/contacts/{old_id}/advanced")).await;
    assert!(html.contains("needs to update Klopf."), "{html}");
}

fn state_of_id(d: &TestDaemon, id: &str) -> Option<ContactState> {
    d.shared().store.contact(id).unwrap().map(|c| c.state)
}

// ---------- the web UI ----------

#[tokio::test]
async fn sharing_from_the_contact_page_takes_four_actions() {
    let w = world().await;
    let t = api_token(&w.ben);
    let anna = w.anna.id().to_string();
    let share_url = format!("/contacts/{anna}/share");

    // 1. Share a folder: the contact page opens the folders window to choose one; its "More
    // choices" is the share page.
    let (_, html) = page(&w.ben, &format!("/contacts/{anna}/sheet")).await;
    assert!(html.contains(&format!(r#"href="/contacts/{anna}/folders?mode=share""#)), "{html}");
    // The three questions come first; "More choices" is the full form.
    let (_, guided) = page(&w.ben, &share_url).await;
    assert!(guided.contains(&format!(r#"href="{share_url}?advanced=1""#)), "{guided}");
    let (status, html) = page(&w.ben, &format!("{share_url}?advanced=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Share a folder with Anna"));
    assert!(html.contains(r#"<option value="tax" selected>tax</option>"#), "For lists Anna's agents: {html}");
    // The person shares unless an agent is picked.
    assert!(html.contains(r#"<option value="_person" selected>You</option>"#), "{html}");
    assert!(!html.contains("books is hidden from Anna."), "{html}");

    // 2. Choose, with the folder typed in, opens the picker there.
    let folder = folder_path(&w);
    let base = |op: &str| -> Vec<(String, String)> {
        [("token", t.as_str()), ("folder", folder.as_str()), ("label", ""), ("agent", "books"), ("to", "tax")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .chain([("op".to_string(), op.to_string()), ("until".into(), "30".into())])
            .collect()
    };
    let mut fields = base("choose");
    let (_, html) = post_form(&w.ben, &share_url, &form(&fields)).await;
    assert!(html.contains("Use this folder"));
    assert!(html.contains(&format!(r#"value="open:{folder}/2026""#)), "sub-folders are buttons");
    assert!(html.contains("books is hidden from Anna. Sharing makes it visible to them."), "{html}");

    // 3. Use this folder: the name comes from the folder, and the summary counts.
    fields = base("use");
    fields.push(("browse".into(), folder.clone()));
    fields.push(("label_auto".into(), "1".into()));
    let (_, html) = post_form(&w.ben, &share_url, &form(&fields)).await;
    let label = grants_label(&folder);
    assert!(html.contains(&format!(r#"name="label" value="{label}""#)), "{html}");
    assert!(html.contains("tax can list and read 3 files in 4 folders."), "{html}");
    assert!(html.contains("It cannot change anything."));
    assert!(html.contains("1 file is left out because of its name."));

    // 4. Share.
    let mut fields = base("share");
    fields.retain(|(k, _)| k != "label");
    fields.push(("label".into(), "receipts".into()));
    let (_, html) = post_form(&w.ben, &share_url, &form(&fields)).await;
    assert!(
        html.contains("Shared. Anna&#39;s Klopf learns of it within seconds if their computer is online."),
        "{html}"
    );
    assert!(eventually(5, || active_received(&w.anna).len() == 1).await);

    // End now asks once, then ends.
    let id = w.ben.shared().store.grants(GrantDirection::Given, None).unwrap()[0].id.clone();
    let action = format!("/contacts/{anna}/end-share");
    let (_, html) = post_form(&w.ben, &action, &[("token", &t), ("grant", &id), ("step", "ask")]).await;
    assert!(html.contains("End sharing receipts with Anna now?"));
    assert_eq!(active_received(&w.anna).len(), 1, "asking ends nothing");
    let (_, html) = post_form(&w.ben, &action, &[("token", &t), ("grant", &id), ("step", "do")]).await;
    assert!(html.contains("receipts is no longer shared."));
    assert!(eventually(5, || active_received(&w.anna).is_empty()).await);

    // The Agents page counts what each agent shares.
    share(&w, "receipts").await;
    let (_, html) = page(&w.ben, "/agents").await;
    assert!(html.contains("Shares 1 folder"));
}

fn form(fields: &[(String, String)]) -> Vec<(&str, &str)> {
    fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

fn grants_label(folder: &str) -> String {
    let name = std::path::Path::new(folder).file_name().unwrap().to_string_lossy().to_lowercase();
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.chars().take(32).collect::<String>().trim_end_matches('-').to_owned()
}

/// The share page does not wait for the network when Klopf already knows the contact's
/// agents. Opening the contact page asks for them in the background; with that answer the
/// share page lists them even when the contact is offline.
#[tokio::test]
async fn the_share_page_uses_the_agents_the_contact_page_asked_for() {
    let World { ben, anna, lookup: _l, folder: _f } = world().await;
    let anna_id = anna.id();
    let (_, _) = page(&ben, &format!("/contacts/{anna_id}/sheet")).await;
    assert!(
        eventually(5, || agents::known_agents(ben.shared(), anna_id).is_some()).await,
        "the contact page asked in the background"
    );
    anna.shutdown().await;
    let (status, html) = page(&ben, &format!("/contacts/{anna_id}/share?advanced=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(r#"<option value="tax" selected>tax</option>"#), "the known agents: {html}");
}

/// Without a known list the share page waits only briefly for an unreachable contact, not
/// the 3 seconds it waited before. "For" offers all of Anna's agents and says that Klopf is
/// asking; the script fills in the list when the answer comes.
#[tokio::test]
async fn the_share_page_does_not_wait_for_an_unreachable_contact() {
    let World { ben, anna, lookup: _l, folder: _f } = world().await;
    let anna_id = anna.id();
    anna.shutdown().await;
    let started = std::time::Instant::now();
    let (status, html) = page(&ben, &format!("/contacts/{anna_id}/share?advanced=1")).await;
    let took = started.elapsed();
    assert_eq!(status, StatusCode::OK);
    assert!(took < Duration::from_millis(1500), "the page waited {took:?}");
    assert!(html.contains(&format!(r#"data-ask-agents="{anna_id}""#)), "the script asks: {html}");
    assert!(html.contains("Klopf is asking Anna for their agents."), "{html}");
    assert!(html.contains("data-unreachable=\"Anna&#39;s computer is not reachable right now.\""), "{html}");
    assert!(html.contains(r#"<input type="hidden" name="peer_reach" value="0">"#));
}

/// A second visit of the share page uses what the first one learned.
#[tokio::test]
async fn the_share_page_remembers_the_agents_it_was_told() {
    let World { ben, anna, lookup: _l, folder: _f } = world().await;
    let anna_id = anna.id();
    let url = format!("/contacts/{anna_id}/share?advanced=1");
    // The page waits only briefly for Anna's Klopf, which a busy computer can miss.
    let known = async || page(&ben, &url).await.1.contains(r#"<option value="tax" selected>tax</option>"#);
    let mut tries = 0;
    while !known().await {
        tries += 1;
        assert!(tries < 20, "Anna's agents never came");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    anna.shutdown().await;
    let (_, html) = page(&ben, &url).await;
    assert!(html.contains(r#"<option value="tax" selected>tax</option>"#), "remembered: {html}");
}

#[tokio::test]
async fn the_share_page_says_why_a_folder_cannot_be_shared() {
    let w = world().await;
    let t = api_token(&w.ben);
    let url = format!("/contacts/{}/share", w.anna.id());
    let home = std::fs::canonicalize(std::env::var("HOME").unwrap()).unwrap().to_string_lossy().into_owned();
    let (_, html) = post_form(
        &w.ben,
        &url,
        &[("token", &t), ("op", "use"), ("browse", &home), ("picking", "folder"), ("until", "30")],
    )
    .await;
    assert!(html.contains("Your home folder holds too much. Pick a folder inside it."), "{html}");
    assert!(!html.contains("can list and read"), "no summary for a folder that cannot be shared");

    // A form without the token is refused.
    let (status, _) = post_form(&w.ben, &url, &[("op", "share")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_klopf_from_before_the_mailbox_is_told_before_anything_is_sent() {
    let lookup = MemoryLookup::new();
    let ben = start(&lookup).await;
    set_up(&ben, "Ben", "Office Mac");
    let (old, _seen) = stage_1_peer(&lookup).await;
    let old_id = old.id().to_string();
    ben.shared().store.start_knock(&old_id, LinkedVia::Address, None).unwrap();
    ben.shared().store.accept(&old_id, None).unwrap();
    ben.shared().store.set_verified(&old_id, &klopf::proto::msg::now()).unwrap();
    // Until it said hello, Klopf does not know.
    assert!(!ben.shared().lacks_person(&old_id));
    let _ = ben.shared().connect(old.id()).await;
    assert!(eventually(5, || ben.shared().peer_features(old.id()).is_some()).await, "never said hello");
    assert!(ben.shared().lacks_person(&old_id));

    // The note field says so; a note and a folder of the person's own are refused.
    let (_, html) = page(&ben, &format!("/contacts/{old_id}")).await;
    let name = ben.shared().store.contact(&old_id).unwrap().unwrap().display_name();
    assert!(html.contains(&klopf::http::html::esc(&klopf::http::text::notes_need_update(&name))), "{html}");
    let c = ben.shared().store.contact(&old_id).unwrap().unwrap();
    let sent = klopf::daemon::messages::send_as_person(ben.shared(), &c, "Hi", None).unwrap();
    assert!(matches!(sent, Err(klopf::daemon::messages::SendError::NeedsUpdate)), "{sent:?}");
    let folder = tempfile::Builder::new().prefix("receipts").tempdir().unwrap();
    let body = json!({ "contact": old_id, "toAgent": "*", "label": "receipts", "path": folder.path().canonicalize().unwrap() });
    let (status, refused) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused.to_string().contains("needs to update Klopf"), "{refused}");

    // An agent writing to the person there gets the code.
    agents::add(ben.shared(), "books", "").unwrap().unwrap();
    let body = json!({ "from": "books", "to": old_id[..8], "text": "Hi" });
    let (status, refused) = api(&ben, Method::POST, "/messages", Some(body)).await;
    assert_eq!((status, refused["code"].as_str()), (StatusCode::CONFLICT, Some("needs_update")), "{refused}");
}
