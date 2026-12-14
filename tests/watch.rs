//! SPEC-TASKS, T4b: `klopf watch`. Steps 3, 4 and 8 of the acceptance test decided in the
//! console instead of on Home: Anna approves proj-123 with "ask me each time", runs a
//! waiting `cert_renew` and sees its output, and locks everything from Ben at a prompt.
//! Enter alone decides nothing. With a pipe as input, `watch` refuses to start.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::*;
use klopf::{client::Client, proto::msg::now, store::GrantDirection, tasks::proposal::Answer};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const CERT_RENEW: &str = "#!/bin/sh\necho renewed \"$1\"\n";
const WEB_RELOAD: &str = "#!/bin/sh\necho reloaded\n";

/// What watch printed, shared with the test.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Vec<u8>>>);

impl Write for Screen {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Screen {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }

    async fn shows(&self, what: &str) {
        assert!(eventually(15, || self.text().contains(what)).await, "watch never showed {what:?}:\n{}", self.text());
    }

    /// Waits until the screen ends with a prompt that holds `what`.
    async fn asks(&self, what: &str) {
        let at_prompt = || {
            let t = self.text();
            t.ends_with("  > ") && t.lines().last().is_some_and(|l| l.contains(what))
        };
        assert!(eventually(15, at_prompt).await, "watch never asked {what:?}:\n{}", self.text());
    }
}

async fn answer(ben: &TestDaemon, anna: &TestDaemon, id: &str) -> Answer {
    let anna_id = anna.id().to_string();
    let store = &ben.shared().store;
    assert!(eventually(15, || store.answer_to(&anna_id, id).unwrap().is_some()).await, "no answer to {id}");
    Answer::of(&store.answer_to(&anna_id, id).unwrap().unwrap().text).expect("an answer")
}

async fn call(ben: &TestDaemon, op: &str) -> String {
    let body = json!({ "from": "dev", "to": "Anna/ben-proj-123", "op": op, "wait": 1 });
    let (status, r) = api(ben, Method::POST, "/tasks/call", Some(body)).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "the call waits for Anna: {r}");
    r["id"].as_str().unwrap().to_owned()
}

async fn reply(ben: &TestDaemon, anna: &TestDaemon, id: &str) -> Value {
    let anna_id = anna.id().to_string();
    let store = &ben.shared().store;
    assert!(eventually(15, || store.answer_to(&anna_id, id).unwrap().is_some()).await, "no reply to {id}");
    serde_json::from_str(&store.answer_to(&anna_id, id).unwrap().unwrap().text).unwrap()
}

#[tokio::test]
async fn steps_3_4_and_8_decided_in_watch() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Server");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "dev", "Dispatcher").unwrap().unwrap();
    let ben_id = ben.id().to_string();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let (status, _) =
        api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": true }))).await;
    assert_eq!(status, StatusCode::OK);
    let base = tempfile::Builder::new().prefix("klopf-watch").tempdir().unwrap();
    let tools = base.path().canonicalize().unwrap().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("cert-renew.sh"), CERT_RENEW).unwrap();
    std::fs::write(tools.join("web-reload.sh"), WEB_RELOAD).unwrap();
    let body = json!({
        "contact": anna.id().to_string(), "agent": "dev", "toAgent": "tasks", "label": "tools",
        "path": tools.to_string_lossy(), "expires": null, "exceptions": [],
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let arrived = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "the grant did not arrive");

    // Anna watches for Ben.
    let client = Client::new(anna.dir.path(), anna.http_port()).unwrap();
    let ben_contact = client.contact("Ben").await.unwrap();
    let screen = Screen::default();
    let (keys, input) = mpsc::channel::<String>(16);
    let mut input = klopf::watch::Input::new(input);
    let watching = {
        let mut out = screen.clone();
        tokio::spawn(async move {
            let w = klopf::watch::Watch {
                client: &client,
                contact: Some(ben_contact),
                pager: false,
                every: Duration::from_millis(200),
            };
            klopf::watch::run(&w, &mut input, &mut out).await
        })
    };
    screen.shows("Waiting for Ben. Ctrl-C ends watching; it decides nothing.").await;

    // 3. Ben proposes proj-123; Anna approves it in watch with "ask me each time".
    let proposal = json!({
        "tools": [
            { "name": "cert_renew", "kind": "change", "label": "Renew the certificate of {domain}",
              "source": "tools/cert-renew.sh", "run": ["/bin/sh", "{program}", "{domain}"],
              "params": { "domain": { "type": "word", "max_len": 253 } } },
            { "name": "web_reload", "kind": "change", "label": "Reload the web server",
              "source": "tools/web-reload.sh", "run": ["/bin/sh", "{program}"] },
            { "name": "uptime", "kind": "read", "label": "Show the uptime", "run": ["/usr/bin/uptime"] },
        ],
        "name": "proj-123",
        "purpose": "PROJ-123: certificate of shop.example expires in 4 days.",
        "days": 3,
        "ops": [ { "tool": "cert_renew", "fix": { "domain": "shop.example" } }, { "tool": "web_reload" } ],
    });
    let (status, sent) = api(
        &ben,
        Method::POST,
        "/tasks/propose",
        Some(json!({ "from": "dev", "contact": "Anna", "proposal": proposal })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    screen.asks("[y] approve").await;
    let shown = screen.text();
    assert!(shown.contains("Ben would like for 3 days:"), "{shown}");
    assert!(shown.contains("  ✏️ Renew the certificate of shop.example\n"), "{shown}");
    assert!(shown.contains("  ✏️ Renew the certificate of ‹domain› · new program, 2 lines"), "{shown}");
    assert!(shown.contains("      runs: /bin/sh {program} {domain}"), "{shown}");
    assert!(
        shown.contains(
            "      domain: a word of letters, digits, dots, underscores, colons and dashes, not starting with a dot or dash, up to 253 characters"
        ),
        "{shown}"
    );
    assert!(shown.contains("Klopf does not check what Ben's programs do."), "{shown}");
    assert!(shown.contains("Ben's words: “PROJ-123: certificate of shop.example expires in 4 days.”"), "{shown}");
    assert!(shown.contains("[s] show program") && shown.contains("[l] lock everything from Ben"), "{shown}");

    // Enter alone decides nothing; `s` shows the program.
    keys.send(String::new()).await.unwrap();
    keys.send("s".into()).await.unwrap();
    screen.shows("echo renewed").await;
    assert!(approvals_of(&anna).await.iter().any(|a| a["kind"] == "proposal"), "still waiting");
    keys.send("y".into()).await.unwrap();
    screen.asks("[e] ask me each time").await;
    keys.send(String::new()).await.unwrap();
    keys.send("e".into()).await.unwrap();
    // The new tool that only reads and no task uses: at any time, or only in a task.
    screen.asks("uptime only looks. Ben may run it:  [a] at any time").await;
    keys.send("a".into()).await.unwrap();
    screen.shows("Approved: ben-proj-123, until ").await;
    assert_eq!(answer(&ben, &anna, sent["id"].as_str().unwrap()).await.state, "approved");
    assert!(anna.shared().store.task("ben-proj-123").unwrap().unwrap().ask_each_time);
    assert_eq!(anna.shared().store.diagnosis(&ben_id).unwrap(), ["uptime"]);

    // 4. cert_renew waits in watch until Anna runs it; she sees the output.
    let renew = call(&ben, "cert_renew").await;
    screen.shows("✏️ Ben is ready to: Renew the certificate of shop.example").await;
    screen.asks("[y] run").await;
    keys.send("y".into()).await.unwrap();
    screen.shows("Ran, exit 0.").await;
    screen.asks("[o] show output").await;
    keys.send("o".into()).await.unwrap();
    screen.shows("renewed shop.example").await;
    assert_eq!(reply(&ben, &anna, &renew).await["output"], "renewed shop.example\n");

    // 8. Another call runs; at the output prompt Anna locks everything from Ben: `l` locks
    // at any prompt.
    let reload = call(&ben, "web_reload").await;
    screen.shows("✏️ Ben is ready to: Reload the web server").await;
    screen.asks("[y] run").await;
    keys.send("y".into()).await.unwrap();
    assert_eq!(reply(&ben, &anna, &reload).await["output"], "reloaded\n");
    screen.asks("[l] lock everything from them").await;
    keys.send("l".into()).await.unwrap();
    screen.shows("Everything from Ben is locked: no call runs").await;
    assert!(client_locked(&anna, &ben_id));
    let body = json!({ "from": "dev", "to": "Anna/ben-proj-123", "op": "cert_renew", "wait": 20 });
    let (_, r) = api(&ben, Method::POST, "/tasks/call", Some(body)).await;
    assert_eq!(r["answer"]["error"], "locked", "{r}");

    // The input ends: watching ends, and nothing more was decided.
    drop(keys);
    let done = tokio::time::timeout(Duration::from_secs(5), watching).await;
    assert!(done.is_err() || done.unwrap().unwrap().is_ok());
}

fn client_locked(anna: &TestDaemon, ben_id: &str) -> bool {
    anna.shared().store.contact(ben_id).unwrap().unwrap().locked
}

async fn approvals_of(d: &TestDaemon) -> Vec<Value> {
    let (_, body) = api(d, Method::GET, "/approvals", None).await;
    body.as_array().unwrap().clone()
}

#[test]
fn watch_with_a_pipe_as_input_refuses_to_start() {
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_klopf"))
        .arg("watch")
        .env("HOME", home.path())
        .stdin(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("klopf watch needs a person at a terminal"), "{err}");
    assert!(!home.path().join("Klopf").exists());
}
