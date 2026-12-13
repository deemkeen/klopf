//! `klopf open`: the web UI of a Klopf on another computer. The other computer is a test
//! daemon; the way to it, SSH in real life, is a Unix socket that forwards to its port.

mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::http::{
    self,
    peer::{Lookup, Peer},
    remote::{self, Found, Remote},
};
use reqwest::{StatusCode, header};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::{TcpStream, UnixListener},
    process::{Child, Command},
};

/// Forwards connections to a Unix socket in `dir` to a port here, as `ssh -L` does.
fn tunnel(dir: &Path, port: u16) -> PathBuf {
    let path = dir.join("tunnel");
    let listener = UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        while let Ok((mut from, _)) = listener.accept().await {
            tokio::spawn(async move {
                // Nothing there: the connection just closes, as with ssh.
                if let Ok(mut to) = TcpStream::connect(("127.0.0.1", port)).await {
                    let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await;
                }
            });
        }
    });
    path
}

async fn get(port: u16, host: &str, path: &str) -> reqwest::Response {
    klopf::client::local_http_client()
        .get(format!("http://127.0.0.1:{port}{path}"))
        .header(header::HOST, format!("{host}:{port}"))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn the_other_web_ui_works_at_its_own_address() {
    let d = start(&MemoryLookup::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let there = Remote::new(&tunnel(dir.path(), d.http_port()), d.http_port(), "dabox").unwrap();
    assert_eq!(there.find().await, Found::Klopf);
    let listeners = http::bind(0, Lookup::default()).await.unwrap();
    let port = listeners.port();
    let _server = remote::serve(listeners, "dabox.localhost", there);

    // A page with its security headers, and the files it loads.
    let r = get(port, "dabox.localhost", "/").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_SECURITY_POLICY], http::CSP);
    assert!(r.text().await.unwrap().contains(&api_token(&d)));
    let css = get(port, "dabox.localhost", "/static/app.css").await.bytes().await.unwrap();
    assert_eq!(css, get(d.http_port(), "klopf.localhost", "/static/app.css").await.bytes().await.unwrap());

    // A form and a call with the token.
    let client = klopf::client::local_http_client();
    let form = [("token", api_token(&d)), ("name", "Anna".into()), ("device_label", "dabox".into())];
    let r = client
        .post(format!("http://127.0.0.1:{port}/setup"))
        .header(header::HOST, format!("dabox.localhost:{port}"))
        .form(&form)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success() || r.status().is_redirection(), "{}", r.status());
    let status = client
        .get(format!("http://127.0.0.1:{port}/api/status?x=1"))
        .bearer_auth(api_token(&d))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(status["name"], "Anna");

    // Another name that points here reads nothing, not even that of the Klopf here.
    for host in ["example.com", "klopf.localhost"] {
        let r = get(port, host, "/").await;
        assert_eq!(r.status(), StatusCode::MISDIRECTED_REQUEST, "{host}");
        assert!(!r.text().await.unwrap().contains(&api_token(&d)));
    }

    // Gone there: one sentence here.
    d.shutdown().await;
    let r = get(port, "dabox.localhost", "/").await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    assert!(r.text().await.unwrap().contains("dabox does not answer"));
}

#[tokio::test]
async fn another_account_here_gets_nothing_of_the_other_klopf() {
    let d = start(&MemoryLookup::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let there = Remote::new(&tunnel(dir.path(), d.http_port()), d.http_port(), "dabox").unwrap();
    // The first answer is for the self-tests of the two sockets.
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let peers = Lookup::new(move |_, _| match asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
        0 | 1 => Peer::Same,
        _ => Peer::Other,
    });
    let listeners = http::bind(0, peers).await.unwrap();
    let port = listeners.port();
    let _server = remote::serve(listeners, "dabox.localhost", there);
    let r = get(port, "dabox.localhost", "/").await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    assert_eq!(r.text().await.unwrap(), "This Klopf belongs to another account on this computer.\n");
    d.shutdown().await;
}

/// `klopf open` with a program `ssh` of the test: `script` gets the socket `ssh` is to
/// forward as `$sock`, and writes what it was started with to `args`.
fn open(dir: &Path, script: &str, args: &[&str]) -> Child {
    let ssh = dir.join("ssh");
    let body = format!(
        "#!/bin/sh\necho \"$@\" > '{0}/args'\necho $$ > '{0}/pid'\nwhile [ \"$1\" != -L ]; do shift; done\nsock=${{2%%:*}}\n{script}\n",
        dir.display()
    );
    std::fs::write(&ssh, body).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    Command::new(env!("CARGO_BIN_EXE_klopf"))
        .args(["open", "--no-browser", "--local-port", "0"])
        .args(args)
        .env("PATH", path)
        .env("HOME", dir)
        .env_remove("KLOPF_PORT")
        .env_remove("KLOPF_DATA_DIR")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

/// The directory of the socket, from what `ssh` was started with.
fn socket_dir(dir: &Path) -> PathBuf {
    let args = std::fs::read_to_string(dir.join("args")).unwrap();
    let forward = args.split(" -L ").nth(1).unwrap();
    Path::new(forward.split(':').next().unwrap()).parent().unwrap().to_owned()
}

fn runs(pid: &str) -> bool {
    std::process::Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().unwrap().success()
}

#[tokio::test]
async fn the_command_opens_it_and_leaves_nothing_behind() {
    let d = start(&MemoryLookup::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let there = d.http_port().to_string();
    let script = format!("ln -s '{}' \"$sock\"\nexec sleep 600", tunnel(dir.path(), d.http_port()).display());
    let mut child = open(dir.path(), &script, &["anna@dabox", "--remote-port", &there]);
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(20), out.next_line()).await.unwrap().unwrap().unwrap();
    let url = line.strip_prefix("Klopf on anna@dabox: ").unwrap_or_else(|| panic!("{line}")).to_owned();
    let port: u16 = url.strip_prefix("http://dabox.localhost:").unwrap().trim_end_matches('/').parse().unwrap();
    assert!(get(port, "dabox.localhost", "/").await.text().await.unwrap().contains(&api_token(&d)));

    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    assert!(args.trim_end().ends_with(&format!(":127.0.0.1:{there} -- anna@dabox")), "{args}");
    let (ssh, sockets) = (std::fs::read_to_string(dir.path().join("pid")).unwrap(), socket_dir(dir.path()));
    assert!(runs(&ssh) && sockets.exists());
    std::process::Command::new("kill").arg(child.id().unwrap().to_string()).status().unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(10), child.wait()).await.unwrap().unwrap();
    assert!(ended.success());
    assert!(!runs(&ssh), "ssh ended too");
    assert!(!sockets.exists(), "the socket is gone");
    d.shutdown().await;
}

async fn says(child: Child) -> String {
    let out = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output()).await.unwrap().unwrap();
    assert_eq!(out.status.code(), Some(1));
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[tokio::test]
async fn the_command_says_what_is_wrong() {
    let dir = tempfile::tempdir().unwrap();
    let err = says(open(
        dir.path(),
        "echo 'setsockopt TCP_NODELAY: x' >&2; echo 'ssh: no such host' >&2; exit 255",
        &["nowhere"],
    ))
    .await;
    assert!(err.contains("ssh: no such host") && err.contains("SSH did not reach nowhere"), "{err}");
    assert!(!err.contains("setsockopt"), "{err}");
    assert!(!socket_dir(dir.path()).exists());

    // A port nobody listens on.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let script = format!("ln -s '{}' \"$sock\"\nexec sleep 600", tunnel(dir.path(), free).display());
    let err = says(open(dir.path(), &script, &["dabox", "--remote-port", &free.to_string()])).await;
    assert!(err.contains(&format!("No Klopf answers on port {free} of dabox")), "{err}");

    // The way ends while it is open.
    let d = start(&MemoryLookup::new()).await;
    let more = tempfile::tempdir().unwrap();
    let script = format!("ln -s '{}' \"$sock\"\nsleep 3", tunnel(more.path(), d.http_port()).display());
    let err = says(open(more.path(), &script, &["dabox", "--remote-port", &d.http_port().to_string()])).await;
    assert!(err.contains("The connection to dabox ended."), "{err}");
    d.shutdown().await;

    // Nothing that ssh would read as an option.
    let err = says(open(dir.path(), "touch \"$sock\"", &["--", "-oProxyCommand=true"])).await;
    assert!(err.contains("as ssh takes it"), "{err}");
}
