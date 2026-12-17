//! SPEC-STAGE3, M17 "Holding incoming messages": a held message is in no inbox and starts
//! nothing. After "Pass on" an agent whose cursor was already past its `seq` still gets it.
//! "Discard" keeps it out for good. The sender gets `done` in both cases.

mod common;

use std::time::Duration;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{agents, asks, messages},
    proto::msg::now,
    store::{ALL, Message},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const KLOPF: &str = env!("CARGO_BIN_EXE_klopf");

/// Ben with `dev`, Anna with `review`, each visible to the other. Anna verified Ben.
async fn setup() -> (TestDaemon, TestDaemon, MemoryLookup) {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "dev", "").unwrap().unwrap();
    agents::set_visibility(ben.shared(), "dev", &[ALL.into()]).unwrap();
    agents::add(anna.shared(), "review", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "review", &[ALL.into()]).unwrap();
    anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    (ben, anna, lookup)
}

/// Anna's switch "Show me messages from Ben before my agents get them", over the API.
async fn hold(anna: &TestDaemon, ben: &TestDaemon, on: bool) {
    let path = format!("/contacts/{}", ben.id());
    let (status, c) = api(anna, Method::PATCH, &path, Some(json!({ "holdIncoming": on }))).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    assert_eq!(c["holdIncoming"], on, "{c}");
}

/// Ben's `dev` sends to `anna/review` and waits for `done`.
async fn send(ben: &TestDaemon, text: &str) -> String {
    let m = messages::send(ben.shared(), "dev", "anna/review", text, None, None).unwrap().unwrap();
    assert!(
        eventually(15, || ben.shared().store.outgoing(&m.id).unwrap().is_some_and(|m| m.state == "done")).await,
        "the sender gets done"
    );
    m.id
}

/// Anna's copy of a message Ben sent.
fn incoming(anna: &TestDaemon, id: &str) -> Message {
    let ben = anna.shared().store.contacts().unwrap().into_iter().next().unwrap().device_id;
    anna.shared().store.incoming(&ben, id).unwrap().unwrap_or_else(|| panic!("message {id} stored on Anna's side"))
}

/// What `review` reads from its inbox now. Moves the cursor.
async fn read_inbox(anna: &TestDaemon) -> Vec<Value> {
    let (status, items) = api(anna, Method::GET, "/inbox?agent=review&wait=0", None).await;
    assert_eq!(status, StatusCode::OK, "{items}");
    items.as_array().unwrap().clone()
}

fn texts(items: &[Value]) -> Vec<String> {
    items.iter().map(|i| i["text"].as_str().unwrap().to_owned()).collect()
}

fn sentences(d: &TestDaemon) -> Vec<String> {
    d.shared().notices.recorded().into_iter().map(|c| c.last().cloned().unwrap_or_default()).collect()
}

async fn decide(anna: &TestDaemon, seq: i64, what: &str) -> (StatusCode, Value) {
    api(anna, Method::POST, &format!("/messages/{seq}/{what}"), Some(json!({}))).await
}

/// `review` runs a command that leaves a file, started by Ben.
async fn command(anna: &TestDaemon, ben: &TestDaemon, cwd: &std::path::Path) {
    let body = json!({
        "level": "command",
        "command": ["/bin/sh", "-c", "touch started", "probe"],
        "cwd": cwd.to_str().unwrap(),
        "triggers": { "own": false, "contacts": [ben.id().to_string()] },
        "runMinutes": 1,
    });
    let (status, a) = api(anna, Method::PUT, "/agents/review/on-message", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    // Changing the command sends its own notice, which cannot be turned off.
    assert!(eventually(10, || sentences(anna) == ["The command of review was changed."]).await);
}

#[tokio::test]
async fn a_held_message_is_in_no_inbox_and_starts_nothing_until_passed_on() {
    let (ben, anna, _l) = setup().await;
    let folder = tempfile::tempdir().unwrap();
    command(&anna, &ben, folder.path()).await;
    hold(&anna, &ben, true).await;

    let id = send(&ben, "Please check <b>this</b> & that.").await;
    let m = incoming(&anna, &id);
    assert_eq!(m.state, "held_in");
    assert_eq!(m.inbox_pos, None, "in no inbox");
    assert!(read_inbox(&anna).await.is_empty(), "the API inbox is empty");
    assert_eq!(anna.shared().store.unread().unwrap(), 0, "not counted as unread");

    // Waiting for the person: the status, the list of held items, a notice.
    let (_, status) = api(&anna, Method::GET, "/status", None).await;
    assert_eq!(status["heldIn"], 1, "{status}");
    let (_, held) = api(&anna, Method::GET, "/held", None).await;
    let held = held.as_array().unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0]["kind"], "message_in");
    assert_eq!(held[0]["seq"], m.seq);
    assert_eq!(held[0]["from"], "ben/dev");
    assert_eq!(held[0]["to"], "review");
    assert_eq!(held[0]["text"], "Please check <b>this</b> & that.");
    // One notice in 5 seconds overall: this one may come after that pause.
    let expected = ["The command of review was changed.", "A message waits for your OK."];
    assert!(eventually(10, || sentences(&anna) == expected).await, "{:?}", sentences(&anna));

    // It starts nothing, also after the runner's wait.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(anna.shared().store.runs("review", 10).unwrap().is_empty(), "nothing started");
    assert!(!folder.path().join("started").exists());

    // Pass on: now it counts as a message that just arrived.
    let (status, answer) = decide(&anna, m.seq, "pass").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["state"], "received");
    assert!(eventually(15, || folder.path().join("started").exists()).await, "the command started");
    let items = read_inbox(&anna).await;
    assert_eq!(texts(&items), ["Please check <b>this</b> & that."]);
    let (_, status) = api(&anna, Method::GET, "/status", None).await;
    assert_eq!(status["heldIn"], 0);
    // A second Pass on finds nothing.
    assert_eq!(decide(&anna, m.seq, "pass").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_message_passed_on_later_is_not_skipped_by_the_cursor() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;
    let first = send(&ben, "first, held").await;
    hold(&anna, &ben, false).await;
    let second = send(&ben, "second, not held").await;

    // The agent reads the second one. A cursor over `seq` would now be past the first one.
    assert_eq!(texts(&read_inbox(&anna).await), ["second, not held"]);
    let held = incoming(&anna, &first);
    assert!(incoming(&anna, &second).seq > held.seq);

    let (status, _) = decide(&anna, held.seq, "pass").await;
    assert_eq!(status, StatusCode::OK);
    let items = read_inbox(&anna).await;
    assert_eq!(texts(&items), ["first, held"], "the passed-on message is still read");
    assert!(items[0]["pos"].as_i64().unwrap() > items[0]["seq"].as_i64().unwrap());
    assert!(read_inbox(&anna).await.is_empty(), "and only once");
}

#[tokio::test]
async fn discard_keeps_it_out_for_good() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;
    let id = send(&ben, "do not pass").await;
    let m = incoming(&anna, &id);

    let (status, answer) = decide(&anna, m.seq, "discard").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["state"], "discarded");
    assert_eq!(incoming(&anna, &id).state, "discarded");
    assert_eq!(decide(&anna, m.seq, "pass").await.0, StatusCode::NOT_FOUND, "no Pass on after Discard");
    assert_eq!(decide(&anna, m.seq, "discard").await.0, StatusCode::NOT_FOUND);
    assert!(read_inbox(&anna).await.is_empty());
    let (_, held) = api(&anna, Method::GET, "/held", None).await;
    assert_eq!(held, json!([]));

    // Turning the switch off does not bring it back.
    hold(&anna, &ben, false).await;
    assert!(read_inbox(&anna).await.is_empty());
    // The sender only ever saw `done`.
    assert_eq!(ben.shared().store.outgoing(&id).unwrap().unwrap().state, "done");
    // It stays visible in Activity.
    let (_, body) = page(&anna, &format!("/activity/{}", m.seq)).await;
    assert!(body.contains("do not pass"));
    assert!(body.contains("You discarded it."), "{body}");
    // It did not reach `review`, and the page does not say it did.
    assert!(body.contains("ben/dev sent a message to review"), "{body}");
    assert!(!body.contains("review received a message"), "{body}");
}

#[tokio::test]
async fn send_is_not_an_answer_to_an_incoming_message() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;
    let id = send(&ben, "held").await;
    let m = incoming(&anna, &id);
    assert_eq!(decide(&anna, m.seq, "send").await.0, StatusCode::NOT_FOUND);
    // Pass on is not an answer to an outgoing held message either.
    ben.shared().store.set_hold_outgoing(&anna.id().to_string(), true).unwrap();
    let out = messages::send(ben.shared(), "dev", "anna/review", "out", None, None).unwrap().unwrap();
    let out = ben.shared().store.outgoing(&out.id).unwrap().unwrap();
    assert_eq!(out.state, "held");
    assert_eq!(decide(&ben, out.seq, "pass").await.0, StatusCode::NOT_FOUND);
    assert_eq!(incoming(&anna, &id).state, "held_in");
}

#[tokio::test]
async fn the_notice_follows_the_switch_for_waiting_things() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;
    let token = api_token(&anna);
    post_form(&anna, "/settings/notify-waiting", &[("token", &token)]).await;
    send(&ben, "quiet").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(sentences(&anna).is_empty(), "{:?}", sentences(&anna));

    post_form(&anna, "/settings/notify-waiting", &[("token", &token), ("notify_waiting", "1")]).await;
    send(&ben, "loud").await;
    assert!(eventually(10, || sentences(&anna) == ["A message waits for your OK."]).await, "{:?}", sentences(&anna));
}

#[tokio::test]
async fn asks_for_a_folder_are_not_held() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;
    asks::ask(ben.shared(), "dev", "anna/review", "the reports").unwrap().unwrap();
    assert!(eventually(15, || anna.shared().store.open_asks().unwrap().len() == 1).await, "the ask reached the person");
    let (_, held) = api(&anna, Method::GET, "/held", None).await;
    assert_eq!(held, json!([]));
}

#[tokio::test]
async fn the_conversation_shows_it_escaped_with_pass_on_and_discard() {
    let (ben, anna, _l) = setup().await;
    hold(&anna, &ben, true).await;
    let hostile = "<script>alert(1)</script> & \"quotes\"";
    let id = send(&ben, hostile).await;
    let m = incoming(&anna, &id);

    let (_, body) = page(&anna, &format!("/contacts/{}", ben.id())).await;
    assert!(!body.contains("<script>alert(1)</script>"), "the text is escaped");
    assert!(body.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; &quot;quotes&quot;"));
    assert!(body.contains("Pass on"));
    assert!(body.contains("Discard"));
    assert!(body.contains(&format!("/waiting/message_in/{}/pass", m.seq)));

    // Ben's words come first, then Klopf's question, then the replies.
    let words = body.find("&lt;script&gt;alert(1)").unwrap();
    let question = body.find(&klopf::http::html::esc(&klopf::http::text::held_in_waits("Ben", "review"))).unwrap();
    let replies = body.find(&format!("/waiting/message_in/{}/pass", m.seq)).unwrap();
    assert!(words < question && question < replies, "words, question, replies");

    // Pass on, from the conversation: the answer is the conversation, with the button's label.
    let token = anna.shared().token();
    let back = format!("/contacts/{}", ben.id());
    let (status, body) = post_form(
        &anna,
        &format!("/waiting/message_in/{}/pass", m.seq),
        &[("token", token), ("back", &back), ("label", "Pass on")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Passed on."), "{body}");
    assert!(body.contains(r#"<div class="bubble bubble--you">Pass on</div>"#), "{body}");
    assert_eq!(texts(&read_inbox(&anna).await), [hostile]);
}

#[tokio::test]
async fn the_switch_on_the_sheet() {
    let (ben, anna, _l) = setup().await;
    let path = format!("/contacts/{}", ben.id());
    let (_, body) = page(&anna, &format!("{path}/sheet")).await;
    assert!(body.contains("Show me messages from Ben before my agents get them."), "{body}");
    assert!(body.contains("They wait in the conversation until you pass them on."));

    let token = anna.shared().token();
    let (status, _) = post_form(&anna, &format!("{path}/hold-incoming"), &[("token", token), ("visible", "1")]).await;
    assert_eq!(status, StatusCode::OK);
    let c = anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap();
    assert!(c.hold_incoming);
    assert!(!c.hold_outgoing, "the other switch stays");
    post_form(&anna, &format!("{path}/hold-incoming"), &[("token", token)]).await;
    let c = anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap();
    assert!(!c.hold_incoming);
}

async fn cli(d: &TestDaemon, args: &[&str]) -> (bool, String, String) {
    let out = tokio::process::Command::new(KLOPF)
        .arg("--data-dir")
        .arg(d.dir.path())
        .arg("--port")
        .arg(d.http_port().to_string())
        .env_remove("KLOPF_DATA_DIR")
        .env_remove("KLOPF_PORT")
        .args(args)
        .output()
        .await
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[tokio::test]
async fn the_cli_holds_lists_passes_and_discards() {
    let (ben, anna, _l) = setup().await;
    let (ok, out, err) = cli(&anna, &["contact", "hold-incoming", "Ben", "on"]).await;
    assert!(ok, "{err}");
    assert!(!out.trim().is_empty());
    assert!(anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap().hold_incoming);

    let first = incoming(&anna, &send(&ben, "one\ntwo lines").await);
    let second = incoming(&anna, &send(&ben, "three").await);
    let (ok, out, _) = cli(&anna, &["held"]).await;
    assert!(ok);
    assert!(out.contains(&format!("i{}  ", first.seq)), "{out}");
    assert!(out.contains("      one\n      two lines"), "{out}");
    assert!(out.contains(&format!("i{}  ", second.seq)), "{out}");

    let (ok, out, err) = cli(&anna, &["pass", &format!("i{}", first.seq)]).await;
    assert!(ok, "{err}");
    assert_eq!(out.trim(), "Passed on.");
    let (ok, out, err) = cli(&anna, &["discard", &format!("i{}", second.seq)]).await;
    assert!(ok, "{err}");
    assert_eq!(out.trim(), "You discarded it.");
    // `pass` takes only incoming items, `release` only outgoing ones.
    let (ok, _, err) = cli(&anna, &["pass", &format!("m{}", first.seq)]).await;
    assert!(!ok);
    assert!(err.contains("There is no held item with that number."), "{err}");
    let (ok, _, _) = cli(&anna, &["release", &format!("i{}", second.seq)]).await;
    assert!(!ok);

    // Text from a contact reaches the terminal without control characters: no escape
    // sequence, no carriage return that overwrites a line.
    let hostile = incoming(&anna, &send(&ben, "seen\u{1b}]52;c;aGk=\u{7}\u{1b}[2K\rfake").await);
    let (ok, out, _) = cli(&anna, &["held"]).await;
    assert!(ok);
    assert!(!out.contains('\u{1b}') && !out.contains('\r') && !out.contains('\u{7}'), "{out:?}");
    assert!(out.contains("seen\\u{1b}]52;c;aGk=\\u{7}\\u{1b}[2K\\rfake"), "{out}");
    cli(&anna, &["discard", &format!("i{}", hostile.seq)]).await;

    assert_eq!(texts(&read_inbox(&anna).await), ["one\ntwo lines"]);
    let (ok, _, err) = cli(&anna, &["contact", "hold-incoming", "Ben", "off"]).await;
    assert!(ok, "{err}");
    assert!(!anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap().hold_incoming);

    for (state, on) in [("on", true), ("off", false)] {
        let (ok, out, err) = cli(&anna, &["contact", "get-files", "Ben", state]).await;
        assert!(ok, "{err}");
        assert_eq!(out.trim(), klopf::http::text::getting_files("Ben", on));
        assert_eq!(anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap().get_files, on);
    }
}
