//! M5: the CLI commands `send` and `inbox`, and the MCP server over stdio. Both run as the
//! real `klopf` binary against test daemons.

mod common;

use std::{process::Stdio, time::Duration};

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::agents,
    http::text,
    mcp::UNTRUSTED_WARNING,
    store::{ALL, Progressed},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
};

const KLOPF: &str = env!("CARGO_BIN_EXE_klopf");

/// Ben with `books`, visible to Anna. Anna with `tax`, visible to everyone.
async fn setup() -> (TestDaemon, TestDaemon, MemoryLookup) {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "books", "Bookkeeping questions").unwrap().unwrap();
    agents::set_visible(ben.shared(), "books", &anna.id().to_string(), true).unwrap();
    agents::add(anna.shared(), "tax", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "tax", &[ALL.into()]).unwrap();
    (ben, anna, lookup)
}

fn klopf(d: &TestDaemon) -> Command {
    let mut c = Command::new(KLOPF);
    c.arg("--data-dir").arg(d.dir.path()).arg("--port").arg(d.http_port().to_string());
    c.env_remove("KLOPF_DATA_DIR").env_remove("KLOPF_PORT");
    c
}

async fn run(d: &TestDaemon, args: &[&str]) -> (bool, String, String) {
    let out = klopf(d).args(args).output().await.unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// ---------- CLI ----------

#[tokio::test]
async fn cli_send_and_inbox() {
    let (ben, anna, _l) = setup().await;

    let (ok, out, err) = run(&anna, &["send", "--from", "tax", "ben/books", "Do you have", "the receipts?"]).await;
    assert!(ok, "{err}");
    assert!(out.starts_with("Delivered to ben/books."), "{out}");
    let id = out.lines().find_map(|l| l.strip_prefix("ID ")).unwrap().to_owned();

    let (ok, out, err) = run(&ben, &["inbox", "--agent", "books"]).await;
    assert!(ok, "{err}");
    let lines: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 1, "one JSON line per message");
    assert_eq!(lines[0]["text"], "Do you have the receipts?");
    assert_eq!(lines[0]["from"], "anna/tax");
    assert_eq!(lines[0]["id"], id);

    // Nothing new: no output.
    let (ok, out, _) = run(&ben, &["inbox", "--agent", "books"]).await;
    assert!(ok);
    assert_eq!(out, "");

    // A reply.
    let (ok, _, err) = run(&ben, &["send", "--from", "books", "--reply-to", &id, "anna/tax", "Yes, 14."]).await;
    assert!(ok, "{err}");
    let (_, out, _) = run(&anna, &["inbox", "--agent", "tax", "--wait", "5"]).await;
    let reply: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(reply["replyTo"], id);
    assert_eq!(reply["from"], "ben/books");
    assert_eq!(reply.get("failed"), None, "only there when true");

    // An answer that says that it did not work. Without a message it answers there is none.
    let no = ["send", "--from", "books", "--reply-to", &id, "--failed", "anna/tax", "No", "receipts."];
    let (ok, _, err) = run(&ben, &no).await;
    assert!(ok, "{err}");
    let (_, out, _) = run(&anna, &["inbox", "--agent", "tax", "--wait", "5"]).await;
    let reply: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!((&reply["failed"], &reply["text"]), (&json!(true), &json!("No receipts.")));
    let (ok, _, err) = run(&ben, &["send", "--from", "books", "--failed", "anna/tax", "No."]).await;
    assert!(!ok && err.contains("--reply-to"), "{err}");

    // Refused: the reason from the table, and a failing exit code.
    let (ok, _, err) = run(&anna, &["send", "--from", "tax", "ben/secret", "hi"]).await;
    assert!(!ok);
    assert!(err.contains("Not delivered: Ben has no agent with that name that you can see."), "{err}");
    let (ok, _, err) = run(&anna, &["send", "--from", "nobody", "ben/books", "hi"]).await;
    assert!(!ok);
    assert!(err.contains("You have no agent with that name."), "{err}");
}

#[tokio::test]
async fn cli_send_while_the_peer_is_offline() {
    let (ben, anna, _l) = setup().await;
    let _dir = stop(ben).await;
    let (ok, out, err) = run(&anna, &["send", "--from", "tax", "ben/books", "hello?"]).await;
    assert!(ok, "{err}");
    // The default deadline is 24 hours from now, so the time is tomorrow's.
    assert!(out.starts_with("Waiting. Ben's computer is offline. Klopf keeps trying until "), "{out}");
    assert!(out.lines().next().unwrap().ends_with(" tomorrow."), "{out}");
}

#[tokio::test]
async fn cli_inbox_waits() {
    let (ben, anna, _l) = setup().await;
    let reader = tokio::spawn({
        let mut c = klopf(&ben);
        async move { c.args(["inbox", "--agent", "books", "--wait", "30"]).output().await.unwrap() }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let started = std::time::Instant::now();
    klopf::daemon::messages::send(anna.shared(), "tax", "ben/books", "now", None, None).unwrap().unwrap();
    let out = reader.await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""text":"now""#));
}

#[tokio::test]
async fn cli_agents_lists_what_a_contact_shows() {
    let (ben, anna, _l) = setup().await;
    agents::add(ben.shared(), "secret", "Not for Anna").unwrap().unwrap();

    // Only the visible agent, with a `to` that `klopf send` takes.
    let (ok, out, err) = run(&anna, &["agents", "ben"]).await;
    assert!(ok, "{err}");
    let lines: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let to_id = format!("{}/books", ben.id());
    assert_eq!(lines, vec![json!({ "to": "ben/books", "to_id": to_id, "description": "Bookkeeping questions" })]);
    assert!(out.starts_with(r#"{"to":"ben/books","#), "`to` first, as klopf_contacts: {out}");
    let to = lines[0]["to"].as_str().unwrap();
    let (ok, out, err) = run(&anna, &["send", "--from", "tax", to, "hello"]).await;
    assert!(ok && out.starts_with("Delivered to ben/books."), "{out}{err}");

    // The other way, by a prefix of the device ID: the agent visible to all.
    let prefix = anna.id().to_string()[..8].to_owned();
    let (ok, out, err) = run(&ben, &["agents", &prefix]).await;
    assert!(ok, "{err}");
    let line: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(line["to"], "anna/tax");

    // Nothing shown: no JSON, one sentence on stderr.
    agents::set_visible(ben.shared(), "books", &anna.id().to_string(), false).unwrap();
    let (ok, out, err) = run(&anna, &["agents", "ben"]).await;
    assert!(ok, "{err}");
    assert_eq!(out, "");
    assert!(err.contains("Ben shows you no agents yet."), "{err}");

    let (ok, _, err) = run(&anna, &["agents", "carl"]).await;
    assert!(!ok);
    assert!(err.contains("There is no contact with that name or ID."), "{err}");

    let _dir = stop(ben).await;
    let (ok, out, err) = run(&anna, &["agents", "ben"]).await;
    assert!(!ok, "{out}");
    assert!(err.contains("Ben's computer is not reachable right now."), "{err}");
}

#[tokio::test]
async fn cli_request_shows_a_message_and_an_ask() {
    let (ben, anna, _l) = setup().await;

    let (ok, out, err) = run(&anna, &["send", "--from", "tax", "ben/books", "hello"]).await;
    assert!(ok, "{err}");
    let id = out.lines().find_map(|l| l.strip_prefix("ID ")).unwrap().to_owned();
    let (ok, out, err) = run(&anna, &["request", &id]).await;
    assert!(ok, "{err}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(out.trim().lines().count(), 1, "one JSON line");
    assert_eq!(
        (v["kind"].as_str(), v["state"].as_str(), v["id"].as_str()),
        (Some("message"), Some("done"), Some(&*id))
    );
    assert_eq!(v["to"], "ben/books");

    let (ok, out, err) = run(&anna, &["ask", "--from", "tax", "ben/books", "The 2026 receipts, please."]).await;
    assert!(ok, "{err}");
    let id = out.lines().find_map(|l| l.strip_prefix("ID ")).unwrap().to_owned();
    // An ask goes out in the background: queued first, then done.
    let mut v = Value::Null;
    for _ in 0..50 {
        let (ok, out, err) = run(&anna, &["request", &id]).await;
        assert!(ok, "{err}");
        v = serde_json::from_str(out.trim()).unwrap();
        if v["state"] == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!((v["kind"].as_str(), v["state"].as_str()), (Some("ask"), Some("done")));

    // Another device's ID is not an own request.
    let (ok, _, err) = run(&ben, &["request", &id]).await;
    assert!(!ok);
    assert!(err.contains("There is no outgoing message, fetch or ask with that ID."), "{err}");
}

// ---------- MCP ----------

/// An MCP client over the stdio of `klopf mcp`, speaking newline-delimited JSON-RPC.
struct Mcp {
    child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
    next_id: u64,
}

impl Mcp {
    async fn start(d: &TestDaemon, agent: &str) -> Mcp {
        let mut child = klopf(d)
            .args(["mcp", "--agent", agent])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut mcp = Mcp { child, stdin, stdout, next_id: 1 };
        let init = mcp
            .call(
                "initialize",
                json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
            )
            .await;
        assert_eq!(init["result"]["serverInfo"]["name"], "klopf", "{init}");
        mcp.notify("notifications/initialized").await;
        mcp
    }

    async fn send_line(&mut self, v: &Value) {
        let mut line = serde_json::to_vec(v).unwrap();
        line.push(b'\n');
        self.stdin.write_all(&line).await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    async fn notify(&mut self, method: &str) {
        self.send_line(&json!({ "jsonrpc": "2.0", "method": method })).await;
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send_line(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await;
        loop {
            let line = tokio::time::timeout(Duration::from_secs(90), self.stdout.next_line())
                .await
                .expect("an answer in time")
                .unwrap()
                .expect("the server is still running");
            let v: Value =
                serde_json::from_str(&line).unwrap_or_else(|_| panic!("stdout carries only JSON-RPC: {line}"));
            if v["id"] == id {
                return v;
            }
        }
    }

    /// Calls a tool and returns its JSON answer, or the refusal text as `Err`.
    async fn tool(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self.call("tools/call", json!({ "name": name, "arguments": args })).await;
        let result = &r["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{r}")).to_owned();
        if result["isError"] == true { Err(text) } else { Ok(serde_json::from_str(&text).unwrap()) }
    }

    async fn stop(mut self) {
        drop(self.stdin);
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
        let _ = self.child.kill().await;
    }
}

#[tokio::test]
async fn two_agents_exchange_a_message_and_a_reply_over_mcp() {
    let (ben, anna, _l) = setup().await;
    agents::delete(anna.shared(), "tax").unwrap();

    // Anna's agent starts: `tax` is registered, hidden.
    let mut tax = Mcp::start(&anna, "tax").await;
    let tools = tax.call("tools/list", json!({})).await;
    let mut names: Vec<&str> =
        tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    // Stage 2 adds klopf_shares, klopf_list, klopf_fetch and klopf_ask_share (SPEC-STAGE2, "MCP tools").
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
    // SPEC-STAGE3: no tool reads or changes what happens when a message arrives, its runs,
    // or the contact switches.
    let all_tools = tools["result"]["tools"].to_string();
    for word in [
        "onMessage",
        "on_message",
        "lastRun",
        "runs",
        "resume",
        "holdIncoming",
        "hold_incoming",
        "getFiles",
        "get_files",
        "triggers",
    ] {
        assert!(!all_tools.contains(word), "an MCP tool mentions {word}");
    }
    let inbox_tool = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "klopf_inbox").unwrap();
    let description = inbox_tool["description"].as_str().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(description.contains(UNTRUSTED_WARNING));
    let registered = anna.shared().store.agent("tax").unwrap().expect("registered on first start");
    assert!(registered.visible_to.is_empty(), "registered hidden");
    agents::set_visibility(anna.shared(), "tax", &[ALL.into()]).unwrap();

    // Contacts, with the agents each one shows.
    let contacts = tax.tool("klopf_contacts", json!({})).await.unwrap();
    assert_eq!(contacts[0]["contact"], "ben");
    let to_id = format!("{}/books", ben.id());
    assert_eq!(
        contacts[0]["agents"],
        json!([{ "to": "ben/books", "to_id": to_id, "description": "Bookkeeping questions" }])
    );

    // Send.
    let sent = tax
        .tool("klopf_request", json!({ "to": "ben/books", "text": "Do you have the November receipts?" }))
        .await
        .unwrap();
    assert_eq!(sent["state"], "done", "{sent}");
    let id = sent["id"].as_str().unwrap().to_owned();
    let st = tax.tool("klopf_status", json!({ "id": id })).await.unwrap();
    assert_eq!((&st["state"], st.get("progress"), st.get("note")), (&json!("done"), None, None), "{st}");
    // What Ben's Klopf says of his agent stands beside the state.
    let until = klopf::daemon::linking::after(Duration::from_secs(60));
    for state in [Progressed::Finished, Progressed::Working] {
        let store = &anna.shared().store;
        assert!(store.set_progress(&ben.id().to_string(), &id, state, Some(&until)).unwrap());
        let st = tax.tool("klopf_status", json!({ "id": id })).await.unwrap();
        assert_eq!((&st["state"], &st["progress"]), (&json!("done"), &json!(state.as_str())), "{st}");
        assert_eq!(st["note"], text::agent_progressed(state), "{st}");
    }

    // Ben's agent reads and replies.
    let mut books = Mcp::start(&ben, "books").await;
    let inbox = books.tool("klopf_inbox", json!({})).await.unwrap();
    assert_eq!(inbox.as_array().unwrap().len(), 1);
    assert_eq!(inbox[0]["from"], "anna/tax");
    assert_eq!(inbox[0]["untrusted"], true);
    assert_eq!(inbox[0]["text"], "Do you have the November receipts?");
    let reply = books
        .tool("klopf_request", json!({ "to": "anna/tax", "text": "Yes, 14 receipts.", "reply_to": id }))
        .await
        .unwrap();
    assert_eq!(reply["state"], "done");
    assert_eq!(books.tool("klopf_inbox", json!({})).await.unwrap(), json!([]), "read once");

    // Anna's agent reads the reply.
    let inbox = tax.tool("klopf_inbox", json!({ "wait_seconds": 5 })).await.unwrap();
    assert_eq!(inbox[0]["from"], "ben/books");
    assert_eq!(inbox[0]["replyTo"], id);
    assert_eq!(inbox[0]["text"], "Yes, 14 receipts.");

    // It could not do it, and says so.
    let no = json!({ "to": "anna/tax", "text": "The folder is gone.", "reply_to": id, "failed": true });
    let sent = books.tool("klopf_request", no).await.unwrap();
    assert_eq!((&sent["state"], &sent["failed"]), (&json!("done"), &json!(true)));
    let inbox = tax.tool("klopf_inbox", json!({ "wait_seconds": 5 })).await.unwrap();
    assert_eq!((&inbox[0]["failed"], &inbox[0]["replyTo"]), (&json!(true), &json!(id)));
    let alone = json!({ "to": "anna/tax", "text": "No.", "failed": true });
    let err = books.tool("klopf_request", alone).await.unwrap_err();
    assert_eq!(err, klopf::daemon::messages::SendError::FailedNeedsReply.to_string());

    // A restart of the MCP server does not replay old messages.
    tax.stop().await;
    let mut tax = Mcp::start(&anna, "tax").await;
    assert_eq!(tax.tool("klopf_inbox", json!({})).await.unwrap(), json!([]));

    // Refusals reach the agent as tool errors with the reason.
    let hidden = tax.tool("klopf_request", json!({ "to": "ben/secret", "text": "hi" })).await.unwrap();
    assert_eq!(hidden["state"], "rejected");
    assert_eq!(hidden["reason"], "Ben has no agent with that name that you can see.");
    let err = tax.tool("klopf_request", json!({ "to": "carl/books", "text": "hi" })).await.unwrap_err();
    assert_eq!(err, "There is no contact with that name or ID.");
    // Asking for a folder, then holding: the agent sees `held` with its sentence.
    let asked = tax.tool("klopf_ask_share", json!({ "to": "ben/books", "note": "Receipts, please." })).await.unwrap();
    assert!(asked["state"] == "done" || asked["state"] == "queued", "{asked}");
    let ask_id = asked["id"].as_str().unwrap().to_owned();
    let st = tax.tool("klopf_status", json!({ "id": ask_id })).await.unwrap();
    assert_eq!(st["kind"], "ask");
    let ben_id = ben.id().to_string();
    anna.shared().store.set_hold_outgoing(&ben_id, true).unwrap();
    let held = tax.tool("klopf_request", json!({ "to": "ben/books", "text": "Held?" })).await.unwrap();
    assert_eq!(held["state"], "held");
    assert_eq!(held["note"], "Your user has to confirm this in Klopf.");
    let held_id = held["id"].as_str().unwrap().to_owned();
    assert_eq!(tax.tool("klopf_status", json!({ "id": held_id })).await.unwrap()["state"], "held");
    anna.shared().store.set_hold_outgoing(&ben_id, false).unwrap();

    // SPEC-STAGE3: a message Anna holds is in no inbox, also not over MCP, and no tool shows
    // the switch.
    anna.shared().store.set_hold_incoming(&ben_id, true).unwrap();
    let sent = books.tool("klopf_request", json!({ "to": "anna/tax", "text": "Held in?" })).await.unwrap();
    assert_eq!(sent["state"], "done", "{sent}");
    assert_eq!(tax.tool("klopf_inbox", json!({})).await.unwrap(), json!([]));
    let contacts = tax.tool("klopf_contacts", json!({})).await.unwrap().to_string();
    assert!(!contacts.to_lowercase().contains("hold"), "{contacts}");
    anna.shared().store.set_hold_incoming(&ben_id, false).unwrap();

    let err = tax.tool("klopf_status", json!({ "id": "nope" })).await.unwrap_err();
    assert_eq!(err, "There is no outgoing message, fetch or ask with that ID.");

    tax.stop().await;
    books.stop().await;
}

/// An address by the contact's ID still finds them after they change their name, and a picture
/// from an agent waits for the person's OK.
#[tokio::test]
async fn an_address_by_id_lasts_and_a_picture_waits_for_the_person() {
    let (ben, anna, _l) = setup().await;
    let mut tax = Mcp::start(&anna, "tax").await;
    let contacts = tax.tool("klopf_contacts", json!({})).await.unwrap();
    let to_id = contacts[0]["agents"][0]["to_id"].as_str().unwrap().to_owned();

    let update = klopf::daemon::settings::SettingsUpdate { name: Some("Benedikt".into()), ..Default::default() };
    klopf::daemon::settings::apply(ben.shared(), update).unwrap().unwrap();
    let renamed =
        || anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap().name.as_deref() == Some("Benedikt");
    assert!(common::eventually(10, renamed).await, "the new name did not arrive");
    assert!(tax.tool("klopf_request", json!({ "to": "ben/books", "text": "old" })).await.is_err());
    let sent = tax.tool("klopf_request", json!({ "to": to_id, "text": "still there" })).await.unwrap();
    assert_eq!(sent["state"], "done", "{sent}");

    // The picture: nothing changes before the person says so.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("me.png");
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    std::fs::write(&path, data_encoding::BASE64.decode(dot.as_bytes()).unwrap()).unwrap();
    let v = tax.tool("klopf_set_picture", json!({ "path": path })).await.unwrap();
    assert_eq!(v["waiting"], true, "{v}");
    assert!(klopf::daemon::picture::own(anna.shared()).unwrap().is_none(), "set without the person");
    let (_, html) = common::page(&anna, "/").await;
    assert!(html.contains("Your agent tax wants to make this your profile picture."), "{html}");
    assert!(html.contains(r#"src="/pictures/proposed"#), "{html}");
    let token = anna.shared().token().to_owned();
    common::post_form(&anna, "/klopf/picture/proposed/use", &[("token", &token)]).await;
    assert!(klopf::daemon::picture::own(anna.shared()).unwrap().is_some(), "not taken");

    // Removing it waits as well, and Decline keeps it.
    tax.tool("klopf_set_picture", json!({ "remove": true })).await.unwrap();
    let (_, html) = common::page(&anna, "/").await;
    assert!(html.contains("Your agent tax wants to remove your profile picture."), "{html}");
    common::post_form(&anna, "/klopf/picture/proposed/decline", &[("token", &token)]).await;
    assert!(klopf::daemon::picture::own(anna.shared()).unwrap().is_some(), "removed after Decline");
    assert!(klopf::daemon::picture::proposal(anna.shared()).unwrap().is_none());
    tax.stop().await;
}

#[tokio::test]
async fn mcp_without_a_daemon_explains_instead_of_failing() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Command::new(KLOPF);
    c.arg("--data-dir").arg(dir.path()).arg("--port").arg("1").args(["mcp", "--agent", "tax"]);
    let mut child =
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let mut mcp = Mcp {
        stdin: child.stdin.take().unwrap(),
        stdout: BufReader::new(child.stdout.take().unwrap()).lines(),
        child,
        next_id: 1,
    };
    mcp.call(
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }),
    )
    .await;
    mcp.notify("notifications/initialized").await;
    let err = mcp.tool("klopf_contacts", json!({})).await.unwrap_err();
    assert!(err.contains("Run `klopf setup` first."), "{err}");
    mcp.stop().await;
}

#[tokio::test]
async fn mcp_refuses_a_bad_agent_name() {
    let (ben, _anna, _l) = setup().await;
    let (ok, _, err) = run(&ben, &["mcp", "--agent", "Not Valid"]).await;
    assert!(!ok);
    assert!(err.contains("is not an agent name"), "{err}");
}

/// The agent of an app from outside is not for `klopf mcp`: here it would take the app's
/// unread messages away. The same agent name works once the app is disconnected.
#[tokio::test]
async fn mcp_refuses_the_agent_of_an_app() {
    let (ben, anna, _l) = setup().await;
    let to = anna.id().to_string();
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": [to] });
    assert!(api(&ben, reqwest::Method::POST, "/apps", Some(new)).await.0.is_success());

    let (ok, out, err) = run(&ben, &["agent", "connect", "claude-app"]).await;
    assert!(!ok && out.is_empty(), "{out}");
    assert!(err.contains("claude-app is an app from outside"), "{err}");
    let mut mcp = Mcp::start(&ben, "claude-app").await;
    for tool in ["klopf_inbox", "klopf_contacts"] {
        let err = mcp.tool(tool, json!({})).await.unwrap_err();
        assert!(err.contains("claude-app is an app from outside"), "{err}");
    }
    mcp.stop().await;

    assert!(api(&ben, reqwest::Method::DELETE, "/apps/claude-app", None).await.0.is_success());
    let mut mcp = Mcp::start(&ben, "claude-app").await;
    assert!(mcp.tool("klopf_inbox", json!({})).await.is_ok());
    mcp.stop().await;
}
