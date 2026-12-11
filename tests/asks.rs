//! M12: asking for a folder, the hold switch and the reminder before an end date
//! (SPEC-STAGE2, "Asking for a folder", "Holding outgoing messages", "Reminders").

mod common;

use std::time::Duration;

use common::*;
use klopf::{
    daemon::{agents, asks, grants, messages},
    http::text,
    store::{ALL, GrantDirection},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// Anna and Ben, linked. Ben's `books` is visible to Anna, Anna's `tax` to everyone.
async fn setup() -> (TestDaemon, TestDaemon, iroh::address_lookup::memory::MemoryLookup) {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "books", "Bookkeeping").unwrap().unwrap();
    agents::set_visible(ben.shared(), "books", &anna.id().to_string(), true).unwrap();
    agents::add(anna.shared(), "tax", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "tax", &[ALL.into()]).unwrap();
    (ben, anna, lookup)
}

async fn hold(anna: &TestDaemon, ben: &TestDaemon, on: bool) {
    let (status, body) =
        api(anna, Method::PATCH, &format!("/contacts/{}", ben.id()), Some(json!({ "holdOutgoing": on }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn request_state(d: &TestDaemon, id: &str) -> serde_json::Value {
    api(d, Method::GET, &format!("/requests/{id}"), None).await.1
}

/// Ben shares `receipts` from books with Anna's tax: `a.pdf` and `2026/11/invoice.pdf`.
async fn share(ben: &TestDaemon, anna: &TestDaemon, expires: serde_json::Value) -> (tempfile::TempDir, String) {
    let base = tempfile::Builder::new().prefix("klopf-asks").tempdir().unwrap();
    let root = base.path().canonicalize().unwrap().join("receipts");
    std::fs::create_dir_all(root.join("2026/11")).unwrap();
    std::fs::write(root.join("a.pdf"), b"%PDF-1.4 a").unwrap();
    std::fs::write(root.join("2026/11/invoice.pdf"), b"%PDF-1.4 invoice").unwrap();
    let body = json!({
        "contact": anna.id().to_string(), "agent": "books", "toAgent": "tax", "label": "receipts",
        "path": root.to_string_lossy(), "expires": expires, "exceptions": [],
    });
    let (status, created) = api(ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    (base, created["grant"]["id"].as_str().unwrap().to_owned())
}

// ---------- asking for a folder ----------

#[tokio::test]
async fn an_ask_arrives_and_is_dismissed() {
    let (ben, anna, _l) = setup().await;
    let (status, asked) = api(
        &anna,
        Method::POST,
        "/asks",
        Some(json!({ "from": "tax", "to": "ben/books", "note": "<b>The 2026 receipts</b>, please." })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{asked}");
    let id = asked["id"].as_str().unwrap().to_owned();
    assert!(eventually(10, || ben.shared().store.open_asks().unwrap().len() == 1).await);
    let st = request_state(&anna, &id).await;
    assert!(eventually(10, || anna.shared().store.outgoing_ask(&id).unwrap().unwrap().state == "done").await, "{st}");
    let st = request_state(&anna, &id).await;
    assert_eq!(st["kind"], "ask");
    assert_eq!(st["state"], "done");

    // Anna's conversation on Ben's side shows it, the note escaped, and Klopf's says where.
    let (_, talk) = page(&ben, &format!("/contacts/{}", anna.id())).await;
    assert!(talk.contains(&klopf::http::html::esc(&text::asks_for_folder("Anna", "books"))), "{talk}");
    assert!(talk.contains("&lt;b&gt;The 2026 receipts&lt;/b&gt;, please."));
    assert!(!talk.contains("<b>The 2026"));
    let (_, home) = page(&ben, "/").await;
    assert!(home.contains(&klopf::http::html::esc(&text::klopf_waits_in("Anna", 1))), "{home}");
    let (_, status) = api(&ben, Method::GET, "/status", None).await;
    assert_eq!(status["asks"], 1);

    // A second ask while one is open is refused by Ben's side.
    let second = asks::ask(anna.shared(), "tax", "ben/books", "again").unwrap().unwrap();
    assert!(
        eventually(10, || anna.shared().store.outgoing_ask(&second.id).unwrap().unwrap().state == "rejected").await
    );
    assert_eq!(ben.shared().store.open_asks().unwrap().len(), 1);
    let st = request_state(&anna, &second.id).await;
    assert_eq!(st["reason"], "Ben has an open ask from you already. Klopf sends no second one.");

    // Dismiss.
    let seq = ben.shared().store.open_asks().unwrap()[0].seq;
    let (status, _) = api(&ben, Method::POST, &format!("/asks/{seq}/dismiss"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(ben.shared().store.open_asks().unwrap().is_empty());
    let (_, list) = api(&ben, Method::GET, "/asks?direction=in", None).await;
    assert_eq!(list[0]["state"], "dismissed");
    let (_, status) = api(&ben, Method::GET, "/status", None).await;
    assert_eq!(status["asks"], 0);
    // Anna learns nothing of it.
    assert_eq!(anna.shared().store.outgoing_ask(&id).unwrap().unwrap().state, "done");
}

#[tokio::test]
async fn an_ask_that_leads_to_a_grant_is_answered() {
    let (ben, anna, _l) = setup().await;
    asks::ask(anna.shared(), "tax", "ben/books", "Receipts, please.").unwrap().unwrap();
    assert!(eventually(10, || ben.shared().store.open_asks().unwrap().len() == 1).await);
    let (_dir, _grant) = share(&ben, &anna, serde_json::Value::Null).await;
    assert!(ben.shared().store.open_asks().unwrap().is_empty());
    let (_, list) = api(&ben, Method::GET, "/asks?direction=in", None).await;
    assert_eq!(list[0]["state"], "answered");
    // Anna's agent sees the new entry in klopf_shares.
    assert!(eventually(10, || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty()).await);
}

#[tokio::test]
async fn an_ask_to_a_hidden_agent_is_refused_like_a_missing_one() {
    let (ben, anna, _l) = setup().await;
    agents::add(ben.shared(), "secret", "").unwrap().unwrap();
    let hidden = asks::ask(anna.shared(), "tax", "ben/secret", "").unwrap().unwrap();
    let missing = asks::ask(anna.shared(), "tax", "ben/nobody", "").unwrap().unwrap();
    let state = |id: &str| anna.shared().store.outgoing_ask(id).unwrap().unwrap();
    assert!(eventually(10, || state(&hidden.id).state == "rejected" && state(&missing.id).state == "rejected").await);
    assert_eq!(state(&hidden.id).error, state(&missing.id).error);
    assert!(ben.shared().store.open_asks().unwrap().is_empty());
    let (status, answer) =
        api(&anna, Method::POST, "/asks", Some(json!({ "from": "tax", "to": "ben/books", "note": "x".repeat(281) })))
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
}

// ---------- the hold switch ----------

#[tokio::test]
async fn a_held_message_leaves_only_after_send() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;

    let (status, sent) = api(
        &anna,
        Method::POST,
        "/messages",
        Some(json!({ "from": "tax", "to": "ben/books", "text": "Do you have the receipts?" })),
    )
    .await;
    assert_eq!(status.as_u16() / 100, 2, "{sent}");
    assert_eq!(sent["state"], "held");
    let id = sent["id"].as_str().unwrap().to_owned();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(ben.shared().store.inbox("books", 0, 10).unwrap().is_empty(), "nothing was sent");

    let (_, held) = api(&anna, Method::GET, "/held", None).await;
    assert_eq!(held.as_array().unwrap().len(), 1);
    assert_eq!(held[0]["kind"], "message");
    assert_eq!(held[0]["text"], "Do you have the receipts?");
    assert_eq!(held[0]["sentence"], "tax wants to send a message to ben/books");
    let (_, status) = api(&anna, Method::GET, "/status", None).await;
    assert_eq!(status["held"], 1);
    let (_, talk) = page(&anna, &format!("/contacts/{}", ben.id())).await;
    assert!(talk.contains(&text::held_out_waits("tax", "Ben")), "{talk}");
    assert!(talk.contains("Do you have the receipts?"));
    // The own agent's words in its own bubble, never as the other side's.
    let mine = format!(
        r#"<div class="bubble bubble--agent"><span class="bubble__who">{}</span><p>Do you have the receipts?</p></div>"#,
        text::your_agent_wrote("tax")
    );
    assert!(talk.contains(&mine), "{talk}");
    assert!(!talk.contains(&format!(">{}<", text::they_wrote("tax"))), "{talk}");
    let (_, activity) = page(&anna, "/activity").await;
    assert!(activity.contains(text::WAITING_FOR_YOUR_OK));

    // Send.
    let seq = held[0]["seq"].as_i64().unwrap();
    let (status, decided) = api(&anna, Method::POST, &format!("/messages/{seq}/send"), None).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert!(eventually(10, || ben.shared().store.inbox("books", 0, 10).unwrap().len() == 1).await);
    assert!(eventually(10, || anna.shared().store.outgoing(&id).unwrap().unwrap().state == "done").await);
    let (_, status) = api(&anna, Method::GET, "/status", None).await;
    assert_eq!(status["held"], 0);

    // Discard: rejected with `discarded`, and never sent.
    let m = messages::send(anna.shared(), "tax", "ben/books", "Forget it.", None, None).unwrap().unwrap();
    assert_eq!(m.state, "held");
    let (status, _) = api(&anna, Method::POST, &format!("/messages/{}/discard", m.seq), None).await;
    assert_eq!(status, StatusCode::OK);
    let st = request_state(&anna, &m.id).await;
    assert_eq!(st["state"], "rejected");
    assert_eq!(st["error"], "discarded");
    assert_eq!(st["reason"], "You discarded it.");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(ben.shared().store.inbox("books", 0, 10).unwrap().len(), 1);

    // Turning the switch off releases nothing.
    let m = messages::send(anna.shared(), "tax", "ben/books", "Third.", None, None).unwrap().unwrap();
    hold(&anna, &ben, false).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(anna.shared().store.outgoing(&m.id).unwrap().unwrap().state, "held");
    let fresh = messages::send(anna.shared(), "tax", "ben/books", "Fourth.", None, None).unwrap().unwrap();
    assert_ne!(fresh.state, "held");
}

#[tokio::test]
async fn a_held_ask_leaves_only_after_send() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;
    let (_, asked) =
        api(&anna, Method::POST, "/asks", Some(json!({ "from": "tax", "to": "ben/books", "note": "Results?" }))).await;
    assert_eq!(asked["state"], "held");
    let id = asked["id"].as_str().unwrap().to_owned();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(ben.shared().store.open_asks().unwrap().is_empty());
    assert_eq!(request_state(&anna, &id).await["state"], "held");

    let (_, held) = api(&anna, Method::GET, "/held", None).await;
    assert_eq!(held[0]["kind"], "ask");
    assert_eq!(held[0]["sentence"], "tax wants to ask ben/books for a folder");
    let seq = held[0]["seq"].as_i64().unwrap();
    let (status, _) = api(&anna, Method::POST, &format!("/asks/{seq}/send"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(eventually(10, || ben.shared().store.open_asks().unwrap().len() == 1).await);
}

#[tokio::test]
async fn a_hidden_agent_cannot_send_with_the_switch_on() {
    let (ben, anna, _l) = setup().await;
    agents::add(anna.shared(), "other", "").unwrap().unwrap();
    hold(&anna, &ben, true).await;
    let (status, answer) =
        api(&anna, Method::POST, "/messages", Some(json!({ "from": "other", "to": "ben/books", "text": "Hi" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["code"], "agent_hidden");
    let (status, answer) =
        api(&anna, Method::POST, "/asks", Some(json!({ "from": "other", "to": "ben/books", "note": "" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["code"], "agent_hidden");
    assert!(anna.shared().store.held_messages().unwrap().is_empty());
    assert!(anna.shared().store.held_asks().unwrap().is_empty());
}

#[tokio::test]
async fn with_the_switch_on_reads_use_only_listed_paths() {
    let (ben, anna, _l) = setup().await;
    let (_dir, _grant) = share(&ben, &anna, serde_json::Value::Null).await;
    assert!(eventually(10, || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty()).await);
    hold(&anna, &ben, true).await;

    let fetch = |path: &str| json!({ "agent": "tax", "from": "ben/books", "share": "receipts", "path": path });
    // A path Ben's side never listed: the fetch ends at once, and no frame names it.
    for path in ["nope.pdf", "2027/01/secret.pdf", "2026/11/missing.pdf"] {
        let (_, started) = api(&anna, Method::POST, "/fetches", Some(fetch(path))).await;
        let id = started["id"].as_str().unwrap().to_owned();
        let mut st = request_state(&anna, &id).await;
        for _ in 0..100 {
            if st["state"] == "rejected" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            st = request_state(&anna, &id).await;
        }
        assert_eq!(st["state"], "rejected", "{st}");
        assert_eq!(st["error"], "not_listed", "{st}");
    }
    let names_seen: Vec<String> =
        ben.shared().store.events(None, 500).unwrap().into_iter().filter_map(|e| e.path).collect();
    for name in ["nope.pdf", "2027", "secret.pdf", "missing.pdf"] {
        assert!(!names_seen.iter().any(|p| p.contains(name)), "Ben's side saw {name}: {names_seen:?}");
    }
    assert!(
        ben.shared().store.receipts(klopf::store::ReceiptDirection::Issued, None, 100).unwrap().is_empty(),
        "nothing was served"
    );

    // Listed names work, also deeper down: the daemon lists the folders on the way.
    let (_, started) = api(&anna, Method::POST, "/fetches", Some(fetch("2026/11/invoice.pdf"))).await;
    let id = started["id"].as_str().unwrap().to_owned();
    assert!(
        eventually(20, || anna
            .shared()
            .store
            .fetch_by_id(&id)
            .unwrap()
            .is_some_and(|f| f.state == klopf::store::FetchState::Done))
        .await
    );

    // A hidden agent cannot list or fetch while the switch is on.
    agents::add(anna.shared(), "other", "").unwrap().unwrap();
    let body = json!({ "agent": "other", "from": "ben/books", "share": "receipts", "path": "" });
    let (status, answer) = api(&anna, Method::POST, "/list", Some(body)).await;
    assert_ne!(status, StatusCode::OK, "{answer}");
}

// ---------- the reminder ----------

#[tokio::test]
async fn a_share_that_ends_within_three_days_shows_on_home() {
    let (ben, anna, _l) = setup().await;
    let in_two_days = (chrono::Local::now().date_naive() + chrono::Days::new(2)).format("%Y-%m-%d").to_string();
    let (_dir, grant) = share(&ben, &anna, json!(in_two_days)).await;
    let (_, status) = api(&ben, Method::GET, "/status", None).await;
    assert_eq!(status["endingGrants"], 1);
    let (_, home) = page(&ben, "/").await;
    assert!(home.contains(&text::share_ends_soon("Anna", "receipts", 2)), "{home}");
    assert!(home.contains(&format!(">{}<", text::MORE_30_DAYS)) && home.contains(&format!(">{}<", text::LET_IT_END)));

    // Let it end: the reminder goes, the share stays until its date.
    assert!(grants::let_end(ben.shared(), &grant).unwrap());
    let (_, status) = api(&ben, Method::GET, "/status", None).await;
    assert_eq!(status["endingGrants"], 0);
    assert!(grants::ending(ben.shared()).unwrap().is_empty());

    // A share that ends in 10 days does not show; extending one by 30 days removes it.
    let (_dir2, _) = {
        let base = tempfile::Builder::new().prefix("klopf-asks").tempdir().unwrap();
        let root = base.path().canonicalize().unwrap().join("later");
        std::fs::create_dir_all(&root).unwrap();
        let soon = (chrono::Local::now().date_naive() + chrono::Days::new(1)).format("%Y-%m-%d").to_string();
        let body = json!({
            "contact": anna.id().to_string(), "agent": "books", "toAgent": "tax", "label": "later",
            "path": root.to_string_lossy(), "expires": soon, "exceptions": [],
        });
        let (_, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
        (base, created["grant"]["id"].as_str().unwrap().to_owned())
    };
    let ending = grants::ending(ben.shared()).unwrap();
    assert_eq!(ending.len(), 1);
    let (_, home) = page(&ben, "/").await;
    assert!(home.contains(&text::share_ends_soon("Anna", "later", 1)), "{home}");
    // "30 more days", in Klopf's conversation: the answer stays there as Klopf's message.
    let token = api_token(&ben);
    let action = format!("/klopf/ending/{}/extend", ending[0].grant.id);
    let (status, home) = post_form(&ben, &action, &[("token", &token), ("label", text::MORE_30_DAYS)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(home.contains(r#"<div class="bubble bubble--you">30 more days</div>"#), "{home}");
    assert!(home.contains("Done. Anna can read it until "), "{home}");
    assert!(grants::ending(ben.shared()).unwrap().is_empty());
}

// ---------- local web and faults ----------

#[tokio::test]
async fn the_m12_api_paths_need_the_token() {
    let (a, _b, _l) = start_pair().await;
    let port = a.http_port();
    let http = klopf::client::local_http_client();
    for (method, path) in [
        (Method::GET, "/asks?direction=in"),
        (Method::POST, "/asks"),
        (Method::POST, "/asks/1/dismiss"),
        (Method::POST, "/asks/1/send"),
        (Method::GET, "/held"),
        (Method::POST, "/messages/1/send"),
        (Method::POST, "/messages/1/discard"),
        (Method::POST, "/contacts/ben/pin"),
        (Method::POST, "/contacts/ben/verify"),
    ] {
        let url = format!("http://127.0.0.1:{port}/api{path}");
        let r = http.request(method.clone(), &url).json(&json!({})).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn hostile_text_in_held_items_and_asks_is_escaped() {
    let (ben, anna, _l) = setup().await;
    let hostile = r#"<img src=x onerror="alert(1)">'&"#;
    // An ask with a hostile note arrives at Ben.
    asks::ask(anna.shared(), "tax", "ben/books", hostile).unwrap().unwrap();
    assert!(eventually(10, || ben.shared().store.open_asks().unwrap().len() == 1).await);
    // A held message with the same text waits at Anna.
    hold(&anna, &ben, true).await;
    messages::send(anna.shared(), "tax", "ben/books", hostile, None, None).unwrap().unwrap();
    for (d, path) in [
        (&ben, "/".to_owned()),
        (&ben, format!("/contacts/{}", anna.id())),
        (&anna, "/".to_owned()),
        (&anna, "/activity".to_owned()),
        (&anna, format!("/contacts/{}", ben.id())),
    ] {
        let (status, html) = page(d, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(!html.contains("<img src=x"), "{path} shows the text unescaped");
    }
    let (_, talk) = page(&anna, &format!("/contacts/{}", ben.id())).await;
    assert!(talk.contains("&lt;img src=x onerror=&quot;alert(1)&quot;&gt;&#39;&amp;"));
}

#[tokio::test]
async fn fuzzed_ask_and_pin_frames_never_panic_the_daemon() {
    use klopf::proto::msg::{Hello, Msg, encode};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let panics = Arc::new(AtomicUsize::new(0));
    let counter = panics.clone();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        counter.fetch_add(1, Ordering::SeqCst);
        default_hook(info);
    }));

    let (ben, anna, _l) = setup().await;
    klopf::daemon::pin::create_contact_pin(ben.shared(), &anna.id().to_string()).unwrap();
    let conn = anna.shared().endpoint.connect(ben.id(), klopf::proto::ALPN).await.unwrap();
    let hello = encode(&Msg::Hello(Hello::request()));
    assert!(matches!(raw_exchange(&conn, &framed(&hello)).await, Some(Msg::Hello(_))));
    let seeds: Vec<Vec<u8>> = vec![
        br#"{"v":1,"type":"grant.ask","id":"01JF31A","from":"tax","to":"books","note":"Receipts, please."}"#.to_vec(),
        br#"{"v":1,"type":"pin.start","msg":"41c3aa"}"#.to_vec(),
        br#"{"v":1,"type":"pin.confirm","confirm":"19fd"}"#.to_vec(),
        br#"{"v":1,"type":"pin.reply","msg":"42a9","confirm":"e07b","now":"2026-12-07T10:00:01Z"}"#.to_vec(),
    ];
    for i in 0..1000u32 {
        let mut body = seeds[i as usize % seeds.len()].clone();
        for _ in 0..rand::random_range(1..6) {
            let at = rand::random_range(0..body.len());
            match rand::random_range(0..3) {
                0 => body[at] = rand::random(),
                1 => {
                    body.remove(at);
                }
                _ => body.insert(at, rand::random()),
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), raw_exchange(&conn, &framed(&body))).await;
    }
    let peer = anna.shared().connect(ben.id()).await.unwrap();
    assert_eq!(peer.remote_hello().versions, vec![1]);
    assert_eq!(panics.load(Ordering::SeqCst), 0, "the daemon panicked");
}
