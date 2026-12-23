//! CHAT-IMPROVE-SPEC, I6: eight flows of the portal in a real browser, where its script runs
//! and the keyboard, the focus and the scroll position count.
//!
//! Each flow plays in `browser/flows.mjs`, on fresh Klopfs of this test with made-up people,
//! linked in memory, with stand-ins for the AI programs. Where the flow needs another person
//! to do something, it asks this side for it. An error in the page's script fails the flow.
//!
//!     cargo test --test browser -- --ignored
//!
//! needs Chrome or Chromium (`KLOPF_CHROME` names another one) and Node 22 or newer, and
//! nothing to install. `KLOPF_PICTURES=<folder>` keeps a picture of the end of each flow.

mod common;

use std::{process::Stdio, time::Duration};

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{
        agents,
        grants::{self, CreateGrant, Until},
        linking::{self, LinkOutcome},
        work,
    },
    http::text,
    proto::{
        link::{address_text, parse_target},
        msg::now,
    },
    store::{ALL, ContactState, GrantDirection, GrantState, Progressed},
};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[derive(Clone, Copy)]
struct Look {
    name: &'static str,
    width: u32,
    height: u32,
    dark: bool,
    script: bool,
}

const fn look(name: &'static str, width: u32, height: u32, dark: bool) -> Look {
    Look { name, width, height, dark, script: true }
}

const LOOKS: [Look; 4] = [
    look("desktop-light", 1280, 800, false),
    look("desktop-dark", 1280, 800, true),
    look("narrow-light", 375, 812, false),
    look("narrow-dark", 375, 812, true),
];

/// Plays `flow` on the portal of `d`. `hand` does what the flow asks this side for.
async fn play(flow: &str, look: Look, d: &TestDaemon, more: Value, mut hand: impl AsyncFnMut(&str) -> Value) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/browser");
    let scene = json!({
        "flow": flow, "more": more,
        "look": { "name": look.name, "width": look.width, "height": look.height, "dark": look.dark, "script": look.script },
        "url": format!("http://klopf.localhost:{}", d.http_port()),
    });
    let mut node = tokio::process::Command::new("node")
        .arg(dir.join("flows.mjs"))
        .env("KLOPF_SCENE", scene.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("Node 22 or newer runs the browser");
    let (mut to, mut lines) = (node.stdin.take().unwrap(), BufReader::new(node.stdout.take().unwrap()).lines());
    let mut stderr = node.stderr.take().unwrap();
    let said = tokio::spawn(async move {
        let mut all = String::new();
        let _ = stderr.read_to_string(&mut all).await;
        all
    });
    let played = tokio::time::timeout(Duration::from_secs(120), async {
        while let Some(line) = lines.next_line().await.unwrap() {
            match line.strip_prefix("hand: ") {
                Some(what) => to.write_all(format!("{}\n", hand(what).await).as_bytes()).await.unwrap(),
                None => println!("{flow}, {}: {line}", look.name),
            }
        }
        node.wait().await.unwrap()
    });
    let done = played.await;
    assert!(done.is_ok_and(|s| s.success()), "{flow}, {}:\n{}", look.name, said.await.unwrap());
}

async fn nothing(what: &str) -> Value {
    panic!("the flow asks for {what}")
}

/// The person at the browser, set up and past the first question.
async fn person(lookup: &MemoryLookup, name: &str, device: &str) -> TestDaemon {
    let d = start(lookup).await;
    set_up(&d, name, device);
    klopf::daemon::first::end(d.shared()).unwrap();
    d
}

/// `from` knocks at the address of `at`.
async fn knock(from: &TestDaemon, at: &TestDaemon) {
    let r = linking::link(from.shared(), parse_target(&address_text(at.id())).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked);
    let id = from.id().to_string();
    let knocked = || at.shared().store.contact(&id).unwrap().is_some_and(|c| c.state == ContactState::PendingIn);
    assert!(eventually(10, knocked).await, "the knock did not arrive");
}

/// `from` shares a folder with `files` with `to`. Returns the share's ID, and the folder,
/// which is there as long as it is held.
async fn share(from: &TestDaemon, to: &TestDaemon, label: &str, files: &[String]) -> (String, tempfile::TempDir) {
    // Not in the folder Klopf keeps its own things in, which it shares with nobody.
    let folder = tempfile::Builder::new().prefix("browser").tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    for file in files {
        std::fs::write(root.join(file), "made up").unwrap();
    }
    let req = CreateGrant {
        agent: None,
        contact: to.id().to_string(),
        to_agent: "*".into(),
        label: label.into(),
        folder: root.to_string_lossy().into_owned(),
        exceptions: vec![],
        until: Until::Days(30),
        ask_in_return: false,
    };
    let id = grants::create(from.shared(), req).unwrap().unwrap().grant.id;
    let has = || {
        let got = to.shared().store.grants(GrantDirection::Received, None).unwrap();
        got.iter().any(|g| g.id == id && g.state == GrantState::Active)
    };
    assert!(eventually(15, has).await, "the share arrived");
    (id, folder)
}

/// 1. The first setup, the first question answered or skipped, and the page loaded again.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_1_first_setup() {
    for (look, goal) in LOOKS.into_iter().zip(["look", "not-now", "share", "not-now"]) {
        let d = start(&MemoryLookup::new()).await;
        // Never the real home folder.
        let inbox = d.shared().data_dir.join("Klopf").to_string_lossy().into_owned();
        d.shared().store.set_setting("inbox_dir", &inbox).unwrap();
        let words = json!({
            "goal": goal, "name": text::SETUP_Q_NAME, "device": text::SETUP_Q_DEVICE, "first": text::FIRST_QUESTION,
            "link": text::FIRST_SHARE_LINK,
        });
        play("setup", look, &d, words, nothing).await;
    }
}

/// 2. A question on the start page, its answer, and one more; also without the script, with
/// a full view and the way back.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_2_question_and_answer() {
    let bare = Look { name: "without-script", script: false, ..LOOKS[0] };
    for look in LOOKS.into_iter().chain([bare]) {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        link_by_invite(&anna, &ben).await;
        let _folder = share(&ben, &anna, "berichte", &["november.csv".into()]).await;
        play("question", look, &anna, json!({ "back": text::BACK_TO_ASK_KLOPF }), nothing).await;
    }
}

/// 3. A decision waits, a question is asked, and one more decision arrives meanwhile.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_3_decisions_stay_in_sight() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let anna = person(&lookup, "Anna", "Office Mac").await;
        let (ben, carla) = (person(&lookup, "Ben", "Laptop").await, person(&lookup, "Carla", "Studio Mac").await);
        let dmitri = person(&lookup, "Dmitri", "Werkstatt").await;
        knock(&carla, &anna).await;
        let words = json!({ "open": text::OPEN_THE_DOOR, "pin": text::CHECK_WITH_PIN, "notNow": text::NOT_NOW, "whose": text::pin_for("Carla") });
        play("decisions", look, &anna, words, async |who| {
            knock(if who == "Ben" { &ben } else { &dmitri }, &anna).await;
            Value::Null
        })
        .await;
    }
}

/// 4. A note to Ben is begun, Klopf is asked something, and back; and the other way round.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_4_a_note_and_a_private_question() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        link_by_invite(&anna, &ben).await;
        let _folder = share(&anna, &ben, "plans", &["house.pdf".into()]).await;
        for name in ["books", "diary"] {
            klopf::daemon::agents::add(ben.shared(), name, "").unwrap().unwrap();
            klopf::daemon::agents::set_visible(ben.shared(), name, &anna.id().to_string(), true).unwrap();
        }
        for (d, other) in [(&anna, &ben), (&ben, &anna)] {
            d.shared().store.set_verified(&other.id().to_string(), &now()).unwrap();
        }
        // Asking once makes Klopf fetch the list.
        for path in ["/chat", "/chat/clear"] {
            let fields = [("token", anna.shared().token()), ("q", "Welche Agenten hat Ben?")];
            post_form(&anna, path, &fields).await;
        }
        let sees = || klopf::daemon::agents::known_agents(anna.shared(), ben.id()).is_some_and(|a| a.len() == 2);
        assert!(eventually(15, sees).await);
        let more = json!({ "ben": ben.id().to_string() });
        let notes = || -> Vec<String> {
            let all = ["books", "diary", "person"].map(|a| ben.shared().store.inbox(a, 0, 50).unwrap()).concat();
            all.into_iter().map(|n| format!("{n:?}")).collect()
        };
        play("note", look, &anna, more, async |_| {
            tokio::time::sleep(Duration::from_millis(500)).await;
            json!(notes())
        })
        .await;
    }
}

/// 5. A tool for Anna is begun, Ben's files are looked at, and the tool goes on.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_5_a_tool_waits_while_one_looks_elsewhere() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let me = person(&lookup, "Robin", "Arbeitszimmer").await;
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        for d in [&anna, &ben] {
            link_by_invite(&me, d).await;
            me.shared().store.set_verified(&d.id().to_string(), &now()).unwrap();
            d.shared().store.set_verified(&me.id().to_string(), &now()).unwrap();
            let may = Some(json!({ "mayPropose": true }));
            assert!(api(d, Method::PATCH, &format!("/contacts/{}", me.id()), may).await.0.is_success());
        }
        let _folder = share(&ben, &me, "berichte", &["november.csv".into()]).await;
        let programs = Programs::for_daemon(&me);
        let thing = json!({ "things": [{
            "name": "docker_ps", "kind": "read", "label": "Show the Docker containers",
            "run": ["/bin/sh", "{program}"], "params": {}, "program": "#!/bin/sh\nexec docker ps\n",
            "note": "Assumes docker is installed.",
        }]});
        programs.claude(&thing.to_string(), "");
        let heard = || klopf::daemon::agents::known_agents(me.shared(), anna.id()).is_some();
        page(&me, &format!("/contacts/{}/work", anna.id())).await;
        let _ = eventually(15, heard).await;
        let more = json!({ "goOn": text::chat_go_on_with(Some("Anna")), "thing": "Show the Docker containers" });
        play("tool", look, &me, more, async |_| {
            json!({
                "anna": !work::draft(me.shared(), &anna.id().to_string()).unwrap().is_empty(),
                "ben": !work::draft(me.shared(), &ben.id().to_string()).unwrap().is_empty(),
                "starts": programs.starts("claude"),
            })
        })
        .await;
    }
}

/// 6. A program that leads takes its time: typing on, and "Stop".
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_6_a_slow_program() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        link_by_invite(&anna, &ben).await;
        let programs = Programs::for_daemon(&anna);
        programs.claude(r#"{"intent":"contacts","contact_hint":"","say":""}"#, "sleep 2");
        let words = json!({
            "lead": text::chat_lead_turn_on("Claude Code"), "reading": text::chat_reading("Claude Code"),
            "stop": text::CHAT_READING_STOP, "stopped": text::chat_stopped("Claude Code"),
        });
        play("slow", look, &anna, words, async |what| {
            match what {
                "quick" => programs.claude(r#"{"intent":"pending","contact_hint":"","say":""}"#, ""),
                _ => programs.claude(r#"{"intent":"tasks","contact_hint":"","say":""}"#, "sleep 30"),
            }
            json!(programs.starts("claude"))
        })
        .await;
    }
}

/// 7. A long card on a narrow screen, with the keyboard alone.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_7_by_keyboard() {
    for look in LOOKS.into_iter().filter(|l| l.width < 768) {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        let carla = person(&lookup, "Carla", "Studio Mac").await;
        link_by_invite(&anna, &ben).await;
        let files: Vec<String> =
            (1..=24).map(|n| format!("protokoll-der-sitzung-ohne-leerzeichen-im-namen-nummer-{n:02}.pdf")).collect();
        let _folder = share(&ben, &anna, "unterlagen-mit-langem-namen", &files).await;
        knock(&carla, &anna).await;
        let words = json!({ "open": text::OPEN_THE_DOOR, "opened": text::CHECK_WITH_PIN });
        play("keyboard", look, &anna, words, nothing).await;
    }
}

/// 8. An earlier card, after the share it was about has ended.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn flow_8_a_card_from_before() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        link_by_invite(&anna, &ben).await;
        let (id, _folder) = share(&ben, &anna, "berichte", &["november.csv".into()]).await;
        let words = json!({ "gone": text::CHAT_SHARE_GONE });
        play("ended", look, &anna, words, async |what| {
            if what == "end" {
                grants::end(ben.shared(), &id).unwrap().unwrap();
                let ended = || {
                    let got = anna.shared().store.grants(GrantDirection::Received, None).unwrap();
                    !got.iter().any(|g| g.id == id && g.state == GrantState::Active)
                };
                assert!(eventually(15, ended).await, "the end of the share arrived");
            }
            json!(anna.shared().store.fetches(None, 50).unwrap().len())
        })
        .await;
    }
}

/// SPEC-APPS: connecting the Claude app. Its key shows once and stays until one leaves the page.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn an_app_and_its_key() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        link_by_invite(&anna, &ben).await;
        let port = open_for_apps(&anna).await;
        let words = json!({
            "connect": text::APPS_ADD_BUTTON, "nobody": text::apps_summary("claude", &[]),
            "called": text::apps_called("claude", Some("just now")),
        });
        play("app", look, &anna, words, async |what| {
            let key = what.strip_prefix("call ").expect("a call");
            json!(app_tool(port, key, "klopf_contacts", json!({})).await.is_ok())
        })
        .await;
    }
}

/// An app that shows cards: `chat.html`, the pages of the cards with the rules the standard sets
/// for a card and what it names, and a way on to Klopf with the key.
async fn chat_app(port: u16, key: String) -> String {
    use axum::{Router, extract::Path, http::header, response::Html, routing};
    async fn ask(port: u16, key: &str, method: &str, params: Value) -> Value {
        app_post(port, key, method, params).await.json().await.unwrap()
    }
    let (k1, k2) = (key.clone(), key);
    let card = async move |Path(tool): Path<String>| {
        let tools = ask(port, &k1, "tools/list", json!({})).await;
        let tools = tools["result"]["tools"].as_array().unwrap().clone();
        let uri = tools.iter().find(|t| t["name"] == tool).unwrap()["_meta"]["ui"]["resourceUri"].clone();
        let page = ask(port, &k1, "resources/read", json!({ "uri": uri })).await;
        let page = &page["result"]["contents"][0];
        assert_eq!(page["mimeType"], "text/html;profile=mcp-app");
        let from = page["_meta"]["ui"]["csp"]["resourceDomains"][0].as_str().unwrap();
        let rules = format!(
            "default-src 'none'; script-src 'self' 'unsafe-inline' {from}; style-src 'self' 'unsafe-inline' {from}; \
             img-src 'self' data: {from}; font-src 'self' {from}; media-src 'self' data: {from}; connect-src 'none'"
        );
        ([(header::CONTENT_SECURITY_POLICY, rules)], Html(page["text"].as_str().unwrap().to_owned()))
    };
    let rpc = async move |body: String| {
        let v: Value = serde_json::from_str(&body).unwrap();
        ask(port, &k2, v["method"].as_str().unwrap(), v["params"].clone()).await.to_string()
    };
    let chat = async || Html(include_str!("browser/chat.html"));
    let app = Router::new()
        .route("/", routing::get(chat))
        .route("/favicon.ico", routing::get(async || ""))
        .route("/card/{tool}", routing::get(card))
        .route("/rpc", routing::post(rpc));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    at
}

/// SPEC-APPS, "Cards in the chat": what the person does on the cards in Claude.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn cards_in_the_chat() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        link_by_invite(&anna, &ben).await;
        agents::add(ben.shared(), "books", "").unwrap().unwrap();
        agents::set_visibility(ben.shared(), "books", &[ALL.into()]).unwrap();
        let port = open_for_apps(&anna).await;
        let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
        let (_, app) = api(&anna, Method::POST, "/apps", Some(new)).await;
        let key = app["key"].as_str().unwrap().to_owned();

        let folder = tempfile::Builder::new().prefix("receipts").tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        std::fs::write(root.join("november.csv"), "shop,sum\nbakery,12.40\n").unwrap();
        let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
        std::fs::write(root.join("photo.png"), data_encoding::BASE64.decode(dot.as_bytes()).unwrap()).unwrap();
        std::fs::create_dir(root.join("sums")).unwrap();
        std::fs::copy(root.join("photo.png"), root.join("sums/photo.png")).unwrap();
        // More than four pieces.
        let scan = [b"%PDF-1.4\n".to_vec(), (0..400_001u32).map(|i| (i % 251) as u8).collect()].concat();
        std::fs::write(root.join("scan.pdf"), &scan).unwrap();
        std::fs::write(root.join("notes.sh"), "#!/bin/sh\n").unwrap();
        let long: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        std::fs::write(root.join("long.txt"), long).unwrap();
        for n in 1..=12 {
            std::fs::write(root.join(format!("sums/table-{n:02}.csv")), format!("no\n{n}\n")).unwrap();
        }
        let req = CreateGrant {
            agent: Some("books".into()),
            contact: anna.id().to_string(),
            to_agent: "*".into(),
            label: "receipts".into(),
            folder: root.to_string_lossy().into_owned(),
            exceptions: vec![],
            until: Until::Days(30),
            ask_in_return: false,
        };
        grants::create(ben.shared(), req).unwrap().unwrap();
        let here = || !anna.shared().store.app_folders("claude-app").unwrap().is_empty();
        assert!(eventually(10, here).await, "the share arrived");

        let write = async |text: &str, reply_to: Option<String>| {
            let m = json!({ "from": "books", "to": "anna/claude-app", "text": text, "reply_to": reply_to });
            let (status, m) = api(&ben, Method::POST, "/messages", Some(m)).await;
            assert!(status.is_success(), "{m}");
            json!(true)
        };
        let last = || ben.shared().store.inbox("books", 0, 100).unwrap().pop();
        let chat = chat_app(port, key).await;
        play(
            "cards",
            look,
            &anna,
            json!({
                "chat": chat, "scan": scan.len(), "attach": [root.join("scan.pdf"), root.join("notes.sh")],
                "photo": root.join("photo.png"),
            }),
            async |what| match what {
                "answer" => write("Yes. <img src=x onerror=alert(1)>", last().map(|m| m.id)).await,
                "file for her" => {
                    let m = json!({
                        "from": "books", "to": "anna/claude-app", "text": "Here it is",
                        "ref": { "share": "receipts", "path": "sums/photo.png" },
                    });
                    let (status, m) = api(&ben, Method::POST, "/messages", Some(m)).await;
                    json!(status.is_success() || panic!("{m}"))
                }
                "read" => {
                    let store = &anna.shared().store;
                    let last = store.inbox("claude-app", 0, 100).unwrap().pop().and_then(|m| m.inbox_pos);
                    json!(store.advance_inbox_cursor("claude-app", last.unwrap()).unwrap())
                }
                "news" => write("The sums are ready.", None).await,
                "new id" => json!(anna.shared().store.inbox("claude-app", 0, 100).unwrap().pop().unwrap().id),
                "my id" => json!(last().unwrap().id),
                "works" | "stops" => {
                    let state = if what == "works" { Progressed::Working } else { Progressed::Stopped };
                    let until = klopf::daemon::linking::after(Duration::from_secs(60));
                    let (store, ben) = (&anna.shared().store, ben.id().to_string());
                    json!(store.set_progress(&ben, &last().unwrap().id, state, Some(&until)).unwrap())
                }
                "file" => json!(last().unwrap().ref_path),
                "unread" => json!(anna.shared().store.unread().unwrap()),
                "last" => json!({ "replyTo": last().unwrap().reply_to.is_some() }),
                what => panic!("the flow asks for {what}"),
            },
        )
        .await;
    }
}

/// SPEC-APPS, "Tools of a contact": the person runs Ben's tools on the card.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn tools_in_the_chat() {
    for look in LOOKS {
        let lookup = MemoryLookup::new();
        let (anna, ben) = (person(&lookup, "Anna", "Office Mac").await, person(&lookup, "Ben", "Laptop").await);
        link_by_invite(&anna, &ben).await;
        let task = allow_tools(&anna, &ben).await;
        let port = open_for_apps(&anna).await;
        let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
        let key = api(&anna, Method::POST, "/apps", Some(new)).await.1["key"].as_str().unwrap().to_owned();
        let chat = chat_app(port, key).await;
        play("cards", look, &anna, json!({ "chat": chat, "task": format!("ben/{task}") }), async |how| {
            decide(&ben, how, json!({})).await;
            json!(true)
        })
        .await;
    }
}

/// CHAT-IMPROVE-SPEC, I3: how long the page takes, over 30 runs each, as the person sees it.
#[tokio::test]
#[ignore = "needs Chrome and Node"]
async fn how_fast_the_page_answers() {
    let lookup = MemoryLookup::new();
    let anna = person(&lookup, "Anna", "Office Mac").await;
    for (name, device) in [("Ben", "Laptop"), ("Carla", "Studio Mac"), ("Dmitri", "Werkstatt")] {
        link_by_invite(&anna, &person(&lookup, name, device).await).await;
    }
    play("times", LOOKS[0], &anna, json!({ "runs": 30 }), nothing).await;
}
