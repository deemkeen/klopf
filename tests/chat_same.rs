//! CHAT-IMPROVE-SPEC, I1: what is begun is kept the same way, whoever reads the sentence.
//!
//! The same wish, for the same contact and from the same state, comes over five ways: the
//! rules, the shortcut, a program that leads, the rules after that program failed, and a
//! program asked about one sentence. The step and what is in the making after it must be the
//! same. The programs are stand-ins; none is a real one.

mod common;

use std::time::Duration;

use common::*;
use klopf::{
    daemon::{
        agents,
        chat::{AgentMaking, Intent, Making, Said, Step, To, understand},
        scripts::{self, Script},
        work::{self, Draft},
        writers::Program,
        writing,
    },
    http::{html::esc, text},
    proto::msg::now,
    tasks::toolbox::{Kind, Tool},
};
use reqwest::StatusCode;

async fn idle(d: &TestDaemon) {
    let idle = || writing::idle(d.shared());
    assert!(eventually(10, idle).await, "the program never ended");
}

async fn post(d: &TestDaemon, path: &str, fields: &[(&str, &str)]) -> String {
    let mut all = vec![("token", d.shared().token())];
    all.extend_from_slice(fields);
    let (status, html) = post_form(d, path, &all).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    html
}

async fn ask(d: &TestDaemon, words: &str) {
    post(d, "/chat", &[("q", words)]).await;
    idle(d).await;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Rules,
    Shortcut,
    Leads,
    Fails,
    OneSentence,
}

const WAYS: [Way; 5] = [Way::Rules, Way::Shortcut, Way::Leads, Way::Fails, Way::OneSentence];

/// What is wished for: a tool for a contact (the device ID and the name), or an agent.
enum Wish<'a> {
    Tool(&'a str, &'a str),
    Agent,
}

/// What is compared: the step, and what is in the making.
type After = (Step, Option<Making>, Option<AgentMaking>);

/// Wishes over one way, while the conversation is about something else, and returns what is
/// there afterwards.
async fn wish(d: &TestDaemon, programs: &Programs, way: Way, what: &Wish<'_>) -> After {
    post(d, "/chat", &[("do", "contacts")]).await;
    let (words, answer) = match what {
        Wish::Tool(_, name) => {
            (format!("Neues Tool für {name}"), format!(r#"{{"intent":"tool","contact_hint":"{name}"}}"#))
        }
        Wish::Agent => ("Erstelle einen Agenten".to_owned(), r#"{"intent":"agent"}"#.to_owned()),
    };
    match way {
        Way::Rules => ask(d, &words).await,
        Way::Shortcut => {
            match what {
                Wish::Tool(id, _) => post(d, "/chat", &[("do", "tool"), ("who", id)]).await,
                Wish::Agent => post(d, "/chat", &[("do", "agent")]).await,
            };
        }
        Way::Leads | Way::Fails => {
            programs.claude(&answer, if way == Way::Fails { "exit 3" } else { "" });
            post(d, "/chat/lead", &[("lead", "claude")]).await;
            ask(d, &words).await;
            post(d, "/chat/lead", &[("lead", "off")]).await;
        }
        Way::OneSentence => {
            programs.claude(&answer, "");
            let name = if let Wish::Tool(_, name) = what { name } else { "" };
            ask(d, &format!("kürbis kerne schälen {name}")).await;
            post(d, "/chat", &[("understand", "claude")]).await;
            idle(d).await;
        }
    }
    let chat = &d.shared().chat;
    (chat.turns().pop().unwrap().step, chat.making(), chat.agent())
}

/// Anna, with Ben and Carla, and the stand-in for her programs.
async fn world() -> (TestDaemon, TestDaemon, TestDaemon, Programs) {
    let (anna, ben, lookup) = start_pair().await;
    let carla = start(&lookup).await;
    set_up(&anna, "Anna", "Office Mac");
    set_up(&ben, "Ben", "Laptop");
    set_up(&carla, "Carla", "Server");
    for other in [&ben, &carla] {
        link_by_invite(&anna, other).await;
        // Checked, and Anna may propose there.
        anna.shared().store.set_verified(&other.id().to_string(), &now()).unwrap();
        other.shared().store.set_verified(&anna.id().to_string(), &now()).unwrap();
    }
    let programs = Programs::for_daemon(&anna);
    programs.claude("", "");
    (anna, ben, carla, programs)
}

#[tokio::test]
async fn an_agent_that_is_begun_is_asked_about_on_every_way() {
    let (anna, ben, _carla, programs) = world().await;
    let ben_id = ben.id().to_string();
    let chat = &anna.shared().chat;
    let tool = Wish::Tool(&ben_id, "Ben");
    let switch = Step::Switch(To::Tool(Some(ben_id.clone())));

    for way in WAYS {
        // Only a name, and nothing added.
        post(&anna, "/chat", &[("do", "agent")]).await;
        ask(&anna, "books").await;
        let begun = chat.agent().unwrap();
        assert_eq!((begun.name.as_str(), begun.words.as_str()), ("books", ""), "{way:?}");
        let after = wish(&anna, &programs, way, &tool).await;
        assert_eq!(after, (switch.clone(), None, Some(begun.clone())), "{way:?}");
        // The card says what would be dropped, and the way back keeps it.
        let (_, html) = page(&anna, "/").await;
        assert!(html.contains(&esc(&text::chat_switch_from_agent("books"))), "{way:?}");
        assert!(html.contains(&esc(&text::chat_switch_drops(&[text::chat_switch_drops_name("books")]))), "{html}");
        post(&anna, "/chat", &[("agent", "resume")]).await;
        assert_eq!(chat.agent().unwrap().name, "books", "{way:?}");
        // "Start a tool for Ben" is the answer that begins it.
        wish(&anna, &programs, way, &tool).await;
        post(&anna, "/chat", &[("make", "other"), ("who", &ben_id)]).await;
        assert_eq!(chat.making().unwrap().who.as_deref(), Some(ben_id.as_str()), "{way:?}");
        assert!(chat.agent().is_none());
        post(&anna, "/chat/clear", &[]).await;
    }

    // A script that waits and is not in use: nothing is typed, and it is asked about too.
    let shared = anna.shared();
    assert!(agents::add(shared, "uhr", "").unwrap().is_ok());
    let uhr = shared.store.agent("uhr").unwrap().unwrap();
    let script =
        Script { kind: Kind::Read, label: "Say the time".into(), program: "#!/bin/sh\ndate\n".into(), by: None };
    scripts::save_draft(shared, "uhr", &script).unwrap();
    for way in WAYS {
        post(&anna, "/chat", &[("agent", "view:uhr")]).await;
        let after = wish(&anna, &programs, way, &tool).await;
        assert_eq!(after.0, switch, "{way:?}");
        assert!(after.1.is_none() && after.2.is_some_and(|m| m.on && m.name == "uhr"), "{way:?}");
        let (_, html) = page(&anna, "/").await;
        assert!(html.contains(&esc(&text::chat_switch_drops(&[]))), "a draft is not dropped: {html}");
        post(&anna, "/chat/clear", &[]).await;
    }
    assert!(scripts::draft(shared, &uhr).unwrap().is_some());

    // A card nobody filled in gives way without a question.
    for way in WAYS {
        post(&anna, "/chat", &[("do", "agent")]).await;
        let (step, tool, agent) = wish(&anna, &programs, way, &tool).await;
        assert_eq!(step, Step::Show(Intent::Tool, Some(ben_id.clone())), "{way:?}");
        assert!(tool.is_some_and(|m| m.who.as_deref() == Some(ben_id.as_str())) && agent.is_none(), "{way:?}");
        post(&anna, "/chat/clear", &[]).await;
    }
}

#[tokio::test]
async fn a_tool_that_is_begun_is_asked_about_on_every_way() {
    let (anna, ben, carla, programs) = world().await;
    let (ben_id, carla_id) = (ben.id().to_string(), carla.id().to_string());
    let shared = anna.shared();
    let chat = &shared.chat;
    let describe = [("make", "describe"), ("words", "Zeige die Container."), ("who", ben_id.as_str())];

    for way in WAYS {
        // Words for Ben's computer, in no draft yet.
        post(&anna, "/chat", &describe).await;
        let begun = chat.making().unwrap();
        let after = wish(&anna, &programs, way, &Wish::Agent).await;
        assert_eq!(after, (Step::Switch(To::Agent), Some(begun.clone()), None), "{way:?}");
        // A tool for another contact is a second one: asked too, and Ben stays.
        post(&anna, "/chat", &[("make", "resume")]).await;
        let after = wish(&anna, &programs, way, &Wish::Tool(&carla_id, "Carla")).await;
        assert_eq!(after, (Step::Second(carla_id.clone()), Some(begun.clone()), None), "{way:?}");
        // Looking at Carla's files in between changes nothing of it.
        ask(&anna, "Was hat Carla für mich freigegeben?").await;
        assert_eq!(chat.turns().pop().unwrap().step, Step::Show(Intent::Files, Some(carla_id.clone())));
        assert_eq!(chat.making(), Some(begun), "{way:?}");
        post(&anna, "/chat/clear", &[]).await;

        // A card with a contact and nothing else is nothing begun.
        post(&anna, "/chat", &[("do", "tool"), ("who", &ben_id)]).await;
        let (step, tool, agent) = wish(&anna, &programs, way, &Wish::Agent).await;
        assert_eq!((step, tool), (Step::Show(Intent::Agent, None), None), "{way:?}");
        assert_eq!(agent, Some(AgentMaking::default()), "{way:?}");
        post(&anna, "/chat/clear", &[]).await;
    }

    // A draft that is stored, with nothing typed.
    let tool = Tool {
        name: "docker".into(),
        kind: Kind::Read,
        label: "Show the containers".into(),
        run: vec!["docker".into(), "ps".into()],
        source: None,
        sha256: None,
        params: Default::default(),
        stdin: None,
        timeout: None,
        max_output: None,
    };
    work::save_draft(shared, &ben_id, &Draft { tools: vec![tool], ..Default::default() }).unwrap();
    for way in WAYS {
        post(&anna, "/chat", &[("do", "tool"), ("who", &ben_id)]).await;
        let after = wish(&anna, &programs, way, &Wish::Agent).await;
        assert_eq!(after.0, Step::Switch(To::Agent), "{way:?}");
        assert_eq!(after.1.unwrap().who.as_deref(), Some(ben_id.as_str()), "{way:?}");
        post(&anna, "/chat/clear", &[]).await;
    }
    assert_eq!(work::draft(shared, &ben_id).unwrap().tools.len(), 1, "no way touched the draft");
}

/// An answer belongs to the sentence it was asked about, and to nothing that came after it.
#[tokio::test]
async fn a_late_answer_changes_nothing() {
    let (anna, ben, _carla, programs) = world().await;
    let (chat, known) = (&anna.shared().chat, understand::known(anna.shared()).unwrap());
    let ben_id = ben.id().to_string();
    let claude = Program::Claude;
    let tool = || Step::Show(Intent::Tool, Some(ben_id.clone()));
    let verdict = || klopf::daemon::chat::Verdict::Step(tool());

    // A newer sentence, for the same program: the answer to the one before does not fit it.
    let first = chat.lead("eins".into(), claude, Default::default());
    chat.say(Said::Button(Intent::Contacts, None), &known);
    let second = chat.lead("zwei".into(), claude, Default::default());
    assert!(!chat.led(first, claude, verdict(), &known, None));
    assert_eq!(chat.turns().pop().unwrap().step, Step::Asked(claude));
    assert!(chat.led(second, claude, verdict(), &known, None));
    assert_eq!((chat.turns().pop().unwrap().step, chat.making().is_some()), (tool(), true));
    assert!(!chat.led(second, claude, verdict(), &known, None), "an answer counts once");

    // The same after the conversation was cleared: the numbers go on.
    let before = chat.lead("drei".into(), claude, Default::default());
    chat.clear();
    let after = chat.lead("vier".into(), claude, Default::default());
    assert!(after > before && !chat.led(before, claude, verdict(), &known, None));
    assert!(chat.making().is_none() && chat.turns().len() == 1);
    chat.clear();

    // And for one sentence given to a program.
    let unknown = || Said::Words("kürbis kerne".into());
    chat.say(unknown(), &known);
    let (_, before) = chat.ask(claude, Default::default()).unwrap();
    chat.clear();
    chat.say(unknown(), &known);
    let (_, after) = chat.ask(claude, Default::default()).unwrap();
    assert!(!chat.asked(before, claude, tool(), None) && chat.making().is_none());
    assert!(chat.asked(after, claude, tool(), None) && chat.making().is_some());
    chat.clear();

    // Through the page: a slow program, and the person goes on.
    programs.claude(r#"{"intent":"tool","contact_hint":"Ben"}"#, "sleep 30");
    post(&anna, "/chat/lead", &[("lead", "claude")]).await;
    post(&anna, "/chat", &[("q", "ein Werkzeug für Ben wäre schön")]).await;
    assert!(eventually(5, || programs.starts("claude") == 1).await, "the program reads");
    post(&anna, "/chat", &[("do", "contacts")]).await;
    idle(&anna).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(chat.turns().pop().unwrap().step, Step::Show(Intent::Contacts, None));
    assert_eq!(programs.starts("claude"), 1);
}

/// What the sentence says of the new thing stands in its card, whoever read the sentence: a
/// program that leads says no more than the card, and Klopf takes the rest from the words.
#[tokio::test]
async fn what_was_typed_stands_in_the_card_on_every_way() {
    let (anna, ben, _carla, programs) = world().await;
    let id = ben.id().to_string();
    let chat = &anna.shared().chat;
    for (words, answer, name, does) in [
        ("Create a new agent named books", r#"{"intent":"agent"}"#, "books", ""),
        ("Neuer Agent namens buecher", r#"{"intent":"agent"}"#, "buecher", ""),
        (
            "Create a new tool for Ben that checks the disk space",
            r#"{"intent":"tool","contact_hint":"Ben"}"#,
            "",
            "checks the disk space",
        ),
        (
            "Neues Tool für Ben: freien Speicher anzeigen",
            r#"{"intent":"tool","contact_hint":"Ben"}"#,
            "",
            "freien Speicher anzeigen",
        ),
    ] {
        for way in [Way::Rules, Way::Leads, Way::Fails] {
            post(&anna, "/chat/clear", &[]).await;
            if way != Way::Rules {
                programs.claude(answer, if way == Way::Fails { "exit 3" } else { "" });
                post(&anna, "/chat/lead", &[("lead", "claude")]).await;
            }
            ask(&anna, words).await;
            post(&anna, "/chat/lead", &[("lead", "off")]).await;
            let got = (
                chat.agent().map(|a| a.name).unwrap_or_default(),
                chat.making().map(|m| (m.who, m.words)).unwrap_or_default(),
            );
            let who = (!does.is_empty()).then(|| id.clone());
            assert_eq!(got, (name.to_owned(), (who, does.to_owned())), "{way:?}: {words}");
        }
    }
    assert!(anna.shared().store.agents().unwrap().is_empty(), "nothing is added");

    // "Understand with …", for one sentence the rules do not read.
    post(&anna, "/chat/clear", &[]).await;
    ask(&anna, "kürbis kerne schälen namens kerne").await;
    programs.claude(r#"{"intent":"agent"}"#, "");
    post(&anna, "/chat", &[("understand", "claude")]).await;
    idle(&anna).await;
    assert_eq!(chat.agent().expect("an agent in the making").name, "kerne");

    // What is begun already is not written over.
    post(&anna, "/chat/lead", &[("lead", "claude")]).await;
    ask(&anna, "Create a new agent named other").await;
    assert_eq!(chat.agent().expect("the same agent").name, "kerne");
}
