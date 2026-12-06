//! Security rules for the local web server that exist in M1: Host check and bearer token.

mod common;

use common::*;
use klopf::{client::Client, http::api::Status};
use reqwest::{StatusCode, header};

fn http() -> reqwest::Client {
    klopf::client::local_http_client()
}

#[tokio::test]
async fn status_with_token() {
    let (a, _b, _lookup) = start_pair().await;
    let s = Client::new(a.dir.path(), a.http_port()).unwrap().status().await.unwrap();
    assert_eq!(s.device_id, a.id().to_string());
    assert_eq!(s.device_id.len(), 64);
    assert_eq!(s.name, None);
    assert_eq!(s.pending_knocks, 0);
    assert!(!s.online, "no relays in tests, so offline");
}

#[tokio::test]
async fn api_without_or_with_wrong_token_is_rejected() {
    let (a, _b, _lookup) = start_pair().await;
    let url = format!("http://127.0.0.1:{}/api/status", a.http_port());

    let none = http().get(&url).send().await.unwrap();
    assert_eq!(none.status(), StatusCode::UNAUTHORIZED);

    let wrong = http().get(&url).bearer_auth("0".repeat(64)).send().await.unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    let token = std::fs::read_to_string(a.dir.path().join("api-token")).unwrap();
    let basic = http().get(&url).header(header::AUTHORIZATION, format!("Basic {}", token.trim()));
    assert_eq!(basic.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);

    let ok = http().get(&url).bearer_auth(token.trim()).send().await.unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(ok.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none(), "no CORS headers");
    let s: Status = ok.json().await.unwrap();
    assert_eq!(s.device_id, a.id().to_string());
}

#[tokio::test]
async fn foreign_host_is_rejected() {
    let (a, _b, _lookup) = start_pair().await;
    let port = a.http_port();
    let token = std::fs::read_to_string(a.dir.path().join("api-token")).unwrap();

    for (host, want) in [
        (format!("klopf.localhost:{port}"), StatusCode::OK),
        (format!("localhost:{port}"), StatusCode::OK),
        (format!("127.0.0.1:{port}"), StatusCode::OK),
        ("evil.example".to_string(), StatusCode::MISDIRECTED_REQUEST),
        (format!("evil.example:{port}"), StatusCode::MISDIRECTED_REQUEST),
        (format!("klopf.localhost:{}", port.wrapping_add(1)), StatusCode::MISDIRECTED_REQUEST),
        (format!("klopf.localhost.evil.example:{port}"), StatusCode::MISDIRECTED_REQUEST),
    ] {
        for path in ["/", "/api/status"] {
            let r = http()
                .get(format!("http://127.0.0.1:{port}{path}"))
                .header(header::HOST, &host)
                .bearer_auth(token.trim())
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), want, "Host {host} on {path}");
        }
    }
}

#[tokio::test]
async fn token_and_key_files_are_private() {
    let (a, _b, _lookup) = start_pair().await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in ["device.key", "api-token", "klopf.sqlite"] {
            let mode = std::fs::metadata(a.dir.path().join(f)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{f}");
        }
        let mode = std::fs::metadata(a.dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "data directory");
    }
}
