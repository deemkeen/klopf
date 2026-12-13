//! The local server answers only to the account the daemon runs as. Another account is
//! played by a lookup that says so; ci.yml asks as a real one.

mod common;

use std::{
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::http::{
    peer::{Lookup, Peer, lookup},
    text,
};
use reqwest::{Method, StatusCode, header};

/// A lookup that asks the system until the switch is set, and says `then` after that.
fn switched(then: Peer) -> (Lookup, Arc<AtomicBool>) {
    let on = Arc::new(AtomicBool::new(false));
    let switch = on.clone();
    let l = Lookup::new(move |peer, ours| if on.load(Ordering::SeqCst) { then } else { lookup(peer, ours) });
    (l, switch)
}

/// Every route of the router, as it is written in the source, with a value for each `{…}`.
fn routes() -> Vec<String> {
    let mut all = vec![];
    for (source, prefix) in [(include_str!("../src/http/mod.rs"), "/api"), (include_str!("../src/http/ui.rs"), "")] {
        for call in source.split(".route(").skip(1) {
            let path = call.trim_start().strip_prefix('"').and_then(|c| c.split('"').next()).expect("a path");
            let parts = path.split('/').map(|p| if p.starts_with('{') { "x" } else { p });
            all.push(format!("{prefix}{}", parts.collect::<Vec<_>>().join("/")));
        }
    }
    all
}

#[tokio::test]
async fn this_account_is_served_on_both_addresses() {
    let d = start(&MemoryLookup::new()).await;
    let port = d.http_port();
    for address in ["127.0.0.1", "[::1]"] {
        let r = klopf::client::local_http_client()
            .get(format!("http://{address}:{port}/"))
            .header(header::HOST, format!("klopf.localhost:{port}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{address}");
        assert!(r.text().await.unwrap().contains(&api_token(&d)), "{address}: the page works as before");
    }
    let (_, status) = api(&d, Method::GET, "/status", None).await;
    assert_eq!(status["othersCanReach"], false);
    d.shutdown().await;
}

#[tokio::test]
async fn another_account_gets_one_sentence_on_every_route() {
    let (peers, other) = switched(Peer::Other);
    let d = start_with_peers(&MemoryLookup::new(), peers).await;
    set_up(&d, "Ottoline", "Laptop");
    other.store(true, Ordering::SeqCst);
    let (port, token) = (d.http_port(), api_token(&d));

    let mut paths = routes();
    assert!(paths.len() > 90, "the routes are read from the source: {}", paths.len());
    assert!(paths.iter().any(|p| p.starts_with("/static/")) && paths.contains(&"/api/status".to_owned()));
    paths.push("/no/such/page".into());
    for path in &paths {
        for method in [Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            // Neither the right token nor a wrong host changes the answer.
            for host in ["klopf.localhost", "example.com"] {
                let r = klopf::client::local_http_client()
                    .request(method.clone(), format!("http://127.0.0.1:{port}{path}"))
                    .header(header::HOST, format!("{host}:{port}"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::FORBIDDEN, "{method} {path}");
                assert!(r.headers().get(klopf::VERSION_HEADER).is_none(), "{method} {path}");
                let headers = format!("{:?}", r.headers());
                let body = r.text().await.unwrap();
                assert_eq!(body, "This Klopf belongs to another account on this computer.\n", "{method} {path}");
                assert!(!headers.contains(&token) && !headers.contains("Ottoline"), "{headers}");
            }
        }
    }
    d.shutdown().await;
}

#[tokio::test]
async fn the_lookup_runs_once_per_connection() {
    let (asked, count) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let counter = count.clone();
    let peers = Lookup::new(move |peer, ours| {
        counter.fetch_add(1, Ordering::SeqCst);
        lookup(peer, ours)
    });
    let d = start_with_peers(&MemoryLookup::new(), peers).await;
    asked.store(count.load(Ordering::SeqCst), Ordering::SeqCst);
    let url = format!("http://127.0.0.1:{}/", d.http_port());
    // One client keeps its connection between requests.
    let client = klopf::client::local_http_client();
    for _ in 0..5 {
        client.get(&url).send().await.unwrap().text().await.unwrap();
    }
    assert_eq!(count.load(Ordering::SeqCst) - asked.load(Ordering::SeqCst), 1);
    d.shutdown().await;
}

/// The lookup works here, as the self-test showed, and fails once: whoever can bring that
/// about must not be let in by it.
#[tokio::test]
async fn a_lookup_that_fails_later_lets_nobody_in() {
    let (peers, fails) = switched(Peer::Unknown);
    let d = start_with_peers(&MemoryLookup::new(), peers).await;
    fails.store(true, Ordering::SeqCst);
    let (status, body) = page(&d, "/").await;
    assert_eq!((status, body.trim()), (StatusCode::SERVICE_UNAVAILABLE, text::ACCOUNT_UNKNOWN));
    // It is asked again for the next connection.
    fails.store(false, Ordering::SeqCst);
    assert_eq!(page(&d, "/").await.0, StatusCode::OK);
    d.shutdown().await;
}

/// What the daemon logs, for this thread.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn klopf_status(d: &TestDaemon) -> (bool, String) {
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_klopf"))
        .arg("status")
        .args(["--port", &d.http_port().to_string()])
        .arg("--data-dir")
        .arg(d.dir.path())
        .output()
        .await
        .unwrap();
    (out.status.success(), String::from_utf8(out.stdout).unwrap() + &String::from_utf8(out.stderr).unwrap())
}

#[tokio::test]
async fn without_a_working_lookup_klopf_serves_and_says_so() {
    for broken in [Peer::Unknown, Peer::Other] {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        let logging = tracing::subscriber::set_default(subscriber);
        let d = start_with_peers(&MemoryLookup::new(), Lookup::new(move |_, _| broken)).await;
        assert_eq!(page(&d, "/").await.0, StatusCode::OK);
        let (ok, out) = klopf_status(&d).await;
        assert!(ok && out.contains("Other accounts on this computer can reach this Klopf."), "{out}");
        let (_, status) = api(&d, Method::GET, "/status", None).await;
        assert_eq!(status["othersCanReach"], true);
        d.shutdown().await;
        drop(logging);
        let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        let told: Vec<_> = log.lines().filter(|l| l.contains("the system does not tell who connects")).collect();
        assert!(told.len() == 1 && told[0].contains("WARN"), "{log}");
    }
}

#[tokio::test]
async fn klopf_status_says_nothing_more_when_the_lookup_works() {
    let (peers, other) = switched(Peer::Other);
    let d = start_with_peers(&MemoryLookup::new(), peers).await;
    let (ok, out) = klopf_status(&d).await;
    assert!(ok && !out.contains("Other accounts"), "{out}");
    // Someone else's Klopf on this port: the command says whose it is.
    other.store(true, Ordering::SeqCst);
    let (ok, out) = klopf_status(&d).await;
    assert!(!ok && out.contains(text::OTHER_ACCOUNT), "{out}");
    d.shutdown().await;
}
