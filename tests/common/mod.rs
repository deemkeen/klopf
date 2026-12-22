//! Helpers for tests with several daemons in one process. No internet needed: the
//! daemons find each other through a shared in-memory address table.

#![allow(dead_code)]

pub mod port;

use iroh::{
    Endpoint, EndpointId, RelayMode, address_lookup::memory::MemoryLookup, endpoint::Connection, endpoint::presets,
};
use klopf::{
    daemon::{Config, Daemon, Network},
    proto::{
        ALPN,
        frame::read_frame,
        msg::{Msg, decode},
    },
};
use tempfile::TempDir;

pub struct TestDaemon {
    pub daemon: Daemon,
    pub dir: TempDir,
}

impl std::ops::Deref for TestDaemon {
    type Target = Daemon;
    fn deref(&self) -> &Daemon {
        &self.daemon
    }
}

impl TestDaemon {
    pub async fn shutdown(self) {
        self.daemon.shutdown().await;
    }
}

/// The tests run in parallel and each starts several daemons, each with sockets, a network
/// monitor and SQLite files. That passes macOS's default soft limit of 256 open files, so
/// raise the soft limit to the hard limit (capped at 10,240, which macOS accepts) once.
fn raise_open_files_limit() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[cfg(unix)]
        unsafe {
            let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) == 0 {
                let want = lim.rlim_max.min(10_240);
                if lim.rlim_cur < want {
                    lim.rlim_cur = want;
                    libc::setrlimit(libc::RLIMIT_NOFILE, &lim);
                }
            }
        }
    });
}

/// A test daemon finds no `claude`, `opencode` or `codex`, whatever this computer has: no
/// test starts a real one. A test that needs them points the daemon at stand-ins with
/// `writers.look_in`.
fn no_real_programs(daemon: &Daemon) {
    daemon.shared().writers.look_in("", std::time::Duration::from_secs(10));
}

/// The runner's times in tests: a short wait, and a "minute" of one second.
pub fn test_timing() -> klopf::daemon::runner::Timing {
    klopf::daemon::runner::Timing {
        wait: std::time::Duration::from_millis(300),
        minute: std::time::Duration::from_secs(1),
        tell: std::time::Duration::from_millis(300),
    }
}

pub async fn start(lookup: &MemoryLookup) -> TestDaemon {
    start_in(lookup, None).await
}

/// A daemon that announces itself in `running_dir`, like the daemons on one computer.
pub async fn start_in(lookup: &MemoryLookup, running_dir: Option<std::path::PathBuf>) -> TestDaemon {
    start_with(lookup, running_dir, test_timing(), Default::default()).await
}

/// A daemon that asks `peers` who opened a local connection, not the system.
pub async fn start_with_peers(lookup: &MemoryLookup, peers: klopf::http::peer::Lookup) -> TestDaemon {
    start_with(lookup, None, test_timing(), peers).await
}

/// A daemon with its own runner times.
pub async fn start_timed(lookup: &MemoryLookup, timing: klopf::daemon::runner::Timing) -> TestDaemon {
    start_with(lookup, None, timing, Default::default()).await
}

async fn start_with(
    lookup: &MemoryLookup,
    running_dir: Option<std::path::PathBuf>,
    run_timing: klopf::daemon::runner::Timing,
    peer_lookup: klopf::http::peer::Lookup,
) -> TestDaemon {
    raise_open_files_limit();
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(Config {
        data_dir: dir.path().to_path_buf(),
        http_port: 0,
        network: Network::Local(lookup.clone()),
        running_dir,
        notifier: klopf::daemon::notices::Notifier::record(),
        run_timing,
        peer_lookup,
    })
    .await
    .unwrap();
    no_real_programs(&daemon);
    TestDaemon { daemon, dir }
}

pub async fn start_pair() -> (TestDaemon, TestDaemon, MemoryLookup) {
    let lookup = MemoryLookup::new();
    let a = start(&lookup).await;
    let b = start(&lookup).await;
    (a, b, lookup)
}

/// A bare iroh endpoint that speaks raw bytes, to send what a well-behaved daemon never would.
pub async fn raw_endpoint(lookup: &MemoryLookup) -> Endpoint {
    raise_open_files_limit();
    let ep = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .address_lookup(lookup.clone())
        .bind()
        .await
        .unwrap();
    lookup.add_endpoint_info(ep.addr());
    ep
}

pub async fn raw_connect(ep: &Endpoint, to: EndpointId) -> Connection {
    ep.connect(to, ALPN).await.unwrap()
}

/// Length-prefixes `body` as a frame.
pub fn framed(body: &[u8]) -> Vec<u8> {
    let mut v = (body.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(body);
    v
}

/// Writes raw bytes on a new stream and reads the answer, if any.
/// `None` means the daemon closed the stream without an answer.
pub async fn raw_exchange(conn: &Connection, bytes: &[u8]) -> Option<Msg> {
    let (mut send, mut recv) = conn.open_bi().await.ok()?;
    // The daemon may stop reading early, for example after a too large header: ignore that.
    let _ = send.write_all(bytes).await;
    let _ = send.finish();
    let body = read_frame(&mut recv).await.ok()?;
    Some(decode(&body).expect("the daemon only sends valid frames"))
}

// ---------- M2 helpers ----------

use klopf::{
    daemon::settings::{self, SettingsUpdate},
    store::{Contact, ContactState},
};

/// Completes first-run setup with a name and a device label. Fetched files go to `Klopf` in
/// the test daemon's data directory, never to the home directory.
pub fn set_up(d: &TestDaemon, name: &str, device: &str) {
    let inbox = d.shared().data_dir.join("Klopf").to_string_lossy().into_owned();
    let update = SettingsUpdate {
        name: Some(name.into()),
        device_label: Some(device.into()),
        inbox_dir: Some(inbox),
        ..Default::default()
    };
    settings::apply(d.shared(), update).unwrap().unwrap();
}

pub fn contact_of(d: &TestDaemon, other: &TestDaemon) -> Option<Contact> {
    d.shared().store.contact(&other.id().to_string()).unwrap()
}

pub fn state_of(d: &TestDaemon, other: &TestDaemon) -> Option<ContactState> {
    contact_of(d, other).map(|c| c.state)
}

/// Waits up to `secs` seconds for a condition that background work makes true.
pub async fn eventually(secs: u64, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while std::time::Instant::now() < deadline {
        if cond() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    cond()
}

/// GET a page as a browser on klopf.localhost would.
pub async fn page(d: &TestDaemon, path: &str) -> (reqwest::StatusCode, String) {
    let port = d.http_port();
    let r = klopf::client::local_http_client()
        .get(format!("http://127.0.0.1:{port}{path}"))
        .header(reqwest::header::HOST, format!("klopf.localhost:{port}"))
        .send()
        .await
        .unwrap();
    (r.status(), r.text().await.unwrap())
}

/// GET a page as the script does when it reloads a live page.
#[allow(dead_code)]
pub async fn live_page(d: &TestDaemon, path: &str) -> String {
    let port = d.http_port();
    let r = klopf::client::local_http_client()
        .get(format!("http://127.0.0.1:{port}{path}"))
        .header(reqwest::header::HOST, format!("klopf.localhost:{port}"))
        .header("X-Klopf-Live", "1")
        .send()
        .await
        .unwrap();
    r.text().await.unwrap()
}

/// POST a form as a browser on klopf.localhost would.
pub async fn post_form(d: &TestDaemon, path: &str, fields: &[(&str, &str)]) -> (reqwest::StatusCode, String) {
    let port = d.http_port();
    let r = klopf::client::local_http_client()
        .post(format!("http://127.0.0.1:{port}{path}"))
        .header(reqwest::header::HOST, format!("klopf.localhost:{port}"))
        .form(fields)
        .send()
        .await
        .unwrap();
    (r.status(), r.text().await.unwrap())
}

// ---------- M3 helpers ----------

/// Links `b` with `a` through an invite from `a`.
pub async fn link_by_invite(a: &TestDaemon, b: &TestDaemon) {
    use klopf::{daemon::linking, proto::link::parse_target};
    let invite = linking::create_invite(a.shared(), false).unwrap();
    let r = linking::link(b.shared(), parse_target(&invite.text).unwrap()).await.unwrap();
    assert_eq!(r.outcome, linking::LinkOutcome::Linked);
}

pub fn api_token(d: &TestDaemon) -> String {
    std::fs::read_to_string(d.dir.path().join("api-token")).unwrap().trim().to_owned()
}

/// Calls the local API with the token. Returns the status and the JSON body (null if empty).
pub async fn api(
    d: &TestDaemon,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> (reqwest::StatusCode, serde_json::Value) {
    let port = d.http_port();
    let mut req = klopf::client::local_http_client()
        .request(method, format!("http://127.0.0.1:{port}/api{path}"))
        .bearer_auth(api_token(d));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let r = req.send().await.unwrap();
    let status = r.status();
    let text = r.text().await.unwrap();
    (status, if text.is_empty() { serde_json::Value::Null } else { serde_json::from_str(&text).unwrap() })
}

// ---------- M4 helpers ----------

/// Stops a daemon and starts it again on the same data directory: the same device.
pub async fn restart(d: TestDaemon, lookup: &MemoryLookup) -> TestDaemon {
    let TestDaemon { daemon, dir } = d;
    daemon.shutdown().await;
    let daemon = Daemon::start(Config {
        data_dir: dir.path().to_path_buf(),
        http_port: 0,
        network: Network::Local(lookup.clone()),
        running_dir: None,
        notifier: klopf::daemon::notices::Notifier::record(),
        run_timing: test_timing(),
        peer_lookup: Default::default(),
    })
    .await
    .unwrap();
    no_real_programs(&daemon);
    TestDaemon { daemon, dir }
}

/// Stops a daemon but keeps its data directory, for a later [`start_again`].
pub async fn stop(d: TestDaemon) -> TempDir {
    let TestDaemon { daemon, dir } = d;
    daemon.shutdown().await;
    dir
}

pub async fn start_again(dir: TempDir, lookup: &MemoryLookup) -> TestDaemon {
    let daemon = Daemon::start(Config {
        data_dir: dir.path().to_path_buf(),
        http_port: 0,
        network: Network::Local(lookup.clone()),
        running_dir: None,
        notifier: klopf::daemon::notices::Notifier::record(),
        run_timing: test_timing(),
        peer_lookup: Default::default(),
    })
    .await
    .unwrap();
    no_real_programs(&daemon);
    TestDaemon { daemon, dir }
}

// ---------- M8 helpers ----------

use std::sync::{Arc, Mutex};

use klopf::proto::{
    frame::write_frame,
    msg::{Hello, encode},
};

/// A device that speaks Stage 1: its `hello` lists no features. It answers every `hello` and
/// records the type of every other frame it gets.
pub async fn stage_1_peer(lookup: &MemoryLookup) -> (Endpoint, Arc<Mutex<Vec<String>>>) {
    let ep = {
        raise_open_files_limit();
        Endpoint::builder(presets::Minimal)
    }
    .relay_mode(RelayMode::Disabled)
    .address_lookup(lookup.clone())
    .alpns(vec![ALPN.to_vec()])
    .bind()
    .await
    .unwrap();
    lookup.add_endpoint_info(ep.addr());
    let seen = Arc::new(Mutex::new(vec![]));
    let (server, log) = (ep.clone(), seen.clone());
    tokio::spawn(async move {
        while let Some(incoming) = server.accept().await {
            let Ok(conn) = incoming.await else { continue };
            let log = log.clone();
            tokio::spawn(async move {
                while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                    let Ok(body) = read_frame(&mut recv).await else { continue };
                    let msg = decode(&body).unwrap();
                    if let Msg::Hello(_) = msg {
                        let hello = Hello { features: vec![], software: "klopf/0.1.0".into(), ..Hello::response() };
                        let _ = write_frame(&mut send, &encode(&Msg::Hello(hello))).await;
                    } else {
                        log.lock().unwrap().push(msg.type_name().to_owned());
                    }
                    let _ = send.finish();
                }
            });
        }
    });
    (ep, seen)
}

/// Stand-ins for the AI programs, in a folder Klopf looks in instead of its `PATH`. Each
/// start notes its arguments (each ended by a zero byte), its folder, what the folder
/// holds and its standard input; then it prints `<name>.answer` and runs `body`.
pub struct Programs {
    pub bin: tempfile::TempDir,
    pub notes: tempfile::TempDir,
}

impl Programs {
    pub fn for_daemon(d: &TestDaemon) -> Programs {
        let p = Programs { bin: tempfile::tempdir().unwrap(), notes: tempfile::tempdir().unwrap() };
        d.shared().writers.look_in(p.bin.path(), std::time::Duration::from_secs(10));
        p
    }

    pub fn note(&self, name: &str, what: &str) -> std::path::PathBuf {
        self.notes.path().join(format!("{name}.{what}"))
    }

    pub fn stand_in(&self, name: &str, first: &str, answer: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(self.note(name, "answer"), answer).unwrap();
        let n = |what: &str| self.note(name, what).display().to_string();
        let script = format!(
            "#!/bin/sh\n{first}\necho start >> '{starts}'\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done > '{args}'\nls -A > '{ls}'\ncat > '{stdin}'\ncat '{answer}'\n{body}\n",
            starts = n("starts"),
            args = n("args"),
            ls = n("ls"),
            stdin = n("stdin"),
            answer = n("answer"),
        );
        let path = self.bin.path().join(name);
        // Written beside and moved over, so that a start never reads half a script.
        let tmp = self.bin.path().join(format!(".{name}.tmp"));
        std::fs::write(&tmp, script).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
    }

    pub fn claude(&self, answer: &str, body: &str) {
        self.stand_in("claude", "", answer, body);
    }

    /// An opencode that lists `models` when asked for them.
    pub fn opencode(&self, models: &str, answer: &str) {
        let first = format!(
            "if [ \"$*\" = \"--version\" ]; then echo 2.4.5; exit 0; fi\nif [ \"$*\" = \"models\" ]; then printf '%s' '{models}'; exit 0; fi"
        );
        self.stand_in("opencode", &first, answer, "");
    }

    pub fn noted(&self, name: &str, what: &str) -> String {
        std::fs::read_to_string(self.note(name, what)).unwrap_or_default()
    }

    pub fn starts(&self, name: &str) -> usize {
        self.noted(name, "starts").lines().count()
    }

    pub fn args(&self, name: &str) -> Vec<String> {
        self.noted(name, "args").split_terminator('\0').map(str::to_owned).collect()
    }
}

// ---------- apps (SPEC-APPS) ----------

/// Turns the apps' way in on, at a free port. Returns the port.
pub async fn open_for_apps(d: &TestDaemon) -> u16 {
    let port = port::free();
    let body = serde_json::json!({
        "on": true, "address": "https://klopf.example.org", "listen": format!("127.0.0.1:{port}"),
    });
    let (status, reach) = api(d, reqwest::Method::PUT, "/apps/reach", Some(body)).await;
    assert_eq!((status.as_u16(), reach["state"].as_str()), (200, Some("listening")), "{reach}");
    port
}

/// A call of an app's server, as Claude makes it: no session, plain JSON.
pub async fn app_post(port: u16, key: &str, method: &str, params: serde_json::Value) -> reqwest::Response {
    klopf::client::local_http_client()
        .post(format!("http://127.0.0.1:{port}/mcp"))
        .bearer_auth(key)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-11-25")
        .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .send()
        .await
        .unwrap()
}

/// Calls a tool as an app. `Err` holds the sentence of a refusal.
pub async fn app_tool(port: u16, key: &str, tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let r = app_post(port, key, "tools/call", serde_json::json!({ "name": tool, "arguments": args })).await;
    let status = r.status();
    let text = r.text().await.unwrap();
    assert_eq!(status.as_u16(), 200, "{tool}: {text}");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let said = v["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{tool}: {v}")).to_owned();
    if v["result"]["isError"] == true { Err(said) } else { Ok(serde_json::from_str(&said).unwrap()) }
}

/// Anna and Ben are checked with a PIN, and Ben allows Anna on Ben's computer: two looks at any
/// time, and the task `certs` with a change and a deletion, asked each time. Returns the agent
/// that takes the calls of the task.
pub async fn allow_tools(anna: &TestDaemon, ben: &TestDaemon) -> String {
    use klopf::daemon::work::{self, Draft, TaskState};
    use reqwest::Method;
    use serde_json::json;
    let (anna_id, ben_id) = (anna.id().to_string(), ben.id().to_string());
    let now = klopf::proto::msg::now();
    anna.shared().store.set_verified(&ben_id, &now).unwrap();
    ben.shared().store.set_verified(&anna_id, &now).unwrap();
    let at_ben = format!("/contacts/{anna_id}");
    let patch = async |body: serde_json::Value| {
        let (status, v) = api(ben, Method::PATCH, &at_ben, Some(body)).await;
        assert!(status.is_success(), "{v}");
    };
    patch(json!({ "mayPropose": true })).await;
    let draft: Draft = serde_json::from_value(json!({
        "tools": [
            { "name": "cert_expiry", "kind": "read", "label": "Read when the certificate of {domain} expires",
              "run": ["/bin/echo", "{domain}", "2027-03-01"], "params": { "domain": { "type": "word" } } },
            { "name": "say_back", "kind": "read", "label": "Say {words} back", "run": ["/bin/cat"], "stdin": "words",
              "params": { "words": { "type": "text", "max_len": 500 } } },
            { "name": "cert_renew", "kind": "change", "label": "Renew the certificate of {shop} for {days} days",
              "run": ["/bin/echo", "renewed", "{shop}", "{days}"],
              "params": { "shop": { "type": "enum", "values": ["bakery", "florist"] },
                          "days": { "type": "int", "min": 1, "max": 90, "default": 30 } } },
            { "name": "logs_delete", "kind": "delete", "label": "Delete the old logs", "run": ["/bin/echo", "deleted"] },
        ],
        "task": { "name": "certs", "purpose": "Certificates", "days": 3,
                  "ops": [{ "tool": "cert_renew" }, { "tool": "logs_delete" }] },
    }))
    .unwrap();
    work::save_draft(anna.shared(), &ben_id, &draft).unwrap();
    let contact = anna.shared().store.contact(&ben_id).unwrap().unwrap();
    work::send_draft(anna.shared(), &contact).unwrap().unwrap();
    decide(ben, "allow", json!({ "changes": "ask" })).await;
    let task = || work::tasks(anna.shared(), &ben_id).unwrap().into_iter().find(|t| t.state == TaskState::Running);
    assert!(eventually(15, || task().is_some()).await, "the task runs");
    patch(json!({ "diagnose": ["cert_expiry", "say_back"] })).await;
    task().unwrap().agent.unwrap()
}

/// Decides the first thing that waits for the person, as soon as it does: `allow` or `decline`.
pub async fn decide(d: &TestDaemon, how: &str, body: serde_json::Value) {
    for _ in 0..75 {
        let (_, all) = api(d, reqwest::Method::GET, "/approvals", None).await;
        if let Some(a) = all.as_array().unwrap().first() {
            let path = format!("/approvals/{}/{how}", a["seq"]);
            let (status, v) = api(d, reqwest::Method::POST, &path, Some(body)).await;
            assert!(status.is_success(), "{v}");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    panic!("nothing waits");
}
