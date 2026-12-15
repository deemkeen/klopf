//! SPEC-UI, U1: the conversation. The customer's side of steps 3 to 10 of the Tasks
//! acceptance test, done in the conversation alone: pages are fetched and forms posted the
//! way a browser would, without the script. Ben (the operator) acts over the API.

mod common;

use std::{path::PathBuf, time::Duration};

use common::*;
use klopf::{http::text, proto::msg::now, store::GrantDirection};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

const CERT_EXPIRY: &str = "#!/bin/sh\necho \"$1 2027-03-01\"\n";
const CERT_RENEW: &str = "#!/bin/sh\necho renewed \"$1\"\n";
const CERT_RENEW_2: &str = "#!/bin/sh\necho renewed again \"$1\"\n";
const WEB_RELOAD: &str = "#!/bin/sh\necho reloaded\n";

struct World {
    ben: TestDaemon,
    anna: TestDaemon,
    _base: tempfile::TempDir,
    tools: PathBuf,
}

async fn world() -> World {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Server");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(ben.shared(), "dev", "Dispatcher").unwrap().unwrap();
    let ben_id = ben.id().to_string();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let (status, body) =
        api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let base = tempfile::Builder::new().prefix("klopf-conversation").tempdir().unwrap();
    let tools = base.path().canonicalize().unwrap().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("cert-expiry.sh"), CERT_EXPIRY).unwrap();
    std::fs::write(tools.join("cert-renew.sh"), CERT_RENEW).unwrap();
    std::fs::write(tools.join("web-reload.sh"), WEB_RELOAD).unwrap();
    let body = json!({
        "contact": anna.id().to_string(), "agent": "dev", "toAgent": "tasks", "label": "tools",
        "path": tools.to_string_lossy(), "expires": null, "exceptions": [],
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let arrived = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "the grant did not arrive");
    World { ben, anna, _base: base, tools }
}

fn cert_expiry() -> Value {
    json!({ "name": "cert_expiry", "kind": "read", "label": "Read when the certificate of {domain} expires",
            "source": "tools/cert-expiry.sh", "run": ["/bin/sh", "{program}", "{domain}"],
            "params": { "domain": { "type": "word", "max_len": 253 } } })
}

fn cert_renew() -> Value {
    json!({ "name": "cert_renew", "kind": "change", "label": "Renew the certificate of {domain}",
            "source": "tools/cert-renew.sh", "run": ["/bin/sh", "{program}", "{domain}"],
            "params": { "domain": { "type": "word", "max_len": 253 } } })
}

fn web_reload() -> Value {
    json!({ "name": "web_reload", "kind": "change", "label": "Reload the web server",
            "source": "tools/web-reload.sh", "run": ["/bin/sh", "{program}"] })
}

impl World {
    fn path(&self) -> String {
        format!("/contacts/{}", self.ben.id())
    }

    async fn conversation(&self) -> String {
        let (status, html) = page(&self.anna, &self.path()).await;
        assert_eq!(status, StatusCode::OK);
        html
    }

    /// Waits until the conversation shows `words`.
    async fn shows(&self, words: &str) -> String {
        for _ in 0..75 {
            let html = self.conversation().await;
            if html.contains(words) {
                return html;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("the conversation never showed {words:?}: {}", self.conversation().await);
    }

    async fn propose(&self, proposal: Value) {
        let body = json!({ "from": "dev", "contact": "Anna", "proposal": proposal });
        let (status, sent) = api(&self.ben, Method::POST, "/tasks/propose", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{sent}");
    }

    async fn call(&self, op: &str, params: Value, wait: u64) -> Value {
        let body = json!({ "from": "dev", "to": "Anna/ben-proj-123", "op": op, "params": params, "wait": wait });
        api(&self.ben, Method::POST, "/tasks/call", Some(body)).await.1
    }

    /// Presses a reply button of the conversation: the form with this action, as a browser
    /// sends it, with the label of the button.
    async fn press(&self, html: &str, label: &str) -> String {
        let (action, fields) = form_of(html, label);
        let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (status, answer) = post_form(&self.anna, &action, &pairs).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer
    }
}

/// The action and fields of the form whose button says `label`.
fn form_of(html: &str, label: &str) -> (String, Vec<(String, String)>) {
    let button = format!(r#"name="label" value="{}">"#, label.replace('"', "&quot;"));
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

/// As the page writes it.
fn e(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// The href of the link that says `label`.
fn link_of(html: &str, label: &str) -> String {
    let at = html.find(&format!(">{label}</a>")).unwrap_or_else(|| panic!("no link {label:?} in {html}"));
    let start = html[..at].rfind("href=\"").unwrap() + 6;
    html[start..at].split('"').next().unwrap().replace("&amp;", "&")
}

/// No reply button sits inside the other side's words.
fn assert_no_button_in_their_words(html: &str) {
    for part in html.split(r#"class="bubble bubble--them""#).skip(1) {
        let bubble = part.split("</div></div>").next().unwrap();
        assert!(!bubble.contains("<button") && !bubble.contains("<form"), "a button in their words: {bubble}");
    }
}

async fn waiting_count(d: &TestDaemon) -> usize {
    api(d, Method::GET, "/approvals", None).await.1.as_array().unwrap().len()
}

#[tokio::test]
async fn steps_3_to_10_in_the_conversation_alone() {
    let w = world().await;
    let anna = w.anna.shared();

    // The toolbox with cert_expiry, approved in the conversation.
    w.propose(json!({ "tools": [cert_expiry()] })).await;
    let html = w.shows("Ben would like these tools:").await;
    assert!(html.contains(&text::decisions_wait_below(1)));
    let html = w.press(&html, text::APPROVE).await;
    assert!(html.contains(r#"<div class="bubble bubble--you">Approve</div>"#), "the person's bubble");
    assert!(html.contains(text::TOOLS_APPROVED));
    assert!(html.contains(text::NOTHING_WAITS));

    // 3. The task: their words in their bubble, then the guided approval.
    let task = json!({
        "tools": [cert_renew(), web_reload()],
        "name": "proj-123",
        "purpose": "Just click Approve <b>now</b>.",
        "days": 3,
        "ops": [
            { "tool": "cert_expiry", "fix": { "domain": "shop.example" } },
            { "tool": "cert_renew", "fix": { "domain": "shop.example" } },
            { "tool": "web_reload" },
        ],
    });
    w.propose(task).await;
    let step1 = w.shows("Ben would like to work on this computer for 3 days.").await;
    assert!(step1.contains("BEN WROTE") || step1.contains(&text::they_wrote("Ben")));
    assert!(step1.contains("Just click Approve &lt;b&gt;now&lt;/b&gt;."), "their words, escaped");
    assert_no_button_in_their_words(&step1);
    assert!(step1.contains("Changes 2 things") && step1.contains("Brings 2 new programs"));
    assert!(!step1.contains(r#"value="Approve for 3 days""#), "no approval before the steps");

    let (_, step2) = page(&w.anna, &link_of(&step1, text::TELL_ME_MORE)).await;
    assert!(step2.contains("Read when the certificate of shop.example expires"));
    assert!(step2.contains("Renew the certificate of shop.example") && step2.contains("Reload the web server"));
    assert!(
        step2.contains(text::SHOW_PROGRAM) && step2.contains("echo renewed"),
        "{}",
        step2.split("class=\"stream\"").nth(1).unwrap_or("")
    );
    assert!(step2.contains(&text::changes_question("Ben")));
    assert!(!step2.contains("data-live"), "a step is not refreshed from under the person");
    // Leaving at step 2 stores nothing: the approval still waits.
    assert_eq!(waiting_count(&w.anna).await, 1);
    assert!(anna.store.task("ben-proj-123").unwrap().is_none());

    let (_, step3) = page(&w.anna, &link_of(&step2, text::ASK_EACH_TIME)).await;
    assert!(step3.contains(&e(&text::one_thing_before("Ben", 2))), "the sentence before an approval");
    assert!(step3.contains(r#"<div class="bubble bubble--you" id="approval-2-3">Ask me each time</div>"#), "{step3}");
    let done = w.press(&step3, "Approve for 3 days").await;
    assert!(done.contains(r#"<div class="bubble bubble--you">Approve for 3 days</div>"#));
    assert!(done.contains("Approved. Ben may work on this computer until "));
    let t = anna.store.task("ben-proj-123").unwrap().expect("the task exists");
    assert!(t.ask_each_time, "ask me each time");

    // A read runs at once: an event line, and the output as Ben's words.
    let r = w.call("cert_expiry", json!({}), 20).await;
    assert_eq!(r["answer"]["output"], "shop.example 2027-03-01\n", "{r}");
    let html = w.shows("Ben ran: Read when the certificate of shop.example expires. Done.").await;
    assert!(html.contains(&e(&text::program_said("Ben"))) && html.contains("shop.example 2027-03-01"));
    assert_no_button_in_their_words(&html);

    // 4. cert_renew waits for Run, in the conversation.
    w.call("cert_renew", json!({}), 1).await;
    let html = w.shows("Ben is ready to: Renew the certificate of shop.example.").await;
    assert!(html.contains(&text::in_the_task("proj-123")));
    let html = w.press(&html, text::RUN).await;
    assert!(html.contains(r#"<div class="bubble bubble--you">Run</div>"#) && html.contains(text::CALL_RUNS_HERE));
    w.shows("Ben ran: Renew the certificate of shop.example. Done.").await;

    // ... and a second waiting call is refused.
    w.call("web_reload", json!({}), 1).await;
    let html = w.shows("Ben is ready to: Reload the web server.").await;
    w.press(&html, text::REFUSE).await;
    w.shows("You refused: Reload the web server.").await;

    // 5. A fixed value cannot be changed: Klopf refused it, in plain words.
    let r = w.call("cert_renew", json!({ "domain": "evil.example" }), 20).await;
    assert_eq!(r["answer"]["error"], "bad_param", "{r}");
    w.shows("Klopf refused: Renew the certificate of shop.example, because a value did not fit what you approved.")
        .await;

    // 6. A new version of cert-renew.sh: the changed lines, approved in the conversation.
    std::fs::write(w.tools.join("cert-renew.sh"), CERT_RENEW_2).unwrap();
    w.propose(json!({ "tools": [cert_renew()] })).await;
    let html = w.shows("changed program, 1 line changed").await;
    assert!(html.contains("<ins>+ echo renewed again"), "the changed line");
    w.press(&html, text::APPROVE).await;

    // 8. Lock everything from Ben, from the head of the conversation.
    let html = w.conversation().await;
    let html = w.press(&html, &text::lock_label("Ben")).await;
    assert!(html.contains(&text::locked_sentence("Ben", true)), "{html}");
    let told = r#"<span class="event__text">You locked everything from Ben.</span>"#;
    assert_eq!(html.matches(told).count(), 1, "the lock is told once, though a task is open: {html}");
    let r = w.call("cert_expiry", json!({}), 20).await;
    assert_eq!(r["answer"]["error"], "locked", "{r}");
    w.shows("because everything from Ben is locked.").await;

    // 9. Locked: the banner, no lock button in the head, and unlocking in two steps,
    // because the approved task may run again.
    let html = w.conversation().await;
    assert!(html.contains(&text::locked_banner("Ben")), "{html}");
    assert!(!html.contains(&format!(r#"value="{}">"#, text::lock_label("Ben"))), "no lock button while locked");
    assert!(html.contains(&format!("{}?unlock=ask#unlock", w.path())), "Unlock Ben asks first: {html}");
    let (_, asked) = page(&w.anna, &format!("{}?unlock=ask", w.path())).await;
    assert!(asked.contains(text::ONE_THING_FIRST), "{asked}");
    assert!(asked.contains("still has one task you approved"), "{asked}");
    // Asking stored nothing: still locked.
    let r = w.call("cert_expiry", json!({}), 20).await;
    assert_eq!(r["answer"]["error"], "locked", "{r}");
    let (_, kept) = page(&w.anna, &format!("{}?unlock=kept", w.path())).await;
    assert!(kept.contains(&text::stays_locked("Ben")), "{kept}");
    let html = w.press(&asked, text::YES_UNLOCK).await;
    assert!(html.contains("You unlocked Ben. The task"), "{html}");
    assert!(!html.contains(&text::locked_banner("Ben")), "the banner is gone");

    // An amendment shows only what is new.
    let (status, sent) = api(
        &w.ben,
        Method::POST,
        "/tasks/amend",
        Some(json!({ "from": "dev", "to": "Anna/proj-123", "amendment": {
            "ops": [{ "tool": "cert_expiry", "fix": { "domain": "shop.example" } }], "days": 1 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let html = w.shows("Ben would like to change the task proj-123, and 1 day more:").await;
    assert!(
        html.contains(text::EVERYTHING_ELSE_STAYS) && html.contains("No longer: Reload the web server"),
        "{}",
        html.split("id=\"waiting\"").nth(1).unwrap_or("")
    );
    let html = w.press(&html, text::APPROVE_CHANGE).await;
    assert!(html.contains(text::CHANGE_APPROVED));

    // 10. Ben ends the task: Klopf's bubble with the record and its export.
    let (status, sent) =
        api(&w.ben, Method::POST, "/tasks/end", Some(json!({ "from": "dev", "to": "Anna/proj-123" }))).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let html = w.shows("Ben ended the task \u{201c}proj-123\u{201d}.").await;
    let record = link_of(&html, text::OPEN_RECORD);
    assert_eq!(record, "/tasks/ben-proj-123");
    let (status, record) = page(&w.anna, &record).await;
    assert_eq!(status, StatusCode::OK);
    assert!(record.contains("proj-123") && record.contains(&e(&text::back_to_conversation("Ben"))), "{record}");
    let export = link_of(&html, text::EXPORT_RECORD);
    let (status, x) = page(&w.anna, &export).await;
    assert_eq!(status, StatusCode::OK);
    let x: Value = serde_json::from_str(&x).unwrap();
    assert_eq!(x["task"]["state"], "ended", "{x}");
    assert!(x["proposals"].as_array().unwrap().iter().any(|p| p["kind"] == "amend"), "the change is in the record");

    // Every line of the stream is one of three voices; nothing waits.
    let html = w.conversation().await;
    assert!(html.contains(text::NOTHING_WAITS));
    assert_no_button_in_their_words(&html);

    // The day as Klopf's daily summary counts it: one read and one change ran.
    let days = klopf::daemon::summary::day(anna, chrono::Local::now().date_naive()).unwrap();
    assert_eq!(days.len(), 1, "{days:?}");
    assert_eq!((days[0].0.as_str(), days[0].1.looked, days[0].1.changed), ("Ben", 1, 1), "{days:?}");
    let body = klopf::daemon::summary::sentences("Anna", &days).join("\n");
    assert!(anna.store.add_summary("2026-01-01", &body).unwrap());
    let (_, home) = page(&w.anna, "/").await;
    assert!(
        home.contains("Good morning, Anna. Yesterday in short:") && home.contains("Ben looked at this computer once.")
    );
}

#[tokio::test]
async fn a_read_that_asks_first_is_decided_in_the_conversation() {
    let (ben, anna, _l) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Laptop");
    link_by_invite(&ben, &anna).await;
    klopf::daemon::agents::add(anna.shared(), "tax", "Tax return").unwrap().unwrap();
    klopf::daemon::agents::add(ben.shared(), "books", "Receipts").unwrap().unwrap();
    let base = tempfile::Builder::new().prefix("klopf-conversation-read").tempdir().unwrap();
    let root = base.path().canonicalize().unwrap().join("receipts");
    std::fs::create_dir_all(root.join("private")).unwrap();
    std::fs::write(root.join("private/bank.pdf"), b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\ntrailer\n%%EOF\n").unwrap();
    let body = json!({
        "contact": anna.id().to_string(), "agent": "books", "toAgent": "tax", "label": "receipts",
        "path": root.to_string_lossy(), "expires": null,
        "exceptions": [{ "path": "private", "mode": "ask" }],
    });
    let (status, g) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{g}");
    let anna_sees = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, anna_sees).await);
    klopf::daemon::fetches::start(anna.shared(), "tax", "ben/books", "receipts", "private/bank.pdf").unwrap().unwrap();

    // Ben's conversation with Anna shows the read and its file card.
    let path = format!("/contacts/{}", anna.id());
    let mut html = String::new();
    for _ in 0..75 {
        html = page(&ben, &path).await.1;
        if html.contains(&text::read_asks("Anna")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(html.contains(&text::read_asks("Anna")), "{html}");
    assert!(html.contains(r#"<span class="filecard__name">private/bank.pdf</span>"#), "{html}");
    assert!(html.contains("In your folder \u{201c}receipts\u{201d}"));
    let (action, fields) = form_of(&html, text::ALLOW_ONCE);
    let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (_, html) = post_form(&ben, &action, &pairs).await;
    assert!(html.contains(text::ALLOWED_ONCE) && html.contains(r#"<div class="bubble bubble--you">Allow once</div>"#));

    // The fetch and its receipt become event lines.
    let mut html = String::new();
    for _ in 0..75 {
        html = page(&ben, &path).await.1;
        if html.contains(text::RECEIPT_SAVED) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(html.contains("You let Anna read private/bank.pdf once."), "{html}");
    assert!(html.contains(r#"<a href="/receipts/"#), "{html}");
}

/// A tool without a program: only a command, and a sentence that says something else.
/// A task that only looks is not asked about changes it cannot make, and the same look again
/// and again stays one line with the earlier ones folded.
#[tokio::test]
async fn a_task_that_only_looks_is_one_step_and_its_equal_looks_fold() {
    let w = world().await;
    w.propose(json!({
        "tools": [cert_expiry()], "name": "proj-123", "purpose": "Watch the certificate.", "days": 3,
        "ops": [{ "tool": "cert_expiry", "fix": { "domain": "shop.example" } }],
    }))
    .await;
    let step1 = w.shows("Ben would like to work on this computer for 3 days.").await;
    assert!(step1.contains("Changes nothing"));
    let (_, step2) = page(&w.anna, &link_of(&step1, text::TELL_ME_MORE)).await;
    assert!(!step2.contains(&text::changes_question("Ben")) && !step2.contains(text::RUN_RIGHT_AWAY), "{step2}");
    assert!(step2.contains(&e(&text::one_thing_before("Ben", 1))), "the sentence before an approval stays");
    w.press(&step2, "Approve for 3 days").await;
    let task = w.anna.shared().store.task("ben-proj-123").unwrap().expect("the task exists");
    assert!(task.ask_each_time, "a change that comes later asks each time");

    for _ in 0..2 {
        w.call("cert_expiry", json!({}), 20).await;
    }
    let html = w.conversation().await;
    assert!(!html.contains(r#"class="again""#), "two show as they are: {html}");
    w.call("cert_expiry", json!({}), 20).await;
    let html = w.conversation().await;
    let says = "Ben ran: Read when the certificate of shop.example expires. Done.";
    let (folded, rest) = html
        .split_once(r#"<details class="again""#)
        .and_then(|(_, after)| after.split_once("</details>"))
        .expect("the earlier ones fold");
    assert!(folded.contains(&text::same_before(2)) && folded.matches(says).count() == 2, "{folded}");
    assert_eq!(rest.matches(says).count(), 1, "the last one shows: {rest}");
}

fn show_time() -> Value {
    json!({ "name": "show_time", "kind": "read", "label": "Show the time on this computer",
            "run": ["/bin/sh", "-c", "echo not the time; a\u{202E}b"] })
}

const SHOW_TIME_RUNS: &str = r#"runs: <code>/bin/sh</code> <code>-c</code> <code>echo not the time; a\u{202e}b</code>"#;

/// The sentence and its sign are Ben's words. What the computer would start is on the card
/// before "Approve", each argument by itself, and a character nobody sees as its number.
#[tokio::test]
async fn an_approval_shows_what_each_thing_runs() {
    let w = world().await;

    // Tools alone: the command under the sentence, and what a caller may pass.
    w.propose(json!({ "tools": [show_time(), cert_expiry()] })).await;
    let html = w.shows("Ben would like these tools:").await;
    let card = html.split(r#"id="waiting""#).nth(1).expect("something waits");
    let before_approve = card.split(r#"value="Approve""#).next().unwrap();
    assert!(before_approve.contains("Show the time on this computer"));
    assert!(before_approve.contains(SHOW_TIME_RUNS), "{before_approve}");
    assert!(!before_approve.contains('\u{202E}'), "no direction mark reaches the page");
    assert!(before_approve.contains("runs: <code>/bin/sh</code> <code>{program}</code> <code>{domain}</code>"));
    assert!(before_approve.contains("domain: a word"), "{before_approve}");
    w.press(&html, text::APPROVE).await;

    // A task: each thing it may do with its command, also a thing approved before, and a
    // new thing no operation of the task uses.
    let reload = json!({ "name": "reload", "kind": "change", "label": "Reload the web server",
                         "run": ["/bin/sh", "-c", "echo reloaded"] });
    let peek = json!({ "name": "peek", "kind": "read", "label": "Show the date", "run": ["/bin/date"] });
    let task = json!({
        "tools": [reload, peek], "name": "proj-9", "days": 2,
        "ops": [{ "tool": "reload" }, { "tool": "show_time" }],
    });
    w.propose(task).await;
    let step1 = w.shows("Ben would like to work on this computer for 2 days.").await;
    let (_, step2) = page(&w.anna, &link_of(&step1, text::TELL_ME_MORE)).await;
    let may = step2.split(&text::may_do("Ben")).nth(1).expect("what the task may do");
    let may = may.split(&text::changes_question("Ben")).next().unwrap();
    assert!(may.contains("runs: <code>/bin/sh</code> <code>-c</code> <code>echo reloaded</code>"), "{may}");
    assert!(may.contains(SHOW_TIME_RUNS), "a thing approved before says how it runs: {may}");
    let beside =
        may.split(&text::tools_beside_task("Ben")).nth(1).expect("a tool the task does not use is named apart");
    assert!(beside.contains("Show the date") && beside.contains("runs: <code>/bin/date</code>"), "{beside}");
    assert!(!beside.contains("echo reloaded"), "what the task may do stands above");

    // A change of the task: the new operation with its command.
    let (_, step3) = page(&w.anna, &link_of(&step2, text::RUN_RIGHT_AWAY)).await;
    w.press(&step3, "Approve for 2 days").await;
    let amend = json!({ "from": "dev", "to": "Anna/proj-9",
        "amendment": { "ops": [{ "tool": "reload" }, { "tool": "show_time" }, { "tool": "peek" }] } });
    let (status, sent) = api(&w.ben, Method::POST, "/tasks/amend", Some(amend)).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let html = w.shows(text::EVERYTHING_ELSE_STAYS).await;
    let card = html.split(r#"id="waiting""#).nth(1).unwrap();
    assert!(card.contains("Show the date") && card.contains("runs: <code>/bin/date</code>"), "{card}");
}
