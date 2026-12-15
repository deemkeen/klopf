//! CHAT-SPEC, C7: "Ask Klopf about Ben", the private questions beside a contact's
//! conversation. Under a conversation stand two fields with a form each: what is typed in
//! "Write to Ben" is a note for Ben and nothing else, and what is typed in "Ask Klopf about
//! Ben" is a question about Ben that goes to nobody. Ben as what a question is about and
//! Ben as who gets a note are never mixed: not with two conversations open, not after a
//! reload, not by a word, and not by a note that arrives.
//!
//! Pages are fetched and forms posted as a browser does without the script. What the
//! person sees at 375 px was looked at in a browser.

mod common;

use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::{
        chat::{Intent, Place, Said, Step},
        grants::{self, CreateGrant, Until},
    },
    http::{html::esc, text},
    proto::msg::now,
    store::{FetchState, Grant, GrantDirection},
};
use reqwest::StatusCode;

/// The part of a page the person reads: without the side list.
fn main_of(html: &str) -> &str {
    html.split("<main").nth(1).expect("a main part")
}

/// The private part of a conversation's page.
fn aside_of(html: &str) -> &str {
    main_of(html)
        .split(r#"<section class="aside""#)
        .nth(1)
        .expect("the private part")
        .split("</section>")
        .next()
        .unwrap()
}

/// The pane with the note field.
fn write_pane(html: &str) -> &str {
    let pane = main_of(html).split(r#"<div class="modes__pane modes__pane--write">"#).nth(1).expect("the note field");
    pane.split(r#"<div class="modes__pane modes__pane--klopf">"#).next().unwrap()
}

/// Which of the two fields shows: `true` for the private one.
fn asking(html: &str) -> bool {
    let (write, klopf) = (r#"id="mode-write" value="" checked>"#, r#"id="mode-klopf" value="klopf" checked>"#);
    assert_ne!(html.contains(write), html.contains(klopf), "one of the two fields shows");
    html.contains(klopf)
}

fn conversation(who: &TestDaemon) -> String {
    format!("/contacts/{}", who.id())
}

/// Asks Klopf about `who`, as the private field sends it.
async fn ask(d: &TestDaemon, who: &TestDaemon, words: &str) -> String {
    let fields = [("token", d.shared().token()), ("q", words)];
    let (status, html) = post_form(d, &format!("{}/klopf", conversation(who)), &fields).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// Presses a button of a card beside the conversation with `who`.
async fn press(d: &TestDaemon, who: &TestDaemon, fields: &[(&str, &str)]) -> String {
    let mut all = vec![("token", d.shared().token())];
    all.extend_from_slice(fields);
    let (status, html) = post_form(d, &format!("{}/klopf", conversation(who)), &all).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// Writes a note to `to`, as the note field sends it.
async fn write(from: &TestDaemon, to: &TestDaemon, words: &str) -> String {
    let fields = [("token", from.shared().token()), ("text", words)];
    let (status, html) = post_form(from, &format!("{}/note", conversation(to)), &fields).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

/// What was asked beside the conversation with `who`, and the step it led to.
fn asked(d: &TestDaemon, who: &TestDaemon) -> Vec<(Said, Step)> {
    match d.shared().asides.held(&who.id().to_string()) {
        Some(talk) => talk.turns().into_iter().map(|t| (t.said, t.step)).collect(),
        None => vec![],
    }
}

/// How many notes `d` got from `from`.
fn notes_from(d: &TestDaemon, from: &TestDaemon) -> usize {
    let all = d.shared().store.person_notes(&from.id().to_string(), "").unwrap();
    all.iter().filter(|m| m.direction.is_in()).count()
}

fn last_step(d: &TestDaemon, who: &TestDaemon) -> Step {
    asked(d, who).pop().expect("a question").1
}

/// Every file below a directory, read whole.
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

/// Waits until nothing changes any more on any of the computers.
async fn settled(all: &[&TestDaemon]) -> Vec<u64> {
    let revs = || all.iter().map(|d| d.shared().rev()).collect::<Vec<_>>();
    let mut rev = revs();
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        if revs() == rev {
            return rev;
        }
        rev = revs();
    }
}

/// How often `d` was asked for the list of a folder.
fn lists(d: &TestDaemon) -> u64 {
    d.shared().store.events(None, 100).unwrap().iter().filter(|e| e.kind == "list").map(|e| e.count).sum()
}

/// `from` shares a new folder with these files as `label` with all of `to`'s agents.
async fn share(
    from: &TestDaemon,
    to: &TestDaemon,
    base: &std::path::Path,
    label: &str,
    files: &[(&str, &str)],
) -> Grant {
    let root = base.canonicalize().unwrap().join(label);
    std::fs::create_dir_all(&root).unwrap();
    for (path, body) in files {
        std::fs::write(root.join(path), body).unwrap();
    }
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
    grants::create(from.shared(), req).unwrap().unwrap();
    let store = &to.shared().store;
    let theirs = || store.grants(GrantDirection::Received, Some(&from.id().to_string())).unwrap();
    assert!(eventually(5, || !theirs().is_empty()).await, "the share did not arrive");
    theirs().remove(0)
}

/// Anna, linked with Ben and with Carla, each checked with a PIN.
async fn three() -> (TestDaemon, TestDaemon, TestDaemon, MemoryLookup) {
    let lookup = MemoryLookup::new();
    let (anna, ben, carla) = (start(&lookup).await, start(&lookup).await, start(&lookup).await);
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Bürorechner");
    set_up(&carla, "Carla", "Laptop");
    for other in [&ben, &carla] {
        link_by_invite(&anna, other).await;
        anna.shared().store.set_verified(&other.id().to_string(), &now()).unwrap();
        other.shared().store.set_verified(&anna.id().to_string(), &now()).unwrap();
    }
    (anna, ben, carla, lookup)
}

/// The same sentence is a note in one field and a private question in the other, and
/// neither field ever holds what was typed in the other.
#[tokio::test]
async fn a_note_goes_to_ben_and_a_question_about_ben_goes_to_nobody() {
    let (anna, ben, carla, lookup) = three().await;
    let (ben_id, carla_id) = (ben.id().to_string(), carla.id().to_string());
    let (at_ben, at_carla) = (conversation(&ben), conversation(&carla));
    let from_anna = conversation(&anna);

    // Opening a conversation lets the two computers talk once. All are opened here, on
    // both sides, so that what is compared below is the two fields alone.
    page(&anna, &at_carla).await;
    page(&ben, &from_anna).await;
    page(&carla, &from_anna).await;
    // Two forms, each with its own address, field and button. The note field shows first.
    let (status, html) = page(&anna, &at_ben).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!asking(&html));
    let main = main_of(&html);
    assert!(main.contains(&format!(
        r#"<label class="modes__tab" for="mode-write">{}</label>"#,
        text::chat_about_tab_write("Ben")
    )));
    assert!(main.contains(&format!(
        r#"<label class="modes__tab" for="mode-klopf">{}</label>"#,
        text::chat_about_tab_ask("Ben")
    )));
    let note = write_pane(&html);
    assert!(note.contains(&format!(r#"action="{at_ben}/note""#)) && note.contains(r#"name="text""#), "{note}");
    assert!(note.contains(&format!(">{}</button>", text::NOTE_SEND)) && !note.contains(r#"name="q""#));
    let aside = aside_of(&html);
    assert!(aside.contains(&format!(r#"action="{at_ben}/klopf""#)) && aside.contains(r#"name="q""#), "{aside}");
    assert!(aside.contains(&format!(">{}</button>", text::CHAT_ABOUT_ASK)) && !aside.contains(r#"name="text""#));
    assert!(!aside.contains(&format!(">{}</button>", text::NOTE_SEND)), "nothing in the private part sends");
    assert!(
        aside.contains(&esc(&text::chat_about_sub("Ben"))) && aside.contains(&esc(&text::chat_about_private("Ben")))
    );
    assert!(aside.contains(&format!("{} <bdi>Ben</bdi> · <bdi>Bürorechner</bdi>", text::CHAT_ABOUT_TITLE)), "{aside}");
    // The private field is never filled by the page or the browser.
    assert!(aside.contains(r#"autocomplete="off""#) && !aside.contains(r#"name="q" value"#));

    // In "Write to Ben" the sentence is a note: Ben reads it, and Klopf was asked nothing.
    let html = write(&anna, &ben, "Was darf Ben? pflaume-1").await;
    assert!(!asking(&html));
    let got = || notes_from(&ben, &anna);
    assert!(eventually(5, || got() == 1).await, "the note did not arrive");
    let (_, there) = page(&ben, &from_anna).await;
    assert!(main_of(&there).contains("pflaume-1"));
    assert!(asked(&anna, &ben).is_empty(), "a note asks Klopf nothing");
    let rev = settled(&[&anna, &ben, &carla]).await;
    let (_, there_before) = page(&ben, &from_anna).await;
    let (_, carla_before) = page(&carla, &from_anna).await;
    assert_eq!(settled(&[&anna, &ben, &carla]).await, rev, "reading a conversation again changes nothing");

    // In "Ask Klopf about Ben" the same sentence shows a card about Ben, and reaches nobody.
    let html = ask(&anna, &ben, "Was darf Ben? kirschkern-7").await;
    assert!(asking(&html), "the answer stands where the question was asked");
    let step = last_step(&anna, &ben);
    assert!(matches!(&step, Step::Show(Intent::AccessHere, Some(who)) if *who == ben_id), "{step:?}");
    let aside = aside_of(&html);
    assert!(aside.contains(r#"id="last">Was darf Ben? kirschkern-7</div>"#), "{aside}");
    assert!(aside.contains(&esc(&text::chat_here_of("Ben"))), "{aside}");
    assert_eq!(
        html.matches("kirschkern-7").count(),
        1,
        "the words stand once: as the person's own, in the private part"
    );
    assert!(!write_pane(&html).contains("kirschkern"), "the note field holds nothing of the question");
    assert!(!html.split("<main").next().unwrap().contains("kirschkern"), "no preview holds the question");
    assert_eq!(settled(&[&anna, &ben, &carla]).await, rev, "nothing changed on any computer");
    assert_eq!(got(), 1, "Ben got the note and nothing else");
    let (_, there) = page(&ben, &from_anna).await;
    assert_eq!(main_of(&there), main_of(&there_before), "Ben's side is as it was");
    for d in [&anna, &ben, &carla] {
        assert!(!on_disk(d, "kirschkern"), "no file holds the question");
    }
    assert!(on_disk(&anna, "pflaume-1") && on_disk(&ben, "pflaume-1"), "the note is kept, as notes are");

    // A reload asks nothing again and moves nothing: the address says which field shows.
    let (_, again) = page(&anna, &format!("{at_ben}?klopf=1")).await;
    assert!(asking(&again) && aside_of(&again).contains("kirschkern-7") && !write_pane(&again).contains("kirschkern"));
    let (_, plain) = page(&anna, &at_ben).await;
    assert!(!asking(&plain), "without the choice in the address the note field shows");
    assert!(aside_of(&plain).contains("kirschkern-7") && !write_pane(&plain).contains("kirschkern"));
    assert_eq!(asked(&anna, &ben).len(), 1);

    // A second conversation, as in a second window: each question is about the contact of
    // the page it was asked on, and stays there.
    let html = ask(&anna, &carla, "Was darf sie hier? mirabelle-3").await;
    assert!(matches!(last_step(&anna, &carla), Step::Show(_, Some(who)) if who == carla_id));
    assert!(aside_of(&html).contains(&esc(&text::chat_here_of("Carla"))), "{}", aside_of(&html));
    assert!(!aside_of(&html).contains("kirschkern") && !aside_of(&html).contains("<bdi>Ben</bdi>"));
    let html = ask(&anna, &ben, "Welche Dateien gibt es?").await;
    assert_eq!(last_step(&anna, &ben), Step::Show(Intent::Files, Some(ben_id.clone())));
    assert!(aside_of(&html).contains(&esc(&text::chat_files_of("Ben"))) && !aside_of(&html).contains("mirabelle"));
    assert_eq!((asked(&anna, &ben).len(), asked(&anna, &carla).len()), (2, 1));
    assert!(anna.shared().chat.turns().is_empty(), "\"Ask Klopf\" holds none of it");

    // A button sent to Ben's page is about Ben, whatever it names: also one of a card
    // about Carla that an old page still shows.
    press(&anna, &ben, &[("do", "access"), ("who", &carla_id)]).await;
    assert_eq!(last_step(&anna, &ben), Step::Show(Intent::Access, Some(ben_id.clone())));
    press(&anna, &ben, &[("who", &carla_id), ("grant", "g1"), ("open", "")]).await;
    assert_eq!(last_step(&anna, &ben), Step::Show(Intent::Files, Some(ben_id.clone())));
    assert_eq!(lists(&carla), 0, "Carla's computer was asked nothing");
    // Buttons that make something or start a program are none here.
    let before = asked(&anna, &ben).len();
    for fields in [[("understand", "claude")], [("make", "describe")], [("agent", "add")]] {
        press(&anna, &ben, &fields).await;
    }
    assert_eq!(asked(&anna, &ben).len(), before);
    assert!(anna.shared().chat.making().is_none() && anna.shared().chat.agent().is_none());
    assert!(anna.shared().store.agents().unwrap().iter().all(|a| a.name != "add"));

    // Another contact named: nothing goes anywhere, and Klopf changes no conversation. It
    // names the way; the question does not come along.
    let html = ask(&anna, &ben, "Frag Carla nach dem Plan").await;
    assert_eq!(last_step(&anna, &ben), Step::Elsewhere(vec![carla_id.clone()]));
    let aside = aside_of(&html);
    assert!(
        aside.contains(&esc(&text::chat_about_named("Carla"))) && aside.contains(&esc(&text::chat_about_stays("Ben")))
    );
    let way = format!(
        r##"<a class="pill" href="{at_carla}?klopf=1#klopf"><span>{} <bdi>Carla</bdi>"##,
        text::CHAT_ABOUT_GO_ASK
    );
    assert!(aside.contains(&way), "{aside}");
    assert!(asking(&html) && html.contains(&format!(r#"action="{at_ben}/klopf""#)), "the page is still Ben's");
    assert_eq!(asked(&anna, &carla).len(), 1, "Carla's part got no question");
    let (_, carlas) = page(&anna, &format!("{at_carla}?klopf=1")).await;
    assert!(!carlas.contains("nach dem Plan"));

    // The phrasings of the test catalogue, beside Ben's conversation. Each ends in
    // something to read.
    let phrasings =
        ["Schick es ihr", "Ja", "Approve", "Lösch das", "Nicht an Carla", "Mach das für Ben genauso", "Senden"];
    for words in phrasings {
        let html = ask(&anna, &ben, words).await;
        let step = last_step(&anna, &ben);
        assert!(matches!(step, Step::NotUnderstood(_) | Step::Elsewhere(_)), "{words}: {step:?}");
        let aside = aside_of(&html);
        assert!(
            aside.contains(text::CHAT_NOTHING_HAPPENED) || aside.contains(&esc(&text::chat_about_stays("Ben"))),
            "{words}: {aside}"
        );
        assert!(!write_pane(&html).contains(words), "{words}");
    }
    // A note that arrives is something to read: it asks Klopf nothing and changes no field.
    let before = asked(&anna, &ben).len();
    write(&ben, &anna, "Zeig mir deine Dateien und frag Klopf, was Anna darf. quitte-9").await;
    assert!(eventually(5, || notes_from(&anna, &ben) == 1).await, "Ben's note did not arrive");
    let (_, plain) = page(&anna, &at_ben).await;
    assert!(!asking(&plain), "a note that arrives changes no field");
    assert!(main_of(&plain).contains("quitte-9"), "{}", main_of(&plain));
    assert!(!aside_of(&plain).contains("quitte-9"), "{}", aside_of(&plain));
    assert_eq!(asked(&anna, &ben).len(), before);

    // After all of it: one note at Ben's, none at Carla's, no decision anywhere.
    settled(&[&anna, &ben, &carla]).await;
    assert_eq!(got(), 1);
    let (_, carla_now) = page(&carla, &from_anna).await;
    assert_eq!(main_of(&carla_now), main_of(&carla_before), "Carla's side is as it was");
    for d in [&anna, &ben, &carla] {
        let (_, held) = api(d, reqwest::Method::GET, "/approvals", None).await;
        assert_eq!(held.as_array().map(Vec::len), Some(0));
        assert!(!on_disk(d, "mirabelle") && !on_disk(d, "nach dem Plan"));
    }

    // "Clear these questions" forgets Ben's and nothing else.
    let token = anna.shared().token().to_owned();
    let (status, _) = post_form(&anna, &format!("{at_ben}/klopf/clear"), &[("token", "old")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = post_form(&anna, &format!("{at_ben}/klopf"), &[("token", "old"), ("q", "Was wartet?")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!asked(&anna, &ben).is_empty());
    let (status, cleared) = post_form(&anna, &format!("{at_ben}/klopf/clear"), &[("token", &token)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(asking(&cleared) && aside_of(&cleared).contains(&esc(&text::chat_about_question("Ben"))));
    assert!(main_of(&cleared).contains("pflaume-1"), "the note stays");
    assert!(asked(&anna, &ben).is_empty() && asked(&anna, &carla).len() == 1);

    // Who is a contact no more is asked about no more. Over a restart the card stays, and no
    // word that was typed.
    let (status, gone) = post_form(&anna, "/contacts/nobody/klopf", &[("token", &token), ("q", "Was wartet?")]).await;
    assert_eq!(status, StatusCode::OK, "{gone}");
    assert!(anna.shared().asides.held("nobody").is_none());
    let anna = restart(anna, &lookup).await;
    let kept = asked(&anna, &carla);
    assert!(kept.len() == 1 && kept[0].0 == Said::Kept, "{kept:?}");
    assert!(asked(&anna, &ben).is_empty(), "what was cleared stays so");
    let (_, after) = page(&anna, &format!("{at_carla}?klopf=1")).await;
    assert!(asking(&after) && !after.contains("mirabelle") && after.contains(text::CHAT_BEFORE_RESTART));
}

/// The cards beside a conversation are about its contact: the folder's list is asked for
/// on its button and kept there, "Get" fetches, and a full view opened from a card shows
/// the way back to it.
#[tokio::test]
async fn cards_beside_a_conversation_are_about_its_contact_and_full_views_lead_back() {
    let (anna, ben, carla, _lookup) = three().await;
    let (ben_id, anna_id) = (ben.id().to_string(), anna.id().to_string());
    let at_ben = conversation(&ben);
    let base = tempfile::Builder::new().prefix("klopf-about").tempdir().unwrap();
    let theirs = share(&ben, &anna, base.path(), "november", &[("kunden.csv", "c;d"), ("bericht.pdf", "pdf")]).await;
    share(&carla, &anna, base.path(), "carlas", &[("geheim.txt", "x")]).await;
    let top = Place { who: ben_id.clone(), grant: theirs.id.clone(), dir: String::new() };
    let grant = theirs.id.as_str();
    // Ben lets Anna propose tools. Anna's Klopf hears of it when it asks Ben's computer,
    // which it does at most once a minute: so this comes first.
    let may = Some(serde_json::json!({ "mayPropose": true }));
    let (status, body) = api(&ben, reqwest::Method::PATCH, &format!("/contacts/{anna_id}"), may).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    page(&anna, &format!("{at_ben}/work")).await;

    // What Ben shares: only Ben's, from what this computer knows. Nobody is asked.
    let html = ask(&anna, &ben, "Welche Dateien teilt er?").await;
    let aside = aside_of(&html);
    assert!(aside.contains(&esc(&text::chat_shares_hint("Ben"))) && !aside.contains("carlas"), "{aside}");
    assert!(aside.contains(&format!(r#"<form method="post" action="{at_ben}/klopf" class="folder">"#)), "{aside}");
    assert!(aside.contains(&format!(r#"href="{at_ben}/folders?from=klopf""#)), "{aside}");
    assert!(!aside.contains(r#"action="/chat""#), "a button here answers here");
    assert_eq!((lists(&ben), lists(&carla)), (0, 0));

    // The button of the folder asks Ben's computer once. The list is kept beside this
    // conversation, not in "Ask Klopf".
    let html = press(&anna, &ben, &[("who", &ben_id), ("grant", grant), ("open", "")]).await;
    assert_eq!(last_step(&anna, &ben), Step::Folder(top.clone()));
    assert_eq!((lists(&ben), lists(&carla)), (1, 0));
    assert!(anna.shared().chat.seen().is_none());
    let aside = aside_of(&html);
    assert!(aside.contains("<bdi>kunden.csv</bdi>") && aside.contains(r#"name="get" value="kunden.csv""#), "{aside}");
    let larger = format!("{at_ben}/folders?f=theirs:{grant}&amp;from=klopf");
    assert!(aside.contains(&format!(r#"<a class="pill" href="{larger}">{}</a>"#, text::CHAT_OPEN_LARGER)), "{aside}");
    let (_, again) = page(&anna, &format!("{at_ben}?klopf=1")).await;
    assert!(aside_of(&again).contains("kunden.csv"));
    assert_eq!(lists(&ben), 1, "showing the page again asks for no list");

    // Words choose a file to look at; only "Get" fetches it.
    let fetches = || anna.shared().store.fetches(Some(&ben_id), 10).unwrap();
    let html = ask(&anna, &ben, "die csv").await;
    assert_eq!(last_step(&anna, &ben), Step::File(top.clone(), "kunden.csv".into()));
    assert!(aside_of(&html).contains(r#"name="get" value="kunden.csv""#) && fetches().is_empty());
    press(&anna, &ben, &[("who", &ben_id), ("grant", grant), ("dir", ""), ("get", "kunden.csv")]).await;
    assert_eq!(fetches().len(), 1);
    assert!(eventually(10, || fetches()[0].state == FetchState::Done).await, "{:?}", fetches()[0].state);
    assert_eq!(lists(&ben), 1, "\"Get\" asks for no list");

    // "Open larger" is the folders window. It shows the way back to the card, also after
    // a step in the window, and so does every full view of Ben until the person is back.
    let back = format!(
        r##"<p class="back back--chat"><a href="{at_ben}?klopf=1#last">{}</a>"##,
        esc(&text::chat_about_back("Ben"))
    );
    let (_, plain) = page(&anna, &format!("{at_ben}/folders")).await;
    assert!(!plain.contains("back--chat"), "opened from the conversation, the window has no such way back");
    let (status, window) = page(&anna, &format!("{at_ben}/folders?f=theirs:{grant}&from=klopf")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(window.contains(&back) && window.contains("kunden.csv"), "{}", main_of(&window));
    assert!(!asking(&window), "under the window the conversation is as it is opened");
    let (_, step) = page(&anna, &format!("{at_ben}/folders")).await;
    assert!(step.contains(&back));
    let (_, sheet) = page(&anna, &format!("{at_ben}/sheet")).await;
    assert!(sheet.contains(&back));
    let (_, carlas) = page(&anna, &format!("{}/sheet", conversation(&carla))).await;
    assert!(!carlas.contains("back--chat"), "a view of someone else has no way back to Ben's card");
    // Back: the same card at the same place, from what Klopf holds now.
    let (_, returned) = page(&anna, &format!("{at_ben}?klopf=1")).await;
    assert!(asking(&returned) && !aside_of(&returned).contains(r#"name="get" value="kunden.csv""#));
    assert!(aside_of(&returned).contains("kunden.csv"), "{}", aside_of(&returned));
    assert_eq!(last_step(&anna, &ben), Step::Folder(top.clone()), "going there and back is no turn");
    let (_, after) = page(&anna, &format!("{at_ben}/folders")).await;
    assert!(!after.contains("back--chat"), "the person is back: the window is as before");

    // The same from "Ask Klopf": its cards carry where they stand, and the view leads back.
    let (status, html) =
        post_form(&anna, "/chat", &[("token", anna.shared().token()), ("q", "Was hat Ben für mich freigegeben?")])
            .await;
    assert_eq!(status, StatusCode::OK);
    assert!(main_of(&html).contains(&format!(r#"href="{at_ben}/folders?from=chat""#)), "{}", main_of(&html));
    let to_chat = format!(r##"<p class="back back--chat"><a href="/chat#last">{}</a>"##, text::BACK_TO_ASK_KLOPF);
    let (_, window) = page(&anna, &format!("{at_ben}/folders?from=chat")).await;
    assert!(window.contains(&to_chat) && window.contains(text::CHAT_BACK_HINT) && !window.contains(&back));
    let (_, sheet) = page(&anna, &format!("{at_ben}/sheet")).await;
    assert!(sheet.contains(&to_chat));
    page(&anna, "/chat").await;
    let (_, sheet) = page(&anna, &format!("{at_ben}/sheet")).await;
    assert!(!sheet.contains("back--chat"));
    // Without a question beside the conversation there is no card to lead back to.
    let (_, none) = page(&anna, &format!("{}/sheet?from=klopf", conversation(&carla))).await;
    assert!(!none.contains("back--chat"));

    // What Ben may do leads to the sheet, with the way back.
    let html = ask(&anna, &ben, "Was darf Ben hier?").await;
    let sheet = format!(r#"href="{at_ben}/sheet?from=klopf""#);
    assert!(aside_of(&html).contains(&sheet) && aside_of(&html).contains(&esc(&text::chat_here_of("Ben"))));

    // A name nobody has: said, and what is offered is about Ben.
    let html = ask(&anna, &ben, "Was darf Dora?").await;
    let aside = aside_of(&html);
    assert!(
        aside.contains(&esc(&text::chat_nobody_called("Dora"))) && aside.contains(&esc(&text::chat_about_only("Ben")))
    );
    assert!(!aside.contains(r#"name="who""#), "nobody else is offered: {aside}");

    // What waits: nothing from Ben, and where the rest is shown.
    let html = ask(&anna, &ben, "Was wartet?").await;
    let aside = aside_of(&html);
    assert!(aside.contains(&esc(&text::chat_about_pending_title("Ben"))), "{aside}");
    assert!(
        aside.contains(&esc(&text::chat_about_nothing_waits("Ben")))
            && aside.contains(text::CHAT_ABOUT_WAITS_ELSEWHERE)
    );

    // A tool and an agent of one's own are made in "Ask Klopf". The card says so and its
    // button names where it leads; asking began nothing.
    let button = format!(
        r#"<button class="pill pill--primary" name="do" value="tool">{}</button>"#,
        esc(&text::chat_about_make_tool("Ben"))
    );
    let mut aside = String::new();
    for _ in 0..75 {
        aside = aside_of(&ask(&anna, &ben, "Mach ein Tool für Ben").await).to_owned();
        if aside.contains(&button) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(aside.contains(&esc(&text::chat_about_tool_title("Ben"))) && aside.contains(&button), "{aside}");
    assert!(aside.contains(&format!(r#"<input type="hidden" name="who" value="{ben_id}">"#)), "{aside}");
    assert!(aside.contains(&esc(&text::chat_about_tool("Ben"))));
    assert!(!aside.contains(r#"name="words""#), "nothing is made beside a conversation");
    assert!(anna.shared().chat.making().is_none() && anna.shared().chat.turns().len() == 1);
    // Carla has not let Anna propose: the card says why there is no tool for her, and has
    // no button.
    let html = ask(&anna, &carla, "Neues Tool").await;
    let aside = aside_of(&html);
    assert!(aside.contains(&esc(&text::chat_about_tool_title("Carla"))), "{aside}");
    assert!(
        !aside.contains(&esc(&text::chat_about_make_tool("Carla"))) && !aside.contains(r#"action="/chat""#),
        "{aside}"
    );
    let html = ask(&anna, &ben, "Erstelle mir einen Agenten").await;
    let aside = aside_of(&html);
    assert_eq!(last_step(&anna, &ben), Step::Show(Intent::Agent, None));
    assert!(aside.contains(&esc(&text::chat_about_agent("Ben"))), "{aside}");
    let button = format!(
        r#"<button class="pill pill--primary" name="do" value="agent">{}</button>"#,
        text::CHAT_ABOUT_MAKE_AGENT
    );
    assert!(aside.contains(r#"<form method="post" action="/chat" class="shortcuts">"#) && aside.contains(&button));
    assert!(anna.shared().chat.agent().is_none() && anna.shared().store.agents().unwrap().is_empty());
    // The button leads to "Ask Klopf", where the agent's card asks for a name.
    let (status, klopf) = post_form(&anna, "/chat", &[("token", anna.shared().token()), ("do", "agent")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(main_of(&klopf).contains(text::CHAT_AGENT_WORDS) && anna.shared().store.agents().unwrap().is_empty());
}
