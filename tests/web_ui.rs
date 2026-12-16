//! M2: the web UI. Pages are fetched and forms posted the way a browser would, without the script.

mod common;

use common::*;
use klopf::{
    daemon::linking,
    http::text,
    proto::link::{address_text, device_in_link, parse_target},
    store::ContactState,
};
use reqwest::StatusCode;

fn token(d: &TestDaemon) -> String {
    std::fs::read_to_string(d.dir.path().join("api-token")).unwrap().trim().to_owned()
}

/// Text from another device must arrive escaped, never as markup.
fn assert_escaped(html: &str, raw: &str) {
    assert!(!html.contains(raw), "raw markup from another device in the page");
}

#[tokio::test]
async fn first_run_then_an_invite_in_three_clicks() {
    let (ben, _anna, _l) = start_pair().await;
    let t = token(&ben);

    // Fresh start: Klopf says hello and asks for the name, nothing else.
    let (status, html) = page(&ben, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(text::SETUP_HELLO) && html.contains(text::SETUP_Q_NAME));
    assert!(!html.contains(text::SETUP_Q_DEVICE), "one question at a time");
    assert!(!html.contains(r#"id="side""#), "nothing but Klopf's questions on first run");
    assert!(!html.contains(text::INVITE_CREATE));

    // The name: the second question, and nothing stored yet.
    let (status, html) = post_form(&ben, "/setup", &[("token", &t), ("step", "name"), ("name", "Ben")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(r#"<div class="bubble bubble--you">Ben</div>"#) && html.contains(text::SETUP_Q_DEVICE));
    assert!(!klopf::daemon::linking::is_set_up(ben.shared()).unwrap(), "nothing is stored before the last answer");

    // Click 1: the computer's name, and Klopf is set up.
    let (status, html) =
        post_form(&ben, "/setup", &[("token", &t), ("name", "Ben"), ("device_label", "Office Mac"), ("next", "/")])
            .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(text::SETUP_DONE) && html.contains(r#"<div class="bubble bubble--you">Office Mac</div>"#));
    assert!(html.contains("<bdi>Ben</bdi> · <bdi>Office Mac</bdi>"), "the head of the side list");
    assert!(!html.contains(r#"id="topbar""#), "no top bar");
    // The colors switch is in the head of the side list; the script shows it.
    assert!(html.contains(r#"<button type="button" id="theme" hidden data-mode="auto""#));
    assert!(html.contains(text::THEME_AUTO));
    let (_, computer) = page(&ben, "/advanced").await;
    assert!(computer.contains(text::INVITE_CREATE) && computer.contains(text::NO_CONTACTS_YET));

    // Click 2: Create invite, under Advanced.
    let (_, html) = post_form(&ben, "/invite", &[("token", &t)]).await;
    // Links name the default port: they open on the other person's computer.
    let prefix = format!("http://klopf.localhost:7557/i#{}.", device_in_link(ben.id()));
    let start = html.find(&format!(r#"data-copy="{prefix}"#)).expect("a Copy button with the invite link");
    assert!(html.contains(&format!(r#"data-copy="klopf:{}."#, device_in_link(ben.id()))));
    assert!(html.contains(text::INVITE_VALID));
    // Click 3 is Copy, in the browser. The copied link works:
    let link = html[start + 11..].split('"').next().unwrap();
    assert!(parse_target(link).is_some_and(|t| t.secret.is_some()));
    // The full ID is only in the Copy buttons and the fields for copying by hand without the
    // script, never shown as text.
    let outside: String =
        html.split(r#"<details class="by-hand">"#).map(|p| p.split_once("</details>").map_or(p, |(_, r)| r)).collect();
    let shown: String =
        outside.split("data-copy=").map(|part| part.split_once('>').map_or("", |(_, rest)| rest)).collect();
    assert!(!shown.contains(&ben.id().to_string()), "a full device ID is visible on the page");
    assert!(!shown.contains(&device_in_link(ben.id())), "a full device ID is visible on the page");
}

#[tokio::test]
async fn this_computer_says_who_used_the_invite() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    let t = token(&ben);

    let (_, html) = page(&ben, "/advanced").await;
    assert!(
        html.contains(r#"data-page="computer" data-url="/advanced" data-live data-rev=""#),
        "it reloads when something changes"
    );
    assert!(html.contains(r#"<div id="invite-lines" data-keep data-used=""></div>"#));

    // The answer to Create invite marks its lines, so a reload keeps them.
    let (_, html) = post_form(&ben, "/invite", &[("token", &t)]).await;
    let key = html.split(r#"data-invite=""#).nth(1).and_then(|r| r.split('"').next()).expect("marked lines").to_owned();
    let link =
        html.split(r#"data-copy=""#).find(|p| p.starts_with("klopf:")).unwrap().split('"').next().unwrap().to_owned();
    assert!(!html.contains(&text::linked_with("Anna")));

    // Anna uses it. The reload names it as used and says who is linked now.
    let r = linking::link(anna.shared(), parse_target(&link).unwrap()).await.unwrap();
    assert_eq!(r.outcome, linking::LinkOutcome::Linked);
    let (_, html) = page(&ben, "/advanced").await;
    assert!(html.contains(&format!(r#"data-used="{key}""#)));
    assert!(html.contains(&text::linked_with("Anna")));
    assert!(html.contains(&text::choose_what_they_see("Anna")));
    assert!(!html.contains(text::NO_CONTACTS_YET));
}

#[tokio::test]
async fn daemons_on_one_computer_offer_each_other_on_the_landing_page() {
    use klopf::daemon::running;
    let lookup = iroh::address_lookup::memory::MemoryLookup::new();
    let shared_dir = tempfile::tempdir().unwrap();
    let dir = Some(shared_dir.path().to_path_buf());
    let ben = start_in(&lookup, dir.clone()).await;
    let anna = start_in(&lookup, dir.clone()).await;
    set_up(&ben, "Ben", "Office Mac");
    let t = token(&anna);
    // Setting up through the form announces the new name.
    post_form(&anna, "/setup", &[("token", &t), ("name", "Anna"), ("device_label", "Laptop"), ("next", "/")]).await;

    // Each sees the other, never itself.
    let seen = running::others(anna.shared());
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].port, ben.http_port());
    assert_eq!(seen[0].device_id, ben.id().to_string());
    let seen = running::others(ben.shared());
    assert_eq!(seen.iter().map(|r| r.label()).collect::<Vec<_>>(), ["Anna · Laptop"]);

    // The landing page offers the other one, and knows its own ID.
    let (_, html) = page(&ben, "/i").await;
    assert!(html.contains(&format!(r#"data-port="{}">Open with Anna · Laptop</a>"#, anna.http_port())));
    assert!(html.contains(&format!(r#"data-own="{}""#, ben.id())));
    assert!(html.contains(text::LANDING_OWN_INVITE));
    assert!(html.contains(text::LANDING_NOT_YOU));

    // A stopped daemon leaves the list. A file whose port takes no connection is removed.
    let anna_port = anna.http_port();
    let _dir = stop(anna).await;
    assert!(running::others(ben.shared()).is_empty());
    assert!(!shared_dir.path().join(format!("{anna_port}.json")).exists());
    std::fs::write(shared_dir.path().join("1.json"), br#"{"port":1,"deviceId":"x","name":"","deviceLabel":""}"#)
        .unwrap();
    assert!(running::others(ben.shared()).is_empty());
    assert!(!shared_dir.path().join("1.json").exists(), "stale");
    let (_, html) = page(&ben, "/i").await;
    assert!(!html.contains("data-port="));
}

#[tokio::test]
async fn setup_rejects_an_empty_name() {
    let (ben, _anna, _l) = start_pair().await;
    let (_, html) =
        post_form(&ben, "/setup", &[("token", &token(&ben)), ("name", "  "), ("device_label", "Mac"), ("next", "/")])
            .await;
    assert!(html.contains("Enter a name."));
    assert!(html.contains(text::SETUP_Q_NAME) && !html.contains(text::SETUP_Q_DEVICE), "the name is asked again");
    let (_, html) = post_form(&ben, "/setup", &[("token", &token(&ben)), ("step", "name"), ("name", " ")]).await;
    assert!(html.contains("Enter a name.") && html.contains(text::SETUP_Q_NAME));
}

#[tokio::test]
async fn forms_without_the_token_are_refused() {
    let (ben, _anna, _l) = start_pair().await;
    for path in ["/setup", "/invite", "/link", "/settings/invite-only", "/contacts/x/block"] {
        let (status, _) = post_form(&ben, path, &[("name", "Mallory"), ("target", "x")]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} without token");
        let (status, _) = post_form(&ben, path, &[("token", "wrong"), ("name", "Mallory")]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} with a wrong token");
    }
    assert_eq!(ben.shared().store.setting("name").unwrap(), None, "nothing changed");
}

#[tokio::test]
async fn get_on_landing_pages_changes_nothing() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Mac");
    set_up(&anna, "Anna", "Laptop");
    let invite = linking::create_invite(ben.shared(), false).unwrap();
    let rev = anna.shared().rev();

    // The fragment never reaches the server; even if a client sent it, GET must not act.
    for path in ["/i", "/c", &format!("/i#{}", invite.url.split('#').nth(1).unwrap()), "/c?x=1"] {
        let (status, html) = page(&anna, path).await;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains(text::LANDING_CONFIRM));
        assert!(html.contains(text::LANDING_INCOMPLETE));
    }
    assert!(anna.shared().store.contacts().unwrap().is_empty());
    assert!(ben.shared().store.contacts().unwrap().is_empty());
    assert_eq!(anna.shared().rev(), rev);
}

#[tokio::test]
async fn landing_before_setup_asks_for_setup_first() {
    let (ben, _anna, _l) = start_pair().await;
    let (_, html) = page(&ben, "/i").await;
    assert!(html.contains(text::SETUP_NAME));
    assert!(html.contains(r#"name="next" value="/i""#));
    // After setup, the landing page follows.
    let (_, html) =
        post_form(&ben, "/setup", &[("token", &token(&ben)), ("name", "Ben"), ("device_label", "Mac"), ("next", "/i")])
            .await;
    assert!(html.contains(text::LANDING_CONFIRM));
}

#[tokio::test]
async fn paste_box_answers_with_the_four_sentences() {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Mac");
    set_up(&anna, "Anna", "Laptop");
    let t = token(&anna);

    let (_, html) = post_form(&anna, "/link", &[("token", &t), ("target", "hello")]).await;
    assert!(html.contains(text::NOT_A_LINK));

    let invite = linking::create_invite(ben.shared(), false).unwrap();
    let (_, html) = post_form(&anna, "/link", &[("token", &t), ("target", &invite.url)]).await;
    assert!(html.contains(&text::linked_with("Ben")));
    assert!(html.contains(&text::choose_what_they_see("Ben")));
    assert!(html.contains(&format!(r#"href="/contacts/{}""#, ben.id())));

    let eve = start(&lookup).await;
    set_up(&eve, "Eve", "Phone");
    let (_, html) = post_form(&eve, "/link", &[("token", &token(&eve)), ("target", &invite.text)]).await;
    assert!(html.contains(text::INVITE_REFUSED));

    let carl = start(&lookup).await;
    set_up(&carl, "Carl", "Desk");
    let (_, html) = post_form(&carl, "/link", &[("token", &token(&carl)), ("target", &address_text(ben.id()))]).await;
    assert!(html.contains(text::KNOCKED));
}

#[tokio::test]
async fn contacts_page_actions() {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Mac");
    set_up(&anna, "Anna", "Laptop");
    let eve = start(&lookup).await;
    set_up(&eve, "Eve", "Phone");
    let t = token(&ben);

    let (_, html) = page(&ben, "/contacts").await;
    assert!(html.contains(text::NOBODY_YET));

    linking::link(anna.shared(), parse_target(&address_text(ben.id())).unwrap()).await.unwrap();
    linking::link(eve.shared(), parse_target(&address_text(ben.id())).unwrap()).await.unwrap();
    let (_, html) = page(&ben, "/contacts").await;
    assert!(html.contains(text::KNOCKING_TITLE));
    assert!(html.contains("Anna") && html.contains("Eve"));
    assert!(html.contains("<title>(2) Klopf (Ben@Mac)</title>"));

    // Open Anna.
    let anna_id = anna.id().to_string();
    let (_, html) = post_form(&ben, &format!("/contacts/{anna_id}/open"), &[("token", &t)]).await;
    assert!(html.contains(&text::linked_with("Anna")));
    assert_eq!(state_of(&ben, &anna), Some(ContactState::Accepted));
    assert!(html.contains("Linked by address on"));
    assert!(html.contains("Sees 0 of your agents"));

    // Block Eve: asks once, then acts.
    let eve_id = eve.id().to_string();
    let (_, html) =
        post_form(&ben, &format!("/contacts/{eve_id}/block"), &[("token", &t), ("step", "ask"), ("page", "contacts")])
            .await;
    assert!(html.contains(&text::ask_block("Eve")));
    assert_eq!(state_of(&ben, &eve), Some(ContactState::PendingIn), "asking changes nothing");
    let (_, html) =
        post_form(&ben, &format!("/contacts/{eve_id}/block"), &[("token", &t), ("step", "do"), ("page", "contacts")])
            .await;
    assert!(html.contains(&text::blocked("Eve")));
    assert_eq!(state_of(&ben, &eve), Some(ContactState::Blocked));

    // Rename and remove Anna on her contact page.
    let (status, html) = page(&ben, &format!("/contacts/{anna_id}/advanced")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Linked by address on"));
    let (_, html) =
        post_form(&ben, &format!("/contacts/{anna_id}/rename"), &[("token", &t), ("nickname", "Annie")]).await;
    assert!(html.contains(text::SAVED));
    assert!(html.contains("<h1>Annie</h1>"));
    let (_, html) = post_form(&ben, &format!("/contacts/{anna_id}/remove"), &[("token", &t), ("step", "ask")]).await;
    assert!(html.contains(&text::ask_remove("Annie")));
    let (_, html) = post_form(&ben, &format!("/contacts/{anna_id}/remove"), &[("token", &t), ("step", "do")]).await;
    assert!(html.contains(&text::removed("Annie")));
    assert_eq!(state_of(&ben, &anna), None);
    assert!(html.contains(r#"data-url="/contacts""#));
}

#[tokio::test]
async fn waiting_knock_can_be_cancelled() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Mac");
    set_up(&anna, "Anna", "Laptop");
    ben.shared().store.set_flag("invite_only", true).unwrap();
    linking::link(anna.shared(), parse_target(&address_text(ben.id())).unwrap()).await.unwrap();

    let (_, html) = page(&anna, "/contacts").await;
    assert!(html.contains(text::WAITING_TITLE));
    assert!(html.contains(&format!("You knocked at {}", &ben.id().to_string()[..8])));
    let (_, html) = post_form(&anna, &format!("/contacts/{}/cancel", ben.id()), &[("token", &token(&anna))]).await;
    assert!(html.contains("You stopped knocking at"));
    assert_eq!(state_of(&anna, &ben), None);
}

#[tokio::test]
async fn text_from_another_device_is_escaped_on_every_page() {
    let (ben, mallory, _l) = start_pair().await;
    set_up(&ben, "Ben", "Mac");
    let evil_name = r#"<script>alert("name")</script>"#;
    let evil_label = r#""><img src=x onerror=alert(1)>"#;
    set_up(&mallory, evil_name, evil_label);

    linking::link(mallory.shared(), parse_target(&address_text(ben.id())).unwrap()).await.unwrap();
    let mid = mallory.id().to_string();
    let t = token(&ben);

    let mut pages = vec![];
    pages.push(page(&ben, "/contacts").await.1);
    pages.push(page(&ben, &format!("/contacts/{mid}/sheet")).await.1);
    pages.push(page(&ben, &format!("/contacts/{mid}/advanced")).await.1);
    pages.push(
        post_form(&ben, &format!("/contacts/{mid}/block"), &[("token", &t), ("step", "ask"), ("page", "contacts")])
            .await
            .1,
    );
    pages.push(post_form(&ben, &format!("/contacts/{mid}/open"), &[("token", &t)]).await.1);
    // The share page and the folder sections name the contact too.
    pages.push(page(&ben, &format!("/contacts/{mid}/share")).await.1);
    pages.push(page(&ben, &format!("/contacts/{mid}/share?advanced=1")).await.1);
    pages.push(
        post_form(&ben, &format!("/contacts/{mid}/share"), &[("token", &t), ("op", "share"), ("until", "30")]).await.1,
    );
    pages.push(post_form(&ben, &format!("/contacts/{mid}/refresh-shares"), &[("token", &t)]).await.1);
    pages.push(page(&ben, "/contacts").await.1);
    pages.push(page(&ben, &format!("/contacts/{mid}/sheet")).await.1);
    pages.push(post_form(&ben, &format!("/contacts/{mid}/remove"), &[("token", &t), ("step", "ask")]).await.1);
    pages.push(page(&ben, "/").await.1);
    assert_eq!(state_of(&ben, &mallory), Some(ContactState::Accepted));

    // And Ben's own invite page on Mallory's side shows Ben's name escaped too.
    let invite = linking::create_invite(ben.shared(), false).unwrap();
    pages.push(post_form(&mallory, "/link", &[("token", &token(&mallory)), ("target", &invite.url)]).await.1);

    for html in &pages {
        assert_escaped(html, evil_name);
        assert_escaped(html, evil_label);
        assert_escaped(html, "<script>alert");
        assert_escaped(html, "<img src=x");
    }
    assert!(pages[0].contains("&lt;script&gt;alert(&quot;name&quot;)&lt;/script&gt;"));
}

#[tokio::test]
async fn static_assets_and_token_meta() {
    let (ben, _anna, _l) = start_pair().await;
    let (status, css) = page(&ben, "/static/app.css").await;
    assert_eq!(status, StatusCode::OK);
    assert!(css.contains("prefers-color-scheme"));
    let (status, js) = page(&ben, "/static/app.js").await;
    assert_eq!(status, StatusCode::OK);
    assert!(js.contains("hashchange"));
    // The colors switch: applied before the page is drawn, shown only with the script.
    assert!(css.contains(r#":root[data-theme="dark"]"#));
    let (status, theme) = page(&ben, "/static/theme.js").await;
    assert_eq!(status, StatusCode::OK);
    assert!(theme.contains("klopf-theme"));
    let (_, html) = page(&ben, "/").await;
    assert!(html.contains(&format!(r#"<meta name="klopf-token" content="{}">"#, token(&ben))));
    assert!(html.contains(r#"<script src="/static/theme.js"></script>"#));
}

#[tokio::test]
async fn every_response_carries_the_security_headers() {
    let (ben, _anna, _l) = start_pair().await;
    let port = ben.http_port();
    let get = |path: &str, host: &str| {
        klopf::client::local_http_client()
            .get(format!("http://127.0.0.1:{port}{path}"))
            .header(reqwest::header::HOST, host.replace("{port}", &port.to_string()))
            .send()
    };
    let ours = "klopf.localhost:{port}";
    // The first-run form, then real pages, the landing pages, assets, a missing page, the API
    // and a request for another host.
    let mut checked = vec![];
    for (path, host) in [("/", ours), ("/static/app.css", ours), ("/static/app.js", ours), ("/static/theme.js", ours)] {
        checked.push((path.to_owned(), get(path, host).await.unwrap()));
    }
    set_up(&ben, "Ben", "Office Mac");
    for (path, host) in [
        ("/", ours),
        ("/contacts", ours),
        ("/agents", ours),
        ("/activity", ours),
        ("/i", ours),
        ("/c", ours),
        ("/no-such-page", ours),
        ("/api/status", ours),
        ("/", "evil.example"),
    ] {
        checked.push((format!("{path} via {host}"), get(path, host).await.unwrap()));
    }
    for (what, r) in &checked {
        let h = r.headers();
        let header = |name: &str| h.get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
        assert_eq!(header("x-frame-options"), "DENY", "{what}");
        assert_eq!(
            header("content-security-policy"),
            "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
            "{what}"
        );
        assert_eq!(header("x-content-type-options"), "nosniff", "{what}");
        assert_eq!(header("referrer-policy"), "no-referrer", "{what}");
        // HTML pages carry the API token, so they are never cached.
        if header("content-type").starts_with("text/html") {
            assert_eq!(header("cache-control"), "no-store", "{what}");
        } else {
            assert_ne!(header("cache-control"), "no-store", "{what}: only pages");
        }
    }
    let html_pages = checked.iter().filter(|(_, r)| {
        r.headers().get("content-type").is_some_and(|v| v.to_str().unwrap_or("").starts_with("text/html"))
    });
    assert!(html_pages.count() >= 7, "the pages were HTML");
}

#[tokio::test]
async fn pages_need_no_inline_script_or_style() {
    // The CSP allows only files from this server: no inline scripts, handlers or styles.
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    let contact = format!("/contacts/{}", anna.id());
    let share = format!("/contacts/{}/share", anna.id());
    let sheet = format!("/contacts/{}/sheet", anna.id());
    for path in ["/", "/contacts", "/agents", "/apps?way=own", "/activity", "/i", "/c", &contact, &sheet, &share] {
        let (_, html) = page(&ben, path).await;
        assert!(!html.contains("<script>"), "{path}: inline script");
        assert!(!html.contains("<style"), "{path}: style element");
        assert!(!html.contains(" style="), "{path}: style attribute");
        assert!(
            !html.contains(" onclick=") && !html.contains(" onload=") && !html.contains(" onsubmit="),
            "{path}: inline handler"
        );
        for script in html.split("<script").skip(1) {
            assert!(script.trim_start().starts_with("src=\"/static/"), "{path}: script not from /static/");
        }
    }
}
