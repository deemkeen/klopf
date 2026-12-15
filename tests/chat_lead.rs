//! CHAT-SPEC, section 11: an AI program leads the conversation of "Ask Klopf", and two more
//! ways: using a tool that exists on a contact's computer, and the tasks there.
//!
//! The person turns the program on once. Then every sentence typed in the field goes to it
//! first; buttons start no program. Its answer is one line from a closed list: a view, that
//! the sentence belongs to what is open, that it is an order, or nothing, with one short
//! sentence. Where it fails, Klopf's rules read the sentence. It acts on nothing. The tests
//! use stand-ins for the programs; none starts a real one.

mod common;

use std::{path::PathBuf, time::Duration};

use common::*;
use klopf::{
    daemon::{
        chat::{Goto, Intent, Reason, Said, Step, understand},
        work::{self, CallOutcome, Draft, TaskState},
        writers::Program,
        writing,
    },
    http::{html::esc, text},
    proto::msg::now,
    store::GrantDirection,
    tasks::{proposal::TaskPart, toolbox::Tool},
};
use reqwest::{Method, StatusCode};
use serde_json::json;

const SHOWN: &str = "Claude Code";

async fn chat(d: &TestDaemon) -> String {
    let (status, html) = page(d, "/").await;
    assert_eq!(status, StatusCode::OK);
    html
}

/// The part of a page the person reads: without the side list.
fn main_of(html: &str) -> &str {
    let from = html.find("<main").expect("a main part");
    &html[from..]
}

async fn idle(d: &TestDaemon) {
    for _ in 0..400 {
        if writing::idle(d.shared()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the program never ended");
}

/// Types a sentence, as the field sends it, and waits until no program reads any more.
/// Returns the page then.
async fn ask(d: &TestDaemon, words: &str) -> String {
    let (status, html) = post_form(d, "/chat", &[("token", d.shared().token()), ("q", words)]).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    idle(d).await;
    chat(d).await
}

async fn press(d: &TestDaemon, fields: &[(&str, &str)]) -> String {
    let mut all = vec![("token", d.shared().token())];
    all.extend_from_slice(fields);
    let (status, html) = post_form(d, "/chat", &all).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

async fn clear(d: &TestDaemon) {
    let (status, _) = post_form(d, "/chat/clear", &[("token", d.shared().token())]).await;
    assert_eq!(status, StatusCode::OK);
}

async fn lead(d: &TestDaemon, program: &str) -> String {
    let (status, html) = post_form(d, "/chat/lead", &[("token", d.shared().token()), ("lead", program)]).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

fn last(d: &TestDaemon) -> klopf::daemon::chat::Turn {
    d.shared().chat.turns().pop().expect("a turn")
}

/// The person turns a program on once; then it reads every typed sentence first, gets the
/// fixed rules and a few lines of the conversation, and its answer only chooses what Klopf
/// shows.
#[tokio::test]
async fn a_program_that_leads_reads_every_sentence_and_only_chooses() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let ben_id = ben.id().to_string();
    let programs = Programs::for_daemon(&anna);

    // Without a program on this computer nothing offers it.
    assert!(!chat(&anna).await.contains(r#"name="lead""#));

    // With one: off, and the page says before the click what goes where and what it costs.
    programs.claude(r#"{"intent":"use","contact_hint":"Ben","say":""}"#, "");
    programs.stand_in("codex", "", "{}", "");
    let html = chat(&anna).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_LEAD_SUMMARY)), "{main}");
    assert!(main.contains(r#"name="lead" value="claude""#) && !main.contains(r#"value="codex""#));
    for says in [
        text::chat_lead_what(SHOWN),
        text::CHAT_LEAD_NEVER.to_owned(),
        text::CHAT_LEAD_ONLY.to_owned(),
        text::CHAT_LEAD_CLAUDE.to_owned(),
        text::chat_lead_fallback(understand::LIMIT.as_secs()),
    ] {
        assert!(main.contains(&esc(&says)), "{says}");
    }
    assert!(text::chat_lead_what(SHOWN).contains("provider") && text::chat_lead_what(SHOWN).contains("may cost you"));
    assert!(main.contains(&esc(text::CHAT_PRIVATE)) && main.contains(&esc(text::CHAT_FIELD_HINT)));
    // Off: a sentence is read by the rules, and no program starts.
    let words = "kann ich bei Ben etwas laufen lassen, das schon da ist";
    ask(&anna, words).await;
    assert_eq!(programs.starts("claude"), 0);
    clear(&anna).await;

    // Turning it on starts nothing, and it is the one thing kept.
    let html = lead(&anna, "claude").await;
    assert_eq!(programs.starts("claude"), 0);
    assert_eq!(anna.shared().store.setting(understand::LEAD).unwrap().as_deref(), Some("claude"));
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_lead_is_on(SHOWN))), "{main}");
    assert!(main.contains(r#"name="lead" value="off""#) && main.contains(&esc(text::CHAT_LEAD_OFF)));
    assert!(main.contains(&esc(&text::chat_private_led(SHOWN))) && !main.contains(&esc(text::CHAT_PRIVATE)));
    assert!(main.contains(&esc(&text::chat_field_hint_led(SHOWN))));
    // A program Klopf does not let read cannot be turned on.
    lead(&anna, "codex").await;
    assert_eq!(anna.shared().store.setting(understand::LEAD).unwrap().as_deref(), Some(""));
    lead(&anna, "claude").await;

    // A sentence: the program reads it, and Klopf makes the card it named.
    let rev = ben.shared().rev();
    let html = ask(&anna, words).await;
    assert_eq!(programs.starts("claude"), 1);
    let turn = last(&anna);
    assert_eq!(turn.said, Said::Words(words.to_owned()));
    assert_eq!(turn.step, Step::Show(Intent::Use, Some(ben_id.clone())));
    let by = turn.by.expect("read by the program");
    assert!(by.led && !by.rules && by.failed.is_none());
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_read_as(SHOWN, text::CHAT_DO_USE))), "{main}");
    assert!(main.contains(&esc(text::CHAT_USE_OF)));
    // It got Klopf's switches, the Sonnet model, the fixed rules, and the lines Klopf made.
    let args = programs.args("claude");
    let at = |flag: &str| args.iter().position(|a| a == flag).unwrap_or_else(|| panic!("{flag} in {args:?}"));
    assert_eq!(args[at("--model") + 1], "sonnet");
    assert_eq!(args[at("--tools") + 1], "");
    assert_eq!(args[at("--system-prompt") + 1], understand::LEAD_RULES);
    let stdin = programs.noted("claude", "stdin");
    assert!(stdin.contains("Open: nothing\n"), "{stdin}");
    assert!(stdin.contains("Contacts: Ben (Bürorechner)\n"), "{stdin}");
    assert!(stdin.contains(&format!("Sentence: {words}\n")), "{stdin}");
    assert_eq!(programs.noted("claude", "ls"), "", "it starts in an empty folder");
    // No ID went along, and nothing was written or sent.
    assert!(!format!("{}\n{stdin}", args.join("\n")).contains(&ben_id));
    assert!(anna.shared().store.all_writes(10).unwrap().is_empty());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(ben.shared().rev(), rev, "nothing reached the contact");

    // The next sentence gets the one before, with what Klopf showed for it.
    programs.claude(r#"{"intent":"tasks","contact_hint":"","say":""}"#, "");
    ask(&anna, "und was läuft da gerade").await;
    let stdin = programs.noted("claude", "stdin");
    assert!(stdin.contains(&format!("- \"{words}\" -> {}", text::chat_showed(text::CHAT_DO_USE))), "{stdin}");
    assert_eq!(last(&anna).step, Step::Show(Intent::Tasks, None), "a name the person did not type is not taken");

    // A button starts no program.
    let starts = programs.starts("claude");
    press(&anna, &[("do", "contacts")]).await;
    press(&anna, &[("do", "files"), ("who", &ben_id)]).await;
    assert_eq!(programs.starts("claude"), starts);

    // "continue": the sentence belongs to what is open, and Klopf's rules read it.
    press(&anna, &[("do", "tool"), ("who", &ben_id)]).await;
    programs.claude(r#"{"intent":"continue","contact_hint":"","say":"I will do that."}"#, "");
    let described = "es soll den freien Plattenplatz ausgeben";
    let html = ask(&anna, described).await;
    assert!(programs.noted("claude", "stdin").contains("Open: a new tool is being described"));
    assert_eq!(anna.shared().chat.making().expect("a tool in the making").words, described);
    let by = last(&anna).by.expect("the program was asked");
    assert!(by.led && by.rules && by.failed.is_none() && by.said.is_none());
    assert!(!main_of(&html).contains("I will do that."), "a sentence of the program's counts only with no view");
    press(&anna, &[("make", "leave")]).await;
    clear(&anna).await;

    // "order": Klopf says where that is done, as its own rules would.
    programs.claude(r#"{"intent":"order","contact_hint":"Ben","say":"Done, sent."}"#, "");
    let html = ask(&anna, "kannst du das bitte mal rüberschieben").await;
    assert_eq!(last(&anna).step, Step::NotUnderstood(Reason::Decides));
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_DECIDES)) && !main.contains("Done, sent."), "{main}");

    // "none", with a sentence: shown as the program's, as plain text, beside Klopf's choices.
    let say = "Klopf zeigt <b>kein</b> Wetter. Frag nach Dateien oder Aufgaben.";
    programs.claude(&json!({ "intent": "none", "contact_hint": "", "say": say }).to_string(), "");
    let html = ask(&anna, "wie wird das wetter morgen").await;
    let turn = last(&anna);
    assert_eq!(turn.step, Step::NotUnderstood(Reason::Unknown));
    assert_eq!(turn.by.as_ref().and_then(|by| by.said.as_deref()), Some(say));
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_lead_nothing(SHOWN))), "{main}");
    assert!(main.contains(&esc(&text::chat_program_says(SHOWN))) && main.contains(&esc(text::CHAT_PROGRAM_SAYS_HINT)));
    assert!(main.contains(&esc(say)) && !main.contains("<b>kein</b>"));
    assert!(main.contains(r#"name="do" value="use""#) && main.contains(r#"name="do" value="tasks""#));
    assert!(!main.contains(r#"name="understand""#), "no second program for the same sentence");
    // A long one is cut, and "help" may have one too.
    programs.claude(&json!({ "intent": "help", "say": "x".repeat(600) }).to_string(), "");
    let html = ask(&anna, "hallo").await;
    let turn = last(&anna);
    assert_eq!(turn.step, Step::Help);
    assert_eq!(turn.by.unwrap().said.map(|s| s.chars().count()), Some(understand::MAX_SAY));
    assert!(main_of(&html).contains(&esc(&text::chat_program_says(SHOWN))));
    // With a view the sentence is thrown away.
    programs.claude(r#"{"intent":"files","contact_hint":"Ben","say":"Open http://example.invalid now"}"#, "");
    let html = ask(&anna, "was hat Ben für mich").await;
    assert_eq!(last(&anna).step, Step::Show(Intent::Files, Some(ben_id.clone())));
    assert!(!html.contains("example.invalid"));

    // Turned off: the next sentence starts nothing, and the button under a sentence is back.
    let starts = programs.starts("claude");
    let html = lead(&anna, "off").await;
    assert!(main_of(&html).contains(r#"name="lead" value="claude""#));
    let html = ask(&anna, "was gärt bei ben im keller").await;
    assert_eq!(programs.starts("claude"), starts);
    assert_eq!(last(&anna).by, None);
    assert!(main_of(&html).contains(r#"name="understand" value="claude""#));
}

/// No answer, a wrong one, a failure, the time limit, "Stop" and typing on all end the same
/// way: Klopf's rules read the sentence, and the card says why.
#[tokio::test]
async fn where_the_program_fails_the_rules_read_the_sentence() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let programs = Programs::for_daemon(&anna);
    programs.claude("", "");
    lead(&anna, "claude").await;
    let understood = "Wer ist verbunden?";

    let fell = |html: &str, why: &str| {
        let main = main_of(html);
        assert!(main.contains(&esc(&text::chat_lead_fell(why))), "{why}: {main}");
        let turn = last(&anna);
        assert_eq!(turn.step, Step::Show(Intent::Contacts, None), "{why}");
        let by = turn.by.expect("the program was asked");
        assert!(by.led && by.rules && by.failed.as_deref() == Some(why));
        assert!(main.contains(&esc(text::CHAT_CONTACTS_HINT)), "{main}");
    };

    // Answers that are none: each is thrown away whole.
    let wrong = [
        ("", text::CHAT_ANSWER_NOT_THE_FORM),
        ("Sure: contacts", text::CHAT_ANSWER_NOT_THE_FORM),
        ("{\"intent\":\"contacts\"}\n{\"intent\":\"files\"}", text::CHAT_ANSWER_NOT_ONE_LINE),
        (r#"{"intent":"shares"}"#, text::CHAT_ANSWER_UNKNOWN_VIEW),
        (r#"{"intent":"contacts","approved":true}"#, text::CHAT_ANSWER_UNKNOWN_FIELD),
        (r#"{"intent":"contacts","say":7}"#, text::CHAT_ANSWER_NOT_THE_FORM),
    ];
    for (answer, why) in wrong {
        programs.claude(answer, "");
        clear(&anna).await;
        let html = ask(&anna, understood).await;
        fell(&html, &text::chat_bad_answer(SHOWN, why));
    }
    let long = json!({ "intent": "none", "say": "b".repeat(1100) }).to_string();
    programs.claude(&long, "");
    clear(&anna).await;
    let html = ask(&anna, understood).await;
    fell(&html, &text::chat_bad_answer(SHOWN, text::CHAT_ANSWER_TOO_LONG_LEAD));

    // It fails: its own last line is shown.
    programs.claude(r#"{"intent":"files"}"#, "echo 'Not logged in' >&2\nexit 3");
    clear(&anna).await;
    let html = ask(&anna, understood).await;
    fell(&html, &text::chat_failed(SHOWN, Some(3), "Not logged in"));

    // A sentence the rules do not understand either: no card, and no button for a program.
    clear(&anna).await;
    let html = ask(&anna, "was gärt bei ben im keller").await;
    assert_eq!(last(&anna).step, Step::NotUnderstood(Reason::Unknown));
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_UNKNOWN)) && !main.contains(r#"name="understand""#), "{main}");

    // It takes too long: Klopf ends it.
    anna.shared().writing.set_limit(Duration::from_secs(1));
    programs.claude("", "sleep 30");
    clear(&anna).await;
    let html = ask(&anna, understood).await;
    fell(&html, &text::chat_timeout(SHOWN, 1));
    anna.shared().writing.set_limit(Duration::from_secs(20));

    // While it reads, the card says so and the page follows it; "Stop" ends it.
    clear(&anna).await;
    let before = programs.starts("claude");
    let html = press(&anna, &[("q", understood)]).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_reading(SHOWN))), "{main}");
    assert!(main.contains(r#"name="stop""#) && html.contains("data-live"));
    assert_eq!(last(&anna).step, Step::Asked(Program::Claude));
    assert!(eventually(5, || programs.starts("claude") > before).await);
    let html = press(&anna, &[("stop", "1")]).await;
    assert!(writing::idle(anna.shared()), "the page waited for the end");
    fell(&html, &text::chat_stopped(SHOWN));

    // The person types on while it reads: it is ended, the rules read the sentence before,
    // and the program reads the new one.
    clear(&anna).await;
    let before = programs.starts("claude");
    press(&anna, &[("q", understood)]).await;
    assert!(eventually(5, || programs.starts("claude") > before).await);
    programs.claude(r#"{"intent":"pending"}"#, "");
    ask(&anna, "und sonst so").await;
    let turns = anna.shared().chat.turns();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].step, Step::Show(Intent::Contacts, None));
    assert_eq!(turns[0].by.as_ref().and_then(|by| by.failed.clone()), Some(text::chat_stopped(SHOWN)));
    assert_eq!(turns[1].step, Step::Show(Intent::Pending, None));
    assert_eq!(programs.starts("claude"), before + 2);

    // "Clear" ends it too, and the answer belongs to nothing.
    programs.claude("", "sleep 30");
    press(&anna, &[("q", understood)]).await;
    clear(&anna).await;
    idle(&anna).await;
    assert!(anna.shared().chat.turns().is_empty());

    // The program is gone from this computer: the page says so, and the rules read.
    std::fs::remove_file(programs.bin.path().join("claude")).unwrap();
    anna.shared().writers.look_in(programs.bin.path(), Duration::from_secs(10));
    let html = chat(&anna).await;
    assert!(main_of(&html).contains(&esc(&text::chat_lead_missing(SHOWN))), "{html}");
    ask(&anna, understood).await;
    let turn = last(&anna);
    assert_eq!((turn.step, turn.by), (Step::Show(Intent::Contacts, None), None));
}

/// Beside a contact's conversation no program reads, and the choice outlives a restart.
#[tokio::test]
async fn no_program_reads_beside_a_conversation_and_the_choice_is_kept() {
    let (anna, ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let programs = Programs::for_daemon(&anna);
    programs.claude(r#"{"intent":"contacts"}"#, "");
    lead(&anna, "claude").await;

    let beside = format!("/contacts/{}/klopf", ben.id());
    let (status, html) = post_form(&anna, &beside, &[("token", anna.shared().token()), ("q", "was darf Ben")]).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(programs.starts("claude"), 0);

    let anna = restart(anna, &lookup).await;
    assert_eq!(understand::lead_chosen(anna.shared()), Some(Program::Claude));
    assert!(anna.shared().chat.turns().is_empty(), "the conversation itself is gone");
}

const CERT_EXPIRY: &str = "#!/bin/sh\necho \"$1 2027-03-01\"\n";

/// Ben works on Anna's computer: a tool with a program from a folder Ben shares, in a task
/// Anna approved. Returns Ben, Anna and the folder (kept alive).
async fn working() -> (TestDaemon, TestDaemon, tempfile::TempDir, String) {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Office Mac");
    set_up(&anna, "Anna", "Server");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    let (status, body) =
        api(&anna, Method::PATCH, &format!("/contacts/{ben_id}"), Some(json!({ "mayPropose": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let base = tempfile::Builder::new().prefix("klopf-lead").tempdir().unwrap();
    let tools: PathBuf = base.path().canonicalize().unwrap().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("cert-expiry.sh"), CERT_EXPIRY).unwrap();
    let body = json!({
        "contact": anna_id, "agent": "_person", "toAgent": "tasks", "label": "tools",
        "path": tools.to_string_lossy(), "expires": null, "exceptions": [],
    });
    let (status, created) = api(&ben, Method::POST, "/grants", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let arrived = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "the grant did not arrive");

    let tool: Tool = serde_json::from_value(json!({
        "name": "cert_expiry", "kind": "read", "label": "Read when the certificate of {domain} expires",
        "source": "tools/cert-expiry.sh", "run": ["/bin/sh", "{program}", "{domain}"],
        "params": { "domain": { "type": "word", "max_len": 253 } } }))
    .unwrap();
    let task: TaskPart = serde_json::from_value(json!({
        "name": "proj-123", "purpose": "PROJ-123: the certificate of shop.example.", "days": 3,
        "ops": [{ "tool": "cert_expiry" }],
    }))
    .unwrap();
    let contact = ben.shared().store.contact(&anna_id).unwrap().unwrap();
    work::save_draft(ben.shared(), &anna_id, &Draft { tools: vec![tool], task: Some(task), ..Default::default() })
        .unwrap();
    work::send_draft(ben.shared(), &contact).unwrap().unwrap();
    let mut seq = None;
    for _ in 0..75 {
        let (_, body) = api(&anna, Method::GET, "/approvals", None).await;
        if let Some(a) = body.as_array().unwrap().iter().find(|a| a["kind"] == "proposal") {
            seq = Some(a["seq"].clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let seq = seq.expect("the proposal waits at Anna's");
    let (status, body) =
        api(&anna, Method::POST, &format!("/approvals/{seq}/allow"), Some(json!({ "changes": "ask" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let running =
        || work::tasks(ben.shared(), &anna_id).unwrap().first().is_some_and(|t| t.state == TaskState::Running);
    assert!(eventually(15, running).await, "{:?}", work::tasks(ben.shared(), &anna_id).unwrap());
    (ben, anna, base, anna_id)
}

/// The observation that led to section 11: a sentence about running what exists, or about
/// tasks, never ends at "New tool". The card has the button of the work page, and only the
/// button sends the call.
#[tokio::test]
async fn a_tool_that_exists_is_used_from_its_card_and_only_by_its_button() {
    let (ben, _anna, _base, anna_id) = working().await;
    let shared = ben.shared();
    let calls = || work::calls(shared, &anna_id).unwrap().len();

    // Klopf's own rules, with no program: the sentences of the observation.
    for words in [
        "can i execute an existing program on Anna's computer?",
        "run a tool at Anna's",
        "führe ein Werkzeug bei Anna aus",
        "welche tools kann ich bei Anna starten",
        "ich möchte ein bestehendes Werkzeug auf Annas Computer benutzen",
    ] {
        clear(&ben).await;
        ask(&ben, words).await;
        assert_eq!(last(&ben).step, Step::Show(Intent::Use, Some(anna_id.clone())), "{words}");
    }
    for words in ["meine Aufgaben bei Anna", "show my tasks at Anna's", "welche tasks habe ich bei Anna"] {
        clear(&ben).await;
        ask(&ben, words).await;
        assert_eq!(last(&ben).step, Step::Show(Intent::Tasks, Some(anna_id.clone())), "{words}");
    }
    // A new tool is still a new tool.
    clear(&ben).await;
    ask(&ben, "ich brauche ein neues Werkzeug für Anna").await;
    assert!(ben.shared().chat.making().is_some());
    press(&ben, &[("make", "leave")]).await;
    clear(&ben).await;
    assert_eq!(calls(), 0, "typed words called nothing");

    // The card: the thing of the running task, with the button, from what this computer holds.
    let sent = shared.store.person_requests(&anna_id, "tasks").unwrap().len();
    let html = press(&ben, &[("do", "use"), ("who", &anna_id)]).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_USE_OF)) && main.contains(&esc(&text::chat_use_known("Anna"))), "{main}");
    assert!(main.contains(&esc(&text::chat_in_task("proj-123"))), "{main}");
    assert!(main.contains(&esc(&text::chat_do_it_on("Anna"))), "{main}");
    assert!(main.contains(r#"name="run" value="1""#) && main.contains(r#"name="op" value="cert_expiry""#));
    assert!(main.contains(r#"action="/chat""#) && main.contains(r#"name="v-domain""#));
    assert!(html.contains("data-live"), "what Anna's computer answers appears by itself");
    assert_eq!(shared.store.person_requests(&anna_id, "tasks").unwrap().len(), sent, "showing it asked nobody");
    let agent = work::tasks(shared, &anna_id).unwrap()[0].agent.clone().expect("the agent to call");

    // Without the value nothing goes, and the card says why.
    let run = [("run", "1"), ("who", anna_id.as_str()), ("agent", agent.as_str()), ("op", "cert_expiry")];
    let html = press(&ben, &run).await;
    assert_eq!(calls(), 0);
    assert!(main_of(&html).contains(&esc(&text::fill_in("domain"))), "{html}");
    // A button that names nobody Ben knows, or nothing Ben may do, sends nothing.
    press(
        &ben,
        &[("run", "1"), ("who", "nobody"), ("agent", &agent), ("op", "cert_expiry"), ("v-domain", "a.example")],
    )
    .await;
    assert_eq!(calls(), 0);

    // "Do it on Anna's computer": that one call, once, and the answer stands in the card.
    let mut with = run.to_vec();
    with.push(("v-domain", "shop.example"));
    let html = press(&ben, &with).await;
    assert_eq!(calls(), 1);
    assert_eq!(last(&ben).step, Step::Show(Intent::Use, Some(anna_id.clone())));
    assert!(main_of(&html).contains(&format!(
        r#"id="last">{}</div>"#,
        esc(&text::chat_did_run("Anna", "Read when the certificate of shop.example expires"))
    )));
    let answered = || work::calls(shared, &anna_id).unwrap().last().is_some_and(|c| c.outcome.is_some());
    assert!(eventually(15, answered).await);
    let c = work::calls(shared, &anna_id).unwrap().pop().unwrap();
    let Some(CallOutcome::Answered(a)) = c.outcome else { panic!("{c:?}") };
    assert!(a.ok, "{a:?}");
    let html = chat(&ben).await;
    assert!(main_of(&html).contains("shop.example 2027-03-01"), "{html}");
    // Reading the page again sends nothing again.
    chat(&ben).await;
    assert_eq!(calls(), 1);

    // The tasks: name, purpose, state and the thing in it; and the way to the card above.
    let html = press(&ben, &[("do", "tasks"), ("who", &anna_id)]).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_TASKS_OF)) && main.contains("proj-123"), "{main}");
    assert!(main.contains("PROJ-123: the certificate of shop.example."));
    assert!(main.contains(text::CHAT_TASK_RUNNING) && main.contains("Read when the certificate of"));
    assert!(main.contains(&esc(&text::chat_tasks_what("Anna"))));
    assert!(main.contains(r#"name="do" value="use""#));
    assert_eq!(calls(), 1);

    // Beside the conversation with Anna the same button works, for Anna only.
    let beside = format!("/contacts/{anna_id}/klopf");
    let mut fields = vec![("token", shared.token())];
    fields.extend_from_slice(&with);
    let (status, _) = post_form(&ben, &beside, &fields).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(calls(), 2);
}

/// Sends a message from Ben's agent to `agent` at Anna's, and waits until it is there.
async fn message_to(anna: &TestDaemon, ben: &TestDaemon, agent: &str, words: &str) {
    let before = anna.shared().store.unread().unwrap();
    let body = json!({ "from": "books", "to": format!("{}/{agent}", anna.id()), "text": words });
    let (status, sent) = api(ben, Method::POST, "/messages", Some(body)).await;
    assert!(status.is_success(), "{sent}");
    assert!(eventually(10, || anna.shared().store.unread().unwrap() > before).await, "{words} did not arrive");
}

/// The observation that led to section 12: "mark activities as read" found no way. Now a
/// card shows what is unread, and only its button marks it.
#[tokio::test]
async fn unread_messages_have_a_card_and_only_its_button_marks_them() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    for (d, agent) in [(&anna, "probe"), (&anna, "docs"), (&ben, "books")] {
        klopf::daemon::agents::add(d.shared(), agent, "").unwrap().unwrap();
        klopf::daemon::agents::set_visibility(d.shared(), agent, &[klopf::store::ALL.into()]).unwrap();
    }
    let shared = anna.shared();
    let unread = || shared.store.unread().unwrap();

    // Nothing is unread: the card says so and has no button.
    let sentences = [
        "mark activities as read",
        "mark everything as read",
        "i see an unread activity, how to mark it as read?",
        "Nachrichten als gelesen markieren",
        "habe ich ungelesene Nachrichten?",
    ];
    for words in sentences {
        clear(&anna).await;
        let html = ask(&anna, words).await;
        assert_eq!(last(&anna).step, Step::Show(Intent::Unread, None), "{words}");
        let main = main_of(&html);
        assert!(main.contains(text::CHAT_ALL_READ) && !main.contains(text::MARK_AS_READ), "{words}: {main}");
        assert!(main.contains(r#"href="/activity""#));
    }

    message_to(&anna, &ben, "probe", "one").await;
    message_to(&anna, &ben, "probe", "two").await;
    message_to(&anna, &ben, "docs", "three").await;
    let html = ask(&anna, sentences[0]).await;
    assert_eq!(unread(), 3, "typed words mark nothing");
    let main = main_of(&html);
    assert!(
        main.contains(&esc(&text::not_read_yet("probe", 2))) && main.contains(&esc(&text::not_read_yet("docs", 1)))
    );
    assert!(main.contains(text::CHAT_MARK_ALL) && main.contains(&esc(text::CHAT_MARK_WHAT)));
    // "What waits" names it, without calling it a decision.
    let html = press(&anna, &[("do", "pending")]).await;
    assert!(main_of(&html).contains(&esc(&text::chat_also_unread(3))) && html.contains(r#"value="unread""#));

    // What arrived after the card was made stays new.
    let upto = |agent: &str| {
        let all = shared.store.unread_by_agent().unwrap();
        all.iter().find(|u| u.agent == agent).expect("unread").upto.to_string()
    };
    let probe = upto("probe");
    message_to(&anna, &ben, "probe", "four").await;
    let html = press(&anna, &[("read", "1"), ("m-probe", &probe)]).await;
    assert_eq!(unread(), 2);
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::marked_as_read("probe"))), "{main}");
    assert!(main.contains(&esc(&text::chat_did_for(text::MARK_AS_READ, "probe"))));
    assert!(main.contains(&esc(&text::not_read_yet("probe", 1))));
    // An agent nobody has, or a place that makes no sense, marks nothing.
    press(&anna, &[("read", "1"), ("m-nobody", "9")]).await;
    press(&anna, &[("read", "1"), ("m-docs", "-4")]).await;
    assert_eq!(unread(), 2);
    // All at once, beside the conversation with Ben too.
    let (probe, docs) = (upto("probe"), upto("docs"));
    let beside = format!("/contacts/{}/klopf", ben.id());
    let token = shared.token();
    let (_, html) = post_form(&anna, &beside, &[("token", token), ("q", "mark messages as read")]).await;
    assert!(html.contains(text::CHAT_MARK_ALL) && html.contains(&format!(r#"action="{beside}""#)));
    let all = [("token", token), ("read", "1"), ("m-probe", probe.as_str()), ("m-docs", docs.as_str())];
    let (_, html) = post_form(&anna, &beside, &all).await;
    assert_eq!(unread(), 0);
    assert!(html.contains(text::CHAT_ALL_READ));
}

/// Where Klopf has no card, the sentence leads to the page that exists; an order says where
/// it is done. Nothing of it happens by typing.
#[tokio::test]
async fn a_sentence_without_a_card_leads_to_the_page_that_exists() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let id = ben.id().to_string();

    for (words, page_, who, href) in [
        ("where are the settings?", Goto::Computer, None, "/advanced".to_owned()),
        ("ich brauche eine Einladung", Goto::Link, None, "/link".to_owned()),
        ("show me the activity", Goto::Activity, None, "/activity".to_owned()),
        ("wo ist das Protokoll", Goto::Records, None, "/tasks".to_owned()),
        ("a note for Ben", Goto::Note, Some(id.clone()), format!("/contacts/{id}")),
        ("a nickname for someone", Goto::Contact, None, format!("/contacts/{id}/sheet?from=chat")),
    ] {
        clear(&anna).await;
        let html = ask(&anna, words).await;
        assert_eq!(last(&anna).step, Step::Guide(page_, who), "{words}");
        let main = main_of(&html);
        assert!(main.contains(&format!(r#"href="{href}""#)) && main.contains(&esc(text::CHAT_PAGE_ONLY_LEADS)));
        let (status, _) = page(&anna, &href).await;
        assert_eq!(status, StatusCode::OK, "{href} exists");
    }
    // An order: still none from typed words, and where it is done.
    for (words, href) in [
        ("block Ben", format!("/contacts/{id}/sheet?from=chat")),
        ("remove Ben from my contacts please", format!("/contacts/{id}/sheet?from=chat")),
        ("share my documents with Ben", format!("/contacts/{id}/share")),
        ("stop the agent", "/agents".to_owned()),
    ] {
        clear(&anna).await;
        let html = ask(&anna, words).await;
        assert_eq!(last(&anna).step, Step::NotUnderstood(Reason::Decides), "{words}");
        let main = main_of(&html);
        assert!(main.contains(&esc(text::CHAT_ORDER_DONE_THERE)), "{words}: {main}");
        assert!(main.contains(&format!(r#"href="{href}""#)), "{words}: {main}");
    }
    let c = anna.shared().store.contact(&id).unwrap().unwrap();
    assert!(c.state == klopf::store::ContactState::Accepted && !c.locked);
    // "Send it" and "yes" have no place: the card leads nowhere.
    for words in ["send it to Ben now", "yes"] {
        clear(&anna).await;
        assert!(!ask(&anna, words).await.contains(&esc(text::CHAT_ORDER_DONE_THERE)), "{words}");
    }
    // Beside Ben's conversation it is Ben's page, named or not.
    let beside = format!("/contacts/{id}/klopf");
    let fields = [("token", anna.shared().token()), ("q", "wo ist die Einstellung für den Spitznamen")];
    let (_, html) = post_form(&anna, &beside, &fields).await;
    assert!(html.contains(&format!(r#"href="/contacts/{id}/sheet?from=klopf""#)), "{html}");

    // A program names a page, for one sentence and when it leads; the contact is Klopf's to find.
    let programs = Programs::for_daemon(&anna);
    programs.claude(r#"{"intent":"page_share","contact_hint":"Ben"}"#, "");
    clear(&anna).await;
    let words = "ben gärt im keller";
    ask(&anna, words).await;
    press(&anna, &[("understand", "claude")]).await;
    idle(&anna).await;
    assert_eq!(last(&anna).step, Step::Guide(Goto::Share, Some(id.clone())));
    lead(&anna, "claude").await;
    clear(&anna).await;
    let html = ask(&anna, words).await;
    assert_eq!(last(&anna).step, Step::Guide(Goto::Share, Some(id.clone())));
    assert!(main_of(&html).contains(&esc(&text::chat_read_as(SHOWN, text::SHARE_A_FOLDER))));
}

/// Under a sentence the rules did not understand the choice to let a program lead stands in
/// full, and turning it on there has that sentence read. Earlier lines say what a program
/// did.
#[tokio::test]
async fn the_choice_stands_where_it_is_needed_and_earlier_lines_tell_what_happened() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let programs = Programs::for_daemon(&anna);
    programs.claude(r#"{"intent":"none","contact_hint":""}"#, "");
    let words = "was gärt bei ben im keller";
    let html = ask(&anna, words).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_LEAD_OFFER)) && main.contains(&esc(&text::chat_lead_this(SHOWN))), "{main}");
    assert!(main.contains(&esc(&text::chat_lead_what(SHOWN))) && main.contains(&esc(text::CHAT_LEAD_CLAUDE)));
    assert!(!main.contains(&esc(text::CHAT_LEAD_SUMMARY)), "once, not twice");
    assert_eq!(programs.starts("claude"), 0);

    // Read once and nothing found: the earlier line says who read it.
    press(&anna, &[("understand", "claude")]).await;
    idle(&anna).await;
    let html = ask(&anna, words).await;
    assert!(main_of(&html).contains(&esc(&text::chat_earlier_no_view(SHOWN))), "{html}");

    // Turned on from the card: the same sentence is read, and stands there once.
    programs.claude(r#"{"intent":"files","contact_hint":"ben","say":""}"#, "");
    let turns = anna.shared().chat.turns().len();
    let fields = [("token", anna.shared().token()), ("lead", "claude"), ("this", "1")];
    let (status, _) = post_form(&anna, "/chat/lead", &fields).await;
    assert_eq!(status, StatusCode::OK);
    idle(&anna).await;
    assert_eq!(programs.starts("claude"), 2);
    assert_eq!(anna.shared().chat.turns().len(), turns);
    assert_eq!(last(&anna).step, Step::Show(Intent::Files, Some(ben.id().to_string())));
    // With nothing open the button only turns it on.
    post_form(&anna, "/chat/lead", &fields).await;
    assert_eq!(programs.starts("claude"), 2);

    programs.claude(r#"{"intent":"none","say":"Das <b>weiß</b> ich nicht."}"#, "");
    ask(&anna, "wie wird das wetter").await;
    programs.claude("", "echo 'Not logged in' >&2\nexit 3");
    ask(&anna, "und morgen").await;
    let html = press(&anna, &[("do", "contacts")]).await;
    let main = main_of(&html);
    for line in [
        text::chat_earlier_read_as(SHOWN, text::CHAT_DO_FILES),
        text::chat_earlier_said(SHOWN, "Das <b>weiß</b> ich nicht."),
        text::chat_lead_fell(&text::chat_failed(SHOWN, Some(3), "Not logged in")),
    ] {
        assert!(main.contains(&esc(&line)), "{line}: {main}");
    }
}

/// "Which agents does Ben have?" led to the person's own agents. Now it shows the ones Ben's
/// Klopf shows, and "Which agents do I have?" lists one's own.
#[tokio::test]
async fn the_agents_of_a_contact_and_ones_own_have_a_card_each() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let id = ben.id().to_string();
    let add = |d: &TestDaemon, name: &str, what: &str| {
        klopf::daemon::agents::add(d.shared(), name, what).unwrap().unwrap();
    };
    add(&anna, "probe", "");
    add(&ben, "books", "Knows the <b>invoices</b>");
    add(&ben, "secret", "Nobody sees this");
    klopf::daemon::agents::set_visibility(ben.shared(), "books", &[anna.id().to_string()]).unwrap();
    let known = || klopf::daemon::agents::known_agents(anna.shared(), ben.id()).is_some_and(|l| !l.is_empty());

    // Not known yet: the card says that it asks, and the page follows.
    let html = ask(&anna, "welche agenten hat ben").await;
    assert_eq!(last(&anna).step, Step::Show(Intent::TheirAgents, Some(id.clone())));
    assert!(html.contains("data-live"));
    klopf::daemon::agents::ask_again(anna.shared(), ben.id());
    assert!(eventually(10, known).await);

    for words in ["was hat ben für agenten", "hat ben agenten?", "wie heißen bens agenten?"] {
        let html = ask(&anna, words).await;
        assert_eq!(last(&anna).step, Step::Show(Intent::TheirAgents, Some(id.clone())), "{words}");
        let main = main_of(&html);
        assert!(main.contains("books") && main.contains("Knows the &lt;b&gt;invoices"), "{main}");
        assert!(!main.contains("secret") && !main.contains("probe"), "{main}");
        assert!(main.contains(&format!(r#"href="/contacts/{id}/advanced#what-they-show""#)));
    }
    // Beside Ben's conversation, with no name.
    let beside = format!("/contacts/{id}/klopf");
    let token = anna.shared().token();
    let (_, html) = post_form(&anna, &beside, &[("token", token), ("q", "welche Agenten gibt es?")]).await;
    assert!(html.contains("books") && html.contains(text::CHAT_AGENTS_OF), "{html}");

    // One's own: the list, and nothing in the making.
    let html = ask(&anna, "welche agenten habe ich?").await;
    assert_eq!(last(&anna).step, Step::Show(Intent::MyAgents, None));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_MY_AGENTS) && main.contains("probe") && !main.contains("books"), "{main}");
    assert!(anna.shared().chat.agent().is_none());
    // The button of a row names its agent when read aloud; what comes next is one line.
    assert!(main.contains(r#"value="view:probe" aria-label="View probe">View</button>"#), "{main}");
    let foot = &main[main.find("card-row").expect("the row at the foot")..];
    let foot = &foot[..foot.find("</div>").unwrap()];
    assert!(foot.contains(text::CHAT_DO_AGENT) && foot.contains(text::CHAT_MANAGE_AGENTS), "{foot}");

    // A program names both cards.
    let programs = Programs::for_daemon(&anna);
    programs.claude(r#"{"intent":"their_agents","contact_hint":"Ben","say":""}"#, "");
    lead(&anna, "claude").await;
    let html = ask(&anna, "wen kann ich bei Ben anschreiben lassen").await;
    assert_eq!(last(&anna).step, Step::Show(Intent::TheirAgents, Some(id)));
    assert!(main_of(&html).contains("books"));
}

/// CHAT-IMPROVE-SPEC, I5: what a program that leads gets of what was typed before. Each
/// sentence carries a mark of its own, and the stand-in notes all it was given.
#[tokio::test]
async fn a_program_that_leads_gets_what_was_typed_since_it_was_turned_on() {
    let (anna, ben, lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let ben_id = ben.id().to_string();
    let programs = Programs::for_daemon(&anna);
    let answer = r#"{"intent":"contacts","contact_hint":"","say":""}"#;
    programs.claude(answer, "");
    programs.opencode("anthropic/claude-sonnet-5-5\n", answer);
    // Types a sentence with a mark, and says which marks went to the program.
    let marks = async |mark: &str, program: &str| -> Vec<String> {
        let starts = programs.starts(program);
        ask(&anna, &format!("wer ist hier alles dabei, bericht-{mark}.pdf")).await;
        assert_eq!(programs.starts(program), starts + 1, "{mark}");
        let got = format!("{}\n{}", programs.args(program).join("\n"), programs.noted(program, "stdin"));
        let mut marks: Vec<String> =
            got.split("bericht-").skip(1).map(|r| r.split('.').next().unwrap().into()).collect();
        marks.sort();
        marks.dedup();
        marks
    };

    // Before it is on, no program reads, and what is typed then goes to none later.
    ask(&anna, "wer ist hier, bericht-vorher.pdf").await;
    ask(&anna, "kannst du das bitte mal bericht-offen.pdf").await;
    assert_eq!(programs.starts("claude") + programs.starts("opencode"), 0);
    lead(&anna, "claude").await;
    assert_eq!(marks("a1", "claude").await, ["a1"]);
    assert_eq!(marks("a2", "claude").await, ["a1", "a2"]);
    // At most four from before.
    for mark in ["a3", "a4", "a5"] {
        marks(mark, "claude").await;
    }
    assert_eq!(marks("a6", "claude").await, ["a2", "a3", "a4", "a5", "a6"]);

    // Off, and on again: anew, without the one typed in between.
    lead(&anna, "off").await;
    ask(&anna, "wer ist hier, bericht-zwischen.pdf").await;
    lead(&anna, "claude").await;
    assert_eq!(marks("b1", "claude").await, ["b1"]);

    // Another program: anew.
    lead(&anna, "opencode").await;
    assert_eq!(marks("c1", "opencode").await, ["c1"]);
    assert_eq!(marks("c2", "opencode").await, ["c1", "c2"]);

    // A sentence the program before still read is none of the next one's.
    lead(&anna, "claude").await;
    programs.claude(answer, "sleep 30");
    let starts = programs.starts("claude");
    press(&anna, &[("q", "wer ist hier, bericht-halb.pdf")]).await;
    assert!(eventually(5, || programs.starts("claude") > starts).await);
    lead(&anna, "opencode").await;
    assert_eq!(marks("d1", "opencode").await, ["d1"]);
    programs.claude(answer, "");

    // "Let … read this and every sentence": that one sentence, and none before it.
    lead(&anna, "off").await;
    ask(&anna, "wer ist hier, bericht-davor.pdf").await;
    ask(&anna, "blubb bericht-diese.pdf").await;
    assert_eq!(last(&anna).step, Step::NotUnderstood(Reason::Unknown));
    let this = [("token", anna.shared().token()), ("lead", "claude"), ("this", "1")];
    post_form(&anna, "/chat/lead", &this).await;
    idle(&anna).await;
    let got = programs.noted("claude", "stdin");
    assert!(got.contains("bericht-diese.pdf") && got.contains("Before:\n- nothing\n"), "{got}");

    // A private question beside a contact's conversation starts no program.
    let all = |p: &Programs| p.starts("claude") + p.starts("opencode");
    let before = all(&programs);
    let q = [("token", anna.shared().token()), ("q", "wer ist hier, bericht-privat.pdf")];
    post_form(&anna, &format!("/contacts/{ben_id}/klopf"), &q).await;
    idle(&anna).await;
    assert_eq!(all(&programs), before);

    // After a restart it still reads, and nothing typed before comes along.
    let anna = restart(anna, &lookup).await;
    let programs = Programs::for_daemon(&anna);
    programs.claude(answer, "");
    ask(&anna, "wer ist hier, bericht-neu.pdf").await;
    let got = programs.noted("claude", "stdin");
    assert!(got.contains("Before:\n- nothing\n") && got.matches("bericht-").count() == 1, "{got}");
    drop(ben);
}
