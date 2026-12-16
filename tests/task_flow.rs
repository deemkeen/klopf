//! SPEC-TASKS, T4: a task, as steps 3 to 10 of the acceptance test. Ben (the operator)
//! proposes the task proj-123 with cert_renew and web_reload; Anna approves it with "ask me
//! each time". A change call waits for her Run, a fixed value cannot be changed, a new
//! program version runs only after approval, a changed stored copy is refused, a lock
//! refuses calls, a repeated request ID gets the stored answer, and the end refuses
//! everything. The export holds both versions; a task Anna ends shows "Ended by you".

mod common;

use std::{path::PathBuf, time::Duration};

use common::*;
use klopf::{
    proto::msg::now,
    store::{GrantDirection, TaskState},
    tasks::proposal::Answer,
};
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
    let talk = format!("/contacts/{}", w.ben.id());
    let (_, html) = page(&w.anna, &talk).await;
    assert!(html.contains("Ben would like to work on this computer for 3 days."), "Ben's conversation shows the task");
    assert!(html.contains("PROJ-123: certificate"));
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
    let (_, html) = page(&w.anna, &talk).await;
    assert!(
        html.contains(">Run<") && html.contains("Lock everything from Ben"),
        "Run and the lock, in Ben's conversation"
    );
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
    assert!(sentences.iter().any(|s| s.contains("You refused: ")), "{sentences:?}");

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
    // Deleting the record asks once more.
    let (_, html) = post_form(&w.anna, "/tasks/ben-proj-124/delete", &[("token", &token)]).await;
    assert!(html.contains("Delete the record of proj-124 and its folder with all files in it?"), "{html}");
    let folder = anna.data_dir.join("tasks/ben-proj-124");
    assert!(folder.is_dir(), "not before the second click");
    assert!(anna.store.task("ben-proj-124").unwrap().is_some(), "not before the second click");
    let (status, _) = post_form(&w.anna, "/tasks/ben-proj-124/delete", &[("token", &token), ("step", "do")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(anna.store.task("ben-proj-124").unwrap().is_none(), "an ended task can be removed");
    assert!(!folder.exists(), "its folder goes with it");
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
    // The sheet sets it too.
    let ben_id = w.ben.id().to_string();
    let (_, html) = page(&w.anna, &format!("/contacts/{ben_id}/sheet")).await;
    assert!(html.contains(klopf::http::text::UP_TO_DAYS) && html.contains(r#"value="2""#), "{html}");
    let token = api_token(&w.anna);
    let (status, _) =
        post_form(&w.anna, &format!("/contacts/{ben_id}/max-days"), &[("token", &token), ("days", "3")]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(anna.store.contact(&ben_id).unwrap().unwrap().max_days, 3);
    api(&w.anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "maxDays": 2 }))).await;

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
    let first = p["ops"][0]["sentence"].as_str().unwrap();
    assert!(first.starts_with("New: "), "an added operation says so: {first}");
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

    // A changed tool names the task that uses it.
    let mut reload = web_reload();
    reload["label"] = json!("Reload the web server gently");
    let id = proposed(&w, json!({ "tools": [reload] })).await;
    let p = waiting(&w.anna, "proposal").await;
    assert_eq!(p["tools"][0]["usedBy"], "Used by the task proj-9.", "{p}");
    let (status, _) = api(&w.anna, Method::POST, &format!("/approvals/{}/decline", p["seq"]), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer(&w, &id).await.state, "declined");

    // End takes the task's agent as well as its name.
    let (status, sent) =
        api(&w.ben, Method::POST, "/tasks/end", Some(json!({ "from": "dev", "to": "Anna/ben-proj-9" }))).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "done");
    assert_eq!(anna.store.task("ben-proj-9").unwrap().unwrap().state, klopf::store::TaskState::Ended);
}

#[tokio::test]
async fn a_held_proposal_and_a_held_call_say_so() {
    let w = world().await;
    // A tool that breaks a rule is refused here, with its own code.
    let mut bad = web_reload();
    bad["kind"] = json!("sometimes");
    let (status, body) = propose(&w, json!({ "tools": [bad] })).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_tool")), "{body}");

    let anna_id = w.anna.id().to_string();
    let (status, body) =
        api(&w.ben, Method::PATCH, &format!("/contacts/{anna_id}"), Some(json!({ "holdOutgoing": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, sent) = propose(&w, json!({ "tools": [cert_expiry()] })).await;
    assert_eq!((status, sent["held"].as_bool()), (StatusCode::OK, Some(true)), "{sent}");
    assert!(sent["message"].as_str().unwrap().contains("klopf held"), "{sent}");

    let (status, r) = call(&w, "Anna/diagnose", "cert_expiry", json!({ "domain": "shop.example" }), 5).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::CONFLICT, Some("held")), "{r}");
    assert!(r["id"].is_string() && r["error"].as_str().unwrap().contains("klopf held"), "{r}");
}

#[tokio::test]
async fn an_own_agent_with_the_task_name_is_named_and_the_proposal_waits() {
    let w = world().await;
    let mut t = task("proj-7");
    t["tools"] = json!([cert_expiry(), cert_renew(), web_reload()]);
    proposed(&w, t).await;
    let p = waiting(&w.anna, "proposal").await;
    klopf::daemon::agents::add(w.anna.shared(), "ben-proj-7", "Mine").unwrap().unwrap();
    let (status, body) = allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "now" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("You have an agent named ben-proj-7."), "{body}");
    assert_eq!(waiting(&w.anna, "proposal").await["seq"], p["seq"], "the proposal keeps waiting");
}

#[tokio::test]
async fn before_any_switch_the_answer_is_not_allowed() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Server");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "dev", "Dispatcher").unwrap().unwrap();
    ben.shared().store.set_visible("dev", &anna.id().to_string(), true).unwrap();
    assert!(anna.shared().store.agent("tasks").unwrap().is_none(), "no contact had the switch on yet");
    let (status, body) =
        api(&ben, Method::POST, "/tasks/tools", Some(json!({ "from": "dev", "contact": "Anna" }))).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::CONFLICT, Some("not_allowed")), "{body}");
}

#[tokio::test]
async fn a_new_version_that_no_longer_takes_a_fixed_value_does_not_widen_the_task() {
    let w = world().await;
    let mut t = task("proj-5");
    t["tools"] = json!([cert_expiry()]);
    t["ops"] = json!([{ "tool": "cert_expiry", "fix": { "domain": "shop.example" } }]);
    t["days"] = json!(1);
    let id = proposed(&w, t).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "now" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    let (_, r) = call(&w, "Anna/ben-proj-5", "cert_expiry", json!({}), 20).await;
    assert_eq!(r["answer"]["ok"], true, "{r}");

    // Ben's new version takes only api.example; Anna approves it for the toolbox.
    let mut narrow = cert_expiry();
    narrow["label"] = json!("Read the expiry of {domain}");
    narrow["params"] = json!({ "domain": { "type": "enum", "values": ["api.example"] } });
    let id = proposed(&w, json!({ "tools": [narrow] })).await;
    let p = waiting(&w.anna, "proposal").await;
    let (status, body) = allow(&w, p["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(answer(&w, &id).await.state, "approved");

    // The fixed shop.example no longer fits: the op takes no call, api.example included.
    for params in [json!({ "domain": "api.example" }), json!({})] {
        let (_, r) = call(&w, "Anna/ben-proj-5", "cert_expiry", params, 20).await;
        assert_eq!(r["answer"]["error"], "tool_changed", "{r}");
    }
    let (_, r) = call(&w, "Anna/ben-proj-5", "help", json!({}), 20).await;
    assert_eq!(r["answer"]["ops"], json!([]), "help lists no changed op: {r}");
    let (_, v) = api(&w.anna, Method::GET, "/tasks/ben-proj-5", None).await;
    assert!(v.to_string().contains("cert_expiry: the tool changed since this task was approved"), "{v}");
    // The call that ran keeps the sentence of the version that ran.
    assert!(v.to_string().contains("Read when the certificate of shop.example expires"), "{v}");
}

#[tokio::test]
async fn an_agent_the_contact_cannot_see_sends_nothing() {
    let w = world().await;
    klopf::daemon::agents::add(w.ben.shared(), "ops", "Hidden").unwrap().unwrap();
    let (status, r) =
        api(&w.ben, Method::POST, "/tasks/tools", Some(json!({ "from": "ops", "contact": "Anna" }))).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::BAD_REQUEST, Some("not_sent")), "{r}");
    assert!(r["error"].as_str().unwrap().contains("ops is hidden from Anna"), "{r}");
    let body = json!({ "from": "ops", "to": "Anna/diagnose", "op": "cert_expiry", "params": {} });
    let (status, r) = api(&w.ben, Method::POST, "/tasks/call", Some(body)).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::BAD_REQUEST, Some("not_sent")), "{r}");
    let body = json!({ "from": "dev", "to": "Anna/Bad_Name", "op": "cert_expiry", "params": {} });
    let (status, r) = api(&w.ben, Method::POST, "/tasks/call", Some(body)).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_call")), "{r}");
}

#[tokio::test]
async fn approving_checks_again_and_a_new_parameter_does_not_open_a_task() {
    let w = world().await;
    // The toolbox gets web_reload and cert_expiry.
    let id = proposed(&w, json!({ "tools": [web_reload(), cert_expiry()] })).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    // A removal, with a new tool so that it waits, arrives while no task uses web_reload; then
    // a task that uses it is approved.
    let removal = proposed(&w, json!({ "tools": [cert_renew()], "remove": ["web_reload"] })).await;
    let first = waiting(&w.anna, "proposal").await;
    let mut t = task("proj-6");
    t["tools"] = json!([]);
    t["ops"] = json!([{ "tool": "web_reload" }, { "tool": "cert_expiry", "fix": { "domain": "shop.example" } }]);
    t["days"] = json!(1);
    let id = proposed(&w, t).await;
    let task_seq = loop {
        let a = approvals(&w.anna).await;
        if let Some(p) = a.iter().find(|p| p["seq"] != first["seq"] && p["kind"] == "proposal") {
            break p["seq"].as_i64().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    allow(&w, task_seq, json!({ "changes": "now" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    let (status, r) = allow(&w, first["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{r}");
    assert!(r["error"].as_str().unwrap().contains("used by the task proj-6"), "{r}");
    api(&w.anna, Method::POST, &format!("/approvals/{}/decline", first["seq"]), Some(json!({}))).await;
    assert_eq!(answer(&w, &removal).await.state, "declined");

    // A new version of cert_expiry with another parameter: the op is changed.
    let mut more = cert_expiry();
    more["params"]["port"] = json!({ "type": "int", "min": 1, "max": 65535, "default": "443" });
    let id = proposed(&w, json!({ "tools": [more] })).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    let (_, r) = call(&w, "Anna/ben-proj-6", "cert_expiry", json!({ "port": "22" }), 20).await;
    assert_eq!(r["answer"]["error"], "tool_changed", "{r}");
    let (_, r) = call(&w, "Anna/ben-proj-6", "web_reload", json!({}), 20).await;
    assert_eq!(r["answer"]["ok"], true, "the other op still runs: {r}");

    // tasks takes no calls; Klopf's own agents keep their visibility.
    let (status, r) = call(&w, "Anna/tasks", "x", json!({}), 5).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_call")), "{r}");
    let (status, _) =
        api(&w.anna, Method::PUT, "/agents/ben-proj-6/visibility", Some(json!({ "contacts": ["*"] }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_waiting_call_runs_only_with_what_the_person_saw_and_a_held_answer_reaches_no_agent() {
    let w = world().await;
    let mut t = task("proj-7");
    t["ops"] = json!([{ "tool": "cert_renew", "fix": { "domain": "shop.example" } }]);
    t["days"] = json!(1);
    let id = proposed(&w, t).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "ask" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    let (status, r) = call(&w, "Anna/ben-proj-7", "cert_renew", json!({}), 2).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "it waits for Anna: {r}");
    let call_id = r["id"].as_str().unwrap().to_owned();
    let waits = waiting(&w.anna, "call").await;
    // While it waits, an amendment fixes another domain.
    let amend = json!({ "from": "dev", "to": "Anna/proj-7",
                        "amendment": { "ops": [{ "tool": "cert_renew", "fix": { "domain": "other.example" } }] } });
    let (status, sent) = api(&w.ben, Method::POST, "/tasks/amend", Some(amend)).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "approved");
    allow(&w, waits["seq"].as_i64().unwrap(), json!({})).await;
    assert_eq!(reply_to(&w, &call_id).await["error"], "tool_changed");
    assert_eq!(renewed(&w), "", "nothing ran");

    // Ben holds what comes from Anna: the answer of a call reaches no agent.
    let anna_id = w.anna.id().to_string();
    let (status, _) =
        api(&w.ben, Method::PATCH, &format!("/contacts/{anna_id}"), Some(json!({ "holdIncoming": true }))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, r) = call(&w, "Anna/ben-proj-7", "help", json!({}), 20).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::CONFLICT, Some("held")), "{r}");
}

#[tokio::test]
async fn a_removed_contacts_tasks_stay_on_the_tasks_page() {
    let w = world().await;
    let mut t = task("proj-8");
    t["tools"] = json!([web_reload()]);
    t["ops"] = json!([{ "tool": "web_reload" }]);
    t["days"] = json!(1);
    let id = proposed(&w, t).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "now" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    let (status, _) = api(&w.anna, Method::DELETE, &format!("/contacts/{}", w.ben.id()), None).await;
    assert!(status.is_success(), "{status}");
    let (_, html) = page(&w.anna, "/tasks").await;
    let short = &w.ben.id().to_string()[..8];
    assert!(html.contains("proj-8") && html.contains(&format!("a removed contact ({short})")), "{html}");
    let (_, v) = api(&w.anna, Method::GET, "/tasks/ben-proj-8", None).await;
    assert!(v["task"]["who"].as_str().unwrap().starts_with("a removed contact"), "{v}");
}

/// A task that runs and one tool in the diagnosis, then the contact goes. Nothing here waits
/// for Klopf's round in the background: that must not be what ends them.
async fn nothing_is_left_after(block: bool) -> World {
    let w = world().await;
    let mut t = task("proj-8");
    t["tools"] = json!([web_reload(), cert_expiry()]);
    t["ops"] = json!([{ "tool": "web_reload" }]);
    t["days"] = json!(1);
    let id = proposed(&w, t).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "now" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");
    let ben = w.ben.id().to_string();
    let contact = format!("/contacts/{ben}");
    let (status, _) = api(&w.anna, Method::PATCH, &contact, Some(json!({ "diagnose": ["cert_expiry"] }))).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = match block {
        true => api(&w.anna, Method::POST, &format!("{contact}/block"), None).await,
        false => api(&w.anna, Method::DELETE, &contact, None).await,
    };
    assert!(status.is_success(), "{status}");
    let store = &w.anna.shared().store;
    let task = store.task("ben-proj-8").unwrap().unwrap();
    assert_eq!((task.state, task.ended_by.as_deref()), (TaskState::Ended, Some("contact")));
    assert!(store.diagnosis(&ben).unwrap().is_empty());
    assert!(!store.may_propose(&ben).unwrap());
    w
}

#[tokio::test]
async fn a_blocked_contact_keeps_no_task_and_no_diagnosis() {
    nothing_is_left_after(true).await;
}

#[tokio::test]
async fn a_contact_removed_and_linked_again_at_once_keeps_no_task_and_no_diagnosis() {
    let w = nothing_is_left_after(false).await;
    link_by_invite(&w.ben, &w.anna).await;
    let ben = w.ben.id().to_string();
    w.anna.shared().store.set_verified(&ben, &now()).unwrap();
    let (_, r) = call(&w, "Anna/ben-proj-8", "web_reload", json!({}), 20).await;
    assert!(r["answer"]["ok"] != true, "{r}");
    let (_, agents) = api(&w.ben, Method::GET, &format!("/contacts/{}/agents", w.anna.id()), None).await;
    assert_eq!(agents, json!([]), "Ben sees neither the task nor diagnose nor tasks");
}

#[tokio::test]
async fn a_call_waiting_behind_a_running_one_obeys_a_lock_made_meanwhile() {
    let w = world().await;
    std::fs::write(w.tools.join("slow.sh"), "#!/bin/sh\necho started\n/bin/sleep 5\necho done\n").unwrap();
    let slow = json!({ "name": "slow", "kind": "change", "label": "Work slowly",
                       "source": "tools/slow.sh", "run": ["/bin/sh", "{program}"] });
    let t = json!({ "tools": [slow, web_reload()], "name": "proj-8", "purpose": "PROJ-8: two calls.", "days": 1,
                    "ops": [{ "tool": "slow" }, { "tool": "web_reload" }] });
    let id = proposed(&w, t).await;
    let p = waiting(&w.anna, "proposal").await;
    allow(&w, p["seq"].as_i64().unwrap(), json!({ "changes": "now" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");

    // The first call runs; the second waits for it.
    let (status, r) = call(&w, "Anna/ben-proj-8", "slow", json!({}), 1).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{r}");
    let first = r["id"].as_str().unwrap().to_owned();
    let (status, r) = call(&w, "Anna/ben-proj-8", "web_reload", json!({}), 1).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{r}");
    let second = r["id"].as_str().unwrap().to_owned();

    // Anna locks the task: the running program ends with what it wrote; the next does not start.
    let (status, _) = api(&w.anna, Method::POST, "/tasks/ben-proj-8/lock", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let a = reply_to(&w, &first).await;
    assert_eq!((a["error"].as_str(), a["output"].as_str()), (Some("locked"), Some("started\n")), "{a}");
    let b = reply_to(&w, &second).await;
    assert_eq!(b["error"], "locked", "{b}");
    assert!(b.get("output").is_none_or(Value::is_null), "it never started: {b}");

    // The timeline says the first started and the second did not run.
    let (_, view) = api(&w.anna, Method::GET, "/tasks/ben-proj-8", None).await;
    let lines = view.to_string();
    assert!(lines.contains("Started, then ended: locked."), "{lines}");
    assert!(lines.contains("Klopf refused: ") && lines.contains(", because everything from Ben is locked."), "{lines}");
}

#[tokio::test]
async fn a_call_to_an_ordinary_agent_is_refused_and_reaches_no_inbox() {
    let w = world().await;
    klopf::daemon::agents::add(w.anna.shared(), "books", "Bookkeeping").unwrap().unwrap();
    let ben_id = w.ben.id().to_string();
    klopf::daemon::agents::set_visible(w.anna.shared(), "books", &ben_id, true).unwrap();
    let (status, r) = call(&w, "Anna/books", "help", json!({}), 20).await;
    assert_eq!((status, r["code"].as_str()), (StatusCode::CONFLICT, Some("not_found")), "{r}");
    let (status, inbox) = api(&w.anna, Method::GET, "/inbox?agent=books&peek=true", None).await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    assert_eq!(inbox.as_array().map(Vec::len), Some(0), "nothing arrived for books: {inbox}");
}

/// SPEC-APPS: a call of a task is an ordinary message with `op` in it. So a plain message can
/// start an approved tool, and an app must not be able to send one.
#[tokio::test]
async fn an_app_cannot_call_a_task_with_a_message() {
    let w = world().await;
    proposed(&w, json!({ "tools": [cert_expiry()] })).await;
    let seq = waiting(&w.anna, "proposal").await["seq"].as_i64().unwrap();
    assert_eq!(allow(&w, seq, json!({})).await.0, StatusCode::OK);
    let mut t = task("proj-123");
    t["tools"] = json!([]);
    t["ops"] = json!([{ "tool": "cert_expiry", "fix": { "domain": "shop.example" } }]);
    let id = proposed(&w, t).await;
    let seq = waiting(&w.anna, "proposal").await["seq"].as_i64().unwrap();
    allow(&w, seq, json!({ "changes": "ask" })).await;
    assert_eq!(answer(&w, &id).await.state, "approved");

    let port = open_for_apps(&w.ben).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Anna"], "askFirst": false });
    let (status, app) = api(&w.ben, Method::POST, "/apps", Some(new)).await;
    assert_eq!(status, StatusCode::CREATED, "{app}");
    let key = app["key"].as_str().unwrap();
    for text in [r#"{"op":"cert_expiry"}"#, " {\"op\": \"help\"}\n"] {
        let args = json!({ "to": "anna/ben-proj-123", "text": text });
        let said = app_tool(port, key, "klopf_request", args).await.unwrap_err();
        assert!(said.contains("no calls or proposals"), "{said}");
    }
    assert_eq!(w.ben.shared().store.written_since("claude-app", "2020-01-01T00:00:00Z").unwrap(), 0);

    // Why the rule is needed: the same text from an ordinary agent runs the tool.
    let body = json!({ "from": "dev", "to": "anna/ben-proj-123", "text": r#"{"op":"cert_expiry"}"# });
    let (_, m) = api(&w.ben, Method::POST, "/messages", Some(body)).await;
    let a = reply_to(&w, m["id"].as_str().unwrap()).await;
    assert_eq!(a["output"], "shop.example 2027-03-01\n", "{a}");
}
