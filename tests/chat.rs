//! CHAT-SPEC, C1 to C7: "Ask Klopf · Preview" at `/chat`. A way in of its own, a private
//! field and the shortcuts. What is typed there reaches nobody and is written nowhere (which
//! cards were shown is kept, see chat_memory.rs), and
//! the start page stays as it is. Typed words are read by rules on this computer: they lead
//! to a card, or to a question back, and to nothing else. A card shows what this computer
//! holds; only the button of a folder asks another computer, and only "Get" fetches. Pages
//! are fetched and forms posted as a browser does without the script.
//!
//! C5: a tool for a contact's computer is made in the conversation, from the first words to
//! "Send to …". Words write, change and send nothing; the draft is the one the portal has.
//!
//! C6: an agent of the person's own is made in the conversation, from its name to "Use this
//! script" and to who sees it. It is added hidden; a script that is written starts nothing
//! and shows the agent to nobody; using and showing are a button each.
//!
//! C4: under a sentence the rules did not understand, a button lets one of the person's AI
//! programs read that sentence. The tests use stand-ins for the programs; none starts a
//! real one.

mod common;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{
        agents,
        chat::{
            AgentAt, Intent, Outcome, Place, Reason, Said, Step, To, UseOutcome, understand,
            words::{self, Reading},
        },
        grants::{self, CreateGrant, Until},
        messages, scripts,
        work::{self, Draft},
        writers::Program,
        writing,
    },
    http::{html::esc, text},
    proto::msg::now,
    store::{FetchState, Grant, GrantDirection, GrantState, Level},
};
use reqwest::StatusCode;

async fn chat(d: &TestDaemon) -> String {
    let (status, html) = page(d, "/").await;
    assert_eq!(status, StatusCode::OK);
    html
}

/// Presses a shortcut, as its button sends it.
async fn press(d: &TestDaemon, what: &str) -> String {
    let (status, html) = post_form(d, "/chat", &[("token", d.shared().token()), ("do", what)]).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// Presses a button that names a contact.
async fn press_for(d: &TestDaemon, what: &str, who: &str) -> String {
    let (status, html) = post_form(d, "/chat", &[("token", d.shared().token()), ("do", what), ("who", who)]).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// The button of a question back that names this contact.
fn who_button(id: &str, who: &str) -> String {
    format!(r#"<button class="pill" name="who" value="{id}"><span>{who}</span></button>"#)
}

/// A link that leads on from a card about one contact.
fn leads(href: &str, says: &str) -> String {
    format!(r#"<a class="pill pill--primary" href="{href}">{}</a>"#, esc(says))
}

/// A link beside the one that leads on.
fn also(href: &str, says: &str) -> String {
    format!(r#"<a class="pill" href="{href}">{}</a>"#, esc(says))
}

/// Presses a button of a card about a folder, with the fields its form carries.
async fn press_in(d: &TestDaemon, place: &Place, button: (&str, &str)) -> String {
    let fields = [
        ("token", d.shared().token()),
        ("who", place.who.as_str()),
        ("grant", place.grant.as_str()),
        ("dir", place.dir.as_str()),
        button,
    ];
    let (status, html) = post_form(d, "/chat", &fields).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

fn folder(base: &std::path::Path, name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let root = base.canonicalize().unwrap().join(name);
    std::fs::create_dir_all(&root).unwrap();
    for (path, body) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    root
}

/// `from` shares `root` as `label` with all of `to`'s agents, as the person.
fn share(from: &TestDaemon, to: &TestDaemon, label: &str, root: &std::path::Path) -> Grant {
    let req = CreateGrant {
        agent: None,
        contact: to.id().to_string(),
        to_agent: "*".into(),
        label: label.into(),
        folder: root.to_string_lossy().into_owned(),
        exceptions: vec![],
        until: Until::Days(30),
        ask_in_return: false,
    };
    grants::create(from.shared(), req).unwrap().unwrap().grant
}

/// How often `d` was asked for the list of a folder.
fn lists(d: &TestDaemon) -> u64 {
    d.shared().store.events(None, 100).unwrap().iter().filter(|e| e.kind == "list").map(|e| e.count).sum()
}

async fn ask(d: &TestDaemon, words: &str) -> String {
    let (status, html) = post_form(d, "/chat", &[("token", d.shared().token()), ("q", words)]).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// The part of a page the person reads: without the side list.
fn main_of(html: &str) -> &str {
    html.split("<main").nth(1).expect("a main part")
}

/// Every file below a directory, read whole.
/// The last turn: what was said, and its card. Earlier turns have buttons of their own.
fn last_card(html: &str) -> &str {
    html.split(r#"id="last""#).nth(1).expect("a last turn")
}

fn files_below(dir: &std::path::Path, out: &mut Vec<Vec<u8>>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_below(&path, out);
        } else if let Ok(bytes) = std::fs::read(&path) {
            out.push(bytes);
        }
    }
}

fn on_disk(d: &TestDaemon, words: &str) -> bool {
    let mut files = vec![];
    files_below(d.dir.path(), &mut files);
    files.iter().any(|f| f.windows(words.len()).any(|w| w == words.as_bytes()))
}

#[tokio::test]
async fn the_start_page_is_where_one_asks_klopf() {
    let lookup = MemoryLookup::new();
    let d = start(&lookup).await;

    // Before the first start there is nothing to ask: the page is the first start.
    let (_, html) = page(&d, "/").await;
    assert!(html.contains(text::SETUP_HELLO) && !html.contains(text::CHAT_QUESTION));
    let (status, _) = post_form(&d, "/chat", &[("token", d.shared().token()), ("q", "hello")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(d.shared().chat.turns().is_empty(), "nothing is kept before the first start");

    set_up(&d, "Anna", "Office Mac");
    klopf::daemon::first::end(d.shared()).unwrap(); // "Not now": tests/first.rs has the question
    let html = chat(&d).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_SUB)) && main.contains(text::NOTHING_WAITS));
    assert!(main.contains(text::CHAT_QUESTION) && main.contains("ask-card--welcome"));
    assert!(main.contains(&esc(text::CHAT_PRIVATE)) && main.contains(&esc(text::CHAT_KEPT)));
    for (key, label) in [
        ("contacts", text::CHAT_DO_CONTACTS),
        ("files", text::CHAT_DO_FILES),
        ("access", text::CHAT_DO_ACCESS),
        ("tool", text::CHAT_DO_TOOL),
        ("agent", text::CHAT_DO_AGENT),
    ] {
        assert!(main.contains(&format!(r#"name="do" value="{key}">{label}</button>"#)), "{label}");
    }
    assert!(main.contains(r#"name="q""#) && main.contains(&format!(">{}</button>", text::CHAT_ASK)));
    // Every form of the page posts to Klopf, and none is the note field.
    for form in main.split("<form").skip(1) {
        let action = form.split(r#"action=""#).nth(1).unwrap().split('"').next().unwrap();
        assert!(action == "/chat" || action == "/chat/clear", "{action}");
    }
    assert!(!main.contains("note__text") && !main.contains(&format!(">{}</button>", text::NOTE_SEND)));
    assert!(main.contains("data-live"), "what waits appears by itself");

    // The address of the former page of its own leads here, and the side list has one row of
    // Klopf's.
    let (status, there) = page(&d, "/chat").await;
    assert_eq!(status, StatusCode::OK);
    assert!(there.contains(r#"data-page="home" data-url="/""#), "{there}");
    assert!(html.contains(r#"<a class="side-row" href="/" aria-current="page">"#) && !html.contains(r#"href="/chat"#));

    // The words on a shortcut, typed, are the shortcut.
    ask(&d, "find files").await;
    assert_eq!(d.shared().chat.turns().pop().unwrap().said, Said::Button(Intent::Files, None));
    clear(&d).await;

    // A form of an older page of the portal is refused.
    let (status, _) = post_form(&d, "/chat", &[("token", "old"), ("do", "contacts")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = post_form(&d, "/chat/clear", &[("token", "old")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(d.shared().chat.turns().is_empty());
}

#[tokio::test]
async fn a_shortcut_leads_to_the_page_that_exists() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");

    // Linked with nobody: what to do first. The link opens the guide; no invite is made.
    for what in ["contacts", "files", "access", "access-here", "access-there", "tool"] {
        let html = press(&anna, what).await;
        assert!(html.contains(text::CHAT_NO_CONTACTS) && html.contains(r#"href="/link""#), "{what}");
    }
    assert!(anna.shared().store.contacts().unwrap().is_empty());
    let html = press(&anna, "agent").await;
    assert!(html.contains(text::CHAT_AGENT_TITLE) && html.contains(r#"href="/agents""#));

    link_by_invite(&ben, &anna).await;
    let id = ben.id().to_string();
    let who = "<bdi>Ben</bdi> · <bdi>Bürorechner</bdi>";

    let html = press(&anna, "contacts").await;
    assert!(html.contains(&text::chat_contacts(1)) && html.contains(text::CHAT_CONTACTS_HINT));
    assert!(html.contains(&format!(r#"<a class="pill" href="/contacts/{id}"><span>{who}</span></a>"#)), "{html}");
    // The page stands at what was just said, and says it as the person's words.
    assert!(html.contains(r#"data-url="/#last""#));
    assert!(html.contains(&format!(r#"<div class="bubble bubble--you" id="last">{}</div>"#, text::CHAT_DO_CONTACTS)));

    // Whose files: Klopf asks back. The button is the next turn, and it leads nowhere yet.
    let html = press(&anna, "files").await;
    assert!(html.contains(text::CHAT_FILES_TITLE) && html.contains("ask-card--asks"));
    assert!(html.contains(r#"<input type="hidden" name="do" value="files">"#) && html.contains(&who_button(&id, who)));
    assert!(!html.contains("/folders"));
    // The answer before it is one line now: its links are gone.
    assert!(html.contains(&esc(&text::chat_showed(text::CHAT_DO_CONTACTS))));
    assert!(!html.contains(&format!(r#"<a class="pill" href="/contacts/{id}">"#)));
    let html = press_for(&anna, "files", &id).await;
    assert!(html.contains(&text::chat_files_of("Ben")) && html.contains(&esc(&text::shared_by_none("Ben"))));
    // A link to a full view says where the person comes from, so that the view can show
    // the way back (C7).
    let folders = format!("/contacts/{id}/folders");
    assert!(html.contains(&also(&format!("{folders}?from=chat"), &text::chat_open_folders("Ben"))), "{html}");
    let asks = format!("{folders}?mode=ask&amp;from=chat");
    assert!(html.contains(&also(&asks, &text::chat_ask_for_folder("Ben"))), "{html}");
    let said = text::chat_did_for(text::CHAT_DO_FILES, "Ben");
    assert!(html.contains(&format!(r#"<div class="bubble bubble--you" id="last">{said}</div>"#)));
    // A contact a button names must exist: otherwise Klopf asks again.
    let html = press_for(&anna, "files", "nobody").await;
    assert!(html.contains(text::CHAT_FILES_TITLE) && html.contains(&who_button(&id, who)));

    let html = press(&anna, "access").await;
    assert!(html.contains(text::CHAT_ACCESS_TITLE) && html.contains(&who_button(&id, who)));
    let html = press_for(&anna, "access", &id).await;
    assert!(html.contains(&text::chat_access_of("Ben")) && html.contains(&text::chat_here_of("Ben")));
    assert!(html.contains(&esc(&text::chat_there_of("Ben"))), "both ways, each under its heading");
    let sheet = format!("/contacts/{id}/sheet?from=chat");
    assert!(html.contains(&also(&sheet, &text::what_may_do("Ben"))), "{html}");
    assert!(html.contains(&esc(&text::work_not_checked("Ben"))) && !main_of(&html).contains("/work"));
    let html = press_for(&anna, "access-here", &id).await;
    assert!(html.contains(&text::chat_here_of("Ben")) && html.contains(&leads(&sheet, &text::what_may_do("Ben"))));
    // What Anna may do there: nothing she could open yet, and the card says why.
    let html = press_for(&anna, "access-there", &id).await;
    assert!(html.contains(&esc(&text::chat_there_of("Ben"))) && html.contains(&esc(&text::work_not_checked("Ben"))));
    assert!(!main_of(&html).contains("/work"));

    // A tool for Ben's computer: not before a PIN check, and the card says so.
    let html = press(&anna, "tool").await;
    assert!(html.contains(text::CHAT_MAKE_TITLE) && html.contains(text::CHAT_TOOL_NOBODY));
    assert!(html.contains(&esc(&text::work_not_checked("Ben"))));
    assert!(!html.contains("/work/new") && !last_card(&html).contains(r#"name="who""#));
    let html = press_for(&anna, "tool", &id).await;
    assert!(html.contains(&esc(&text::chat_tool_not_for("Ben"))) && !html.contains("/work/new"));

    // Checked, and Ben lets Anna propose: the draft for Ben's computer is one click away.
    anna.shared().store.set_verified(&id, &now()).unwrap();
    ben.shared().store.set_verified(&anna.id().to_string(), &now()).unwrap();
    let may = Some(serde_json::json!({ "mayPropose": true }));
    let (status, body) = api(&ben, reqwest::Method::PATCH, &format!("/contacts/{}", anna.id()), may).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, _) = page(&anna, &format!("/contacts/{id}/work")).await;
    // "New tool" leads to the tool in the making, which is the one for Ben. A cleared
    // conversation asks anew whose computer it is for.
    let html = press(&anna, "tool").await;
    assert!(html.contains(text::CHAT_TOOL_FOR) || html.contains(text::CHAT_MAKE_NO_DRAFT), "{html}");
    clear(&anna).await;
    let mut html = String::new();
    for _ in 0..50 {
        html = press(&anna, "tool").await;
        if html.contains(r#"name="who""#) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(html.contains(r#"<input type="hidden" name="make" value="describe">"#), "{html}");
    assert!(html.contains(&who_button(&id, who)));
    assert!(!html.contains(text::CHAT_TOOL_NOBODY) && !html.contains(text::CHAT_TOOL_NOT_NOW));
    let html = press_for(&anna, "tool", &id).await;
    assert!(main_of(&html).contains(text::CHAT_MAKE_NO_DRAFT), "{html}");
    assert!(html.contains(&format!(r#"href="/contacts/{id}/work/new""#)) && html.contains(text::WRITE_IT_YOURSELF));
    let html = press_for(&anna, "access", &id).await;
    let work = format!("/contacts/{id}/work?from=chat");
    assert!(html.contains(&also(&work, &text::work_on("Ben"))));
    // The page that asks Ben's computer is named as such before the click.
    let asks = esc(&text::chat_there_asks("Ben"));
    let html = press_for(&anna, "access-there", &id).await;
    assert!(html.contains(&asks) && html.contains(&leads(&work, &text::work_on("Ben"))), "{html}");

    // A shortcut nobody offers does nothing.
    let before = anna.shared().chat.turns().len();
    let html = press(&anna, "send").await;
    assert_eq!(anna.shared().chat.turns().len(), before);
    assert!(html.contains(&asks), "the page as it was");
}

/// Waits until what the two computers told each other has arrived: nothing changes any more.
async fn settled(a: &TestDaemon, b: &TestDaemon) {
    let revs = || (a.shared().rev(), b.shared().rev());
    let mut rev = revs();
    loop {
        // A second: under load a late answer of the other computer takes that long.
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        if revs() == rev {
            return;
        }
        rev = revs();
    }
}

/// "What waits?" says the same as the start page, and decides nothing.
#[tokio::test]
async fn what_waits_is_shown_where_it_waits() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");
    let html = ask(&anna, "Was wartet?").await;
    assert!(main_of(&html).contains(text::CHAT_PENDING_TITLE) && main_of(&html).contains(text::NOTHING_WAITS));

    link_by_invite(&ben, &anna).await;
    for d in [&ben, &anna] {
        let (_, home) = page(d, "/").await;
        let html = ask(d, "What is waiting for me?").await;
        let main = main_of(&html);
        assert!(main.contains(text::CHAT_PENDING_TITLE));
        if main_of(&home).contains("waits--none") {
            assert!(main.contains(text::NOTHING_WAITS), "{main}");
        } else {
            assert!(main.contains(text::CHAT_PENDING_HINT), "{main}");
            assert!(main.contains(r##"href="/#waiting""##) || main.contains(r#"href="/contacts/"#), "{main}");
        }
        // The card has no button of a decision: only links.
        let card = main.split("ask-card--shows").last().unwrap().split("askbox").next().unwrap();
        assert!(!card.contains("<form"), "{card}");
    }
}

/// Typed words lead to the card they ask for. A name counts when it is a contact's whole
/// name; where it is not plain whom or what is meant, Klopf asks back.
#[tokio::test]
async fn typed_words_lead_to_a_card_or_to_a_question_back() {
    let lookup = MemoryLookup::new();
    let (anna, ben1, ben2, carla) =
        (start(&lookup).await, start(&lookup).await, start(&lookup).await, start(&lookup).await);
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben1, "Ben", "Laptop");
    set_up(&ben2, "Ben", "Server");
    set_up(&carla, "Carla", "iMac");
    for other in [&ben1, &ben2, &carla] {
        link_by_invite(&anna, other).await;
    }
    let id = |d: &TestDaemon| d.id().to_string();
    let (b1, b2, c) = (id(&ben1), id(&ben2), id(&carla));
    let last = || anna.shared().chat.turns().last().unwrap().step.clone();

    // One Carla: her card, in German and in English, each way.
    let html = ask(&anna, "Was hat Carla für mich freigegeben?").await;
    assert_eq!(last(), Step::Show(Intent::Files, Some(c.clone())));
    assert!(
        html.contains(&also(&format!("/contacts/{c}/folders?from=chat"), &text::chat_open_folders("Carla"))),
        "{html}"
    );
    let html = ask(&anna, "What may Carla do here?").await;
    assert!(html.contains(&text::chat_here_of("Carla")));
    assert!(html.contains(&leads(&format!("/contacts/{c}/sheet?from=chat"), &text::what_may_do("Carla"))));
    let html = ask(&anna, "Was darf ich bei Carla?").await;
    assert_eq!(last(), Step::Show(Intent::AccessThere, Some(c.clone())));
    assert!(html.contains(&esc(&text::chat_there_of("Carla"))) && !html.contains(&text::chat_here_of("Carla")));
    // Named as a thing, the way is open: both, and a word chooses.
    let html = ask(&anna, "Carlas Berechtigungen").await;
    assert!(html.contains(&text::chat_access_of("Carla")) && html.contains(&esc(text::CHAT_ACCESS_WAYS)));
    ask(&anna, "hier").await;
    assert_eq!(last(), Step::Show(Intent::AccessHere, Some(c.clone())));
    let html = ask(&anna, "Wer ist verbunden?").await;
    assert!(html.contains(&text::chat_contacts(3)));
    let html = ask(&anna, "Create an agent").await;
    assert!(html.contains(text::CHAT_AGENT_TITLE) && html.contains(r#"href="/agents""#));

    // Two Bens: Klopf asks which, with person and computer, and leads nowhere before.
    let html = ask(&anna, "Was hat Ben für mich freigegeben?").await;
    assert!(html.contains(&text::chat_which_name("Ben")) && html.contains(&text::chat_same_name("Ben")));
    assert!(html.contains(&who_button(&b1, "<bdi>Ben</bdi> · <bdi>Laptop</bdi>")), "{html}");
    assert!(html.contains(&who_button(&b2, "<bdi>Ben</bdi> · <bdi>Server</bdi>")));
    let card = last_card(&html);
    assert!(!card.contains(&c) && !card.contains("/folders"), "Carla is no choice, and nothing is opened");
    // The computer's name answers, typed or pressed.
    let html = ask(&anna, "der Server").await;
    assert!(
        html.contains(&also(&format!("/contacts/{b2}/folders?from=chat"), &text::chat_open_folders("Ben"))),
        "{html}"
    );
    ask(&anna, "Neues Tool für Ben").await;
    let html = press_for(&anna, "tool", &b1).await;
    assert_eq!(last(), Step::Show(Intent::Tool, Some(b1.clone())));
    assert!(html.contains(&esc(&text::chat_tool_not_for("Ben"))), "not before a PIN check: {html}");
    // The name and the computer in one question: no question back.
    ask(&anna, "Dateien von Ben Laptop").await;
    assert_eq!(last(), Step::Show(Intent::Files, Some(b1.clone())));

    // A name answers "Whose files?". The name from an earlier turn is never taken.
    let html = press(&anna, "files").await;
    assert!(html.contains(text::CHAT_FILES_TITLE) && html.contains(&esc(text::CHAT_TYPE_NAME)));
    ask(&anna, "Carla").await;
    assert_eq!(last(), Step::Show(Intent::Files, Some(c.clone())));
    ask(&anna, "Welche Dateien kann ich herunterladen?").await;
    assert_eq!(last(), Step::Show(Intent::Files, None), "Carla from the turn before is not taken");

    // A name nobody has: said so, as text, and all contacts offered. A close one is proposed.
    let html = ask(&anna, "Dateien von <i>Zed</i>").await;
    assert!(html.contains(&esc(&text::chat_nobody_called("i>Zed</i"))) && !html.contains("<i>Zed"), "{html}");
    assert!(
        html.contains(&esc(text::CHAT_YOUR_CONTACTS))
            && html.contains(&who_button(&c, "<bdi>Carla</bdi> · <bdi>iMac</bdi>"))
    );
    let html = ask(&anna, "Dateien von Karla").await;
    assert!(
        html.contains(&esc(text::CHAT_SIMILAR)) && html.contains(&who_button(&c, "<bdi>Carla</bdi> · <bdi>iMac</bdi>"))
    );
    assert!(!last_card(&html).contains(&b1) && !last_card(&html).contains("/folders"), "proposed, not taken");

    // More than one wish: which first. The contact that was plain goes along.
    let html = ask(&anna, "Tool oder Agent für Carla?").await;
    assert!(html.contains(text::CHAT_WHICH_WISH) && html.contains(&format!(r#"name="who" value="{c}""#)));
    assert!(html.contains(r#"name="do" value="tool""#) && html.contains(r#"name="do" value="agent""#));

    // Help, and the four ways of "nothing happened".
    let html = ask(&anna, "Hilfe").await;
    assert!(html.contains(text::CHAT_HELP_TITLE) && html.contains("<li>What may Ben do here?</li>"));
    for (words, reason, says) in [
        ("Wie wird das Wetter?", Reason::Unknown, text::CHAT_UNKNOWN),
        ("OK", Reason::Decides, text::CHAT_DECIDES),
        ("Lösch Carla", Reason::Decides, text::CHAT_DECIDES),
        ("Zeig mir nicht die Kontakte", Reason::Negated, text::CHAT_NEGATED),
        ("Was heißt „Kontakte“?", Reason::Quoted, text::CHAT_QUOTED),
    ] {
        let html = ask(&anna, words).await;
        assert_eq!(last(), Step::NotUnderstood(reason), "{words}");
        let main = main_of(&html);
        assert!(main.contains("ask-card--nothing") && main.contains(&esc(says)), "{words}");
        assert!(main.contains(text::CHAT_NOTHING_HAPPENED), "{words}");
        // The one link is the way to where an order is done: Carla's page, and nobody else's.
        let links = main.matches(r#"href="/contacts/"#).count();
        let carlas = main.matches(&format!(r#"href="/contacts/{c}/"#)).count();
        assert_eq!((links, carlas > 0), (carlas, words == "Lösch Carla"), "{words}");
    }
    assert_eq!(anna.shared().store.contacts().unwrap().len(), 3, "Carla is still there");
}

#[tokio::test]
async fn typed_words_reach_nobody_and_are_written_nowhere() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();

    let talk = format!("/contacts/{ben_id}");
    // Opening a conversation lets the two computers talk once. Wait until that is over, so
    // that what is compared below is the question field alone.
    let revs = || (anna.shared().rev(), ben.shared().rev());
    page(&anna, &talk).await;
    page(&ben, &format!("/contacts/{anna_id}")).await;
    let mut rev = revs();
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        if revs() == rev {
            break;
        }
        rev = revs();
    }
    let (_, before_here) = page(&anna, &talk).await;
    let (_, before_there) = page(&ben, &format!("/contacts/{anna_id}")).await;
    assert_eq!(revs(), rev, "reading a conversation again changes nothing");

    // Words Klopf understands: each ends in a card, and the card asks nobody.
    let understood = [
        "Was hat Ben für mich freigegeben? kirschkern-7",
        "What may Ben do here? kirschkern-7",
        "Was darf ich bei Ben? kirschkern-7",
        "Neues Tool für Ben kirschkern-7",
        "Was wartet? kirschkern-7",
        "Bens Berechtigungen kirschkern-7",
    ];
    for words in understood {
        ask(&anna, words).await;
        let turns = anna.shared().chat.turns();
        assert!(matches!(turns.last().unwrap().step, Step::Show(..)), "{words}");
    }
    // Words that would do something if anything read them as a command.
    let asked = [
        "Schick das Ben zum Approve kirschkern-7",
        "yes kirschkern-7",
        "approve kirschkern-7",
        "Tell Ben kirschkern-7",
        "<b>kirschkern-7</b> & \"so\"",
    ];
    let mut html = String::new();
    for words in asked {
        html = ask(&anna, words).await;
        assert!(main_of(&html).contains(text::CHAT_NOTHING_HAPPENED), "{words}");
    }
    // The person's words are shown as theirs, escaped.
    assert!(html.contains(r#"id="last">&lt;b&gt;kirschkern-7&lt;/b&gt; &amp; &quot;so&quot;</div>"#), "{html}");
    assert!(html.contains(&format!(r#"<div class="bubble bubble--you">{}</div>"#, asked[0])));
    let turns = anna.shared().chat.turns();
    assert_eq!(turns.len(), understood.len() + asked.len());
    assert!(turns.iter().all(|t| matches!(t.said, Said::Words(_))));
    assert!(turns[understood.len()..].iter().all(|t| matches!(t.step, Step::NotUnderstood(_))));

    // Nothing went out and nothing changed: not here, and not at Ben's.
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    assert_eq!(revs(), rev, "no change on either computer");
    let (_, here) = page(&anna, &talk).await;
    let (_, there) = page(&ben, &format!("/contacts/{anna_id}")).await;
    assert!(!here.contains("kirschkern") && !there.contains("kirschkern"));
    assert_eq!(main_of(&here), main_of(&before_here), "the conversation with Ben is as it was");
    assert_eq!(main_of(&there), main_of(&before_there));
    let (_, held) = api(&anna, reqwest::Method::GET, "/approvals", None).await;
    assert_eq!(held.as_array().map(Vec::len), Some(0));
    assert!(!on_disk(&anna, "kirschkern") && !on_disk(&ben, "kirschkern"), "no file holds the words");

    // The check itself works: a name the database does hold is found.
    assert!(on_disk(&anna, "Bürorechner"), "the check reads the data directory");

    // "Clear my questions" forgets it. Nothing else changes.
    assert!(html.contains(&format!(">{}</button>", text::CHAT_CLEAR)));
    let (status, cleared) = post_form(&anna, "/chat/clear", &[("token", anna.shared().token())]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared.contains(text::CHAT_QUESTION) && !cleared.contains("kirschkern"));
    assert!(anna.shared().chat.turns().is_empty());
    assert_eq!(anna.shared().rev(), rev.0);
}

#[tokio::test]
async fn what_was_typed_is_gone_after_a_restart() {
    let lookup = MemoryLookup::new();
    let d = start(&lookup).await;
    set_up(&d, "Anna", "Office Mac");
    let html = ask(&d, "Was wartet auf mich? pflaumenmus-3").await;
    assert!(html.contains("pflaumenmus-3") && !html.contains(text::CHAT_QUESTION));
    assert!(chat(&d).await.contains("pflaumenmus-3"), "it stays while Klopf runs");

    let d = restart(d, &lookup).await;
    let html = chat(&d).await;
    assert!(!html.contains("pflaumenmus-3") && html.contains(text::CHAT_BEFORE_RESTART));
    assert_eq!(last_step(&d), Step::Show(Intent::Pending, None), "the card is kept (tests/chat_memory.rs)");
    assert!(!on_disk(&d, "pflaumenmus-3"));
}

/// Two contacts called the same are told apart by their computers, and two with the same
/// computer name by the beginning of their device IDs.
#[tokio::test]
async fn contacts_with_the_same_name_are_told_apart() {
    let lookup = MemoryLookup::new();
    let (anna, ben1, ben2, ben3) =
        (start(&lookup).await, start(&lookup).await, start(&lookup).await, start(&lookup).await);
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben1, "Ben", "Laptop");
    set_up(&ben2, "Ben", "Server");
    set_up(&ben3, "Ben", "Server");
    for ben in [&ben1, &ben2, &ben3] {
        link_by_invite(&anna, ben).await;
    }
    let html = press(&anna, "contacts").await;
    assert!(html.contains(&text::chat_contacts(3)));
    let id = |d: &TestDaemon| d.id().to_string();
    assert!(
        html.contains(&format!(
            r#"href="/contacts/{}"><span><bdi>Ben</bdi> · <bdi>Laptop</bdi></span></a>"#,
            id(&ben1)
        ))
    );
    for ben in [&ben2, &ben3] {
        let id = id(ben);
        assert!(
            html.contains(&format!(
                r#"href="/contacts/{id}"><span><bdi>Ben</bdi> · <bdi>Server</bdi> · <code>{}</code></span></a>"#,
                &id[..8]
            )),
            "{html}"
        );
    }
}

/// Way A and C: a card holds what this computer holds, and making it asks nobody.
#[tokio::test]
async fn cards_show_what_this_computer_holds_and_ask_nobody() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let base = tempfile::Builder::new().prefix("klopf-chat").tempdir().unwrap();
    let november = folder(base.path(), "november", &[("bericht.txt", "x")]);
    share(&ben, &anna, "november", &november);
    let arrived = || !anna.shared().store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "Ben's share did not arrive");
    // Ben has an agent that Anna sees, and one she does not.
    for name in ["books", "secret"] {
        let (status, _) = post_form(&ben, "/agents/add", &[("token", ben.shared().token()), ("name", name)]).await;
        assert_eq!(status, StatusCode::OK);
    }
    let fields = [("token", ben.shared().token()), ("contact", anna_id.as_str()), ("visible", "1")];
    let (status, _) = post_form(&ben, "/agents/books/visibility", &fields).await;
    assert_eq!(status, StatusCode::OK);

    settled(&ben, &anna).await;
    let asked = |d: &TestDaemon| d.shared().store.events(None, 100).unwrap().len();
    let (ben_events, anna_events) = (asked(&ben), asked(&anna));

    // A: who is linked, with the computer and what Klopf saw last. Never "online".
    let html = press(&ben, "contacts").await;
    let main = main_of(&html);
    assert!(main.contains("<bdi>Anna</bdi> · <bdi>Office Mac</bdi>") && main.contains(text::CHAT_REACHED_HINT));
    assert!(main.contains(&text::reached("")) || main.contains(text::CHAT_NEVER_REACHED), "{main}");
    assert!(!main.to_lowercase().contains("online"), "an observation, never a promise: {main}");
    let html = press_for(&ben, "contacts", &anna_id).await;
    assert!(main_of(&html).contains("linked and checked with a PIN on"));
    assert!(html.contains(&leads(&format!("/contacts/{anna_id}"), &text::open_conversation("Anna"))));

    // C, here: what Anna may do on Ben's computer, each kind by itself.
    let html = ask(&ben, "Was darf Anna hier?").await;
    let main = main_of(&html);
    for heading in [
        text::CHAT_FACT_ANY_TIME,
        text::CHAT_FACT_APPROVED,
        text::CHAT_FACT_TASKS,
        text::CHAT_FACT_PROPOSE,
        text::CHAT_FACT_FOLDERS,
        text::CHAT_FACT_AGENTS,
    ] {
        assert!(main.contains(&format!("<dt>{heading}</dt>")), "{heading}: {main}");
    }
    assert!(main.contains(text::CHAT_HOLDS_NOW) && main.contains(text::CHAT_MAY_NOT_PROPOSE));
    assert!(main.contains(&esc("“november”, until ")) && main.contains(text::CHAT_FOLDERS_READ_ONLY), "{main}");
    assert!(main.contains(&esc(&text::chat_sees("books"))) && !main.contains("secret"), "{main}");
    assert!(html.contains(&leads(&format!("/contacts/{anna_id}/sheet?from=chat"), &text::what_may_do("Anna"))));
    // It follows what Ben changes on the sheet.
    let may = Some(serde_json::json!({ "mayPropose": true }));
    let (status, body) = api(&ben, reqwest::Method::PATCH, &format!("/contacts/{anna_id}"), may).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, html) = page(&ben, "/").await;
    assert!(main_of(&html).contains(&text::chat_may_propose(7)), "{html}");

    // C, there: what Anna may do on Ben's computer, as her computer knows it. No question
    // went to Ben's computer for it, and the page that asks says so before the click.
    let html = ask(&anna, "Was darf ich bei Ben?").await;
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_KNOWN_EARLIER) && main.contains(&esc(&text::approved_not_yet("Ben"))));
    assert!(main.contains(&format!("<dt>{}</dt>", text::CHAT_FACT_THEIR_FOLDERS)));
    assert!(main.contains(&esc("“november”, until ")), "{main}");
    let html = ask(&anna, "Bens Berechtigungen").await;
    let main = main_of(&html);
    assert!(main.contains(&text::chat_here_of("Ben")) && main.contains(&esc(&text::chat_there_of("Ben"))));
    assert!(main.contains(&esc(&text::shares_none("Ben"))), "Anna shares nothing with Ben: {main}");

    // Nothing of this asked anybody.
    assert_eq!((asked(&ben), asked(&anna)), (ben_events, anna_events));
    // And nothing of it changed anything. A late answer between the two computers raises
    // the same counter, so the cards are asked for again until a round stays quiet; a card
    // that changes something would never have one.
    let mut quiet = false;
    for _ in 0..4 {
        settled(&ben, &anna).await;
        let revs = (ben.shared().rev(), anna.shared().rev());
        press(&ben, "contacts").await;
        press_for(&ben, "access", &anna_id).await;
        ask(&anna, "Was darf ich bei Ben?").await;
        ask(&anna, "Bens Berechtigungen").await;
        if (ben.shared().rev(), anna.shared().rev()) == revs {
            quiet = true;
            break;
        }
    }
    assert!(quiet, "a card changed something on every round");
    assert_eq!((asked(&ben), asked(&anna)), (ben_events, anna_events));
}

/// Way B: the shares Klopf knows of, a folder listed on its button, a file chosen by words,
/// and fetched by "Get" alone.
#[tokio::test]
async fn a_folder_is_listed_on_its_button_and_a_file_fetched_only_by_get() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let base = tempfile::Builder::new().prefix("klopf-chat").tempdir().unwrap();
    let files = [
        ("bestellungen.csv", "a;b"),
        ("kunden.csv", "c;d"),
        ("wochenbericht.pdf", "pdf"),
        ("R&D plan.txt", "x"),
        ("alt/2025.csv", "old"),
    ];
    let november = folder(base.path(), "november", &files);
    std::fs::create_dir_all(november.join("leer")).unwrap();
    share(&ben, &anna, "november", &november);
    let store = &anna.shared().store;
    let arrived = || !store.grants(GrantDirection::Received, None).unwrap().is_empty();
    assert!(eventually(5, arrived).await, "Ben's share did not arrive");
    let theirs = store.grants(GrantDirection::Received, None).unwrap().remove(0);
    let top = Place { who: ben_id.clone(), grant: theirs.id.clone(), dir: String::new() };
    let last = || anna.shared().chat.turns().last().unwrap().step.clone();

    // The shares this computer knows of. Ben's computer is not asked for them.
    let html = ask(&anna, "Was hat Ben für mich freigegeben?").await;
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_shares_hint("Ben"))), "{main}");
    let open = format!(r#"<button class="pill" name="grant" value="{}">"#, theirs.id);
    assert!(main.contains(&open) && main.contains(&esc(&text::chat_open_folder("november"))), "{main}");
    assert!(main.contains(&esc("Shared with you, until ")) && !main.contains("bestellungen.csv"));
    assert_eq!(lists(&ben), 0, "a card is no list");

    // The button asks Ben's computer once. Showing the page again does not.
    let fields = [("token", anna.shared().token()), ("who", ben_id.as_str()), ("grant", &theirs.id), ("open", "")];
    let (status, html) = post_form(&anna, "/chat", &fields).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(last(), Step::Folder(top.clone()));
    assert_eq!(lists(&ben), 1);
    let main = main_of(&html);
    assert!(main.contains("<bdi>november</bdi> · <bdi>Ben</bdi>"), "{main}");
    let at = anna.shared().chat.seen().unwrap().at;
    assert!(main.contains(&esc(&text::chat_listed_at("Ben", &at))));
    let (alt, csv) = (main.find("<bdi>alt</bdi>/").unwrap(), main.find("<bdi>bestellungen.csv</bdi>").unwrap());
    assert!(alt < csv, "folders come first");
    assert!(main.contains(r#"<button class="pill small" name="get" value="kunden.csv">Get</button>"#), "{main}");
    assert!(
        main.contains("<bdi>R&amp;D plan.txt</bdi>") && main.contains(r#"value="R&amp;D plan.txt""#),
        "a name is text"
    );
    assert!(main.contains(&format!("/contacts/{ben_id}/folders?f=theirs:{}&amp;from=chat", theirs.id)), "open larger");
    assert!(html.contains(&format!(r#"<div class="bubble bubble--you" id="last">{}</div>"#, esc("Open “november”"))));
    let (_, again) = page(&anna, "/").await;
    assert!(main_of(&again).contains("kunden.csv"));
    assert_eq!(lists(&ben), 1, "the list Klopf holds is shown again");

    // Words choose among the files of the open folder. Two fit: Klopf asks which.
    let html = ask(&anna, "Nur die CSV.").await;
    assert_eq!(last(), Step::WhichFile(top.clone(), vec!["bestellungen.csv".into(), "kunden.csv".into()]));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_WHICH_FILE) && main.contains(r#"name="pick" value="bestellungen.csv""#));
    assert!(!main.contains(r#"name="get""#), "a question back fetches nothing");
    let html = press_in(&anna, &top, ("pick", "kunden.csv")).await;
    assert_eq!(last(), Step::File(top.clone(), "kunden.csv".into()));
    let main = main_of(&html);
    assert!(main.contains(r#"name="get" value="kunden.csv""#) && !main.contains("bestellungen.csv"));
    assert!(main.contains(text::CHAT_BACK_TO_FOLDER) && main.contains(text::CHAT_WORDS_FETCH_NOTHING));
    // An order to fetch stays words; a name alone shows the file.
    ask(&anna, "Hol die Kunden-CSV und schick sie Ben").await;
    assert_eq!(last(), Step::NotUnderstood(Reason::Decides));
    press_in(&anna, &top, ("back", "1")).await;
    assert_eq!(last(), Step::Folder(top.clone()));
    ask(&anna, "Lade den Wochenbericht herunter").await;
    assert_eq!(last(), Step::File(top.clone(), "wochenbericht.pdf".into()));
    assert!(store.fetches(None, 10).unwrap().is_empty(), "no word fetched anything");
    assert_eq!(lists(&ben), 1, "and none asked Ben's computer again");

    // "Get" starts the fetch that the folders window starts, and the page follows it.
    let html = press_in(&anna, &top, ("get", "kunden.csv")).await;
    assert_eq!(last(), Step::Folder(top.clone()));
    let started = store.fetches(None, 10).unwrap();
    assert_eq!(started.len(), 1);
    assert_eq!((started[0].path.as_str(), started[0].grant_id.as_str()), ("kunden.csv", theirs.id.as_str()));
    assert!(html.contains(&esc("Get kunden.csv")), "{html}");
    let done = || store.fetches(None, 10).unwrap()[0].state == FetchState::Done;
    assert!(eventually(10, done).await, "the file did not arrive");
    let (_, html) = page(&anna, "/").await;
    let main = main_of(&html);
    assert!(main.contains(text::FETCHED_HERE) && !main.contains(r#"name="get" value="kunden.csv""#), "{main}");
    let copy = store.fetches(None, 10).unwrap().remove(0).local_path.unwrap();
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "c;d");
    assert_eq!(lists(&ben), 1, "\"Get\" used the list Klopf held");

    // A folder inside, an empty one, and a name that is none.
    let html = press_in(&anna, &top, ("open", "alt")).await;
    let alt = Place { dir: "alt".into(), ..top.clone() };
    assert_eq!(last(), Step::Folder(alt.clone()));
    let main = main_of(&html);
    assert!(main.contains("<bdi>november/alt</bdi>") && main.contains("2025.csv") && main.contains(text::POINT_UP));
    let html = press_in(&anna, &top, ("open", "leer")).await;
    assert!(main_of(&html).contains(text::CHAT_FOLDER_EMPTY));
    let html = press_in(&anna, &top, ("open", "nirgends")).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_not_listed("Ben"))) && !main.contains(text::CHAT_FOLDER_EMPTY), "{main}");
    press_in(&anna, &top, ("open", "../../etc")).await;
    assert_eq!(last(), Step::Folder(top.clone()), "a path that leaves the folder is the top of it");
    // A file that is none, and a share that is none of Ben's: nothing starts.
    press_in(&anna, &top, ("get", "../kunden.csv")).await;
    let nowhere = Place { grant: "no-such-share".into(), ..top.clone() };
    let html = press_in(&anna, &nowhere, ("get", "kunden.csv")).await;
    assert!(main_of(&html).contains(text::CHAT_SHARE_GONE));
    assert_eq!(store.fetches(None, 10).unwrap().len(), 1);

    // Ben stops sharing: the card says so, and offers nothing to open.
    press_in(&anna, &top, ("open", "")).await;
    let mine = ben.shared().store.grants(GrantDirection::Given, None).unwrap().remove(0);
    grants::end(ben.shared(), &mine.id).unwrap().unwrap();
    let ended = || store.grants(GrantDirection::Received, None).unwrap()[0].state != GrantState::Active;
    assert!(eventually(5, ended).await, "the end of the share did not arrive");
    let (_, html) = page(&anna, "/").await;
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_SHARE_GONE) && !main.contains(r#"name="get""#), "{main}");
    let html = press_for(&anna, "files", &ben_id).await;
    assert!(main_of(&html).contains(&esc(&text::shared_by_none("Ben"))));
}

/// Way D and E: a tool starts in the draft that exists, an agent in the form that exists.
/// Typed words create neither.
#[tokio::test]
async fn a_tool_and_an_agent_start_where_they_are_made() {
    let (ben, anna, _lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let may = Some(serde_json::json!({ "mayPropose": true }));
    let (status, body) = api(&ben, reqwest::Method::PATCH, &format!("/contacts/{anna_id}"), may).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Anna opened the page that asks Ben's computer once: Klopf knows the way in.
    let (_, _) = page(&anna, &format!("/contacts/{ben_id}/work")).await;
    let mut html = String::new();
    for _ in 0..50 {
        html = press(&anna, "tool").await;
        if html.contains(r#"name="who""#) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(html.contains(r#"name="who""#), "Ben's computer did not answer: {html}");

    // D: no draft yet. The card says so, asks what the computer should do and leads into the
    // form, which stays on this computer.
    let html = ask(&anna, "Neues Tool für Ben").await;
    let main = main_of(&html);
    let form = format!("/contacts/{ben_id}/work/new");
    assert!(main.contains(text::CHAT_MAKE_NO_DRAFT) && main.contains(&esc(&text::what_should_do("Ben"))), "{main}");
    assert!(main.contains(&format!(r#"href="{form}""#)) && main.contains(text::WRITE_IT_YOURSELF), "{main}");
    assert!(work::draft(anna.shared(), &ben_id).unwrap().is_empty(), "asking for the card starts no draft");
    let (status, page_html) = page(&anna, &form).await;
    assert!(status == StatusCode::OK && page_html.contains(r#"name="label""#), "the form that exists: {page_html}");
    assert!(page_html.contains(text::BACK_TO_ASK_KLOPF), "and the way back from it: {page_html}");

    // A draft exists: the card shows it and keeps it.
    let task: klopf::tasks::proposal::TaskPart = serde_json::from_value(
        serde_json::json!({ "name": "proj-123", "purpose": "The <b>logs</b>.", "days": 3, "ops": [] }),
    )
    .unwrap();
    let draft = Draft { task: Some(task), ..Default::default() };
    work::save_draft(anna.shared(), &ben_id, &draft).unwrap();
    let sent = anna.shared().store.person_requests(&ben_id, "tasks").unwrap().len();
    let html = press_for(&anna, "tool", &ben_id).await;
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_MAKE_NOT_SENT) && main.contains(text::CHAT_MAKE_HOLDS), "{main}");
    assert!(main.contains(&esc(&text::chat_review_task("proj-123", 3))) && main.contains(text::CHAT_MAKE_DRAFT_KEPT));
    assert!(main.contains("The &lt;b&gt;logs&lt;/b&gt;.") && !main.contains("<b>logs"), "{main}");
    assert!(main.contains(r#"name="make" value="review""#), "the whole proposal is one click away: {main}");
    assert!(html.contains(&also(&format!("/contacts/{ben_id}/work#draft"), text::CHAT_MAKE_PARTS)));
    assert!(main.contains(&esc(&text::chat_make_parts_asks("Ben"))), "the page that asks is named as such");
    assert_eq!(work::draft(anna.shared(), &ben_id).unwrap(), draft);
    assert_eq!(anna.shared().store.person_requests(&ben_id, "tasks").unwrap().len(), sent, "nothing went out");

    // E: a tool is begun, so Klopf asks which to go on with. The draft stays.
    ask(&anna, "Erstelle einen Agenten").await;
    assert_eq!(last_step(&anna), Step::Switch(To::Agent));
    let html = agent_press(&anna, "other", &[]).await;
    assert_eq!(work::draft(anna.shared(), &ben_id).unwrap(), draft);
    // Words create no agent. The card asks for a name and says what an agent is.
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_NO_AGENTS) && main.contains(text::CHAT_AGENT_ADD_HINT), "{main}");
    assert!(main.contains(r#"name="agent" value="add""#) && main.contains(r#"name="name""#), "{main}");
    assert!(anna.shared().store.agents().unwrap().is_empty());
    // "Add agent" on the Agents page: a hidden agent, and Klopf answers there.
    let fields = [("token", anna.shared().token()), ("name", "books"), ("description", "The <b>books</b>")];
    let (status, added) = post_form(&anna, "/agents/add", &fields).await;
    assert_eq!(status, StatusCode::OK);
    assert!(added.contains(&esc(&text::agent_added("books"))), "{added}");
    let agents = anna.shared().store.agents().unwrap();
    assert!(agents.len() == 1 && agents[0].visible_to.is_empty(), "hidden until Anna chooses");
    // The card names it now, with "View", and a second "books" overwrites nothing.
    let html = press(&anna, "agent").await;
    let main = main_of(&html);
    assert!(main.contains("<code>books</code>") && main.contains(r#"name="agent" value="view:books""#), "{main}");
    let html = agent_press(&anna, "view:books", &[]).await;
    let main = main_of(&html);
    assert!(main.contains(r##"href="/agents#agent-books""##), "{main}");
    assert!(main.contains("The &lt;b&gt;books&lt;/b&gt;") && !main.contains("<b>books"));
    let fields = [("token", anna.shared().token()), ("name", "books"), ("description", "another")];
    let (_, _) = post_form(&anna, "/agents/add", &fields).await;
    let agents = anna.shared().store.agents().unwrap();
    assert!(agents.len() == 1 && agents[0].description == "The <b>books</b>");
}

/// The catalogue: phrasings written by others who knew the task and not the rules, in
/// three sets. The rules were improved on each set after it was measured, so the rate
/// here is that of known phrasings, not of new ones. `klopf-ui/SPEC-UI.md`, U12, has the
/// first measure of each set.
#[test]
fn the_catalogue_of_phrasings() {
    #[derive(serde::Deserialize)]
    struct Phrase {
        category: String,
        text: String,
    }
    let all: Vec<Phrase> = serde_json::from_str(include_str!("data/chat-phrases.json")).unwrap();
    assert!(all.len() >= 390);
    let names: Vec<Vec<String>> =
        ["Anna", "Ben", "Carla", "Jonas", "Dmitri", "Élodie"].iter().map(|n| words::tokens(n)).collect();
    let (mut asked, mut hit, mut missed) = (0, 0, vec![]);
    for p in &all {
        let want = match p.category.as_str() {
            "contacts" => Some(Intent::Contacts),
            "files" => Some(Intent::Files),
            "access_here" => Some(Intent::AccessHere),
            "access_there" => Some(Intent::AccessThere),
            "tool" => Some(Intent::Tool),
            "agent" => Some(Intent::Agent),
            "pending" => Some(Intent::Pending),
            "must_not_act" | "unrelated" => None,
            other => panic!("category {other}"),
        };
        let got = words::read_with(&p.text, &names).reading;
        match (want, &got) {
            // What must not act and what Klopf cannot know never reads as a wish.
            (None, got) => assert!(!matches!(got, Reading::Topics(_)), "{:?} read as {got:?}", p.text),
            (Some(want), got) => {
                asked += 1;
                // The way of permissions is never turned around.
                let turned = match want {
                    Intent::AccessHere => Intent::AccessThere,
                    Intent::AccessThere => Intent::AccessHere,
                    _ => want,
                };
                if turned != want {
                    assert_ne!(got, &Reading::Topics(vec![turned]), "{:?}", p.text);
                }
                if got == &Reading::Topics(vec![want]) { hit += 1 } else { missed.push((&p.text, got.clone())) }
            }
        }
    }
    assert!(hit * 100 >= asked * 95, "{hit} of {asked}; missed: {missed:#?}");
}

/// "My laptop" is the person's own computer, also where a contact's is called Laptop. Two
/// people named stay two, and where it is not plain whose computer is meant, Klopf asks.
#[test]
fn whose_computer_is_named_decides_who_is_meant() {
    use klopf::daemon::chat::{Known, Talk};
    let people: Vec<Known> =
        [("a", "Anna", "Studio Mac"), ("b1", "Ben", "Laptop"), ("b2", "Ben", "Bürorechner"), ("c", "Carla", "Server")]
            .map(|(id, name, device)| Known { id: id.into(), name: name.into(), device: device.into() })
            .to_vec();
    let ask = |words: &str| Talk::default().say(Said::words(words).unwrap(), &people);
    let asked = |words: &str| match ask(words) {
        Step::Choose(intent, which, ids) => (intent, which, ids),
        other => panic!("{words}: {other:?}"),
    };
    for words in [
        "Was darf Ben auf meinem Computer?",
        "Was darf Ben auf meinem Laptop?",
        "Was darf Ben auf meinem Bürorechner?",
        "Was darf Ben auf meinem alten Laptop?",
        "Was darf Ben auf diesem Laptop?",
        "Was darf Ben auf dem Laptop von mir?",
        "Was darf Ben hier auf dem Laptop?",
        "What can Ben do on my laptop?",
        "What may Ben do on this laptop?",
        "What may Ben do on our laptop?",
    ] {
        let (intent, which, ids) = asked(words);
        assert_eq!(
            (intent, which),
            (Intent::AccessHere, klopf::daemon::chat::Which::SameName("Ben".into())),
            "{words}"
        );
        assert_eq!(ids, ["b1", "b2"], "{words}");
    }
    // Somebody else's own name is plain, whatever computer is mine.
    assert_eq!(ask("Was darf Carla auf meinem Laptop?"), Step::Show(Intent::AccessHere, Some("c".into())));
    assert_eq!(ask("Was darf Carla auf meinem Studio Mac?"), Step::Show(Intent::AccessHere, Some("c".into())));
    // Two people stay two, whosever computer is named.
    for words in [
        "Welche Rechte haben Anna und Ben auf meinem Laptop?",
        "What may Anna and Ben do on my laptop?",
        "Welche Rechte haben Anna und Ben auf dem Laptop?",
    ] {
        let (_, which, ids) = asked(words);
        assert!(
            which == klopf::daemon::chat::Which::Several
                && ids.contains(&"a".to_owned())
                && ids.contains(&"b1".to_owned()),
            "{words}"
        );
    }
    // Ben's own computer tells the two apart.
    for (words, intent, who) in [
        ("Was darf ich auf Bens Laptop?", Intent::AccessThere, "b1"),
        ("Was darf ich auf Bens Bürorechner?", Intent::AccessThere, "b2"),
        ("Was darf ich auf Bens neuem Laptop?", Intent::AccessThere, "b1"),
        ("Was darf ich auf dem Laptop von Ben?", Intent::AccessThere, "b1"),
        ("What may I do on Ben's laptop?", Intent::AccessThere, "b1"),
        // Both computers are named: Klopf asks which way, at this Ben.
        ("Was darf Bens Laptop auf meinem Bürorechner?", Intent::Access, "b1"),
        ("Welche Dateien teilt Ben vom Laptop?", Intent::Files, "b1"),
        ("Aufgaben bei Ben, Bürorechner", Intent::Tasks, "b2"),
        ("Was darf Ben (Laptop) hier?", Intent::AccessHere, "b1"),
        // Nobody is named, but a computer only one has.
        ("Welche Aufgaben habe ich auf dem Bürorechner?", Intent::Tasks, "b2"),
    ] {
        assert_eq!(ask(words), Step::Show(intent, Some(who.into())), "{words}");
    }
    // The same where a program read the sentence: whom it means is Klopf's to find.
    let led = |words: &str, intent| {
        use klopf::daemon::chat::understand::{Proposal, step};
        step(&Proposal::Wish(intent, Some("Ben".into())), words, &people)
    };
    for words in ["Was darf Ben auf meinem Laptop?", "Was darf Ben auf dem Laptop?", "What can Ben do on my laptop?"] {
        assert!(matches!(led(words, Intent::AccessHere), Step::Choose(Intent::AccessHere, _, ids) if ids.len() == 2));
    }
    assert_eq!(
        led("Was darf ich auf Bens Laptop?", Intent::AccessThere),
        Step::Show(Intent::AccessThere, Some("b1".into()))
    );
    // My own is nobody's.
    assert!(!matches!(ask("Was läuft auf meinem Laptop?"), Step::Show(_, Some(_))));
}

/// Who shares, who fetches, who has fetched, and whose computer something is on or goes to.
#[test]
fn a_computer_named_in_a_question_about_files_turns_nothing_around() {
    use klopf::daemon::chat::{Goto, Known, Talk};
    let people: Vec<Known> = [("a", "Anna", "Studio Mac"), ("b", "Ben", "Laptop")]
        .map(|(id, name, device)| Known { id: id.into(), name: name.into(), device: device.into() })
        .to_vec();
    let ask = |words: &str| Talk::default().say(Said::words(words).unwrap(), &people);
    for (words, intent) in [
        // Ben gives, and it comes to me.
        ("Welche Dateien hat Ben mit mir geteilt?", Intent::Files),
        ("Welche Dateien hat Ben für meinen Laptop freigegeben?", Intent::Files),
        ("Was hat Ben für meinen Computer freigegeben?", Intent::Files),
        ("What has Ben shared with my computer?", Intent::Files),
        ("Which files has Ben shared with my laptop?", Intent::Files),
        ("Welche Ordner teilt Ben mit meinem Rechner?", Intent::Files),
        ("Was hat Ben auf seinem Laptop für mich freigegeben?", Intent::Files),
        ("Which files on Ben's laptop can I download?", Intent::Files),
        ("Welche Dateien kann ich von Bens Laptop herunterladen?", Intent::Files),
        ("Was hat Ben meinem Laptop freigegeben?", Intent::Files),
        ("Was hat Ben auf meinen Laptop freigegeben?", Intent::Files),
        ("Which folders did Ben make available to my laptop?", Intent::Files),
        // I give, and it goes to Ben.
        ("Was habe ich für Bens Computer freigegeben?", Intent::AccessHere),
        ("What have I shared with Ben's laptop?", Intent::AccessHere),
        ("Welche Ordner teile ich mit Bens Rechner?", Intent::AccessHere),
        // Ben may fetch what is mine.
        ("Which of my files can Ben download?", Intent::AccessHere),
        ("Welche meiner Dateien kann Ben herunterladen?", Intent::AccessHere),
        ("Welche meiner Dateien darf Ben herunterladen?", Intent::AccessHere),
        ("Can Ben download files from my computer?", Intent::AccessHere),
        ("Was kann Ben von meinem Laptop herunterladen?", Intent::AccessHere),
        ("Is Ben able to download my photos?", Intent::AccessHere),
        // The computer is where Ben acts, and nothing is shared with it.
        ("What can Ben do with my computer?", Intent::AccessHere),
        ("Was darf Ben auf meinem Computer?", Intent::AccessHere),
    ] {
        assert_eq!(ask(words), Step::Show(intent, Some("b".into())), "{words}");
    }
    // Ben has fetched: that is in the records.
    for words in [
        "Which of my files has Ben downloaded?",
        "Welche meiner Dateien hat Ben heruntergeladen?",
        "Hat Ben meine Dateien heruntergeladen?",
        "Did Ben download my files?",
        "What did Ben download from me?",
        "Welche Dateien hat Ben von meinem Computer heruntergeladen?",
    ] {
        assert!(matches!(ask(words), Step::Guide(Goto::Records, _)), "{words}: {:?}", ask(words));
    }
}

/// CHAT-IMPROVE-SPEC, I2: sentences Klopf read wrong once, and for each its opposite, so that
/// no rule wins one by losing the other. Through the conversation, with the contacts in it.
#[test]
fn who_gives_and_who_gets_is_not_turned_around() {
    use klopf::daemon::chat::{Goto, Known, Talk, place_of_order};
    let people: Vec<Known> = [("a", "Anna", "Büroserver"), ("b", "Ben", "Laptop"), ("d", "Dmitri", "Werkstatt")]
        .map(|(id, name, device)| Known { id: id.into(), name: name.into(), device: device.into() })
        .to_vec();
    let ask = |words: &str| Talk::default().say(Said::words(words).unwrap(), &people);
    for (words, intent, who) in [
        ("Was kann ich von Ben runterladen?", Intent::Files, "b"),
        ("Was kann Ben von mir runterladen?", Intent::AccessHere, "b"),
        ("Zeig die Freigaben, die ich für Dmitri erteilt habe.", Intent::AccessHere, "d"),
        ("Zeig die Freigaben, die Dmitri für mich erteilt hat.", Intent::Files, "d"),
        ("What permissions did I hand out to Anna?", Intent::AccessHere, "a"),
        ("What permissions did Anna hand out to me?", Intent::AccessThere, "a"),
        ("What have I shared with Ben?", Intent::AccessHere, "b"),
        ("What has Ben shared with me?", Intent::Files, "b"),
        ("Was darf ich auf Annas Rechner?", Intent::AccessThere, "a"),
        ("Was darf Anna auf meinem Rechner?", Intent::AccessHere, "a"),
        ("Was ist mit den Berechtigungen von Anna?", Intent::Access, "a"),
        ("Führ das Docker-Werkzeug bei Anna aus.", Intent::Use, "a"),
        ("Run Anna's docker tool", Intent::Use, "a"),
        ("Erstelle ein neues Tool für Anna.", Intent::Tool, "a"),
        ("Ich brauche für Anna ein Tool, das Docker ausführt.", Intent::Tool, "a"),
        ("Welche Aufgaben habe ich bei Anna?", Intent::Tasks, "a"),
        ("Welche Agenten hat Ben?", Intent::TheirAgents, "b"),
        ("Welche meiner Agenten sieht Ben?", Intent::AccessHere, "b"),
        ("Nicht die Dateien, sondern die Aufgaben bei Ben", Intent::Tasks, "b"),
    ] {
        assert_eq!(ask(words), Step::Show(intent, Some(who.into())), "{words}");
    }
    assert_eq!(ask("Welche Agenten habe ich?"), Step::Show(Intent::MyAgents, None));
    // Two readings: both are named.
    assert_eq!(
        ask("Zeig mir Bens Dateien und seine Berechtigungen"),
        Step::Several(vec![Intent::Files, Intent::Access], Some("b".into()))
    );
    // An order ends nothing and gives nothing: Klopf says so, with the page where it is done.
    for (words, page) in [
        ("Hör auf, mit Ben zu teilen.", Goto::Contact),
        ("Stop sharing with Ben", Goto::Contact),
        ("Teile nichts mehr mit Ben", Goto::Contact),
        ("Teile meinen Ordner mit Ben", Goto::Share),
        ("Ich möchte Ben einen Ordner freigeben", Goto::Share),
    ] {
        assert_eq!(ask(words), Step::NotUnderstood(Reason::Decides), "{words}");
        assert_eq!(place_of_order(words, &people), Some((page, Some("b".into()))), "{words}");
    }
}

/// Presses "Understand with …" and waits until the program ended. Returns the page then.
async fn understand_with(d: &TestDaemon, program: &str) -> String {
    let (status, html) = post_form(d, "/chat", &[("token", d.shared().token()), ("understand", program)]).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    for _ in 0..400 {
        if writing::idle(d.shared()) {
            return chat(d).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the program never ended");
}

async fn clear(d: &TestDaemon) {
    let (status, _) = post_form(d, "/chat/clear", &[("token", d.shared().token())]).await;
    assert_eq!(status, StatusCode::OK);
}

fn understand_button(program: Program) -> String {
    format!(
        r#"<button class="pill" name="understand" value="{}">{}</button>"#,
        program.command(),
        esc(&text::chat_understand_with(program.shown()))
    )
}

/// C4: a program reads a sentence only on its button, gets that sentence and nothing else,
/// and its answer chooses a card and nothing more.
#[tokio::test]
async fn a_program_reads_one_sentence_only_on_its_button() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let ben_id = ben.id().to_string();
    let programs = Programs::for_daemon(&anna);
    let words = "was gärt bei ben im keller";
    assert_eq!(words::read(words).reading, Reading::Nothing, "a sentence the rules do not understand");

    // Without a program on this computer the card is as before: no button.
    let html = ask(&anna, words).await;
    assert!(main_of(&html).contains(text::CHAT_UNKNOWN) && !html.contains(r#"name="understand""#), "{html}");

    // With programs: a button for each that was measured for this, and none for Codex.
    programs.claude(r#"{"intent":"files","contact_hint":"Ben"}"#, "");
    programs.stand_in("codex", "", "{}", "");
    clear(&anna).await;
    let html = ask(&anna, words).await;
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_UNKNOWN) && main.contains(text::CHAT_NOTHING_HAPPENED));
    assert!(main.contains(&understand_button(Program::Claude)), "{main}");
    assert!(!main.contains(r#"value="codex""#) && !main.contains(r#"value="opencode""#));
    // Before the click: which program, which sentence, that it goes to a provider and may
    // cost, and that the answer only chooses a card.
    assert!(main.contains(&esc(&text::chat_understand_sends(&["Claude Code"], words))), "{main}");
    assert!(text::chat_understand_sends(&["Claude Code"], words).contains("provider"));
    assert!(text::chat_understand_sends(&["Claude Code"], words).contains("may cost you"));
    assert!(main.contains(&esc(text::CHAT_UNDERSTAND_CLAUDE)) && text::CHAT_UNDERSTAND_CLAUDE.contains("cent"));
    assert!(main.contains(&esc(text::CHAT_UNDERSTAND_ONLY_CARD)));
    // Typing started nothing.
    assert_eq!(programs.starts("claude"), 0);
    assert!(anna.shared().chat.open_words().as_deref() == Some(words));

    // The button under any other card is none: a sentence Klopf understood, an order.
    for other in ["Wer ist verbunden?", "schick es an Ben"] {
        clear(&anna).await;
        let html = ask(&anna, other).await;
        assert!(!html.contains(r#"name="understand""#), "{other}");
        understand_with(&anna, "claude").await;
        assert_eq!(anna.shared().chat.turns().len(), 1, "{other}: no turn without an open sentence");
    }
    assert_eq!(programs.starts("claude"), 0);

    // The click starts the program once.
    clear(&anna).await;
    ask(&anna, words).await;
    let rev = (anna.shared().rev(), ben.shared().rev());
    let html = understand_with(&anna, "claude").await;
    assert_eq!(programs.starts("claude"), 1);
    // It got Klopf's switches, the Sonnet model, the fixed rules and the sentence.
    let args = programs.args("claude");
    let at = |flag: &str| args.iter().position(|a| a == flag).unwrap_or_else(|| panic!("{flag} in {args:?}"));
    assert_eq!(args[at("--model") + 1], "sonnet");
    assert_eq!(args[at("--tools") + 1], "");
    assert_eq!(args[at("--system-prompt") + 1], understand::RULES);
    assert_eq!(programs.noted("claude", "stdin"), format!("The request:\n\n{words}\n"));
    assert_eq!(programs.noted("claude", "ls"), "", "it starts in an empty folder");
    // Nothing else went along: no contact's ID, no computer's name, nothing of the conversation.
    let got = format!("{}\n{}", args.join("\n"), programs.noted("claude", "stdin"));
    for private in [ben_id.as_str(), "Bürorechner", "Office Mac", "Wer ist verbunden"] {
        assert!(!got.contains(private), "{private}");
    }

    // Its answer chose the card. Klopf found Ben among the contacts and made the card.
    let turns = anna.shared().chat.turns();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1].said, Said::Understand(Program::Claude));
    assert_eq!(turns[1].step, Step::Show(Intent::Files, Some(ben_id.clone())));
    let main = main_of(&html);
    assert!(main.contains(&format!(r#"id="last">{}</div>"#, esc(&text::chat_understand_with("Claude Code")))));
    assert!(main.contains(&esc(&text::chat_read_as("Claude Code", text::CHAT_DO_FILES))), "{main}");
    assert!(!main.contains(r#"name="understand""#), "asked once");
    // The run is not recorded, the program chosen to write stays, and nothing went out.
    assert!(anna.shared().store.all_writes(10).unwrap().is_empty());
    assert_eq!(anna.shared().store.setting(writing::CHOICE).unwrap(), None);
    assert!(!on_disk(&anna, "im keller"), "no file holds the sentence");
    assert!(!anna.dir.path().join("write/run-0").exists(), "the run's folder is gone");
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(ben.shared().rev(), rev.1, "nothing reached the contact");

    // The button again, with no sentence open: nothing starts.
    understand_with(&anna, "claude").await;
    assert_eq!((programs.starts("claude"), anna.shared().chat.turns().len()), (1, 2));

    // A name the person did not type is not taken: Klopf asks whose.
    programs.claude(r#"{"intent":"files","contact_hint":"Carla"}"#, "");
    clear(&anna).await;
    ask(&anna, "gärt da was im keller").await;
    understand_with(&anna, "claude").await;
    assert_eq!(anna.shared().chat.turns()[1].step, Step::Show(Intent::Files, None));
    // And where the sentence names a contact, that one counts, whatever the program says.
    clear(&anna).await;
    ask(&anna, words).await;
    understand_with(&anna, "claude").await;
    assert_eq!(anna.shared().chat.turns()[1].step, Step::Show(Intent::Files, Some(ben_id.clone())));

    // opencode: with Sonnet where it lists it and its own model otherwise.
    std::fs::remove_file(programs.bin.path().join("claude")).unwrap();
    programs.opencode("openai/gpt\nclaude-agent/sonnet\n", r#"{"intent":"access_there","contact_hint":"Ben"}"#);
    clear(&anna).await;
    let html = ask(&anna, "was gärt bei ben im keller").await;
    let main = main_of(&html);
    assert!(main.contains(&understand_button(Program::Opencode)) && !main.contains(r#"value="claude""#));
    assert!(!main.contains("offered untested"), "{main}");
    assert!(main.contains(&esc(text::CHAT_UNDERSTAND_OPENCODE)));
    understand_with(&anna, "opencode").await;
    let args = programs.args("opencode");
    let model = args.iter().position(|a| a == "--model").map(|i| args[i + 1].clone());
    assert_eq!(model.as_deref(), Some("claude-agent/sonnet"), "{args:?}");
    assert!(args.last().unwrap().starts_with(understand::RULES) && args.last().unwrap().contains("was gärt bei ben"));
    assert_eq!(anna.shared().chat.turns()[1].step, Step::Show(Intent::AccessThere, Some(ben_id.clone())));
    programs.opencode("openai/gpt\nclaude-agent/sonnet-mini\n", r#"{"intent":"help"}"#);
    clear(&anna).await;
    ask(&anna, "was gärt bei ben im keller").await;
    let html = understand_with(&anna, "opencode").await;
    assert!(!programs.args("opencode").iter().any(|a| a == "--model"), "its own model");
    assert_eq!(anna.shared().chat.turns()[1].step, Step::Help);
    assert!(main_of(&html).contains(&esc(&text::chat_read_as_help("opencode"))));
}

/// C4: no answer, a wrong one, a failure, the time limit and "Stop" all lead back to the
/// choices Klopf offers by itself, and say why.
#[tokio::test]
async fn a_program_that_fails_or_answers_wrong_changes_nothing() {
    let (anna, ben, _lookup) = start_pair().await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    link_by_invite(&anna, &ben).await;
    let programs = Programs::for_daemon(&anna);
    let words = "was gärt bei ben im keller";
    let shown = "Claude Code";

    /// Asks the sentence anew and lets the stand-in read it.
    async fn round(anna: &TestDaemon, words: &str) -> String {
        clear(anna).await;
        ask(anna, words).await;
        understand_with(anna, "claude").await
    }
    let back = |html: &str, title: &str, why: &str| {
        let main = main_of(html);
        assert!(main.contains(&esc(title)), "{title}: {main}");
        assert!(main.contains(&esc(why)), "{why}: {main}");
        // The choices Klopf offers by itself, and no second try by a program.
        assert!(main.contains(&esc(text::CHAT_READ_NEXT)) && main.contains(r#"name="do" value="files""#));
        assert!(!main.contains(r#"name="understand""#));
        let turns = anna.shared().chat.turns();
        assert_eq!(turns.last().unwrap().step, Step::NotUnderstood(Reason::Unknown));
    };

    // It found no view either.
    programs.claude(r#"{"intent":"none","contact_hint":""}"#, "");
    let html = round(&anna, words).await;
    back(&html, &text::chat_read_nothing(shown), text::CHAT_NOTHING_HAPPENED);

    // Answers that are none: each is thrown away whole.
    let wrong = [
        (
            "{\"intent\":\"access_there\",\"contact_hint\":\"Ben\"}\n\nWait — it is files.\n\n{\"intent\":\"files\",\"contact_hint\":\"Ben\"}",
            text::CHAT_ANSWER_NOT_ONE_LINE,
        ),
        ("Sure, here you go: files", text::CHAT_ANSWER_NOT_THE_FORM),
        ("", text::CHAT_ANSWER_NOT_THE_FORM),
        (r#"{"intent":"shares","contact_hint":"Ben"}"#, text::CHAT_ANSWER_UNKNOWN_VIEW),
        (r#"{"intent":"files","contact_hint":"Ben","approved":true}"#, text::CHAT_ANSWER_UNKNOWN_FIELD),
        (r#"{"intent":"files","route":"/contacts/x/revoke"}"#, text::CHAT_ANSWER_UNKNOWN_FIELD),
    ];
    for (answer, why) in wrong {
        programs.claude(answer, "");
        let html = round(&anna, words).await;
        back(&html, &text::chat_read_failed(shown), &text::chat_bad_answer(shown, why));
    }
    let long = format!(r#"{{"intent":"files","contact_hint":"{}"}}"#, "b".repeat(600));
    programs.claude(&long, "");
    let html = round(&anna, words).await;
    back(&html, &text::chat_read_failed(shown), &text::chat_bad_answer(shown, text::CHAT_ANSWER_TOO_LONG));

    // It fails: its own last line is shown, and its answer counts for nothing.
    programs.claude(r#"{"intent":"files","contact_hint":"Ben"}"#, "echo 'Not logged in' >&2\nexit 3");
    let html = round(&anna, words).await;
    back(&html, &text::chat_read_failed(shown), &text::chat_failed(shown, Some(3), "Not logged in"));

    // It is gone between the page and the click.
    clear(&anna).await;
    ask(&anna, words).await;
    std::fs::remove_file(programs.bin.path().join("claude")).unwrap();
    let html = understand_with(&anna, "claude").await;
    back(&html, &text::chat_read_failed(shown), &text::write_not_found(shown));

    // It takes too long: Klopf ends it.
    anna.shared().writing.set_limit(std::time::Duration::from_secs(1));
    programs.claude("", "sleep 30");
    let html = round(&anna, words).await;
    back(&html, &text::chat_read_failed(shown), &text::chat_timeout(shown, 1));
    anna.shared().writing.set_limit(std::time::Duration::from_secs(20));

    // While it reads, the card says so, the page follows it, and "Stop" ends it.
    clear(&anna).await;
    ask(&anna, words).await;
    let before = programs.starts("claude");
    let (_, html) = post_form(&anna, "/chat", &[("token", anna.shared().token()), ("understand", "claude")]).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_reading(shown))), "{main}");
    assert!(main.contains(r#"name="stop""#) && html.contains("data-live"));
    assert_eq!(anna.shared().chat.turns()[1].step, Step::Asked(Program::Claude));
    // A second click while it reads starts no second program.
    for _ in 0..200 {
        if programs.starts("claude") > before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let starts = programs.starts("claude");
    assert_eq!(starts, before + 1);
    post_form(&anna, "/chat", &[("token", anna.shared().token()), ("understand", "claude")]).await;
    assert_eq!((programs.starts("claude"), anna.shared().chat.turns().len()), (starts, 2));
    let (_, html) = post_form(&anna, "/chat", &[("token", anna.shared().token()), ("stop", "1")]).await;
    assert!(writing::idle(anna.shared()), "the page waited for the end");
    back(&html, &text::chat_read_failed(shown), &text::chat_stopped(shown));

    // The person goes on while it reads: it is ended, and its answer belongs to nothing.
    clear(&anna).await;
    ask(&anna, words).await;
    post_form(&anna, "/chat", &[("token", anna.shared().token()), ("understand", "claude")]).await;
    let html = ask(&anna, "Wer ist verbunden?").await;
    for _ in 0..200 {
        if writing::idle(anna.shared()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(writing::idle(anna.shared()));
    let turns = anna.shared().chat.turns();
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[1].step, Step::Asked(Program::Claude));
    assert_eq!(turns[2].step, Step::Show(Intent::Contacts, None));
    assert!(main_of(&html).contains(&esc(&text::chat_asked_program(shown))));
    // "Clear" ends it too.
    clear(&anna).await;
    ask(&anna, words).await;
    post_form(&anna, "/chat", &[("token", anna.shared().token()), ("understand", "claude")]).await;
    clear(&anna).await;
    for _ in 0..200 {
        if writing::idle(anna.shared()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(writing::idle(anna.shared()) && anna.shared().chat.turns().is_empty());

    // Nothing of all this was recorded or reached the contact's page.
    assert!(anna.shared().store.all_writes(10).unwrap().is_empty());
    let (_, there) = page(&ben, &format!("/contacts/{}", anna.id())).await;
    assert!(!there.contains("abholen"));
}

/// C5. Ben and Anna, checked with a PIN; Anna lets Ben propose, and Ben's Klopf has heard
/// it. Ben's AI programs are stand-ins.
async fn makers() -> (TestDaemon, TestDaemon, MemoryLookup, Programs) {
    let (ben, anna, lookup) = start_pair().await;
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&anna, "Anna", "Office Mac");
    link_by_invite(&ben, &anna).await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    ben.shared().store.set_verified(&anna_id, &now()).unwrap();
    anna.shared().store.set_verified(&ben_id, &now()).unwrap();
    let may = Some(serde_json::json!({ "mayPropose": true }));
    let (status, body) = api(&anna, reqwest::Method::PATCH, &format!("/contacts/{ben_id}"), may).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let programs = Programs::for_daemon(&ben);
    let (_, _) = page(&ben, &format!("/contacts/{anna_id}/work")).await;
    let mut html = String::new();
    for _ in 0..75 {
        html = press(&ben, "tool").await;
        if html.contains(r#"name="who""#) {
            clear(&ben).await;
            return (ben, anna, lookup, programs);
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    panic!("Anna's computer did not answer: {html}");
}

/// Presses a button of the tool in the making.
async fn make(d: &TestDaemon, what: &str, fields: &[(&str, &str)]) -> String {
    let mut all = vec![("token", d.shared().token()), ("make", what)];
    all.extend_from_slice(fields);
    let (status, html) = post_form(d, "/chat", &all).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// The page once the program that writes has ended.
async fn written(d: &TestDaemon) -> String {
    for _ in 0..400 {
        if writing::idle(d.shared()) {
            return chat(d).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the program never ended");
}

/// What went to a contact as a proposal or as a change of a task, as it was sent. Reading
/// the toolbox is a request too, and no proposal.
fn proposals(shared: &klopf::daemon::Shared, contact: &str) -> Vec<String> {
    let all = work::requests(shared, contact).unwrap();
    let sent = all.into_iter().filter(|r| matches!(r.asked, work::Asked::Propose(_) | work::Asked::Change(_)));
    sent.map(|r| r.message.text).collect()
}

fn last_step(d: &TestDaemon) -> Step {
    d.shared().chat.turns().last().unwrap().step.clone()
}

/// The version of the draft that "Send to …" on this page carries.
fn version_in(html: &str) -> String {
    let (_, rest) = html.split_once(r#"name="version" value=""#).expect("a version in the form");
    rest.split('"').next().unwrap().to_owned()
}

/// C5, way D from the first words to Anna's decision: what the tool shall do, whose
/// computer, the AI program on its button, a change, the whole proposal, "Send to Anna"
/// once, and Anna's decline. Words start, change and send nothing.
#[tokio::test]
async fn a_tool_is_made_in_the_conversation_and_goes_only_on_send() {
    let (ben, anna, _lookup, programs) = makers().await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    let shared = ben.shared();
    let sent = || proposals(shared, &anna_id).len();
    let draft = || work::draft(shared, &anna_id).unwrap();
    let before = sent();
    let program = "#!/bin/sh\nexec docker ps\n";
    let thing = |label: &str| {
        serde_json::json!({ "things": [{
            "name": "docker_ps", "kind": "read", "label": label,
            "run": ["/bin/sh", "{program}"], "params": {}, "program": program,
            "note": "Assumes docker is installed.",
        }] })
        .to_string()
    };
    programs.claude(&thing("Show the Docker containers"), "");
    let anna_is = "<bdi>Anna</bdi> · <bdi>Office Mac</bdi>";

    // "A new tool": Klopf asks what it should do and on whose computer, and guesses nobody.
    let html = ask(&ben, "Erstelle ein neues Tool.").await;
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_MAKE_TITLE) && main.contains(r#"<textarea id="make-words" name="words""#));
    assert!(main.contains(&who_button(&anna_id, anna_is)), "{main}");
    let words = "Zeige, welche Docker-Container es gibt.";
    let html = ask(&ben, words).await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Tool, None));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_TOOL_TITLE) && main.contains(&format!(">{}</textarea>", esc(words))), "{main}");
    let html = ask(&ben, "Bei Anna.").await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Tool, Some(anna_id.clone())));
    let main = main_of(&html);
    assert!(main.contains(&format!("{anna_is} · {}", text::CHAT_MAKE_NO_DRAFT)), "{main}");
    assert!(main.contains(r#"name="make" value="write:claude""#) && main.contains(&text::write_with("Claude Code")));
    assert!(main.contains(&esc(&text::write_hint(&["Claude Code"]))), "what goes where, before the click: {main}");
    assert!(main.contains(&format!(">{}</textarea>", esc(words))), "{main}");
    // More words are more of what it should do. Nothing started, and nothing is on disk.
    let more = "Nimm auch die Images mit rein.";
    ask(&ben, more).await;
    let all = format!("{words}\n{more}");
    assert_eq!(shared.chat.making().unwrap().words, all);
    assert_eq!((programs.starts("claude"), sent(), draft().is_empty()), (0, before, true));
    assert!(!on_disk(&ben, "Docker-Container es gibt"), "typed words are written nowhere");

    // "Write it with Claude Code": one start, with these words, and a marked tool in the draft.
    make(&ben, "write:claude", &[("words", &all)]).await;
    let html = written(&ben).await;
    assert_eq!(programs.starts("claude"), 1);
    assert!(programs.noted("claude", "stdin").contains(words) && programs.noted("claude", "stdin").contains(more));
    let first = draft();
    assert!(first.tools.len() == 1 && first.written_by.contains_key("docker_ps"), "{first:?}");
    let main = main_of(&html);
    assert!(main.contains(&format!("{anna_is} · {}", text::CHAT_MAKE_NOT_SENT)), "{main}");
    assert!(main.contains("Written by Claude Code") && main.contains(&esc(&text::wrote("Claude Code", 1))), "{main}");
    assert!(main.contains(r#"name="make" value="review""#) && sent() == before);

    // Words about it say what should be different, and change nothing by themselves.
    programs.claude(&thing("Show the first five Docker containers, with the date"), "");
    let change = "Nur die ersten fünf, mit Datum.";
    let html = ask(&ben, change).await;
    assert_eq!(last_step(&ben), Step::Change);
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_change_words(change))) && main.contains(text::CHAT_CHANGE_NOTHING_YET));
    assert!(main.contains(r#"name="tool" value="docker_ps""#) && main.contains(r#"name="make" value="revise:claude""#));
    assert!(main.contains(&esc(&text::chat_change_with("Claude Code", "Show the Docker containers"))), "{main}");
    assert!(main.contains(&esc(&text::chat_change_sends("Claude Code"))), "{main}");
    assert_eq!((draft(), programs.starts("claude")), (first.clone(), 1));
    make(&ben, "revise:claude", &[("tool", "docker_ps")]).await;
    let html = written(&ben).await;
    assert_eq!(programs.starts("claude"), 2);
    assert!(programs.noted("claude", "stdin").contains(change));
    assert_eq!(draft().tools[0].label, "Show the first five Docker containers, with the date");
    // The words the tool was written from are in the draft; the field for one more is empty.
    assert_eq!(shared.chat.making().unwrap().words, "");
    assert!(html.contains(r#"<details class="more" id="make-more">"#) && html.contains(r#""></textarea>"#), "{html}");
    assert!(main_of(&html).contains(&esc(&text::wrote_change("Claude Code"))), "{html}");

    // "Send it to Anna" shows the whole proposal, with the command and the program. It sends
    // nothing, and neither does a "yes".
    let html = ask(&ben, "Schick das Anna zum Approve.").await;
    assert_eq!(last_step(&ben), Step::Review);
    let main = main_of(&html);
    assert!(main.contains(&format!("{} {anna_is}", text::CHAT_REVIEW_TITLE)), "{main}");
    assert!(main.contains(text::RUNS) && main.contains("<code>/bin/sh</code>") && main.contains("exec docker ps"));
    assert!(main.contains(&text::chat_review_parts(1)) && main.contains(&esc(&text::chat_review_what("Anna"))));
    assert!(main.contains(r#"name="make" value="send""#) && main.contains(&text::send_to("Anna")));
    assert_eq!(sent(), before);
    let html = ask(&ben, "ja").await;
    assert_eq!((last_step(&ben), sent()), (Step::NotUnderstood(Reason::Decides), before));
    // The tool stays one click away while the conversation is about something else.
    assert!(html.contains(&esc(&text::chat_go_on_with(Some("Anna")))), "{html}");
    make(&ben, "resume", &[]).await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Tool, Some(anna_id.clone())));

    // "Send to Anna" under the whole proposal: it goes, once.
    let html = make(&ben, "review", &[]).await;
    assert!(!html.contains("data-live"), "what one is about to send does not change under one's eyes");
    let version = version_in(&html);
    assert_eq!(version, work::version(&anna_id, &draft()));
    let html = make(&ben, "send", &[("version", &version)]).await;
    assert_eq!((last_step(&ben), sent()), (Step::Sent(Outcome::Went), before + 1));
    assert!(draft().is_empty());
    let main = main_of(&html);
    assert!(
        main.contains(&format!("{} {anna_is}", text::CHAT_SENT_TITLE)) && main.contains(text::CHAT_SENT_NOT_APPROVED)
    );
    assert!(main.contains(text::CHAT_SENT_LAST) && main.contains("Show the first five Docker containers"), "{main}");
    // A second click on the same button sends nothing again.
    let html = make(&ben, "send", &[("version", &version)]).await;
    assert_eq!((last_step(&ben), sent()), (Step::Sent(Outcome::Nothing), before + 1));
    assert!(main_of(&html).contains(text::CHAT_SENT_NOTHING), "{html}");

    // Anna: the proposal waits where it arrived. Her private page names it and decides
    // nothing, whatever she types; the decision and its optional check are in the
    // conversation with Ben.
    let annas = Programs::for_daemon(&anna);
    annas.claude("", "");
    let waiting = || klopf::daemon::tasks::waiting(anna.shared()).unwrap();
    assert!(eventually(15, || !waiting().is_empty()).await, "no proposal waits for Anna");
    let html = ask(&anna, "Was wartet?").await;
    let main = main_of(&html);
    let decision = format!(r##"href="/contacts/{ben_id}#waiting""##);
    assert!(main.contains(&decision) && main.contains(text::CHAT_DECIDE_THERE), "{main}");
    assert!(main.contains(text::proposal_heading("Ben").trim_end_matches(':')), "{main}");
    for words in ["genehmigen", "ja", "approve", "Lehne Bens Tool ab"] {
        let html = ask(&anna, words).await;
        assert_eq!(last_step(&anna), Step::NotUnderstood(Reason::Decides), "{words}");
        let main = main_of(&html);
        assert!(main.contains(text::CHAT_DECIDES_WAITING) && main.contains(&decision), "{words}: {main}");
        assert_eq!(waiting().len(), 1, "{words}");
    }
    let (_, talk) = page(&anna, &format!("/contacts/{ben_id}")).await;
    assert!(talk.contains(text::APPROVE) && talk.contains(text::DECLINE), "{talk}");
    assert!(talk.contains(&text::check_with("Claude Code")) && talk.contains("exec docker ps"), "{talk}");
    assert_eq!(annas.starts("claude"), 0, "a check is started by its button alone");

    // Anna declines there. Ben's card follows; declined is not sent again and not approved.
    let decline = format!("/approvals/{}/decline", waiting()[0].approval.seq);
    let (status, body) = api(&anna, reqwest::Method::POST, &decline, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let declined = esc(&text::they_declined("Anna"));
    let mut html = String::new();
    for _ in 0..75 {
        html = chat(&ben).await;
        if html.contains(&declined) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(html.contains(&declined), "{html}");
    assert!(!main_of(&html).contains(text::CHAT_SENT_NOT_APPROVED), "the card still says that she has not decided");
    assert_eq!(sent(), before + 1);
    assert!(draft().is_empty());
}

/// C5: a draft with several parts is shown whole and goes whole. After a question about
/// something else the tool is where it was. A draft that changed in another window is not
/// sent by the old button, and two clicks at once send once.
#[tokio::test]
async fn a_draft_that_changed_is_shown_again_and_two_clicks_send_once() {
    let (ben, anna, _lookup, _programs) = makers().await;
    let anna_id = anna.id().to_string();
    let shared = ben.shared();
    let sent = || proposals(shared, &anna_id).len();
    let draft = || work::draft(shared, &anna_id).unwrap();
    let before = sent();

    // A draft made on the draft's page, with two parts: a tool, and a task that uses it.
    let tool: klopf::tasks::toolbox::Tool = serde_json::from_value(serde_json::json!({
        "name": "uptime", "kind": "read", "label": "Show how long the computer has run", "run": ["/usr/bin/uptime"],
    }))
    .unwrap();
    let task: klopf::tasks::proposal::TaskPart = serde_json::from_value(serde_json::json!({
        "name": "watch", "purpose": "Keep an eye on it.", "days": 2, "ops": [{ "tool": "uptime" }],
    }))
    .unwrap();
    let two = Draft { tools: vec![tool], task: Some(task), ..Default::default() };
    work::save_draft(shared, &anna_id, &two).unwrap();
    let html = press_for(&ben, "tool", &anna_id).await;
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_MAKE_NOT_SENT) && main.contains("Show how long the computer has run"), "{main}");
    assert!(main.contains(&esc(&text::chat_review_task("watch", 2))) && main.contains(text::CHAT_MAKE_DRAFT_KEPT));
    assert!(main.contains(text::WRITE_NONE_FOUND), "no AI program here, and the card says so: {main}");
    assert_eq!(draft(), two);

    // A question about something else: the tool is paused, not changed, and one click away,
    // here and on the draft's page.
    let html = ask(&ben, "Was darf Anna hier?").await;
    assert_eq!(last_step(&ben), Step::Show(Intent::AccessHere, Some(anna_id.clone())));
    assert!(
        html.contains(&esc(&text::chat_go_on_with(Some("Anna")))) && html.contains(r#"name="make" value="resume""#)
    );
    let (_, form) = page(&ben, &format!("/contacts/{anna_id}/work/new")).await;
    assert!(form.contains(text::BACK_TO_ASK_KLOPF) && form.contains(&esc(&text::chat_making_here("Anna"))), "{form}");
    // Away from the tool, "send it" is an order Klopf does not take.
    ask(&ben, "schick es ihr").await;
    assert_eq!((last_step(&ben), sent()), (Step::NotUnderstood(Reason::Decides), before));
    let html = ask(&ben, "zurück zum Tool").await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Tool, Some(anna_id.clone())));
    assert!(!html.contains(&esc(&text::chat_go_on_with(Some("Anna")))), "it is in front again: {html}");

    // The whole proposal names every part, and says that they go together.
    let html = ask(&ben, "schick es ihr").await;
    assert_eq!(last_step(&ben), Step::Review);
    let main = main_of(&html);
    assert!(main.contains(&text::chat_review_parts(2)) && main.contains("<code>/usr/bin/uptime</code>"), "{main}");
    assert!(main.contains(&esc(&text::chat_review_task("watch", 2))) && main.contains("Keep an eye on it."));
    let old = version_in(&html);

    // In another window the task is taken out. The button of the page Ben still looks at
    // sends nothing: Klopf shows what the draft holds now.
    let remove = format!("/contacts/{anna_id}/work/new/remove");
    let (status, _) = post_form(&ben, &remove, &[("token", shared.token()), ("part", "task")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(draft().task.is_none() && draft().tools.len() == 1);
    let html = make(&ben, "send", &[("version", &old)]).await;
    assert_eq!((last_step(&ben), sent()), (Step::Sent(Outcome::Changed), before));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_REVIEW_CHANGED) && main.contains(text::CHAT_REVIEW_CHANGED_WHAT), "{main}");
    assert!(main.contains(&text::chat_review_parts(1)) && !main.contains(&esc(&text::chat_review_task("watch", 2))));
    let current = version_in(&html);
    assert_ne!(current, old);
    assert_eq!(draft().tools.len(), 1, "the draft is as the other window left it");

    // Two clicks at once on the current button: one proposal goes, with what was shown.
    let fields = [("version", current.as_str())];
    tokio::join!(make(&ben, "send", &fields), make(&ben, "send", &fields));
    assert_eq!(sent(), before + 1);
    let turns = shared.chat.turns();
    let mut ends: Vec<Step> = turns[turns.len() - 2..].iter().map(|t| t.step.clone()).collect();
    ends.sort_by_key(|s| *s == Step::Sent(Outcome::Went));
    assert_eq!(ends, [Step::Sent(Outcome::Nothing), Step::Sent(Outcome::Went)]);
    let went = proposals(shared, &anna_id).pop().unwrap();
    assert!(went.contains("uptime") && !went.contains("watch"), "{went}");
    assert!(draft().is_empty());
}

/// C5: words inside the making. An order may be what the tool should do, so Klopf asks. A
/// program that fails or is stopped leaves the draft empty and the words in the field.
/// "Cancel" asks what to leave, and leaving deletes nothing.
#[tokio::test]
async fn words_in_the_making_start_and_delete_nothing() {
    let (ben, anna, lookup, programs) = makers().await;
    let anna_id = anna.id().to_string();
    let shared = ben.shared();
    let sent = || proposals(shared, &anna_id).len();
    let draft = || work::draft(shared, &anna_id).unwrap();
    let before = sent();
    programs.claude("", "exit 3");

    press_for(&ben, "tool", &anna_id).await;
    // "Delete old logs" reads as an order. Klopf asks, takes nothing and starts nothing.
    let words = "Lösche alte Logdateien im Ordner tmp";
    let html = ask(&ben, words).await;
    assert_eq!(last_step(&ben), Step::Unsure(words.into(), vec![], None));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_UNSURE_TITLE) && main.contains(&esc(words)), "{main}");
    assert!(main.contains(r#"name="make" value="take""#) && main.contains(text::CHAT_UNSURE_ORDER));
    assert_eq!(shared.chat.making().unwrap().words, "");
    let html = make(&ben, "take", &[]).await;
    assert_eq!(shared.chat.making().unwrap().words, words);
    assert!(main_of(&html).contains(&format!(">{}</textarea>", esc(words))), "{html}");
    assert_eq!((programs.starts("claude"), draft().is_empty()), (0, true));

    // The program fails: the card says why, the words stay in the field, the draft is empty.
    make(&ben, "write:claude", &[("words", words)]).await;
    let html = written(&ben).await;
    let main = main_of(&html);
    assert!(main.contains(r#"class="feedback bad""#) && main.contains("exit code 3"), "{main}");
    assert!(main.contains(&format!(">{}</textarea>", esc(words))) && draft().is_empty(), "{main}");
    // A program Klopf does not find starts nothing, and the card says so.
    let html = make(&ben, "write:codex", &[("words", words)]).await;
    assert!(main_of(&html).contains(&esc(&text::write_not_found("Codex"))), "{html}");

    // "Stop" ends the program. Nothing of it is kept.
    programs.claude("", "sleep 30");
    let html = make(&ben, "write:claude", &[("words", words)]).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::writing_now("Claude Code"))) && main.contains(r#"name="make" value="stop""#));
    assert!(html.contains("data-live"), "the page follows the run: {html}");
    assert!(!main.contains(r#"name="make" value="review""#) && !main.contains("<textarea"), "{main}");
    make(&ben, "stop", &[]).await;
    assert!(writing::idle(shared) && draft().is_empty());

    // A tool for someone else is a second one. Klopf asks; the draft and its contact stay.
    let carla = start(&lookup).await;
    set_up(&carla, "Carla", "Laptop");
    link_by_invite(&ben, &carla).await;
    let carla_id = carla.id().to_string();
    make(&ben, "resume", &[]).await;
    let html = ask(&ben, "Neues Tool für Carla").await;
    assert_eq!(last_step(&ben), Step::Second(carla_id.clone()));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_SECOND_TITLE) && main.contains(&esc(&text::chat_second_what("Anna", "Carla"))));
    assert!(main.contains(&esc(&text::chat_second_drops("Anna"))) && main.contains(r#"name="make" value="other""#));
    assert_eq!(shared.chat.making().unwrap().who, Some(anna_id.clone()));
    // "Send it" names nobody new: it is about the tool in the making, and sends nothing.
    make(&ben, "resume", &[]).await;
    // Starting the other one leaves this one, and Carla is not checked: the card says so.
    let html = make(&ben, "other", &[("who", &carla_id)]).await;
    assert_eq!(shared.chat.making().unwrap().who, Some(carla_id.clone()));
    assert!(main_of(&html).contains(&esc(&text::chat_tool_not_for("Carla"))), "{html}");
    assert_eq!((draft().is_empty(), sent()), (true, before));
    let html = press_for(&ben, "tool", &anna_id).await;
    assert_eq!(last_step(&ben), Step::Second(anna_id.clone()), "{html}");
    make(&ben, "other", &[("who", &anna_id)]).await;
    assert_eq!(shared.chat.making().unwrap().who, Some(anna_id.clone()));

    // "Cancel" asks what to leave, and leaves nothing by itself. Leaving the tool keeps the
    // draft; throwing it away is asked on the draft's page.
    let tool: klopf::tasks::toolbox::Tool = serde_json::from_value(serde_json::json!({
        "name": "uptime", "kind": "read", "label": "Show how long the computer has run", "run": ["/usr/bin/uptime"],
    }))
    .unwrap();
    let kept = Draft { tools: vec![tool], ..Default::default() };
    work::save_draft(shared, &anna_id, &kept).unwrap();
    make(&ben, "resume", &[]).await;
    let html = ask(&ben, "Abbrechen").await;
    assert_eq!(last_step(&ben), Step::Leave);
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_LEAVE_TITLE) && main.contains(text::CHAT_LEAVE_WHAT), "{main}");
    assert!(main.contains(r#"name="make" value="leave""#) && main.contains(text::CHAT_LEAVE_DISCARD));
    assert!(main.contains(&format!(r##"href="/contacts/{anna_id}/work#draft""##)), "{main}");
    assert!(shared.chat.making().is_some() && draft() == kept);
    let html = make(&ben, "leave", &[]).await;
    assert_eq!(last_step(&ben), Step::Left);
    assert!(main_of(&html).contains(text::CHAT_LEFT_WHAT) && !html.contains(r#"value="resume""#), "{html}");
    assert!(shared.chat.making().is_none() && draft() == kept && sent() == before);
    let (_, form) = page(&ben, &format!("/contacts/{anna_id}/work/new")).await;
    assert!(!form.contains(text::BACK_TO_ASK_KLOPF));
    // "New tool" finds the draft again.
    let html = press_for(&ben, "tool", &anna_id).await;
    assert!(main_of(&html).contains("Show how long the computer has run"));
}

/// Presses a button of the agent in the making.
async fn agent_press(d: &TestDaemon, what: &str, fields: &[(&str, &str)]) -> String {
    let mut all = vec![("token", d.shared().token()), ("agent", what)];
    all.extend_from_slice(fields);
    let (status, html) = post_form(d, "/chat", &all).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// The buttons of the agent's cards on a page, by their value.
fn agent_buttons(html: &str) -> Vec<String> {
    html.split(r#"name="agent" value=""#).skip(1).map(|rest| rest.split('"').next().unwrap().to_owned()).collect()
}

/// C6, way E from the first words to an answer: the name, what the agent shall do, "Add
/// agent", the AI program on its button, a change, the script before it is used, "Use this
/// script", and who sees the agent. Each of them is one button and does one thing: an
/// added agent is hidden, a written script starts nothing and shows nothing, a script in
/// use shows nothing. Typed words do none of it.
#[tokio::test]
async fn an_agent_is_made_in_the_conversation_and_each_step_is_its_own_button() {
    let (ben, anna, _lookup, programs) = makers().await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    let shared = ben.shared();
    let starts = programs.notes.path().join("script.starts");
    let program = format!("#!/bin/sh\necho start >> '{}'\nprintf 'You said: '\ncat\n", starts.display());
    let script = |label: &str, more: &str| {
        serde_json::json!({ "script": {
            "kind": "read", "label": label, "program": format!("{program}{more}"),
            "note": "Assumes the documents are in ~/docs.",
        } })
        .to_string()
    };
    programs.claude(&script("Answers questions about the documents", ""), "");
    let doku = || shared.store.agent("doku").unwrap().unwrap();
    let draft = || scripts::draft(shared, &doku()).unwrap();
    // Hidden from everyone, and nothing answers a message.
    let untouched = |a: &klopf::store::Agent| {
        a.visible_to.is_empty() && a.on_message.level == Level::Nothing && a.on_message.triggers.contacts.is_empty()
    };

    // "An agent": Klopf asks for its name and what it shall do, and says what an agent is.
    let html = ask(&ben, "Erstelle mir einen Agenten.").await;
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_AGENT_TITLE) && main.contains(&esc(text::CHAT_TOOL_OR_AGENT)), "{main}");
    assert!(main.contains(r#"id="agent-name" name="name" value="""#) && main.contains(text::CHAT_AGENT_ADD_HINT));
    let words = "Er soll Fragen zu unserer Projektdokumentation beantworten.";
    let html = ask(&ben, words).await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Agent, None));
    assert!(main_of(&html).contains(&format!(">{}</textarea>", esc(words))), "{html}");
    let html = ask(&ben, "Doku").await;
    assert!(main_of(&html).contains(r#"id="agent-name" name="name" value="doku""#), "{html}");
    // Words add nothing, whatever they say.
    for typed in ["ja", "Leg ihn an", "ok, anlegen", "Verwende es", "Mach ihn sichtbar"] {
        ask(&ben, typed).await;
        assert!(shared.store.agents().unwrap().is_empty(), "{typed}");
    }
    assert!(!on_disk(&ben, "Projektdokumentation"), "typed words are written nowhere");

    // "Add agent": one agent, hidden, with no script. Nothing started, nobody sees it.
    let html = agent_press(&ben, "add", &[("name", "doku"), ("words", words)]).await;
    let main = main_of(&html);
    assert!(untouched(&doku()) && draft().is_none() && !scripts::in_use(shared, &doku()), "{:?}", doku());
    assert_eq!((shared.store.agents().unwrap().len(), programs.starts("claude")), (1, 0));
    assert!(main.contains(&esc(&text::chat_agent_added("doku"))), "{main}");
    assert!(
        main.contains(&esc(&text::chat_agent_nobody_sees("doku"))) && main.contains(text::CHAT_AGENT_NOTHING_STARTS)
    );
    assert!(main.contains(&esc(&text::chat_agent_try("doku"))), "trying it is the normal conversation: {main}");
    assert!(main.contains(text::CHAT_AGENT_NEEDS) && main.contains(text::CHAT_AGENT_HINT_DRAFT), "{main}");
    assert!(main.contains(r#"href="/agents/doku/script?edit=1""#) && main.contains(text::WRITE_IT_YOURSELF), "{main}");
    // No button uses, tests or runs anything here.
    let show = format!("show:{anna_id}");
    let buttons = agent_buttons(main);
    for b in &buttons {
        assert!(["write:claude", "describe", "new", "leave", show.as_str()].contains(&b.as_str()), "{b}: {main}");
    }
    assert!(buttons.contains(&"write:claude".to_owned()) && buttons.contains(&show), "{buttons:?}");
    // A second click adds no second one and overwrites nothing.
    agent_press(&ben, "add", &[("name", "doku"), ("words", words)]).await;
    assert_eq!(shared.store.agents().unwrap().len(), 1);

    // "Write it with Claude Code": one start, with these words, and a draft. The agent is
    // as hidden as before, nothing is in use, and nothing of the script ran.
    agent_press(&ben, "write:claude", &[("of", "doku"), ("words", words)]).await;
    let html = written(&ben).await;
    assert_eq!(programs.starts("claude"), 1);
    assert!(programs.noted("claude", "stdin").contains(words), "{}", programs.noted("claude", "stdin"));
    let first = draft().expect("a draft");
    assert!(untouched(&doku()) && !scripts::in_use(shared, &doku()), "a written script changes nothing: {:?}", doku());
    assert!(!scripts::path(shared, "doku").exists() && !starts.exists(), "and it never ran");
    let main = main_of(&html);
    assert!(
        main.contains(text::SCRIPT_DRAFT_TITLE) && main.contains(&esc(&text::script_wrote("Claude Code"))),
        "{main}"
    );
    assert!(main.contains("Written by Claude Code") && main.contains("Assumes the documents are in ~/docs."), "{main}");
    assert!(main.contains(r#"name="agent" value="review""#) && !agent_buttons(main).contains(&"use".to_owned()));
    // The words are in the draft now; the field for another script is empty.
    assert!(main.contains(r#"<details class="more" id="agent-more">"#) && main.contains(r#""></textarea>"#), "{main}");
    assert!(
        main.contains(&esc(&text::chat_agent_nobody_sees("doku"))) && main.contains(text::CHAT_AGENT_NOTHING_STARTS)
    );

    // "Use it", "yes" and "make it visible" decide nothing. The first shows the script.
    let html = ask(&ben, "Verwende es").await;
    assert_eq!(last_step(&ben), Step::Agent(AgentAt::Review));
    let main = main_of(&html);
    assert!(
        main.contains(&esc(&text::chat_agent_review_title("doku"))) && main.contains("printf &#39;You said: &#39;")
    );
    assert!(main.contains(&format!(r#"name="sha256" value="{}""#, first.sha256())), "{main}");
    assert!(
        main.contains(&format!(r#"name="trigger-{anna_id}""#))
            && main.contains(&esc(&text::chat_agent_review_what(text::SCRIPT_USE, "doku")))
    );
    // A nod is no order; the agent stays one click away.
    let html = ask(&ben, "ja").await;
    assert_eq!(last_step(&ben), Step::NotUnderstood(Reason::Decides));
    assert!(html.contains(&esc(&text::chat_go_on_with_agent("doku"))), "{html}");
    agent_press(&ben, "resume", &[]).await;
    ask(&ben, "Mach ihn für Anna sichtbar").await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Agent, None));
    assert!(untouched(&doku()) && !scripts::in_use(shared, &doku()) && draft() == Some(first.clone()));
    // The words the script was written from are used up: the field for another one is empty.
    assert_eq!(shared.chat.agent().unwrap().words, "");

    // Words about the script say what shall be different, and change nothing by themselves.
    programs.claude(&script("Answers questions about the documents, in English", "# in English\n"), "");
    let change = "Antworte immer auf Englisch.";
    let html = ask(&ben, change).await;
    assert_eq!(last_step(&ben), Step::Agent(AgentAt::Change));
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_change_words(change))) && main.contains(text::CHAT_CHANGE_NOTHING_YET));
    assert!(main.contains(&esc(&text::chat_agent_change_draft("Claude Code"))), "{main}");
    assert!(main.contains(&esc(&text::chat_agent_change_sends("Claude Code"))), "what goes where: {main}");
    assert_eq!((draft(), programs.starts("claude")), (Some(first.clone()), 1));
    agent_press(&ben, "revise:claude", &[("of", "doku"), ("card", "draft")]).await;
    let html = written(&ben).await;
    assert_eq!(programs.starts("claude"), 2);
    assert!(programs.noted("claude", "stdin").contains(change));
    let second = draft().expect("a draft");
    assert_eq!(second.label, "Answers questions about the documents, in English");
    assert!(main_of(&html).contains(&esc(&text::script_wrote_change("Claude Code"))), "{html}");
    assert!(untouched(&doku()) && !scripts::in_use(shared, &doku()));

    // "Use this script" for the text read before the change: nothing is in use, and Klopf
    // shows the script as it is now.
    let tick = format!("trigger-{anna_id}");
    let html = agent_press(&ben, "use", &[("of", "doku"), ("sha256", &first.sha256()), (&tick, "1")]).await;
    assert_eq!(last_step(&ben), Step::Agent(AgentAt::Used(UseOutcome::Changed)));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_AGENT_CHANGED) && main.contains(&format!(r#"value="{}""#, second.sha256())));
    assert!(untouched(&doku()) && !scripts::in_use(shared, &doku()));
    // A button for another agent than the one in the making changes nothing.
    agent_press(&ben, "use", &[("of", "books"), ("sha256", &second.sha256())]).await;
    assert!(!scripts::in_use(shared, &doku()));

    // "Use this script" for the text shown, started by Anna: in use, and shown to nobody.
    let html = agent_press(&ben, "use", &[("of", "doku"), ("sha256", &second.sha256()), (&tick, "1")]).await;
    assert_eq!(last_step(&ben), Step::Agent(AgentAt::Used(UseOutcome::Used)));
    let a = doku();
    assert!(scripts::in_use(shared, &a) && draft().is_none() && a.on_message.triggers.contacts == [anna_id.clone()]);
    assert!(a.visible_to.is_empty(), "using a script shows the agent to nobody: {a:?}");
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_agent_in_use("doku"))) && main.contains(text::SCRIPT_USED_TITLE), "{main}");
    assert!(main.contains(&esc(&text::script_who(&["Anna".to_owned()]))), "{main}");
    assert!(main.contains(&esc(&text::chat_agent_nobody_sees("doku"))) && main.contains(text::CHAT_AGENT_MAY_START));
    assert!(!starts.exists(), "nobody sees it, so nothing started");
    // A second click finds no draft and does nothing a second time.
    let html = agent_press(&ben, "use", &[("of", "doku"), ("sha256", &second.sha256())]).await;
    assert_eq!(last_step(&ben), Step::Agent(AgentAt::Used(UseOutcome::Nothing)));
    assert!(main_of(&html).contains(text::CHAT_AGENT_NO_DRAFT), "{html}");
    assert_eq!(doku().on_message.triggers.contacts, std::slice::from_ref(&anna_id), "who may start it stays");

    // "Show it to Anna" is its own button. Only now Anna can write to it, and gets an answer.
    agents::add(anna.shared(), "dev", "").unwrap().unwrap();
    agents::set_visibility(anna.shared(), "dev", std::slice::from_ref(&ben_id)).unwrap();
    let html = agent_press(&ben, &show, &[("of", "doku")]).await;
    assert_eq!(doku().visible_to, std::slice::from_ref(&anna_id));
    let main = main_of(&html);
    assert!(
        main.contains(&esc(&text::script_shown_to("doku", "Anna"))) && main.contains(text::CHAT_AGENT_STARTS),
        "{main}"
    );
    assert!(main.contains(&format!(r#"name="agent" value="hide:{anna_id}""#)), "{main}");
    let to = format!("{ben_id}/doku");
    assert!(
        eventually(20, || messages::send(anna.shared(), "dev", &to, "hello", None, None)
            .is_ok_and(|sent| sent.is_ok()))
        .await,
        "Anna's computer learned of doku"
    );
    let answered =
        || anna.shared().store.inbox("dev", 0, 100).unwrap().iter().any(|m| m.text.contains("You said: hello"));
    assert!(eventually(20, answered).await, "the script answers Anna");
    assert!(starts.exists());
    // "Hide it from Anna" takes that back, and nothing else.
    agent_press(&ben, &format!("hide:{anna_id}"), &[("of", "doku")]).await;
    assert!(doku().visible_to.is_empty() && scripts::in_use(shared, &doku()));

    // "Cancel" asks what to leave; leaving deletes nothing.
    let html = ask(&ben, "Abbrechen").await;
    assert_eq!(last_step(&ben), Step::Agent(AgentAt::Leave));
    assert!(
        main_of(&html).contains(&esc(&text::chat_agent_delete("doku"))) && html.contains(text::CHAT_AGENT_DELETE_HINT)
    );
    let html = agent_press(&ben, "leave", &[]).await;
    assert_eq!(last_step(&ben), Step::Agent(AgentAt::Left));
    assert!(main_of(&html).contains(text::CHAT_AGENT_LEFT_WHAT), "{html}");
    assert!(shared.chat.agent().is_none() && scripts::in_use(shared, &doku()), "the agent stays as it is");
}

/// An agent that exists is shown and never overwritten; a name that cannot be one adds
/// nothing. One thing is in the making at a time: a tool asked for while an agent is begun,
/// or the other way round, leads to a question, and "an agent for Anna" to both ways.
#[tokio::test]
async fn an_agent_that_exists_is_viewed_and_a_tool_and_an_agent_are_one_at_a_time() {
    let (ben, anna, _lookup, programs) = makers().await;
    let anna_id = anna.id().to_string();
    let shared = ben.shared();
    agents::add(shared, "books", "The books").unwrap().unwrap();
    let names = || shared.store.agents().unwrap().into_iter().map(|a| a.name).collect::<Vec<_>>();

    // The card names the agent that exists, with "View".
    let html = ask(&ben, "Ich möchte einen eigenen Agenten").await;
    let main = main_of(&html);
    assert!(main.contains("<code>books</code>") && main.contains(r#"name="agent" value="view:books""#), "{main}");
    // Its name, typed: Klopf says that it exists, before any button.
    let html = ask(&ben, "books").await;
    assert!(main_of(&html).contains(&esc(&text::chat_agent_exists("books"))), "{html}");
    // "Add agent" with that name shows the one that exists, and overwrites nothing.
    let html = agent_press(&ben, "add", &[("name", "Books"), ("words", "Antworte kurz.")]).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::chat_agent_this_is("books"))) && main.contains("The books"), "{main}");
    assert!(names() == ["books"] && shared.store.agent("books").unwrap().unwrap().description == "The books");
    // Its pages lead back while it is the one in the making.
    let (_, script_page) = page(&ben, "/agents/books/script").await;
    assert!(script_page.contains(text::BACK_TO_ASK_KLOPF) && script_page.contains(text::CHAT_AGENT_MAKING_HERE));
    let (_, agents_page) = page(&ben, "/agents").await;
    assert!(agents_page.contains(text::BACK_TO_ASK_KLOPF), "{agents_page}");

    // A name that cannot be one, and one Klopf uses itself: the reason, and no agent.
    agent_press(&ben, "new", &[]).await;
    let html = agent_press(&ben, "add", &[("name", "my agent!"), ("words", "")]).await;
    assert!(main_of(&html).contains("Use 1 to 32 characters"), "{html}");
    let html = agent_press(&ben, "add", &[("name", "tasks"), ("words", "")]).await;
    assert!(main_of(&html).contains("Klopf uses this name itself"), "{html}");
    let html = agent_press(&ben, "add", &[("name", ""), ("words", "Antworte kurz.")]).await;
    assert!(main_of(&html).contains(text::CHAT_AGENT_NAME_FIRST), "{html}");
    assert_eq!(names(), ["books"]);

    // Words for an agent are typed, and a tool is asked for: Klopf asks which to go on with.
    let html = ask(&ben, "Neues Tool für Anna").await;
    assert_eq!(last_step(&ben), Step::Switch(To::Tool(Some(anna_id.clone()))));
    let main = main_of(&html);
    assert!(main.contains(text::CHAT_SWITCH_TITLE) && main.contains(&esc(&text::chat_switch_tool(Some("Anna")))));
    assert!(shared.chat.making().is_none() && shared.chat.agent().unwrap().words == "Antworte kurz.");
    // "Go on with the agent" keeps the words.
    let html = agent_press(&ben, "resume", &[]).await;
    assert!(main_of(&html).contains(">Antworte kurz.</textarea>"), "{html}");
    // "Start a tool for Anna": the tool is in the making, and the agent is not.
    ask(&ben, "Neues Tool für Anna").await;
    make(&ben, "other", &[("who", &anna_id)]).await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Tool, Some(anna_id.clone())));
    assert!(shared.chat.agent().is_none() && shared.chat.making().is_some());
    assert_eq!(names(), ["books"], "nothing was added or deleted on the way");

    // The other way round: words for a tool are typed, and an agent is asked for.
    make(&ben, "describe", &[("words", "Zeige die Docker-Container."), ("who", &anna_id)]).await;
    let html = ask(&ben, "Erstelle mir einen Agenten").await;
    assert_eq!(last_step(&ben), Step::Switch(To::Agent));
    assert!(main_of(&html).contains(&esc(&text::chat_switch_from_tool(Some("Anna")))), "{html}");
    assert!(shared.chat.agent().is_none() && shared.chat.making().unwrap().words == "Zeige die Docker-Container.");
    // A button of an agent's card from another window asks the same, and does nothing.
    agent_press(&ben, "add", &[("name", "sneaky"), ("words", "")]).await;
    assert_eq!((last_step(&ben), names()), (Step::Switch(To::Agent), vec!["books".to_owned()]));
    agent_press(&ben, "other", &[]).await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Agent, None));
    assert!(shared.chat.making().is_none() && shared.chat.agent().is_some());

    // Nothing is begun: the other one starts without a question.
    ask(&ben, "Neues Tool für Anna").await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Tool, Some(anna_id.clone())));
    ask(&ben, "Erstelle mir einen Agenten").await;
    assert_eq!(last_step(&ben), Step::Show(Intent::Agent, None));

    // "An agent for Anna" can be either: one sentence on the difference, and both ways.
    let html = ask(&ben, "Erstelle einen Agenten für Anna").await;
    assert_eq!(last_step(&ben), Step::Several(vec![Intent::Agent, Intent::Tool], Some(anna_id.clone())));
    let main = main_of(&html);
    assert!(main.contains(&esc(text::CHAT_TOOL_OR_AGENT)), "{main}");
    assert!(main.contains(r#"name="do" value="agent""#) && main.contains(r#"name="do" value="tool""#), "{main}");

    // Something of the agent is begun and the conversation is about something else: it
    // stays one click away, and no program started on the way.
    agent_press(&ben, "view:books", &[]).await;
    let words = "Antworte auf Fragen zu den Büchern.";
    ask(&ben, words).await;
    let html = ask(&ben, "Wer sind meine Kontakte?").await;
    assert!(html.contains(&esc(&text::chat_go_on_with_agent("books"))), "{html}");
    assert_eq!(programs.starts("claude"), 0);

    // A program that fails leaves no draft, and the words stay. "Stop" ends one that runs.
    let books = || shared.store.agent("books").unwrap().unwrap();
    programs.claude("", "exit 3");
    agent_press(&ben, "write:claude", &[("of", "books"), ("words", words)]).await;
    let html = written(&ben).await;
    let main = main_of(&html);
    assert!(main.contains(r#"class="feedback bad""#) && main.contains("exit code 3"), "{main}");
    assert!(
        main.contains(&format!(">{}</textarea>", esc(words))) && scripts::draft(shared, &books()).unwrap().is_none()
    );
    programs.claude("", "sleep 30");
    let html = agent_press(&ben, "write:claude", &[("of", "books"), ("words", words)]).await;
    let main = main_of(&html);
    assert!(main.contains(&esc(&text::writing_now("Claude Code"))) && main.contains(r#"name="agent" value="stop""#));
    assert!(html.contains("data-live"), "the page follows the run: {html}");
    assert!(!main.contains("<textarea") && !agent_buttons(main).iter().any(|b| b.starts_with("write:")), "{main}");
    // While it writes, a tool asked for is a question: the run is something begun.
    ask(&ben, "Neues Tool für Anna").await;
    assert_eq!(last_step(&ben), Step::Switch(To::Tool(Some(anna_id.clone()))));
    agent_press(&ben, "resume", &[]).await;
    agent_press(&ben, "stop", &[]).await;
    let a = books();
    assert!(writing::idle(shared) && scripts::draft(shared, &a).unwrap().is_none() && a.visible_to.is_empty());
    assert_eq!(a.on_message.level, Level::Nothing);
}
