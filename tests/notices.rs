//! SPEC-STAGE3, M15 notices. Every test daemon records its notices with a test double in
//! place of the system call: each recorded call is the program and its arguments, as the
//! daemon would start them without a shell.

mod common;

use std::time::Duration;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{agents, messages},
    proto::msg::now,
    store::ALL,
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// Ben with `dev`, Anna with `review`, each visible to the other.
async fn setup() -> (TestDaemon, TestDaemon, MemoryLookup) {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "dev", "").unwrap().unwrap();
    agents::set_visibility(ben.shared(), "dev", &[ALL.into()]).unwrap();
    agents::add(anna.shared(), "review", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "review", &[ALL.into()]).unwrap();
    (ben, anna, lookup)
}

fn notices(d: &TestDaemon) -> Vec<Vec<String>> {
    d.shared().notices.recorded()
}

/// The sentence of each recorded call: its last argument.
fn sentences(d: &TestDaemon) -> Vec<String> {
    notices(d).into_iter().map(|call| call.last().cloned().unwrap_or_default()).collect()
}

async fn level(d: &TestDaemon, agent: &str, body: serde_json::Value) {
    let (status, _) = api(d, Method::PUT, &format!("/agents/{agent}/on-message"), Some(body)).await;
    assert_eq!(status, StatusCode::OK);
}

async fn send(from: &TestDaemon, from_agent: &str, to: &str, text: &str) {
    let m = messages::send(from.shared(), from_agent, to, text, None, None).unwrap().unwrap();
    assert!(
        eventually(15, || from.shared().store.outgoing(&m.id).unwrap().is_some_and(|m| m.state == "done")).await,
        "delivered"
    );
}

/// `from` knocks at `to` with its address.
async fn knock(from: &TestDaemon, to: &TestDaemon) {
    let target = klopf::proto::link::parse_target(&klopf::proto::link::address_text(to.id())).unwrap();
    klopf::daemon::linking::link(from.shared(), target).await.unwrap();
}

/// Waits a little for notices that should not come.
async fn quiet() {
    tokio::time::sleep(Duration::from_millis(700)).await;
}

const MARKER: &str = "MARKER-7f3a secret plans";

// ---------- security first ----------

/// A contact's name with quotes, a backslash and a line break arrives reduced, and the
/// call's script text is the same for every sentence: only the last argument changes.
#[tokio::test]
async fn a_hostile_contact_name_arrives_reduced() {
    let (ben, anna, lookup) = setup().await;
    let ben_id = ben.id().to_string();
    let hostile = "Be\"n\\ end run\n\"; do shell script \"touch /tmp/x\" --";
    assert!(anna.shared().store.set_nickname(&ben_id, Some(hostile)).unwrap());
    level(&anna, "review", json!({ "level": "notify" })).await;
    send(&ben, "dev", "anna/review", MARKER).await;
    assert!(eventually(5, || notices(&anna).len() == 1).await);
    let call = &notices(&anna)[0];
    let sentence = call.last().unwrap();
    assert!(sentence.starts_with("review has a new message from ") && sentence.ends_with('.'), "{sentence}");
    let name = &sentence["review has a new message from ".len()..sentence.len() - 1];
    assert!(name.chars().count() <= 32, "{name}");
    assert!(name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_'), "reduced: {name:?}");
    assert!(!call.iter().any(|a| a.contains(MARKER)), "no message text in the call");

    // A second sentence: everything before it is the same.
    let knock_from = start(&lookup).await;
    set_up(&knock_from, "Carl", "Desk");
    knock(&knock_from, &anna).await;
    assert!(eventually(15, || notices(&anna).len() == 2).await);
    let other = &notices(&anna)[1];
    assert_eq!(other.last().unwrap(), "Someone is knocking.");
    assert_eq!(call[..call.len() - 1], other[..other.len() - 1], "the same script for every sentence");
}

/// A name of nothing but punctuation becomes "a contact".
#[tokio::test]
async fn a_name_with_nothing_left_is_a_contact() {
    let (ben, anna, _l) = setup().await;
    anna.shared().store.set_nickname(&ben.id().to_string(), Some("\"\\\n!?")).unwrap();
    level(&anna, "review", json!({ "level": "notify" })).await;
    send(&ben, "dev", "anna/review", "hi").await;
    assert!(eventually(5, || notices(&anna).len() == 1).await);
    assert_eq!(sentences(&anna), ["review has a new message from a contact."]);
}

// ---------- levels ----------

/// "Notify me": one notice without the message text. More within the minute are merged.
#[tokio::test]
async fn notify_gives_one_notice_without_the_text() {
    let (ben, anna, _l) = setup().await;
    level(&anna, "review", json!({ "level": "notify" })).await;
    send(&ben, "dev", "anna/review", MARKER).await;
    assert!(eventually(5, || notices(&anna).len() == 1).await);
    assert_eq!(sentences(&anna), ["review has a new message from Ben."]);
    assert!(!notices(&anna).concat().iter().any(|a| a.contains("MARKER")));
    // Within the minute: merged, not shown yet.
    send(&ben, "dev", "anna/review", "two").await;
    send(&ben, "dev", "anna/review", "three").await;
    quiet().await;
    assert_eq!(notices(&anna).len(), 1, "one notice per agent in a minute");
    assert_eq!(anna.shared().notices.pending(), 1, "the two wait as one merged notice");
}

/// "Nothing" gives none, as before.
#[tokio::test]
async fn nothing_gives_no_notice() {
    let (ben, anna, _l) = setup().await;
    send(&ben, "dev", "anna/review", "hi").await;
    quiet().await;
    assert!(notices(&anna).is_empty());
}

/// With "Run a command", a sender who may not start it gives a notice that says why.
#[tokio::test]
async fn a_command_for_someone_else_gives_a_notice() {
    let (ben, anna, _l) = setup().await;
    level(
        &anna,
        "review",
        json!({ "level": "command", "command": ["/usr/bin/true"], "triggers": { "own": true, "contacts": [] } }),
    )
    .await;
    send(&ben, "dev", "anna/review", "hi").await;
    // The changed command takes the first notice; the next comes 5 seconds later.
    assert!(eventually(10, || notices(&anna).len() == 2).await);
    assert_eq!(
        sentences(&anna),
        [
            "The command of review was changed.",
            "review has a new message from Ben. Its command did not start: Ben is not verified with a PIN."
        ]
    );
}

/// Verified, but not chosen under "Started by": the notice says so.
#[tokio::test]
async fn a_verified_sender_not_chosen_is_named() {
    let (ben, anna, _l) = setup().await;
    anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    level(
        &anna,
        "review",
        json!({ "level": "command", "command": ["/usr/bin/true"], "triggers": { "own": true, "contacts": [] } }),
    )
    .await;
    send(&ben, "dev", "anna/review", "hi").await;
    assert!(eventually(10, || notices(&anna).len() == 2).await);
    assert_eq!(
        sentences(&anna)[1],
        "review has a new message from Ben. Its command did not start: Ben is not chosen under Started by."
    );
}

/// Chosen and verified, but the brake paused the command: the notice says so.
#[tokio::test]
async fn a_paused_command_is_named() {
    let (ben, anna, _l) = setup().await;
    anna.shared().store.set_verified(&ben.id().to_string(), &now()).unwrap();
    level(
        &anna,
        "review",
        json!({ "level": "command", "command": ["/usr/bin/true"], "triggers": { "own": true, "contacts": ["Ben"] } }),
    )
    .await;
    assert!(anna.shared().store.pause_command("review", 60).unwrap());
    send(&ben, "dev", "anna/review", "hi").await;
    assert!(eventually(10, || sentences(&anna).iter().any(|s| s.starts_with("review has a new message"))).await);
    let last = sentences(&anna).into_iter().rfind(|s| s.starts_with("review has a new message")).unwrap();
    assert_eq!(last, "review has a new message from Ben. Its command did not start: the command is paused.");
}

/// With "Run a command", a sender who may start it gives no notice: the command starts
/// (tests/runs.rs). Only the notice about the changed command comes.
#[tokio::test]
async fn a_command_for_its_trigger_gives_no_notice() {
    let (ben, anna, _l) = setup().await;
    let ben_id = ben.id().to_string();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    level(
        &anna,
        "review",
        json!({ "level": "command", "command": ["/usr/bin/true"], "triggers": { "own": true, "contacts": ["Ben"] } }),
    )
    .await;
    send(&ben, "dev", "anna/review", "hi").await;
    quiet().await;
    assert_eq!(sentences(&anna), ["The command of review was changed."]);
}

/// No level acts while a waiting inbox call of the agent is open: the call gets the message.
#[tokio::test]
async fn a_waiting_inbox_call_takes_the_message() {
    let (ben, anna, _l) = setup().await;
    level(&anna, "review", json!({ "level": "notify" })).await;
    let shared = anna.shared().clone();
    let reader = tokio::spawn(async move { klopf::http::api::read_inbox(&shared, "review", None, 30).await.unwrap() });
    assert!(eventually(5, || anna.shared().waiting_inbox_calls("review") == 1).await);
    send(&ben, "dev", "anna/review", "for the reader").await;
    let got = reader.await.unwrap();
    assert_eq!(got.len(), 1);
    quiet().await;
    assert!(notices(&anna).is_empty(), "the reader has it, no notice");
    assert_eq!(anna.shared().waiting_inbox_calls("review"), 0);
}

// ---------- things that wait for the person ----------

/// A held outgoing message gives "A message waits for your OK." With the switch off,
/// nothing that waits gives a notice.
#[tokio::test]
async fn things_that_wait_follow_the_switch() {
    let (_ben, anna, _l) = setup().await;
    let (status, s) = api(&anna, Method::GET, "/settings", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((s["notifyWaiting"].as_bool(), s["notices"].as_bool()), (Some(true), Some(true)));

    let ben = contact_of(&anna, &_ben).unwrap();
    anna.shared().store.set_hold_outgoing(&ben.device_id, true).unwrap();
    messages::send(anna.shared(), "review", "ben/dev", "held one", None, None).unwrap().unwrap();
    assert!(eventually(5, || notices(&anna).len() == 1).await);
    assert_eq!(sentences(&anna), ["A message waits for your OK."]);

    let (status, s) = api(&anna, Method::PUT, "/settings", Some(json!({ "notifyWaiting": false }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s["notifyWaiting"], false);
    // After the 5 seconds between notices, so that only the switch can keep it back.
    tokio::time::sleep(Duration::from_secs(5)).await;
    messages::send(anna.shared(), "review", "ben/dev", "held two", None, None).unwrap().unwrap();
    quiet().await;
    assert_eq!(notices(&anna).len(), 1);
    assert_eq!(anna.shared().notices.pending(), 0, "dropped, not waiting");
}

/// Someone knocks: "Someone is knocking."
#[tokio::test]
async fn a_knock_gives_a_notice() {
    let lookup = MemoryLookup::new();
    let anna = start(&lookup).await;
    set_up(&anna, "Anna", "Laptop");
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Desk");
    knock(&carl, &anna).await;
    assert!(eventually(15, || notices(&anna).len() == 1).await);
    assert_eq!(sentences(&anna), ["Someone is knocking."]);
}

/// An ask for a folder arrives: "Ben asks for a folder."
#[tokio::test]
async fn an_ask_for_a_folder_gives_a_notice() {
    let (ben, anna, _l) = setup().await;
    klopf::daemon::asks::ask(ben.shared(), "dev", "anna/review", "the reports").unwrap().unwrap();
    assert!(eventually(15, || notices(&anna).len() == 1).await);
    assert_eq!(sentences(&anna), ["Ben asks for a folder."]);
}

/// The settings page: the switch, saved over the form.
#[tokio::test]
async fn the_switch_under_advanced() {
    let (_ben, anna, _l) = setup().await;
    let (_, body) = page(&anna, "/advanced").await;
    assert!(body.contains("Tell me when something waits for me"), "the switch is under Advanced");
    let token = api_token(&anna);
    let (status, _) = post_form(&anna, "/settings/notify-waiting", &[("token", &token)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!anna.shared().store.flag(klopf::store::keys::NOTIFY_WAITING).unwrap());
    post_form(&anna, "/settings/notify-waiting", &[("token", &token), ("notify_waiting", "1")]).await;
    assert!(anna.shared().store.flag(klopf::store::keys::NOTIFY_WAITING).unwrap());
}
