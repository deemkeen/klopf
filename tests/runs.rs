//! SPEC-STAGE3, M16 "Run a command": the runner's seven rules, triggers and brakes. The
//! commands are small shell scripts given as a list of arguments, run in a temporary folder.
//! Test daemons wait 300 ms before a start and count a "minute" of the time limit as one
//! second, unless a test sets its own times.

mod common;

use std::time::Duration;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{agents, messages, runner},
    proto::msg::now,
    store::{ALL, Run, RunReason, RunResult},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

const MARKER: &str = "MARKER-c41b secret plans";
/// Anna's name for Ben: it must not reach the command either.
const BEN_NICKNAME: &str = "Zebulon-Q7";

/// Ben with `dev`, Anna with `review`, each visible to the other. Anna verified Ben.
async fn setup() -> (TestDaemon, TestDaemon, MemoryLookup) {
    let (ben, anna, lookup) = start_pair().await;
    prepare(&ben, &anna).await;
    (ben, anna, lookup)
}

async fn prepare(ben: &TestDaemon, anna: &TestDaemon) {
    set_up(ben, "Ben", "Office Mac");
    set_up(anna, "Anna", "Laptop");
    link_by_invite(ben, anna).await;
    agents::add(ben.shared(), "dev", "").unwrap().unwrap();
    agents::set_visibility(ben.shared(), "dev", &[ALL.into()]).unwrap();
    agents::add(anna.shared(), "review", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "review", &[ALL.into()]).unwrap();
    let ben_id = ben.id().to_string();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    anna.shared().store.set_nickname(&ben_id, Some(BEN_NICKNAME)).unwrap();
}

/// Sets `review`'s command: `/bin/sh -c <script>`, run in `cwd`, started by Ben.
async fn command(anna: &TestDaemon, script: &str, cwd: &std::path::Path, minutes: u32) {
    let body = json!({
        "level": "command",
        "command": ["/bin/sh", "-c", script, "probe"],
        "cwd": cwd.to_str().unwrap(),
        "triggers": { "own": true, "contacts": [BEN_NICKNAME] },
        "runMinutes": minutes,
    });
    let (status, a) = api(anna, Method::PUT, "/agents/review/on-message", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{a}");
}

async fn send(from: &TestDaemon, to: &str, text: &str) -> String {
    send_reply(from, to, text, None).await
}

async fn send_reply(from: &TestDaemon, to: &str, text: &str, reply_to: Option<&str>) -> String {
    let m = messages::send(from.shared(), "dev", to, text, reply_to, None).unwrap().unwrap();
    assert!(
        eventually(15, || from.shared().store.outgoing(&m.id).unwrap().is_some_and(|m| m.state == "done")).await,
        "delivered"
    );
    m.id
}

fn runs(d: &TestDaemon) -> Vec<Run> {
    d.shared().store.runs("review", 100).unwrap()
}

fn ended(d: &TestDaemon) -> Vec<Run> {
    runs(d).into_iter().filter(|r| r.result.is_some()).collect()
}

fn sentences(d: &TestDaemon) -> Vec<String> {
    d.shared().notices.recorded().into_iter().map(|c| c.last().cloned().unwrap_or_default()).collect()
}

async fn quiet(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// Messages in `review`'s inbox that it has not fetched.
fn unread(d: &TestDaemon) -> usize {
    d.shared().store.unread_senders("review").unwrap().len()
}

// ---------- security first: no text in the command ----------

/// The command writes its arguments, its folder, its environment and its standard input to
/// a file. A message with a marker text arrives. Neither the marker, nor the sender's name,
/// nor its device ID is in that file. The environment is the daemon's own plus
/// `KLOPF_AGENT` and `KLOPF_NEW`, nothing else.
#[tokio::test]
async fn no_text_of_a_message_reaches_the_command() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("probe.txt");
    let script = format!(
        r#"{{ printf 'ARG:%s\n' "$0" "$@"; echo "PWD:$(pwd -P)"; env; echo STDIN-START; cat; echo STDIN-END; }} > '{}'"#,
        out.display()
    );
    command(&anna, &script, work.path(), 1).await;
    send(&ben, "anna/review", MARKER).await;
    assert!(eventually(10, || ended(&anna).len() == 1).await, "one run");
    let run = &runs(&anna)[0];
    assert_eq!(run.result.as_deref(), Some("ok"));
    assert_eq!((run.reason.as_str(), run.started_by.as_str(), run.new_count), ("message", &*ben.id().to_string(), 1));

    let probe = std::fs::read_to_string(&out).unwrap();
    assert!(!probe.contains("MARKER"), "no message text: {probe}");
    assert!(!probe.contains(BEN_NICKNAME), "no sender name");
    assert!(!probe.contains(&ben.id().to_string()), "no device ID");
    assert!(!probe.contains(&ben.id().fmt_short().to_string()), "no short device ID");
    let args: Vec<&str> = probe.lines().filter_map(|l| l.strip_prefix("ARG:")).collect();
    assert_eq!(args, ["probe"], "only the arguments the person set");
    let real = work.path().canonicalize().unwrap();
    assert!(probe.contains(&format!("PWD:{}", real.display())), "runs in its folder");
    // The environment is the daemon's own, here this test's, plus the two.
    let mut env_now: Vec<String> = probe
        .lines()
        .filter(|l| l.contains('=') && !l.starts_with("ARG:") && !l.starts_with("PWD:"))
        .map(str::to_owned)
        .collect();
    let mut expected: Vec<String> = std::env::vars()
        .filter(|(k, _)| !k.starts_with("KLOPF_AGENT") && !k.starts_with("KLOPF_NEW"))
        .map(|(k, v)| format!("{k}={v}"))
        .filter(|l| !l.contains('\n'))
        .collect();
    expected.push("KLOPF_AGENT=review".into());
    expected.push("KLOPF_NEW=1".into());
    let klopf_vars: Vec<&String> = env_now.iter().filter(|l| l.starts_with("KLOPF_")).collect();
    let klopf_expected: Vec<&String> = expected.iter().filter(|l| l.starts_with("KLOPF_")).collect();
    let (mut a, mut b) = (klopf_vars.clone(), klopf_expected.clone());
    a.sort();
    b.sort();
    assert_eq!(a, b, "Klopf adds KLOPF_AGENT and KLOPF_NEW, nothing else");
    // Nothing in the environment that the test process did not have, except what the shell
    // itself sets.
    env_now.retain(|l| !expected.contains(l));
    let shell_own = ["PWD=", "OLDPWD=", "SHLVL=", "_="];
    env_now.retain(|l| !shell_own.iter().any(|p| l.starts_with(p)));
    assert!(env_now.is_empty(), "unexpected variables: {env_now:?}");
    let stdin = probe.split("STDIN-START\n").nth(1).unwrap();
    assert_eq!(stdin, "STDIN-END\n", "standard input is empty");

    // The message waits in the inbox for the started agent. The only notice is the one about
    // the changed command.
    assert_eq!(unread(&anna), 1);
    assert_eq!(sentences(&anna), ["The command of review was changed."]);
    // The log holds no message text either.
    let log = std::fs::read_to_string(runner::log_path(anna.shared(), "review")).unwrap_or_default();
    assert!(!log.contains("MARKER"));
}

/// Standard output and error go to `runs/<agent>.log` in the data directory, cut at 1 MiB,
/// readable only by the person.
#[tokio::test]
async fn output_goes_to_the_log_cut_at_one_mib() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    // 1.5 MiB of output, then a line that must be cut off.
    command(&anna, "head -c 1572864 /dev/zero | tr '\\0' x; echo END-OF-OUTPUT", work.path(), 1).await;
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    assert_eq!(runs(&anna)[0].result.as_deref(), Some("ok"));
    let path = runner::log_path(anna.shared(), "review");
    let log = std::fs::read(&path).unwrap();
    assert!(log.len() as u64 <= runner::LOG_LIMIT + 100, "{}", log.len());
    assert!(log.len() as u64 >= runner::LOG_LIMIT);
    assert!(!String::from_utf8_lossy(&log).contains("END-OF-OUTPUT"));
    // The Agents page reads only the end: the cut-off long line is dropped, the note stays.
    let tail = runner::log_tail(anna.shared(), "review", 20).unwrap();
    assert_eq!(tail, "[Klopf: the output was cut at 1 MiB]");
    assert!(path.starts_with(anna.dir.path()), "in the data directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

// ---------- runs ----------

/// Five messages within a second give one start: the daemon waits 2 seconds after a message.
#[tokio::test]
async fn five_messages_in_a_second_give_one_start() {
    let lookup = MemoryLookup::new();
    let ben = start(&lookup).await;
    let anna = start_timed(
        &lookup,
        runner::Timing { wait: Duration::from_secs(2), minute: Duration::from_secs(1), ..runner::Timing::default() },
    )
    .await;
    prepare(&ben, &anna).await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "echo \"$KLOPF_NEW\" > new.txt", work.path(), 1).await;
    let ids: Vec<String> = (0..5)
        .map(|i| {
            messages::send(ben.shared(), "dev", "anna/review", &format!("burst {i}"), None, None).unwrap().unwrap().id
        })
        .collect();
    assert!(
        eventually(10, || ids.iter().all(|id| ben
            .shared()
            .store
            .outgoing(id)
            .unwrap()
            .is_some_and(|m| m.state == "done")))
        .await
    );
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    quiet(2500).await;
    assert_eq!(runs(&anna).len(), 1, "one start for the burst");
    assert_eq!(runs(&anna)[0].new_count, 5);
    assert_eq!(std::fs::read_to_string(work.path().join("new.txt")).unwrap().trim(), "5");
}

/// Messages during a run cause exactly one more run after it.
#[tokio::test]
async fn messages_during_a_run_give_exactly_one_more() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "sleep 2", work.path(), 1).await;
    send(&ben, "anna/review", "first").await;
    assert!(eventually(5, || runs(&anna).len() == 1).await, "the first run started");
    assert!(runs(&anna)[0].result.is_none(), "it runs");
    for i in 0..3 {
        send(&ben, "anna/review", &format!("during {i}")).await;
    }
    assert!(runs(&anna).len() == 1, "one run at a time");
    assert!(eventually(10, || ended(&anna).len() == 2).await, "one more after it");
    quiet(1000).await;
    let all = runs(&anna);
    assert_eq!(all.len(), 2, "exactly one more");
    assert_eq!(all[0].reason, "again");
    assert!(all[0].started_at >= all[1].ended_at.clone().unwrap(), "after the first ended");
}

/// A program that runs too long is ended and recorded as `timeout`.
#[tokio::test]
async fn a_run_that_takes_too_long_is_ended() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "sleep 30", work.path(), 1).await;
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await, "ended within the limit");
    assert_eq!(runs(&anna)[0].result.as_deref(), Some(RunResult::Timeout.as_str()));
    assert_eq!(unread(&anna), 1, "the message stays");
}

/// A program that does not exist is recorded as `not_started`, and the message is still in
/// the inbox. A failing one as `failed`, with its exit code. The sender gets `done`.
#[tokio::test]
async fn a_command_that_cannot_start_keeps_the_message() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    let body = json!({
        "level": "command",
        "command": ["/nonexistent/klopf-test-program", "--flag"],
        "cwd": work.path().to_str().unwrap(),
        "triggers": { "own": true, "contacts": [BEN_NICKNAME] },
    });
    assert_eq!(api(&anna, Method::PUT, "/agents/review/on-message", Some(body)).await.0, StatusCode::OK);
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    assert_eq!(runs(&anna)[0].result.as_deref(), Some("not_started"));
    assert_eq!(unread(&anna), 1, "the message is still in the inbox");

    command(&anna, "exit 3", work.path(), 1).await;
    send(&ben, "anna/review", "again").await;
    assert!(eventually(10, || ended(&anna).len() == 2).await);
    assert_eq!((runs(&anna)[0].result.as_deref(), runs(&anna)[0].exit_code), (Some("failed"), Some(3)));
    assert_eq!(unread(&anna), 2);
}

/// A command stored without a folder (only possible by writing the database by hand) does
/// not run in the daemon's own folder: the run is `not_started`, the log says why, and the
/// message stays in the inbox.
#[tokio::test]
async fn a_command_without_a_folder_does_not_run() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    let marker = work.path().join("ran");
    let command = json!(["/bin/sh", "-c", format!("touch '{}'", marker.display())]).to_string();
    let triggers = json!({ "own": false, "contacts": [ben.id().to_string()] }).to_string();
    let db = rusqlite::Connection::open(anna.dir.path().join("klopf.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute(
        "UPDATE agents SET on_message = 'command', command = ?1, cwd = NULL, triggers = ?2, run_minutes = 1 \
         WHERE name = 'review'",
        rusqlite::params![command, triggers],
    )
    .unwrap();
    drop(db);
    assert_eq!(anna.shared().store.agent("review").unwrap().unwrap().on_message.cwd, None);

    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    assert_eq!(runs(&anna)[0].result.as_deref(), Some("not_started"));
    assert!(!marker.exists(), "the command did not run");
    assert_eq!(unread(&anna), 1, "the message is still in the inbox");
    let log = std::fs::read_to_string(runner::log_path(anna.shared(), "review")).unwrap();
    assert!(log.contains("no folder"), "{log}");
}

/// After a restart with waiting messages the command starts once.
#[tokio::test]
async fn after_a_restart_waiting_messages_start_the_command_once() {
    let (ben, anna, lookup) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "exit 1", work.path(), 1).await;
    send(&ben, "anna/review", "one").await;
    send(&ben, "anna/review", "two").await;
    assert!(eventually(10, || !runs(&anna).is_empty() && runs(&anna).iter().all(|r| r.result.is_some())).await);
    let before = runs(&anna).len();
    let anna = restart(anna, &lookup).await;
    assert!(eventually(10, || ended(&anna).len() == before + 1).await, "one start after the restart");
    quiet(1500).await;
    let all = runs(&anna);
    assert_eq!(all.len(), before + 1, "once");
    assert_eq!((all[0].reason.as_str(), all[0].new_count), ("startup", 2));
}

/// Nothing to start at startup: the agent read its messages, or they came from someone else.
#[tokio::test]
async fn a_restart_without_waiting_messages_starts_nothing() {
    let (ben, anna, lookup) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "true", work.path(), 1).await;
    send(&ben, "anna/review", "one").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    klopf::http::api::read_inbox(anna.shared(), "review", None, 0).await.unwrap();
    let anna = restart(anna, &lookup).await;
    quiet(1500).await;
    assert_eq!(runs(&anna).len(), 1);
}

// ---------- triggers ----------

/// A sender who may not start the command starts nothing and gives a notice. A contact
/// that loses "verified" starts nothing any more.
#[tokio::test]
async fn only_a_chosen_verified_contact_starts_the_command() {
    let (ben, anna, lookup) = setup().await;
    let work = tempfile::tempdir().unwrap();
    let body = json!({
        "level": "command", "command": ["/bin/sh", "-c", "true"], "cwd": work.path().to_str().unwrap(),
        "triggers": { "own": true, "contacts": [] },
    });
    assert_eq!(api(&anna, Method::PUT, "/agents/review/on-message", Some(body)).await.0, StatusCode::OK);
    send(&ben, "anna/review", "not chosen").await;
    assert!(eventually(5, || sentences(&anna).len() == 1).await);
    assert!(runs(&anna).is_empty());

    // Chosen and verified: it starts. Then Anna unlinks Ben and links again: Ben is no
    // longer verified, and the device ID in `triggers` starts nothing.
    command(&anna, "true", work.path(), 1).await;
    send(&ben, "anna/review", "chosen").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    let ben_id = ben.id().to_string();
    assert!(anna.shared().store.delete_contact(&ben_id).unwrap());
    link_by_invite(&ben, &anna).await;
    assert!(!contact_of(&anna, &ben).unwrap().verified);
    assert_eq!(
        anna.shared().store.agent("review").unwrap().unwrap().on_message.triggers.contacts,
        std::slice::from_ref(&ben_id),
        "the choice stays"
    );
    send(&ben, "anna/review", "unverified now").await;
    quiet(1500).await;
    assert_eq!(runs(&anna).len(), 1, "no start");
    let _ = lookup;
}

// ---------- brakes ----------

/// Sets the limit in the store, without the notice of a change, which would delay the
/// notices a test waits for.
fn limit(d: &TestDaemon, n: u32) {
    d.shared().store.set_limit(n).unwrap();
}

/// Sets the limit through the local API, as the Agents page and `klopf settings` do.
async fn set_limit(d: &TestDaemon, n: u32) {
    let (status, s) = api(d, Method::PUT, "/settings", Some(json!({ "limit": n }))).await;
    assert_eq!(status, StatusCode::OK, "{s}");
    assert_eq!(s["limit"], n);
}

/// With the limit at 5, the 6th start in an hour pauses the command, gives the notice, and
/// starts nothing until "Resume", which ends the pause and starts the count anew.
#[tokio::test]
async fn the_start_past_the_limit_pauses_the_command() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "true", work.path(), 1).await;
    limit(&anna, 5);
    let store = &anna.shared().store;
    for _ in 0..5 {
        let seq = store.start_run("review", RunReason::Message, &ben.id().to_string(), 1).unwrap();
        store.finish_run(seq, RunResult::Ok, Some(0)).unwrap();
    }
    let notices_before = sentences(&anna).len();
    send(&ben, "anna/review", "the 6th").await;
    assert!(eventually(5, || store.agent("review").unwrap().unwrap().on_message.paused).await, "paused");
    assert_eq!(runs(&anna).len(), 5, "the 6th did not start");
    assert!(
        eventually(5, || sentences(&anna)
            .contains(&"review was started 5 times in the last hour. Its command is paused.".to_owned()))
        .await
    );
    let (_, agents) = page(&anna, "/agents").await;
    assert!(agents.contains("Paused after 5 starts in an hour"), "{agents}");
    assert_eq!(sentences(&anna).len(), notices_before + 1);
    let (_, status) = api(&anna, Method::GET, "/status", None).await;
    assert_eq!(status["pausedAgents"], json!(["review"]));
    let (_, list) = api(&anna, Method::GET, "/agents", None).await;
    assert_eq!(list[0]["onMessage"]["paused"], true);

    // Paused: nothing starts.
    send(&ben, "anna/review", "while paused").await;
    quiet(1000).await;
    assert_eq!(runs(&anna).len(), 5);

    // Resume, then the next message starts it.
    let (status, a) = api(&anna, Method::POST, "/agents/review/on-message/resume", None).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    assert_eq!(a["onMessage"]["paused"], false);
    let (status, _) = api(&anna, Method::POST, "/agents/review/on-message/resume", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "not paused any more");
    send(&ben, "anna/review", "after resume").await;
    assert!(eventually(10, || ended(&anna).len() == 6).await, "it starts again");
    assert!(!store.agent("review").unwrap().unwrap().on_message.paused);
}

/// With the limit at 6, up to 6 messages of a conversation start the command; the 7th is
/// delivered and starts nothing, and the person gets a notice. "Continue" allows 6 more.
#[tokio::test]
async fn the_message_past_the_limit_of_a_conversation_starts_nothing() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "true", work.path(), 1).await;
    limit(&anna, 6);
    // Ben's first message, then 4 more of the conversation in Anna's store: Anna's answers
    // and Ben's replies to them.
    let first = send(&ben, "anna/review", "first").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    let ben_id = ben.id().to_string();
    let store = &anna.shared().store;
    let deadline = "2999-01-01T00:00:00Z";
    let mut reply_to = first;
    for i in 0..2 {
        let answer = format!("answer-{i}");
        store.queue_message(&answer, &ben_id, "review", "dev", "ok", Some(&reply_to), deadline).unwrap();
        let next = format!("reply-{i}");
        store.store_incoming(&ben_id, &next, "dev", "review", "more", Some(&answer), deadline).unwrap();
        reply_to = next;
    }
    let last_answer = "answer-last";
    store.queue_message(last_answer, &ben_id, "review", "dev", "ok", Some(&reply_to), deadline).unwrap();
    let seq = store.inbox("review", 0, 100).unwrap().last().unwrap().seq;
    assert_eq!(store.conversation_size(seq).unwrap().unwrap().1, 6, "5 + the last answer");
    // The read cursor moves past them, as if `review` read them.
    let pos = store.inbox("review", 0, 100).unwrap().last().unwrap().inbox_pos.unwrap();
    store.advance_inbox_cursor("review", pos).unwrap();

    // The 6th is Anna's last answer; Ben's next reply is the 7th.
    send_reply(&ben, "anna/review", "the 7th", Some(last_answer)).await;
    assert!(eventually(5, || sentences(&anna).len() == 1).await, "a notice instead");
    quiet(800).await;
    assert_eq!(runs(&anna).len(), 1, "no start");

    // "Continue" on the conversation's page allows 6 more.
    let seq_7 = store.inbox("review", pos, 10).unwrap()[0].seq;
    let (status, page) = page(&anna, &format!("/activity/{seq_7}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Continue"), "the page offers Continue");
    let token = api_token(&anna);
    let (status, page) = post_form(&anna, &format!("/activity/{seq_7}/continue"), &[("token", &token)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("The next 6 messages of this conversation can start a command again."));
    send_reply(&ben, "anna/review", "the 8th", Some(last_answer)).await;
    assert!(eventually(10, || ended(&anna).len() == 2).await, "starts again");

    // The same over the API, as `klopf continue` does, with the ID of any message of it.
    let (status, a) = api(&anna, Method::POST, &format!("/conversations/{last_answer}/continue"), None).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    assert_eq!(a["message"], "The next 6 messages of this conversation can start a command again.");
    assert_eq!(a["limit"], 13 + 6, "6 more than the first Continue allowed");
    let (status, e) = api(&anna, Method::POST, "/conversations/01NOSUCHMESSAGE/continue", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(e["error"], "This message does not exist.");
}

// ---------- the change record ----------

/// Every change of a command is recorded with where it came from and gives a notice, also
/// with "Tell me when something waits for me" off. A change of the level between "Nothing"
/// and "Notify me" is not a change of the command.
#[tokio::test]
async fn a_changed_command_is_recorded_and_always_told() {
    let (_ben, anna, _l) = setup().await;
    let (status, _) = api(&anna, Method::PUT, "/settings", Some(json!({ "notifyWaiting": false }))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = api(&anna, Method::PUT, "/agents/review/on-message", Some(json!({ "level": "notify" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(anna.shared().store.command_events(None, 10).unwrap().is_empty());

    let work = tempfile::tempdir().unwrap();
    command(&anna, "true", work.path(), 1).await;
    let events = anna.shared().store.command_events(Some("review"), 10).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].kind.as_str(), events[0].source.as_deref()), ("command_changed", Some("api")));
    assert!(eventually(5, || sentences(&anna) == ["The command of review was changed."]).await);
    assert!(anna.shared().store.command_changed_at("review").unwrap().is_some());

    // An agent added with a command is a change too.
    let (status, _) = api(
        &anna,
        Method::POST,
        "/agents",
        Some(json!({ "name": "late", "onMessage": { "level": "command", "command": ["true"],
                     "cwd": work.path().to_str().unwrap() } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(anna.shared().store.command_events(Some("late"), 10).unwrap().len(), 1);

    // The same setting again is no change.
    command(&anna, "true", work.path(), 1).await;
    assert_eq!(anna.shared().store.command_events(Some("review"), 10).unwrap().len(), 1);
}

// ---------- API ----------

/// `GET /runs?agent=` lists the runs of an agent, newest first, and `lastRun` shows the
/// newest. Without the token the new paths answer 401.
#[tokio::test]
async fn runs_are_listed() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "true", work.path(), 1).await;
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    let (status, list) = api(&anna, Method::GET, "/runs?agent=review", None).await;
    assert_eq!(status, StatusCode::OK);
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["result"], "ok");
    assert_eq!(list[0]["reason"], "message");
    assert_eq!(list[0]["startedBy"], ben.id().to_string());
    let (_, agents) = api(&anna, Method::GET, "/agents", None).await;
    assert_eq!(agents[0]["onMessage"]["lastRun"]["result"], "ok");
    let (status, _) = api(&anna, Method::GET, "/runs?agent=nobody", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let client = klopf::client::local_http_client();
    let base = format!("http://127.0.0.1:{}/api", anna.http_port());
    for (method, path) in [(Method::GET, "/runs?agent=review"), (Method::POST, "/agents/review/on-message/resume")] {
        let r = client.request(method, format!("{base}{path}")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}

// ---------- web UI ----------

fn assert_escaped(html: &str, raw: &str) {
    assert!(!html.contains(raw), "raw markup in the page: {raw}");
}

/// The Agents page, Home and Activity pass the escape check with a hostile command, folder
/// and contact name. An unverified contact has no box under "Started by", only "Verify
/// first".
#[tokio::test]
async fn the_agents_page_escapes_a_hostile_command_folder_and_name() {
    let (ben, anna, lookup) = setup().await;
    let evil_name = r#"<script>alert("name")</script>"#;
    anna.shared().store.set_nickname(&ben.id().to_string(), Some(evil_name)).unwrap();
    let work = tempfile::tempdir().unwrap();
    let evil_dir = work.path().join(r#""><img src=x onerror=alert(1)>"#);
    std::fs::create_dir(&evil_dir).unwrap();
    let evil_arg = "</textarea><script>alert(2)</script>";
    let body = json!({
        "level": "command", "command": ["/bin/sh", "-c", evil_arg], "cwd": evil_dir.to_str().unwrap(),
        "triggers": { "own": true, "contacts": [ben.id().to_string()] },
    });
    assert_eq!(api(&anna, Method::PUT, "/agents/review/on-message", Some(body)).await.0, StatusCode::OK);
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    // Carl is linked, not verified.
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Desk");
    link_by_invite(&carl, &anna).await;
    let carl_id = carl.id().to_string();

    let mut pages = vec![];
    for path in ["/agents", "/advanced", "/activity"] {
        let (status, html) = page(&anna, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        pages.push(html);
    }
    for html in &pages {
        assert_escaped(html, evil_name);
        assert_escaped(html, "<script>alert");
        assert_escaped(html, "<img src=x");
        assert_escaped(html, evil_arg);
    }
    let agents = &pages[0];
    assert!(agents.contains("&lt;/textarea&gt;&lt;script&gt;alert(2)&lt;/script&gt;"), "the command, escaped");
    assert!(agents.contains("When a message arrives"));
    assert!(agents.contains("Verify first"));
    assert!(!agents.contains(&format!("trigger-{carl_id}")), "no box for an unverified contact");
    assert!(agents.contains(&format!("name=\"trigger-{}\" value=\"1\" checked", ben.id())));
    assert!(agents.contains("Started by a message from &lt;script&gt;"), "the last run");
    assert!(!agents.contains("My other agents"), "the local agents block is not built");
    assert!(pages[1].contains("review runs a command when a message arrives."));
}

/// The Agents page shows the last lines of the run log, escaped and read-only: no form, and
/// control characters from the command's output do not reach the page.
#[tokio::test]
async fn the_agents_page_shows_the_end_of_the_log() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    let (_, before) = page(&anna, "/agents").await;
    assert!(!before.contains("Output of the last run"), "no log, no section");
    let script = r#"i=1; while [ $i -le 60 ]; do printf 'line-%02d\n' $i; i=$((i+1)); done
printf '<script>alert(3)</script>\n'; printf '\033[31mred\033[0m\r\n'; echo err-line >&2"#;
    command(&anna, script, work.path(), 1).await;
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);

    let (status, html) = page(&anna, "/agents").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Output of the last run"), "the section");
    let start = html.find("run-log").expect("the log block");
    let block = &html[start..start + html[start..].find("</details>").unwrap()];
    assert!(block.contains("line-60") && block.contains("err-line"), "the end of the log: {block}");
    assert!(!block.contains("line-05"), "only the last lines: {block}");
    assert!(block.contains("&lt;script&gt;alert(3)&lt;/script&gt;"), "escaped: {block}");
    assert_escaped(&html, "<script>alert(3)");
    assert!(!html.contains('\u{1b}') && !block.contains('\r'), "no control characters");
    assert!(!block.contains("<form") && !block.contains("<textarea"), "read-only");
}

/// The form on the Agents page sets the command, records the change as coming from a page,
/// and lists the runs. A wrong folder keeps what was typed.
#[tokio::test]
async fn the_agents_page_sets_a_command() {
    let (ben, anna, _l) = setup().await;
    let t = api_token(&anna);
    let work = tempfile::tempdir().unwrap();
    let ben_id = ben.id().to_string();
    let trigger = format!("trigger-{ben_id}");
    let cwd = work.path().to_str().unwrap();
    let (status, html) = post_form(
        &anna,
        "/agents/review/on-message",
        &[
            ("token", &t),
            ("level", "command"),
            ("command", "/bin/sh\r\n-c\r\ntrue\r\n"),
            ("cwd", "relative"),
            (&trigger, "1"),
            ("minutes", "5"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("The folder must be the full path of a folder that exists."));
    assert!(html.contains("/bin/sh\n-c\ntrue"), "what was typed stays");
    assert_eq!(anna.shared().store.agent("review").unwrap().unwrap().on_message.level, klopf::store::Level::Nothing);

    let (status, html) = post_form(
        &anna,
        "/agents/review/on-message",
        &[
            ("token", &t),
            ("level", "command"),
            ("command", "/bin/sh\r\n-c\r\ntrue\r\n"),
            ("cwd", cwd),
            (&trigger, "1"),
            ("minutes", "5"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Saved"), "{html}");
    let on = anna.shared().store.agent("review").unwrap().unwrap().on_message;
    assert_eq!(on.command, ["/bin/sh", "-c", "true"]);
    assert_eq!((on.cwd.as_deref(), on.run_minutes, on.triggers.contacts.clone()), (Some(cwd), 5, vec![ben_id.clone()]));
    let events = anna.shared().store.command_events(Some("review"), 10).unwrap();
    assert_eq!(events[0].source.as_deref(), Some("page"));
    assert!(html.contains("Changed on "));

    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    let (_, html) = page(&anna, "/agents").await;
    assert!(html.contains(&format!("Started by a message from {BEN_NICKNAME}. Ended after ")), "{html}");

    // A program that does not exist.
    let (_, _) = post_form(
        &anna,
        "/agents/review/on-message",
        &[
            ("token", &t),
            ("level", "command"),
            ("command", "/nonexistent/x"),
            ("cwd", cwd),
            (&trigger, "1"),
            ("minutes", "5"),
        ],
    )
    .await;
    send(&ben, "anna/review", "again").await;
    assert!(eventually(10, || ended(&anna).len() == 2).await);
    let (_, html) = page(&anna, "/agents").await;
    assert!(html.contains("The command could not be started."));

    // "Notify me" keeps the command, and is no change of it.
    let before = anna.shared().store.command_events(Some("review"), 10).unwrap().len();
    post_form(&anna, "/agents/review/on-message", &[("token", &t), ("level", "nothing"), ("command", "ignored")]).await;
    let on = anna.shared().store.agent("review").unwrap().unwrap().on_message;
    assert_eq!((on.level, on.command.len()), (klopf::store::Level::Nothing, 1));
    assert_eq!(
        anna.shared().store.command_events(Some("review"), 10).unwrap().len(),
        before + 1,
        "leaving the command level is a change"
    );
}

/// "Add agent" has the same choice.
#[tokio::test]
async fn add_agent_has_the_same_choice() {
    let (_ben, anna, _l) = setup().await;
    let t = api_token(&anna);
    let (_, html) = page(&anna, "/agents").await;
    assert!(html.contains(r#"name="level" value="nothing" checked"#));
    post_form(&anna, "/agents/add", &[("token", &t), ("name", "watch"), ("level", "notify")]).await;
    assert_eq!(anna.shared().store.agent("watch").unwrap().unwrap().on_message.level, klopf::store::Level::Notify);
    let work = tempfile::tempdir().unwrap();
    let (_, html) = post_form(
        &anna,
        "/agents/add",
        &[
            ("token", &t),
            ("name", "runner"),
            ("level", "command"),
            ("command", "true"),
            ("cwd", work.path().to_str().unwrap()),
            ("minutes", ""),
        ],
    )
    .await;
    assert!(html.contains("Added runner."), "{html}");
    let on = anna.shared().store.agent("runner").unwrap().unwrap().on_message;
    assert_eq!((on.level, on.command, on.run_minutes), (klopf::store::Level::Command, vec!["true".to_owned()], 15));
    assert_eq!(anna.shared().store.command_events(Some("runner"), 10).unwrap()[0].source.as_deref(), Some("page"));
    // Without a command nothing is added.
    let (_, html) =
        post_form(&anna, "/agents/add", &[("token", &t), ("name", "empty"), ("level", "command"), ("command", "")])
            .await;
    assert!(html.contains("Give the command as at most 32 arguments"));
    assert!(anna.shared().store.agent("empty").unwrap().is_none());
}

/// A paused command waits on Home with Resume, and Activity shows runs, changes and the
/// pause.
#[tokio::test]
async fn home_and_activity_show_runs_and_pauses() {
    let (ben, anna, _l) = setup().await;
    let t = api_token(&anna);
    let work = tempfile::tempdir().unwrap();
    command(&anna, "true", work.path(), 1).await;
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    assert!(anna.shared().store.pause_command("review", 60).unwrap());

    let (_, home) = page(&anna, "/").await;
    assert!(home.contains("review was started 60 times in the last hour. Its command is paused."));
    assert!(home.contains(r#"action="/agents/review/resume""#));
    let (_, agents) = page(&anna, "/agents").await;
    assert!(agents.contains("Paused after 60 starts in an hour"));
    let (_, activity) = page(&anna, "/activity").await;
    assert!(activity.contains("review ran its command."));
    assert!(activity.contains("The command of review was changed."));
    assert!(activity.contains("review was started 60 times in the last hour. Its command is paused."));
    let (_, files_only) = page(&anna, "/activity?show=files").await;
    assert!(!files_only.contains("ran its command"), "runs are not files");

    let (status, home) = post_form(&anna, "/agents/review/resume", &[("token", &t), ("back", "home")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(home.contains("The command of review runs again when a message arrives."));
    assert!(!home.contains(r#"action="/agents/review/resume""#));
    assert!(!anna.shared().store.agent("review").unwrap().unwrap().on_message.paused);
}

/// The new forms answer 403 without the page token.
#[tokio::test]
async fn the_new_forms_need_the_token() {
    let (_ben, anna, _l) = setup().await;
    for path in ["/agents/review/on-message", "/agents/review/resume", "/activity/1/continue"] {
        let (status, _) = post_form(&anna, path, &[("level", "command"), ("command", "true")]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(anna.shared().store.agent("review").unwrap().unwrap().on_message.level, klopf::store::Level::Nothing);
}

// ---------- after the review of Stage 3 ----------

/// Whether a process with this ID still runs. A zombie counts as ended.
fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .map(|o| {
            let stat = String::from_utf8_lossy(&o.stdout);
            o.status.success() && !stat.trim().is_empty() && !stat.trim().starts_with('Z')
        })
        .unwrap_or(false)
}

/// The time limit ends the command and everything it started, not only the program itself.
#[tokio::test]
async fn the_time_limit_ends_what_the_command_started() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "sleep 30 & echo $! > child.pid; wait", work.path(), 1).await;
    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    assert_eq!(runs(&anna)[0].result.as_deref(), Some("timeout"));
    let pid = std::fs::read_to_string(work.path().join("child.pid")).unwrap().trim().to_owned();
    assert!(!pid.is_empty());
    assert!(eventually(5, || !alive(&pid)).await, "the started `sleep` was ended too");
}

/// When the daemon stops, a running command ends with everything it started.
#[tokio::test]
async fn stopping_the_daemon_ends_what_the_command_started() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "sleep 30 & echo $! > child.pid; wait", work.path(), 5).await;
    send(&ben, "anna/review", "hi").await;
    let pid_file = work.path().join("child.pid");
    assert!(eventually(10, || std::fs::read_to_string(&pid_file).is_ok_and(|p| !p.trim().is_empty())).await);
    let pid = std::fs::read_to_string(&pid_file).unwrap().trim().to_owned();
    assert!(alive(&pid));
    anna.shutdown().await;
    assert!(eventually(5, || !alive(&pid)).await, "the started `sleep` was ended with the daemon");
}

/// A restart does not start the command for a conversation that is over its limit: the brake
/// holds until "Continue".
#[tokio::test]
async fn a_restart_keeps_the_brake_of_a_conversation() {
    let (ben, anna, lookup) = setup().await;
    let work = tempfile::tempdir().unwrap();
    command(&anna, "true", work.path(), 1).await;
    limit(&anna, 20);
    let first = send(&ben, "anna/review", "first").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    let ben_id = ben.id().to_string();
    let deadline = "2999-01-01T00:00:00Z";
    {
        let store = &anna.shared().store;
        let mut reply_to = first;
        for i in 0..9 {
            let answer = format!("answer-{i}");
            store.queue_message(&answer, &ben_id, "review", "dev", "ok", Some(&reply_to), deadline).unwrap();
            let next = format!("reply-{i}");
            store.store_incoming(&ben_id, &next, "dev", "review", "more", Some(&answer), deadline).unwrap();
            reply_to = next;
        }
        store.queue_message("answer-last", &ben_id, "review", "dev", "ok", Some(&reply_to), deadline).unwrap();
        let pos = store.inbox("review", 0, 100).unwrap().last().unwrap().inbox_pos.unwrap();
        store.advance_inbox_cursor("review", pos).unwrap();
    }
    send_reply(&ben, "anna/review", "the 21st", Some("answer-last")).await;
    quiet(800).await;
    assert_eq!(runs(&anna).len(), 1, "no start");
    assert_eq!(unread(&anna), 1, "the 21st waits unread");

    let anna = restart(anna, &lookup).await;
    quiet(1500).await;
    assert_eq!(runs(&anna).len(), 1, "no start after the restart either");
}

/// A program the daemon cannot find is named on the Agents page before any message, and
/// the run log says the same when a message comes anyway.
#[tokio::test]
async fn the_agents_page_says_when_the_program_is_not_found() {
    let (ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    let body = json!({
        "level": "command",
        "command": ["klopf-test-no-such-program", "-p", "hello"],
        "cwd": work.path().to_str().unwrap(),
        "triggers": { "own": true, "contacts": [BEN_NICKNAME] },
        "runMinutes": 1,
    });
    let (status, a) = api(&anna, Method::PUT, "/agents/review/on-message", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    let (_, html) = page(&anna, "/agents").await;
    assert!(html.contains("klopf-test-no-such-program was not found."), "named before a run");

    send(&ben, "anna/review", "hi").await;
    assert!(eventually(10, || ended(&anna).len() == 1).await);
    assert_eq!(ended(&anna)[0].result.as_deref(), Some("not_started"));
    let (_, html) = page(&anna, "/agents").await;
    let start = html.find("run-log").expect("the log block");
    assert!(html[start..].contains("klopf-test-no-such-program was not found"), "in the log");

    // A program that exists, by full path or by name on PATH, gets no such line.
    command(&anna, "true", work.path(), 1).await;
    let (_, html) = page(&anna, "/agents").await;
    assert!(!html.contains("was not found. Klopf looks"), "sh is found");
}

/// A command that no contact may start says so on the Agents page and on Home, and the
/// line goes once a contact is chosen.
#[tokio::test]
async fn a_command_nobody_may_start_says_so() {
    let (_ben, anna, _l) = setup().await;
    let work = tempfile::tempdir().unwrap();
    let mut body = json!({
        "level": "command",
        "command": ["true"],
        "cwd": work.path().to_str().unwrap(),
        "triggers": { "own": true, "contacts": [] },
        "runMinutes": 1,
    });
    let (status, a) = api(&anna, Method::PUT, "/agents/review/on-message", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    let line = "review has a command, but no contact may start it yet.";
    let (_, html) = page(&anna, "/agents").await;
    assert!(html.contains(line), "on the Agents page");
    assert!(html.contains("Turn a contact on under Started by."), "and what to do");
    let (_, computer) = page(&anna, "/advanced").await;
    assert!(computer.contains(line), "under Advanced");

    body["triggers"]["contacts"] = json!([BEN_NICKNAME]);
    let (status, a) = api(&anna, Method::PUT, "/agents/review/on-message", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    let (_, html) = page(&anna, "/agents").await;
    assert!(!html.contains(line), "gone once a contact is chosen");
}

// ---------- the limit ----------

/// The limit is one setting, 60 unless changed, from 1 to 1,000. A change is in Activity and
/// gives a notice; a value outside the range is refused with the sentence.
#[tokio::test]
async fn the_limit_is_a_setting_with_a_record() {
    let (_ben, anna, _l) = setup().await;
    let (_, s) = api(&anna, Method::GET, "/settings", None).await;
    assert_eq!(s["limit"], 60, "the default");
    for bad in [0, 1001] {
        let (status, e) = api(&anna, Method::PUT, "/settings", Some(json!({ "limit": bad }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(e["error"], "Give the limit as a number from 1 to 1,000.", "{e}");
    }
    let before = sentences(&anna).len();
    set_limit(&anna, 120).await;
    assert!(eventually(5, || sentences(&anna).contains(&"The limit was changed from 60 to 120.".to_owned())).await);
    // The same value again is no change: no second notice.
    set_limit(&anna, 120).await;
    quiet(300).await;
    assert_eq!(sentences(&anna).len(), before + 1);
    let (_, activity) = page(&anna, "/activity").await;
    assert!(activity.contains("The limit was changed from 60 to 120."), "{activity}");
    // The Agents page shows it and changes it.
    let (_, agents) = page(&anna, "/agents").await;
    assert!(agents.contains(r#"name="limit" value="120""#), "{agents}");
    let token = api_token(&anna);
    let (status, agents) = post_form(&anna, "/settings/limit", &[("token", &token), ("limit", "30")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(agents.contains(r#"name="limit" value="30""#));
    let (_, agents) = post_form(&anna, "/settings/limit", &[("token", &token), ("limit", "0")]).await;
    assert!(agents.contains("Give the limit as a number from 1 to 1,000."));
}
