//! SPEC-UI: the portal. Pages are fetched the way a browser would, without the script.

mod common;

use std::time::Duration;

use common::*;
use klopf::{
    daemon::{agents, messages},
    http::text,
    store::ALL,
};
use reqwest::StatusCode;

/// Every page of the portal a linked person can open.
fn pages(contact: &str) -> Vec<String> {
    [
        "/",
        "/advanced",
        "/contacts",
        "/agents",
        "/apps",
        "/tasks",
        "/activity",
        &format!("/contacts/{contact}"),
        &format!("/contacts/{contact}/sheet"),
        &format!("/contacts/{contact}/advanced"),
        &format!("/contacts/{contact}/share"),
        &format!("/contacts/{contact}/share?advanced=1"),
        "/link",
        "/link?have=1",
        &format!("/contacts/{contact}/ask"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// No inline style and no inline script: the Content-Security-Policy forbids both.
fn assert_no_inline(path: &str, html: &str) {
    assert!(!html.contains("style=\""), "{path}: an inline style");
    assert!(!html.contains("style='"), "{path}: an inline style");
    assert!(!html.contains("<style"), "{path}: a style element");
    for part in html.split("<script").skip(1) {
        let tag = part.split('>').next().unwrap_or("");
        assert!(tag.contains("src=\"/static/"), "{path}: a script without a src: <script{tag}>");
        assert!(part.split_once('>').is_some_and(|(_, rest)| rest.starts_with("</script>")), "{path}: a script body");
    }
}

#[tokio::test]
async fn every_page_shows_the_side_list_and_nothing_inline() {
    let (ben, anna, _l) = start_pair().await;

    // The first start is one column, without the side list, and nothing inline either.
    let (status, html) = page(&ben, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains(r#"id="side""#));
    assert_no_inline("/ (first start)", &html);

    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    let anna_id = anna.id().to_string();
    for path in pages(&anna_id) {
        let (status, html) = page(&ben, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(html.contains(r#"<nav class="side" id="side""#), "{path}: no side list");
        assert!(html.contains(text::SIDE_HEADING), "{path}");
        assert_no_inline(&path, &html);
        // The old layout is gone: no top bar, and "Advanced" at the foot of the side list.
        assert!(!html.contains(r#"id="topbar""#), "{path}: the top bar of before");
        assert!(html.contains(r#"<a class="side-advanced" href="/advanced""#), "{path}: no Advanced");
        let advanced = ["/advanced", "/contacts", "/agents", "/apps", "/tasks", "/activity"].contains(&path.as_str())
            || path.ends_with("/advanced");
        assert_eq!(html.contains(r#"<nav class="tabs""#), advanced, "{path}: the tabs of Advanced");
        // Nothing is loaded from elsewhere.
        assert!(!html.contains("https://") && !html.contains("http://fonts"), "{path}: an outside address");
    }

    // The open row is marked: Klopf on Home, Anna on her page.
    let (_, home) = page(&ben, "/").await;
    assert!(home.contains(r#"<a class="side-row" href="/" aria-current="page">"#));
    let (_, hers) = page(&ben, &format!("/contacts/{anna_id}")).await;
    assert!(hers.contains(&format!(r#"<a class="side-row" href="/contacts/{anna_id}" aria-current="page">"#)));
    assert!(!hers.contains(r#"<a class="side-row" href="/" aria-current="page">"#));

    // `/` is Klopf's conversation and nothing else; invites, the address and the settings
    // are under Advanced.
    assert!(!home.contains(r#"id="invite-card""#) && !home.contains(r#"id="address-card""#));
    let (_, computer) = page(&ben, "/advanced").await;
    assert!(computer.contains(r#"id="invite-card""#) && computer.contains(r#"id="address-card""#));
    assert!(computer.contains(r#"<a class="side-advanced" href="/advanced" aria-current="page">"#));
    assert!(computer.contains(&format!(r#"<a href="/advanced" aria-current="page">{}</a>"#, text::NAV_COMPUTER)));
}

#[tokio::test]
async fn the_fonts_and_the_stylesheet_come_from_this_computer() {
    let (ben, _anna, _l) = start_pair().await;
    for (path, size) in
        [("/static/fonts/BricolageGrotesque.ttf", 408_496), ("/static/fonts/JetBrainsMono.ttf", 187_208)]
    {
        let port = ben.http_port();
        let r = klopf::client::local_http_client()
            .get(format!("http://127.0.0.1:{port}{path}"))
            .header(reqwest::header::HOST, format!("klopf.localhost:{port}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert_eq!(r.headers()[reqwest::header::CONTENT_TYPE], "font/ttf");
        assert_eq!(r.bytes().await.unwrap().len(), size, "{path}");
    }
    for path in ["/static/fonts/OFL-BricolageGrotesque.txt", "/static/fonts/OFL-JetBrainsMono.txt"] {
        let (status, body) = page(&ben, path).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("SIL Open Font License"), "{path}");
    }
    let (_, css) = page(&ben, "/static/app.css").await;
    for url in css.split("url(").skip(1) {
        let target = url.trim_start_matches(['"', '\'']);
        assert!(target.starts_with("/static/"), "the stylesheet loads {target:.40}");
    }
    assert!(!css.contains("@import"));
}

#[tokio::test]
async fn the_tab_has_the_icon_and_the_name_of_this_klopf() {
    let (ben, _anna, _l) = start_pair().await;
    let (_, first) = page(&ben, "/").await;
    assert!(first.contains("<title>Klopf</title>"), "{first:.600}");
    set_up(&ben, "Ben <b>", "dabox");
    let (_, html) = page(&ben, "/activity").await;
    assert!(html.contains("<title>Klopf (Ben &lt;b&gt;@dabox)</title>"), "{html:.600}");

    for (path, kind) in [("/static/icon.svg", "image/svg+xml"), ("/static/icon.png", "image/png")] {
        for p in [&first, &html] {
            assert!(p.contains(&format!(r#"<link rel="icon" href="{path}" type="{kind}""#)), "{path}");
        }
        let port = ben.http_port();
        let r = klopf::client::local_http_client()
            .get(format!("http://127.0.0.1:{port}{path}"))
            .header(reqwest::header::HOST, format!("klopf.localhost:{port}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert_eq!(r.headers()[reqwest::header::CONTENT_TYPE], kind);
    }
    // The portal and the website show the same icon.
    assert_eq!(include_str!("../src/http/static/icon.svg"), include_str!("../docs/assets/klopf-icon.svg"));
}

#[tokio::test]
async fn names_from_another_computer_are_escaped_in_the_side_list() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "<b>\"Anna\u{202E}", "<i>Lab\"");
    link_by_invite(&ben, &anna).await;

    let (_, html) = page(&ben, "/").await;
    let side = html.split(r#"id="side""#).nth(1).unwrap().split("</nav>").next().unwrap();
    assert!(side.contains("<bdi>&lt;b&gt;&quot;Anna\u{202E}</bdi>"), "{side}");
    assert!(side.contains("<bdi>&lt;i&gt;Lab&quot;</bdi>"), "{side}");
    assert!(!side.contains("<b>") && !side.contains("<i>"));
    // The avatar shows the first letter of the name as given, never a "<".
    assert!(side.contains(r#"aria-hidden="true">B<span class="mark"#), "{side}");

    // The head of the conversation: the name and the device label, escaped and isolated.
    let (_, html) = page(&ben, &format!("/contacts/{}", anna.id())).await;
    let head = html.split(r#"<header class="head">"#).nth(1).unwrap().split("</header>").next().unwrap();
    assert!(head.contains("<bdi>&lt;b&gt;&quot;Anna\u{202E}</bdi>"), "{head}");
    assert!(head.contains("<bdi>&lt;i&gt;Lab&quot;</bdi>"), "{head}");
    assert!(!head.contains("<b>") && !head.contains("<i>"), "{head}");
    assert!(head.contains(r#"aria-hidden="true">B</span>"#), "{head}");
}

#[tokio::test]
async fn the_mark_follows_what_klopf_knows() {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(anna.shared(), "tax", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "tax", &[ALL.into()]).unwrap();
    agents::add(ben.shared(), "books", "").unwrap().unwrap();
    agents::set_visibility(ben.shared(), "books", &[ALL.into()]).unwrap();

    // Linking was an exchange: Anna is reached today.
    let (_, html) = page(&ben, "/").await;
    let row = |html: &str| html.split(r#"href="/contacts/"#).nth(1).unwrap().split("</li>").next().unwrap().to_owned();
    assert!(row(&html).contains(r#"<span class="mark mark--reached"></span>"#), "{}", row(&html));
    assert!(row(&html).contains("· reached "), "{}", row(&html));

    // Anna goes away and Ben's message waits for her: hollow, "not reachable since".
    let anna_dir = stop(anna).await;
    messages::send(ben.shared(), "books", "anna/tax", "Are you there?", None, None).unwrap().unwrap();
    let since = home_until(&ben, 30, |h| row(h).contains("not reachable since")).await;
    assert!(row(&since).contains(r#"<span class="mark mark--unreachable"></span>"#));
    assert!(row(&since).contains(&text::side_queued(1)));

    // She comes back: reached again, and nothing waits.
    let anna = start_again(anna_dir, &lookup).await;
    home_until(&ben, 45, |h| row(h).contains("mark--reached") && !row(h).contains(&text::side_queued(1))).await;

    // Locked: no mark, "locked by you", and the lock instead of the letter.
    ben.shared().store.set_locked(&anna.id().to_string(), true).unwrap();
    let (_, locked) = page(&ben, "/").await;
    assert!(row(&locked).contains(text::LOCKED_BY_YOU), "{}", row(&locked));
    assert!(row(&locked).contains("avatar--locked"));
    assert!(!row(&locked).contains("class=\"mark"));
}

/// Loads Home until `cond` holds, for at most `secs` seconds.
async fn home_until(d: &TestDaemon, secs: u64, cond: impl Fn(&str) -> bool) -> String {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let (_, html) = page(d, "/").await;
        if cond(&html) {
            return html;
        }
        assert!(std::time::Instant::now() < end, "not within {secs} s: {html}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
