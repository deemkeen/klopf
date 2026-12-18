//! A new name or device label reaches every linked contact by itself, as `card`.

mod common;

use std::time::Duration;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::settings::{self, SettingsUpdate},
    proto::msg::{Card, CardUpdate, ErrorCode, Hello, Msg, encode},
    store::{ContactState, LinkedVia},
};

fn rename(d: &TestDaemon, name: &str, device: &str) {
    let update = SettingsUpdate { name: Some(name.into()), device_label: Some(device.into()), ..Default::default() };
    settings::apply(d.shared(), update).unwrap().unwrap();
}

/// How `d` calls `other`: name and device label from the card it holds.
fn seen(d: &TestDaemon, other: &TestDaemon) -> (String, String) {
    let c = contact_of(d, other).unwrap();
    (c.name.unwrap_or_default(), c.device_label.unwrap_or_default())
}

fn named(name: &str, device: &str) -> (String, String) {
    (name.into(), device.into())
}

#[tokio::test]
async fn a_new_name_reaches_the_contact_by_itself() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    link_by_invite(&anna, &ben).await;
    assert_eq!(seen(&ben, &anna), named("Anna", "Laptop"));

    rename(&anna, "Dimi", "Mac");
    assert!(eventually(10, || seen(&ben, &anna) == named("Dimi", "Mac")).await, "{:?}", seen(&ben, &anna));

    // Ben answered with his own card, and changing it travels the other way.
    rename(&ben, "dabox", "Linux");
    assert!(eventually(10, || seen(&anna, &ben) == named("dabox", "Linux")).await, "{:?}", seen(&anna, &ben));
    assert_eq!(seen(&ben, &anna), named("Dimi", "Mac"));

    // The web UI and the API show the new name.
    let (_, html) = page(&ben, "/").await;
    assert!(html.contains("Dimi"), "{html}");
    let (_, contacts) = api(&ben, reqwest::Method::GET, "/contacts", None).await;
    assert!(contacts.to_string().contains("\"Dimi\""), "{contacts}");
}

#[tokio::test]
async fn a_contact_that_was_offline_gets_the_name_later() {
    let lookup = MemoryLookup::new();
    let anna = start(&lookup).await;
    let ben = start(&lookup).await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    link_by_invite(&anna, &ben).await;

    let dir = stop(ben).await;
    rename(&anna, "Dimi", "Mac");
    tokio::time::sleep(Duration::from_secs(2)).await;

    let ben = start_again(dir, &lookup).await;
    assert!(eventually(20, || seen(&ben, &anna) == named("Dimi", "Mac")).await, "{:?}", seen(&ben, &anna));
}

#[tokio::test]
async fn a_name_from_before_a_restart_still_goes_out() {
    let lookup = MemoryLookup::new();
    let anna = start(&lookup).await;
    let ben = start(&lookup).await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    link_by_invite(&anna, &ben).await;

    // Anna changes her name while Ben is away and stops before he is back.
    let ben_dir = stop(ben).await;
    rename(&anna, "Dimi", "Mac");
    let anna_dir = stop(anna).await;
    let ben = start_again(ben_dir, &lookup).await;
    let anna = start_again(anna_dir, &lookup).await;
    assert!(eventually(10, || seen(&ben, &anna) == named("Dimi", "Mac")).await, "{:?}", seen(&ben, &anna));
}

#[tokio::test]
async fn a_stranger_gets_no_card_and_changes_nothing() {
    let (anna, _ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    let ep = raw_endpoint(&lookup).await;
    let conn = raw_connect(&ep, anna.id()).await;
    raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await.unwrap();

    let card = Card { name: "Mallory".into(), device: "Box".into(), card_version: 9 };
    let answer = raw_exchange(&conn, &framed(&encode(&Msg::Card(CardUpdate { card, picture: None })))).await.unwrap();
    let Msg::Error(e) = answer else { panic!("{answer:?}") };
    assert_eq!(e.code, ErrorCode::UnknownContact);
    assert!(anna.shared().store.contact(&ep.id().to_string()).unwrap().is_none());
}

#[tokio::test]
async fn an_older_card_does_not_replace_a_newer_one() {
    let (anna, _ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    let ep = raw_endpoint(&lookup).await;
    let id = ep.id().to_string();
    anna.shared().store.start_knock(&id, LinkedVia::Address, None).unwrap();
    anna.shared().store.accept(&id, None).unwrap();
    assert_eq!(anna.shared().store.contact(&id).unwrap().map(|c| c.state), Some(ContactState::Accepted));

    let conn = raw_connect(&ep, anna.id()).await;
    raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await.unwrap();
    let send = |name: &str, version| {
        let card = Card { name: name.into(), device: "Box".into(), card_version: version };
        framed(&encode(&Msg::Card(CardUpdate { card, picture: None })))
    };

    // A linked contact gets Anna's card back.
    let Some(Msg::Card(back)) = raw_exchange(&conn, &send("Carl", 3)).await else { panic!() };
    assert_eq!(back.card.name, "Anna");
    raw_exchange(&conn, &send("Old Carl", 2)).await.unwrap();
    let c = anna.shared().store.contact(&id).unwrap().unwrap();
    assert_eq!((c.name.as_deref(), c.card_version), (Some("Carl"), Some(3)));
}

#[tokio::test]
async fn a_contact_on_an_older_klopf_gets_no_card() {
    let lookup = MemoryLookup::new();
    let anna = start(&lookup).await;
    set_up(&anna, "Anna", "Laptop");
    let (old, frames) = stage_1_peer(&lookup).await;
    let id = old.id().to_string();
    anna.shared().store.start_knock(&id, LinkedVia::Address, None).unwrap();
    anna.shared().store.accept(&id, None).unwrap();

    rename(&anna, "Dimi", "Mac");
    assert!(eventually(5, || anna.shared().peer_features(old.id()).is_some()).await, "Anna never connected");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(*frames.lock().unwrap(), Vec::<String>::new(), "a card went to a Klopf that does not know it");
}

#[tokio::test]
async fn the_names_change_under_this_computer() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    link_by_invite(&anna, &ben).await;

    let (_, html) = page(&anna, "/advanced").await;
    assert!(html.contains(r#"id="profile-card""#) && html.contains(r#"value="Anna""#), "{html}");
    let token = anna.shared().token().to_owned();
    let save = |name: &'static str, device: &'static str| {
        let token = token.clone();
        let anna = &anna;
        async move {
            post_form(anna, "/settings/names", &[("token", &token), ("name", name), ("device_label", device)]).await.1
        }
    };

    let html = save("Dimi", "Mac").await;
    assert!(html.contains("Saved. Your contacts get the new name by themselves"), "{html}");
    assert!(html.contains("Klopf (Dimi@Mac)"), "the tab names the new name: {html}");
    assert!(eventually(10, || seen(&ben, &anna) == named("Dimi", "Mac")).await, "{:?}", seen(&ben, &anna));

    let html = save("Dimi", "Mac").await;
    assert!(html.contains("Your name and this computer&#39;s are like that already."), "{html}");

    // An empty name is refused, and the field keeps what was typed.
    let html = save(" ", "Linux").await;
    assert!(html.contains(r#"value="Linux""#), "{html}");
    assert_eq!(anna.shared().store.setting("name").unwrap().as_deref(), Some("Dimi"));
}

#[tokio::test]
async fn the_claude_app_sees_the_new_name_at_once() {
    use reqwest::Method;
    use serde_json::json;
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Server");
    link_by_invite(&anna, &ben).await;
    allow_tools(&anna, &ben).await;
    let port = open_for_apps(&anna).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
    let key = api(&anna, Method::POST, "/apps", Some(new)).await.1["key"].as_str().unwrap().to_owned();
    assert!(app_tool(port, &key, "klopf_tools", json!({ "contact": "ben" })).await.is_ok());

    rename(&ben, "dabox", "Linux");
    assert!(eventually(10, || seen(&anna, &ben) == named("dabox", "Linux")).await, "{:?}", seen(&anna, &ben));

    // The tick for the app stays with the contact, under the new name.
    let contacts = app_tool(port, &key, "klopf_contacts", json!({})).await.unwrap();
    assert!(contacts.to_string().contains("\"dabox\""), "{contacts}");
    assert!(app_tool(port, &key, "klopf_tools", json!({ "contact": "dabox" })).await.is_ok());
    // The old name tells the app where to look.
    let old = app_tool(port, &key, "klopf_tools", json!({ "contact": "ben" })).await.unwrap_err();
    assert_eq!(old, klopf::http::text::APP_NO_SUCH_CONTACT);
}

/// A tiny real PNG: 2 by 2 pixels.
fn png() -> Vec<u8> {
    use std::io::Write;
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = kind.to_vec();
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    }
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for b in bytes {
            crc ^= *b as u32;
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
    let mut ihdr = Vec::new();
    ihdr.write_all(&2u32.to_be_bytes()).unwrap();
    ihdr.write_all(&2u32.to_be_bytes()).unwrap();
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    // Two rows, each a filter byte and two red pixels, stored without compression.
    let raw = [0u8, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 0, 0];
    let mut idat = vec![0x78, 0x01, 1, raw.len() as u8, 0, !(raw.len() as u8), 0xff];
    idat.extend_from_slice(&raw);
    let adler = {
        let (mut a, mut b) = (1u32, 0u32);
        for x in raw {
            a = (a + x as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    };
    idat.extend_from_slice(&adler.to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A picture set before linking reaches a new contact at once, not only at the sender's next
/// round five minutes later: in both directions.
#[tokio::test]
async fn a_new_contact_gets_the_picture_at_once() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Server");
    klopf::daemon::picture::set_own(ben.shared(), Some(&png())).unwrap().unwrap();
    klopf::daemon::picture::set_own(anna.shared(), Some(&png())).unwrap().unwrap();
    // The senders have had their round with nobody to send to.
    tokio::time::sleep(Duration::from_millis(300)).await;
    link_by_invite(&anna, &ben).await;
    let has = |d: &TestDaemon, o: &TestDaemon| contact_of(d, o).is_some_and(|c| c.has_picture);
    assert!(eventually(10, || has(&anna, &ben)).await, "Anna did not get Ben's picture");
    assert!(eventually(10, || has(&ben, &anna)).await, "Ben did not get Anna's picture");
}

#[tokio::test]
async fn a_picture_reaches_the_contact_and_can_go_again() {
    use reqwest::Method;
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    link_by_invite(&anna, &ben).await;

    // Over the API: too large, not a picture, then a PNG.
    let port = anna.http_port();
    let put = |body: Vec<u8>| {
        klopf::client::local_http_client()
            .put(format!("http://127.0.0.1:{port}/api/settings/picture"))
            .bearer_auth(api_token(&anna))
            .body(body)
            .send()
    };
    let r = put(vec![0x89; klopf::daemon::picture::MAX_BYTES + 1]).await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::BAD_REQUEST);
    let r = put(br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.to_vec()).await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(r.text().await.unwrap().contains("PNG, JPEG or WebP"));
    let r = put(png()).await.unwrap();
    assert!(r.status().is_success(), "{}", r.text().await.unwrap());

    // Ben gets it by itself, and his pages show it.
    let id = anna.id().to_string();
    assert!(eventually(10, || contact_of(&ben, &anna).unwrap().has_picture).await, "the picture did not arrive");
    assert_eq!(ben.shared().store.contact_picture(&id).unwrap(), Some((png(), "image/png".into())));
    let (_, html) = page(&ben, "/").await;
    assert!(html.contains(&format!(r#"src="/pictures/{id}?v="#)), "{html}");
    let r = klopf::client::local_http_client()
        .get(format!("http://127.0.0.1:{}/pictures/{id}", ben.http_port()))
        .header(reqwest::header::HOST, format!("klopf.localhost:{}", ben.http_port()))
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");

    // Removed, it is gone at Ben's too.
    let (status, _) = api(&anna, Method::DELETE, "/settings/picture", None).await;
    assert!(status.is_success());
    assert!(eventually(10, || !contact_of(&ben, &anna).unwrap().has_picture).await, "the picture stayed");
}

#[tokio::test]
async fn the_picture_changes_with_a_click_under_this_computer() {
    let (anna, _ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    let token = anna.shared().token().to_owned();
    let (_, html) = page(&anna, "/advanced").await;
    assert!(html.contains("Your profile") && html.contains(r#"id="picture-file""#), "{html}");

    // The browser sends what it made smaller as a data: address.
    let data = format!("data:image/png;base64,{}", data_encoding::BASE64.encode(&png()));
    let (_, html) = post_form(&anna, "/settings/picture", &[("token", &token), ("picture", &data)]).await;
    assert!(html.contains("Saved. Your contacts get the new picture"), "{html}");
    assert!(html.contains(r#"src="/pictures/me?v="#), "{html}");
    let (_, html) =
        post_form(&anna, "/settings/picture", &[("token", &token), ("picture", "data:image/gif;base64,R0lGODlh")])
            .await;
    assert!(html.contains("Klopf takes a PNG, JPEG or WebP picture."), "{html}");
    let (_, html) = post_form(&anna, "/settings/picture", &[("token", &token), ("remove", "1")]).await;
    assert!(html.contains("The picture is removed."), "{html}");
    assert!(!html.contains("/pictures/me"), "{html}");
}

#[tokio::test]
async fn a_contact_cannot_send_a_picture_klopf_does_not_take() {
    let (anna, _ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    let ep = raw_endpoint(&lookup).await;
    let id = ep.id().to_string();
    anna.shared().store.start_knock(&id, LinkedVia::Address, None).unwrap();
    anna.shared().store.accept(&id, None).unwrap();
    let conn = raw_connect(&ep, anna.id()).await;
    raw_exchange(&conn, &framed(&encode(&Msg::Hello(Hello::request())))).await.unwrap();
    let svg = data_encoding::BASE64.encode(br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>"#);
    let card = Card { name: "Carl".into(), device: "Box".into(), card_version: 2 };
    raw_exchange(&conn, &framed(&encode(&Msg::Card(CardUpdate { card, picture: Some(svg) })))).await.unwrap();
    let c = anna.shared().store.contact(&id).unwrap().unwrap();
    assert_eq!((c.name.as_deref(), c.has_picture), (Some("Carl"), false));
}

#[tokio::test]
async fn the_version_stands_at_the_foot_of_each_page() {
    let (anna, _ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    for path in ["/", "/advanced", "/agents"] {
        let (_, html) = page(&anna, path).await;
        assert!(html.contains(&format!(r#"<footer class="version">Klopf {}"#, klopf::VERSION)), "{path}");
    }
}

#[tokio::test]
async fn the_claude_app_shows_and_sets_the_picture() {
    use reqwest::Method;
    use serde_json::json;
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Server");
    link_by_invite(&anna, &ben).await;
    let port = open_for_apps(&anna).await;
    let new = json!({ "name": "claude-app", "provider": "claude", "contacts": ["Ben"] });
    let key = api(&anna, Method::POST, "/apps", Some(new)).await.1["key"].as_str().unwrap().to_owned();

    let v = app_tool(port, &key, "klopf_profile", json!({})).await.unwrap();
    assert_eq!(
        (v["name"].as_str(), v["device"].as_str(), v["picture"].as_bool()),
        (Some("Anna"), Some("Laptop"), Some(false))
    );
    // Only the card sets the picture: Claude does not offer the tool to the model.
    let list: serde_json::Value = app_post(port, &key, "tools/list", json!({})).await.json().await.unwrap();
    let tool = list["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "klopf_set_picture").unwrap();
    assert_eq!(tool["_meta"]["ui"]["visibility"], json!(["app"]), "{tool}");
    let data = format!("data:image/png;base64,{}", data_encoding::BASE64.encode(&png()));
    let v = app_tool(port, &key, "klopf_set_picture", json!({ "data": data })).await.unwrap();
    assert_eq!(v["picture"], true);
    // The model sees a yes; only the card fetches the picture itself.
    assert!(!v.to_string().contains("base64"), "{v}");
    let p = app_tool(port, &key, "klopf_picture", json!({})).await.unwrap();
    assert_eq!(p["picture"].as_str(), Some(data.as_str()));
    assert!(eventually(10, || contact_of(&ben, &anna).unwrap().has_picture).await, "Ben did not get it");
    let big = data_encoding::BASE64.encode(&vec![0u8; klopf::daemon::picture::MAX_BYTES + 1]);
    assert!(app_tool(port, &key, "klopf_set_picture", json!({ "data": big })).await.unwrap_err().contains("45 KB"));
    let v = app_tool(port, &key, "klopf_set_picture", json!({ "remove": true })).await.unwrap();
    assert_eq!(v["picture"], false);
}
