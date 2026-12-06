//! M1: two daemons exchange `hello`; broken and hostile frames are answered or closed.

mod common;

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use common::*;
use klopf::{
    daemon::peer::PeerError,
    proto::{
        SOFTWARE,
        frame::MAX_FRAME,
        msg::{ErrorCode, Hello, Msg, encode},
    },
};

fn hello_bytes(versions: &[u32]) -> Vec<u8> {
    framed(&encode(&Msg::Hello(Hello { versions: versions.to_vec(), ..Hello::request() })))
}

fn error_code(m: Option<Msg>) -> ErrorCode {
    match m {
        Some(Msg::Error(e)) => {
            assert!(!e.now.is_empty(), "every response carries now");
            e.code
        }
        other => panic!("expected an error, got {other:?}"),
    }
}

#[tokio::test]
async fn two_daemons_exchange_hello() {
    let (a, b, _lookup) = start_pair().await;

    let peer = a.connect(b.id()).await.unwrap();
    assert_eq!(peer.remote_id(), b.id());
    let h = peer.remote_hello();
    assert_eq!(h.versions, vec![1]);
    assert_eq!(h.software, SOFTWARE);
    assert!(h.now.is_some(), "every response carries now");

    // And the other way round.
    let back = b.connect(a.id()).await.unwrap();
    assert_eq!(back.remote_id(), a.id());

    // A second hello on an open connection is harmless.
    let again = peer.exchange(&Msg::Hello(Hello::request())).await.unwrap();
    assert!(matches!(again, Msg::Hello(_)));

    peer.close();
    back.close();
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test]
async fn device_id_survives_a_restart() {
    let lookup = iroh::address_lookup::memory::MemoryLookup::new();
    let a = start(&lookup).await;
    let id = a.id();
    let dir = a.dir.path().to_path_buf();
    let common::TestDaemon { daemon, dir: tmp } = a;
    daemon.shutdown().await;

    let again = klopf::daemon::Daemon::start(klopf::daemon::Config {
        data_dir: dir,
        http_port: 0,
        network: klopf::daemon::Network::Local(lookup),
        running_dir: None,
    })
    .await
    .unwrap();
    assert_eq!(again.id(), id);
    again.shutdown().await;
    drop(tmp);
}

#[tokio::test]
async fn no_common_version_closes_the_connection() {
    let (a, _b, lookup) = start_pair().await;
    let ep = raw_endpoint(&lookup).await;
    let conn = raw_connect(&ep, a.id()).await;

    assert_eq!(error_code(raw_exchange(&conn, &hello_bytes(&[2, 3])).await), ErrorCode::UnsupportedVersion);
    tokio::time::timeout(Duration::from_secs(5), conn.closed()).await.expect("connection closed");
}

#[tokio::test]
async fn first_exchange_must_be_hello() {
    let (a, _b, lookup) = start_pair().await;
    let ep = raw_endpoint(&lookup).await;
    let conn = raw_connect(&ep, a.id()).await;

    let not_hello = framed(br#"{"v":1,"type":"agents.list"}"#);
    assert_eq!(error_code(raw_exchange(&conn, &not_hello).await), ErrorCode::BadRequest);
    tokio::time::timeout(Duration::from_secs(5), conn.closed()).await.expect("connection closed");
}

#[tokio::test]
async fn bad_frames_after_hello_get_errors() {
    let (a, _b, lookup) = start_pair().await;
    let ep = raw_endpoint(&lookup).await;
    let conn = raw_connect(&ep, a.id()).await;
    assert!(matches!(raw_exchange(&conn, &hello_bytes(&[1])).await, Some(Msg::Hello(_))));

    // Unknown type: bad_request, with the id echoed.
    let unknown = framed(br#"{"v":1,"type":"teleport","id":"01JEKQ2T9W6X8Z4M3N7P5R1S0V"}"#);
    match raw_exchange(&conn, &unknown).await {
        Some(Msg::Error(e)) => {
            assert_eq!(e.code, ErrorCode::BadRequest);
            assert_eq!(e.id.as_deref(), Some("01JEKQ2T9W6X8Z4M3N7P5R1S0V"));
        }
        other => panic!("{other:?}"),
    }

    // Not JSON.
    assert_eq!(error_code(raw_exchange(&conn, &framed(b"\x00\xffnope")).await), ErrorCode::BadRequest);

    // Wrong version in the envelope.
    let v2 = framed(br#"{"v":2,"type":"error","code":"busy","retry":"later"}"#);
    assert_eq!(error_code(raw_exchange(&conn, &v2).await), ErrorCode::BadRequest);

    // Too large: refused from the header alone.
    let mut big = ((MAX_FRAME + 1) as u32).to_be_bytes().to_vec();
    big.extend(std::iter::repeat_n(b' ', MAX_FRAME + 1));
    assert_eq!(error_code(raw_exchange(&conn, &big).await), ErrorCode::TooLarge);

    // Truncated: header promises more than arrives.
    let mut short = 100u32.to_be_bytes().to_vec();
    short.extend_from_slice(b"{}");
    assert_eq!(error_code(raw_exchange(&conn, &short).await), ErrorCode::BadRequest);

    // The connection still works afterwards.
    assert!(matches!(raw_exchange(&conn, &hello_bytes(&[1])).await, Some(Msg::Hello(_))));
}

#[tokio::test]
async fn fuzz_frames_never_panic_the_daemon() {
    let panics = Arc::new(AtomicUsize::new(0));
    let counter = panics.clone();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        counter.fetch_add(1, Ordering::SeqCst);
        default_hook(info);
    }));

    let (a, _b, lookup) = start_pair().await;
    let ep = raw_endpoint(&lookup).await;
    let conn = raw_connect(&ep, a.id()).await;
    assert!(matches!(raw_exchange(&conn, &hello_bytes(&[1])).await, Some(Msg::Hello(_))));

    let seeds: Vec<Vec<u8>> = vec![
        encode(&Msg::Hello(Hello::request())),
        br#"{"v":1,"type":"knock","invite":"x","card":{"name":"A","device":"B","cardVersion":1}}"#.to_vec(),
        br#"{"v":1,"type":"request","id":"x","from":"tax","to":"books","do":"message.send","args":{"text":"hi","replyTo":null},"deadline":"2026-12-07T16:42:00Z"}"#.to_vec(),
        br#"{"v":1,"type":"error","code":"busy","retry":"later","retryAfter":5}"#.to_vec(),
    ];

    for i in 0..1000u32 {
        let bytes: Vec<u8> = match i % 4 {
            // Pure random bytes, without a frame header.
            0 => (0..rand::random_range(0..200)).map(|_| rand::random()).collect(),
            // A valid header with a random body.
            1 => framed(&(0..rand::random_range(0..300)).map(|_| rand::random()).collect::<Vec<u8>>()),
            // A mutated valid message.
            _ => {
                let mut body = seeds[(i as usize / 4) % seeds.len()].clone();
                for _ in 0..rand::random_range(1..6) {
                    let at = rand::random_range(0..body.len());
                    match rand::random_range(0..3) {
                        0 => body[at] = rand::random(),
                        1 => {
                            body.remove(at);
                        }
                        _ => body.insert(at, rand::random()),
                    }
                }
                framed(&body)
            }
        };
        // Either an error answer or a closed stream is fine. A valid answer is fine too
        // when the mutation happened to keep the message valid.
        let _ = raw_exchange(&conn, &bytes).await;
    }

    // The daemon is still alive and well.
    let peer = _b.connect(a.id()).await.unwrap();
    assert_eq!(peer.remote_hello().versions, vec![1]);
    assert_eq!(panics.load(Ordering::SeqCst), 0, "the daemon panicked");
}

#[tokio::test]
async fn unreachable_device_is_reported() {
    let (a, _b, _lookup) = start_pair().await;
    let nobody = iroh::SecretKey::generate().public();
    let r = tokio::time::timeout(Duration::from_secs(30), a.connect(nobody)).await.expect("gives up");
    assert!(matches!(r, Err(PeerError::Unreachable(_))), "{:?}", r.err());
}
