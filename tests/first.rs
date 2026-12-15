//! CHAT-SPEC, C9: after the first setup Klopf asks once what the person wants to do first.
//! Each choice leads to a page or card that exists and does nothing by itself; a folder
//! waits for the first link and goes on after it; "Not now" ends the question for good.

mod common;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{
        chat::{Intent, Said, Step},
        first::{self, First},
        grants::{self, CreateGrant, Until},
    },
    http::{html::esc, text},
};
use reqwest::{Method, StatusCode};

async fn at(d: &TestDaemon, path: &str) -> String {
    page(d, path).await.1
}

async fn choose(d: &TestDaemon, from: &str, goal: &str) -> String {
    let fields = [("token", d.shared().token()), ("from", from), ("goal", goal)];
    let (status, html) = post_form(d, "/first", &fields).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

fn asks(html: &str) -> bool {
    html.contains(text::FIRST_QUESTION)
}

#[tokio::test]
async fn the_first_setup_asks_once_and_not_now_ends_it() {
    let lookup = MemoryLookup::new();
    let d = start(&lookup).await;
    let token = d.shared().token().to_owned();
    // Before the setup there is no question, and its buttons do nothing.
    assert!(!asks(&at(&d, "/").await) && !asks(&at(&d, "/chat").await));
    choose(&d, "home", "share").await;
    assert!(first::now(d.shared()).unwrap().is_none());

    // Set up in the portal: the question stands under "That is all", with every way in.
    let inbox = d.shared().data_dir.join("Klopf").to_string_lossy().into_owned();
    d.shared().store.set_setting("inbox_dir", &inbox).unwrap();
    let fields = [("token", token.as_str()), ("next", "/"), ("name", "Anna"), ("device_label", "Office Mac")];
    let (_, html) = post_form(&d, "/setup", &fields).await;
    assert!(html.contains(text::SETUP_DONE) && asks(&html), "{html}");
    assert!(html.contains(r#"href="/link""#));
    for goal in ["share", "agent", "look", "not-now"] {
        assert!(html.contains(&format!(r#"name="goal" value="{goal}""#)), "{goal}: {html}");
    }
    // It waits over a reload, in "Ask Klopf" too, and over a restart. A new name asks nothing
    // anew later on.
    assert!(asks(&at(&d, "/").await) && asks(&at(&d, "/chat").await));
    let d = restart(d, &lookup).await;
    assert!(asks(&at(&d, "/").await));

    let (status, _) = post_form(&d, "/first", &[("token", "old"), ("from", "home"), ("goal", "not-now")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(asks(&at(&d, "/").await));
    let html = choose(&d, "home", "not-now").await;
    assert!(!asks(&html) && html.contains(&esc(text::FIRST_LEFT)), "{html}");
    let chat = at(&d, "/chat").await;
    assert!(!asks(&chat) && chat.contains(text::CHAT_QUESTION));
    // Neither an old page nor another name brings it back.
    choose(&d, "home", "share").await;
    choose(&d, "chat", "ask").await;
    let rename = Some(serde_json::json!({ "name": "Anna B.", "deviceLabel": "Office Mac" }));
    assert_eq!(api(&d, Method::PUT, "/settings", rename).await.0, StatusCode::OK);
    let d = restart(d, &lookup).await;
    assert!(first::now(d.shared()).unwrap().is_none());
    assert!(!asks(&at(&d, "/").await));
}

#[tokio::test]
async fn an_agent_and_looking_around_need_nobody_and_start_nothing() {
    let lookup = MemoryLookup::new();
    // As `klopf setup` does it: over the API.
    let d = start(&lookup).await;
    let inbox = d.shared().data_dir.join("Klopf").to_string_lossy().into_owned();
    let names = Some(serde_json::json!({ "name": "Anna", "deviceLabel": "Office Mac", "inboxDir": inbox }));
    assert_eq!(api(&d, Method::PUT, "/settings", names).await.0, StatusCode::OK);
    let programs = Programs::for_daemon(&d);
    programs.claude("", "");
    assert!(asks(&at(&d, "/chat").await));

    let html = choose(&d, "home", "agent").await;
    assert!(html.contains(text::CHAT_AGENT_TITLE) && html.contains(text::CHAT_AGENT_NEW), "{html}");
    let turn = d.shared().chat.turns().pop().unwrap();
    assert_eq!(turn.step, Step::Show(Intent::Agent, None));
    assert!(d.shared().store.agents().unwrap().is_empty(), "nothing is added by the choice");
    assert!(!asks(&at(&d, "/").await));

    let e = start(&lookup).await;
    set_up(&e, "Ben", "Bürorechner");
    let html = choose(&e, "chat", "look").await;
    let turn = e.shared().chat.turns().pop().unwrap();
    assert_eq!((turn.said, turn.step), (Said::Help, Step::Help));
    assert!(html.contains(text::CHAT_HELP_TITLE) && html.contains(text::FIRST_LOOK) && !asks(&html), "{html}");
    assert_eq!(programs.starts("claude"), 0);
}

#[tokio::test]
async fn a_folder_waits_for_the_first_link_and_goes_on_after_it() {
    let (anna, ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    let id = ben.id().to_string();

    // Nobody to share with: Klopf says what comes first, and one may change one's mind.
    let html = choose(&anna, "chat", "share").await;
    assert!(html.contains(text::FIRST_SHARE_LINK) && html.contains(r#"href="/link""#), "{html}");
    assert!(asks(&choose(&anna, "chat", "ask").await));
    let html = choose(&anna, "home", "share").await;
    assert!(html.contains(text::FIRST_SHARE_LINK) && at(&anna, "/chat").await.contains(text::FIRST_SHARE_LINK));

    // After the link, also over a restart: the folder for Ben, whose choice shares nothing yet.
    let anna = restart(anna, &lookup).await;
    link_by_invite(&anna, &ben).await;
    let way = format!(r#"href="/contacts/{id}/folders?mode=share""#);
    for path in ["/", "/chat"] {
        let html = at(&anna, path).await;
        assert!(html.contains(text::FIRST_SHARE_NOW) && html.contains(&way), "{path}: {html}");
    }
    assert_eq!(page(&anna, &format!("/contacts/{id}/folders?mode=share")).await.0, StatusCode::OK);
    assert!(anna.shared().store.grants(klopf::store::GrantDirection::Given, None).unwrap().is_empty());
    // Ben never chose: the link itself ended the question there.
    assert!(!asks(&at(&ben, "/").await));
    assert!(ben.shared().store.setting("first.goal").unwrap().is_none(), "for good, whatever becomes of the link");
    // Who is locked gets no folder.
    anna.shared().store.set_locked(&id, true).unwrap();
    assert!(first::now(anna.shared()).unwrap().is_none());
    anna.shared().store.set_locked(&id, false).unwrap();
    assert!(matches!(first::now(anna.shared()).unwrap(), Some(First::ShareWith(c)) if c.len() == 1));

    // Shared, whichever way: the goal is reached and the card is gone.
    let base = tempfile::Builder::new().prefix("first").tempdir().unwrap();
    let folder = base.path().canonicalize().unwrap().to_string_lossy().into_owned();
    let req = CreateGrant {
        agent: None,
        contact: id.clone(),
        to_agent: "*".into(),
        label: "berichte".into(),
        folder,
        exceptions: vec![],
        until: Until::Days(30),
        ask_in_return: false,
    };
    grants::create(anna.shared(), req).unwrap().unwrap();
    assert!(first::now(anna.shared()).unwrap().is_none());
    let chat = at(&anna, "/chat").await;
    assert!(!chat.contains(text::FIRST_SHARE_NOW) && chat.contains(text::CHAT_QUESTION));
}
