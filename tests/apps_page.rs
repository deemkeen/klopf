//! SPEC-APPS, milestone 2: the page "Apps" under Advanced, as a browser without the script
//! sees it. Anna opens the way in, connects the Claude app and disconnects it again.

mod common;

use common::*;
use klopf::http::text;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

async fn anna_and_ben() -> (TestDaemon, TestDaemon, iroh::address_lookup::memory::MemoryLookup) {
    let (anna, ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben <b>", "Office Mac");
    link_by_invite(&anna, &ben).await;
    (anna, ben, lookup)
}

/// Sends a form of the page with its token.
async fn send(d: &TestDaemon, path: &str, fields: &[(&str, &str)]) -> String {
    let token = api_token(d);
    let fields: Vec<(&str, &str)> = [("token", token.as_str())].into_iter().chain(fields.iter().copied()).collect();
    let (status, html) = post_form(d, path, &fields).await;
    assert_eq!(status, StatusCode::OK, "{path}");
    html
}

async fn get(d: &TestDaemon, path: &str) -> String {
    let (status, html) = page(d, path).await;
    assert_eq!(status, StatusCode::OK, "{path}");
    html
}

/// The key to copy, if the page has one.
fn key_in(html: &str) -> Option<String> {
    let key = html.split(r#"data-copy="klopf_app_"#).nth(1)?.split('"').next()?;
    assert_eq!(key.len(), 64);
    Some(format!("klopf_app_{key}"))
}

async fn reach(d: &TestDaemon) -> Value {
    api(d, Method::GET, "/apps/reach", None).await.1
}

#[tokio::test]
async fn the_way_in_has_a_guide_for_each_way() {
    let (anna, _ben, _l) = anna_and_ben().await;
    let html = get(&anna, "/apps").await;
    assert!(html.contains(&format!(r#"<a href="/apps" aria-current="page">{}</a>"#, text::NAV_APPS)));
    assert!(html.contains(text::APPS_CLOSED) && html.contains(text::APPS_LEAD));
    assert!(!html.contains(r#"id="app-address""#), "the form comes with a way");
    assert!(!html.contains(r#"action="/apps/on""#), "nothing to turn on without an address");

    for (way, part) in [
        ("tailscale", "tailscale funnel --bg --https=443 http://127.0.0.1:7560"),
        ("netbird", "160.79.104.0/21"),
        ("own", "reverse_proxy 127.0.0.1:7560"),
    ] {
        let html = get(&anna, &format!("/apps?way={way}")).await;
        assert!(html.contains(part), "{way}");
        assert!(html.contains(&format!(r##"href="/apps?way={way}#ways" aria-current="true""##)), "{way} is marked");
        assert!(html.contains("Anthropic reads what Claude reads."), "{way}: who reads along");
        // Examples name addresses, but nothing leads or loads from outside.
        for outside in [r#"href="http"#, r#"src="http"#, r#"href="//"#, r#"src="//"#] {
            assert!(!html.contains(outside), "{way}: {outside}");
        }
    }
    let html = get(&anna, "/apps?way=<script>").await;
    assert!(!html.contains("<script>") && !html.contains(r#"id="app-address""#));
}

#[tokio::test]
async fn the_way_in_opens_and_closes() {
    let (anna, _ben, _l) = anna_and_ben().await;
    let listen = format!("127.0.0.1:{}", port::free());
    // What does not fit changes nothing, and what was typed stays.
    for (listen, address, why) in [
        (listen.as_str(), "http://klopf.example.org", text::APP_BAD_ADDRESS),
        ("0.0.0.0:7560", "https://klopf.example.org", text::APP_BAD_LISTEN),
    ] {
        let html = send(&anna, "/apps/reach", &[("way", "own"), ("listen", listen), ("address", address)]).await;
        assert!(html.contains(why) && html.contains(&format!(r#"value="{listen}""#)), "{why}");
        assert!(html.contains(&format!(r#"value="{address}""#)));
        assert_eq!(reach(&anna).await["on"], false);
    }
    let html =
        send(&anna, "/apps/reach", &[("way", "bogus"), ("listen", &listen), ("address", "https://a.example")]).await;
    assert!(html.contains(text::APP_BAD_WAY));

    let fields = [("way", "own"), ("listen", listen.as_str()), ("address", "https://klopf.example.org/mcp")];
    let html = send(&anna, "/apps/reach", &fields).await;
    assert!(
        html.contains(&text::apps_open(Some("klopf.example.org"))) && html.contains("https://klopf.example.org/mcp")
    );
    assert!(html.contains(&format!("reverse_proxy {listen}")), "the guide names what is set");
    let now = reach(&anna).await;
    assert_eq!((now["state"].as_str(), now["way"].as_str()), (Some("listening"), Some("own")));

    // Another way does not offer the address of this one.
    let other = get(&anna, "/apps?way=tailscale").await;
    assert!(other.contains(r#"name="address" value="""#) && other.contains(r#"name="listen" value="127.0.0.1:"#));

    let html = send(&anna, "/apps/on", &[]).await;
    assert!(html.contains(text::APPS_CLOSED));
    assert!(std::net::TcpStream::connect(&listen).is_err());
    let html = send(&anna, "/apps/on", &[("visible", "1")]).await;
    assert!(html.contains(&text::apps_open(Some("https://klopf.example.org"))) && html.contains(&listen));
    assert!(html.contains(text::APPS_CHECK_NOW));

    // Set on the command line, the address gives the way away.
    let (_, r) = api(&anna, Method::PUT, "/apps/reach", Some(json!({ "way": "netbird" }))).await;
    assert_eq!(r["way"], "netbird");
    let (status, _) = api(&anna, Method::PUT, "/apps/reach", Some(json!({ "way": "carrier pigeon" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_address_names_the_way() {
    let (anna, _ben, _l) = anna_and_ben().await;
    for (address, way) in [
        ("https://klopf.example.org", Value::Null),
        ("https://laptop.example.ts.net", json!("tailscale")),
        ("https://klopf.eu1.netbird.services", json!("netbird")),
    ] {
        let (_, r) = api(&anna, Method::PUT, "/apps/reach", Some(json!({ "address": address }))).await;
        assert_eq!(r["way"], way, "{address}");
    }
}

#[tokio::test]
async fn an_app_from_its_key_to_disconnect() {
    let (anna, ben, _l) = anna_and_ben().await;
    let port = open_for_apps(&anna).await;
    let tick = format!("contact-{}", ben.id());
    let ben_id = ben.id().to_string();

    assert!(get(&anna, "/apps").await.contains(r#"name="ask_first" value="1"> "#), "off at first");
    // A form that does not fit keeps what was chosen.
    let html =
        send(&anna, "/apps/add", &[("provider", "claude"), ("name", "Bad Name"), (&tick, "1"), ("days", "7")]).await;
    assert!(html.contains(r#"value="Bad Name""#) && html.contains(r#"value="7""#) && key_in(&html).is_none());
    assert!(html.contains(&format!(r#"name="{tick}" value="1" checked"#)));
    for (fields, why) in [
        (vec![("provider", "claude"), ("name", "phone"), ("days", "soon")], text::APP_BAD_DAYS),
        (vec![("provider", "chatgpt"), ("name", "phone"), ("days", "90")], text::APP_CHATGPT_LATER),
        (vec![("provider", "claude"), ("name", "phone"), ("days", "90"), ("contact-*", "1")], text::APP_NOT_EVERYONE),
    ] {
        assert!(send(&anna, "/apps/add", &fields).await.contains(why), "{why}");
        assert!(anna.shared().store.apps().unwrap().is_empty());
    }

    let fields =
        [("provider", "claude"), ("name", "claude-app"), (tick.as_str(), "1"), ("days", "90"), ("ask_first", "1")];
    let html = send(&anna, "/apps/add", &fields).await;
    let key = key_in(&html).expect("the key, once");
    assert!(html.contains(&format!(r#"data-copy="Bearer {key}""#)));
    assert!(html.contains("Waiting for the first call."));
    assert!(html.contains("Claude, for Ben &lt;b&gt;") && !html.contains("Ben <b>"));
    let html = get(&anna, "/apps").await;
    assert!(!html.contains(&key[..20]), "a reload shows no key");
    assert!(html.contains(r#"<div id="key-claude-app" data-keep></div>"#), "the script keeps the one it has");
    assert!(html.contains(r#"value="claude-app-2""#), "the next name is free");

    // The first call shows on a page that is open.
    klopf::daemon::agents::add(ben.shared(), "books", "").unwrap().unwrap();
    klopf::daemon::agents::set_visibility(ben.shared(), "books", &[klopf::store::ALL.into()]).unwrap();
    let rev = anna.shared().rev();
    let sent = app_tool(port, &key, "klopf_request", json!({ "to": format!("{ben_id}/books"), "text": "Hello" }))
        .await
        .unwrap();
    assert_eq!(sent["state"], "held");
    assert!(anna.shared().rev() > rev);
    assert!(get(&anna, "/apps").await.contains("Claude called just now."));

    // The switches.
    let html = send(&anna, "/apps/claude-app/ask-first", &[]).await;
    assert!(html.contains(text::SAVED) && !anna.shared().store.app("claude-app").unwrap().unwrap().ask_first);
    let html = send(&anna, "/apps/claude-app/contact", &[("contact", "*"), ("visible", "1")]).await;
    assert!(!html.contains(text::SAVED) && html.contains("Claude, for Ben"), "never everyone");
    let html = send(&anna, "/apps/claude-app/contact", &[("contact", &ben_id)]).await;
    assert!(html.contains("Claude, for nobody yet"));
    assert!(app_tool(port, &key, "klopf_contacts", json!({})).await.unwrap().as_array().unwrap().is_empty());
    let html = send(&anna, "/apps/claude-app/contact", &[("contact", &ben_id), ("visible", "1")]).await;
    assert!(html.contains("Claude, for Ben"));

    // The end date.
    assert!(send(&anna, "/apps/claude-app/end", &[("days", "0")]).await.contains(text::APP_BAD_DAYS));
    let html = send(&anna, "/apps/claude-app/end", &[("days", "90"), ("no_end", "1")]).await;
    assert!(html.contains("Its key has no end date."));
    anna.shared().store.set_app_end("claude-app", Some("2020-01-01T00:00:00Z")).unwrap();
    assert!(get(&anna, "/apps").await.contains("Make a new one, or move the end date."));

    // A new key is asked for first, and so is the end.
    let html = send(&anna, "/apps/claude-app/key", &[("step", "ask")]).await;
    assert!(html.contains(text::APPS_YES_NEW_KEY) && key_in(&html).is_none());
    let second = key_in(&send(&anna, "/apps/claude-app/key", &[("step", "do")]).await).unwrap();
    assert_eq!(app_post(port, &key, "tools/list", json!({})).await.status(), 401, "the old key ended");
    assert!(app_tool(port, &second, "klopf_contacts", json!({})).await.is_ok());
    let html = send(&anna, "/apps/claude-app/disconnect", &[("step", "ask")]).await;
    assert!(html.contains(text::APPS_YES_DISCONNECT) && anna.shared().store.is_app("claude-app").unwrap());
    let html = send(&anna, "/apps/claude-app/disconnect", &[("step", "do")]).await;
    assert!(html.contains("claude-app is disconnected"));
    assert_eq!(app_post(port, &second, "tools/list", json!({})).await.status(), 401);
    assert!(anna.shared().store.agent("claude-app").unwrap().unwrap().visible_to.is_empty());
}

#[tokio::test]
async fn agents_shows_an_app_with_the_way_to_its_card() {
    let (anna, _ben, _l) = anna_and_ben().await;
    klopf::daemon::agents::add(anna.shared(), "books", "").unwrap().unwrap();
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": [] });
    assert_eq!(api(&anna, Method::POST, "/apps", Some(new)).await.0, StatusCode::CREATED);
    let html = get(&anna, "/agents").await;
    let card = |name: &str| {
        let from = html.split(&format!(r#"id="agent-{name}""#)).nth(1).unwrap();
        from.split("<details class=\"card").next().unwrap().to_owned()
    };
    assert!(card("claude-app").contains(r##"href="/apps#app-claude-app""##));
    assert!(!card("claude-app").contains("/visibility") && !card("claude-app").contains(text::CONNECT_TITLE));
    assert!(card("books").contains("/visibility") && card("books").contains(text::CONNECT_TITLE));
    // What is no app has no card, and its forms here change nothing.
    let html = send(&anna, "/apps/books/key", &[("step", "do")]).await;
    assert!(key_in(&html).is_none() && !html.contains(r#"id="app-books""#));
}

#[tokio::test]
async fn every_form_needs_the_pages_token() {
    let (anna, _ben, _l) = anna_and_ben().await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben <b>"] });
    api(&anna, Method::POST, "/apps", Some(new)).await;
    for path in ["reach", "on", "add", "claude-app/key", "claude-app/disconnect", "claude-app/ask-first"] {
        for token in ["", "wrong"] {
            let fields = [("token", token), ("step", "do"), ("visible", "1"), ("way", "own")];
            let (status, _) = post_form(&anna, &format!("/apps/{path}"), &fields).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        }
    }
    assert!(!anna.shared().store.app("claude-app").unwrap().unwrap().ask_first);
}

/// "Ask Klopf" about apps: the two steps, the app with its contacts, and a switch for each.
/// Typed words show, and change nothing.
#[tokio::test]
async fn ask_klopf_leads_to_the_app_and_back() {
    let (anna, ben, _l) = anna_and_ben().await;
    let ask = async |words: &str| send(&anna, "/chat", &[("q", words)]).await;
    let ticked = async || {
        let (_, all) = api(&anna, Method::GET, "/apps", None).await;
        all[0]["contacts"].as_array().map(Vec::len)
    };

    // Nothing is set up: an address first, each way with its guide.
    let html = ask("Wie verbinde ich die Claude App?").await;
    assert!(html.contains(text::CHAT_APPS_FIRST) && html.contains(text::CHAT_APPS_THEN), "{html}");
    for way in ["tailscale", "netbird", "own"] {
        assert!(html.contains(&format!(r#"href="/apps?way={way}#ways""#)), "{way}");
    }
    assert!(!html.contains(r#"action="/apps/add""#), "the app comes after the address");

    // The address stands: the contacts are ticked here, and the page shows the key once.
    let listen = format!("127.0.0.1:{}", port::free());
    let fields = [("way", "own"), ("listen", listen.as_str()), ("address", "https://klopf.example.org")];
    let html = send(&anna, "/apps/reach", &fields).await;
    assert!(html.contains(text::APPS_STEP_ADD) && html.contains(text::APPS_STEP_ADDRESS));
    let html = send(&anna, "/chat", &[("do", "apps")]).await;
    assert!(html.contains(&text::chat_apps_address_there("https://klopf.example.org")), "{html}");
    assert!(html.contains(r#"action="/apps/add""#) && html.contains(r#"name="name" value="claude-app""#));
    let field = format!("contact-{}", ben.id());
    assert!(html.contains(&format!(r#"name="{field}" value="1">"#)), "nobody is ticked at first");
    let html = send(
        &anna,
        "/apps/add",
        &[("provider", "claude"), ("name", "claude-app"), ("days", "90"), (field.as_str(), "1")],
    )
    .await;
    let key = key_in(&html).expect("the page shows the key");
    assert_eq!(ticked().await, Some(1));

    // From now on the card lists it, without the key, with a switch for each contact.
    let html = ask("Which apps are connected?").await;
    assert!(html.contains(text::CHAT_APPS_TITLE) && html.contains(r#"href="/apps#app-claude-app""#), "{html}");
    assert!(html.contains("Ben &lt;b&gt;") && !html.contains("Ben <b>"));
    assert!(!html.contains(&key) && !html.contains("klopf_app_"));
    let id = ben.id().to_string();
    let html = send(&anna, "/chat", &[("app", "claude-app"), ("contact", &id)]).await;
    assert!(html.contains(text::SAVED) && html.contains("claude-app is not for Ben"), "{html}");
    assert_eq!(ticked().await, Some(0));
    // The same card beside Ben's conversation.
    let aside = format!("/contacts/{id}/klopf");
    let html = send(&anna, &aside, &[("q", "Darf die Claude App dir schreiben?")]).await;
    assert!(html.contains(text::CHAT_APPS_TITLE), "{html}");
    send(&anna, &aside, &[("app", "claude-app"), ("contact", &id), ("visible", "1")]).await;
    assert_eq!(ticked().await, Some(1));

    // A switch is for apps only, and for contacts only.
    assert_eq!(api(&anna, Method::POST, "/agents", Some(json!({ "name": "books" }))).await.0, StatusCode::CREATED);
    for (app, who) in [("books", id.as_str()), ("claude-app", "*"), ("nobody", id.as_str())] {
        send(&anna, "/chat", &[("app", app), ("contact", who), ("visible", "1")]).await;
    }
    assert!(anna.shared().store.agent("books").unwrap().unwrap().visible_to.is_empty());
    assert_eq!(ticked().await, Some(1));

    // Words disconnect nothing: they name the page.
    let html = ask("Trenne die Claude App").await;
    assert!(html.contains(text::CHAT_PAGE_APPS_HOLDS) && html.contains(r#"href="/apps""#), "{html}");
    assert_eq!(ticked().await, Some(1));

    // Among the person's agents it is an app, and gets no script there.
    let html = ask("Welche Agenten habe ich?").await;
    assert!(html.contains(text::CHAT_AGENT_IS_APP) && html.contains(r#"value="view:books""#), "{html}");
    assert!(!html.contains("view:claude-app"));

    // Turned off, the card says so.
    send(&anna, "/apps/on", &[]).await;
    assert!(ask("Apps").await.contains(text::APPS_WAY_CLOSED));
}

/// "Check the address" calls it once and says what answered; without one there is nothing to call.
#[tokio::test]
async fn the_address_is_checked_from_the_page() {
    let (anna, _ben, _l) = anna_and_ben().await;
    let html = send(&anna, "/apps/check", &[]).await;
    assert!(!html.contains(text::APPS_CHECK_NOW));
    let listen = format!("127.0.0.1:{}", port::free());
    // `.invalid` is never anybody's: no call leaves for a stranger.
    let fields = [("way", "own"), ("listen", listen.as_str()), ("address", "https://klopf.invalid")];
    assert!(send(&anna, "/apps/reach", &fields).await.contains(text::APPS_CHECK_NOW));
    let html = send(&anna, "/apps/check", &[]).await;
    assert!(html.contains("Nothing answers at this address."), "{html}");
}
