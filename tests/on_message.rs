//! SPEC-STAGE3, M14 groundwork: the setting "When a message arrives" in the API and the CLI,
//! with its checks, and a deadline per message. Nothing acts on the setting yet.

mod common;

use std::time::Duration;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{daemon::agents, proto::msg::now, store::ALL};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const KLOPF: &str = env!("CARGO_BIN_EXE_klopf");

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

async fn on_message(d: &TestDaemon, agent: &str) -> Value {
    let (status, all) = api(d, Method::GET, "/agents", None).await;
    assert_eq!(status, StatusCode::OK);
    all.as_array().unwrap().iter().find(|a| a["name"] == agent).unwrap()["onMessage"].clone()
}

async fn put(d: &TestDaemon, agent: &str, body: Value) -> (StatusCode, Value) {
    api(d, Method::PUT, &format!("/agents/{agent}/on-message"), Some(body)).await
}

fn ts(s: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc)
}

// ---------- levels ----------

/// A new agent does nothing, also one that registers itself as `klopf mcp --agent` does.
#[tokio::test]
async fn an_agent_does_nothing_until_its_person_says_otherwise() {
    let (ben, _anna, _l) = setup().await;
    let shape = on_message(&ben, "dev").await;
    assert_eq!(
        shape,
        json!({ "level": "nothing", "command": [], "cwd": null, "triggers": { "own": true, "contacts": [] },
                "runMinutes": 15, "tellProgress": false, "paused": false, "lastRun": null })
    );
    let client = klopf::client::Client::new(ben.dir.path(), ben.http_port()).unwrap();
    assert!(client.ensure_agent("selfmade").await.unwrap());
    assert_eq!(on_message(&ben, "selfmade").await["level"], "nothing");
    let (status, a) = api(&ben, Method::POST, "/agents", Some(json!({ "name": "plain" }))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(a["onMessage"]["level"], "nothing");
}

#[tokio::test]
async fn the_command_is_checked_before_it_is_stored() {
    let (ben, anna, lookup) = setup().await;
    let folder = tempfile::tempdir().unwrap();
    let cwd = folder.path().to_str().unwrap().to_owned();
    let file = folder.path().join("file");
    std::fs::write(&file, b"").unwrap();
    let code = |v: &Value| v["code"].as_str().map(str::to_owned);

    // bad_command: none, empty, an empty program, 33 arguments, 4,097 bytes.
    let long = "a".repeat(4097);
    let many: Vec<&str> = vec!["x"; 33];
    for body in [
        json!({ "level": "command" }),
        json!({ "level": "command", "command": [] }),
        json!({ "level": "command", "command": ["", "-p"] }),
        json!({ "level": "command", "command": many }),
        json!({ "level": "command", "command": ["claude", long] }),
    ] {
        let (status, err) = put(&anna, "review", body.clone()).await;
        assert_eq!((status, code(&err).as_deref()), (StatusCode::BAD_REQUEST, Some("bad_command")), "{body}");
    }
    // bad_cwd: relative, missing, a file.
    for bad in ["project", "/no/such/folder/for/klopf", file.to_str().unwrap()] {
        let (status, err) = put(&anna, "review", json!({ "level": "command", "command": ["true"], "cwd": bad })).await;
        assert_eq!((status, code(&err).as_deref()), (StatusCode::BAD_REQUEST, Some("bad_cwd")), "{bad}");
    }
    // Minutes: 1 to 120.
    for bad in [0, 121] {
        let (status, _) =
            put(&anna, "review", json!({ "level": "command", "command": ["true"], "runMinutes": bad })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad} minutes");
    }
    // Triggers: only a verified contact.
    let ben_id = ben.id().to_string();
    let with_ben =
        json!({ "level": "command", "command": ["true"], "triggers": { "own": false, "contacts": [ben_id] } });
    let (status, err) = put(&anna, "review", with_ben.clone()).await;
    assert_eq!((status, code(&err).as_deref()), (StatusCode::CONFLICT, Some("not_verified")));
    let (status, _) = put(
        &anna,
        "review",
        json!({ "level": "command", "command": ["true"], "triggers": { "contacts": ["nobody"] } }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A device that knocked is no contact that can start anything.
    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Laptop");
    let knock = klopf::daemon::linking::link(
        carl.shared(),
        klopf::proto::link::parse_target(&klopf::proto::link::address_text(anna.id())).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(knock.outcome, klopf::daemon::linking::LinkOutcome::Knocked);
    let carl_id = carl.id().to_string();
    let (status, _) =
        put(&anna, "review", json!({ "level": "command", "command": ["true"], "triggers": { "contacts": [carl_id] } }))
            .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Nothing of that was stored.
    assert_eq!(on_message(&anna, "review").await["level"], "nothing");
    assert_eq!(on_message(&anna, "review").await["command"], json!([]));

    // Verified, it works, by device ID or by name.
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let body = json!({ "level": "command", "command": ["claude", "-p", "New Klopf messages."], "cwd": cwd,
                       "triggers": { "own": false, "contacts": ["Ben", ben_id] }, "runMinutes": 30 });
    let (status, a) = put(&anna, "review", body).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    assert_eq!(
        a["onMessage"],
        json!({ "level": "command", "command": ["claude", "-p", "New Klopf messages."], "cwd": cwd,
                "triggers": { "own": false, "contacts": [ben_id] }, "runMinutes": 30, "tellProgress": true,
                "paused": false, "lastRun": null })
    );
    // Another level keeps the command; changing one part keeps the others.
    let (status, a) = put(&anna, "review", json!({ "level": "notify" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (a["onMessage"]["level"].as_str(), a["onMessage"]["command"][0].as_str()),
        (Some("notify"), Some("claude"))
    );
    let (_, a) = put(&anna, "review", json!({ "level": "command", "runMinutes": 5 })).await;
    assert_eq!(a["onMessage"]["runMinutes"], 5);
    assert_eq!(a["onMessage"]["cwd"], cwd);
    assert_eq!(a["onMessage"]["triggers"]["contacts"], json!([ben_id]));
    // A new command alone keeps the folder, who may start it and the minutes (after the
    // review of Stage 3: before, they went back to their defaults without a word).
    let (_, a) = put(&anna, "review", json!({ "level": "command", "command": ["  true "] })).await;
    assert_eq!(a["onMessage"]["command"], json!(["true"]), "the program is trimmed");
    assert_eq!(a["onMessage"]["cwd"], cwd);
    assert_eq!(a["onMessage"]["triggers"], json!({ "own": false, "contacts": [ben_id] }));
    assert_eq!(a["onMessage"]["runMinutes"], 5);
    // Only an argument after the program keeps its spaces.
    let (_, a) = put(&anna, "review", json!({ "level": "command", "command": ["echo", " a b "] })).await;
    assert_eq!(a["onMessage"]["command"], json!(["echo", " a b "]));
    // A program of spaces alone is no program.
    let (status, _) = put(&anna, "review", json!({ "level": "command", "command": ["   "] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = put(&anna, "nobody", json!({ "level": "notify" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // `POST /agents` checks the same, and adds nothing when it fails.
    let (status, err) = api(
        &anna,
        Method::POST,
        "/agents",
        Some(json!({ "name": "late", "onMessage": { "level": "command", "command": ["true"], "cwd": "relative" } })),
    )
    .await;
    assert_eq!((status, code(&err).as_deref()), (StatusCode::BAD_REQUEST, Some("bad_cwd")));
    let (_, all) = api(&anna, Method::GET, "/agents", None).await;
    assert!(!all.as_array().unwrap().iter().any(|a| a["name"] == "late"));
    let (status, a) =
        api(&anna, Method::POST, "/agents", Some(json!({ "name": "late", "onMessage": { "level": "notify" } }))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(a["onMessage"]["level"], "notify");
    // A new agent with a command alone runs in the home directory, startable by own agents.
    let (status, a) = api(
        &anna,
        Method::POST,
        "/agents",
        Some(json!({ "name": "fresh", "onMessage": { "level": "command", "command": ["true"] } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{a}");
    let home = directories::BaseDirs::new().unwrap().home_dir().to_str().unwrap().to_owned();
    assert_eq!(a["onMessage"]["cwd"], home);
    assert_eq!(a["onMessage"]["triggers"], json!({ "own": true, "contacts": [] }));
    assert_eq!(a["onMessage"]["runMinutes"], 15);
    carl.shutdown().await;
}

#[tokio::test]
async fn the_new_path_rejects_a_call_without_the_token() {
    let (ben, _anna, _l) = setup().await;
    let port = ben.http_port();
    let r = klopf::client::local_http_client()
        .put(format!("http://127.0.0.1:{port}/api/agents/dev/on-message"))
        .json(&json!({ "level": "command", "command": ["true"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(on_message(&ben, "dev").await["level"], "nothing");
}

#[tokio::test]
async fn cli_agent_add_and_set() {
    let (_ben, anna, _l) = setup().await;
    let folder = tempfile::tempdir().unwrap();
    let cwd = folder.path().to_str().unwrap();

    let (ok, out, err) = cli(
        &anna,
        &["agent", "add", "worker", "--on-message", "--cwd", cwd, "--minutes", "5", "--", "echo", "a b", "--flag"],
    )
    .await;
    assert!(ok, "{err}");
    assert!(
        out.contains(
            "worker has a command, but no contact may start it yet. Add one with --from <contact>; \
             only a contact verified with a PIN can be chosen."
        ),
        "no --from: {out}"
    );
    assert!(!out.contains("worker runs a command when a message arrives."), "{out}");
    let shape = on_message(&anna, "worker").await;
    assert_eq!(shape["command"], json!(["echo", "a b", "--flag"]), "arguments stay as given, no shell");
    assert_eq!((shape["cwd"].as_str(), shape["runMinutes"].as_i64()), (Some(cwd), Some(5)));

    // A new command alone keeps the folder and the minutes.
    let (ok, _, err) = cli(&anna, &["agent", "set", "worker", "--on-message", "--", "echo", "changed"]).await;
    assert!(ok, "{err}");
    let shape = on_message(&anna, "worker").await;
    assert_eq!(shape["command"], json!(["echo", "changed"]));
    assert_eq!((shape["cwd"].as_str(), shape["runMinutes"].as_i64()), (Some(cwd), Some(5)));

    let (ok, out, _) = cli(&anna, &["agent", "set", "worker", "--notify"]).await;
    assert!(ok);
    assert!(out.contains("You get a notice when worker has a new message."), "{out}");
    let shape = on_message(&anna, "worker").await;
    assert_eq!((shape["level"].as_str(), shape["command"][0].as_str()), (Some("notify"), Some("echo")));

    let (ok, out, _) = cli(&anna, &["agent", "set", "worker", "--nothing"]).await;
    assert!(ok);
    assert!(out.contains("Messages for worker wait in its inbox."), "{out}");

    let (ok, _, err) = cli(&anna, &["agent", "set", "worker"]).await;
    assert!(!ok);
    assert!(err.contains("Give --nothing, --notify, or --on-message -- <command>."), "{err}");

    // An unverified contact cannot be chosen.
    let (ok, _, err) = cli(&anna, &["agent", "set", "worker", "--on-message", "--from", "Ben", "--", "true"]).await;
    assert!(!ok);
    assert!(err.contains("Only a contact you verified with a PIN can start the command."), "{err}");
    // Options of a command need --on-message.
    for args in [
        &["agent", "set", "worker", "--notify", "--cwd", cwd][..],
        &["agent", "set", "worker", "--from", "Ben"][..],
        &["agent", "set", "worker", "--minutes", "5"][..],
        &["agent", "set", "worker", "--", "true"][..],
    ] {
        let (ok, _, err) = cli(&anna, args).await;
        assert!(!ok, "{args:?}");
        assert!(err.contains("--cwd, --from, --minutes and a command go with --on-message."), "{args:?}: {err}");
    }

    // --on-message without a command keeps the command: here only "Started by" changes.
    anna.shared().store.set_verified(&_ben.id().to_string(), &klopf::proto::msg::now()).unwrap();
    let (ok, out, err) = cli(&anna, &["agent", "set", "worker", "--on-message", "--from", "Ben"]).await;
    assert!(ok, "{err}");
    assert!(out.contains("worker runs a command when a message arrives."), "with --from: {out}");
    let shape = on_message(&anna, "worker").await;
    assert_eq!(shape["command"], json!(["echo", "changed"]), "the command stays");
    assert_eq!(shape["triggers"]["contacts"], json!([_ben.id().to_string()]));
    // An agent with no command yet needs one.
    let (ok, _, err) = cli(&anna, &["agent", "add", "bare", "--on-message"]).await;
    assert!(!ok);
    assert!(err.contains("Give the command as at most 32 arguments"), "{err}");

    assert!(!cli(&anna, &["agent", "add", "other", "--notify", "--on-message", "--", "true"]).await.0);

    let (ok, out, _) = cli(&anna, &["agent", "add", "pinger", "--notify"]).await;
    assert!(ok);
    assert!(out.contains("You get a notice when pinger has a new message."), "{out}");
    assert_eq!(on_message(&anna, "pinger").await["level"], "notify");
}

// ---------- deadline ----------

#[tokio::test]
async fn a_deadline_per_message() {
    let (ben, anna, _l) = setup().await;
    for bad in [0, 1441, -5] {
        let (status, e) = api(
            &ben,
            Method::POST,
            "/messages",
            Some(json!({ "from": "dev", "to": "anna/review", "text": "late", "deadlineMinutes": bad })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad} minutes");
        assert_eq!(e["error"], "Choose a deadline of 1 to 1,440 minutes.");
    }
    let before = chrono::Utc::now();
    let (status, sent) = api(
        &ben,
        Method::POST,
        "/messages",
        Some(json!({ "from": "dev", "to": "anna/review", "text": "Review abc123, please.", "deadlineMinutes": 30 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let deadline = ts(sent["deadline"].as_str().unwrap());
    let thirty = chrono::Duration::minutes(30);
    assert!(deadline >= before + thirty - chrono::Duration::seconds(1) && deadline <= chrono::Utc::now() + thirty);
    assert_eq!(sent["state"], "done");

    // The receiver sees the deadline, and the place in the inbox.
    let (_, items) = api(&anna, Method::GET, "/inbox?agent=review", None).await;
    let item = &items[0];
    assert_eq!(item["deadline"], sent["deadline"]);
    assert!(item["pos"].as_i64().unwrap() > 0);
    // `after` counts in `pos`.
    let pos = item["pos"].as_i64().unwrap();
    let (_, again) = api(&anna, Method::GET, &format!("/inbox?agent=review&after={}", pos - 1), None).await;
    assert_eq!(again[0]["id"], item["id"]);
    let (_, none) = api(&anna, Method::GET, &format!("/inbox?agent=review&after={pos}"), None).await;
    assert_eq!(none, json!([]));

    // Without a deadline: 24 hours, as before.
    let (_, sent) =
        api(&ben, Method::POST, "/messages", Some(json!({ "from": "dev", "to": "anna/review", "text": "later" })))
            .await;
    let left = ts(sent["deadline"].as_str().unwrap()) - chrono::Utc::now();
    assert!(left > chrono::Duration::hours(23) && left <= chrono::Duration::hours(24));

    // The CLI: --deadline is checked before anything is sent.
    let (ok, _, err) = cli(&ben, &["send", "--from", "dev", "--deadline", "0m", "anna/review", "hi"]).await;
    assert!(!ok);
    assert!(err.contains("Choose a deadline of 1 minute to 24 hours"), "{err}");
    let (ok, out, err) = cli(&ben, &["send", "--from", "dev", "--deadline", "2h", "anna/review", "hi"]).await;
    assert!(ok, "{err}");
    let id = out.lines().find_map(|l| l.strip_prefix("ID ")).unwrap();
    let (_, m) = api(&ben, Method::GET, &format!("/messages/{id}"), None).await;
    let left = ts(m["deadline"].as_str().unwrap()) - chrono::Utc::now();
    assert!(left > chrono::Duration::minutes(118) && left <= chrono::Duration::minutes(120), "{m}");
}

/// A message held by "Ask me before anything is sent" starts its deadline when the person
/// clicks Send, with the length the sender chose.
#[tokio::test]
async fn a_held_message_starts_its_deadline_at_send() {
    let (ben, anna, _l) = setup().await;
    ben.shared().store.set_hold_outgoing(&anna.id().to_string(), true).unwrap();
    let (status, sent) = api(
        &ben,
        Method::POST,
        "/messages",
        Some(json!({ "from": "dev", "to": "anna/review", "text": "urgent", "deadlineMinutes": 30 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(sent["state"], "held");
    let held_deadline = ts(sent["deadline"].as_str().unwrap());
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let (_, held) = api(&ben, Method::GET, "/held", None).await;
    let seq = held.as_array().unwrap()[0]["seq"].as_i64().unwrap();
    let (status, _) = api(&ben, Method::POST, &format!("/messages/{seq}/send"), None).await;
    assert_eq!(status, StatusCode::OK);
    let id = sent["id"].as_str().unwrap();
    let (_, m) = api(&ben, Method::GET, &format!("/messages/{id}"), None).await;
    let deadline = ts(m["deadline"].as_str().unwrap());
    assert!(deadline > held_deadline, "starts at Send: {deadline} vs {held_deadline}");
    let left = deadline - chrono::Utc::now();
    assert!(left > chrono::Duration::minutes(29) && left <= chrono::Duration::minutes(30), "30 minutes, not 24 hours");
}

/// M14 check: a message with a deadline of one minute to an offline contact waits for one
/// minute. The outbox wakes at the deadline, where Stage 1's expiry ends it.
#[tokio::test]
async fn a_short_deadline_to_an_offline_contact() {
    let (ben, anna, _l) = setup().await;
    let dir = stop(anna).await;
    let (status, sent) = api(
        &ben,
        Method::POST,
        "/messages",
        Some(json!({ "from": "dev", "to": "anna/review", "text": "quick", "deadlineMinutes": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(sent["state"], "queued");
    let next = ben.shared().store.next_outbox_event().unwrap().unwrap();
    assert!(ts(&next) <= ts(sent["deadline"].as_str().unwrap()));
    let left = ts(sent["deadline"].as_str().unwrap()) - chrono::Utc::now();
    assert!(left <= chrono::Duration::minutes(1) && left > chrono::Duration::seconds(50));
    drop(dir);
}

// ---------- MCP ----------

/// No MCP tool reads or changes what happens when a message arrives, runs, held incoming
/// messages or the contact switches: no tool has a name, a description or a parameter for
/// them. `klopf_request` gains only `deadline_minutes`.
#[test]
fn no_mcp_tool_touches_the_settings_of_the_person() {
    let tools = klopf::mcp::KlopfMcp::tool_router().list_all();
    let mut names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "klopf_ask_share",
            "klopf_contacts",
            "klopf_fetch",
            "klopf_inbox",
            "klopf_list",
            "klopf_request",
            "klopf_set_picture",
            "klopf_shares",
            "klopf_status",
            "klopf_task_amend",
            "klopf_task_call",
            "klopf_task_end",
            "klopf_task_propose",
            "klopf_task_tools"
        ]
    );
    for tool in &tools {
        let text = format!(
            "{} {} {}",
            tool.name,
            tool.description.as_deref().unwrap_or_default(),
            serde_json::to_string(&tool.input_schema).unwrap()
        )
        .to_lowercase();
        for word in [
            "on_message",
            "onmessage",
            "on-message",
            "trigger",
            "hold_incoming",
            "holdincoming",
            "resume",
            "runminutes",
            "run_minutes",
            "pass on",
        ] {
            assert!(!text.contains(word), "{} mentions {word}", tool.name);
        }
    }
    let request = tools.iter().find(|t| t.name == "klopf_request").unwrap();
    let schema = serde_json::to_value(&request.input_schema).unwrap();
    assert!(schema["properties"]["deadline_minutes"].is_object(), "{schema}");
}
