//! M10: fetching. Anna's agent tax lists a folder Ben shares and fetches files into Anna's
//! inbox folder, through the local API. The checks on arrival keep out a program renamed to
//! `.pdf`, a file over the quota and a file the scanner rejects; nothing is ever overwritten,
//! executable or written outside the contact's folder. A message can point to a shared file.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use klopf::store::{FetchState, GrantDirection};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    lookup: iroh::address_lookup::memory::MemoryLookup,
    _base: tempfile::TempDir,
    root: PathBuf,
}

/// A small file that `infer` reports as a PDF, with `seed` in it.
fn pdf(seed: &str) -> Vec<u8> {
    format!("%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\n% {seed}\ntrailer << /Root 1 0 R >>\n%%EOF\n").into_bytes()
}

/// A program for Linux.
fn elf() -> Vec<u8> {
    let mut v = b"\x7fELF\x02\x01\x01".to_vec();
    v.resize(4096, 0);
    v
}

async fn world() -> World {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    klopf::daemon::agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();
    klopf::daemon::agents::add(anna.shared(), "other", "Another agent").unwrap().unwrap();

    let base = tempfile::Builder::new().prefix("klopf-fetch").tempdir().unwrap();
    let root = base.path().canonicalize().unwrap().join("receipts");
    std::fs::create_dir_all(root.join("2026/11")).unwrap();
    std::fs::write(root.join("2026/11/invoice-114.pdf"), pdf("invoice 114")).unwrap();
    std::fs::write(root.join("notes.txt"), "Grüße\n").unwrap();
    std::fs::write(root.join("invoice.pdf"), elf()).unwrap();
    std::fs::write(root.join("main.rs"), b"fn main() {}\n").unwrap();

    let body = json!({
        "contact": anna.id().to_string(), "agent": "books", "toAgent": "tax", "label": "receipts",
        "path": root.to_string_lossy(), "expires": null,
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let arrived = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "the grant did not arrive");
    World { ben, anna, lookup, _base: base, root }
}

fn inbox(d: &TestDaemon) -> PathBuf {
    d.shared().data_dir.join("Klopf")
}

async fn fetch(d: &TestDaemon, agent: &str, path: &str) -> (StatusCode, Value) {
    let body = json!({ "agent": agent, "from": "ben/books", "share": "receipts", "path": path });
    api(d, Method::POST, "/fetches", Some(body)).await
}

/// Every regular file below `dir`, links not followed.
fn files_below(dir: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    let Ok(entries) = std::fs::read_dir(dir) else { return found };
    for e in entries.flatten() {
        let meta = e.path().symlink_metadata().unwrap();
        if meta.is_dir() {
            found.extend(files_below(&e.path()));
        } else {
            found.push(e.path());
        }
    }
    found
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn tax_lists_the_folder_and_fetches_a_pdf_byte_for_byte() {
    let w = world().await;

    let (status, shares) = api(&w.anna, Method::GET, "/shares?agent=tax", None).await;
    assert_eq!(status, StatusCode::OK, "{shares}");
    assert_eq!(
        shares["received"],
        json!([{ "from": "ben/books", "share": "receipts", "expires": null, "asksFirst": false }])
    );
    let (_, ben_shares) = api(&w.ben, Method::GET, "/shares?agent=books", None).await;
    assert_eq!(ben_shares["given"][0]["to"], "anna/tax");
    assert_eq!(ben_shares["given"][0]["folder"], w.root.to_string_lossy().as_ref());

    let list = json!({ "agent": "tax", "from": "ben/books", "share": "receipts", "path": "2026/11" });
    let (status, page) = api(&w.anna, Method::POST, "/list", Some(list)).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["entries"][0]["name"], "invoice-114.pdf");
    assert_eq!(page["next"], Value::Null);

    let (status, f) = fetch(&w.anna, "tax", "2026/11/invoice-114.pdf").await;
    assert_eq!(status, StatusCode::CREATED, "{f}");
    assert_eq!(f["state"], "done", "{f}");
    assert_eq!(f["from"], "ben/books");
    assert_eq!(f["share"], "receipts");
    assert_eq!(f["file"], "2026/11/invoice-114.pdf");
    assert_eq!(f["untrusted"], true);
    let local = PathBuf::from(f["path"].as_str().unwrap());
    let folder = format!("Ben-{}", &w.ben.id().to_string()[..8]);
    assert_eq!(local, inbox(&w.anna).join(&folder).join("books/receipts/2026/11/invoice-114.pdf"));
    assert_eq!(std::fs::read(&local).unwrap(), pdf("invoice 114"), "byte for byte");
    assert_eq!(f["size"], pdf("invoice 114").len());
    #[cfg(unix)]
    {
        assert_eq!(mode(&local), 0o600, "never executable");
        assert_eq!(mode(&inbox(&w.anna)), 0o700);
        assert_eq!(mode(local.parent().unwrap()), 0o700);
    }
    #[cfg(target_os = "macos")]
    {
        let mark = xattr_get(&local, "com.apple.quarantine").expect("marked as from outside");
        assert!(mark.starts_with("0081;") && mark.contains(";Klopf;"), "{mark}");
    }
    // The agent asks again by `id`.
    let (status, again) = api(&w.anna, Method::GET, &format!("/requests/{}", f["id"].as_str().unwrap()), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((again["kind"].as_str(), again["state"].as_str()), (Some("fetch"), Some("done")));
    // The receipt is stored and acknowledged on both sides.
    let ack = || {
        w.ben
            .shared()
            .store
            .issued_receipt_for(&w.anna.id().to_string(), f["id"].as_str().unwrap())
            .unwrap()
            .is_some_and(|r| r.ack.is_some())
    };
    assert!(eventually(5, ack).await, "Ben has the acknowledgement");

    // Text arrives too. Code is off by default.
    let (_, notes) = fetch(&w.anna, "tax", "notes.txt").await;
    assert_eq!(notes["state"], "done", "{notes}");
    let (_, code) = fetch(&w.anna, "tax", "main.rs").await;
    assert_eq!((code["state"].as_str(), code["error"].as_str()), (Some("rejected"), Some("type_blocked")));
    assert_eq!(code["reason"], "You do not accept this type of file from Ben.");
    // Switched on for Ben, code is kept as text.
    let anna_ben = w.ben.id().to_string();
    let types = json!({ "types": ["documents", "images", "code"] });
    let (status, _) = api(&w.anna, Method::PATCH, &format!("/contacts/{anna_ben}"), Some(types)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, code) = fetch(&w.anna, "tax", "main.rs").await;
    assert_eq!(code["state"], "done", "{code}");
    let (status, bad) =
        api(&w.anna, Method::PATCH, &format!("/contacts/{anna_ben}"), Some(json!({ "types": ["exe"] }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
}

#[cfg(target_os = "macos")]
fn xattr_get(p: &Path, name: &str) -> Option<String> {
    let out = std::process::Command::new("xattr").arg("-p").arg(name).arg(p).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[tokio::test]
async fn klopf_request_shows_a_fetch() {
    let w = world().await;
    let (status, f) = fetch(&w.anna, "tax", "2026/11/invoice-114.pdf").await;
    assert_eq!(status, StatusCode::CREATED, "{f}");
    let id = f["id"].as_str().unwrap();

    // tokio's Command: the daemon runs on this test's runtime and must keep answering.
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_klopf"))
        .arg("--data-dir")
        .arg(w.anna.dir.path())
        .arg("--port")
        .arg(w.anna.http_port().to_string())
        .env_remove("KLOPF_DATA_DIR")
        .env_remove("KLOPF_PORT")
        .args(["request", id])
        .output()
        .await
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.trim().lines().count(), 1, "one JSON line");
    assert_eq!(text.matches("\"kind\"").count(), 1, "kind once: {text}");
    let v: Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!((v["kind"].as_str(), v["state"].as_str()), (Some("fetch"), Some("done")));
    assert_eq!(v["from"], "ben/books");
    assert_eq!(v["file"], "2026/11/invoice-114.pdf");
    assert_eq!(std::fs::read(v["path"].as_str().unwrap()).unwrap(), pdf("invoice 114"));
}

/// Runs the real `klopf` against a test daemon. tokio's Command: the daemon runs on the
/// test's runtime and must keep answering.
async fn cli(d: &TestDaemon, args: &[&str]) -> std::process::Output {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_klopf"))
        .arg("--data-dir")
        .arg(d.dir.path())
        .arg("--port")
        .arg(d.http_port().to_string())
        .env_remove("KLOPF_DATA_DIR")
        .env_remove("KLOPF_PORT")
        .args(args)
        .output()
        .await
        .unwrap()
}

#[tokio::test]
async fn klopf_shares_agent_prints_what_klopf_shares_gives() {
    let w = world().await;
    let client = klopf::client::Client::new(w.anna.dir.path(), w.anna.http_port()).unwrap();
    for (d, agent) in [(&w.anna, "tax"), (&w.ben, "books"), (&w.anna, "other")] {
        let out = cli(d, &["shares", "--agent", agent]).await;
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.trim().lines().count(), 1, "one JSON line: {text}");
        let printed: Value = serde_json::from_str(text.trim()).unwrap();
        let (status, api_view) = api(d, Method::GET, &format!("/shares?agent={agent}"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(printed, api_view, "{agent}");
    }
    let tax = cli(&w.anna, &["shares", "--agent", "tax"]).await;
    let tax: Value = serde_json::from_slice(&tax.stdout).unwrap();
    assert_eq!(tax["received"][0]["from"], "ben/books");
    assert_eq!(tax["received"][0]["share"], "receipts");
    let mcp_view = serde_json::to_value(client.shares("tax").await.unwrap()).unwrap();
    assert_eq!(tax, mcp_view, "the same as klopf_shares");

    let both = cli(&w.anna, &["shares", "--agent", "tax", "--received"]).await;
    assert!(!both.status.success(), "--agent and --received together");
}

#[tokio::test]
async fn local_checks_send_nothing() {
    let w = world().await;
    // A grant for tax used by another agent.
    let (status, e) = fetch(&w.anna, "other", "2026/11/invoice-114.pdf").await;
    assert_eq!((status, e["code"].as_str()), (StatusCode::NOT_FOUND, Some("no_share")), "{e}");
    let body = json!({ "agent": "tax", "from": "ben/books", "share": "nothing", "path": "a.pdf" });
    let (status, e) = api(&w.anna, Method::POST, "/fetches", Some(body)).await;
    assert_eq!((status, e["code"].as_str()), (StatusCode::NOT_FOUND, Some("no_share")));
    for path in ["../outside/secret.txt", "/etc/passwd", "a\\b.pdf", ".env", "2026//11/x.pdf"] {
        let (status, e) = fetch(&w.anna, "tax", path).await;
        assert_eq!((status, e["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_path")), "{path}: {e}");
    }
    let list = json!({ "agent": "tax", "from": "ben/books", "share": "receipts", "path": "../x" });
    let (status, e) = api(&w.anna, Method::POST, "/list", Some(list)).await;
    assert_eq!((status, e["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_path")));
    assert!(w.anna.shared().store.fetches(None, 10).unwrap().is_empty(), "no fetch was stored");
    // Missing on Ben's side: the fixed sentence.
    let (_, missing) = fetch(&w.anna, "tax", "2026/11/nope.pdf").await;
    assert_eq!((missing["state"].as_str(), missing["error"].as_str()), (Some("rejected"), Some("not_found")));
    assert_eq!(missing["reason"], "There is no such file in the shared folder.");
}

#[tokio::test]
async fn a_program_renamed_to_pdf_is_refused_and_nothing_is_kept() {
    let w = world().await;
    let (_, f) = fetch(&w.anna, "tax", "invoice.pdf").await;
    assert_eq!((f["state"].as_str(), f["error"].as_str()), (Some("rejected"), Some("wrong_content")), "{f}");
    assert_eq!(f["path"], Value::Null);
    let kept: Vec<_> = files_below(&inbox(&w.anna));
    assert!(kept.is_empty(), "nothing is kept: {kept:?}");
    // The bytes did arrive and were confirmed: the receipt says so.
    let id = f["id"].as_str().unwrap();
    let receipt = w.anna.shared().store.fetch_by_id(id).unwrap().unwrap();
    assert_eq!(receipt.state, FetchState::Rejected);
}

#[tokio::test]
async fn a_full_quota_refuses_before_a_byte_is_read() {
    let w = world().await;
    let big = {
        let mut v = pdf("big");
        v.resize(1_500_000, b' ');
        v
    };
    std::fs::write(w.root.join("big.pdf"), &big).unwrap();
    let (status, _) = api(&w.anna, Method::PUT, "/settings", Some(json!({ "inboxQuotaMb": 1 }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, settings) = api(&w.anna, Method::GET, "/settings", None).await;
    assert_eq!((settings["inboxQuotaMb"].as_u64(), settings["scanner"].as_bool()), (Some(1), Some(false)));
    let (_, f) = fetch(&w.anna, "tax", "big.pdf").await;
    assert_eq!((f["state"].as_str(), f["error"].as_str()), (Some("rejected"), Some("quota")), "{f}");
    assert_eq!(f["reason"], "Your folder for files from Ben is full.");
    assert!(files_below(&inbox(&w.anna)).is_empty());
    // A small one still fits.
    let (_, small) = fetch(&w.anna, "tax", "2026/11/invoice-114.pdf").await;
    assert_eq!(small["state"], "done", "{small}");
    let (status, e) = api(&w.anna, Method::PUT, "/settings", Some(json!({ "inboxQuotaMb": 0 }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{e}");
    let (status, e) = api(&w.anna, Method::PUT, "/settings", Some(json!({ "inboxDir": "relative/dir" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{e}");
}

/// Fetches from one contact that run at the same time share its quota: each sees the room the
/// others have taken.
#[tokio::test]
async fn fetches_at_the_same_time_stay_within_the_quota() {
    let w = world().await;
    for n in 1..=3 {
        let mut v = pdf(&format!("part {n}"));
        v.resize(600_000, b' ');
        std::fs::write(w.root.join(format!("part-{n}.pdf")), &v).unwrap();
    }
    let (status, _) = api(&w.anna, Method::PUT, "/settings", Some(json!({ "inboxQuotaMb": 1 }))).await;
    assert_eq!(status, StatusCode::OK);
    let (a, b, c) = tokio::join!(
        fetch(&w.anna, "tax", "part-1.pdf"),
        fetch(&w.anna, "tax", "part-2.pdf"),
        fetch(&w.anna, "tax", "part-3.pdf"),
    );
    let states: Vec<(Option<&str>, Option<&str>)> =
        [&a.1, &b.1, &c.1].iter().map(|f| (f["state"].as_str(), f["error"].as_str())).collect();
    assert_eq!(states.iter().filter(|s| s.0 == Some("done")).count(), 1, "{states:?}");
    assert_eq!(states.iter().filter(|s| *s == &(Some("rejected"), Some("quota"))).count(), 2, "{states:?}");
    let used: u64 = files_below(&inbox(&w.anna))
        .iter()
        .filter(|p| !p.components().any(|c| c.as_os_str() == ".quarantine"))
        .map(|p| std::fs::metadata(p).unwrap().len())
        .sum();
    assert!(used <= 1024 * 1024, "{used} bytes in a folder of 1 MiB");
}

#[tokio::test]
async fn nothing_is_overwritten_and_nothing_lands_outside_the_contact_folder() {
    let w = world().await;
    let (_, first) = fetch(&w.anna, "tax", "2026/11/invoice-114.pdf").await;
    let first_path = PathBuf::from(first["path"].as_str().unwrap());
    // The same content again: the same file, nothing written.
    let (_, same) = fetch(&w.anna, "tax", "2026/11/invoice-114.pdf").await;
    assert_eq!(same["path"], first["path"]);
    // Other content under the same name: a second file beside it.
    std::fs::write(w.root.join("2026/11/invoice-114.pdf"), pdf("corrected")).unwrap();
    let (_, second) = fetch(&w.anna, "tax", "2026/11/invoice-114.pdf").await;
    assert_eq!(second["state"], "done", "{second}");
    let second_path = PathBuf::from(second["path"].as_str().unwrap());
    assert_eq!(second_path, first_path.with_file_name("invoice-114 (2).pdf"));
    assert_eq!(std::fs::read(&first_path).unwrap(), pdf("invoice 114"), "the first stays as it was");
    assert_eq!(std::fs::read(&second_path).unwrap(), pdf("corrected"));
    // A file the person put there with the next name is not touched either.
    std::fs::write(first_path.with_file_name("invoice-114 (3).pdf"), b"mine").unwrap();
    std::fs::write(w.root.join("2026/11/invoice-114.pdf"), pdf("third")).unwrap();
    let (_, third) = fetch(&w.anna, "tax", "2026/11/invoice-114.pdf").await;
    assert!(third["path"].as_str().unwrap().ends_with("invoice-114 (4).pdf"), "{third}");
    assert_eq!(std::fs::read(first_path.with_file_name("invoice-114 (3).pdf")).unwrap(), b"mine");

    let folder = inbox(&w.anna).join(format!("Ben-{}", &w.ben.id().to_string()[..8]));
    for f in files_below(&inbox(&w.anna)) {
        assert!(f.starts_with(&folder), "{} is outside the contact folder", f.display());
        #[cfg(unix)]
        assert_eq!(mode(&f) & 0o111, 0, "{} is executable", f.display());
    }
    assert!(files_below(&inbox(&w.anna).join(".quarantine")).is_empty(), "the quarantine is empty");
}

#[tokio::test]
async fn a_scanner_that_exits_with_1_leaves_no_file() {
    let w = world().await;
    let World { ben, anna, lookup, _base, root } = w;
    let dir = stop(anna).await;
    let config = dir.path().join("config.json");
    let scan = json!({ "scan_command": ["/bin/sh", "-c", "exit 1", "scan", "{file}"] });
    std::fs::write(&config, scan.to_string()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let anna = start_again(dir, &lookup).await;
    let (_, settings) = api(&anna, Method::GET, "/settings", None).await;
    assert_eq!(settings["scanner"], true);
    assert!(!settings.to_string().contains("exit 1"), "the command is never shown");

    let (_, f) = fetch(&anna, "tax", "2026/11/invoice-114.pdf").await;
    assert_eq!((f["state"].as_str(), f["error"].as_str()), (Some("rejected"), Some("scanner")), "{f}");
    assert_eq!(f["reason"], "Your scanner rejected the file. Nothing was kept.");
    assert!(files_below(&inbox(&anna)).is_empty(), "no file left behind");

    // A scanner that finds the file clean lets it through.
    let anna_dir = stop(anna).await;
    let scan = json!({ "scan_command": ["/bin/sh", "-c", "test -s \"$1\"", "scan", "{file}"] });
    std::fs::write(anna_dir.path().join("config.json"), scan.to_string()).unwrap();
    let anna = start_again(anna_dir, &lookup).await;
    let (_, f) = fetch(&anna, "tax", "2026/11/invoice-114.pdf").await;
    assert_eq!(f["state"], "done", "{f}");
    drop((ben, root));
}

#[tokio::test]
async fn a_message_with_ref_is_fetched_by_the_other_agent() {
    let w = world().await;
    // Anna's tax shares `results` with Ben's books and puts a report there.
    let base = tempfile::Builder::new().prefix("klopf-results").tempdir().unwrap();
    let results = base.path().canonicalize().unwrap().join("results-ben");
    std::fs::create_dir_all(&results).unwrap();
    std::fs::write(results.join("report-2026.pdf"), pdf("report")).unwrap();
    klopf::daemon::agents::set_visible(w.ben.shared(), "books", &w.anna.id().to_string(), true).unwrap();
    klopf::daemon::agents::set_visible(w.anna.shared(), "tax", &w.ben.id().to_string(), true).unwrap();
    let body = json!({
        "contact": w.ben.id().to_string(), "agent": "tax", "toAgent": "books", "label": "results",
        "path": results.to_string_lossy(), "expires": null,
    });
    let (status, created) = api(&w.anna, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let arrived = || !w.ben.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await);

    // A ref to a label tax does not share, or to a file that is not there, is refused.
    let msg = |share: &str, path: &str| json!({ "from": "tax", "to": "ben/books", "text": "Your report.", "ref": { "share": share, "path": path } });
    let (status, e) = api(&w.anna, Method::POST, "/messages", Some(msg("nothing", "report-2026.pdf"))).await;
    assert_eq!((status, e["code"].as_str()), (StatusCode::NOT_FOUND, Some("no_share")), "{e}");
    let (status, e) = api(&w.anna, Method::POST, "/messages", Some(msg("results", "missing.pdf"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{e}");
    let (status, e) = api(&w.anna, Method::POST, "/messages", Some(msg("results", "../x.pdf"))).await;
    assert_eq!((status, e["code"].as_str()), (StatusCode::BAD_REQUEST, Some("bad_path")), "{e}");
    // `results` is shared with books only: another agent of Ben could not fetch it.
    klopf::daemon::agents::add(w.ben.shared(), "legal", "Contracts").unwrap().unwrap();
    klopf::daemon::agents::set_visible(w.ben.shared(), "legal", &w.anna.id().to_string(), true).unwrap();
    let to_legal = json!({ "from": "tax", "to": "ben/legal", "text": "Your report.",
        "ref": { "share": "results", "path": "report-2026.pdf" } });
    let (status, e) = api(&w.anna, Method::POST, "/messages", Some(to_legal)).await;
    assert_eq!((status, e["code"].as_str()), (StatusCode::NOT_FOUND, Some("no_share")), "{e}");

    let (status, sent) = api(&w.anna, Method::POST, "/messages", Some(msg("results", "report-2026.pdf"))).await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let (_, items) = api(&w.ben, Method::GET, "/inbox?agent=books&wait=5", None).await;
    let item = &items[0];
    assert_eq!(item["ref"], json!({ "from": "anna/tax", "share": "results", "path": "report-2026.pdf" }), "{item}");

    // books fetches it with exactly those values.
    let r = &item["ref"];
    let body = json!({ "agent": "books", "from": r["from"], "share": r["share"], "path": r["path"] });
    let (_, f) = api(&w.ben, Method::POST, "/fetches", Some(body)).await;
    assert_eq!(f["state"], "done", "{f}");
    assert_eq!(std::fs::read(f["path"].as_str().unwrap()).unwrap(), pdf("report"));
}

#[tokio::test]
async fn the_new_api_paths_need_the_token() {
    let (a, _b, _l) = start_pair().await;
    let port = a.http_port();
    let http = klopf::client::local_http_client();
    for (method, path) in [
        (Method::GET, "/shares?agent=tax"),
        (Method::POST, "/list"),
        (Method::POST, "/fetches"),
        (Method::GET, "/requests/01ABC"),
        (Method::GET, "/events"),
    ] {
        let url = format!("http://127.0.0.1:{port}/api{path}");
        let r = http.request(method.clone(), &url).json(&json!({})).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn file_rows_and_the_files_section_show_what_happened_and_escape_names() {
    let w = world().await;
    let evil = r#"<script>alert("name")</script>"#;
    // Ben calls himself something hostile on his card; Anna's pages show it as text.
    klopf::daemon::settings::apply(
        w.ben.shared(),
        klopf::daemon::settings::SettingsUpdate { name: Some(evil.into()), ..Default::default() },
    )
    .unwrap()
    .unwrap();
    // A new link sends the new card.
    link_by_invite(&w.ben, &w.anna).await;
    let ben_id = w.ben.id().to_string();
    let has_name = || w.anna.shared().store.contact(&ben_id).unwrap().is_some_and(|c| c.name.as_deref() == Some(evil));
    assert!(eventually(5, has_name).await, "the card arrived");
    let from = klopf::daemon::messages::contact_handle(&w.anna.shared().store.contacts().unwrap(), &ben_id);

    let body =
        |path: &str| json!({ "agent": "tax", "from": format!("{from}/books"), "share": "receipts", "path": path });
    let (_, ok) = api(&w.anna, Method::POST, "/fetches", Some(body("2026/11/invoice-114.pdf"))).await;
    assert_eq!(ok["state"], "done", "{ok}");
    let (_, bad) = api(&w.anna, Method::POST, "/fetches", Some(body("invoice.pdf"))).await;
    assert_eq!(bad["error"], "wrong_content");
    let (_, off) = api(&w.anna, Method::POST, "/fetches", Some(body("main.rs"))).await;
    assert_eq!(off["error"], "type_blocked");
    let (_, missing) = api(&w.anna, Method::POST, "/fetches", Some(body("nope.pdf"))).await;
    assert_eq!(missing["error"], "not_found");
    let list = json!({ "agent": "tax", "from": format!("{from}/books"), "share": "receipts", "path": "2026/11" });
    for _ in 0..2 {
        api(&w.anna, Method::POST, "/list", Some(list.clone())).await;
    }

    // Anna's side: own fetches.
    let (_, files) = page(&w.anna, "/activity?show=files").await;
    assert!(
        files.contains(&format!("tax fetched invoice-114.pdf from {}/books, receipts", esc_html(&from))),
        "{files}"
    );
    assert!(files.contains(">Fetched<"));
    assert!(files.contains(">Not fetched<"));
    assert!(files.contains("There is no such file in the shared folder."));
    assert!(files.contains("The file is not what its name says"));
    assert!(files.contains(&esc_html(&format!("You do not accept this type of file from {evil}."))));
    let (_, messages_only) = page(&w.anna, "/activity?show=messages").await;
    assert!(!messages_only.contains("fetched invoice-114.pdf"));
    let (_, all) = page(&w.anna, "/activity").await;
    assert!(all.contains("fetched invoice-114.pdf"));
    let (_, steps) = page(&w.anna, "/activity?show=tasks").await;
    assert!(!steps.contains("fetched invoice-114.pdf"), "the steps of tasks hold no files");

    // Ben's side: the served read, confirmed, the lists with a counter, the refusal.
    let (_, served) = page(&w.ben, "/activity?show=files").await;
    assert!(served.contains("anna/tax read invoice-114.pdf from receipts"), "{served}");
    assert!(served.contains(">Confirmed<"));
    assert!(served.contains("anna/tax listed receipts/2026/11"));
    assert!(served.contains("2 times"));
    assert!(served.contains("anna/tax asked for something in receipts and got no."));

    // The sheet of the contact: where the files are, how much is used, and the switches.
    let (_, contact) = page(&w.anna, &format!("/contacts/{ben_id}/sheet")).await;
    let folder = inbox(&w.anna).join(format!("scriptalertnamescript-{}", &ben_id[..8]));
    assert!(contact.contains(&esc_html(&format!("Files from {evil}"))), "{contact}");
    assert!(contact.contains(&format!(r#"data-copy="{}""#, esc_html(&folder.to_string_lossy()))), "{contact}");
    assert!(contact.contains("1 MB of 500 MB used."), "{contact}");
    for label in ["Documents and text", "Images", "Code as plain text"] {
        assert!(contact.contains(label), "{label}");
    }
    for html in [&files, &all, &contact] {
        assert!(!html.contains(evil), "raw markup from another device in the page");
    }

    // The Code switch, without the script: a form post.
    let t = api_token(&w.anna);
    let (status, after) =
        post_form(&w.anna, &format!("/contacts/{ben_id}/types"), &[("token", &t), ("group", "code"), ("visible", "1")])
            .await;
    assert_eq!(status, StatusCode::OK);
    assert!(after.contains("Saved"));
    assert_eq!(w.anna.shared().store.contact_types(&ben_id).unwrap(), ["documents", "images", "code"]);
    post_form(&w.anna, &format!("/contacts/{ben_id}/types"), &[("token", &t), ("group", "images")]).await;
    assert_eq!(w.anna.shared().store.contact_types(&ben_id).unwrap(), ["documents", "code"]);
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}
