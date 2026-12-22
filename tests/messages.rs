//! M4: messages. A message sent while the peer is offline arrives after it comes back, once.

mod common;

use std::time::Duration;

use common::*;
use iroh::{address_lookup::memory::MemoryLookup, endpoint::Connection};
use klopf::{
    daemon::{agents, messages},
    http::text,
    proto::{
        ALPN,
        msg::{ErrorCode, ErrorMsg, Hello, MESSAGE_SEND, Msg, Request, RequestArgs, encode, new_id},
    },
    store::{ALL, Message},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// Ben and Anna, linked. Ben has `books`, visible to Anna, and a hidden `secret`.
/// Anna has `tax`, visible to Ben.
async fn setup() -> (TestDaemon, TestDaemon, MemoryLookup) {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "books", "Bookkeeping").unwrap().unwrap();
    agents::add(ben.shared(), "secret", "").unwrap().unwrap();
    agents::set_visible(ben.shared(), "books", &anna.id().to_string(), true).unwrap();
    agents::add(anna.shared(), "tax", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "tax", &[ALL.into()]).unwrap();
    (ben, anna, lookup)
}

fn send(from: &TestDaemon, from_agent: &str, to: &str, text: &str) -> Message {
    messages::send(from.shared(), from_agent, to, text, None, None).unwrap().unwrap()
}

fn state(d: &TestDaemon, id: &str) -> String {
    d.shared().store.outgoing(id).unwrap().unwrap().state
}

fn inbox_count(d: &TestDaemon, agent: &str) -> usize {
    d.shared().store.inbox(agent, 0, 1000).unwrap().len()
}

/// A connection from `from`'s own endpoint, so the receiver sees `from`'s device ID.
async fn conn_as(from: &TestDaemon, to: &TestDaemon) -> Connection {
    let conn = from.shared().endpoint.connect(to.id(), ALPN).await.unwrap();
    assert!(matches!(raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await, Some(Msg::Hello(_))));
    conn
}

fn request(id: &str, from: &str, to: &str, text: &str) -> Request {
    Request {
        id: id.into(),
        from: from.into(),
        to: to.into(),
        action: MESSAGE_SEND.into(),
        grant: None,
        args: RequestArgs {
            text: text.into(),
            reply_to: None,
            file_ref: None,
            call: false,
            asks_folder: false,
            failed: false,
        }
        .into(),
        deadline: klopf::daemon::linking::after(Duration::from_secs(3600)),
    }
}

async fn ask(conn: &Connection, r: &Request) -> Msg {
    raw_exchange(conn, &framed(&encode(&Msg::Request(r.clone())))).await.expect("an answer")
}

fn error_of(m: Msg) -> ErrorMsg {
    match m {
        Msg::Error(e) => e,
        other => panic!("expected an error, got {other:?}"),
    }
}

// ---------- the M4 check ----------

#[tokio::test]
async fn a_message_sent_while_the_peer_is_offline_arrives_once_after_it_comes_back() {
    let (ben, anna, lookup) = setup().await;
    let ben_dir = stop(ben).await;

    let m = send(&anna, "tax", "ben/books", "Do you have the November receipts?");
    assert_eq!(m.state, "queued");
    // A few tries fail while Ben is away.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(state(&anna, &m.id), "queued");

    let ben = start_again(ben_dir, &lookup).await;
    assert!(eventually(45, || state(&anna, &m.id) == "done").await, "delivered after Ben came back");
    let inbox = ben.shared().store.inbox("books", 0, 100).unwrap();
    assert_eq!(inbox.len(), 1, "exactly once");
    assert_eq!(inbox[0].id, m.id);
    assert_eq!(inbox[0].text, "Do you have the November receipts?");
    assert_eq!(inbox[0].from_agent, "tax");

    // Nothing more arrives later.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(inbox_count(&ben, "books"), 1);
}

#[tokio::test]
async fn message_and_reply() {
    let (ben, anna, _l) = setup().await;
    let m = send(&anna, "tax", "Ben/books", "Receipts?");
    assert!(eventually(10, || state(&anna, &m.id) == "done").await);

    // Ben's agent reads it through the API, with the sender as contact/agent.
    let (status, body) = api(&ben, Method::GET, "/inbox?agent=books", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["from"], "anna/tax");
    assert_eq!(body[0]["id"], m.id);
    assert_eq!(body[0]["untrusted"], true);
    assert_eq!(body[0]["text"], "Receipts?");

    // And replies.
    let (status, reply) = api(
        &ben,
        Method::POST,
        "/messages",
        Some(json!({ "from": "books", "to": "anna/tax", "text": "Yes, 14.", "replyTo": m.id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(reply["state"], "done", "a reachable contact answers within the first try");
    assert_eq!(reply["to"], "anna/tax");

    let (_, body) = api(&anna, Method::GET, "/inbox?agent=tax", None).await;
    assert_eq!(body[0]["from"], "ben/books");
    assert_eq!(body[0]["replyTo"], m.id);
    assert_eq!(body[0]["text"], "Yes, 14.");

    // The status of an outgoing message.
    let (status, got) = api(&ben, Method::GET, &format!("/messages/{}", reply["id"].as_str().unwrap()), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["state"], "done");
    let (status, _) = api(&ben, Method::GET, "/messages/nope", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// SPEC-STATUS: an answer that says that it did not work. It waits for the person like any
/// other message, and both sides see the mark.
#[tokio::test]
async fn an_answer_says_that_it_did_not_work() {
    let (ben, anna, _l) = setup().await;
    let mark = format!(r#"<span class="state bad failed-mark">{}</span>"#, text::DID_NOT_WORK);
    let m = send(&anna, "tax", "ben/books", "Receipts?");
    assert!(eventually(10, || state(&anna, &m.id) == "done").await);
    let answer = |reply_to: serde_json::Value| {
        Some(
            json!({ "from": "books", "to": "anna/tax", "text": "The folder is gone.", "replyTo": reply_to, "failed": true }),
        )
    };
    let (status, body) = api(&ben, Method::POST, "/messages", answer(json!(null))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // "Ask me before anything is sent to Anna": Ben sees the mark before it goes.
    ben.shared().store.set_hold_outgoing(&anna.id().to_string(), true).unwrap();
    let (_, sent) = api(&ben, Method::POST, "/messages", answer(json!(m.id))).await;
    assert_eq!((&sent["state"], &sent["failed"]), (&json!("held"), &json!(true)));
    let (_, held) = api(&ben, Method::GET, "/held", None).await;
    assert_eq!(held[0]["failed"], true);
    let (_, conv) = page(&ben, &format!("/contacts/{}", anna.id())).await;
    assert!(conv.contains(&format!("{mark}<p>The folder is gone.</p>")), "{conv}");
    let (status, _) = api(&ben, Method::POST, &format!("/messages/{}/send", held[0]["seq"]), None).await;
    assert_eq!(status, StatusCode::OK);

    assert!(eventually(10, || inbox_count(&anna, "tax") == 1).await);
    let got = anna.shared().store.inbox("tax", 0, 9).unwrap().remove(0);
    assert!(got.failed && got.reply_to.as_deref() == Some(&m.id));
    let (_, item) = page(&anna, &format!("/activity/{}", got.seq)).await;
    assert_eq!(item.matches(&mark).count(), 2, "at the message and in its conversation: {item}");
    let (_, list) = page(&anna, "/activity").await;
    assert!(list.contains(&mark), "{list}");

    // On the wire the mark counts only at an answer.
    let conn = conn_as(&anna, &ben).await;
    let mut r = request("01F", "tax", "books", "Alone");
    r.args["failed"] = json!(true);
    assert!(matches!(ask(&conn, &r).await, Msg::Result(_)));
    assert!(!ben.shared().store.inbox("books", 0, 9).unwrap()[1].failed);
}

// ---------- the responder's checks ----------

#[tokio::test]
async fn a_hidden_agent_and_a_missing_one_get_the_same_not_found() {
    let (ben, anna, _l) = setup().await;
    let conn = conn_as(&anna, &ben).await;
    let hidden = error_of(ask(&conn, &request("01H", "tax", "secret", "hi")).await);
    let missing = error_of(ask(&conn, &request("01M", "tax", "nobody", "hi")).await);
    assert_eq!(hidden.code, ErrorCode::NotFound);
    assert_eq!((hidden.code, hidden.retry, hidden.retry_after), (missing.code, missing.retry, missing.retry_after));
    assert_eq!(inbox_count(&ben, "secret"), 0);

    // Through the outbox: rejected, with the sentence from the table.
    let m = send(&anna, "tax", "ben/secret", "hi");
    assert!(eventually(10, || state(&anna, &m.id) == "rejected").await);
    let (_, body) = api(&anna, Method::GET, &format!("/messages/{}", m.id), None).await;
    assert_eq!(body["error"], "not_found");
    assert_eq!(body["reason"], "Ben has no agent with that name that you can see.");
}

#[tokio::test]
async fn checks_in_order() {
    let (ben, anna, lookup) = setup().await;
    let conn = conn_as(&anna, &ben).await;

    let mut r = request("01A", "tax", "books", "hi");
    r.action = "calendar.add".into();
    let e = error_of(ask(&conn, &r).await);
    assert_eq!((e.code, e.id.as_deref()), (ErrorCode::UnknownAction, Some("01A")));

    let mut r = request("01B", "tax", "books", "hi");
    r.deadline = "2020-01-01T00:00:00Z".into();
    assert_eq!(error_of(ask(&conn, &r).await).code, ErrorCode::DeadlinePassed);

    let mut r = request("01C", "tax", "books", "hi");
    r.deadline = "tomorrow".into();
    assert_eq!(error_of(ask(&conn, &r).await).code, ErrorCode::BadRequest);

    let r = request("01D", "Not An Agent", "books", "hi");
    assert_eq!(error_of(ask(&conn, &r).await).code, ErrorCode::BadRequest);

    let r = request("01E", "tax", "books", &"x".repeat(16_385));
    assert_eq!(error_of(ask(&conn, &r).await).code, ErrorCode::TooLarge);
    let r = request("01F", "tax", "books", &"x".repeat(16_384));
    assert!(matches!(ask(&conn, &r).await, Msg::Result(_)), "16,384 bytes is the limit, not over it");

    // A missing field: bad_request, with the id echoed.
    let body = br#"{"v":1,"type":"request","id":"01G","from":"tax","to":"books","do":"message.send"}"#;
    let e = error_of(raw_exchange(&conn, &framed(body)).await.unwrap());
    assert_eq!((e.code, e.id.as_deref()), (ErrorCode::BadRequest, Some("01G")));

    // A device that is not a contact.
    let ep = raw_endpoint(&lookup).await;
    let stranger = raw_connect(&ep, ben.id()).await;
    raw_exchange(&stranger, &framed(&encode(&Msg::Hello(Hello::request())))).await;
    assert_eq!(error_of(ask(&stranger, &request("01H", "tax", "books", "hi")).await).code, ErrorCode::UnknownContact);

    assert_eq!(inbox_count(&ben, "books"), 1);
}

#[tokio::test]
async fn the_same_request_id_sent_twice_is_stored_once() {
    let (ben, anna, _l) = setup().await;
    let conn = conn_as(&anna, &ben).await;
    let r = request(&new_id(), "tax", "books", "once");
    assert!(matches!(ask(&conn, &r).await, Msg::Result(_)));
    assert!(matches!(ask(&conn, &r).await, Msg::Result(_)), "the stored outcome is returned");
    assert_eq!(inbox_count(&ben, "books"), 1);
}

#[tokio::test]
async fn a_known_request_gets_its_outcome_before_the_other_checks() {
    let (ben, anna, _l) = setup().await;
    let conn = conn_as(&anna, &ben).await;
    let r = request(&new_id(), "tax", "books", "delivered once");
    assert!(matches!(ask(&conn, &r).await, Msg::Result(_)));

    // Since then Ben hid the agent, and the retry comes after its deadline. It was delivered,
    // so the answer is still done, not not_found or deadline_passed.
    agents::set_visible(ben.shared(), "books", &anna.id().to_string(), false).unwrap();
    let mut retry = r.clone();
    retry.deadline = "2020-01-01T00:00:00Z".into();
    assert!(matches!(ask(&conn, &retry).await, Msg::Result(_)), "the stored outcome");
    assert_eq!(inbox_count(&ben, "books"), 1);

    // A new request meets the checks as before.
    assert_eq!(error_of(ask(&conn, &request(&new_id(), "tax", "books", "new")).await).code, ErrorCode::NotFound);
    // A bad frame is still bad, known id or not.
    let mut broken = r.clone();
    broken.deadline = "tomorrow".into();
    assert_eq!(error_of(ask(&conn, &broken).await).code, ErrorCode::BadRequest);
}

#[tokio::test]
async fn the_answer_is_lost_and_the_retry_is_stored_once() {
    let (ben, anna, _l) = setup().await;
    let id = new_id();
    // Anna sends the request and drops the connection before the result can arrive.
    let conn = conn_as(&anna, &ben).await;
    let (mut send_stream, _recv) = conn.open_bi().await.unwrap();
    klopf::proto::frame::write_frame(
        &mut send_stream,
        &encode(&Msg::Request(request(&id, "tax", "books", "lost answer"))),
    )
    .await
    .unwrap();
    send_stream.finish().unwrap();
    assert!(eventually(10, || inbox_count(&ben, "books") == 1).await, "Ben stored it");
    conn.close(0u32.into(), b"gone");

    // Anna's outbox never saw a result, so it sends the same frame again.
    anna.shared()
        .store
        .queue_message(
            &id,
            &ben.id().to_string(),
            "tax",
            "books",
            "lost answer",
            None,
            &klopf::daemon::linking::after(Duration::from_secs(3600)),
        )
        .unwrap();
    anna.shared().wake_outbox();
    assert!(eventually(10, || state(&anna, &id) == "done").await);
    assert_eq!(inbox_count(&ben, "books"), 1, "exactly one inbox entry");
}

#[tokio::test]
async fn a_message_past_its_deadline_ends_as_expired() {
    let (ben, anna, _l) = setup().await;
    let _ben_dir = stop(ben).await;
    let m = messages::send(anna.shared(), "tax", "ben/books", "too late", None, Some(Duration::from_secs(2)))
        .unwrap()
        .unwrap();
    assert!(eventually(30, || state(&anna, &m.id) == "expired").await);
    let (_, body) = api(&anna, Method::GET, &format!("/messages/{}", m.id), None).await;
    assert_eq!(body["reason"], text::GAVE_UP_AT_DEADLINE);
}

#[tokio::test]
async fn the_61st_request_in_a_minute_gets_busy() {
    let (ben, _anna, lookup) = setup().await;
    // Since Stage 2 a new connection from a device with the feature `grants` makes both sides
    // pull with `grants.list`, and a new contact gets the card at once; both count toward the
    // same limit. So the requests come from a contact of its own, a Stage 1 device without a
    // name, and only the requests below count.
    let ep = raw_endpoint(&lookup).await;
    let id = ep.id().to_string();
    ben.shared().store.start_knock(&id, klopf::store::LinkedVia::Address, None).unwrap();
    ben.shared().store.accept(&id, None).unwrap();
    agents::set_visible(ben.shared(), "books", &id, true).unwrap();
    let conn = raw_connect(&ep, ben.id()).await;
    let stage_1 = Hello { features: vec![], ..Hello::request() };
    assert!(matches!(raw_exchange(&conn, &framed(&encode(&Msg::Hello(stage_1)))).await, Some(Msg::Hello(_))));
    for i in 0..60 {
        let answer = ask(&conn, &request(&format!("r{i}"), "tax", "books", "x")).await;
        assert!(matches!(answer, Msg::Result(_)), "request {i}: {answer:?}");
    }
    let e = error_of(ask(&conn, &request("r60", "tax", "books", "x")).await);
    assert_eq!(e.code, ErrorCode::Busy);
    assert!(e.retry_after.is_some_and(|s| (1..=60).contains(&s)));
    assert_eq!(inbox_count(&ben, "books"), 60);
}

// ---------- local API ----------

#[tokio::test]
async fn sending_refuses_what_cannot_work() {
    let (ben, anna, lookup) = setup().await;
    let post = |body: serde_json::Value| api(&anna, Method::POST, "/messages", Some(body));
    let (s, _) = post(json!({ "from": "nobody", "to": "ben/books", "text": "x" })).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // The contact alone is the person (SPEC-UI, U6): "books" is no contact here.
    let (s, _) = post(json!({ "from": "tax", "to": "books", "text": "x" })).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = post(json!({ "from": "tax", "to": "ben/", "text": "x" })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = post(json!({ "from": "tax", "to": "carl/books", "text": "x" })).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = post(json!({ "from": "tax", "to": "ben/books", "text": "  " })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = post(json!({ "from": "tax", "to": "ben/books", "text": "x".repeat(16_385) })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // A contact that only knocked.
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Desk");
    klopf::daemon::linking::link(
        &anna.shared().clone(),
        klopf::proto::link::parse_target(&klopf::proto::link::address_text(carl.id())).unwrap(),
    )
    .await
    .unwrap();
    // Anna knocked, so she knows Carl only by his ID.
    let carl_ref = format!("{}/books", &carl.id().to_string()[..8]);
    let (s, body) = post(json!({ "from": "tax", "to": carl_ref, "text": "x" })).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(anna.shared().store.count_messages().unwrap(), 0);
    let _ = ben;
    carl.shutdown().await;
}

#[tokio::test]
async fn inbox_waits_and_counts_unread() {
    let (ben, anna, _l) = setup().await;
    // Nothing yet: an inbox call with wait returns when the message arrives.
    let waiting = {
        let port = ben.http_port();
        let token = api_token(&ben);
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            let r = klopf::client::local_http_client()
                .get(format!("http://127.0.0.1:{port}/api/inbox?agent=books&wait=30"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            (started.elapsed(), r.json::<serde_json::Value>().await.unwrap())
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    send(&anna, "tax", "ben/books", "first");
    let (took, body) = waiting.await.unwrap();
    assert!(took < Duration::from_secs(15), "returned on arrival, after {took:?}");
    assert_eq!(body[0]["text"], "first");

    // Fetched means read: the unread count and the cursor moved.
    let (_, status) = api(&ben, Method::GET, "/status", None).await;
    assert_eq!(status["unread"], 0);
    let (_, body) = api(&ben, Method::GET, "/inbox?agent=books", None).await;
    assert_eq!(body, json!([]), "not returned twice");

    let m = send(&anna, "tax", "ben/books", "second");
    assert!(eventually(10, || state(&anna, &m.id) == "done").await);
    let (_, status) = api(&ben, Method::GET, "/status", None).await;
    assert_eq!(status["unread"], 1);
    // An explicit cursor reads again from there.
    let (_, body) = api(&ben, Method::GET, "/inbox?agent=books&after=0", None).await;
    assert_eq!(body.as_array().unwrap().len(), 2);
    let (_, status) = api(&ben, Method::GET, "/status", None).await;
    assert_eq!(status["unread"], 0);

    let (s, _) = api(&ben, Method::GET, "/inbox?agent=nobody", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_cursor_survives_a_restart() {
    let (ben, anna, lookup) = setup().await;
    let m = send(&anna, "tax", "ben/books", "hello");
    assert!(eventually(10, || state(&anna, &m.id) == "done").await);
    let (_, body) = api(&ben, Method::GET, "/inbox?agent=books", None).await;
    assert_eq!(body.as_array().unwrap().len(), 1);
    let ben = restart(ben, &lookup).await;
    let (_, body) = api(&ben, Method::GET, "/inbox?agent=books", None).await;
    assert_eq!(body, json!([]), "a restart does not replay old messages");
}

// ---------- web UI ----------

#[tokio::test]
async fn activity_page() {
    let (ben, anna, _l) = setup().await;
    let (_, html) = page(&ben, "/activity").await;
    assert!(html.contains(text::NO_MESSAGES));

    let evil = "<script>alert('x')</script>\nsecond line, https://example.org/doc.";
    let m = send(&anna, "tax", "ben/books", evil);
    assert!(eventually(10, || state(&anna, &m.id) == "done").await);
    let rejected = send(&anna, "tax", "ben/secret", "x");
    assert!(eventually(10, || state(&anna, &rejected.id) == "rejected").await);

    let (_, html) = page(&anna, "/activity").await;
    assert!(html.contains("tax sent a message to ben/books"));
    assert!(html.contains(text::DELIVERED));
    assert!(html.contains("tax sent a message to ben/secret"));
    assert!(html.contains(text::NOT_DELIVERED));
    assert!(html.contains("Ben has no agent with that name that you can see."));

    let (_, html) = page(&ben, "/activity").await;
    assert!(html.contains("books received a message from anna/tax"));
    assert!(html.contains("Waiting for books to read it"));
    assert!(!html.contains("<script>alert"), "the text is not on the list");
    assert!(!html.contains("in-text"), "nor its link");

    // The full text, escaped, with its line break kept.
    let seq = ben.shared().store.inbox("books", 0, 10).unwrap()[0].seq;
    let (_, html) = page(&ben, &format!("/activity/{seq}")).await;
    assert!(html.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;\nsecond line"));
    assert!(!html.contains(evil));
    // A web address is a link, the text around it as written.
    assert!(html.contains(r#"second line, <a class="in-text" href="https://example.org/doc" target="_blank" rel="noopener noreferrer nofollow">https://example.org/doc</a>.</pre>"#));
    assert!(html.contains(&m.id));
    assert!(html.contains(&klopf::http::html::esc(text::UNTRUSTED_NOTE)));

    // Read by the agent.
    api(&ben, Method::GET, "/inbox?agent=books", None).await;
    let (_, html) = page(&ben, "/activity").await;
    assert!(html.contains(&format!(">{}<", text::READ)));
    assert!(!html.contains(text::MARK_AS_READ), "nothing waits");

    // Filters.
    let (_, html) = page(&anna, "/activity?agent=nobody").await;
    assert!(html.contains(text::NO_MATCHING_MESSAGES));
    let (_, html) = page(&anna, &format!("/activity?contact={}", ben.id())).await;
    assert!(html.contains("ben/books"));
}

#[tokio::test]
async fn the_person_marks_what_waits_for_an_agent_as_read() {
    let (ben, anna, _l) = setup().await;
    let inbox = || ben.shared().store.inbox("books", 0, 10).unwrap();
    let token = api_token(&ben);
    let unread = || ben.shared().store.unread().unwrap();
    for (i, t) in ["one", "two", "three"].iter().enumerate() {
        send(&anna, "tax", "ben/books", t);
        assert!(eventually(10, || inbox().len() == i + 1).await);
    }
    let (_, html) = page(&ben, "/activity").await;
    assert!(html.contains(&text::not_read_yet("books", 3)), "{html}");
    let (_, html) = page(&ben, "/activity?agent=other").await;
    assert!(!html.contains(text::MARK_AS_READ), "only the agent asked for");

    // The page showed two: the third came later and stays new.
    let upto = inbox()[1].inbox_pos.unwrap().to_string();
    let (status, html) =
        post_form(&ben, "/activity/read", &[("token", &token), ("agent", "books"), ("upto", &upto)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(&text::marked_as_read("books")) && html.contains(&text::not_read_yet("books", 1)), "{html}");
    assert_eq!(unread(), 1);
    let (_, items) = api(&ben, Method::GET, "/inbox?agent=books", None).await;
    assert_eq!(items.as_array().unwrap().len(), 1, "the agent gets the third only");

    // No token, an agent that does not exist, no number: nothing happens.
    send(&anna, "tax", "ben/books", "four");
    assert!(eventually(10, || unread() == 1).await);
    let (status, _) = post_form(&ben, "/activity/read", &[("agent", "books"), ("upto", "999999")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    post_form(&ben, "/activity/read", &[("token", &token), ("agent", "nobody"), ("upto", "9")]).await;
    post_form(&ben, "/activity/read", &[("token", &token), ("agent", "books"), ("upto", "x")]).await;
    assert_eq!(unread(), 1);
    post_form(&ben, "/activity/read", &[("token", &token), ("agent", "books"), ("upto", "999999")]).await;
    assert_eq!(unread(), 0);
    send(&anna, "tax", "ben/books", "five");
    assert!(eventually(10, || unread() == 1).await, "a number too high does not hide what comes next");

    // Deleted before it read: the count goes, and Activity says why.
    let (status, _) = api(&ben, Method::DELETE, "/agents/books", None).await;
    assert!(status.is_success());
    assert_eq!(unread(), 0);
    let (_, html) = page(&ben, "/activity").await;
    assert!(html.contains(&text::deleted_before_reading("books")) && !html.contains(text::MARK_AS_READ), "{html}");
}

#[tokio::test]
async fn a_message_and_its_reply_show_as_one_conversation_on_both_sides() {
    let (ben, anna, _l) = setup().await;
    let m = send(&anna, "tax", "ben/books", "Do you have the November receipts?\nAll of them.");
    assert!(eventually(10, || state(&anna, &m.id) == "done").await);
    let evil = "<b>Yes</b>, 14 receipts.";
    let reply = messages::send(ben.shared(), "books", "anna/tax", evil, Some(&m.id), None).unwrap().unwrap();
    assert!(eventually(10, || state(&ben, &reply.id) == "done").await);

    // A replyTo from another of Ben's agents names Anna's message, and links nothing.
    let conn = conn_as(&ben, &anna).await;
    let mut stray = request(&new_id(), "legal", "tax", "Me too.");
    stray.args["replyTo"] = m.id.clone().into();
    assert!(matches!(ask(&conn, &stray).await, Msg::Result(_)));

    let anna_seq = |id: &str| {
        let s = &anna.shared().store;
        s.outgoing(id)
            .unwrap()
            .map(|m| m.seq)
            .unwrap_or_else(|| s.inbox("tax", 0, 50).unwrap().into_iter().find(|x| x.id == id).unwrap().seq)
    };
    let (asked, answered, strayed) = (anna_seq(&m.id), anna_seq(&reply.id), anna_seq(&stray.id));

    // Anna, on her own message: the reply below, as a link, with the start of its text escaped.
    let (_, html) = page(&anna, &format!("/activity/{asked}")).await;
    assert!(html.contains(text::CONVERSATION));
    assert!(html.contains(text::THIS_MESSAGE));
    assert!(html.contains("Do you have the November receipts?…"), "the first line, marked as cut");
    assert!(html.contains("tax received a message from ben/books"));
    assert!(html.contains(&format!(r#"href="/activity/{answered}""#)));
    assert!(html.contains("&lt;b&gt;Yes&lt;/b&gt;, 14 receipts."));
    assert!(!html.contains(evil));
    assert!(!html.contains(&format!(r#"href="/activity/{strayed}""#)), "another agent's reply is not part of it");

    // On the reply: "Reply to" links back.
    let (_, html) = page(&anna, &format!("/activity/{answered}")).await;
    assert!(html.contains(&format!(r#"<a href="/activity/{asked}"><code>{}</code></a>"#, m.id)));

    // The stray one shows the bare ID and no conversation.
    let (_, html) = page(&anna, &format!("/activity/{strayed}")).await;
    assert!(html.contains(&format!("<code>{}</code>", m.id)));
    assert!(!html.contains(&format!(r#"<a href="/activity/{asked}">"#)));
    assert!(!html.contains(text::CONVERSATION));

    // The list: one row for the conversation, opening its newest message, and one for the stray.
    let (_, html) = page(&anna, "/activity").await;
    assert_eq!(html.matches(r#"<li class="row">"#).count(), 2);
    assert!(html.contains(r#"<strong>tax and ben/books</strong> <span class="count">2 messages</span>"#));
    assert!(html.contains(&format!(r#"href="/activity/{strayed}""#)));
    assert!(html.contains(&format!(r#"href="/activity/{answered}""#)));
    assert!(!html.contains(&format!(r#"href="/activity/{asked}""#)), "the older message is inside the conversation");
    assert!(!html.contains(evil));

    // Ben sees the same conversation from his side.
    let ben_seq = ben.shared().store.inbox("books", 0, 10).unwrap()[0].seq;
    let (_, html) = page(&ben, &format!("/activity/{ben_seq}")).await;
    assert!(html.contains(text::CONVERSATION));
    assert!(html.contains("books received a message from anna/tax"));
    assert!(html.contains("books sent a message to anna/tax"));
}

#[tokio::test]
async fn waiting_label_while_the_peer_is_offline() {
    let (ben, anna, _l) = setup().await;
    let _dir = stop(ben).await;
    send(&anna, "tax", "ben/books", "hello?");
    let (_, html) = page(&anna, "/activity").await;
    assert!(html.contains("Waiting. Ben&#39;s computer is offline."));
}
