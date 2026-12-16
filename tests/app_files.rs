//! SPEC-APPS, milestone 4: an app reads folders two people agreed on, and gives a contact text
//! files. Anna has the Claude app as `claude-app`. It knows Ben, not Carl.

mod common;

use std::{path::Path, time::Duration};

use common::*;
use klopf::{
    daemon::{
        agents,
        grants::{self, CreateGrant, Until},
        linking,
    },
    http::text,
    store::{ALL, Exception, ExceptionMode, GrantDirection, GrantState},
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

struct World {
    anna: TestDaemon,
    ben: TestDaemon,
    port: u16,
    key: String,
    /// Ben's folder, shared as `receipts` with all of Anna's agents.
    folder: tempfile::TempDir,
    receipts: String,
}

async fn share(from: &TestDaemon, to: &TestDaemon, to_agent: &str, label: &str, folder: &Path) -> String {
    let req = CreateGrant {
        agent: Some("books".into()),
        contact: to.id().to_string(),
        to_agent: to_agent.into(),
        label: label.into(),
        folder: folder.canonicalize().unwrap().to_string_lossy().into_owned(),
        exceptions: vec![Exception { path: "private".into(), mode: ExceptionMode::Ask }],
        until: Until::Days(30),
        ask_in_return: false,
    };
    let id = grants::create(from.shared(), req).unwrap().unwrap().grant.id;
    assert!(eventually(10, || active(to, GrantDirection::Received).contains(&id)).await, "the share arrived");
    id
}

fn active(d: &TestDaemon, direction: GrantDirection) -> Vec<String> {
    let all = d.shared().store.grants(direction, None).unwrap();
    all.into_iter().filter(|g| g.state == GrantState::Active).map(|g| g.id).collect()
}

async fn world() -> World {
    let (anna, ben, _) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    link_by_invite(&anna, &ben).await;
    for (d, name) in [(&ben, "books"), (&anna, "tax")] {
        agents::add(d.shared(), name, "").unwrap().unwrap();
        agents::set_visibility(d.shared(), name, &[ALL.into()]).unwrap();
    }
    let port = open_for_apps(&anna).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
    let (status, app) = api(&anna, Method::POST, "/apps", Some(new)).await;
    assert_eq!(status, StatusCode::CREATED, "{app}");
    let key = app["key"].as_str().unwrap().to_owned();
    let folder = tempfile::Builder::new().prefix("receipts").tempdir().unwrap();
    for dir in ["2026/11", "private"] {
        std::fs::create_dir_all(folder.path().join(dir)).unwrap();
    }
    std::fs::write(folder.path().join("2026/11/november.csv"), "shop,sum\nbakery,12\n").unwrap();
    std::fs::write(folder.path().join("private/bank.txt"), "account").unwrap();
    let receipts = share(&ben, &anna, "*", "receipts", folder.path()).await;
    World { anna, ben, port, key, folder, receipts }
}

impl World {
    async fn tool(&self, tool: &str, args: Value) -> Result<Value, String> {
        app_tool(self.port, &self.key, tool, args).await
    }

    async fn tick(&self, folder: &str, on: bool) -> (StatusCode, Value) {
        let body = json!({ "folder": folder, "on": on });
        api(&self.anna, Method::PUT, "/apps/claude-app/folders", Some(body)).await
    }

    /// All parts of the answer of `klopf_read`.
    async fn read(&self, args: Value) -> Result<Vec<Value>, String> {
        let r = app_post(self.port, &self.key, "tools/call", json!({ "name": "klopf_read", "arguments": args })).await;
        let v: Value = r.json().await.unwrap();
        let content = v["result"]["content"].as_array().unwrap().clone();
        if v["result"]["isError"] == true { Err(content[0]["text"].as_str().unwrap().into()) } else { Ok(content) }
    }

    async fn read_receipt(&self, path: &str) -> Result<Vec<Value>, String> {
        self.read(json!({ "from": "ben/books", "share": "receipts", "path": path })).await
    }

    /// Anna's folder of the files the app gave Ben.
    fn given(&self) -> std::path::PathBuf {
        self.anna.shared().data_dir.join("apps/claude-app").join(self.ben.id().to_string())
    }

    fn names_given(&self) -> Vec<String> {
        let Ok(all) = std::fs::read_dir(self.given()) else { return vec![] };
        let mut names: Vec<String> = all.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    /// `books` of Ben fetches the file the last message points to. Returns its text.
    async fn ben_fetches_last(&self) -> String {
        let m = self.ben.shared().store.inbox("books", 0, 100).unwrap().pop().expect("a message");
        assert_eq!(m.ref_label.as_deref(), Some("from-claude-app"), "{m:?}");
        let body = json!({
            "agent": "books", "from": "anna/claude-app", "share": "from-claude-app", "path": m.ref_path,
        });
        let (status, f) = api(&self.ben, Method::POST, "/fetches", Some(body)).await;
        assert_eq!((status, f["state"].as_str()), (StatusCode::CREATED, Some("done")), "{f}");
        std::fs::read_to_string(f["path"].as_str().unwrap()).unwrap()
    }
}

fn meta(content: &[Value]) -> Value {
    serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
}

// ---------- reading ----------

#[tokio::test]
async fn it_reads_only_what_two_people_agreed_on() {
    let w = world().await;
    let other = tempfile::Builder::new().prefix("taxes").tempdir().unwrap();
    std::fs::write(other.path().join("secret.txt"), "for tax only").unwrap();
    share(&w.ben, &w.anna, "tax", "taxes", other.path()).await;

    // Nothing is ticked at first, and that looks like no folder at all.
    assert_eq!(w.tool("klopf_folders", json!({})).await.unwrap(), json!([]));
    let file = "2026/11/november.csv";
    let none = w.read(json!({ "from": "ben/books", "share": "nothing", "path": file })).await.unwrap_err();
    assert_eq!(none, text::APP_NO_FOLDER);
    assert_eq!(w.read_receipt(file).await.unwrap_err(), none);
    for from in ["ben", "ben/other", "carl/law", "", "/", "ben/books/x"] {
        let args = json!({ "from": from, "share": "receipts", "path": file });
        assert_eq!(w.read(args.clone()).await.unwrap_err(), none, "{from}");
        assert_eq!(w.tool("klopf_list", args).await.unwrap_err(), none, "{from}");
    }

    // The person sees the folder to tick, but not the one for another agent.
    let (_, apps) = api(&w.anna, Method::GET, "/apps", None).await;
    let folders = apps[0]["folders"].as_array().unwrap();
    assert_eq!(folders.len(), 1, "{apps}");
    assert_eq!((folders[0]["folder"].as_str(), folders[0]["on"].as_bool()), (Some("ben/books/receipts"), Some(false)));
    assert_eq!(w.tick("ben/books/taxes", true).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.tick("receipts", true).await.0, StatusCode::BAD_REQUEST);
    let (status, app) = w.tick("ben/books/receipts", true).await;
    assert_eq!((status, app["folders"][0]["on"].as_bool()), (StatusCode::OK, Some(true)), "{app}");

    let folders = w.tool("klopf_folders", json!({})).await.unwrap();
    assert_eq!(folders.as_array().unwrap().len(), 1, "{folders}");
    assert_eq!((&folders[0]["from"], &folders[0]["share"]), (&json!("ben/books"), &json!("receipts")));
    assert!(folders[0]["expires"].is_string());
    let list = json!({ "from": "ben/books", "share": "receipts", "path": "2026/11" });
    let page = w.tool("klopf_list", list.clone()).await.unwrap();
    assert_eq!(page["entries"][0]["name"], "november.csv", "{page}");

    let content = w.read_receipt(file).await.unwrap();
    let m = meta(&content);
    assert_eq!((m["state"].as_str(), m["untrusted"].as_bool()), (Some("done"), Some(true)), "{m}");
    assert_eq!((m["type"].as_str(), m["size"].as_u64(), m.get("next")), (Some("csv"), Some(19), None), "{m}");
    assert_eq!(content[1]["text"], "shop,sum\nbakery,12\n");
    assert!(!m.to_string().contains(w.anna.dir.path().to_str().unwrap()), "no path of the computer: {m}");
    // Ben has a receipt that names the app.
    let (_, receipts) = api(&w.ben, Method::GET, "/receipts", None).await;
    assert!(receipts.to_string().contains("claude-app"), "{receipts}");
    // Another agent's folder stays closed, also by a path out of the open one.
    let link = w.folder.path().join("link.txt");
    std::os::unix::fs::symlink(other.path().join("secret.txt"), link).unwrap();
    for path in ["../taxes/secret.txt", "/etc/hosts", "link.txt", "missing.txt", ""] {
        assert!(w.read_receipt(path).await.is_err(), "{path}");
    }
    let args = json!({ "from": "ben/books", "share": "taxes", "path": "secret.txt" });
    assert_eq!(w.read(args).await.unwrap_err(), none);

    // Unticked, it is gone again.
    assert_eq!(w.tick("ben/books/receipts", false).await.0, StatusCode::OK);
    assert_eq!(w.read_receipt(file).await.unwrap_err(), none);
    assert_eq!(w.tool("klopf_list", list).await.unwrap_err(), none);
}

/// A file the person attaches to a card: in pieces, whole or not at all, and held like any other.
#[tokio::test]
async fn an_attached_file_reaches_the_contact() {
    const PIECE: usize = 96 * 1024;
    let w = world().await;
    let scan: Vec<u8> = [b"%PDF-1.4\n".to_vec(), (0..250_000u32).map(|i| (i % 253) as u8).collect()].concat();
    let put = async |upload: Option<&Value>, name: &str, size: usize, offset: usize, bytes: &[u8]| {
        let data = data_encoding::BASE64.encode(bytes);
        let args = json!({ "upload": upload, "name": name, "size": size, "offset": offset, "data": data });
        w.tool("klopf_upload", args).await.map(|v| v["upload"].clone())
    };
    let upload = async |name: &str, bytes: &[u8]| {
        let id = put(None, name, bytes.len(), 0, &bytes[..bytes.len().min(PIECE)]).await?;
        // In any order.
        for (i, piece) in bytes.chunks(PIECE).enumerate().skip(1).collect::<Vec<_>>().into_iter().rev() {
            put(Some(&id), name, bytes.len(), i * PIECE, piece).await?;
        }
        Ok::<Value, String>(id)
    };
    let send = async |id: &Value| {
        let args = json!({ "to": "ben/books", "text": "The scan", "upload": id });
        w.tool("klopf_request_attached", args).await
    };
    let fetched = async || {
        let m = w.ben.shared().store.inbox("books", 0, 100).unwrap().pop().expect("a message");
        let body = json!({ "agent": "books", "from": "anna/claude-app", "share": m.ref_label, "path": m.ref_path });
        let (_, f) = api(&w.ben, Method::POST, "/fetches", Some(body)).await;
        assert_eq!(f["state"], "done", "{f}");
        std::fs::read(f["path"].as_str().unwrap()).unwrap()
    };

    let id = upload("scan.pdf", &scan).await.unwrap();
    assert!(w.names_given().is_empty(), "nothing is shared before it is sent");
    let sent = send(&id).await.unwrap();
    assert_eq!((sent["state"].as_str(), sent["file"].as_str()), (Some("done"), Some("scan.pdf")), "{sent}");
    assert!(fetched().await == scan, "Ben has the same bytes");
    assert_eq!(send(&id).await.unwrap_err(), text::CARD_FILE_LOST, "once only");

    // What is not whole or not right goes nowhere.
    let id = put(None, "scan.pdf", scan.len(), 0, &scan[..PIECE]).await.unwrap();
    for (offset, bytes) in [(5, &scan[..PIECE]), (PIECE, &scan[..9]), (usize::MAX - 1, &scan[..1]), (10 * PIECE, &[])] {
        assert_eq!(put(Some(&id), "x", 1, offset, bytes).await.unwrap_err(), text::CARD_FILE_LOST, "{offset}");
    }
    assert_eq!(send(&id).await.unwrap_err(), text::CARD_FILE_LOST);
    assert_eq!(put(Some(&json!("x")), "a.txt", 1, 0, b"x").await.unwrap_err(), text::CARD_FILE_LOST);
    assert_eq!(upload("run.sh", b"#!/bin/sh\n").await.unwrap_err(), text::CARD_FILE_BAD_TYPE);
    assert_eq!(put(None, "a.pdf", 10_485_761, 0, &scan[..PIECE]).await.unwrap_err(), text::CARD_FILE_TOO_LARGE);
    let id = upload("fake.pdf", b"no pdf at all").await.unwrap();
    assert_eq!(send(&id).await.unwrap_err(), text::CARD_FILE_BAD_CONTENT);
    assert_eq!(w.names_given(), ["scan.pdf"]);
    // Two at a time: the oldest gives way.
    let mut ids = vec![];
    for name in ["1.txt", "2.txt", "3.txt"] {
        ids.push(upload(name, b"text").await.unwrap());
    }
    assert_eq!(send(&ids[0]).await.unwrap_err(), text::CARD_FILE_LOST);
    assert_eq!(send(&ids[2]).await.unwrap()["file"], "3.txt");

    // Held: in no folder before the click, and the person sees what it is.
    api(&w.anna, Method::PATCH, "/apps/claude-app", Some(json!({ "askFirst": true }))).await;
    let sent = send(&upload("second.pdf", &scan).await.unwrap()).await.unwrap();
    assert_eq!((sent["state"].as_str(), sent["file"].as_str()), (Some("held"), Some("second.pdf")), "{sent}");
    assert!(!w.names_given().contains(&"second.pdf".to_owned()));
    let (_, held) = api(&w.anna, Method::GET, "/held", None).await;
    assert_eq!(held[0]["file"], json!({ "name": "second.pdf", "size": scan.len() }), "{held}");
    let (_, html) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(html.contains("With the file second.pdf, 244 KB. Klopf does not show what is in it."), "{html}");
    let path = format!("/messages/{}/send", held[0]["seq"]);
    assert!(api(&w.anna, Method::POST, &path, None).await.0.is_success());
    let store = &w.ben.shared().store;
    let there =
        || store.inbox("books", 0, 100).unwrap().pop().and_then(|m| m.ref_path).as_deref() == Some("second.pdf");
    assert!(eventually(10, there).await);
    assert!(fetched().await == scan, "the same bytes after the wait");
}

/// The card gets a file in pieces, and only one the app has read.
#[tokio::test]
async fn the_card_gets_the_whole_file() {
    let w = world().await;
    let all: Vec<u8> = [b"%PDF-1.4\n".to_vec(), (0..250_000u32).map(|i| (i % 253) as u8).collect()].concat();
    std::fs::write(w.folder.path().join("scan.pdf"), &all).unwrap();
    w.tick("ben/books/receipts", true).await;
    let m = meta(&w.read_receipt("scan.pdf").await.unwrap());
    let note = m["note"].as_str().unwrap();
    assert!(note.contains("Do not look for it on their computer") && !note.contains("folder"), "{note}");
    let part = async |change: Value| {
        let mut args = json!({
            "from": "ben/books", "share": "receipts", "path": "scan.pdf", "fetch": m["fetch"], "offset": 0,
        });
        args.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        w.tool("klopf_file_part", args).await
    };
    let (mut data, mut offset) = (String::new(), 0);
    while offset < all.len() as u64 {
        let v = part(json!({ "offset": offset })).await.unwrap();
        assert_eq!(
            (v["size"].as_u64(), v["offset"].as_u64()),
            (Some(all.len() as u64), Some(offset)),
            "{}",
            v["bytes"]
        );
        assert!(v["data"].as_str().unwrap().len() <= 140_000);
        data.push_str(v["data"].as_str().unwrap());
        offset += v["bytes"].as_u64().unwrap();
    }
    assert!(data_encoding::BASE64.decode(data.as_bytes()).unwrap() == all, "put together it is the file");
    assert_eq!(part(json!({ "offset": 99_999_999 })).await.unwrap()["bytes"], 0);
    // From a message the card has no fetch yet: the first piece brings the file.
    let first = part(json!({ "fetch": null })).await.unwrap();
    assert_eq!((first["state"].as_str(), first["bytes"].as_u64()), (Some("done"), Some(98_304)), "{}", first["fetch"]);
    assert_ne!(first["fetch"], m["fetch"]);
    assert!(part(json!({ "fetch": null, "path": "missing.pdf" })).await.is_err());

    for bad in [json!({ "path": "private/bank.txt" }), json!({ "fetch": "x" }), json!({ "share": "other" })] {
        assert!(part(bad.clone()).await.is_err(), "{bad}");
    }
    w.tick("ben/books/receipts", false).await;
    assert_eq!(part(json!({})).await.unwrap_err(), text::APP_NO_FOLDER);
}

#[tokio::test]
async fn a_tick_ends_with_the_share_and_with_the_contact() {
    let w = world().await;
    let ticked = async || w.tool("klopf_folders", json!({})).await.unwrap().as_array().unwrap().len();
    w.tick("ben/books/receipts", true).await;
    assert_eq!(ticked().await, 1);
    // Ben ends the share and lets the same one live again: Anna has to tick it anew.
    grants::end(w.ben.shared(), &w.receipts).unwrap().unwrap();
    assert!(eventually(10, || active(&w.anna, GrantDirection::Received).is_empty()).await);
    assert_eq!(ticked().await, 0);
    assert_eq!(w.read_receipt("2026/11/november.csv").await.unwrap_err(), text::APP_NO_FOLDER);
    let again = grants::ChangeGrant { until: Some(Until::Days(7)), exceptions: None };
    grants::change(w.ben.shared(), &w.receipts, again).unwrap().unwrap();
    assert!(eventually(10, || active(&w.anna, GrantDirection::Received).len() == 1).await);
    assert_eq!(ticked().await, 0);

    // Who unticks Ben and ticks Ben again has no folder ticked.
    w.tick("ben/books/receipts", true).await;
    assert_eq!(ticked().await, 1);
    let ben = w.ben.id().to_string();
    agents::set_visible(w.anna.shared(), "claude-app", &ben, false).unwrap();
    assert_eq!(w.tick("ben/books/receipts", true).await.0, StatusCode::NOT_FOUND, "Ben is not ticked");
    agents::set_visible(w.anna.shared(), "claude-app", &ben, true).unwrap();
    assert_eq!(ticked().await, 0);
    // The same for the whole list of contacts at once; one that stays keeps its folders.
    w.tick("ben/books/receipts", true).await;
    let patch = async |contacts: Value| {
        let body = json!({ "contacts": contacts });
        assert_eq!(api(&w.anna, Method::PATCH, "/apps/claude-app", Some(body)).await.0, StatusCode::OK);
    };
    patch(json!(["Ben"])).await;
    assert_eq!(ticked().await, 1);
    patch(json!([])).await;
    patch(json!(["Ben"])).await;
    assert_eq!(ticked().await, 0);
}

#[tokio::test]
async fn texts_come_in_parts_and_small_images_as_images() {
    let w = world().await;
    w.tick("ben/books/receipts", true).await;
    // Letters of two bytes: the parts count characters.
    let long: String = (0..450_000).map(|i| if i % 2 == 0 { 'ä' } else { 'b' }).collect();
    std::fs::write(w.folder.path().join("long.txt"), &long).unwrap();
    let (mut whole, mut after, mut parts) = (String::new(), Value::Null, 0);
    loop {
        let args = json!({ "from": "ben/books", "share": "receipts", "path": "long.txt", "after": after });
        let content = w.read(args).await.unwrap();
        whole.push_str(content[1]["text"].as_str().unwrap());
        after = meta(&content)["next"].clone();
        parts += 1;
        // Ben changes the file: the rest still is the rest of the first one.
        std::fs::write(w.folder.path().join("long.txt"), "short now").unwrap();
        if after.is_null() {
            break;
        }
    }
    assert_eq!((parts, whole == long), (3, true));
    let fetch = w.anna.shared().store.fetches(None, 1).unwrap().remove(0);
    for after in ["nonsense", "x.1", &format!("{}.450000", fetch.id), &format!("{}.x", fetch.id)] {
        let args = json!({ "from": "ben/books", "share": "receipts", "path": "long.txt", "after": after });
        assert_eq!(w.read(args).await.unwrap_err(), text::APP_FILE_BAD_AFTER, "{after}");
    }
    // The place in one file is none in another.
    let args = json!({
        "from": "ben/books", "share": "receipts", "path": "2026/11/november.csv", "after": format!("{}.1", fetch.id),
    });
    assert_eq!(w.read(args).await.unwrap_err(), text::APP_FILE_BAD_AFTER);
    // What Anna writes into the file here is Anna's.
    std::fs::write(fetch.local_path.unwrap(), "Anna's notes").unwrap();
    let args = json!({
        "from": "ben/books", "share": "receipts", "path": "long.txt", "after": format!("{}.1", fetch.id),
    });
    assert_eq!(w.read(args).await.unwrap_err(), text::APP_FILE_CHANGED);

    let png = |size: usize| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.resize(size, 0);
        b
    };
    for (name, bytes) in [
        ("small.png", png(2_000)),
        ("photo.png", png(3_000_000)),
        ("large.png", png(3_200_000)),
        ("a.pdf", b"%PDF-1.4".to_vec()),
    ] {
        std::fs::write(w.folder.path().join(name), bytes).unwrap();
    }
    let small = w.read_receipt("small.png").await.unwrap();
    assert_eq!((small[1]["type"].as_str(), small[1]["mimeType"].as_str()), (Some("image"), Some("image/png")));
    assert_eq!(small[1]["data"], data_encoding::BASE64.encode(&png(2_000)));
    assert_eq!(w.read_receipt("photo.png").await.unwrap()[1]["type"], "image");
    for name in ["large.png", "a.pdf"] {
        let content = w.read_receipt(name).await.unwrap();
        assert_eq!((content.len(), meta(&content)["note"].as_str()), (1, Some(text::APP_FILE_OTHER)), "{name}");
    }
}

#[tokio::test]
async fn it_waits_for_the_other_persons_ok_and_goes_on_later() {
    let w = world().await;
    w.tick("ben/books/receipts", true).await;
    let content = w.read_receipt("private/bank.txt").await.unwrap();
    assert_eq!((content.len(), meta(&content)["state"].as_str()), (1, Some("needs_approval")), "{content:?}");
    let (_, waiting) = api(&w.ben, Method::GET, "/approvals", None).await;
    assert_eq!(waiting.as_array().unwrap().len(), 1, "{waiting}");
    let allow = format!("/approvals/{}/allow", waiting[0]["seq"]);
    assert_eq!(api(&w.ben, Method::POST, &allow, None).await.0, StatusCode::OK);
    // It arrives while nobody asks. The same call has it, and Ben is not asked again.
    let done = || w.anna.shared().store.fetches(None, 1).unwrap()[0].done_at.is_some();
    assert!(eventually(40, done).await, "the file arrived");
    let content = w.read_receipt("private/bank.txt").await.unwrap();
    assert_eq!(content[1]["text"], "account");
    assert_eq!(w.anna.shared().store.fetches(None, 10).unwrap().len(), 1);
    assert_eq!(api(&w.ben, Method::GET, "/approvals", None).await.1, json!([]));
}

#[tokio::test]
async fn a_message_points_to_a_file_it_may_read() {
    let w = world().await;
    let body = json!({
        "from": "books", "to": "anna/claude-app", "text": "November is there.",
        "ref": { "share": "receipts", "path": "2026/11/november.csv" },
    });
    let (status, sent) = api(&w.ben, Method::POST, "/messages", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let file = async || w.tool("klopf_inbox", json!({})).await.unwrap()["messages"][0]["file"].clone();
    assert!(eventually(10, || !w.anna.shared().store.inbox("claude-app", 0, 9).unwrap().is_empty()).await);
    let closed = file().await;
    assert_eq!((closed["note"].as_str(), closed.get("from")), (Some(text::APP_FILE_NOT_TICKED), None), "{closed}");
    assert_eq!(closed["notTicked"], true, "the card says how to open it");
    // Anna sees why it stays unread, and can end that.
    let (_, html) = page(&w.anna, "/activity").await;
    assert!(html.contains(&text::app_not_read_yet("claude-app", 1)) && html.contains(text::MARK_AS_READ), "{html}");
    let seq = w.anna.shared().store.inbox("claude-app", 0, 9).unwrap()[0].seq;
    let (_, html) = page(&w.anna, &format!("/activity/{seq}")).await;
    assert!(html.contains("claude-app has not marked it as read"), "{html}");
    assert!(html.contains(text::APP_LOOKS_WHEN_ASKED), "{html}");
    w.tick("ben/books/receipts", true).await;
    let open = file().await;
    assert_eq!(open["note"], text::APP_FILE_READ_NOTE);
    assert_eq!(w.read(open).await.unwrap()[1]["text"], "shop,sum\nbakery,12\n");
}

/// The page "Apps": the folders stand as ticks below their contact.
#[tokio::test]
async fn the_page_ticks_folders() {
    let w = world().await;
    let (_, html) = page(&w.anna, "/apps").await;
    assert!(html.contains("May read receipts, from books (until "), "{html}");
    assert!(html.contains("What it reads is at Anthropic."), "{html}");
    let ben = w.ben.id().to_string();
    let send = async |fields: &[(&str, &str)]| {
        let token = w.anna.shared().token();
        let all = [fields, &[("token", token)]].concat();
        post_form(&w.anna, "/apps/claude-app/folder", &all).await.1
    };
    let on = || w.anna.shared().store.app_folders("claude-app").unwrap()[0].1;
    let html = send(&[("contact", &ben), ("folder", &w.receipts), ("visible", "1")]).await;
    assert!(on() && html.contains(text::SAVED), "{html}");
    let html = send(&[("contact", &ben), ("folder", "g-other"), ("visible", "1")]).await;
    assert!(!html.contains(text::SAVED), "{html}");
    send(&[("contact", &ben), ("folder", &w.receipts)]).await;
    assert!(!on());
}

// ---------- giving ----------

fn with_file(name: &str, text: &str) -> Value {
    json!({ "to": "ben/books", "text": "Here it is.", "file": { "name": name, "text": text } })
}

#[tokio::test]
async fn it_gives_a_contact_a_text_file() {
    let w = world().await;
    for (i, text) in ["a,b\n1,2\n", "a,b\n3,4\n"].into_iter().enumerate() {
        let sent = w.tool("klopf_request", with_file("sums.csv", text)).await.unwrap();
        let name = ["sums.csv", "sums-2.csv"][i];
        assert_eq!((sent["state"].as_str(), sent["file"].as_str()), (Some("done"), Some(name)), "{sent}");
        assert_eq!(w.ben_fetches_last().await, text);
    }
    let given = w.anna.shared().store.grants(GrantDirection::Given, None).unwrap();
    assert_eq!(given.len(), 1, "one share for all its files");
    assert_eq!((given[0].own_agent.as_str(), given[0].peer_agent.as_str()), ("claude-app", "*"));
    let (_, apps) = api(&w.anna, Method::GET, "/apps", None).await;
    assert_eq!(given[0].expires_at.as_deref(), apps[0]["expiresAt"].as_str(), "it ends with the key");
    // Its end moves along, and no card asks to extend it.
    api(&w.anna, Method::PATCH, "/apps/claude-app", Some(json!({ "days": 1 }))).await;
    let given = w.anna.shared().store.grants(GrantDirection::Given, None).unwrap();
    let (_, apps) = api(&w.anna, Method::GET, "/apps", None).await;
    assert_eq!(given[0].expires_at.as_deref(), apps[0]["expiresAt"].as_str());
    assert!(grants::ending(w.anna.shared()).unwrap().is_empty());
    // The app does not see the folder.
    assert_eq!(w.tool("klopf_folders", json!({})).await.unwrap(), json!([]));
    let args = json!({ "from": "ben/books", "share": "from-claude-app", "path": "sums.csv" });
    assert_eq!(w.read(args).await.unwrap_err(), text::APP_NO_FOLDER);

    // What it may not give. Nothing is sent, and nothing stays behind.
    for (name, file, why) in [
        ("../sums.csv", "x", text::APP_FILE_BAD_NAME),
        ("a/b.csv", "x", text::APP_FILE_BAD_NAME),
        (".hidden.txt", "x", text::APP_FILE_BAD_NAME),
        ("run.sh", "x", text::APP_FILE_BAD_TYPE),
        ("page.html", "x", text::APP_FILE_BAD_TYPE),
        ("a.txt", "a\0b", text::APP_FILE_NO_TEXT),
        ("a.txt", &"x".repeat(100_001), text::APP_FILE_TOO_LARGE),
    ] {
        assert_eq!(w.tool("klopf_request", with_file(name, file)).await.unwrap_err(), why, "{name}");
    }
    let mut bad = with_file("a.txt", "x");
    bad["reply_to"] = "no id".into();
    assert!(w.tool("klopf_request", bad).await.is_err());
    let mut stranger = with_file("a.txt", "x");
    stranger["to"] = "carl/law".into();
    assert_eq!(w.tool("klopf_request", stranger).await.unwrap_err(), text::NO_SUCH_CONTACT);
    assert_eq!(w.names_given(), ["sums-2.csv", "sums.csv"]);
    assert_eq!(w.ben.shared().store.inbox("books", 0, 9).unwrap().len(), 2);
    // The largest one goes, however it is written in JSON.
    w.tool("klopf_request", with_file("big.txt", &"\u{1}".repeat(100_000))).await.unwrap();
    assert_eq!(w.ben_fetches_last().await.len(), 100_000);

    // "Disconnect" ends the share and deletes the folder. Ben keeps what Ben has.
    assert_eq!(api(&w.anna, Method::DELETE, "/apps/claude-app", None).await.0, StatusCode::NO_CONTENT);
    assert!(!w.anna.shared().data_dir.join("apps/claude-app").exists());
    assert!(active(&w.anna, GrantDirection::Given).is_empty());
    assert!(eventually(10, || active(&w.ben, GrantDirection::Received).is_empty()).await);
}

#[tokio::test]
async fn what_it_gave_goes_with_the_contact_and_with_its_agent() {
    let w = world().await;
    w.tool("klopf_request", with_file("a.txt", "x")).await.unwrap();
    assert_eq!(w.names_given(), ["a.txt"]);
    agents::delete(w.anna.shared(), "claude-app").unwrap();
    assert!(!w.given().exists());
    assert!(active(&w.anna, GrantDirection::Given).is_empty());

    let w = world().await;
    w.tool("klopf_request", with_file("a.txt", "x")).await.unwrap();
    linking::remove_contact(w.anna.shared(), &w.ben.id().to_string()).unwrap();
    assert!(!w.given().exists());
}

#[tokio::test]
async fn a_held_message_holds_its_file() {
    let w = world().await;
    let patch = json!({ "askFirst": true });
    assert_eq!(api(&w.anna, Method::PATCH, "/apps/claude-app", Some(patch)).await.0, StatusCode::OK);
    let held = async |name: &str| {
        let sent = w.tool("klopf_request", with_file(name, "line 1\nline 2\n")).await.unwrap();
        assert_eq!((sent["state"].as_str(), sent["file"].as_str()), (Some("held"), Some(name)), "{sent}");
        let (_, list) = api(&w.anna, Method::GET, "/held", None).await;
        let last = list.as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["file"], json!({ "name": name, "size": 14, "text": "line 1\nline 2\n" }), "the person sees it");
        (last["seq"].as_i64().unwrap(), sent["id"].as_str().unwrap().to_owned())
    };
    let decide =
        async |seq: i64, what: &str| api(&w.anna, Method::POST, &format!("/messages/{seq}/{what}"), None).await;

    // Until Send, the file is in no folder, and Ben has no share.
    let (seq, id) = held("plan.md").await;
    assert_eq!(w.names_given(), [""; 0]);
    assert!(active(&w.anna, GrantDirection::Given).is_empty());
    let (_, html) = page(&w.anna, &format!("/contacts/{}", w.ben.id())).await;
    assert!(html.contains("With this file, plan.md:") && html.contains("line 1\nline 2"), "{html}");
    assert_eq!(decide(seq, "send").await.0, StatusCode::OK);
    assert!(eventually(10, || !w.ben.shared().store.inbox("books", 0, 9).unwrap().is_empty()).await);
    assert_eq!(w.ben_fetches_last().await, "line 1\nline 2\n");
    assert_eq!(decide(seq, "send").await.0, StatusCode::NOT_FOUND, "only once");
    let status = w.tool("klopf_status", json!({ "id": id })).await.unwrap();
    assert_eq!(status["file"], "plan.md", "{status}");

    // After Discard it is nowhere.
    let (seq, _) = held("other.md").await;
    assert_eq!(decide(seq, "discard").await.0, StatusCode::OK);
    assert_eq!(w.names_given(), ["plan.md"]);
    assert!(w.anna.shared().store.held_file(seq).unwrap().is_none());

    // One that waits when the app is disconnected cannot go any more, and stays to be discarded.
    let (seq, _) = held("late.md").await;
    assert_eq!(api(&w.anna, Method::DELETE, "/apps/claude-app", None).await.0, StatusCode::NO_CONTENT);
    let (status, said) = decide(seq, "send").await;
    assert_eq!((status, said["error"].as_str()), (StatusCode::CONFLICT, Some(text::APP_FILE_NO_APP)), "{said}");
    assert_eq!(decide(seq, "discard").await.0, StatusCode::OK);
    assert!(!w.given().exists());
    assert_eq!(w.ben.shared().store.inbox("books", 0, 9).unwrap().len(), 1);
}

/// A path is text too: an app whose messages wait must not write to Ben by asking for a file.
#[tokio::test]
async fn asked_first_it_reads_only_names_the_contact_listed() {
    let w = world().await;
    w.tick("ben/books/receipts", true).await;
    api(&w.anna, Method::PATCH, "/apps/claude-app", Some(json!({ "askFirst": true }))).await;
    assert_eq!(w.read_receipt("the password is 1234.txt").await.unwrap_err(), text::NOT_LISTED);
    let (_, events) = api(&w.ben, Method::GET, "/events", None).await;
    assert!(!events.to_string().contains("password"), "{events}");
    assert_eq!(w.read_receipt("2026/11/november.csv").await.unwrap()[1]["text"], "shop,sum\nbakery,12\n");
}

#[tokio::test]
async fn the_command_line_ticks_folders() {
    let w = world().await;
    let cli = async |args: &[&str]| {
        let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_klopf"));
        c.arg("--data-dir").arg(w.anna.dir.path()).arg("--port").arg(w.anna.http_port().to_string());
        c.env_remove("KLOPF_DATA_DIR").env_remove("KLOPF_PORT");
        let out = tokio::time::timeout(Duration::from_secs(30), c.args(args).output()).await.unwrap().unwrap();
        let said = [out.stdout, out.stderr].map(|o| String::from_utf8(o).unwrap()).concat();
        (out.status.success(), said)
    };
    assert!(cli(&["app", "list"]).await.1.contains("may not read ben/books/receipts"));
    let (ok, said) = cli(&["app", "folder", "claude-app", "ben/books/receipts"]).await;
    assert!(ok && said.contains("What it reads is at Anthropic."), "{said}");
    assert!(cli(&["app", "list"]).await.1.contains("\n  may read ben/books/receipts"));
    let (ok, said) = cli(&["app", "folder", "claude-app", "ben/books/receipts", "--off"]).await;
    assert!(ok && said.contains("may no longer read"), "{said}");
    let (ok, said) = cli(&["app", "folder", "claude-app", "ben/books/nothing"]).await;
    assert!(!ok && said.contains("no such folder"), "{said}");
}
