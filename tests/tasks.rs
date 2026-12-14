//! SPEC-TASKS, T1: the toolbox. Ben (the operator) proposes tools to Anna (the customer); Anna's
//! Klopf fetches the program from the folder Ben shares with her agent `tasks`, checks its
//! hash, and the proposal waits until Anna decides. A wrong hash is refused before Anna sees
//! anything; a stored program that changed is not run; a new version waits for approval while
//! the approved one stays.

mod common;

use std::path::PathBuf;

use common::*;
use klopf::{proto::msg::now, store::GrantDirection, tasks::proposal::Answer};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const HELLO: &str = "#!/bin/sh\necho hello\n";

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _base: tempfile::TempDir,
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

    let (status, body) =
        api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": true }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "only a verified contact: {body}");
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let (status, body) =
        api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mayPropose"], true);
    let tasks = anna.shared().store.agent("tasks").unwrap().expect("the agent tasks exists");
    assert!(tasks.visible_to_contact(&ben_id));
    assert!(anna.shared().store.agents().unwrap().iter().all(|a| a.name != "tasks"), "not among her own agents");

    let base = tempfile::Builder::new().prefix("klopf-tasks").tempdir().unwrap();
    let tools = base.path().canonicalize().unwrap().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("hello.sh"), HELLO).unwrap();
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

fn hello_tool() -> Value {
    json!({ "name": "hello", "kind": "read", "label": "Say hello", "source": "tools/hello.sh",
            "run": ["/bin/sh", "{program}"] })
}

async fn propose(w: &World, proposal: Value) -> (StatusCode, Value) {
    api(&w.ben, Method::POST, "/tasks/propose", Some(json!({ "from": "dev", "contact": "Anna", "proposal": proposal })))
        .await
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

/// Runs `klopf` against a daemon: whether it worked, its output, and its errors.
async fn cli(d: &TestDaemon, args: &[&str]) -> (bool, String, String) {
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_klopf"))
        .arg("--data-dir")
        .arg(d.dir.path())
        .arg("--port")
        .arg(d.http_port().to_string())
        .env("HOME", d.dir.path())
        .env_remove("KLOPF_DATA_DIR")
        .env_remove("KLOPF_PORT")
        .args(args)
        .output()
        .await
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

async fn works(d: &TestDaemon, args: &[&str]) -> String {
    let (ok, out, err) = cli(d, args).await;
    assert!(ok, "{args:?}: {out}{err}");
    out
}

async fn fails(d: &TestDaemon, args: &[&str]) -> String {
    let (ok, out, err) = cli(d, args).await;
    assert!(!ok, "{args:?} worked: {out}");
    err
}

/// Ben proposes, Anna approves.
async fn approved(w: &World, proposal: Value) {
    let (status, sent) = propose(w, proposal).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let a = waiting_proposal(w).await;
    let seq = a["seq"].as_i64().unwrap();
    let how = if a["needsChanges"] == true { json!({ "changes": "ask" }) } else { json!({}) };
    let (status, decided) = api(&w.anna, Method::POST, &format!("/approvals/{seq}/allow"), Some(how)).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(answer(w, sent["id"].as_str().unwrap()).await.state, "approved");
}

async fn waiting_proposal(w: &World) -> Value {
    let mut found = None;
    for _ in 0..50 {
        found = approvals(&w.anna).await.into_iter().find(|a| a["kind"] == "proposal");
        if found.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    found.expect("the proposal waits")
}

#[tokio::test]
async fn a_proposal_waits_is_approved_and_fills_the_toolbox() {
    let w = world().await;
    let (status, sent) = propose(&w, json!({ "tools": [hello_tool()] })).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let id = sent["id"].as_str().unwrap().to_owned();
    assert!(sent["message"].as_str().unwrap().contains("the inbox of dev"));

    let a = waiting_proposal(&w).await;
    assert_eq!(a["text"], "Ben would like these tools:");
    assert_eq!(a["tools"][0]["sentence"], "🔍 Say hello");
    assert_eq!(a["tools"][0]["program"]["summary"], "new program, 2 lines");
    assert!(a["note"].as_str().unwrap().contains("Ben is responsible"));
    let sha = klopf::tasks::sha256_hex(HELLO.as_bytes());
    assert_eq!(a["tools"][0]["program"]["sha256"], sha);
    // The program is stored read-only before the approval, and nothing is in the toolbox yet.
    let stored = w.anna.dir.path().join("tools").join(&sha);
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), HELLO);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&stored).unwrap().permissions().mode() & 0o777, 0o400);
    }
    let ben_id = w.ben.id().to_string();
    let (_, toolbox) = api(&w.anna, Method::GET, &format!("/toolbox?contact={ben_id}"), None).await;
    assert_eq!(toolbox["tools"], json!([]));
    // The program can be read before the approval.
    let (status, detail) =
        api(&w.anna, Method::GET, &format!("/toolbox?contact={ben_id}&tool=hello&version={sha}"), None).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["program"], HELLO);

    // Ben's conversation shows it with the program behind "Show the program"; the sheet has
    // the switch.
    let (_, talk) = page(&w.anna, &format!("/contacts/{ben_id}")).await;
    for part in ["Ben would like these tools:", "Say hello", "new program, 2 lines", "echo hello", "Ben is responsible"]
    {
        assert!(talk.contains(part), "Ben's conversation lacks {part}");
    }
    let (_, contact) = page(&w.anna, &format!("/contacts/{ben_id}/advanced")).await;
    assert!(contact.contains("Ben may propose tasks"));

    let seq = a["seq"].as_i64().unwrap();
    let (status, decided) = api(&w.anna, Method::POST, &format!("/approvals/{seq}/allow"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["state"], "approved");
    assert_eq!(answer(&w, &id).await.state, "approved");

    let (_, toolbox) = api(&w.anna, Method::GET, &format!("/toolbox?contact={ben_id}"), None).await;
    assert_eq!(toolbox["tools"][0]["tool"]["name"], "hello");
    assert_eq!(toolbox["tools"][0]["tool"]["sha256"], sha);
    let (_, tasks_page) = page(&w.anna, "/tasks").await;
    assert!(tasks_page.contains("Ben&#39;s toolbox") || tasks_page.contains("Ben's toolbox"), "{tasks_page}");
    assert!(tasks_page.contains("Say hello"));

    // Ben reads the toolbox Anna keeps for him; the answer stays out of dev's inbox.
    let (status, remote) =
        api(&w.ben, Method::POST, "/tasks/tools", Some(json!({ "from": "dev", "contact": "Anna" }))).await;
    assert_eq!(status, StatusCode::OK, "{remote}");
    assert_eq!(remote["tools"][0]["name"], "hello");
    let (_, inbox) = api(&w.ben, Method::GET, "/inbox?agent=dev", None).await;
    let texts: Vec<String> = inbox["messages"]
        .as_array()
        .or(inbox.as_array())
        .unwrap()
        .iter()
        .map(|m| m["text"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(texts.len(), 1, "only the answer to the proposal: {texts:?}");
    assert!(texts[0].contains("approved"));

    // A stored copy that changed is not run; one that is gone is written again.
    let shared = w.anna.shared();
    let ok = klopf::daemon::tasks::program_path(shared, &ben_id, &sha).unwrap();
    assert_eq!(ok.unwrap(), stored);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stored, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(&stored, "#!/bin/sh\nrm -rf /\n").unwrap();
    let refused = klopf::daemon::tasks::program_path(shared, &ben_id, &sha).unwrap().unwrap_err();
    assert!(refused.contains("changed"), "{refused}");
    std::fs::remove_file(&stored).unwrap();
    klopf::daemon::tasks::program_path(shared, &ben_id, &sha).unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), HELLO);
}

#[tokio::test]
async fn a_wrong_hash_is_refused_before_anyone_sees_it() {
    let w = world().await;
    // Ben's own Klopf checks the hash it is given against the file.
    let mut tool = hello_tool();
    tool["sha256"] = json!("0".repeat(64));
    let (status, body) = propose(&w, json!({ "tools": [tool.clone()] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "bad_program");

    // Sent past that check, Anna's Klopf refuses it after fetching.
    let text = json!({ "kind": "task.propose", "tools": [tool] }).to_string();
    let m = klopf::daemon::messages::send(w.ben.shared(), "dev", "Anna/tasks", &text, None, None).unwrap().unwrap();
    let a = answer(&w, &m.id).await;
    assert_eq!((a.state.as_str(), a.error.as_deref()), ("refused", Some("bad_program")));
    assert!(a.reason.unwrap().contains("does not match its sha256"));
    assert!(approvals(&w.anna).await.is_empty(), "nothing waits");

    // A broken rule is refused the same way, with the rule's sentence.
    let bad =
        json!({ "kind": "task.propose", "tools": [{ "name": "x", "kind": "read", "label": "X", "run": ["sh"] }] });
    let m = klopf::daemon::messages::send(w.ben.shared(), "dev", "Anna/tasks", &bad.to_string(), None, None)
        .unwrap()
        .unwrap();
    let a = answer(&w, &m.id).await;
    assert_eq!(a.error.as_deref(), Some("bad_tool"));
    assert!(a.reason.unwrap().contains("absolute path"));
}

#[tokio::test]
async fn a_changed_program_waits_and_the_approved_one_stays() {
    let w = world().await;
    let (_, sent) = propose(&w, json!({ "tools": [hello_tool()] })).await;
    let a = waiting_proposal(&w).await;
    api(&w.anna, Method::POST, &format!("/approvals/{}/allow", a["seq"]), Some(json!({}))).await;
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "approved");
    let old = klopf::tasks::sha256_hex(HELLO.as_bytes());

    let changed = "#!/bin/sh\necho hello again\n";
    std::fs::write(w.tools.join("hello.sh"), changed).unwrap();
    let (_, sent) = propose(&w, json!({ "tools": [hello_tool()] })).await;
    let a = waiting_proposal(&w).await;
    assert_eq!(a["tools"][0]["program"]["summary"], "changed program, 1 line changed");
    let ben_id = w.ben.id().to_string();
    let new = klopf::tasks::sha256_hex(changed.as_bytes());
    let (_, detail) =
        api(&w.anna, Method::GET, &format!("/toolbox?contact={ben_id}&tool=hello&version={new}"), None).await;
    assert_eq!(detail["diff"][1], json!({ "op": "removed", "line": "echo hello" }));
    assert_eq!(detail["sha256"], new);

    // Until it is approved, the approved version stays; declined, it stays for good.
    let (_, toolbox) = api(&w.anna, Method::GET, &format!("/toolbox?contact={ben_id}"), None).await;
    assert_eq!(toolbox["tools"][0]["tool"]["sha256"], old);
    let (_, decided) = api(&w.anna, Method::POST, &format!("/approvals/{}/decline", a["seq"]), Some(json!({}))).await;
    assert_eq!(decided["state"], "declined");
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "declined");
    let (_, toolbox) = api(&w.anna, Method::GET, &format!("/toolbox?contact={ben_id}"), None).await;
    assert_eq!(toolbox["tools"][0]["tool"]["sha256"], old);
}

#[tokio::test]
async fn without_the_switch_a_proposal_is_refused() {
    let w = world().await;
    let ben_id = w.ben.id().to_string();
    let (status, _) =
        api(&w.anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": false }))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!w.anna.shared().store.agent("tasks").unwrap().unwrap().visible_to_contact(&ben_id));
    let (_, sent) = propose(&w, json!({ "tools": [hello_tool()] })).await;
    let a = answer(&w, sent["id"].as_str().unwrap()).await;
    assert_eq!(a.error.as_deref(), Some("not_allowed"));
    assert_eq!(a.reason.as_deref(), Some("Anna has not allowed you to propose tasks."));

    // Klopf's names stay Klopf's.
    for name in ["tasks", "diagnose"] {
        let e = klopf::daemon::agents::add(w.anna.shared(), name, "").unwrap().unwrap_err();
        assert_eq!(e, klopf::daemon::agents::AddError::Reserved);
    }
    assert!(!w.anna.shared().store.delete_agent("tasks").unwrap());
}

#[tokio::test]
async fn both_sides_learn_why_a_proposal_did_not_arrive() {
    let w = world().await;
    let ben_id = w.ben.id().to_string();
    let sheet = format!("/contacts/{ben_id}/sheet");
    assert!(works(&w.anna, &["contacts"]).await.contains("checked with a PIN, may propose tasks"));
    works(&w.anna, &["contact", "tasks", "Ben", "off"]).await;
    let contacts = works(&w.anna, &["contacts"]).await;
    assert!(!contacts.contains("may propose tasks"), "{contacts}");
    assert!(!works(&w.anna, &["approvals"]).await.contains("wanted to propose"));

    let file = w.tools.join("proposal.json");
    std::fs::write(&file, json!({ "tools": [hello_tool()] }).to_string()).unwrap();
    let file = file.to_string_lossy().into_owned();
    // Ben sees the reason at once.
    let err = fails(&w.ben, &["task", "propose", "--from", "dev", "Anna", &file]).await;
    assert!(err.contains("Anna has not allowed you to propose tasks."), "{err}");

    // Anna sees that Ben tried, and how to allow it.
    let out = works(&w.anna, &["approvals"]).await;
    assert!(out.contains("Ben wanted to propose something on"), "{out}");
    assert!(out.contains("`klopf contact tasks ben on`"), "{out}");
    assert!(page(&w.anna, &sheet).await.1.contains("Ben wanted to propose something on"));

    // Allowed, nothing is said any more, and the next proposal waits for Anna.
    works(&w.anna, &["contact", "tasks", "Ben", "on"]).await;
    works(&w.anna, &["contact", "tasks", "Ben", "off"]).await;
    assert!(!works(&w.anna, &["approvals"]).await.contains("wanted to propose"));
    assert!(!page(&w.anna, &sheet).await.1.contains("wanted to propose"));
    works(&w.anna, &["contact", "tasks", "Ben", "on"]).await;
    let out = works(&w.ben, &["task", "propose", "--from", "dev", "Anna", &file]).await;
    assert!(out.contains("The answer arrives in the inbox of dev."), "{out}");
    waiting_proposal(&w).await;
}

#[tokio::test]
async fn the_diagnosis_takes_one_tool_more_or_less() {
    let w = world().await;
    let mut second = hello_tool();
    second["name"] = json!("hi");
    approved(&w, json!({ "tools": [hello_tool(), second] })).await;
    let ben_id = w.ben.id().to_string();
    let diagnosis = || w.anna.shared().store.diagnosis(&ben_id).unwrap();

    works(&w.anna, &["contact", "diagnose", "Ben", "--add", "hi"]).await;
    works(&w.anna, &["contact", "diagnose", "Ben", "--add", "hello"]).await;
    assert_eq!(diagnosis(), ["hello", "hi"]);
    let out = works(&w.anna, &["contact", "diagnose", "Ben", "--remove", "hi"]).await;
    assert!(out.contains("hello") && !out.contains("hi,"), "{out}");
    assert_eq!(diagnosis(), ["hello"]);
    let err = fails(&w.anna, &["contact", "diagnose", "Ben", "--remove", "hi"]).await;
    assert!(err.contains("hi is not among the tools"), "{err}");
    fails(&w.anna, &["contact", "diagnose", "Ben", "--add", "nothing"]).await;
    fails(&w.anna, &["contact", "diagnose", "Ben", "hi", "--add", "hello"]).await;
    assert_eq!(diagnosis(), ["hello"]);
    // The last one out: Ben no longer sees diagnose.
    works(&w.anna, &["contact", "diagnose", "Ben", "--remove", "hello"]).await;
    assert!(!w.anna.shared().store.agent("diagnose").unwrap().unwrap().visible_to_contact(&ben_id));
}

#[tokio::test]
async fn tools_tasks_and_agents_are_removed_from_the_cli_and_the_page() {
    let w = world().await;
    let ben_id = w.ben.id().to_string();
    let mut second = hello_tool();
    second["name"] = json!("hi");
    approved(
        &w,
        json!({ "tools": [hello_tool(), second], "name": "greet", "purpose": "Say hello", "days": 1,
                "ops": [{ "tool": "hello" }] }),
    )
    .await;
    works(&w.anna, &["contact", "diagnose", "Ben", "hello", "hi"]).await;
    let names = || -> Vec<String> {
        w.anna.shared().store.toolbox(&ben_id).unwrap().into_iter().map(|t| t.tool.name).collect()
    };

    let tasks = works(&w.anna, &["tasks"]).await;
    assert!(tasks.contains("🔍 Only looks."), "{tasks}");
    // The task uses it, so it stays; and the task stays until it has ended.
    let err = fails(&w.anna, &["toolbox", "Ben", "hello", "--remove"]).await;
    assert!(err.contains("klopf task end ben-greet"), "{err}");
    fails(&w.anna, &["task", "remove", "ben-greet"]).await;
    assert_eq!(names(), ["hello", "hi"]);

    // On the page it asks once more.
    let token = api_token(&w.anna);
    let fields = [("token", token.as_str()), ("contact", ben_id.as_str()), ("tool", "hi")];
    let (_, html) = post_form(&w.anna, "/toolbox/remove", &fields).await;
    assert!(html.contains("Remove hi?"), "{html}");
    assert_eq!(names(), ["hello", "hi"]);
    let (_, html) = post_form(&w.anna, "/toolbox/remove", &[&fields[..], &[("step", "do")]].concat()).await;
    assert!(html.contains("Removed hi."), "{html}");
    assert_eq!(names(), ["hello"]);
    assert_eq!(w.anna.shared().store.diagnosis(&ben_id).unwrap(), ["hello"]);
    let (_, html) = post_form(&w.anna, "/toolbox/remove", &[("token", "wrong"), fields[1], ("tool", "hello")]).await;
    assert!(!html.contains("Remove hello?"));

    works(&w.anna, &["task", "end", "ben-greet"]).await;
    assert!(!works(&w.anna, &["tasks"]).await.contains("Only looks"));
    assert!(works(&w.anna, &["task", "remove", "ben-greet"]).await.contains("Removed ben-greet"));
    assert!(w.anna.shared().store.tasks(None).unwrap().is_empty());
    let out = works(&w.anna, &["toolbox", "Ben", "hello", "--remove"]).await;
    assert!(out.contains("Ben can no longer run it here"), "{out}");
    assert!(names().is_empty());
    assert!(w.anna.shared().store.diagnosis(&ben_id).unwrap().is_empty());
    assert!(!w.anna.shared().store.agent("diagnose").unwrap().unwrap().visible_to_contact(&ben_id));
    let err = fails(&w.anna, &["toolbox", "Ben", "hello", "--remove"]).await;
    assert!(err.contains("no such tool"), "{err}");

    // An agent of one's own; Klopf's agents stay.
    fails(&w.anna, &["agent", "remove", "tasks"]).await;
    works(&w.ben, &["agent", "remove", "dev"]).await;
    assert!(w.ben.shared().store.agents().unwrap().is_empty());
    assert!(
        eventually(5, || w
            .ben
            .shared()
            .store
            .grants(GrantDirection::Given, None)
            .unwrap()
            .iter()
            .all(|g| g.state != klopf::store::GrantState::Active))
        .await
    );
}

#[tokio::test]
async fn a_tool_is_taken_back_without_a_file() {
    let w = world().await;
    approved(&w, json!({ "tools": [hello_tool()] })).await;
    let (status, sent) = propose(&w, json!({ "remove": ["hello"] })).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    // It takes a right away from Ben alone: no one has to approve it, and Anna reads of it.
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "approved");
    let anna = w.anna.shared();
    assert!(anna.store.toolbox(&w.ben.id().to_string()).unwrap().is_empty());
    assert!(approvals(&w.anna).await.is_empty(), "nothing waits for Anna");
    let (_, talk) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(talk.contains("Ben gave back: Say hello."), "{talk}");
    // A second time it names nothing Anna has.
    let (_, sent) = propose(&w, json!({ "remove": ["hello"] })).await;
    assert_eq!(answer(&w, sent["id"].as_str().unwrap()).await.state, "refused");
    // The command does the same.
    approved(&w, json!({ "tools": [hello_tool()] })).await;
    works(&w.ben, &["task", "propose", "--from", "dev", "Anna", "--remove", "hello"]).await;
    assert!(eventually(15, || anna.store.toolbox(&w.ben.id().to_string()).unwrap().is_empty()).await);
    fails(&w.ben, &["task", "propose", "--from", "dev", "Anna"]).await;
}
