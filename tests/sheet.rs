//! SPEC-UI, U4: the sheet of one contact (09) and a locked contact (11). Done when everything
//! the Contacts page could do is on the sheet or under Advanced. Pages are fetched and forms
//! posted as a browser does without the script.

mod common;

use common::*;
use klopf::{
    daemon::{agents, diagnosis},
    http::{html::esc, text},
    store::{GrantDirection, GrantState},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

/// The action and fields of the form whose button shows `label`.
fn form_by_button(html: &str, label: &str) -> (String, Vec<(String, String)>) {
    let button = format!(">{}</button>", esc(label));
    let at = html.find(&button).unwrap_or_else(|| panic!("no button {label:?} in {html}"));
    let start = html[..at].rfind("<form").unwrap();
    let form = &html[start..at];
    let action = form.split(r#"action=""#).nth(1).unwrap().split('"').next().unwrap().to_owned();
    let mut fields = vec![];
    for input in form.split("<input").skip(1) {
        if input.contains(r#"type="checkbox""#) {
            continue;
        }
        let attr = |a: &str| input.split(&format!(r#" {a}=""#)).nth(1).map(|v| v.split('"').next().unwrap().to_owned());
        if let (Some(name), Some(value)) = (attr("name"), attr("value")) {
            fields.push((name, value.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"")));
        }
    }
    (action, fields)
}

async fn press(d: &TestDaemon, html: &str, label: &str, extra: &[(&str, &str)]) -> String {
    let (action, mut fields) = form_by_button(html, label);
    fields.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (status, answer) = post_form(d, &action, &pairs).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer
}

#[tokio::test]
async fn the_sheet_does_what_the_contact_page_did() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();
    agents::set_visible(anna.shared(), "tax", &ben.id().to_string(), true).unwrap();
    let folder = tempfile::Builder::new().prefix("receipts").tempdir().unwrap();
    std::fs::write(folder.path().join("a.pdf"), b"%PDF-1.4").unwrap();
    let path = folder.path().canonicalize().unwrap().to_string_lossy().into_owned();
    let (status, created) = api(
        &ben,
        Method::POST,
        "/grants",
        Some(json!({ "contact": anna.id().to_string(), "toAgent": "tax", "label": "receipts", "path": path,
            "exceptions": [], "expires": "2099-01-06" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let grant = created["grant"]["id"].as_str().unwrap().to_owned();

    let anna_id = anna.id().to_string();
    let sheet_path = format!("/contacts/{anna_id}/sheet");
    let (status, sheet) = page(&ben, &sheet_path).await;
    assert_eq!(status, StatusCode::OK);
    for words in [
        text::BACK_TO_CONVERSATION.to_owned(),
        text::sheet_may_do("Anna"),
        text::LOOK_ANY_TIME.to_owned(),
        text::CHANGE_THINGS.to_owned(),
        text::read_your_folder("receipts"),
        text::files_from_title("Anna"),
        text::THE_RECORD.to_owned(),
        text::tasks_count(0, 0),
        text::IF_WRONG.to_owned(),
        text::lock_label("Anna"),
        text::end_link_title("Anna"),
        text::check_really_sheet("Anna"),
        text::hold_switch("Anna"),
        text::ADVANCED_FOR_CONTACT.to_owned(),
    ] {
        assert!(sheet.contains(&esc(&words)), "the sheet lacks {words:?}");
    }
    assert!(sheet.contains(&format!("/contacts/{anna_id}/advanced")));
    assert!(sheet.contains(&format!("/tasks#contact-{anna_id}")), "the record links to Anna's tasks");
    assert!(!sheet.contains(" style="), "no inline style");

    // Advanced: what the old contact page had.
    let (status, advanced) = page(&ben, &format!("/contacts/{anna_id}/advanced")).await;
    assert_eq!(status, StatusCode::OK);
    for words in ["name=\"nickname\"", "/block", "/refresh"] {
        assert!(advanced.contains(words), "Advanced lacks {words}");
    }

    // A share: 30 more days, then stop it in two steps.
    let html = press(&ben, &sheet, text::MORE_30_DAYS, &[]).await;
    assert!(html.contains("Done. Anna can read it until"), "{html}");
    let html = press(&ben, &html, text::STOP_SHARING, &[]).await;
    assert!(html.contains(&esc(&text::stop_sharing_ask("receipts", "Anna"))), "{html}");
    let given = |d: &TestDaemon| d.shared().store.given_grant(&grant).unwrap().unwrap().state;
    assert_eq!(given(&ben), GrantState::Active, "asking stored nothing");
    let html = press(&ben, &html, text::YES_STOP, &[]).await;
    assert!(html.contains(&esc(&text::share_ended("receipts"))), "{html}");
    assert_ne!(given(&ben), GrantState::Active);
    assert!(
        ben.shared().store.grants(GrantDirection::Given, None).unwrap().iter().all(|g| g.state != GrantState::Active)
    );

    // Accepted types, hold switches and the longest task come back to the sheet.
    let token = api_token(&ben);
    let (_, html) = post_form(
        &ben,
        &format!("/contacts/{anna_id}/types"),
        &[("token", &token), ("page", "sheet"), ("group", "images"), ("visible", "1")],
    )
    .await;
    assert!(html.contains(r#"<main"#) && html.contains(&esc(&text::files_from_title("Anna"))), "back on the sheet");
    assert!(ben.shared().store.contact_types(&anna_id).unwrap().iter().any(|t| t == "images"));
    let (_, html) = post_form(
        &ben,
        &format!("/contacts/{anna_id}/hold"),
        &[("token", &token), ("page", "sheet"), ("visible", "1")],
    )
    .await;
    assert!(html.contains(&esc(text::SAVED)), "{html}");
    assert!(ben.shared().store.contact(&anna_id).unwrap().unwrap().hold_outgoing);
    let (_, html) = post_form(
        &ben,
        &format!("/contacts/{anna_id}/tasks"),
        &[("token", &token), ("page", "sheet"), ("visible", "1")],
    )
    .await;
    assert!(html.contains(text::MAY_PROPOSE_NEEDS_PIN), "a PIN first: {html}");

    // Show a PIN: the digits, once.
    let html = press(&ben, &html, text::SHOW_A_PIN, &[]).await;
    assert!(html.contains(r#"class="pin-digits""#));
    assert!(html.contains(&esc(&text::tell_pin("Anna"))));

    // Lock from the sheet; unlocking happens in the conversation.
    let html = press(&ben, &html, text::LOCK, &[]).await;
    assert!(html.contains(&esc(&text::locked_sentence("Anna", true))), "{html}");
    assert!(ben.shared().store.contact(&anna_id).unwrap().unwrap().locked);
    assert!(html.contains(&format!("/contacts/{anna_id}?unlock=ask#unlock")), "{html}");

    // A nickname with markup is escaped on the sheet.
    let (_, _) = post_form(
        &ben,
        &format!("/contacts/{anna_id}/rename"),
        &[("token", &token), ("page", "contact"), ("nickname", "<i>Anni</i>")],
    )
    .await;
    let (_, html) = page(&ben, &sheet_path).await;
    assert!(!html.contains("<i>Anni</i>"), "markup is escaped");
    assert!(html.contains("&lt;i&gt;Anni&lt;/i&gt;"));

    // End the link in two steps.
    let html = press(&ben, &html, text::END_THE_LINK, &[]).await;
    assert!(html.contains(&esc(&text::end_link_ask("<i>Anni</i>"))), "{html}");
    assert!(ben.shared().store.contact(&anna_id).unwrap().is_some(), "asking stored nothing");
    let html = press(&ben, &html, text::YES_END_IT, &[]).await;
    assert!(html.contains(&esc(&text::link_ended("<i>Anni</i>"))), "{html}");
    assert!(ben.shared().store.contact(&anna_id).unwrap().is_none());
}

#[tokio::test]
async fn unlocking_without_an_open_task_takes_one_step() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    let anna_id = anna.id().to_string();
    let c = ben.shared().store.contact(&anna_id).unwrap().unwrap();
    diagnosis::set_locked(ben.shared(), &c, true).unwrap();

    let (_, html) = page(&ben, &format!("/contacts/{anna_id}")).await;
    assert!(html.contains(&esc(&text::locked_banner("Anna"))), "{html}");
    assert!(html.contains(&esc(&text::let_work_again("Anna"))));
    assert!(!html.contains("?unlock=ask"), "no task, no second step");
    let label = text::unlock_label("Anna");
    let at = html.find(&format!(r#"name="label" value="{label}">"#)).expect("Unlock Anna is a form");
    let form = &html[html[..at].rfind("<form").unwrap()..at];
    assert!(form.contains(&format!(r#"action="/contacts/{anna_id}/unlock""#)));
    let token = api_token(&ben);
    let (_, html) = post_form(
        &ben,
        &format!("/contacts/{anna_id}/unlock"),
        &[("token", &token), ("page", "conversation"), ("label", &label)],
    )
    .await;
    assert!(html.contains(&esc(&text::you_unlocked("Anna", &[]))), "{html}");
    assert!(!html.contains(&esc(&text::locked_banner("Anna"))));
    assert!(!ben.shared().store.contact(&anna_id).unwrap().unwrap().locked);
}
