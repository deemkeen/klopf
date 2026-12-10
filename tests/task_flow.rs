//! SPEC-TASKS, T4: a task, as steps 3 to 10 of the acceptance test. Ben (the operator)
//! proposes the task proj-123 with cert_renew and web_reload; Anna approves it with "ask me
//! each time". A change call waits for her Run, a fixed value cannot be changed, a new
//! program version runs only after approval, a changed stored copy is refused, a lock
//! refuses calls, a repeated request ID gets the stored answer, and the end refuses
//! everything. The export holds both versions; a task Anna ends shows "Ended by you".

mod common;

use std::{path::PathBuf, time::Duration};

use common::*;
use klopf::{proto::msg::now, store::GrantDirection, tasks::proposal::Answer};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const CERT_EXPIRY: &str = "#!/bin/sh\necho \"$1 2027-03-01\"\n";
const CERT_RENEW: &str = "#!/bin/sh\necho \"$1\" >> \"$HOME/renewed\"\necho renewed \"$1\"\n";
const CERT_RENEW_2: &str = "#!/bin/sh\necho \"$1\" >> \"$HOME/renewed\"\necho renewed again \"$1\"\n";
const WEB_RELOAD: &str = "#!/bin/sh\necho reloaded\n";

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _base: tempfile::TempDir,
    tools: PathBuf,
}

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

    let base = tempfile::Builder::new().prefix("klopf-task-flow").tempdir().unwrap();
    let tools = base.path().canonicalize().unwrap().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("cert-expiry.sh"), CERT_EXPIRY).unwrap();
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
    World { ben, anna, _base: base, tools }
}

fn cert_expiry() -> Value {
    json!({ "name": "cert_expiry", "kind": "read", "label": "Read when the certificate of {domain} expires",
            "source": "tools/cert-expiry.sh", "run": ["/bin/sh", "{program}", "{domain}"],
            "params": { "domain": { "type": "word", "max_len": 253 } } })
}

fn cert_renew() -> Value {
    json!({ "name": "cert_renew", "kind": "change", "label": "Renew the certificate of {domain}",
            "source": "tools/cert-renew.sh", "run": ["/bin/sh", "{program}", "{domain}"],
            "params": { "domain": { "type": "word", "max_len": 253 } } })
}

fn web_reload() -> Value {
    json!({ "name": "web_reload", "kind": "change", "label": "Reload the web server",
            "source": "tools/web-reload.sh", "run": ["/bin/sh", "{program}"] })
}

fn task(name: &str) -> Value {
    json!({
        "tools": [cert_renew(), web_reload()],
        "name": name,
        "purpose": "PROJ-123: certificate of shop.example expires in 4 days.",
        "days": 3,
        "ops": [
            { "tool": "cert_expiry", "fix": { "domain": "shop.example" } },
            { "tool": "cert_renew", "fix": { "domain": "shop.example" } },
            { "tool": "web_reload" },
        ],
    })
}

async fn approvals(d: &TestDaemon) -> Vec<Value> {
    let (status, body) = api(d, Method::GET, "/approvals", None).await;
    assert_eq!(status, StatusCode::OK);
    body.as_array().unwrap().clone()
}

async fn waiting(d: &TestDaemon, kind: &str) -> Value {
    for _ in 0..75 {
        if let Some(a) = approvals(d).await.into_iter().find(|a| a["kind"] == kind) {
            return a;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("nothing of kind {kind} waits");
}

async fn answer(w: &World, id: &str) -> Answer {
    let anna_id = w.anna.id().to_string();
    let store = &w.ben.shared().store;
    assert!(eventually(15, || store.answer_to(&anna_id, id).unwrap().is_some()).await, "no answer to {id}");
    Answer::of(&store.answer_to(&anna_id, id).unwrap().unwrap().text).expect("an answer")
}

async fn propose(w: &World, proposal: Value) -> (StatusCode, Value) {
    api(&w.ben, Method::POST, "/tasks/propose", Some(json!({ "from": "dev", "contact": "Anna", "proposal": proposal })))
        .await
}

async fn proposed(w: &World, proposal: Value) -> String {
    let (status, sent) = propose(w, proposal).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    sent["id"].as_str().unwrap().to_owned()
}

async fn allow(w: &World, seq: i64, body: Value) -> (StatusCode, Value) {
    api(&w.anna, Method::POST, &format!("/approvals/{seq}/allow"), Some(body)).await
}

async fn call(w: &World, to: &str, op: &str, params: Value, wait: u64) -> (StatusCode, Value) {
    let body = json!({ "from": "dev", "to": to, "op": op, "params": params, "wait": wait });
    api(&w.ben, Method::POST, "/tasks/call", Some(body)).await
}

async fn answered(w: &World, op: &str, params: Value) -> Value {
    let (status, r) = call(w, "Anna/ben-proj-123", op, params, 20).await;
    assert_eq!(status, StatusCode::OK, "{r}");
    r["answer"].clone()
}

/// What cert-renew.sh wrote to its HOME, the task's working folder.
fn renewed(w: &World) -> String {
    let dir = klopf::daemon::calls::work_dir(w.anna.shared(), "ben-proj-123");
    std::fs::read_to_string(dir.join("renewed")).unwrap_or_default()
}

/// The answer to an earlier call, once it arrived at Ben's.
async fn reply_to(w: &World, id: &str) -> Value {
    let anna_id = w.anna.id().to_string();
    let store = &w.ben.shared().store;
    assert!(eventually(15, || store.answer_to(&anna_id, id).unwrap().is_some()).await, "no reply to {id}");
    serde_json::from_str(&store.answer_to(&anna_id, id).unwrap().unwrap().text).unwrap()
}

#[tokio::test]
async fn steps_3_to_10_of_the_acceptance_test() {
    let w = world().await;
    let anna = w.anna.shared();

    // Step 1 in short: the toolbox with cert_expiry.
    let id = proposed(&w, json!({ "tools": [cert_expiry()] })).await;
    let seq = waiting(&w.anna, "proposal").await["seq"].as_i64().unwrap();
    let (status, body) = allow(&w, seq, json!({ "changes": "now" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "--changes is only for a task: {body}");
    let (status, body) = allow(&w, seq, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(answer(&w, &id).await.state, "approved");

    // 3. A wrong sha256 is refused and never shown.
    let mut wrong = task("proj-123");
    wrong["tools"][0]["sha256"] = json!("0".repeat(64));
    let (status, body) = propose(&w, wrong).await;
    if status == StatusCode::OK {
        let refused = answer(&w, body["id"].as_str().unwrap()).await;
        assert_eq!(refused.error.as_deref(), Some("bad_program"), "{refused:?}");
    } else {
        assert_eq!(body["code"], "bad_program", "{body}");
    }
    assert!(approvals(&w.anna).await.is_empty(), "a wrong program is never shown");

    // 5b. A proposal using a tool not in the toolbox is refused and never shown.
    let mut unknown = task("proj-123");
    unknown["ops"] = json!([{ "tool": "rm_everything" }]);
    let refused = answer(&w, &proposed(&w, unknown).await).await;
    assert_eq!((refused.state.as_str(), refused.error.as_deref()), ("refused", Some("bad_proposal")), "{refused:?}");
    let mut long = task("proj-123");
    long["days"] = json!(8);
    let refused = answer(&w, &proposed(&w, long).await).await;
    assert_eq!(refused.error.as_deref(), Some("bad_proposal"), "more than the maximum of 7 days: {refused:?}");
    assert!(approvals(&w.anna).await.is_empty(), "a refused proposal is never shown");

    // 3. The task: Anna sees the plain text with "new program" and approves with "ask me each time".
    let id = proposed(&w, task("proj-123")).await;
    let p = waiting(&w.anna, "proposal").await;
    assert_eq!(p["text"], "Ben would like for 3 days:", "{p}");
    assert_eq!(p["needsChanges"], true);
    let sentences: Vec<&str> = p["ops"].as_array().unwrap().iter().map(|o| o["sentence"].as_str().unwrap()).collect();
    assert_eq!(
        sentences,
        [
            "🔍 Read when the certificate of shop.example expires",
            "✏️ Renew the certificate of shop.example",
            "✏️ Reload the web server"
        ]
    );
    assert!(
        p["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["program"]["summary"].as_str().unwrap().starts_with("new program"))
    );
    let (_, home) = page(&w.anna, "/").await;
    assert!(home.contains("Ben would like for 3 days:"), "Home shows the task");
    assert!(home.contains("ask me each time") && home.contains("PROJ-123: certificate"));
    let seq = p["seq"].as_i64().unwrap();
    let (status, body) = allow(&w, seq, json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a task needs the choice: {body}");
    let (status, body) = allow(&w, seq, json!({ "changes": "ask" })).await;
    assert_eq!((status, body["state"].as_str()), (StatusCode::OK, Some("approved")), "{body}");
    let approved = answer(&w, &id).await;
    assert_eq!((approved.state.as_str(), approved.agent.as_deref()), ("approved", Some("ben-proj-123")));
    assert!(approved.ends_at.is_some());
    let t = anna.store.task("ben-proj-123").unwrap().expect("the task exists");
    assert!(t.ask_each_time);
    assert!(anna.store.agent("ben-proj-123").unwrap().unwrap().visible_to_contact(&w.ben.id().to_string()));

    // A read runs at once.
    let a = answered(&w, "cert_expiry", json!({})).await;
    assert_eq!(a["output"], "shop.example 2027-03-01\n", "{a}");

    // 4. cert_renew waits on Anna's Home until she clicks Run, then runs with shop.example.
    let (status, r) = call(&w, "Anna/ben-proj-123", "cert_renew", json!({}), 2).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::GATEWAY_TIMEOUT, Some("no_answer")), "it waits: {r}");
    let renew_id = r["id"].as_str().unwrap().to_owned();
    let c = waiting(&w.anna, "call").await;
    assert_eq!(c["text"], "Ben would like to run, in the task proj-123:", "{c}");
    assert_eq!(c["ops"][0]["sentence"], "✏️ Renew the certificate of shop.example");
    let (_, home) = page(&w.anna, "/").await;
    assert!(home.contains(">Run<") && home.contains("Lock proj-123"), "Home has Run and the task lock");
    assert_eq!(renewed(&w), "", "nothing ran before Run");
    let (status, body) = allow(&w, c["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!((status, body["state"].as_str()), (StatusCode::OK, Some("ran")), "{body}");
    let a = reply_to(&w, &renew_id).await;
    assert_eq!((a["ok"].as_bool(), a["output"].as_str()), (Some(true), Some("renewed shop.example\n")), "{a}");
    assert_eq!(renewed(&w), "shop.example\n");

    // Refused, it answers refused_by_customer.
    let (_, r) = call(&w, "Anna/ben-proj-123", "web_reload", json!({}), 1).await;
    let reload_id = r["id"].as_str().unwrap().to_owned();
    let c = waiting(&w.anna, "call").await;
    let (status, _) = api(&w.anna, Method::POST, &format!("/approvals/{}/decline", c["seq"]), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply_to(&w, &reload_id).await["error"], "refused_by_customer");

    // 5. A fixed value cannot be changed: bad_param, nothing runs.
    let a = answered(&w, "cert_renew", json!({ "domain": "evil.example" })).await;
    assert_eq!((a["error"].as_str(), a["param"].as_str()), (Some("bad_param"), Some("domain")), "{a}");
    assert!(approvals(&w.anna).await.is_empty(), "a refused call does not wait");

    // 6. A new version of cert-renew.sh: Anna sees the changed lines; calls run the old version
    // until she approves.
    std::fs::write(w.tools.join("cert-renew.sh"), CERT_RENEW_2).unwrap();
    let id = proposed(&w, json!({ "tools": [cert_renew()] })).await;
    let p = waiting(&w.anna, "proposal").await;
    assert_eq!(p["tools"][0]["program"]["state"], "changed", "{p}");
    assert_eq!(p["tools"][0]["program"]["summary"], "changed program, 1 line changed");
    let (_, r) = call(&w, "Anna/ben-proj-123", "cert_renew", json!({}), 1).await;
    let old_id = r["id"].as_str().unwrap().to_owned();
    let c = waiting(&w.anna, "call").await;
    allow(&w, c["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(reply_to(&w, &old_id).await["output"], "renewed shop.example\n", "the old version ran");
    let (status, body) = allow(&w, p["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(answer(&w, &id).await.state, "approved");
    let (_, r) = call(&w, "Anna/ben-proj-123", "cert_renew", json!({}), 1).await;
    let new_id = r["id"].as_str().unwrap().to_owned();
    let c = waiting(&w.anna, "call").await;
    allow(&w, c["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(reply_to(&w, &new_id).await["output"], "renewed again shop.example\n", "the new version runs");

    // 7. The stored copy changes on disk: tool_changed, nothing runs, until Anna approves again.
    let sha2 = klopf::tasks::sha256_hex(CERT_RENEW_2.as_bytes());
    let stored = klopf::daemon::tasks::tools_dir(anna).join(&sha2);
    let mut perms = std::fs::metadata(&stored).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&stored, perms).unwrap();
    std::fs::write(&stored, "#!/bin/sh\necho tampered\n").unwrap();
    let a = answered(&w, "cert_renew", json!({})).await;
    assert_eq!(a["error"], "tool_changed", "{a}");
    assert!(approvals(&w.anna).await.is_empty(), "a changed program does not even wait");
    let id = proposed(&w, json!({ "tools": [cert_renew()] })).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), CERT_RENEW_2, "approved again, the copy is restored");

    // 8. Anna locks the task: calls get `locked`; a waiting call is refused with `locked`.
    let (_, r) = call(&w, "Anna/ben-proj-123", "cert_renew", json!({}), 1).await;
    let waiting_id = r["id"].as_str().unwrap().to_owned();
    waiting(&w.anna, "call").await;
    let (status, t) = api(&w.anna, Method::POST, "/tasks/ben-proj-123/lock", Some(json!({}))).await;
    assert_eq!((status, t["state"].as_str()), (StatusCode::OK, Some("locked")), "{t}");
    assert_eq!(reply_to(&w, &waiting_id).await["error"], "locked");
    let a = answered(&w, "cert_expiry", json!({})).await;
    assert_eq!(a["error"], "locked", "{a}");

    // 9. After unlock, the same request ID gets the stored answer; the program does not run again.
    let (status, _) = api(&w.anna, Method::POST, "/tasks/ben-proj-123/unlock", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let before = renewed(&w);
    let again = klopf::daemon::calls::resend(w.ben.shared(), &new_id).unwrap();
    assert!(again, "the request is sent again");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(reply_to(&w, &new_id).await["output"], "renewed again shop.example\n");
    assert_eq!(renewed(&w), before, "the program did not run a second time");
    assert!(approvals(&w.anna).await.is_empty(), "a known request does not wait again");

    // An amendment: Anna sees what changes; until she approves, the old operations hold.
    let (status, sent) = api(
        &w.ben,
        Method::POST,
        "/tasks/amend",
        Some(json!({ "from": "dev", "to": "Anna/proj-123", "amendment": {
            "ops": [{ "tool": "cert_expiry", "fix": { "domain": "shop.example" } }], "days": 1 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let p = waiting(&w.anna, "proposal").await;
    assert_eq!(p["text"], "Ben would like to change the task proj-123, and 1 day more:", "{p}");
    let changes: Vec<&str> = p["ops"].as_array().unwrap().iter().map(|o| o["change"].as_str().unwrap()).collect();
    assert_eq!(changes, ["same", "remove", "remove"], "{p}");

    // 10. Ben ends the task: the waiting amendment is void, calls get `ended`.
    let (status, sent) =
        api(&w.ben, Method::POST, "/tasks/end", Some(json!({ "from": "dev", "to": "Anna/proj-123" }))).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "done");
    let a = answered(&w, "cert_expiry", json!({})).await;
    assert_eq!(a["error"], "ended", "{a}");
    assert!(approvals(&w.anna).await.is_empty(), "the amendment is void");

    let (status, t) = api(&w.anna, Method::GET, "/tasks/ben-proj-123", None).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!((t["task"]["state"].as_str(), t["task"]["endedBy"].as_str()), (Some("ended"), Some("proposer")));
    let sentences: Vec<&str> =
        t["timeline"].as_array().unwrap().iter().filter_map(|l| l["sentence"].as_str()).collect();
    for s in [
        "Ben proposed the task.",
        "You approved it; its changes ask you each time.",
        "You locked the task.",
        "You unlocked the task.",
        "Ben ended the task.",
    ] {
        assert!(sentences.contains(&s), "{s:?} not in {sentences:?}");
    }
    assert!(sentences.iter().any(|s| s.contains("You refused it.")), "{sentences:?}");

    // The export holds both versions of cert-renew.sh with their approvals.
    let (status, x) = api(&w.anna, Method::GET, "/tasks/ben-proj-123/export", None).await;
    assert_eq!(status, StatusCode::OK, "{x}");
    let renews: Vec<&Value> = x["versions"].as_array().unwrap().iter().filter(|v| v["tool"] == "cert_renew").collect();
    let shas: Vec<&str> = renews.iter().map(|v| v["sha256"].as_str().unwrap()).collect();
    let sha1 = klopf::tasks::sha256_hex(CERT_RENEW.as_bytes());
    assert!(shas.contains(&sha1.as_str()) && shas.contains(&sha2.as_str()), "{x}");
    assert!(renews.iter().all(|v| v["approvedAt"].is_string() && v["program"].is_string()), "with approvals: {x}");
    assert!(x["timeline"].as_array().unwrap().len() >= 5, "and the timeline: {x}");

    // A second task that Anna ends herself shows "Ended by you".
    let id = proposed(&w, json!({ "name": "proj-124", "days": 1, "ops": [{ "tool": "web_reload" }] })).await;
    let p = waiting(&w.anna, "proposal").await;
    let (status, _) = allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "now" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer(&w, &id).await.state, "approved");
    let (status, r) = call(&w, "Anna/ben-proj-124", "web_reload", json!({}), 20).await;
    assert_eq!((status, r["answer"]["output"].as_str()), (StatusCode::OK, Some("reloaded\n")), "runs right away: {r}");
    let token = api_token(&w.anna);
    let (status, html) = post_form(&w.anna, "/tasks/ben-proj-124/lock", &[("token", &token)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("proj-124 from Ben: locked by you.") && html.contains("Unlock proj-124"), "{html}");
    let (status, html) = post_form(&w.anna, "/tasks/ben-proj-124/end", &[("token", &token)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("proj-124 from Ben: ended."), "the page shows the end");
    assert_eq!(anna.store.task("ben-proj-124").unwrap().unwrap().ended_by.as_deref(), Some("you"));
    let (_, t) = api(&w.anna, Method::GET, "/tasks/ben-proj-124", None).await;
    let sentences: Vec<&str> =
        t["timeline"].as_array().unwrap().iter().filter_map(|l| l["sentence"].as_str()).collect();
    assert!(sentences.contains(&"Ended by you."), "{sentences:?}");
    let (_, tasks_page) = page(&w.anna, "/tasks").await;
    assert!(tasks_page.contains("proj-124") && tasks_page.contains("Ended by you."), "the Tasks page shows it");
    let (status, _) = post_form(&w.anna, "/tasks/ben-proj-124/delete", &[("token", &token)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(anna.store.task("ben-proj-124").unwrap().is_none(), "an ended task can be removed");
    let (status, _) = api(&w.anna, Method::DELETE, "/tasks/ben-proj-123", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn an_approved_amendment_changes_the_operations_and_the_days() {
    let w = world().await;
    let anna = w.anna.shared();
    let (status, c) =
        api(&w.anna, Method::PATCH, &format!("/contacts/{}", w.ben.id()), Some(json!({ "maxDays": 2 }))).await;
    assert_eq!((status, c["maxDays"].as_u64()), (StatusCode::OK, Some(2)), "{c}");
    let (status, _) =
        api(&w.anna, Method::PATCH, &format!("/contacts/{}", w.ben.id()), Some(json!({ "maxDays": 0 }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let mut t = task("proj-9");
    t["tools"] = json!([cert_expiry(), web_reload()]);
    t["ops"] = json!([{ "tool": "cert_expiry", "fix": { "domain": "shop.example" } }]);
    t["days"] = json!(3);
    let refused = answer(&w, &proposed(&w, t.clone()).await).await;
    assert_eq!(refused.error.as_deref(), Some("bad_proposal"), "more than Anna's maximum of 2: {refused:?}");
    t["days"] = json!(1);
    let id = proposed(&w, t).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "now" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    let before = anna.store.task("ben-proj-9").unwrap().unwrap();

    let (status, sent) = api(
        &w.ben,
        Method::POST,
        "/tasks/amend",
        Some(json!({ "from": "dev", "to": "Anna/proj-9", "amendment": { "ops": [{ "tool": "web_reload" }], "days": 1 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let p = waiting(&w.anna, "proposal").await;
    assert!(p["needsChanges"].is_null(), "an amendment keeps the choice");
    let changes: Vec<&str> = p["ops"].as_array().unwrap().iter().map(|o| o["change"].as_str().unwrap()).collect();
    assert_eq!(changes, ["new", "remove"], "{p}");
    // Until approval the old operations hold.
    let (_, r) = call(&w, "Anna/ben-proj-9", "web_reload", json!({}), 20).await;
    assert_eq!(r["answer"]["error"], "unknown_op", "{r}");
    let (status, body) = allow(&w, p["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "approved");
    let (_, r) = call(&w, "Anna/ben-proj-9", "web_reload", json!({}), 20).await;
    assert_eq!(r["answer"]["output"], "reloaded\n", "{r}");
    let after = anna.store.task("ben-proj-9").unwrap().unwrap();
    let day = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap();
    assert_eq!(day(&after.ends_at) - day(&before.ends_at), chrono::Duration::days(1), "one day more");
    let (_, t) = api(&w.anna, Method::GET, "/tasks/ben-proj-9", None).await;
    assert!(t.to_string().contains("You approved Ben's change of the task: web_reload."), "{t}");
}
