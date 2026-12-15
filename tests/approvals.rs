//! M11: approvals and receipts. A read of an "Ask me first" file waits for Ben's decision:
//! Allow once on Home lets it through, Decline ends it with `denied`, no answer with
//! `deadline_passed`. Every served read has a receipt that both sides keep, an acknowledgement
//! that did not make it goes out again, and an exported receipt checks without a daemon.

mod common;

use std::{path::PathBuf, time::Duration};

use common::*;
use klopf::{
    daemon::{
        documents::{self, DocError, Read, Target},
        fetches,
        peer::PeerError,
    },
    http::{html::esc as esc_html, text},
    proto::msg::{ErrorCode, new_id},
    store::{FetchState, GrantDirection, ReceiptDirection},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _base: tempfile::TempDir,
    root: PathBuf,
    grant: String,
}

fn pdf(seed: &str) -> Vec<u8> {
    format!("%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\n% {seed}\ntrailer << /Root 1 0 R >>\n%%EOF\n").into_bytes()
}

/// Ben shares `receipts` from books with Anna's tax. `private` is "Ask me first".
async fn world() -> World {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    klopf::daemon::agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();

    let base = tempfile::Builder::new().prefix("klopf-approvals").tempdir().unwrap();
    let root = base.path().canonicalize().unwrap().join("receipts");
    std::fs::create_dir_all(root.join("private")).unwrap();
    std::fs::write(root.join("invoice-114.pdf"), pdf("invoice 114")).unwrap();
    std::fs::write(root.join("private/bank-2026.pdf"), pdf("bank 2026")).unwrap();
    std::fs::write(root.join("private/other.pdf"), pdf("other")).unwrap();

    let body = json!({
        "contact": anna.id().to_string(), "agent": "books", "toAgent": "tax", "label": "receipts",
        "path": root.to_string_lossy(), "expires": null,
        "exceptions": [ { "path": "private", "mode": "ask" } ],
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let grant = created["grant"]["id"].as_str().unwrap().to_owned();
    let arrived = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "the grant did not arrive");
    World { ben, anna, _base: base, root, grant }
}

fn target<'a>(w: &'a World, deadline: Option<&'a str>) -> Target<'a> {
    Target { contact: w.ben.id(), from: "tax", to: "books", grant: &w.grant, deadline }
}

fn rejected(r: Result<Read, DocError>) -> klopf::proto::msg::ErrorMsg {
    match r {
        Err(DocError::Peer(PeerError::Rejected(e))) => e,
        other => panic!("expected an error answer, got {other:?}"),
    }
}

async fn approvals(d: &TestDaemon) -> Vec<Value> {
    let (status, list) = api(d, Method::GET, "/approvals", None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    list.as_array().unwrap().clone()
}

/// Waits until Ben has `n` approvals waiting.
async fn wait_for_approvals(d: &TestDaemon, n: usize) -> Vec<Value> {
    for _ in 0..100 {
        let list = approvals(d).await;
        if list.len() == n {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("expected {n} waiting approvals, got {:?}", approvals(d).await);
}

#[tokio::test]
async fn an_ask_me_first_file_arrives_after_one_click() {
    let w = world().await;
    let f = fetches::start(w.anna.shared(), "tax", "ben/books", "receipts", "private/bank-2026.pdf").unwrap().unwrap();

    // Ben is asked. The sentence is built from checked values only.
    let list = wait_for_approvals(&w.ben, 1).await;
    assert_eq!(list[0]["text"], "Anna's agent tax wants to read private/bank-2026.pdf from receipts.");
    assert_eq!((list[0]["agent"].as_str(), list[0]["share"].as_str()), (Some("tax"), Some("receipts")));
    let (_, status) = api(&w.ben, Method::GET, "/status", None).await;
    assert_eq!(status["approvals"], 1);
    let anna_waits =
        || w.anna.shared().store.fetch_by_seq(f.seq).unwrap().is_some_and(|f| f.state == FetchState::NeedsApproval);
    assert!(eventually(10, anna_waits).await, "Anna's fetch waits for Ben");
    // Ben gets the notice (SPEC-STAGE3), without the path or the agent.
    assert!(eventually(5, || !w.ben.shared().notices.recorded().is_empty()).await);
    assert_eq!(w.ben.shared().notices.recorded()[0].last().unwrap(), "A read waits for your OK.");

    // Anna's conversation shows the file card with its two buttons, the tab title counts it,
    // and Klopf's own conversation says where it waits.
    let (_, talk) = page(&w.ben, &format!("/contacts/{}", w.anna.id())).await;
    assert!(talk.contains(&text::read_asks("Anna")), "{talk}");
    assert!(talk.contains(r#"<span class="filecard__name">private/bank-2026.pdf</span>"#), "{talk}");
    assert!(talk.contains(">Allow once<") && talk.contains(">Decline<"));
    assert!(talk.contains("<title>(1) Klopf (Ben@Office Mac)</title>"), "{talk}");
    let (_, home) = page(&w.ben, "/").await;
    assert!(home.contains(&esc_html(&text::klopf_waits_in("Anna", 1))), "{home}");

    // One click.
    let seq = list[0]["seq"].as_i64().unwrap();
    let token = api_token(&w.ben);
    let (status, answer) = post_form(&w.ben, &format!("/approvals/{seq}/allow"), &[("token", &token)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(answer.contains("Allowed once."), "{answer}");
    assert!(!answer.contains(">Allow once<"), "the row is gone");

    // The fetch repeats after 5 seconds and gets the file.
    let done = || w.anna.shared().store.fetch_by_seq(f.seq).unwrap().is_some_and(|f| f.state == FetchState::Done);
    assert!(eventually(15, done).await, "{:?}", w.anna.shared().store.fetch_by_seq(f.seq).unwrap());
    let f = w.anna.shared().store.fetch_by_seq(f.seq).unwrap().unwrap();
    assert_eq!(std::fs::read(f.local_path.unwrap()).unwrap(), pdf("bank 2026"));

    // Both receipts say the person allowed it by hand.
    let (_, issued) = api(&w.ben, Method::GET, "/receipts?direction=issued", None).await;
    assert_eq!(issued[0]["approved"], true, "{issued}");
    assert_eq!(issued[0]["path"], "private/bank-2026.pdf");
    let (_, received) = api(&w.anna, Method::GET, "/receipts?direction=received", None).await;
    assert_eq!(received[0]["approved"], true, "{received}");
    assert_eq!(received[0]["id"], issued[0]["id"], "the same receipt on both sides");

    // Allow once covers one request: the next read of the same file asks again.
    fetches::start(w.anna.shared(), "tax", "ben/books", "receipts", "private/bank-2026.pdf").unwrap().unwrap();
    wait_for_approvals(&w.ben, 1).await;
}

#[tokio::test]
async fn decline_and_no_answer() {
    let w = world().await;
    let t = target(&w, None);

    // Decline: the next repeat ends with `denied`.
    let id = new_id();
    let r = documents::read(w.anna.shared(), &t, &id, "private/bank-2026.pdf", u64::MAX).await;
    assert!(matches!(r, Ok(Read::NeedsApproval)), "{r:?}");
    // A repeat while it waits gets the same answer, and no second approval is made.
    let r = documents::read(w.anna.shared(), &t, &id, "private/bank-2026.pdf", u64::MAX).await;
    assert!(matches!(r, Ok(Read::NeedsApproval)), "{r:?}");
    let list = approvals(&w.ben).await;
    assert_eq!(list.len(), 1);
    // The same `id` for another path is not what was approved.
    let other = documents::read(w.anna.shared(), &t, &id, "private/other.pdf", u64::MAX).await;
    assert_eq!(rejected(other).code, ErrorCode::BadRequest);
    let seq = list[0]["seq"].as_i64().unwrap();
    let (status, d) = api(&w.ben, Method::POST, &format!("/approvals/{seq}/decline"), Some(json!({}))).await;
    assert_eq!((status, d["state"].as_str()), (StatusCode::OK, Some("declined")), "{d}");
    let (status, _) = api(&w.ben, Method::POST, &format!("/approvals/{seq}/allow"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "decided once");
    let r = documents::read(w.anna.shared(), &t, &id, "private/bank-2026.pdf", u64::MAX).await;
    assert_eq!(rejected(r).code, ErrorCode::Denied);

    // No answer: the approval ends with the request's deadline, the repeat gets
    // `deadline_passed`.
    let soon = (chrono::Utc::now() + chrono::Duration::seconds(3)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let short = target(&w, Some(&soon));
    let id = new_id();
    let r = documents::read(w.anna.shared(), &short, &id, "private/bank-2026.pdf", u64::MAX).await;
    assert!(matches!(r, Ok(Read::NeedsApproval)), "{r:?}");
    assert_eq!(approvals(&w.ben).await.len(), 1);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(approvals(&w.ben).await.is_empty(), "it no longer waits");
    let later = target(&w, None);
    let r = documents::read(w.anna.shared(), &later, &id, "private/bank-2026.pdf", u64::MAX).await;
    assert_eq!(rejected(r).code, ErrorCode::DeadlinePassed);

    // A file outside the exception needs no one.
    let r = documents::read(w.anna.shared(), &t, &new_id(), "invoice-114.pdf", u64::MAX).await;
    assert!(matches!(r, Ok(Read::Done { .. })), "{r:?}");
}

#[tokio::test]
async fn at_most_twenty_approvals_wait_per_contact() {
    let w = world().await;
    let t = target(&w, None);
    for _ in 0..20 {
        let r = documents::read(w.anna.shared(), &t, &new_id(), "private/bank-2026.pdf", u64::MAX).await;
        assert!(matches!(r, Ok(Read::NeedsApproval)), "{r:?}");
    }
    let e = rejected(documents::read(w.anna.shared(), &t, &new_id(), "private/bank-2026.pdf", u64::MAX).await);
    assert_eq!((e.code, e.retry_after), (ErrorCode::Busy, Some(60)));
    assert_eq!(approvals(&w.ben).await.len(), 20);
}

#[tokio::test]
async fn an_ended_share_takes_its_approvals_off_home() {
    let w = world().await;
    let t = target(&w, None);
    let id = new_id();
    let r = documents::read(w.anna.shared(), &t, &id, "private/bank-2026.pdf", u64::MAX).await;
    assert!(matches!(r, Ok(Read::NeedsApproval)), "{r:?}");
    let seq = approvals(&w.ben).await[0]["seq"].as_i64().unwrap();
    let (status, _) = api(&w.ben, Method::DELETE, &format!("/grants/{}", w.grant), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(approvals(&w.ben).await.is_empty());
    let (_, talk) = page(&w.ben, &format!("/contacts/{}", w.anna.id())).await;
    assert!(!talk.contains(&text::read_asks("Anna")) && talk.contains(text::NOTHING_WAITS), "{talk}");
    let (status, _) = api(&w.ben, Method::POST, &format!("/approvals/{seq}/allow"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_acknowledgement_cut_from_its_stream_arrives_later() {
    let w = world().await;
    w.anna.shared().skip_ack_on_stream.store(true, std::sync::atomic::Ordering::Relaxed);
    let t = target(&w, None);
    let Ok(Read::Done { receipt_id, .. }) =
        documents::read(w.anna.shared(), &t, &new_id(), "invoice-114.pdf", u64::MAX).await
    else {
        panic!("no file")
    };
    // Nothing came on the stream; the acknowledgement goes out as its own exchange.
    let confirmed = || {
        w.ben.shared().store.receipt(ReceiptDirection::Issued, &receipt_id).unwrap().is_some_and(|r| r.ack.is_some())
    };
    assert!(eventually(10, confirmed).await, "Ben got the acknowledgement");
    let delivered = || {
        w.anna
            .shared()
            .store
            .receipt(ReceiptDirection::Received, &receipt_id)
            .unwrap()
            .is_some_and(|r| r.acked_at.is_some())
    };
    assert!(eventually(5, delivered).await, "Anna knows it arrived");
    let issued = w.ben.shared().store.receipt(ReceiptDirection::Issued, &receipt_id).unwrap().unwrap();
    let received = w.anna.shared().store.receipt(ReceiptDirection::Received, &receipt_id).unwrap().unwrap();
    assert_eq!(issued.ack, received.ack, "the acknowledgement Anna signed");
}

#[tokio::test]
async fn an_exported_receipt_verifies_on_a_computer_with_only_the_file() {
    let w = world().await;
    let t = target(&w, None);
    let Ok(Read::Done { receipt_id, .. }) =
        documents::read(w.anna.shared(), &t, &new_id(), "invoice-114.pdf", u64::MAX).await
    else {
        panic!("no file")
    };
    let acked = || {
        w.ben.shared().store.receipt(ReceiptDirection::Issued, &receipt_id).unwrap().is_some_and(|r| r.ack.is_some())
    };
    assert!(eventually(5, acked).await);

    // The receipt page on both sides, and Export.
    let (status, ben_page) = page(&w.ben, &format!("/receipts/{receipt_id}")).await;
    assert_eq!(status, StatusCode::OK);
    for s in ["Signed by Ben&#39;s computer", "Confirmed by Anna&#39;s computer", "invoice-114.pdf", ">Export<"] {
        assert!(ben_page.contains(s), "{s}: {ben_page}");
    }
    let (_, anna_page) = page(&w.anna, &format!("/receipts/{}", &receipt_id[..12])).await;
    assert!(anna_page.contains("Signed by Ben&#39;s computer"), "{anna_page}");
    let (_, activity) = page(&w.ben, "/activity?show=files").await;
    // Each filter keeps its caption and its list in a block of their own, the caption first.
    for (id, caption) in [("f-show", "Show"), ("f-agent", "Agent"), ("f-contact", "Contact")] {
        let block = format!(r#"<div><label for="{id}">{caption}</label><select id="{id}""#);
        assert!(activity.contains(&block), "{activity}");
    }
    assert!(activity.contains(&format!(r#"href="/receipts/{receipt_id}""#)), "the row links to it: {activity}");

    let port = w.anna.http_port();
    let r = klopf::client::local_http_client()
        .get(format!("http://127.0.0.1:{port}/receipts/{receipt_id}/export"))
        .header(reqwest::header::HOST, format!("klopf.localhost:{port}"))
        .send()
        .await
        .unwrap();
    let disposition = r.headers()[reqwest::header::CONTENT_DISPOSITION].to_str().unwrap().to_owned();
    assert_eq!(disposition, format!("attachment; filename=\"klopf-receipt-{}.json\"", &receipt_id[..16]));
    let exported = r.text().await.unwrap();
    let (_, api_export) = api(&w.anna, Method::GET, &format!("/receipts/{receipt_id}"), None).await;
    assert_eq!(serde_json::from_str::<Value>(&exported).unwrap(), api_export);

    // `klopf receipt verify` on a "computer" with only the file: no data directory, no daemon,
    // an empty home.
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("receipt.json");
    std::fs::write(&file, &exported).unwrap();
    let verify = |file: &std::path::Path| {
        std::process::Command::new(env!("CARGO_BIN_EXE_klopf"))
            .args(["receipt", "verify"])
            .arg(file)
            .env_clear()
            .env("HOME", elsewhere.path())
            .output()
            .unwrap()
    };
    let out = verify(&file);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains(&w.ben.id().to_string()) && stdout.contains(&w.anna.id().to_string()), "{stdout}");
    assert!(stdout.contains("Compare these IDs with the ones you know."), "{stdout}");
    assert!(stdout.contains("receipts/invoice-114.pdf"), "{stdout}");
    assert!(std::fs::read_dir(elsewhere.path()).unwrap().count() == 1, "it wrote nothing");

    // One changed byte in the body: refused.
    let mut changed: Value = serde_json::from_str(&exported).unwrap();
    let body = changed["body"].as_str().unwrap().to_owned();
    let mut bytes = data_encoding::BASE64.decode(body.as_bytes()).unwrap();
    let at = bytes.windows(7).position(|w| w == b"invoice").unwrap();
    bytes[at] = b'I';
    changed["body"] = Value::from(data_encoding::BASE64.encode(&bytes));
    let bad = elsewhere.path().join("changed.json");
    std::fs::write(&bad, changed.to_string()).unwrap();
    let out = verify(&bad);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("does not match"), "{out:?}");
}

#[tokio::test]
async fn the_new_api_paths_need_the_token() {
    let w = world().await;
    let port = w.ben.http_port();
    for (method, path) in [
        (Method::GET, "/approvals"),
        (Method::POST, "/approvals/1/allow"),
        (Method::POST, "/approvals/1/decline"),
        (Method::GET, "/receipts"),
        (Method::GET, "/receipts/0123456789abcdef"),
    ] {
        let r = klopf::client::local_http_client()
            .request(method, format!("http://127.0.0.1:{port}/api{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    // A form without the token decides nothing.
    let (status, _) = post_form(&w.ben, "/approvals/1/allow", &[]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    drop(w.root);
}
