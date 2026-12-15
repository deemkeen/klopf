//! SPEC-TASKS, T3: the diagnosis, as steps 1, 2 and 8 of the acceptance test. Ben (the
//! operator) proposes `cert_expiry`; Anna approves it and lets Ben run it at any time. Ben's
//! dispatcher calls `Anna/diagnose` and gets the date; the call is in Anna's timeline. Anna locks
//! everything from Ben: calls get `locked`, a running program ends, a new proposal is refused
//! with `locked`.

mod common;

use std::{path::PathBuf, time::Duration};

use common::*;
use klopf::{proto::msg::now, store::GrantDirection, tasks::proposal::Answer};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const CERT_EXPIRY: &str = "#!/bin/sh\necho \"$1 2027-03-01\"\n";
const CERT_RENEW: &str = "#!/bin/sh\necho renewed \"$1\"\n";
const NAP: &str = "#!/bin/sh\n/bin/sleep 30\n";

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _base: tempfile::TempDir,
    #[allow(dead_code)]
    tools: PathBuf,
}

/// Anna checked a PIN with Ben and lets him propose tasks; Ben's agent dev shares `tools`
/// with Anna's tasks.
async fn world() -> World {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Server");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "dev", "Dispatcher").unwrap().unwrap();
    let ben_id = ben.id().to_string();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let (status, body) =
        api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let base = tempfile::Builder::new().prefix("klopf-diagnosis").tempdir().unwrap();
    let tools = base.path().canonicalize().unwrap().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("cert-expiry.sh"), CERT_EXPIRY).unwrap();
    std::fs::write(tools.join("cert-renew.sh"), CERT_RENEW).unwrap();
    std::fs::write(tools.join("nap.sh"), NAP).unwrap();
    let body = json!({
        "contact": anna.id().to_string(), "agent": "dev", "toAgent": "tasks", "label": "tools",
        "path": tools.to_string_lossy(), "expires": null, "exceptions": [],
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let arrived = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "the grant did not arrive");
    World { ben, anna, _base: base, tools }
}

fn toolbox() -> Value {
    json!({ "tools": [
        { "name": "cert_expiry", "kind": "read", "label": "Read when the certificate of {domain} expires",
          "source": "tools/cert-expiry.sh", "run": ["/bin/sh", "{program}", "{domain}"],
          "params": { "domain": { "type": "word", "max_len": 253 } } },
        { "name": "cert_renew", "kind": "change", "label": "Renew the certificate of {domain}",
          "source": "tools/cert-renew.sh", "run": ["/bin/sh", "{program}", "{domain}"],
          "params": { "domain": { "type": "word", "max_len": 253 } } },
        { "name": "nap", "kind": "read", "label": "Wait a while",
          "source": "tools/nap.sh", "run": ["/bin/sh", "{program}"], "timeout": 60 },
    ] })
}

async fn approvals(d: &TestDaemon) -> Vec<Value> {
    let (status, body) = api(d, Method::GET, "/approvals", None).await;
    assert_eq!(status, StatusCode::OK);
    body.as_array().unwrap().clone()
}

/// The answer from Anna's Klopf to the message `id`, once it is at Ben's.
async fn answer(w: &World, id: &str) -> Answer {
    let anna_id = w.anna.id().to_string();
    let store = &w.ben.shared().store;
    assert!(eventually(10, || store.answer_to(&anna_id, id).unwrap().is_some()).await, "no answer to {id}");
    Answer::of(&store.answer_to(&anna_id, id).unwrap().unwrap().text).expect("an answer")
}

async fn call(w: &World, op: &str, params: Value) -> (StatusCode, Value) {
    let body = json!({ "from": "dev", "to": "Anna/diagnose", "op": op, "params": params, "wait": 20 });
    api(&w.ben, Method::POST, "/tasks/call", Some(body)).await
}

async fn answered(w: &World, op: &str, params: Value) -> Value {
    let (status, r) = call(w, op, params).await;
    assert_eq!(status, StatusCode::OK, "{r}");
    r["answer"].clone()
}

async fn patch_ben(w: &World, body: Value) -> (StatusCode, Value) {
    api(&w.anna, Method::PATCH, &format!("/contacts/{}", w.ben.id()), Some(body)).await
}

#[tokio::test]
async fn steps_1_2_and_8_of_the_acceptance_test() {
    let w = world().await;
    let ben_id = w.ben.id().to_string();

    // 1. Ben proposes the toolbox; Anna approves it and lets Ben run cert_expiry at any time.
    let (status, sent) = api(
        &w.ben,
        Method::POST,
        "/tasks/propose",
        Some(json!({ "from": "dev", "contact": "Anna", "proposal": toolbox() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let mut waiting = None;
    for _ in 0..50 {
        waiting = approvals(&w.anna).await.into_iter().find(|a| a["kind"] == "proposal");
        if waiting.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let seq = waiting.expect("the proposal waits")["seq"].as_i64().unwrap();
    let (_, talk) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(talk.contains("Lock everything from Ben"), "the emergency lock is in Ben's conversation");
    let (status, decided) = api(&w.anna, Method::POST, &format!("/approvals/{seq}/allow"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "approved");

    // Before the diagnosis, Ben sees no agent diagnose.
    let started = std::time::Instant::now();
    let (status, r) = call(&w, "cert_expiry", json!({ "domain": "shop.example" })).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::CONFLICT, Some("not_found")), "{r}");
    assert!(started.elapsed() < Duration::from_secs(10), "a rejected call does not wait it out");

    let (status, body) = patch_ben(&w, json!({ "diagnose": ["cert_renew"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a change tool is no diagnosis: {body}");
    let (status, body) = patch_ben(&w, json!({ "diagnose": ["cert_expiry", "nap"] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let diagnose = w.anna.shared().store.agent("diagnose").unwrap().expect("the agent diagnose exists");
    assert!(diagnose.visible_to_contact(&ben_id));
    assert!(w.anna.shared().store.agents().unwrap().iter().all(|a| a.name != "diagnose"), "not her own agent");
    let (_, contact) = page(&w.anna, &format!("/contacts/{ben_id}/sheet")).await;
    let boxed =
        |tool: &str| contact.split(&format!(r#"name="tool-{tool}""#)).nth(1).map(|s| s.split('>').next().unwrap());
    assert!(boxed("cert_expiry").expect("a box for each read tool").contains(" checked"), "{contact}");
    assert!(!contact.contains("tool-cert_renew"), "only read tools are offered");
    let (_, toolbox) = api(&w.anna, Method::GET, &format!("/toolbox?contact={ben_id}"), None).await;
    assert_eq!(toolbox["diagnosis"], json!(["cert_expiry", "nap"]));

    // 2. Ben's dispatcher calls cert_expiry for shop.example and gets the date.
    let a = answered(&w, "cert_expiry", json!({ "domain": "shop.example" })).await;
    assert_eq!((a["ok"].as_bool(), a["output"].as_str()), (Some(true), Some("shop.example 2027-03-01\n")), "{a}");
    let a = answered(&w, "cert_renew", json!({ "domain": "shop.example" })).await;
    assert_eq!(a["error"], "unknown_op", "a change tool is not in the diagnosis: {a}");
    let a = answered(&w, "cert_expiry", json!({ "domain": "shop.example; reboot" })).await;
    assert_eq!((a["error"].as_str(), a["param"].as_str()), (Some("bad_param"), Some("domain")), "{a}");
    let a = answered(&w, "help", json!({})).await;
    let ops: Vec<&str> = a["ops"].as_array().unwrap().iter().map(|o| o["op"].as_str().unwrap()).collect();
    assert_eq!(ops, ["cert_expiry", "nap"]);

    // The call is in Anna's timeline, with the values and the version that ran.
    let (status, t) = api(&w.anna, Method::GET, "/tasks/diagnose?contact=Ben", None).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    let lines = t["timeline"].as_array().unwrap();
    let ran = lines.iter().find(|l| l["kind"] == "call" && l["op"] == "cert_expiry" && l["sha256"].is_string());
    let ran = ran.expect("the call is in the timeline");
    assert_eq!(ran["sentence"], "🔍 Ben ran: Read when the certificate of shop.example expires. Done.");
    assert_eq!(ran["sha256"], klopf::tasks::sha256_hex(CERT_EXPIRY.as_bytes()));
    assert!(lines.iter().any(|l| l["sentence"] == "You let Ben run at any time: cert_expiry, nap."));
    let (_, tasks_page) = page(&w.anna, "/tasks").await;
    assert!(tasks_page.contains("Read when the certificate of shop.example expires"), "the Tasks page shows it");
    assert!(tasks_page.contains("shop.example 2027-03-01"), "with its output");

    // 8. Anna locks everything from Ben. A running program ends, calls get `locked`, and a new
    // proposal is refused with `locked`.
    let (port, token) = (w.ben.http_port(), api_token(&w.ben));
    let running = tokio::spawn(async move {
        let body = json!({ "from": "dev", "to": "Anna/diagnose", "op": "nap", "wait": 30 });
        let r = klopf::client::local_http_client()
            .post(format!("http://127.0.0.1:{port}/api/tasks/call"))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        (r.status(), r.json::<Value>().await.unwrap())
    });
    let anna = w.anna.shared();
    assert!(
        eventually(10, || anna.store.timeline("diagnose", None).unwrap().iter().any(|e| e.op == "nap")).await,
        "nap started"
    );
    let started = std::time::Instant::now();
    let (status, body) = patch_ben(&w, json!({ "locked": true })).await;
    assert_eq!((status, body["locked"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    let (status, r) = running.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{r}");
    assert_eq!(r["answer"]["error"], "locked", "the running program ended: {r}");
    assert!(started.elapsed() < Duration::from_secs(10));

    let a = answered(&w, "cert_expiry", json!({ "domain": "shop.example" })).await;
    assert_eq!(a["error"], "locked", "{a}");
    let (status, sent) = api(
        &w.ben,
        Method::POST,
        "/tasks/propose",
        Some(json!({ "from": "dev", "contact": "Anna", "proposal": { "remove": ["nap"] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let refused = answer(&w, sent["id"].as_str().unwrap()).await;
    assert_eq!((refused.state.as_str(), refused.error.as_deref()), ("refused", Some("locked")));
    let (_, contact) = page(&w.anna, &format!("/contacts/{ben_id}/sheet")).await;
    assert!(contact.contains("Unlock Ben"));

    // Unlocked, the diagnosis answers again.
    let (status, _) = patch_ben(&w, json!({ "locked": false })).await;
    assert_eq!(status, StatusCode::OK);
    let a = answered(&w, "cert_expiry", json!({ "domain": "shop.example" })).await;
    assert_eq!(a["ok"], true, "{a}");
    let (_, t) = api(&w.anna, Method::GET, "/tasks/diagnose", None).await;
    let sentences: Vec<&str> =
        t["timeline"].as_array().unwrap().iter().filter_map(|l| l["sentence"].as_str()).collect();
    assert!(sentences.contains(&"You locked everything from Ben."), "{sentences:?}");
    assert!(sentences.contains(&"You unlocked Ben."), "{sentences:?}");

    // Emptied, Ben no longer sees diagnose.
    let (status, _) = patch_ben(&w, json!({ "diagnose": [] })).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!w.anna.shared().store.agent("diagnose").unwrap().unwrap().visible_to_contact(&ben_id));
}
