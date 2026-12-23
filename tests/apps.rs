//! SPEC-APPS, milestone 1: the way in for apps and the key. Anna has the Claude app as
//! `claude-app`. It knows Ben, not Carl. The test plays Claude: an MCP client over HTTP.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    client::local_http_client,
    daemon::agents,
    store::{ALL, Progressed},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const KLOPF: &str = env!("CARGO_BIN_EXE_klopf");

struct World {
    anna: TestDaemon,
    ben: TestDaemon,
    carl: TestDaemon,
    lookup: MemoryLookup,
    port: u16,
    key: String,
}

async fn add_app(d: &TestDaemon, body: Value) -> (StatusCode, Value) {
    api(d, Method::POST, "/apps", Some(body)).await
}

/// `claude-app` at Anna's knows Ben and sends at once. Ben has `books`, Carl has `law`, each
/// visible to Anna, and Anna's `tax` is visible to both.
async fn world() -> World {
    let (anna, ben, lookup) = start_pair().await;
    let carl = start(&lookup).await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    set_up(&carl, "Carl", "Desk");
    link_by_invite(&anna, &ben).await;
    link_by_invite(&anna, &carl).await;
    for (d, name) in [(&ben, "books"), (&carl, "law"), (&anna, "tax")] {
        agents::add(d.shared(), name, "").unwrap().unwrap();
        agents::set_visibility(d.shared(), name, &[ALL.into()]).unwrap();
    }
    let port = open_for_apps(&anna).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"], "askFirst": false });
    let (status, app) = add_app(&anna, new).await;
    assert_eq!(status, StatusCode::CREATED, "{app}");
    let key = app["key"].as_str().unwrap().to_owned();
    World { anna, ben, carl, lookup, port, key }
}

impl World {
    async fn tool(&self, tool: &str, args: Value) -> Result<Value, String> {
        app_tool(self.port, &self.key, tool, args).await
    }

    async fn unread(&self) -> Vec<String> {
        let v = self.tool("klopf_inbox", json!({})).await.unwrap();
        v["messages"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_owned()).collect()
    }

    /// Sends from `from` at `d` to the app, and waits until it arrived.
    async fn write_to_app(&self, d: &TestDaemon, from: &str, text: &str) {
        let body = json!({ "from": from, "to": "anna/claude-app", "text": text });
        let (status, m) = api(d, Method::POST, "/messages", Some(body)).await;
        assert_eq!((status, m["state"].as_str()), (StatusCode::CREATED, Some("done")), "{m}");
    }

    fn at_ben(&self) -> Vec<String> {
        self.ben.shared().store.inbox("books", 0, 100).unwrap().into_iter().map(|m| m.text).collect()
    }
}

async fn cli(d: &TestDaemon, args: &[&str]) -> (bool, String, String) {
    let mut c = tokio::process::Command::new(KLOPF);
    c.arg("--data-dir").arg(d.dir.path()).arg("--port").arg(d.http_port().to_string());
    c.env_remove("KLOPF_DATA_DIR").env_remove("KLOPF_PORT");
    let out = c.args(args).output().await.unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// ---------- the way in ----------

/// The paths of the portal's router, read from its source, so that a new one is not forgotten.
fn portal_paths() -> Vec<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/http");
    let mut paths = vec![];
    for (file, under) in [("mod.rs", "/api"), ("ui.rs", "")] {
        let source = std::fs::read_to_string(root.join(file)).unwrap();
        let routes = source.split(".route(").skip(1).filter_map(|r| r.trim_start().strip_prefix('"'));
        let found: Vec<String> = routes
            .map(|r| r.split('"').next().unwrap())
            .map(|p| p.split('/').map(|s| if s.starts_with('{') { "x" } else { s }).collect::<Vec<_>>().join("/"))
            .map(|p| format!("{under}{p}"))
            .collect();
        assert!(found.len() > 40, "{file}: {} routes", found.len());
        paths.extend(found);
    }
    paths.extend(["/api", "/favicon.ico", "/mcp/", "/MCP", "/%6Dcp", "/mcp/x"].map(str::to_owned));
    paths
}

#[tokio::test]
async fn nothing_of_the_portal_is_at_the_apps_address() {
    let w = world().await;
    let http = local_http_client();
    let token = api_token(&w.anna);
    for path in portal_paths() {
        for (method, secret) in [
            (Method::GET, None),
            (Method::GET, Some(&token)),
            (Method::POST, Some(&token)),
            (Method::POST, Some(&w.key)),
        ] {
            let mut r = http.request(method.clone(), format!("http://127.0.0.1:{}{path}", w.port));
            if let Some(s) = secret {
                r = r.bearer_auth(s);
            }
            let r = r.send().await.unwrap();
            assert_eq!(r.status(), StatusCode::NOT_FOUND, "{method} {path}");
            assert!(r.headers().get(klopf::VERSION_HEADER).is_none(), "{path} names Klopf");
            assert_eq!(r.text().await.unwrap(), "", "{method} {path}");
        }
    }
    // The other way round, the portal has no way in for apps.
    let r = http.post(format!("http://127.0.0.1:{}/mcp", w.anna.http_port())).bearer_auth(&w.key).send().await.unwrap();
    assert_ne!(r.status(), StatusCode::OK);
}

/// The address of this computer in its network, if it has one. Nothing is sent.
fn own_address() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

#[tokio::test]
async fn it_opens_and_closes_and_the_portal_stays_local() {
    let (anna, _ben, lookup) = start_pair().await;
    let reach = |body: Value| api(&anna, Method::PUT, "/apps/reach", Some(body));
    let portal_is_local = || {
        if let Some(ip) = own_address() {
            let at = std::net::SocketAddr::new(ip, anna.http_port());
            assert!(std::net::TcpStream::connect_timeout(&at, Duration::from_secs(1)).is_err(), "the portal at {ip}");
        }
    };

    // Off at first.
    let (_, r) = api(&anna, Method::GET, "/apps/reach", None).await;
    assert_eq!((r["on"].as_bool(), r["state"].as_str()), (Some(false), Some("off")), "{r}");
    assert_eq!(r["listen"], "127.0.0.1:7560");
    portal_is_local();
    assert_eq!(reach(json!({ "on": true })).await.0, StatusCode::BAD_REQUEST, "an address is needed");

    for bad in ["0.0.0.0:7560", "[::]:7560", "8.8.8.8:7560", "[2001:db8::1]:7560", "127.0.0.1:0", "localhost:7560"] {
        let (status, r) = reach(json!({ "listen": bad })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {r}");
    }
    for bad in ["http://klopf.example.org", "https://klopf.example.org:8443", "https://klopf.example.org/a"] {
        let (status, r) = reach(json!({ "address": bad })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {r}");
    }
    let (_, r) = api(&anna, Method::GET, "/apps/reach", None).await;
    assert_eq!((r["on"].as_bool(), r["address"].clone()), (Some(false), Value::Null), "nothing was stored: {r}");

    let port = open_for_apps(&anna).await;
    portal_is_local();
    let connects = |port: u16| std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
    assert!(connects(port));
    // Another address on the internet leaves the port open; another port moves it.
    let (_, r) = reach(json!({ "address": "https://other.example.org/mcp" })).await;
    assert_eq!(
        (r["state"].as_str(), r["connector"].as_str()),
        (Some("listening"), Some("https://other.example.org/mcp"))
    );
    assert!(connects(port));
    let second = open_for_apps(&anna).await;
    assert!(connects(second) && !connects(port), "it moved");

    // Open again after a restart, closed after "off", also after a restart.
    let anna = restart(anna, &lookup).await;
    assert!(eventually(5, || connects(second)).await);
    let (_, r) = api(&anna, Method::PUT, "/apps/reach", Some(json!({ "on": false }))).await;
    assert_eq!((r["on"].as_bool(), r["state"].as_str()), (Some(false), Some("off")), "{r}");
    assert!(!connects(second));
    let anna = restart(anna, &lookup).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!connects(second));
    anna.shutdown().await;
}

#[tokio::test]
async fn a_port_in_use_is_tried_again() {
    let lookup = MemoryLookup::new();
    let anna = start(&lookup).await;
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    let body = json!({ "on": true, "address": "https://klopf.example.org", "listen": format!("127.0.0.1:{port}") });
    let (status, r) = api(&anna, Method::PUT, "/apps/reach", Some(body)).await;
    assert_eq!((status, r["state"].as_str()), (StatusCode::OK, Some("waiting")), "{r}");
    assert_eq!(r["reason"], format!("Another program uses port {port}."));
    drop(other);
    let mut state = Value::Null;
    for _ in 0..60 {
        state = api(&anna, Method::GET, "/apps/reach", None).await.1["state"].clone();
        if state == "listening" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(state, "listening", "it tries again every 10 seconds");
}

// ---------- the key ----------

/// Collects what the daemon logs, at every level.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn only_the_key_opens_and_it_is_written_nowhere() {
    let log = Log::default();
    let writer = log.clone();
    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_env_filter("info,klopf=trace,rmcp=trace,axum=trace,hyper=trace")
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish(),
    );
    let w = world().await;
    let http = local_http_client();
    let url = format!("http://127.0.0.1:{}/mcp", w.port);
    let refused = async |authorization: Option<String>, why: &str| {
        let mut r = http.post(&url).json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        if let Some(a) = authorization {
            r = r.header("Authorization", a);
        }
        let r = r.send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{why}");
        assert_eq!(r.headers()["www-authenticate"], "Bearer", "{why}");
        assert_eq!(r.text().await.unwrap(), "Not signed in.\n", "{why}");
    };
    let wrong = async || api(&w.anna, Method::GET, "/apps/reach", None).await.1["wrongKeys"].as_u64().unwrap();

    assert!(w.tool("klopf_contacts", json!({})).await.is_ok());
    refused(None, "no key").await;
    assert_eq!(wrong().await, 0, "a call without a key is no wrong one");
    refused(Some(format!("Bearer klopf_app_{}", "0".repeat(64))), "a wrong key").await;
    refused(Some(w.key.clone()), "without Bearer").await;
    refused(Some(format!("Bearer Bearer {}", w.key)), "Bearer twice").await;
    refused(Some(format!("Bearer {}", api_token(&w.anna))), "the API token").await;
    assert_eq!(wrong().await, 4);

    // A key in the address, good or not, with and without the right header.
    for address in [format!("{url}?key={}", w.key), format!("{url}?k={}", w.key.replace('_', "%5F"))] {
        for r in [http.post(&address), http.post(&address).bearer_auth(&w.key), http.get(&address)] {
            assert_eq!(r.send().await.unwrap().status(), StatusCode::BAD_REQUEST);
        }
    }
    // Other methods, and a browser.
    for m in [Method::GET, Method::DELETE, Method::PUT] {
        let r = http.request(m, &url).bearer_auth(&w.key).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
    let r = http.post(&url).bearer_auth(&w.key).header("Origin", "https://claude.ai").send().await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    // Replaced.
    let (status, again) = api(&w.anna, Method::POST, "/apps/claude-app/key", None).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    let second = again["key"].as_str().unwrap().to_owned();
    refused(Some(format!("Bearer {}", w.key)), "replaced").await;
    assert!(app_tool(w.port, &second, "klopf_contacts", json!({})).await.is_ok());
    // Ended, and a new key after that works again.
    w.anna.shared().store.set_app_end("claude-app", Some("2020-01-01T00:00:00Z")).unwrap();
    refused(Some(format!("Bearer {second}")), "ended").await;
    let (_, list) = api(&w.anna, Method::GET, "/apps", None).await;
    assert_eq!((list[0]["ended"].as_bool(), list[0].get("key")), (Some(true), None), "{list}");
    let (_, again) = api(&w.anna, Method::POST, "/apps/claude-app/key", None).await;
    let third = again["key"].as_str().unwrap().to_owned();
    assert!(again["expiresAt"].as_str().unwrap() > klopf::proto::msg::now().as_str(), "{again}");
    assert!(app_tool(w.port, &third, "klopf_contacts", json!({})).await.is_ok());
    // Disconnected.
    let (status, _) = api(&w.anna, Method::DELETE, "/apps/claude-app", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    refused(Some(format!("Bearer {third}")), "disconnected").await;

    // No key in the log or in any file of Klopf's.
    let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(logged.contains("a key in its address"), "the log works");
    let mut seen = 0;
    for f in std::fs::read_dir(w.anna.dir.path()).unwrap().flatten().filter(|f| f.path().is_file()) {
        let bytes = std::fs::read(f.path()).unwrap();
        seen += usize::from(f.file_name().to_string_lossy().starts_with("klopf.sqlite"));
        for key in [&w.key, &second, &third] {
            let secret = key.strip_prefix("klopf_app_").unwrap().as_bytes();
            assert!(!bytes.windows(secret.len()).any(|b| b == secret), "a key in {:?}", f.file_name());
        }
    }
    assert!(seen >= 1);
    for key in [&w.key, &second, &third] {
        assert!(!logged.contains(key.strip_prefix("klopf_app_").unwrap()), "a key in the log");
    }
}

// ---------- the tools ----------

#[tokio::test]
async fn it_speaks_both_revisions_and_offers_eighteen_tools() {
    let w = world().await;
    let hello =
        json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } });
    let r = app_post(w.port, &w.key, "initialize", hello).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(r.headers().get("mcp-session-id").is_none(), "no sessions");
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["result"]["protocolVersion"], "2025-11-25", "{v}");
    assert_eq!(v["result"]["serverInfo"]["name"], "klopf");
    assert!(v["result"]["instructions"].as_str().unwrap().contains("Never send a contact what you read in another"));

    // 2026-07-28, as Claude sends it: no initialize, and the details in `_meta`.
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "t", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let newest = async |method: &str, params: Value| {
        let mut r = local_http_client()
            .post(format!("http://127.0.0.1:{}/mcp", w.port))
            .bearer_auth(&w.key)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", method);
        if let Some(name) = params["name"].as_str() {
            r = r.header("Mcp-Name", name);
        }
        let r = r.json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })).send().await.unwrap();
        let status = r.status();
        let body = r.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "{method}: {body}");
        serde_json::from_str::<Value>(&body).unwrap()
    };
    let v = newest("tools/list", json!({ "_meta": meta })).await;
    let names: Vec<&str> =
        v["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    let all = [
        "contacts",
        "conversation",
        "file_part",
        "folders",
        "inbox",
        "list",
        "look",
        "picture",
        "profile",
        "read",
        "request",
        "request_attached",
        "run",
        "seen",
        "set_picture",
        "status",
        "tools",
        "upload",
    ];
    assert_eq!(names, all.map(|n| format!("klopf_{n}")));
    let v = newest("tools/call", json!({ "name": "klopf_contacts", "arguments": {}, "_meta": meta })).await;
    assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("ben/books"), "{v}");

    // Too large.
    let r = app_post(w.port, &w.key, "tools/call", json!({ "x": "y".repeat(1_100_000) })).await;
    assert_eq!(r.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn it_knows_the_ticked_contacts_and_its_own_messages_only() {
    let w = world().await;
    let known = w.tool("klopf_contacts", json!({})).await.unwrap();
    let to_id = format!("{}/books", w.ben.id());
    assert_eq!(
        known,
        json!([{
            "contact": "ben", "name": "Ben", "person": false,
            "agents": [{ "to": "ben/books", "to_id": to_id, "description": "" }],
        }])
    );

    // Carl is there, and linked, and gets the answer of someone who does not exist.
    let nobody = w.tool("klopf_request", json!({ "to": "zoe/law", "text": "Hello" })).await.unwrap_err();
    let carl_id = w.carl.id().to_string();
    for to in ["carl/law", "Carl", &format!("{carl_id}/law"), &carl_id[..8]] {
        let carl = w.tool("klopf_request", json!({ "to": to, "text": "Hello" })).await.unwrap_err();
        assert_eq!(carl, nobody, "{to}");
    }
    assert!(w.carl.shared().store.inbox("law", 0, 10).unwrap().is_empty());

    let sent = w.tool("klopf_request", json!({ "to": "ben/books", "text": "Hello Ben" })).await.unwrap();
    assert_eq!((sent["state"].as_str(), sent["to"].as_str()), (Some("done"), Some("ben/books")), "{sent}");
    assert_eq!(w.at_ben(), ["Hello Ben"]);
    let status = w.tool("klopf_status", json!({ "id": sent["id"] })).await.unwrap();
    assert_eq!((status["state"].as_str(), status["text"].as_str()), (Some("done"), Some("Hello Ben")), "{status}");
    assert_eq!((status.get("progress"), status.get("note")), (None, None), "{status}");
    let (store, id) = (&w.anna.shared().store, sent["id"].as_str().unwrap());
    assert!(store.set_progress(&w.ben.id().to_string(), id, Progressed::Stopped, None).unwrap());
    let status = w.tool("klopf_status", json!({ "id": id })).await.unwrap();
    assert_eq!((&status["state"], &status["progress"]), (&json!("done"), &json!("stopped")), "{status}");
    assert_eq!(status["note"], klopf::http::text::agent_progressed(Progressed::Stopped), "{status}");
    // The conversation has it too, and a card that asks again hears that it changed.
    let talk =
        async |rev: &Value| w.tool("klopf_conversation", json!({ "contact": "ben", "unless_rev": rev })).await.unwrap();
    let v = talk(&Value::Null).await;
    assert_eq!((&v["messages"][0]["state"], &v["messages"][0]["progress"]), (&json!("done"), &json!("stopped")), "{v}");
    assert_eq!(talk(&v["rev"]).await["unchanged"], true);
    // `working` is gone once its time is over.
    let over = klopf::daemon::linking::after(Duration::ZERO);
    store.set_progress(&w.ben.id().to_string(), id, Progressed::Working, Some(&over)).unwrap();
    let v = talk(&v["rev"]).await;
    assert_eq!((&v["messages"][0]["state"], v["messages"][0].get("progress")), (&json!("done"), None), "{v}");
    // The address by ID reaches the same agent.
    let by_id = w.tool("klopf_request", json!({ "to": to_id, "text": "By ID" })).await.unwrap();
    assert_eq!((by_id["state"].as_str(), by_id["to"].as_str()), (Some("done"), Some("ben/books")), "{by_id}");
    assert_eq!(w.at_ben(), ["Hello Ben", "By ID"]);

    // A message of another agent of Anna's, to the same contact.
    let body = json!({ "from": "tax", "to": "ben/books", "text": "Private" });
    let (_, other) = api(&w.anna, Method::POST, "/messages", Some(body)).await;
    let missing = w.tool("klopf_status", json!({ "id": klopf::proto::msg::new_id() })).await.unwrap_err();
    assert_eq!(w.tool("klopf_status", json!({ "id": other["id"] })).await.unwrap_err(), missing);

    // Carl cannot write to it either, and what he writes to `tax` stays there.
    let body = |to: &str| json!({ "from": "law", "to": to, "text": "From Carl" });
    let (_, m) = api(&w.carl, Method::POST, "/messages", Some(body("anna/claude-app"))).await;
    assert_eq!(m["state"], "rejected", "{m}");
    let (_, m) = api(&w.carl, Method::POST, "/messages", Some(body("anna/tax"))).await;
    assert_eq!(m["state"], "done", "{m}");
    assert_eq!(w.unread().await, Vec::<String>::new());
    assert_eq!(w.tool("klopf_seen", json!({ "id": m["id"] })).await.unwrap_err(), missing);

    // Ticked and unticked: at once, for old messages too.
    w.write_to_app(&w.ben, "books", "From Ben").await;
    let (ok, _, err) = cli(&w.anna, &["agent", "show", "claude-app", "--to", "Carl"]).await;
    assert!(ok, "{err}");
    w.write_to_app(&w.carl, "law", "Carl again").await;
    assert_eq!(w.unread().await, ["From Ben", "Carl again"]);
    let (status, app) = api(&w.anna, Method::PATCH, "/apps/claude-app", Some(json!({ "contacts": ["Carl"] }))).await;
    assert_eq!((status, app["contacts"].clone()), (StatusCode::OK, json!([carl_id])), "{app}");
    assert_eq!(w.unread().await, ["Carl again"]);
    assert_eq!(w.tool("klopf_request", json!({ "to": "ben/books", "text": "x" })).await.unwrap_err(), nobody);
    assert_eq!(w.tool("klopf_status", json!({ "id": sent["id"] })).await.unwrap_err(), missing);
    // Blocked: gone as well, and no longer ticked.
    let (status, _) = api(&w.anna, Method::POST, &format!("/contacts/{carl_id}/block"), None).await;
    assert!(status.is_success());
    assert_eq!(w.unread().await, Vec::<String>::new());
    assert_eq!(w.tool("klopf_contacts", json!({})).await.unwrap(), json!([]));
    assert!(w.anna.shared().store.agent("claude-app").unwrap().unwrap().visible_to.is_empty());
}

/// An answer that says that it did not work, from the app and to it.
#[tokio::test]
async fn an_app_says_and_hears_that_something_did_not_work() {
    let w = world().await;
    w.write_to_app(&w.ben, "books", "Can you?").await;
    let v = w.tool("klopf_inbox", json!({})).await.unwrap();
    assert_eq!(v["messages"][0].get("failed"), None, "only there when true");
    let asked = v["messages"][0]["id"].clone();
    let alone = json!({ "to": "ben/books", "text": "I cannot", "failed": true });
    let why = klopf::daemon::messages::SendError::FailedNeedsReply.to_string();
    assert_eq!(w.tool("klopf_request", alone).await.unwrap_err(), why);
    let no = json!({ "to": "ben/books", "text": "I cannot", "reply_to": asked, "failed": true });
    let sent = w.tool("klopf_request", no).await.unwrap();
    assert!(eventually(10, || w.at_ben() == ["I cannot"]).await);
    assert!(w.ben.shared().store.inbox("books", 0, 9).unwrap()[0].failed);

    let no =
        json!({ "from": "books", "to": "anna/claude-app", "text": "Nor I", "replyTo": sent["id"], "failed": true });
    let (status, m) = api(&w.ben, Method::POST, "/messages", Some(no)).await;
    assert_eq!((status, m["state"].as_str()), (StatusCode::CREATED, Some("done")), "{m}");
    let v = w.tool("klopf_inbox", json!({})).await.unwrap();
    assert_eq!((&v["messages"][1]["text"], &v["messages"][1]["failed"]), (&json!("Nor I"), &json!(true)));
    let talk = w.tool("klopf_conversation", json!({ "contact": "ben" })).await.unwrap();
    let marks: Vec<bool> = talk["messages"].as_array().unwrap().iter().map(|m| m["failed"] == true).collect();
    assert_eq!(marks, [false, true, true]);
}

#[tokio::test]
async fn a_message_comes_again_until_it_is_seen() {
    let w = world().await;
    for text in ["one", "two", "three"] {
        w.write_to_app(&w.ben, "books", text).await;
    }
    // The answer got lost on the way: the next call has them again.
    assert_eq!(w.unread().await, ["one", "two", "three"]);
    let v = w.tool("klopf_inbox", json!({})).await.unwrap();
    let m = &v["messages"][1];
    assert_eq!(
        (m["from"].as_str(), m["untrusted"].as_bool(), v["more"].as_bool()),
        (Some("ben/books"), Some(true), Some(false))
    );
    let seen = w.tool("klopf_seen", json!({ "id": m["id"] })).await.unwrap();
    let up_to = json!({ "seen": m["id"], "from": "ben/books", "receivedAt": m["receivedAt"], "unread": 1 });
    assert_eq!(seen, up_to);
    assert_eq!(w.unread().await, ["three"]);
    // Once more does no harm, and an older one does not bring the others back.
    w.tool("klopf_seen", json!({ "id": v["messages"][0]["id"] })).await.unwrap();
    assert_eq!(w.unread().await, ["three"]);

    // It answers the one it read.
    let answer = json!({ "to": "ben/books", "text": "Yes", "reply_to": v["messages"][2]["id"] });
    w.tool("klopf_request", answer).await.unwrap();
    assert_eq!(
        w.ben.shared().store.inbox("books", 0, 9).unwrap()[0].reply_to.as_deref(),
        v["messages"][2]["id"].as_str()
    );

    // A long inbox comes in parts of at most 100,000 characters, and nothing is lost.
    w.tool("klopf_seen", json!({ "id": v["messages"][2]["id"] })).await.unwrap();
    let long = "\"ä\" ".repeat(3200);
    for i in 0..9 {
        w.write_to_app(&w.ben, "books", &format!("{i} {long}")).await;
    }
    let (mut got, mut parts) = (vec![], 0);
    loop {
        let r = app_post(w.port, &w.key, "tools/call", json!({ "name": "klopf_inbox", "arguments": {} })).await;
        let r: Value = r.json().await.unwrap();
        let said = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(said.chars().count() <= 100_000, "{}", said.chars().count());
        let v: Value = serde_json::from_str(said).unwrap();
        let list = v["messages"].as_array().unwrap();
        got.extend(list.iter().map(|m| m["text"].as_str().unwrap()[..1].to_owned()));
        parts += 1;
        w.tool("klopf_seen", json!({ "id": list.last().unwrap()["id"] })).await.unwrap();
        if v["more"] == false {
            break;
        }
    }
    assert_eq!(got.concat(), "012345678");
    assert!(parts > 1, "one answer was enough: the test is too small");
}

/// The conversation with one contact: both directions, nothing of others, and a message to mark
/// only where that marks nothing unseen.
#[tokio::test]
async fn it_shows_a_conversation() {
    let w = world().await;
    let talk = async |who: &str| w.tool("klopf_conversation", json!({ "contact": who })).await;
    // Nothing yet: Ben's agents say whom one can write to. Carl is as unknown as one who is not there.
    let v = talk("ben").await.unwrap();
    assert_eq!(
        (&v["contact"], &v["messages"], &v["writeTo"]),
        (&json!("ben"), &json!([]), &json!(["ben/books"])),
        "{v}"
    );
    let unknown = talk("dora").await.unwrap_err();
    for who in ["carl", "carl/law", "", "/", "tax"] {
        assert_eq!(talk(who).await.unwrap_err(), unknown, "{who}");
    }

    // What others at Anna's write to Ben stays out, and so does what came before the app.
    let body = json!({ "from": "tax", "to": "ben/books", "text": "From tax" });
    api(&w.anna, Method::POST, "/messages", Some(body)).await;
    let body = json!({ "from": "books", "to": "anna/tax", "text": "To tax" });
    api(&w.ben, Method::POST, "/messages", Some(body)).await;
    w.tool("klopf_request", json!({ "to": "ben/books", "text": "Question" })).await.unwrap();
    w.write_to_app(&w.ben, "books", "Answer").await;
    let v = talk(" Ben/books ").await.unwrap();
    let m = v["messages"].as_array().unwrap();
    let texts: Vec<_> = m.iter().map(|m| m["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["Question", "Answer"], "{v}");
    assert_eq!((&m[0]["to"], &m[0]["state"]), (&json!("ben/books"), &json!("done")), "{v}");
    assert_eq!((&m[1]["from"], &m[1]["unread"], &m[1]["untrusted"]), (&json!("ben/books"), &json!(true), &json!(true)));
    assert_eq!(v["markUpTo"], m[1]["id"], "{v}");
    assert_eq!(w.unread().await, ["Answer"], "looking marks nothing");
    // The card asks often: while nothing has changed the answer is short.
    let again = async || {
        let args = json!({ "contact": "ben", "unless_rev": v["rev"] });
        w.tool("klopf_conversation", args).await.unwrap()
    };
    assert_eq!(again().await, json!({ "rev": v["rev"], "unchanged": true }));

    // With Carl's message in between, marking Ben's newest would mark Carl's as well.
    api(&w.anna, Method::PATCH, "/apps/claude-app", Some(json!({ "contacts": ["Ben", "Carl"] }))).await;
    w.write_to_app(&w.carl, "law", "From Carl").await;
    w.write_to_app(&w.ben, "books", "Later").await;
    assert_eq!(again().await["messages"].as_array().unwrap().len(), 3);
    let v = talk("ben").await.unwrap();
    assert_eq!(v["markUpTo"], v["messages"][1]["id"], "{v}");
    w.tool("klopf_seen", json!({ "id": v["markUpTo"] })).await.unwrap();
    assert_eq!(w.unread().await, ["From Carl", "Later"]);
    assert_eq!(talk("ben").await.unwrap()["markUpTo"], Value::Null);

    // A long one is cut at its old end.
    let long = "\"ä\" ".repeat(3200);
    for i in 0..9 {
        w.write_to_app(&w.ben, "books", &format!("{i} {long}")).await;
    }
    let args = json!({ "name": "klopf_conversation", "arguments": { "contact": "ben" } });
    let r: Value = app_post(w.port, &w.key, "tools/call", args).await.json().await.unwrap();
    let said = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(said.chars().count() <= 100_000, "{}", said.chars().count());
    let v: Value = serde_json::from_str(said).unwrap();
    assert_eq!(v["more"], true);
    assert!(v["messages"].as_array().unwrap().last().unwrap()["text"].as_str().unwrap().starts_with("8 "));

    // A new app of the same name does not see what the first one wrote.
    api(&w.anna, Method::DELETE, "/apps/claude-app", None).await;
    api(&w.anna, Method::DELETE, "/agents/claude-app", None).await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let (_, app) = add_app(&w.anna, json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] })).await;
    let args = json!({ "contact": "ben" });
    let v = app_tool(w.port, app["key"].as_str().unwrap(), "klopf_conversation", args).await.unwrap();
    assert_eq!(v["messages"], json!([]), "{v}");
}

/// The cards (MCP Apps): each tool that names one leads to a page that names no address, and
/// its list lets in Claude's typeface alone.
#[tokio::test]
async fn its_cards_are_whole_pages() {
    let w = world().await;
    let ask = async |method: &str, params: Value| -> Value {
        app_post(w.port, &w.key, method, params).await.json().await.unwrap()
    };
    let v = ask("tools/list", json!({})).await;
    let mut with = vec![];
    for t in v["result"]["tools"].as_array().unwrap() {
        let ui = &t["_meta"]["ui"];
        if ["klopf_file_part", "klopf_upload", "klopf_request_attached"].contains(&t["name"].as_str().unwrap()) {
            assert_eq!(ui["visibility"], json!(["app"]), "{t}");
        }
        let Some(uri) = ui["resourceUri"].as_str() else { continue };
        with.push(t["name"].as_str().unwrap().to_owned());
        let page = ask("resources/read", json!({ "uri": uri })).await;
        let page = &page["result"]["contents"][0];
        assert_eq!(
            (page["uri"].as_str(), &page["mimeType"]),
            (Some(uri), &json!("text/html;profile=mcp-app")),
            "{page}"
        );
        assert_eq!(page["_meta"]["ui"]["csp"], json!({ "resourceDomains": ["https://assets.claude.ai"] }), "{uri}");
        let html = page["text"].as_str().unwrap();
        assert!(
            html.starts_with("<!DOCTYPE html>")
                && !html.contains("/*base.")
                && !html.contains("<!--icons")
                && html.contains(r#"aria-label="Klopf""#),
            "{uri}"
        );
        // Nothing from elsewhere, and other people's words never as HTML.
        for bad in ["http:", "https:", "src=\"", "href=", "<form", "innerHTML", "insertAdjacentHTML", "eval("] {
            assert!(!html.contains(bad), "{uri} has {bad}");
        }
    }
    with.sort();
    assert_eq!(
        with,
        [
            "klopf_contacts",
            "klopf_conversation",
            "klopf_folders",
            "klopf_inbox",
            "klopf_list",
            "klopf_look",
            "klopf_profile",
            "klopf_read",
            "klopf_request",
            "klopf_run",
            "klopf_seen",
            "klopf_status",
            "klopf_tools"
        ]
    );
    let v = ask("resources/list", json!({})).await;
    assert_eq!(v["result"]["resources"].as_array().unwrap().len(), 5, "{v}");
    for bad in ["ui://klopf/other", "ui://klopf", "file:///etc/hosts", ""] {
        assert!(ask("resources/read", json!({ "uri": bad })).await["error"].is_object(), "{bad}");
    }
    assert!(
        ask("resources/read", json!({ "uri": "ui://klopf/file/00000000" })).await["result"].is_object(),
        "an older one"
    );
}

#[tokio::test]
async fn a_waiting_inbox_gets_a_message_but_not_after_disconnect() {
    let w = world().await;
    let wait = |seconds: u64| {
        let (port, key) = (w.port, w.key.clone());
        tokio::spawn(async move { app_tool(port, &key, "klopf_inbox", json!({ "wait_seconds": seconds })).await })
    };
    let waits = || w.anna.shared().waiting_inbox_calls("claude-app") > 0;
    let call = wait(20);
    assert!(eventually(5, waits).await);
    let start = Instant::now();
    w.write_to_app(&w.ben, "books", "Now").await;
    let v = call.await.unwrap().unwrap();
    assert_eq!(v["messages"][0]["text"], "Now");
    assert!(start.elapsed() < Duration::from_secs(5), "it did not wait any longer");
    w.tool("klopf_seen", json!({ "id": v["messages"][0]["id"] })).await.unwrap();

    // Disconnected while it waits: a message that arrives right then is not given away.
    let call = wait(20);
    assert!(eventually(5, waits).await);
    let store = &w.anna.shared().store;
    let ben = w.ben.id().to_string();
    assert!(store.remove_app("claude-app").unwrap());
    store.set_visible("claude-app", &ben, true).unwrap();
    w.write_to_app(&w.ben, "books", "Too late").await;
    assert_eq!(call.await.unwrap().unwrap_err(), "Your user disconnected this app from Klopf.");

    // Turned off while it waits: the call ends, without a message.
    let (_, app) = add_app(&w.anna, json!({ "name": "second", "provider": "claude", "contacts": ["Ben"] })).await;
    let (port, key) = (w.port, app["key"].as_str().unwrap().to_owned());
    let call = tokio::spawn(async move {
        let args = json!({ "name": "klopf_inbox", "arguments": { "wait_seconds": 20 } });
        app_post(port, &key, "tools/call", args).await.status()
    });
    assert!(eventually(5, || w.anna.shared().waiting_inbox_calls("second") > 0).await);
    let start = Instant::now();
    api(&w.anna, Method::PUT, "/apps/reach", Some(json!({ "on": false }))).await;
    assert_eq!(call.await.unwrap(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(start.elapsed() < Duration::from_secs(5));
}

// ---------- what it may not do ----------

#[tokio::test]
async fn its_messages_go_at_once_unless_the_person_wants_to_be_asked() {
    let w = world().await;
    let new = json!({ "name": "quick", "provider": "claude", "contacts": ["Ben"] });
    let (_, app) = add_app(&w.anna, new).await;
    assert_eq!(app["askFirst"], false, "off at first: {app}");
    let new = json!({ "name": "careful", "provider": "claude", "contacts": ["Ben"], "askFirst": true });
    let (_, app) = add_app(&w.anna, new).await;
    assert_eq!(app["askFirst"], true, "{app}");
    let key = app["key"].as_str().unwrap();
    let sent = app_tool(w.port, key, "klopf_request", json!({ "to": "ben/books", "text": "May I?" })).await.unwrap();
    assert_eq!(
        (sent["state"].as_str(), sent["note"].as_str()),
        (Some("held"), Some("Your user has to confirm this in Klopf."))
    );
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(w.at_ben().is_empty(), "nothing reaches Ben before Send");
    let (_, held) = api(&w.anna, Method::GET, "/held", None).await;
    let (ok, _, err) = cli(&w.anna, &["release", &format!("m{}", held[0]["seq"])]).await;
    assert!(ok, "{held} {err}");
    assert!(eventually(5, || w.at_ben() == ["May I?"]).await);
    let status = app_tool(w.port, key, "klopf_status", json!({ "id": sent["id"] })).await.unwrap();
    assert_eq!(status["state"], "done", "{status}");

    // Off for this app; the other one was never asked about.
    api(&w.anna, Method::PATCH, "/apps/careful", Some(json!({ "askFirst": false }))).await;
    let sent = app_tool(w.port, key, "klopf_request", json!({ "to": "ben/books", "text": "At once" })).await.unwrap();
    assert_eq!(sent["state"], "done", "{sent}");
}

/// Ben's Klopf takes notes to Ben in person only from a contact checked with a PIN. The app hears
/// that before anything waits for Anna, and only where it is so.
#[tokio::test]
async fn it_writes_to_a_person_only_after_the_pin() {
    let w = world().await;
    let contacts = w.tool("klopf_contacts", json!({})).await.unwrap();
    assert_eq!(contacts[0]["person"], false, "{contacts}");
    let said = w.tool("klopf_request", json!({ "to": "ben", "text": "Hello Ben" })).await.unwrap_err();
    assert!(said.contains("checked with a PIN"), "{said}");
    assert_eq!(w.anna.shared().store.written_since("claude-app", "2020-01-01T00:00:00Z").unwrap(), 0);

    for (d, other) in [(&w.anna, &w.ben), (&w.ben, &w.anna)] {
        d.shared().store.set_verified(&other.id().to_string(), &klopf::proto::msg::now()).unwrap();
    }
    let contacts = w.tool("klopf_contacts", json!({})).await.unwrap();
    assert_eq!(contacts[0]["person"], true, "{contacts}");
    let sent = w.tool("klopf_request", json!({ "to": "ben", "text": "Hello Ben" })).await.unwrap();
    assert_eq!(sent["state"], "done", "{sent}");
}

#[tokio::test]
async fn it_sends_no_calls_and_no_proposals() {
    let w = world().await;
    let before = w.anna.shared().store.written_since("claude-app", "2020-01-01T00:00:00Z").unwrap();
    for to in ["ben/tasks", "ben/diagnose", "ben/anna-proj-1", "ben/books", "ben"] {
        for text in [
            json!({ "op": "cert_expiry", "domain": "shop.example" }),
            json!({ "op": "help" }),
            json!({ "kind": "task.propose", "tools": [] }),
            json!({ "kind": "task.tools" }),
            json!({ "kind": "task.call", "op": "help" }),
        ] {
            let said = w.tool("klopf_request", json!({ "to": to, "text": text.to_string() })).await.unwrap_err();
            assert!(said.contains("no calls or proposals"), "{to} {text}: {said}");
        }
    }
    for to in ["ben/tasks", "ben/diagnose"] {
        assert!(w.tool("klopf_request", json!({ "to": to, "text": "Please" })).await.is_err(), "{to}");
    }
    let after = w.anna.shared().store.written_since("claude-app", "2020-01-01T00:00:00Z").unwrap();
    assert_eq!((before, after), (0, 0), "nothing was queued");
    assert!(w.at_ben().is_empty());
}

#[tokio::test]
async fn everyone_a_share_and_an_agent_that_exists_are_refused() {
    let w = world().await;
    let seen_by = || w.anna.shared().store.agent("claude-app").unwrap().unwrap().visible_to;
    let only_ben = vec![w.ben.id().to_string()];

    // Everyone: API, CLI and portal.
    let new = json!({ "name": "wide", "provider": "claude", "contacts": ["*"] });
    assert_eq!(add_app(&w.anna, new).await.0, StatusCode::CONFLICT);
    assert!(w.anna.shared().store.agent("wide").unwrap().is_none(), "nothing was added");
    for (path, method) in [("/apps/claude-app", Method::PATCH), ("/agents/claude-app/visibility", Method::PUT)] {
        let (status, e) = api(&w.anna, method, path, Some(json!({ "contacts": ["*"] }))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}: {e}");
    }
    assert!(!cli(&w.anna, &["agent", "show", "claude-app", "--to-all"]).await.0);
    let token = api_token(&w.anna);
    let all = [("token", token.as_str()), ("contact", "*"), ("visible", "1")];
    post_form(&w.anna, "/agents/claude-app/visibility", &all).await;
    assert_eq!(seen_by(), only_ben);
    assert!(agents::set_visible(w.anna.shared(), "claude-app", ALL, true).is_err(), "not from within either");
    // The same form does it for an ordinary agent, so the refusal is about the app.
    agents::add(w.anna.shared(), "plain", "").unwrap().unwrap();
    post_form(&w.anna, "/agents/plain/visibility", &all).await;
    assert_eq!(w.anna.shared().store.agent("plain").unwrap().unwrap().visible_to, [ALL]);

    // A folder: API and CLI, and the portal does not offer the app.
    let base = tempfile::Builder::new().prefix("klopf-apps").tempdir().unwrap();
    let folder = base.path().canonicalize().unwrap().join("docs");
    std::fs::create_dir_all(&folder).unwrap();
    let carl = w.carl.id().to_string();
    let body = json!({ "contact": carl, "agent": "claude-app", "toAgent": "*", "label": "docs", "path": folder });
    let (status, e) = api(&w.anna, Method::POST, "/grants", Some(body)).await;
    assert!(status.is_client_error(), "{status} {e}");
    assert!(e["error"].as_str().unwrap().contains("cannot share folders"), "{e}");
    let path = folder.to_str().unwrap();
    let (ok, _, err) = cli(&w.anna, &["share", path, "--as", "docs", "--with", "carl", "--agent", "claude-app"]).await;
    assert!(!ok && err.contains("cannot share folders"), "{err}");
    assert_eq!(seen_by(), only_ben, "sharing did not tick Carl");
    for path in ["share?advanced=1", "ask"] {
        let (_, html) = page(&w.anna, &format!("/contacts/{carl}/{path}")).await;
        assert!(html.contains("plain") && !html.contains("claude-app"), "{path}");
    }

    // An agent that exists, or a name Klopf keeps.
    for (name, status) in [
        ("tax", StatusCode::CONFLICT),
        ("claude-app", StatusCode::CONFLICT),
        ("tasks", StatusCode::BAD_REQUEST),
        ("reach", StatusCode::BAD_REQUEST),
        ("Not a name", StatusCode::BAD_REQUEST),
    ] {
        let (got, e) = add_app(&w.anna, json!({ "name": name, "provider": "claude", "contacts": ["Ben"] })).await;
        assert_eq!(got, status, "{name}: {e}");
    }
    assert!(!cli(&w.anna, &["app", "add", "tax", "--for", "claude", "--to", "ben"]).await.0);
    assert!(!w.anna.shared().store.is_app("tax").unwrap());
    let (status, e) = add_app(&w.anna, json!({ "name": "gpt", "provider": "chatgpt", "contacts": ["Ben"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{e}");
}

/// A share of an earlier agent with the app's name cannot be brought back for the app.
#[tokio::test]
async fn an_old_share_of_the_same_name_stays_ended() {
    let w = world().await;
    let base = tempfile::Builder::new().prefix("klopf-apps").tempdir().unwrap();
    let folder = base.path().canonicalize().unwrap().join("docs");
    std::fs::create_dir_all(&folder).unwrap();
    agents::add(w.anna.shared(), "reborn", "").unwrap().unwrap();
    let body = json!({ "contact": "Carl", "agent": "reborn", "toAgent": "*", "label": "docs", "path": folder });
    let (status, g) = api(&w.anna, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{g}");
    w.write_to(&w.carl, "law", "anna/reborn", "For the old one").await;
    agents::delete(w.anna.shared(), "reborn").unwrap();
    let (status, app) = add_app(&w.anna, json!({ "name": "reborn", "provider": "claude", "contacts": ["Carl"] })).await;
    assert_eq!(status, StatusCode::CREATED, "{app}");
    let id = g["grant"]["id"].as_str().or(g["id"].as_str()).expect("an ID").to_owned();
    let (status, e) = api(&w.anna, Method::PATCH, &format!("/grants/{id}"), Some(json!({ "expires": null }))).await;
    assert!(status.is_client_error(), "{e}");
    // Nor does it read what was written to the earlier one.
    let v = app_tool(w.port, app["key"].as_str().unwrap(), "klopf_inbox", json!({})).await.unwrap();
    assert_eq!(v["messages"], json!([]));
}

impl World {
    async fn write_to(&self, d: &TestDaemon, from: &str, to: &str, text: &str) {
        let (_, m) = api(d, Method::POST, "/messages", Some(json!({ "from": from, "to": to, "text": text }))).await;
        assert_eq!(m["state"], "done", "{m}");
    }
}

#[tokio::test]
async fn the_limits() {
    let w = world().await;
    // Four calls at the same time, and no fifth.
    let waits = |n: usize| move |w: &World| w.anna.shared().waiting_inbox_calls("claude-app") == n;
    let calls: Vec<_> = (0..4)
        .map(|_| {
            let (port, key) = (w.port, w.key.clone());
            tokio::spawn(async move { app_tool(port, &key, "klopf_inbox", json!({ "wait_seconds": 25 })).await })
        })
        .collect();
    assert!(eventually(5, || waits(4)(&w)).await);
    let r = app_post(w.port, &w.key, "tools/list", json!({})).await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    // Another app is not held up by it.
    let (_, other) = add_app(&w.anna, json!({ "name": "other", "provider": "claude", "contacts": ["Ben"] })).await;
    assert!(app_tool(w.port, other["key"].as_str().unwrap(), "klopf_inbox", json!({})).await.is_ok());
    w.write_to_app(&w.ben, "books", "Go on").await;
    for c in calls {
        assert_eq!(c.await.unwrap().unwrap()["messages"][0]["text"], "Go on");
    }
    assert!(w.tool("klopf_contacts", json!({})).await.is_ok(), "there is room again");

    // The hourly limit from Settings, also for calls at the same time.
    w.anna.shared().store.set_limit(3).unwrap();
    let mut sent = tokio::task::JoinSet::new();
    for i in 0..4 {
        let (port, key) = (w.port, w.key.clone());
        let args = json!({ "to": "ben/books", "text": format!("{i}") });
        sent.spawn(async move { app_tool(port, &key, "klopf_request", args).await });
    }
    let results: Vec<_> = sent.join_all().await;
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 3, "{results:?}");
    let refused = results.into_iter().find_map(Result::err).unwrap();
    assert!(refused.contains("3 messages in the last hour"), "{refused}");
    assert_eq!(w.at_ben().len(), 3);
}

/// 64 connections that say nothing keep others out, and one that ends lets the next one in.
#[tokio::test]
async fn it_holds_64_connections() {
    let w = world().await;
    let mut silent: Vec<_> =
        (0..64).map(|_| std::net::TcpStream::connect(("127.0.0.1", w.port)).expect("room")).collect();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let port = w.port;
    let key = w.key.clone();
    let call = tokio::spawn(async move { app_tool(port, &key, "klopf_contacts", json!({})).await });
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!call.is_finished(), "a 65th connection was served");
    // World's own first connections are closed already: one place is enough.
    silent.pop();
    assert!(tokio::time::timeout(Duration::from_secs(15), call).await.expect("room again").unwrap().is_ok());
    // Turning it off does not wait for the silent ones.
    let start = Instant::now();
    w.anna.shutdown().await;
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    drop(silent);
}

// ---------- the command line ----------

#[tokio::test]
async fn the_command_line() {
    let w = world().await;
    let ok = async |args: &[&str]| {
        let (ok, out, err) = cli(&w.anna, args).await;
        assert!(ok, "{args:?}: {err}");
        out
    };
    let out =
        ok(&["app", "add", "phone", "--for", "claude", "--to", "ben", "carl", "--days", "7", "--ask-first"]).await;
    assert!(out.contains("phone (Claude) knows Ben, Carl. Its messages wait until you send them."), "{out}");
    assert!(out.contains("https://klopf.example.org/mcp"), "{out}");
    let value = |out: &str| {
        let key = out.split("Bearer ").nth(1).and_then(|r| r.split_whitespace().next()).expect("a key").to_owned();
        assert!(key.starts_with("klopf_app_") && key.len() == 74);
        key
    };
    let key = value(&out);
    assert_eq!(app_tool(w.port, &key, "klopf_contacts", json!({})).await.unwrap().as_array().unwrap().len(), 2);

    let out = ok(&["app", "key", "phone"]).await;
    let second = value(&out);
    assert_ne!(key, second);
    assert!(app_tool(w.port, &second, "klopf_contacts", json!({})).await.is_ok());

    let out = ok(&["app", "list"]).await;
    assert!(out.contains(&format!("It listens on 127.0.0.1:{}.", w.port)), "{out}");
    assert!(out.contains("claude-app (Claude) knows Ben. It sends at once."), "{out}");
    let json: Value = serde_json::from_str(ok(&["app", "list", "--json"]).await.trim()).unwrap();
    assert_eq!((json["reach"]["on"].as_bool(), json["apps"].as_array().unwrap().len()), (Some(true), 2));
    for text in [out, json.to_string(), ok(&["agent", "list", "--json"]).await] {
        assert!(!text.contains("klopf_app_"), "a key in a list");
    }

    let out = ok(&["app", "remove", "phone"]).await;
    assert!(out.contains("klopf agent remove phone"), "{out}");
    let agent = w.anna.shared().store.agent("phone").unwrap().expect("its agent stays");
    assert!(agent.visible_to.is_empty());
    assert!(!cli(&w.anna, &["app", "remove", "phone"]).await.0);

    assert_eq!(ok(&["app", "off"]).await, "Apps cannot reach this Klopf.\n");
    assert!(std::net::TcpStream::connect(("127.0.0.1", w.port)).is_err());
    let out = ok(&["app", "reach"]).await;
    assert!(out.starts_with("Apps can reach this Klopf."), "the address and the port are known: {out}");
    assert!(app_tool(w.port, &w.key, "klopf_contacts", json!({})).await.is_ok(), "the app and its key stayed");
    for bad in [&["app", "reach", "--listen", "0.0.0.0:7560"][..], &["app", "reach", "--address", "http://a.example"]] {
        assert!(!cli(&w.anna, bad).await.0, "{bad:?}");
    }
    let _ = &w.lookup;
}
