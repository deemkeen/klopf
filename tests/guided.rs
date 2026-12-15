//! SPEC-UI, U3: linking with someone new (06) and sharing a folder (08) as guided flows. Done
//! when a folder is shared for 30 days with one file that asks first. Pages are fetched and
//! forms posted as a browser does without the script.

mod common;

use common::*;
use klopf::{
    daemon::{
        agents,
        documents::{self, Read, Target},
    },
    http::{html::esc, text},
    proto::msg::new_id,
    store::{ContactState, ExceptionMode, GrantDirection},
};
use reqwest::StatusCode;

/// The value of the hidden or typed field `name` in the form that holds the button with
/// `op`, and every field of that form.
fn form_with(html: &str, op: &str) -> (String, Vec<(String, String)>) {
    let button = format!(r#"name="op" value="{}">"#, esc(op));
    let at = html.find(&button).unwrap_or_else(|| panic!("no button {op:?} in {html}"));
    let start = html[..at].rfind("<form").unwrap();
    let form = &html[start..at];
    let action = form.split(r#"action=""#).nth(1).unwrap().split('"').next().unwrap().to_owned();
    let mut fields = vec![("op".to_owned(), op.to_owned())];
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

async fn press(d: &TestDaemon, html: &str, op: &str, extra: &[(&str, &str)]) -> String {
    let (action, mut fields) = form_with(html, op);
    fields.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (status, answer) = post_form(d, &action, &pairs).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer
}

fn between<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    html.split(start).nth(1).unwrap_or_else(|| panic!("no {start:?} in {html}")).split(end).next().unwrap()
}

#[tokio::test]
async fn a_folder_is_shared_for_30_days_with_one_file_that_asks_first() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();
    let folder = tempfile::Builder::new().prefix("Receipts 2026").tempdir().unwrap();
    std::fs::create_dir_all(folder.path().join("private")).unwrap();
    for f in ["a.pdf", "private/bank-2026.pdf"] {
        std::fs::write(folder.path().join(f), b"%PDF-1.4").unwrap();
    }
    let path = folder.path().canonicalize().unwrap().to_string_lossy().into_owned();
    let anna_id = anna.id().to_string();
    let url = format!("/contacts/{anna_id}/share");

    // 1. Which folder: from the conversation's head, through the folders window.
    let (_, talk) = page(&ben, &format!("/contacts/{anna_id}")).await;
    assert!(talk.contains(&format!(r#"href="/contacts/{anna_id}/folders">{}</a>"#, text::FOLDERS)), "{talk}");
    let (_, window) = page(&ben, &format!("/contacts/{anna_id}/folders")).await;
    assert!(window.contains("folders?mode=share"), "{window}");
    let (_, html) = page(&ben, &url).await;
    assert!(html.contains(&esc(&text::which_folder("Anna"))) && html.contains(text::CHOOSE_A_FOLDER), "{html}");
    let html = press(&ben, &html, "choose", &[]).await;
    // It opens at the home folder, which cannot be shared: the reason, and no button.
    let home = klopf::daemon::grants::forbidden_sentence(klopf::daemon::grants::Forbidden::Home);
    assert!(html.contains(&esc(home)) && !html.contains(text::USE_THIS_FOLDER), "the chooser opens: {html}");
    // In the temporary folder, as if opened, the button is there.
    let up = klopf::daemon::settings::home_dir().unwrap().canonicalize().unwrap();
    let up = format!("open:{}", up.parent().unwrap().display());
    let html = press(&ben, &html, &up, &[("op", &format!("open:{path}"))]).await;
    assert!(html.contains(text::USE_THIS_FOLDER), "{html}");
    let html = press(&ben, &html, "use", &[("browse", &path)]).await;
    assert!(html.contains(r#"<span class="folder-card__where">2 files · "#), "the folder as the answer: {html}");

    // 2. For how long: 30 days, and when that is.
    assert!(html.contains(text::FOR_HOW_LONG));
    let html = press(&ben, &html, "until:30", &[]).await;
    let last = (chrono::Local::now().date_naive() + chrono::Days::new(30)).format("%-d %B %Y").to_string();
    assert!(html.contains(&esc(&text::until_day_reminds(&last))), "{html}");

    // 3. What asks first: the files of the folder, ticked.
    let html = press(&ben, &html, "asks:pick", &[]).await;
    assert!(html.contains(text::TICK_WHAT_ASKS), "{html}");
    assert!(html.contains(r#"<bdi class="path">private / bank-2026.pdf</bdi>"#), "{html}");
    let i = html
        .split(r#"<input type="checkbox" name="tick_"#)
        .skip(1)
        .position(|p| p.contains(r#"value="private/bank-2026.pdf""#))
        .unwrap();
    let html = press(&ben, &html, "picked", &[(&format!("tick_{i}"), "private/bank-2026.pdf")]).await;

    // 4. Who shares: Ben has an agent, so Ben is asked; "You" is the first choice.
    assert!(html.contains(&esc(&text::who_shares("Anna"))), "{html}");
    assert!(html.contains(&format!(r#"value="agent:_person">{}</button>"#, text::SHARER_YOU)), "{html}");
    let html = press(&ben, &html, "agent:books", &[]).await;

    // The summary; nothing is stored before "Share".
    assert!(html.contains(text::READY_TO_SHARE), "{html}");
    assert!(html.contains("<bdi>private / bank-2026.pdf</bdi>") && html.contains(&esc(&last)), "{html}");
    assert!(html.contains(text::EVERY_READ_RECEIPT) && html.contains(text::START_OVER));
    let given = |d: &TestDaemon| d.shared().store.grants(GrantDirection::Given, None).unwrap();
    assert!(given(&ben).is_empty(), "nothing is stored before Share");

    // Share: back in the conversation, with Klopf's answer.
    let html = press(&ben, &html, "share", &[]).await;
    assert!(html.contains(r#"<div class="bubble bubble--you">Share</div>"#), "{html}");
    assert!(html.contains(&esc(&text::shared_folder("Anna"))), "{html}");
    let grants = given(&ben);
    assert_eq!(grants.len(), 1);
    let g = &grants[0];
    assert_eq!(g.peer_agent, "*", "with Anna: all of Anna's agents");
    let ex = g.exceptions.clone().unwrap();
    assert_eq!(ex.len(), 1);
    assert_eq!((ex[0].path.as_str(), ex[0].mode), ("private/bank-2026.pdf", ExceptionMode::Ask));
    let ends = chrono::DateTime::parse_from_rfc3339(g.expires_at.as_deref().unwrap()).unwrap();
    assert_eq!(
        ends.with_timezone(&chrono::Local).date_naive(),
        chrono::Local::now().date_naive() + chrono::Days::new(30)
    );

    // Anna's read of the file that asks first waits for Ben; the other one does not.
    let received = |d: &TestDaemon| d.shared().store.grants(GrantDirection::Received, None).unwrap();
    assert!(eventually(5, || received(&anna).len() == 1).await, "Anna's Klopf learns of it");
    let r = received(&anna).remove(0);
    let t = Target { contact: ben.id(), from: "tax", to: "books", grant: &r.id, deadline: None };
    let ask = documents::read(anna.shared(), &t, &new_id(), "private/bank-2026.pdf", u64::MAX).await;
    assert!(matches!(ask, Ok(Read::NeedsApproval)), "{ask:?}");
}

#[tokio::test]
async fn start_over_and_a_date_that_has_passed() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    let folder = tempfile::Builder::new().prefix("docs").tempdir().unwrap();
    let path = folder.path().canonicalize().unwrap().to_string_lossy().into_owned();
    let t = api_token(&ben);
    let url = format!("/contacts/{}/share", anna.id());
    let base = [("token", t.as_str()), ("guide", "1"), ("folder", path.as_str())];

    let mut f = base.to_vec();
    f.extend([("op", "until:date")]);
    let (_, html) = post_form(&ben, &url, &f).await;
    assert!(html.contains(r#"type="date""#) && html.contains(text::THE_LAST_DAY), "{html}");
    let mut f = base.to_vec();
    f.extend([("op", "date"), ("date", "2020-01-01")]);
    let (_, html) = post_form(&ben, &url, &f).await;
    assert!(html.contains("That date has passed."), "{html}");

    // An empty folder: nothing to tick, a path can be typed.
    let mut f = base.to_vec();
    f.extend([("until", "90"), ("op", "asks:pick")]);
    let (_, html) = post_form(&ben, &url, &f).await;
    assert!(html.contains(text::NO_FILES_TO_TICK) && html.contains(text::TYPE_A_PATH), "{html}");
    let mut f = base.to_vec();
    f.extend([("until", "90"), ("agent", "_person"), ("op", "picked"), ("typed", "/later/plan.pdf")]);
    let (_, html) = post_form(&ben, &url, &f).await;
    assert!(html.contains("<bdi>later / plan.pdf</bdi>"), "a typed path, without its leading slash: {html}");
    assert!(html.contains(&format!(r#"<a class="pill" href="{url}">{}</a>"#, text::START_OVER)));
    let (_, again) = page(&ben, &url).await;
    assert!(again.contains(text::CHOOSE_A_FOLDER) && !again.contains(text::READY_TO_SHARE));
    assert!(ben.shared().store.grants(GrantDirection::Given, None).unwrap().is_empty());

    // With two agents, Ben picks one; the summary names it and that sharing shows it.
    agents::add(ben.shared(), "tax", "Tax").unwrap().unwrap();
    let mut f = base.to_vec();
    f.extend([("until", "90"), ("op", "asks:none")]);
    let (_, html) = post_form(&ben, &url, &f).await;
    for op in ["agent:_person", "agent:books", "agent:tax"] {
        assert!(html.contains(&format!(r#"value="{op}""#)), "{op}: {html}");
    }
    assert!(!html.contains(text::READY_TO_SHARE), "nothing to share before the choice");
    let html = press(&ben, &html, "agent:tax", &[]).await;
    assert!(html.contains(text::SUMMARY_THROUGH) && html.contains(&esc(&text::agent_hidden_from("tax", "Anna"))));
    let html = press(&ben, &html, "share", &[]).await;
    assert!(html.contains(&esc(&text::shared_folder("Anna"))), "{html}");
    let g = ben.shared().store.grants(GrantDirection::Given, None).unwrap().remove(0);
    assert_eq!((g.own_agent.as_str(), g.peer_agent.as_str()), ("tax", "*"));
}

#[tokio::test]
async fn without_agents_the_person_shares_and_the_contact_fetches_directly() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();
    let folder = tempfile::Builder::new().prefix("Receipts").tempdir().unwrap();
    std::fs::write(folder.path().join("a.pdf"), b"%PDF-1.4\n%%EOF\n").unwrap();
    let path = folder.path().canonicalize().unwrap().to_string_lossy().into_owned();
    let t = api_token(&ben);
    let url = format!("/contacts/{}/share", anna.id());

    // No question who shares: Ben has no agent, so Ben does.
    let f = [("token", t.as_str()), ("guide", "1"), ("folder", path.as_str()), ("until", "30"), ("op", "asks:none")];
    let (_, html) = post_form(&ben, &url, &f).await;
    assert!(!html.contains(&esc(&text::who_shares("Anna"))), "{html}");
    assert!(html.contains(text::READY_TO_SHARE) && !html.contains(text::SUMMARY_THROUGH), "{html}");
    press(&ben, &html, "share", &[]).await;
    let g = ben.shared().store.grants(GrantDirection::Given, None).unwrap().remove(0);
    assert_eq!(g.own_agent, "_person");

    // Anna's agent finds it under Ben's name alone, lists it and fetches the file.
    let received = |d: &TestDaemon| d.shared().store.grants(GrantDirection::Received, None).unwrap();
    assert!(eventually(5, || received(&anna).len() == 1).await, "Anna's Klopf learns of it");
    let (status, shares) = api(&anna, reqwest::Method::GET, "/shares?agent=tax", None).await;
    assert_eq!(status, StatusCode::OK, "{shares}");
    assert_eq!(shares["received"][0]["from"], "ben", "{shares}");
    let label = g.label.clone();
    let body = serde_json::json!({"agent": "tax", "from": "ben", "share": label, "path": ""});
    let (status, list) = api(&anna, reqwest::Method::POST, "/list", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list.to_string().contains("a.pdf"), "{list}");
    let body = serde_json::json!({"agent": "tax", "from": "ben", "share": label, "path": "a.pdf"});
    let (status, fetch) = api(&anna, reqwest::Method::POST, "/fetches", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{fetch}");
    let local = fetch["path"].as_str().unwrap_or_else(|| panic!("{fetch}"));
    assert!(local.ends_with(&format!("/{label}/a.pdf")) && !local.contains("_person"), "{local}");
    assert!(std::path::Path::new(local).is_file());
}

#[tokio::test]
async fn an_invite_with_its_pin_links_two_computers_on_one_page_each() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");

    // Ben: the question, then "I invite someone": the invite once, the PIN, the waiting line.
    let (_, html) = page(&ben, "/link").await;
    assert!(html.contains(&esc(text::LINK_WHO_HAS)) && html.contains(r#"href="/link?have=1""#), "{html}");
    let (status, html) = post_form(&ben, "/link/invite", &[("token", &api_token(&ben))]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(text::LINK_STEP_1) && html.contains(text::LINK_STEP_2) && html.contains(text::LINK_WAITING));
    let invite = between(&html, r#"data-copy=""#, r#"""#).replace("&amp;", "&");
    // Shown only in the field for copying by hand, which the script hides.
    let outside: String =
        html.split(r#"<details class="by-hand">"#).map(|p| p.split_once("</details>").map_or(p, |(_, r)| r)).collect();
    assert!(!outside.contains(&format!(">{invite}<")), "the invite itself is never shown");
    assert!(
        html.contains(&format!(
            r#"readonly rows="3" aria-label="{}">{}</textarea>"#,
            esc(text::COPY_THE_INVITE),
            esc(&invite)
        )),
        "{html}"
    );
    let pin: String = between(&html, r#"<p class="pin-digits">"#, "<").chars().filter(char::is_ascii_digit).collect();
    assert_eq!(pin.len(), 6);
    let key = between(&html, r#"data-url="/link?invite="#, r#"""#).to_owned();
    let (_, waiting) = page(&ben, &format!("/link?invite={key}")).await;
    assert!(waiting.contains(text::LINK_WAITING) && !waiting.contains(&pin), "the PIN shows once: {waiting}");

    // Anna: "I have an invite", a wrong PIN first, then the right one.
    let (_, form) = page(&anna, "/link?have=1").await;
    assert!(form.contains(text::LINK_PASTE) && form.contains(text::LINK_THREE_TRIES), "{form}");
    let t = api_token(&anna);
    let wrong = if pin == "000000" { "111111" } else { "000000" };
    let (_, html) = post_form(&anna, "/link/have", &[("token", &t), ("target", &invite), ("pin", wrong)]).await;
    assert!(html.contains(text::LINK_PASTE) && html.contains("bubble--warn"), "asked again: {html}");
    assert!(html.contains(&format!(r#"value="{}""#, esc(&invite))), "the invite stays typed");
    let (_, html) = post_form(&anna, "/link/have", &[("token", &t), ("target", &invite), ("pin", &pin)]).await;
    assert!(html.contains(&esc(&text::you_are_linked_with("Ben · Office Mac"))), "{html}");
    assert!(html.contains(&esc(&text::sees_nothing_yet("Ben"))));
    assert_eq!(state_of(&anna, &ben), Some(ContactState::Accepted));
    assert!(contact_of(&anna, &ben).unwrap().verified);

    // Ben's page says so at its next refresh, with the two ways on.
    let ben_side = || ben.shared().store.contact(&anna.id().to_string()).unwrap().is_some_and(|c| c.verified);
    assert!(eventually(5, ben_side).await);
    let (_, html) = page(&ben, &format!("/link?invite={key}")).await;
    assert!(html.contains(&esc(&text::you_are_linked_with("Anna · Laptop"))), "{html}");
    assert!(html.contains(&format!(
        r#"href="/contacts/{}/folders?mode=share">{}</a>"#,
        anna.id(),
        text::SHARE_A_FOLDER
    )));
    assert!(html.contains(text::DONE_FOR_NOW));

    // Not a link at all.
    let (_, html) = post_form(&anna, "/link/have", &[("token", &t), ("target", "hello"), ("pin", "123456")]).await;
    assert!(html.contains(text::NOT_A_LINK));
    let (status, _) = post_form(&anna, "/link/have", &[("target", &invite), ("pin", &pin)]).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a form without the token");
}
