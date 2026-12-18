//! SPEC-APPS, "Tools of a contact": an app uses the tools a contact allowed the person, with the
//! tick at that contact and nothing more. Anna has the Claude app as `claude-app`. Ben allowed
//! Anna a look at any time and a task that changes something, and is asked each time.

mod common;

use std::time::Duration;

use common::*;
use klopf::{
    daemon::work,
    http::{html::esc, text},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

struct World {
    anna: TestDaemon,
    ben: TestDaemon,
    port: u16,
    key: String,
    /// The agent on Ben's computer that takes the calls of the task.
    task: String,
}

impl World {
    async fn tool(&self, tool: &str, args: Value) -> Result<Value, String> {
        app_tool(self.port, &self.key, tool, args).await
    }

    async fn change_app(&self, body: Value) {
        assert_eq!(api(&self.anna, Method::PATCH, "/apps/claude-app", Some(body)).await.0, StatusCode::OK);
    }

    async fn result(&self, id: &Value) -> Value {
        for _ in 0..75 {
            let v = self.tool("klopf_status", json!({ "id": id })).await.unwrap();
            if v["state"] == "done" || v["state"] == "failed" {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("no result");
    }

    fn renew(&self, shop: &str) -> Value {
        json!({ "on": self.task_at(), "tool": "cert_renew", "values": { "shop": shop } })
    }

    fn task_at(&self) -> String {
        format!("ben/{}", self.task)
    }
}

async fn world() -> World {
    let (anna, ben, _) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Server");
    link_by_invite(&anna, &ben).await;
    let task = allow_tools(&anna, &ben).await;
    let port = open_for_apps(&anna).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
    let key = api(&anna, Method::POST, "/apps", Some(new)).await.1["key"].as_str().unwrap().to_owned();
    World { anna, ben, port, key, task }
}

#[tokio::test]
async fn it_uses_what_the_contact_allowed_the_person() {
    let w = world().await;
    let v = w.tool("klopf_tools", json!({ "contact": "ben" })).await.unwrap();
    let tools = v["tools"].as_array().unwrap();
    assert_eq!((v["name"].as_str(), tools.len()), (Some("Ben"), 4), "{v}");
    let of = |name: &str| tools.iter().find(|t| t["tool"] == name).unwrap();
    let (look, run) = (of("cert_expiry"), of("cert_renew"));
    assert_eq!((look["on"].as_str(), look["kind"].as_str()), (Some("ben/diagnose"), Some("read")), "{v}");
    assert_eq!(look["does"], "Read when the certificate of ‹domain› expires");
    assert_eq!((run["on"].as_str(), run["task"].as_str()), (Some(w.task_at().as_str()), Some("certs")), "{v}");
    assert_eq!(run["params"]["shop"]["values"], json!(["bakery", "florist"]));
    assert_eq!((&run["params"]["days"]["max"], &run["params"]["days"]["default"]), (&json!(90), &json!(30)));

    // A look runs at once.
    let expiry = json!({ "on": "ben/diagnose", "tool": "cert_expiry", "values": { "domain": "shop.example" } });
    let v = w.tool("klopf_look", expiry.clone()).await.unwrap();
    assert_eq!((v["state"].as_str(), v["output"].as_str()), (Some("done"), Some("shop.example 2027-03-01\n")), "{v}");
    assert_eq!(v["untrusted"], true);
    // Ben's Klopf checks the values, and says what is wrong.
    let bad = json!({ "on": "ben/diagnose", "tool": "cert_expiry", "values": { "domain": "-rf" } });
    let v = w.tool("klopf_look", bad).await.unwrap();
    assert_eq!((v["state"].as_str(), v["error"].as_str()), (Some("failed"), Some("bad_param")), "{v}");

    // What changes something does not pass as a look, and waits for Ben.
    assert_eq!(w.tool("klopf_look", w.renew("bakery")).await.unwrap_err(), text::APP_TOOL_CHANGES);
    let v = w.tool("klopf_run", w.renew("bakery")).await.unwrap();
    assert_eq!((v["state"].as_str(), v["next"].as_str()), (Some("waiting"), Some(text::APP_TOOL_LATER)), "{v}");
    decide(&w.ben, "allow", json!({})).await;
    let done = w.result(&v["id"]).await;
    assert_eq!((done["state"].as_str(), done["output"].as_str()), (Some("done"), Some("renewed bakery 30\n")));
    let v = w.tool("klopf_run", w.renew("florist")).await.unwrap();
    decide(&w.ben, "decline", json!({})).await;
    let no = w.result(&v["id"]).await;
    assert_eq!((no["state"].as_str(), no["note"].as_str()), (Some("failed"), Some("Ben said no.")), "{no}");

    // None of it is a message.
    assert_eq!(w.tool("klopf_inbox", json!({})).await.unwrap()["messages"], json!([]));
    assert_eq!(w.tool("klopf_conversation", json!({ "contact": "ben" })).await.unwrap()["messages"], json!([]));
    assert_eq!(w.anna.shared().store.unread().unwrap(), 0);
    // A call as a plain message is still none.
    let call = json!({ "to": w.task_at(), "text": r#"{"op":"cert_renew","shop":"bakery"}"# });
    assert_eq!(w.tool("klopf_request", call).await.unwrap_err(), text::APP_NO_COMMANDS);
    let (_, html) = page(&w.anna, "/apps").await;
    assert!(html.contains(&esc(&text::apps_tools(4, "Ben"))), "{html}");
}

#[tokio::test]
async fn the_tick_at_the_contact_decides() {
    let w = world().await;
    w.tool("klopf_tools", json!({ "contact": "ben" })).await.unwrap();
    for (on, tool) in [("ben/diagnose", "rm"), ("ben/tasks", "cert_expiry"), ("ben", "cert_expiry"), ("", "")] {
        let no = w.tool("klopf_run", json!({ "on": on, "tool": tool })).await.unwrap_err();
        assert_eq!(no, text::APP_NO_SUCH_TOOL, "{on} {tool}");
    }

    // "Ask me before it sends" holds a call like a message.
    w.change_app(json!({ "askFirst": true })).await;
    let expiry = json!({ "on": "ben/diagnose", "tool": "cert_expiry", "values": { "domain": "shop.example" } });
    let v = w.tool("klopf_look", expiry.clone()).await.unwrap();
    assert_eq!(v["state"], "held", "{v}");
    let (_, held) = api(&w.anna, Method::GET, "/held", None).await;
    assert_eq!(held.as_array().unwrap().len(), 1, "{held}");
    let (status, s) = api(&w.anna, Method::POST, &format!("/messages/{}/send", held[0]["seq"]), None).await;
    assert!(status.is_success(), "{s}");
    assert_eq!(w.result(&v["id"]).await["output"], "shop.example 2027-03-01\n");
    w.change_app(json!({ "askFirst": false })).await;

    // Another app's call, and one of the person's, are not there for it.
    let ben = w.anna.shared().store.contact(&w.ben.id().to_string()).unwrap().unwrap();
    let mine = work::ask_looks(w.anna.shared(), &ben).unwrap().unwrap();
    assert_eq!(w.tool("klopf_status", json!({ "id": mine.id })).await.unwrap_err(), text::APP_NO_SUCH_MESSAGE);

    // Without the tick Ben does not exist. Nothing reaches Ben.
    w.change_app(json!({ "contacts": [] })).await;
    for (tool, args) in
        [("klopf_tools", json!({ "contact": "ben" })), ("klopf_look", expiry), ("klopf_run", w.renew("bakery"))]
    {
        assert_eq!(w.tool(tool, args).await.unwrap_err(), text::APP_NO_SUCH_CONTACT, "{tool}");
    }
    assert_eq!(api(&w.ben, Method::GET, "/approvals", None).await.1, json!([]));
}

#[tokio::test]
async fn without_a_pin_there_are_no_tools() {
    let (anna, ben, _) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Server");
    link_by_invite(&anna, &ben).await;
    let port = open_for_apps(&anna).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
    let key = api(&anna, Method::POST, "/apps", Some(new)).await.1["key"].as_str().unwrap().to_owned();
    let v = app_tool(port, &key, "klopf_tools", json!({ "contact": "ben" })).await.unwrap();
    assert_eq!((&v["tools"], v["note"].as_str()), (&json!([]), Some(text::app_tools_need_pin("Ben").as_str())), "{v}");
}

/// What a tool leaves behind is in the folder of the task, and Ben learns where that is.
#[tokio::test]
async fn ben_finds_the_folder_of_the_task() {
    let w = world().await;
    let record = format!("/tasks/{}", w.task);
    let folder = async || api(&w.ben, Method::GET, &record, None).await.1["task"]["folder"].clone();
    assert!(folder().await.is_null(), "nothing has run");
    assert!(!page(&w.ben, &record).await.1.contains(text::TASK_FOLDER));

    w.tool("klopf_tools", json!({ "contact": "ben" })).await.unwrap();
    let v = w.tool("klopf_run", w.renew("bakery")).await.unwrap();
    decide(&w.ben, "allow", json!({})).await;
    w.result(&v["id"]).await;
    let dir = w.ben.shared().data_dir.join("tasks").join(&w.task);
    assert_eq!(folder().await, json!(dir));
    let (_, html) = page(&w.ben, &record).await;
    assert!(html.contains(text::TASK_FOLDER) && html.contains(&esc(dir.to_str().unwrap())), "{html}");
    assert!(html.contains(text::OPEN_TASK_FOLDER), "{html}");

    // A link in its place leads nowhere, and neither does a folder that is gone.
    std::fs::remove_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(w.ben.dir.path(), &dir).unwrap();
    assert!(folder().await.is_null());
    let token = w.ben.shared().token();
    let (_, html) = post_form(&w.ben, &format!("{record}/folder"), &[("token", token), ("page", "record")]).await;
    assert!(html.contains(text::TASK_FOLDER_GONE) && !html.contains(text::TASK_FOLDER_OPENED), "{html}");
}

/// Removing the ended task takes its folder along, never what a link in its place leads to.
#[tokio::test]
async fn a_removed_task_leaves_no_folder_behind() {
    let w = world().await;
    let ben = w.ben.shared();
    let record = format!("/tasks/{}", w.task);
    w.tool("klopf_tools", json!({ "contact": "ben" })).await.unwrap();
    let v = w.tool("klopf_run", w.renew("bakery")).await.unwrap();
    decide(&w.ben, "allow", json!({})).await;
    w.result(&v["id"]).await;
    let dir = ben.data_dir.join("tasks").join(&w.task);
    std::fs::write(dir.join("left.txt"), "left by a tool").unwrap();

    // A task that still runs keeps its folder.
    assert_eq!(api(&w.ben, Method::DELETE, &record, None).await.0, StatusCode::CONFLICT);
    assert!(dir.join("left.txt").exists());
    assert_eq!(api(&w.ben, Method::POST, &format!("{record}/end"), None).await.0, StatusCode::OK);
    assert!(dir.join("left.txt").exists(), "an ended task keeps it too");

    // The question names the folder, and nothing is gone before the answer.
    let token = ben.token();
    let (_, html) = post_form(&w.ben, &format!("{record}/delete"), &[("token", token)]).await;
    assert!(html.contains("and its folder with all files in it?"), "{html}");
    assert!(dir.join("left.txt").exists());

    // A folder that cannot be deleted keeps the task, and Ben learns why.
    use std::os::unix::fs::PermissionsExt;
    let mode = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let (status, said) = api(&w.ben, Method::DELETE, &record, None).await;
    // Root may delete everything, so there it is gone already.
    if status != StatusCode::NO_CONTENT {
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(said.to_string().contains("so the task stays too"), "{said}");
        assert!(ben.store.task(&w.task).unwrap().is_some());
        mode(0o700);
        post_form(&w.ben, &format!("{record}/delete"), &[("token", token), ("step", "do")]).await;
    }
    assert!(ben.store.task(&w.task).unwrap().is_none());
    assert!(!dir.exists());
}

/// A link where the folder of a task should be goes, and what it leads to stays.
#[tokio::test]
async fn removing_a_task_does_not_follow_a_link() {
    let w = world().await;
    let ben = w.ben.shared();
    let record = format!("/tasks/{}", w.task);
    let elsewhere = w.ben.dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("mine.txt"), "mine").unwrap();
    let dir = ben.data_dir.join("tasks").join(&w.task);
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
    assert_eq!(api(&w.ben, Method::POST, &format!("{record}/end"), None).await.0, StatusCode::OK);
    assert_eq!(api(&w.ben, Method::DELETE, &record, None).await.0, StatusCode::NO_CONTENT);
    assert!(dir.symlink_metadata().is_err());
    assert!(elsewhere.join("mine.txt").exists());
}

/// A card stays open in the chat while Klopf restarts, or for hours: a look on it still runs,
/// without the list being asked for first. What does not exist is refused as before.
#[tokio::test]
async fn a_card_from_before_a_restart_still_looks() {
    let (anna, ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Server");
    link_by_invite(&anna, &ben).await;
    allow_tools(&anna, &ben).await;
    let port = open_for_apps(&anna).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
    let key = api(&anna, Method::POST, "/apps", Some(new)).await.1["key"].as_str().unwrap().to_owned();
    app_tool(port, &key, "klopf_tools", json!({ "contact": "ben" })).await.unwrap();

    let anna = restart(anna, &lookup).await;
    let up = async || tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok();
    for _ in 0..100 {
        if up().await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let look = |tool: &str| json!({ "on": "ben/diagnose", "tool": tool, "values": { "domain": "shop.example" } });
    let v = app_tool(port, &key, "klopf_look", look("cert_expiry")).await.unwrap();
    assert_eq!(v["output"], "shop.example 2027-03-01\n", "{v}");
    let no = app_tool(port, &key, "klopf_look", look("nothing")).await.unwrap_err();
    assert_eq!(no, text::APP_NO_SUCH_TOOL);
    drop(anna);
}
