//! M9: serving a folder. Anna's daemon lists and reads a folder Ben shares; every escape
//! attempt gets `not_found`; limits, repeats and ended grants.

mod common;

use std::time::Duration;

use common::*;
use klopf::{
    daemon::{
        documents::{self, DocError, Read, Target},
        grants,
        peer::PeerError,
        serve::MAX_READ,
    },
    proto::msg::{EntryKind, ErrorCode, Msg, new_id},
    store::{GrantDirection, GrantState, ReceiptDirection},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// Ben shares `receipts` from books with Anna's tax. Inside: plain files, an "Ask me first"
/// folder, two "Not shared" ones, links, and a secret beside the folder.
struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _base: tempfile::TempDir,
    root: std::path::PathBuf,
    grant: String,
}

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

async fn world() -> World {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    klopf::daemon::agents::add(ben.shared(), "legal", "Contracts").unwrap().unwrap();
    klopf::daemon::agents::set_visible(ben.shared(), "legal", &anna.id().to_string(), true).unwrap();
    klopf::daemon::agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();

    let base = tempfile::Builder::new().prefix("klopf-docs").tempdir().unwrap();
    let canon = base.path().canonicalize().unwrap();
    let root = canon.join("receipts");
    for d in ["2026/11", "private", "skip", "Café", "empty"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    std::fs::create_dir_all(canon.join("outside")).unwrap();
    std::fs::write(canon.join("outside/secret.txt"), b"secret").unwrap();
    std::fs::write(root.join("a.pdf"), bytes(200_000, 1)).unwrap();
    std::fs::write(root.join("2026/11/invoice-114.pdf"), bytes(48_211, 2)).unwrap();
    std::fs::write(root.join("2026/11/empty.txt"), b"").unwrap();
    std::fs::write(root.join("private/bank.pdf"), bytes(100, 3)).unwrap();
    std::fs::write(root.join("skip/hidden.pdf"), bytes(100, 4)).unwrap();
    std::fs::write(root.join("Café/menu.txt"), b"menu").unwrap();
    std::fs::write(root.join(".env"), b"KEY=1").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(canon.join("outside/secret.txt"), root.join("out.txt")).unwrap();
        symlink("../outside", root.join("out-dir")).unwrap();
        symlink("a.pdf", root.join("in.pdf")).unwrap();
        symlink("skip", root.join("in-dir")).unwrap();
    }

    let body = json!({
        "contact": anna.id().to_string(), "agent": "books", "toAgent": "tax", "label": "receipts",
        "path": root.to_string_lossy(), "expires": null,
        "exceptions": [
            { "path": "private", "mode": "ask" },
            { "path": "skip", "mode": "hide" },
            { "path": "Café", "mode": "hide" },
        ],
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let grant = created["grant"]["id"].as_str().unwrap().to_owned();
    let arrived = || anna.shared().store.grants(GrantDirection::Received, None).unwrap().iter().any(|g| g.id == grant);
    assert!(eventually(5, arrived).await, "the grant did not arrive");
    World { ben, anna, _base: base, root, grant }
}

fn target(w: &World) -> Target<'_> {
    Target { contact: w.ben.id(), from: "tax", to: "books", grant: &w.grant, deadline: None }
}

async fn read(w: &World, t: &Target<'_>, file: &str) -> Result<Read, DocError> {
    documents::read(w.anna.shared(), t, &new_id(), file, u64::MAX).await
}

fn code(r: Result<Read, DocError>) -> ErrorCode {
    match r {
        Err(DocError::Peer(PeerError::Rejected(e))) => e.code,
        other => panic!("expected an error, got {other:?}"),
    }
}

fn done(r: Result<Read, DocError>) -> (Vec<u8>, String) {
    match r {
        Ok(Read::Done { bytes, receipt_id, .. }) => (bytes, receipt_id),
        other => panic!("expected a file, got {other:?}"),
    }
}

/// A request sent as it is, without the requester's checks: what another program could send.
async fn raw(w: &World, msg: &Msg) -> Msg {
    let peer = w.anna.shared().connect(w.ben.id()).await.unwrap();
    let answer = match peer.exchange(msg).await {
        Ok(m) => m,
        Err(PeerError::Rejected(e)) => Msg::Error(e),
        Err(e) => panic!("{e}"),
    };
    peer.close();
    answer
}

fn error_code(m: &Msg) -> Option<ErrorCode> {
    match m {
        Msg::Error(e) => Some(e.code),
        _ => None,
    }
}

#[tokio::test]
async fn a_shared_file_arrives_byte_for_byte() {
    let w = world().await;
    let t = target(&w);

    let page = documents::list(w.anna.shared(), &t, "", None).await.unwrap();
    let names: Vec<_> = page.entries.iter().map(|e| (e.name.as_str(), e.kind, e.ask)).collect();
    assert_eq!(
        names,
        [
            ("2026", EntryKind::Dir, false),
            ("a.pdf", EntryKind::File, false),
            ("empty", EntryKind::Dir, false),
            ("private", EntryKind::Dir, true)
        ]
    );
    assert_eq!((page.next, page.dropped), (None, 0));
    assert_eq!(page.entries[1].size, Some(200_000));

    let page = documents::list(w.anna.shared(), &t, "2026/11", None).await.unwrap();
    assert_eq!(page.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["empty.txt", "invoice-114.pdf"]);
    assert!(documents::list(w.anna.shared(), &t, "empty", None).await.unwrap().entries.is_empty());

    for file in ["a.pdf", "2026/11/invoice-114.pdf", "2026/11/empty.txt"] {
        let (got, receipt_id) = done(read(&w, &t, file).await);
        assert_eq!(got, std::fs::read(w.root.join(file)).unwrap(), "{file}");
        // Both sides keep the receipt, and Ben's gets Anna's acknowledgement.
        let mine = w.anna.shared().store.receipt(ReceiptDirection::Received, &receipt_id).unwrap().unwrap();
        assert!(mine.ack.is_some());
        let acked = || {
            w.ben
                .shared()
                .store
                .receipt(ReceiptDirection::Issued, &receipt_id)
                .unwrap()
                .is_some_and(|r| r.ack.is_some())
        };
        assert!(eventually(5, acked).await, "{file}: no acknowledgement");
    }

    // Ben's side recorded the lists, once per folder with a counter.
    let events = w.ben.shared().store.events(Some(&w.anna.id().to_string()), 10).unwrap();
    let lists: Vec<_> = events.iter().filter(|e| e.kind == "list").map(|e| (e.path.as_deref(), e.count)).collect();
    assert_eq!(lists, [(Some("empty"), 1), (Some("2026/11"), 1), (Some(""), 1)]);
}

#[tokio::test]
async fn every_escape_attempt_gets_not_found() {
    let w = world().await;
    let t = target(&w);
    let outside = w.root.parent().unwrap().join("outside/secret.txt");
    let attempts = [
        "..",
        "../outside/secret.txt",
        "2026/../../outside/secret.txt",
        "/etc/passwd",
        outside.to_str().unwrap(),
        "..\\outside\\secret.txt",
        "2026\\11\\invoice-114.pdf",
        "./a.pdf",
        ".env",
        "a.pdf/",
        "2026//11/invoice-114.pdf",
        "C:/Windows/win.ini",
        "out.txt",
        "out-dir/secret.txt",
        "in.pdf",
        "in-dir/hidden.pdf",
        "skip/hidden.pdf",
        "Skip/hidden.pdf",
        "SKIP/hidden.pdf",
        "Café/menu.txt",
        "Cafe\u{301}/menu.txt",
        "A.PDF",
        "missing.pdf",
    ];
    for path in attempts {
        let attempt = documents::read_request(&t, &new_id(), path);
        assert_eq!(error_code(&raw(&w, &attempt).await), Some(ErrorCode::NotFound), "read {path}");
        let list = documents::list_request(&t, path, None);
        assert_eq!(error_code(&raw(&w, &list).await), Some(ErrorCode::NotFound), "list {path}");
    }
    // The wrong kind: a folder is no file, a file is no folder.
    let folder_read = documents::read_request(&t, &new_id(), "2026");
    assert_eq!(error_code(&raw(&w, &folder_read).await), Some(ErrorCode::NotFound));
    let list = documents::list_request(&t, "a.pdf", None);
    assert_eq!(error_code(&raw(&w, &list).await), Some(ErrorCode::NotFound));
    // A list never shows them.
    for dir in ["", "2026", "2026/11", "private", "empty"] {
        let page = documents::list(w.anna.shared(), &t, dir, None).await.unwrap();
        for e in &page.entries {
            assert!(!["out.txt", "out-dir", "in.pdf", "in-dir", "skip", "Café", ".env"].contains(&e.name.as_str()));
        }
    }
    // The requester's own checks: such a path is never sent.
    for path in ["..", "../outside/secret.txt", "/etc/passwd", "a\\b", ".env", ""] {
        assert!(matches!(read(&w, &t, path).await, Err(DocError::BadPath)), "{path}");
    }
    assert!(matches!(documents::list(w.anna.shared(), &t, "..", None).await, Err(DocError::BadPath)));
    // A hidden file stays hidden the same way a missing one is missing.
    let refused = w.ben.shared().store.events(None, 100).unwrap();
    assert!(refused.iter().all(|e| e.kind == "list" || e.code.as_deref() == Some("not_found")));
}

#[tokio::test]
async fn ten_mib_are_served_and_one_byte_more_is_too_large() {
    let w = world().await;
    let t = target(&w);
    std::fs::write(w.root.join("ok.bin"), bytes(MAX_READ as usize, 5)).unwrap();
    std::fs::write(w.root.join("big.bin"), bytes(MAX_READ as usize + 1, 6)).unwrap();
    let (got, _) = done(read(&w, &t, "ok.bin").await);
    assert_eq!(got.len() as u64, MAX_READ);
    assert_eq!(got, std::fs::read(w.root.join("ok.bin")).unwrap());
    assert_eq!(code(read(&w, &t, "big.bin").await), ErrorCode::TooLarge);
}

#[tokio::test]
async fn an_ask_first_file_waits_for_the_person() {
    let w = world().await;
    let t = target(&w);
    // Approvals come with M11; until then the read waits and nothing is served.
    assert_eq!(read(&w, &t, "private/bank.pdf").await.unwrap(), Read::NeedsApproval);
}

#[tokio::test]
async fn a_repeat_gets_the_same_receipt_and_a_changed_file_gets_changed() {
    let w = world().await;
    let t = target(&w);
    let id = new_id();
    let (first, receipt) = done(documents::read(w.anna.shared(), &t, &id, "a.pdf", u64::MAX).await);
    let (again, same) = done(documents::read(w.anna.shared(), &t, &id, "a.pdf", u64::MAX).await);
    assert_eq!((first, receipt.clone()), (again, same), "the same id gives the same receipt and bytes");
    let issued = w.ben.shared().store.grants(GrantDirection::Given, None).unwrap();
    assert_eq!(issued.len(), 1);

    std::fs::write(w.root.join("a.pdf"), bytes(200_000, 9)).unwrap();
    assert_eq!(code(documents::read(w.anna.shared(), &t, &id, "a.pdf", u64::MAX).await), ErrorCode::Changed);
    let (fresh, other) = done(read(&w, &t, "a.pdf").await);
    assert_eq!(fresh, std::fs::read(w.root.join("a.pdf")).unwrap(), "a new id gets the new file");
    assert_ne!(other, receipt);

    // An error is the outcome of its id too: a file that appears later does not change it.
    let id = new_id();
    assert_eq!(code(documents::read(w.anna.shared(), &t, &id, "late.pdf", u64::MAX).await), ErrorCode::NotFound);
    std::fs::write(w.root.join("late.pdf"), b"late").unwrap();
    assert_eq!(code(documents::read(w.anna.shared(), &t, &id, "late.pdf", u64::MAX).await), ErrorCode::NotFound);
    done(read(&w, &t, "late.pdf").await);
}

/// A repeat of a served read goes on only for what was served, within its own deadline and
/// 24 hours of the first answer, and it counts toward the limit like every request.
#[tokio::test]
async fn a_repeat_of_a_served_read_is_bounded() {
    let w = world().await;
    let t = target(&w);
    let file = "2026/11/invoice-114.pdf";
    let id = new_id();
    done(documents::read(w.anna.shared(), &t, &id, file, u64::MAX).await);

    // Another path under the same id is not what was served.
    let other = raw(&w, &documents::read_request(&t, &id, "a.pdf")).await;
    assert_eq!(error_code(&other), Some(ErrorCode::BadRequest), "{other:?}");

    // A repeat whose deadline passed.
    let late = Target { deadline: Some("2020-01-01T00:00:00Z"), ..target(&w) };
    let answer = raw(&w, &documents::read_request(&late, &id, file)).await;
    assert_eq!(error_code(&answer), Some(ErrorCode::DeadlinePassed), "{answer:?}");

    // More than 24 hours after the file was served.
    let db = rusqlite::Connection::open(w.ben.dir.path().join("klopf.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let n = db.execute("UPDATE receipts SET created_at = '2020-01-01T00:00:00Z' WHERE request_id = ?1", [&id]).unwrap();
    assert_eq!(n, 1);
    assert_eq!(code(documents::read(w.anna.shared(), &t, &id, file, u64::MAX).await), ErrorCode::DeadlinePassed);

    // Repeats count toward the 60 requests a minute.
    let id = new_id();
    done(documents::read(w.anna.shared(), &t, &id, file, u64::MAX).await);
    let mut busy = false;
    for _ in 0..61 {
        match documents::read(w.anna.shared(), &t, &id, file, u64::MAX).await {
            Ok(Read::Done { .. }) => {}
            Err(DocError::Peer(PeerError::Rejected(e))) if e.code == ErrorCode::Busy => {
                busy = true;
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(busy, "repeats are not counted");
}

#[tokio::test]
async fn a_grant_for_tax_used_by_another_agent_gets_no_grant() {
    let w = world().await;
    let other = Target { from: "assistant", ..target(&w) };
    assert_eq!(code(read(&w, &other, "a.pdf").await), ErrorCode::NoGrant);
    assert!(matches!(
        documents::list(w.anna.shared(), &other, "", None).await,
        Err(DocError::Peer(PeerError::Rejected(e))) if e.code == ErrorCode::NoGrant
    ));
    // Through another of Ben's agents, and with an unknown grant: the same answer.
    let through_legal = Target { to: "legal", ..target(&w) };
    assert_eq!(code(read(&w, &through_legal, "a.pdf").await), ErrorCode::NoGrant);
    let unknown = Target { grant: "g-01JF2Z8K3M5N7P9Q1R3S5T7V9X", ..target(&w) };
    assert_eq!(code(read(&w, &unknown, "a.pdf").await), ErrorCode::NoGrant);
    let refused = w.ben.shared().store.events(None, 10).unwrap();
    let no_grant: u64 = refused.iter().filter(|e| e.code.as_deref() == Some("no_grant")).map(|e| e.count).sum();
    assert_eq!(no_grant, 4, "{refused:?}");
    // The same refusal again raises the counter of its row.
    assert_eq!(code(read(&w, &other, "a.pdf").await), ErrorCode::NoGrant);
    let rows = w.ben.shared().store.events(None, 10).unwrap();
    assert!(rows.iter().any(|e| e.peer_agent == "assistant" && e.path.as_deref() == Some("a.pdf") && e.count == 2));
}

#[tokio::test]
async fn an_ended_and_an_expired_grant() {
    let w = world().await;
    let t = target(&w);
    done(read(&w, &t, "a.pdf").await);

    // Ben's clock passes the end: grant_expired until the sweep marks it expired.
    let db = rusqlite::Connection::open(w.ben.dir.path().join("klopf.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute("UPDATE grants SET expires_at = '2020-01-01T00:00:00Z' WHERE id = ?1", [&w.grant]).unwrap();
    assert_eq!(code(read(&w, &t, "a.pdf").await), ErrorCode::GrantExpired);
    assert_eq!(grants::expire_due(w.ben.shared()).unwrap(), 1);
    assert_eq!(w.ben.shared().store.given_grant(&w.grant).unwrap().unwrap().state, GrantState::Expired);
    // Step 1 of the spec: a grant not in state active is no_grant.
    assert_eq!(code(read(&w, &t, "a.pdf").await), ErrorCode::NoGrant);

    // Share again, then End now.
    let (status, _) =
        api(&w.ben, Method::PATCH, &format!("/grants/{}", w.grant), Some(json!({ "expires": "2099-01-06" }))).await;
    assert_eq!(status, StatusCode::OK);
    done(read(&w, &t, "a.pdf").await);
    let (status, _) = api(&w.ben, Method::DELETE, &format!("/grants/{}", w.grant), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(code(read(&w, &t, "a.pdf").await), ErrorCode::NoGrant);
    assert!(matches!(
        documents::list(w.anna.shared(), &t, "", None).await,
        Err(DocError::Peer(PeerError::Rejected(e))) if e.code == ErrorCode::NoGrant
    ));
}

#[tokio::test]
async fn a_list_pages_through_a_large_folder() {
    let w = world().await;
    let t = target(&w);
    std::fs::create_dir_all(w.root.join("many")).unwrap();
    for i in 0..1203 {
        std::fs::write(w.root.join(format!("many/receipt-{i:05}-{}.pdf", "x".repeat(40))), b"").unwrap();
    }
    let mut all = vec![];
    let mut after: Option<String> = None;
    let mut pages = 0;
    loop {
        let page = documents::list(w.anna.shared(), &t, "many", after.as_deref()).await.unwrap();
        assert!(page.entries.len() <= 500);
        pages += 1;
        all.extend(page.entries.into_iter().map(|e| e.name));
        match page.next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    assert!(pages >= 3, "{pages}");
    let mut sorted = all.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!((all.len(), all.clone()), (1203, sorted), "every name once, in byte order");
}

#[tokio::test]
async fn a_peer_without_the_feature_gets_no_document_request() {
    let lookup = iroh::address_lookup::memory::MemoryLookup::new();
    let anna = start(&lookup).await;
    set_up(&anna, "Anna", "Laptop");
    let (old, seen) = stage_1_peer(&lookup).await;
    let old_id = old.id().to_string();
    anna.shared().store.start_knock(&old_id, klopf::store::LinkedVia::Address, None).unwrap();
    anna.shared().store.accept(&old_id, None).unwrap();
    let t =
        Target { contact: old.id(), from: "tax", to: "books", grant: "g-01JF2Z8K3M5N7P9Q1R3S5T7V9X", deadline: None };
    assert!(matches!(documents::list(anna.shared(), &t, "", None).await, Err(DocError::NeedsUpdate)));
    assert!(matches!(
        documents::read(anna.shared(), &t, &new_id(), "a.pdf", u64::MAX).await,
        Err(DocError::NeedsUpdate)
    ));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(*seen.lock().unwrap(), Vec::<String>::new(), "a Stage 2 message went to a Stage 1 peer");
}

#[tokio::test]
async fn a_third_read_at_the_same_time_gets_busy() {
    let w = world().await;
    let t = target(&w);
    // Two reads that wait for their acknowledgement keep their places.
    let peer = w.anna.shared().connect(w.ben.id()).await.unwrap();
    let mut open = vec![];
    for _ in 0..2 {
        let (answer, stream) = peer.start_read(&documents::read_request(&t, &new_id(), "a.pdf")).await.unwrap();
        assert!(matches!(answer, Msg::Result(_)), "{answer:?}");
        open.push(stream);
    }
    let (answer, third) = peer.start_read(&documents::read_request(&t, &new_id(), "a.pdf")).await.unwrap();
    let Msg::Error(e) = answer else { panic!("{answer:?}") };
    assert_eq!((e.code, e.retry_after), (ErrorCode::Busy, Some(2)));
    third.abandon();
    // Once they are over, a read gets through again.
    for s in open {
        s.abandon();
    }
    let ok = || async { matches!(read(&w, &t, "a.pdf").await, Ok(Read::Done { .. })) };
    let mut served = false;
    for _ in 0..50 {
        if ok().await {
            served = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(served);
    peer.close();
}

#[tokio::test]
async fn a_stream_cut_in_the_bytes_is_repeated_with_the_same_id() {
    let w = world().await;
    let t = target(&w);
    let id = new_id();
    let peer = w.anna.shared().connect(w.ben.id()).await.unwrap();
    let (answer, mut stream) = peer.start_read(&documents::read_request(&t, &id, "a.pdf")).await.unwrap();
    let Msg::Result(first) = answer else { panic!("{answer:?}") };
    // Half the bytes, then the stream breaks.
    stream.bytes(100_000).await.unwrap();
    stream.abandon();
    peer.close();

    let (got, receipt_id) = done(documents::read(w.anna.shared(), &t, &id, "a.pdf", u64::MAX).await);
    assert_eq!(got, std::fs::read(w.root.join("a.pdf")).unwrap(), "the file arrives once, whole");
    assert_eq!(
        first.receipt.unwrap().body,
        w.anna.shared().store.receipt(ReceiptDirection::Received, &receipt_id).unwrap().unwrap().signed.body
    );
    let issued = w.ben.shared().store.issued_receipt_for(&w.anna.id().to_string(), &id).unwrap().unwrap();
    assert_eq!(issued.id, receipt_id, "one receipt for the request");
}

#[tokio::test]
async fn an_acknowledgement_can_come_as_its_own_exchange() {
    let w = world().await;
    let t = target(&w);
    let id = new_id();
    let peer = w.anna.shared().connect(w.ben.id()).await.unwrap();
    let (answer, mut stream) = peer.start_read(&documents::read_request(&t, &id, "a.pdf")).await.unwrap();
    let Msg::Result(result) = answer else { panic!("{answer:?}") };
    stream.bytes(result.size.unwrap() as usize).await.unwrap();
    // The stream breaks before the acknowledgement.
    stream.abandon();
    let receipt = result.receipt.unwrap();
    let hash = receipt.body_sha256().unwrap();
    let receipt_id = data_encoding::HEXLOWER.encode(&hash);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let unacked = w.ben.shared().store.receipt(ReceiptDirection::Issued, &receipt_id).unwrap().unwrap();
    assert_eq!(unacked.ack, None, "delivered, not confirmed");

    // A forged acknowledgement is refused, the right one is taken.
    let forged = klopf::proto::signed::sign_ack(&iroh::SecretKey::generate(), &hash);
    let bad = Msg::ReceiptAck(klopf::proto::msg::ReceiptAck { id: id.clone(), sig: forged });
    assert_eq!(error_code(&raw(&w, &bad).await), Some(ErrorCode::BadRequest));
    let sig = klopf::proto::signed::sign_ack(w.anna.shared().endpoint.secret_key(), &hash);
    let ack = Msg::ReceiptAck(klopf::proto::msg::ReceiptAck { id: id.clone(), sig: sig.clone() });
    let Msg::Result(done_) = raw(&w, &ack).await else { panic!() };
    assert_eq!((done_.id.as_str(), done_.state.as_str()), (id.as_str(), "done"));
    let acked = w.ben.shared().store.receipt(ReceiptDirection::Issued, &receipt_id).unwrap().unwrap();
    assert_eq!(acked.ack.as_deref(), Some(sig.as_str()));
    // For a request without a receipt: not_found.
    let none = Msg::ReceiptAck(klopf::proto::msg::ReceiptAck { id: new_id(), sig });
    assert_eq!(error_code(&raw(&w, &none).await), Some(ErrorCode::NotFound));
    peer.close();
}

#[tokio::test]
async fn fuzzed_document_frames_from_a_contact_never_panic_the_daemon() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let panics = Arc::new(AtomicUsize::new(0));
    let counter = panics.clone();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        counter.fetch_add(1, Ordering::SeqCst);
        default_hook(info);
    }));

    let w = world().await;
    let conn = w.anna.shared().endpoint.connect(w.ben.id(), klopf::proto::ALPN).await.unwrap();
    let hello = klopf::proto::msg::encode(&Msg::Hello(klopf::proto::msg::Hello::request()));
    assert!(matches!(raw_exchange(&conn, &framed(&hello)).await, Some(Msg::Hello(_))));
    let deadline = klopf::daemon::linking::after(Duration::from_secs(3600));
    let g = &w.grant;
    let seeds: Vec<Vec<u8>> = vec![
        format!(r#"{{"v":1,"type":"request","id":"01JF32B","from":"tax","to":"books","do":"documents.list","grant":"{g}","args":{{"path":"2026/11","after":null}},"deadline":"{deadline}"}}"#).into_bytes(),
        format!(r#"{{"v":1,"type":"request","id":"01JF33C","from":"tax","to":"books","do":"documents.read","grant":"{g}","args":{{"path":"a.pdf"}},"deadline":"{deadline}"}}"#).into_bytes(),
        br#"{"v":1,"type":"receipt.ack","id":"01JF33C","sig":"ed25519:7be3"}"#.to_vec(),
        br#"{"v":1,"type":"result","id":"01JF32B","state":"done","entries":[{"name":"x","kind":"file","size":1,"ask":false}],"next":null}"#.to_vec(),
    ];
    for i in 0..1000u32 {
        let mut body = seeds[i as usize % seeds.len()].clone();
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
        let _ = tokio::time::timeout(Duration::from_secs(5), raw_exchange(&conn, &framed(&body))).await;
    }
    let peer = w.anna.shared().connect(w.ben.id()).await.unwrap();
    assert_eq!(peer.remote_hello().versions, vec![1]);
    assert_eq!(panics.load(Ordering::SeqCst), 0, "the daemon panicked");
}
