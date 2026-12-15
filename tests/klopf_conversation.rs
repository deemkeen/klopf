//! SPEC-UI, U2: Klopf's own conversation at `/`. A new installation is set up and a knock
//! is opened and checked with a PIN without another page; "Not now" and "Block" answer a
//! knock; names from the other computer are escaped in the knock sentence. Pages are
//! fetched and forms posted as a browser does without the script.

mod common;

use common::*;
use klopf::{
    daemon::{
        linking::{self, LinkOutcome},
        summary,
    },
    http::{html::esc, text},
    proto::link::{address_text, parse_target},
    store::ContactState,
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// The action and fields of the form whose button says `label`.
fn form_of(html: &str, label: &str) -> (String, Vec<(String, String)>) {
    let button = format!(r#"name="label" value="{}">"#, esc(label));
    let at = html.find(&button).unwrap_or_else(|| panic!("no button {label:?} in {html}"));
    let start = html[..at].rfind("<form").unwrap();
    let form = &html[start..at];
    let action = form.split(r#"action=""#).nth(1).unwrap().split('"').next().unwrap().to_owned();
    let mut fields = vec![("label".to_owned(), label.to_owned())];
    for input in form.split("<input").skip(1) {
        let attr = |a: &str| input.split(&format!(r#"{a}=""#)).nth(1).map(|v| v.split('"').next().unwrap().to_owned());
        if let (Some(name), Some(value)) = (attr("name"), attr("value")) {
            fields.push((name, value.replace("&amp;", "&")));
        }
    }
    (action, fields)
}

async fn press(d: &TestDaemon, html: &str, label: &str) -> String {
    let (action, fields) = form_of(html, label);
    let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (status, answer) = post_form(d, &action, &pairs).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer
}

/// Ben knocks at Anna's address, and Anna's Klopf sees the knock.
async fn knock(ben: &TestDaemon, anna: &TestDaemon) {
    let r = linking::link(ben.shared(), parse_target(&address_text(anna.id())).unwrap()).await.unwrap();
    assert_eq!(r.outcome, LinkOutcome::Knocked);
    let id = ben.id().to_string();
    let knocked = || anna.shared().store.contact(&id).unwrap().is_some_and(|c| c.state == ContactState::PendingIn);
    assert!(eventually(5, knocked).await, "the knock did not arrive");
}

async fn home(d: &TestDaemon) -> String {
    let (status, html) = page(d, "/").await;
    assert_eq!(status, StatusCode::OK);
    html
}

#[tokio::test]
async fn a_new_installation_is_set_up_and_a_knock_is_opened_and_checked_on_one_page() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Studio laptop");

    // The first start: two questions, one at a time, in Klopf's conversation.
    let first = home(&anna).await;
    assert!(first.contains(text::SETUP_Q_NAME));
    let t = api_token(&anna);
    let (_, second) = post_form(&anna, "/setup", &[("token", &t), ("step", "name"), ("name", "Anna")]).await;
    assert!(second.contains(text::SETUP_Q_DEVICE));
    let (action, mut fields) = {
        let at = second.find(r#"name="device_label""#).unwrap();
        let start = second[..at].rfind("<form").unwrap();
        let form = &second[start..at];
        let action = form.split(r#"action=""#).nth(1).unwrap().split('"').next().unwrap().to_owned();
        let fields: Vec<(String, String)> = form
            .split("<input")
            .skip(1)
            .filter_map(|i| {
                let attr =
                    |a: &str| i.split(&format!(r#"{a}=""#)).nth(1).map(|v| v.split('"').next().unwrap().to_owned());
                Some((attr("name")?, attr("value")?))
            })
            .collect();
        (action, fields)
    };
    fields.push(("device_label".into(), "Office Mac".into()));
    let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (status, done) = post_form(&anna, &action, &pairs).await;
    assert_eq!(status, StatusCode::OK);
    assert!(done.contains(text::SETUP_DONE), "{done}");
    assert!(done.contains(text::FIRST_QUESTION) && done.contains(r#"name="q""#));

    // Ben knocks. Klopf says what it cannot know yet, and asks.
    knock(&ben, &anna).await;
    let html = home(&anna).await;
    assert!(html.contains(text::KNOCK_HEADING) && html.contains(text::KNOCK_BEFORE), "{html}");
    assert!(html.contains("<bdi>Ben</bdi> · <bdi>Studio laptop</bdi>"), "{html}");
    assert!(html.contains(&esc(&text::did_you_expect("Ben"))));
    assert!(html.contains(&text::decisions_wait_below(1)));

    // Open the door: linked, and Klopf offers the PIN check.
    let html = press(&anna, &html, text::OPEN_THE_DOOR).await;
    assert!(html.contains(r#"<div class="bubble bubble--you">Open the door</div>"#), "{html}");
    assert!(html.contains(&text::door_opened("Ben")), "{html}");
    let ben_id = ben.id().to_string();
    let c = anna.shared().store.contact(&ben_id).unwrap().unwrap();
    assert_eq!(c.state, ContactState::Accepted);
    assert!(html.contains(text::CHECK_WITH_PIN) && html.contains(&format!(">{}<", text::LATER)));

    // Check with a PIN: the six digits, once; Ben types them on his computer.
    let html = press(&anna, &html, text::CHECK_WITH_PIN).await;
    assert!(html.contains(&text::tell_pin("Ben")) && html.contains(text::PIN_WORKS_10), "{html}");
    assert_eq!(html.matches(text::PIN_WORKS_10).count(), 1, "said once: {html}");
    let digits: String = html
        .split(r#"<p class="pin-digits">"#)
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    assert_eq!(digits.len(), 6);
    assert!(!home(&anna).await.contains(&digits), "the PIN shows once and is not stored in the stream");
    let anna_id = anna.id().to_string();
    let (status, v) =
        api(&ben, Method::POST, &format!("/contacts/{anna_id}/verify"), Some(json!({ "pin": digits }))).await;
    assert_eq!((status, v["state"].as_str()), (StatusCode::OK, Some("verified")), "{v}");
    let checked = || anna.shared().store.contact(&ben_id).unwrap().is_some_and(|c| c.verified);
    assert!(eventually(5, checked).await, "Anna's side is checked too");

    // The conversation says so, and nothing waits any more.
    let html = home(&anna).await;
    assert!(html.contains(&esc(&text::pin_checked("Ben"))), "{html}");
    assert!(html.contains(text::NOTHING_WAITS), "{html}");
    assert!(!html.contains(&format!(r#"value="{}""#, text::CHECK_WITH_PIN)), "no button to check again");
    // The record of the knock stays: what was asked, the button, Klopf's answer.
    assert!(html.contains(&esc(&text::someone_knocks("Ben", "Studio laptop"))));
}

#[tokio::test]
async fn not_now_and_block_answer_a_knock() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Studio laptop");
    set_up(&anna, "Anna", "Office Mac");
    knock(&ben, &anna).await;

    // Not now: the knock leaves what waits, and Klopf says how long it stays.
    let html = press(&anna, &home(&anna).await, text::NOT_NOW).await;
    assert!(html.contains(text::KNOCK_WAITS), "{html}");
    assert!(html.contains(text::NOTHING_WAITS) && !html.contains(&format!(">{}<", text::OPEN_THE_DOOR)));
    let ben_id = ben.id().to_string();
    let c = anna.shared().store.contact(&ben_id).unwrap().unwrap();
    assert_eq!(c.state, ContactState::PendingIn, "the knock itself stays");

    // Block, for another knock.
    let (carl, dora, _l2) = start_pair().await;
    set_up(&carl, "Carl", "");
    set_up(&dora, "Dora", "Laptop");
    knock(&carl, &dora).await;
    let html = press(&dora, &home(&dora).await, text::BLOCK).await;
    assert!(html.contains(text::KNOCK_BLOCKED), "{html}");
    let c = dora.shared().store.contact(&carl.id().to_string()).unwrap().unwrap();
    assert_eq!(c.state, ContactState::Blocked);
    assert!(html.contains(text::NOTHING_WAITS));
}

#[tokio::test]
async fn a_name_from_the_knocking_computer_is_escaped_in_the_knock() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "<b>\"Ben\u{202E}", "<i>Lab\"");
    set_up(&anna, "Anna", "Office Mac");
    knock(&ben, &anna).await;
    let html = home(&anna).await;
    let stream = html.split(r#"id="klopf""#).nth(1).unwrap();
    assert!(stream.contains("<bdi>&lt;b&gt;&quot;Ben\u{202E}</bdi> · <bdi>&lt;i&gt;Lab&quot;</bdi>"), "{stream}");
    assert!(!stream.contains("<b>") && !stream.contains("<i>"));
    assert!(!html.contains(" style=") && !html.contains("<style"));
}

#[tokio::test]
async fn the_daily_summary_comes_once_from_six_in_the_morning() {
    use chrono::{Local, TimeZone};
    let (anna, ben, _l) = start_pair().await;
    set_up(&anna, "Anna", "Laptop");
    set_up(&ben, "Ben", "Office Mac");
    // Not before anyone is linked.
    let today = Local::now().date_naive();
    let at = |h: u32, m: u32| Local.from_local_datetime(&today.and_hms_opt(h, m, 0).unwrap()).earliest().unwrap();
    assert!(!summary::make_due_at(anna.shared(), at(7, 0)).unwrap(), "nobody linked yet");
    link_by_invite(&anna, &ben).await;
    // Not before six; at six once, and not again that day.
    assert!(!summary::make_due_at(anna.shared(), at(5, 59)).unwrap());
    assert!(summary::make_due_at(anna.shared(), at(6, 0)).unwrap());
    assert!(!summary::make_due_at(anna.shared(), at(6, 1)).unwrap());
    assert!(!summary::make_due_at(anna.shared(), at(23, 59)).unwrap());
    let (_, klopf) = page(&anna, "/").await;
    assert_eq!(klopf.matches(&esc(&text::summary_greeting("Anna"))).count(), 1, "{klopf}");
}

/// What Klopf says by itself and what one asks it are one conversation: by time, the days
/// before today folded, and a decision that waits always in sight of the field.
#[tokio::test]
async fn what_waits_stays_in_sight_while_one_asks() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Studio laptop");
    set_up(&anna, "Anna", "Office Mac");
    klopf::daemon::first::end(anna.shared()).unwrap();
    // Two days ago: a summary. It folds; nothing of today does.
    anna.shared().store.add_summary("2026-01-01", "Good morning, long ago.").unwrap();
    let db = rusqlite::Connection::open(anna.shared().data_dir.join("klopf.sqlite")).unwrap();
    let before = (chrono::Utc::now() - chrono::Duration::days(2)).to_rfc3339();
    assert_eq!(db.execute("UPDATE klopf_messages SET at = ?1", [&before]).unwrap(), 1);
    let at = |html: &str, what: &str| html.find(what).unwrap_or_else(|| panic!("no {what:?} in {html}"));
    let html = home(&anna).await;
    let fold = html.split(r#"id="klopf-before""#).nth(1).unwrap().split("</details>").next().unwrap();
    assert!(fold.contains("Good morning, long ago.") && !fold.contains(text::CHAT_QUESTION), "{fold}");

    // Nothing asked yet: the knock, then what one can do, then the field.
    knock(&ben, &anna).await;
    let html = home(&anna).await;
    let order = [at(&html, text::KNOCK_HEADING), at(&html, text::CHAT_QUESTION), at(&html, r#"id="ask-text""#)];
    assert!(order.is_sorted(), "{order:?}");
    assert!(!html.contains("askbox__waits"));

    // Asked: the answer stands last, the knock right above it, and the field names it.
    let fields = [("token", anna.shared().token()), ("do", "contacts")];
    let (status, html) = post_form(&anna, "/chat", &fields).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(r##"data-url="/#last""##));
    let order = [at(&html, r#"id="waiting""#), at(&html, r#"id="last""#), at(&html, "askbox__waits")];
    assert!(order.is_sorted(), "{order:?}");
    assert!(html.contains(r##"<a class="waits" href="#waiting">1 decision waits</a>"##), "{html}");
    assert!(!html.contains(text::CHAT_QUESTION), "the welcome is gone once something was asked");

    // "Yes", typed next to the knock's buttons, opens no door.
    let fields = [("token", anna.shared().token()), ("q", "yes, open the door")];
    let (_, html) = post_form(&anna, "/chat", &fields).await;
    let ben_is = anna.shared().store.contact(&ben.id().to_string()).unwrap().unwrap().state;
    assert_eq!(ben_is, ContactState::PendingIn);

    // The button answers below what was asked, and the page stands there.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let html = press(&anna, &html, text::OPEN_THE_DOOR).await;
    assert!(html.contains(r##"data-url="/#news""##));
    let order = [at(&html, r#"id="last""#), at(&html, r#"id="news""#), at(&html, text::CHECK_WITH_PIN)];
    assert!(order.is_sorted(), "{order:?}");
    let html = press(&anna, &html, text::CHECK_WITH_PIN).await;
    assert!(html.contains(r##"data-url="/#pin-shown""##) && html.contains("pin-digits"));
}
