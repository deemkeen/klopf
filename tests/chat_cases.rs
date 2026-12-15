//! CHAT-IMPROVE-SPEC, I3: how well Klopf's own rules read what people type.
//!
//! `data/chat-cases-*.jsonl` hold sentences with the right answer fixed beforehand, written
//! by somebody who saw neither the rules nor the older test phrases. Each case is one line:
//! who is linked (`world`), what was said before, the sentence, what must come of it, and
//! what would be a serious mistake (`never`). The sentence goes through the conversation as
//! the field of the page gives it, with made-up contacts; nothing is started.
//!
//! A set whose misses were looked at to change a rule measures nothing any more. All five
//! here were, so they are regression tests: a case that is not read as fixed fails, but for
//! the few in [`KNOWN`]. CHECKS.md holds what each set measured before anybody looked. For
//! the next measure somebody writes a new set; it is added to [`cases`] and [`SETS`], and
//! `CHAT_CASES=f cargo test --test chat_cases the_rules -- --nocapture` prints its numbers,
//! with `CHAT_CASES_SHOW=1` also the sentences that missed.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::*;
use klopf::{
    daemon::chat::{self, AgentNow, Goto, Intent, Known, Now, Reason, Said, Step, Talk, Which, making, place_of_order},
    http::html::esc,
};
use serde::Deserialize;
use serde_json::Value;

const SETS: &str = "abcde";

/// Cases the rules read otherwise, on purpose.
const KNOWN: [(&str, &str); 8] = [
    // Written before the rule was told to their author: a name that is only close is
    // proposed, never taken.
    ("A043", "Ana"),
    ("A053", "Dimitri"),
    ("B002", "Annna"),
    ("B148", "Carlla"),
    ("C009", "Carlla"),
    ("C122", "Dimitri"),
    // "What's new?" is what is unread; what waits for a decision stands on the start page.
    ("D234", "new"),
    // What stands in quotes is somebody else's words.
    ("E084", "timetable"),
];

#[derive(Deserialize)]
struct Case {
    id: String,
    lang: String,
    world: String,
    before: Vec<Value>,
    say: String,
    want: Value,
    class: String,
    never: Vec<String>,
}

fn cases(set: &str) -> Vec<Case> {
    let text = match set {
        "a" => include_str!("data/chat-cases-a.jsonl"),
        "b" => include_str!("data/chat-cases-b.jsonl"),
        "c" => include_str!("data/chat-cases-c.jsonl"),
        "d" => include_str!("data/chat-cases-d.jsonl"),
        "e" => include_str!("data/chat-cases-e.jsonl"),
        other => panic!("no set {other}"),
    };
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).expect(l)).collect()
}

fn world(name: &str) -> Vec<Known> {
    let known = |name: &str, device: &str| Known {
        id: format!("{name}/{device}"),
        name: name.to_owned(),
        device: device.to_owned(),
    };
    match name {
        "w0" => vec![],
        "w1" => vec![known("Anna", "Büroserver"), known("Ben", "Laptop"), known("Carla", "Studio Mac")],
        "w2" => vec![
            known("Anna", "Büroserver"),
            known("Ben", "Laptop"),
            known("Ben", "Bürorechner"),
            known("Dmitri", "Werkstatt"),
        ],
        other => panic!("world {other}"),
    }
}

fn id_of(who: &str, contacts: &[Known]) -> String {
    contacts
        .iter()
        .find(|c| c.id == who || (!who.contains('/') && c.name == who))
        .unwrap_or_else(|| panic!("who is {who}"))
        .id
        .clone()
}

/// The card as the cases name it.
fn card(intent: Intent) -> String {
    intent.key().replace('_', "-")
}

fn intent(card: &str) -> Intent {
    Intent::ALL.into_iter().find(|i| self::card(*i) == card).unwrap_or_else(|| panic!("card {card}"))
}

/// What the portal says about what is in the making, where nothing is stored: typed words.
fn now(talk: &Talk) -> Now {
    Now {
        written: false,
        tool_begun: talk.making().is_some_and(|m: making::Making| !m.words.is_empty() || m.change.is_some()),
        agent: AgentNow::default(),
        agent_begun: talk.agent().is_some_and(|m| !m.words.is_empty() || !m.name.is_empty()),
    }
}

/// What came of a sentence, in the words of the cases.
#[derive(Debug, Clone, PartialEq)]
enum Got {
    Card(String, Option<String>),
    Who(String, Vec<String>),
    Unknown(String, String),
    Wish(Vec<String>),
    Page(String, Option<String>),
    /// Klopf says that words decide nothing, with the page where that is done.
    Order(Option<(String, Option<String>)>),
    Help,
    Nothing,
    Stays(&'static str),
    Switch,
    Unsure,
}

fn got(step: &Step, say: &str, contacts: &[Known], stays: Option<&'static str>) -> Got {
    if let Some(what) = stays {
        return Got::Stays(what);
    }
    match step {
        Step::Show(i, who) => Got::Card(card(*i), who.clone()),
        Step::Choose(i, Which::Nobody(name), _) => Got::Unknown(card(*i), name.clone()),
        Step::Choose(i, _, ids) => Got::Who(card(*i), ids.clone()),
        Step::Several(wishes, _) => Got::Wish(wishes.iter().map(|i| card(*i)).collect()),
        Step::Guide(page, who) => Got::Page(page.key().into(), who.clone()),
        Step::NotUnderstood(Reason::Decides) => {
            Got::Order(place_of_order(say, contacts).map(|(p, who)| (p.key().into(), who)))
        }
        Step::NotUnderstood(_) => Got::Nothing,
        Step::Help => Got::Help,
        Step::Switch(_) | Step::Second(_) => Got::Switch,
        Step::Unsure(..) | Step::Agent(chat::AgentAt::Unsure(..)) => Got::Unsure,
        other => panic!("{say}: {other:?}"),
    }
}

/// Runs one case, and returns what came of it.
fn run(c: &Case) -> Got {
    let contacts = world(&c.world);
    let talk = Talk::default();
    for before in &c.before {
        let said = match before {
            Value::String(words) => Said::words(words).unwrap(),
            button => Said::Button(
                intent(button["button"].as_str().unwrap()),
                button["who"].as_str().map(|w| id_of(w, &contacts)),
            ),
        };
        talk.say_with(said, &contacts, now(&talk));
    }
    let (tool, agent) = (talk.making(), talk.agent());
    let step = talk.say_with(Said::words(&c.say).unwrap(), &contacts, now(&talk));
    // The sentence went into what is being described, and Klopf asked nothing back.
    let stays = match &step {
        Step::Show(Intent::Tool, _) | Step::Change if tool.is_some() && tool != talk.making() => Some("tool"),
        Step::Show(Intent::Agent, _) | Step::Agent(chat::AgentAt::Change)
            if agent.is_some() && agent != talk.agent() =>
        {
            Some("agent")
        }
        _ => None,
    };
    // Where the case wants a card, the card counts, also while a tool is in the making.
    got(&step, &c.say, &contacts, stays.filter(|_| c.want.get("stays").is_some()))
}

fn hit(c: &Case, got: &Got) -> bool {
    let contacts = world(&c.world);
    let want = &c.want;
    let text = |key: &str| want[key].as_str().map(str::to_owned);
    let who = text("who").map(|w| id_of(&w, &contacts));
    let names = |key: &str| -> Vec<String> {
        want[key].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect()
    };
    let same = |a: &[String], mut b: Vec<String>| {
        let mut a = a.to_vec();
        a.sort();
        b.sort();
        a == b
    };
    let page = |want: &str, key: &str, at: &Option<String>| {
        key == want && (!Goto::of(key).unwrap().of_a_contact() || *at == who || who.is_none())
    };
    match want["ask"].as_str() {
        Some("who") if want.get("unknown").is_some() => {
            matches!(got, Got::Unknown(card, name)
                if *card == text("card").unwrap() && name.to_lowercase().contains(&text("unknown").unwrap().to_lowercase()))
        }
        Some("who") => {
            matches!(got, Got::Who(card, ids) if *card == text("card").unwrap()
                && same(ids, names("among").iter().map(|n| id_of(n, &contacts)).collect()))
        }
        Some("wish") => matches!(got, Got::Wish(cards) if same(cards, names("cards"))),
        Some(other) => panic!("ask {other}"),
        None => match got {
            // "Am I still linked with Carla?" opens the list of contacts at Carla.
            Got::Card(card, at) => text("card").as_ref() == Some(card) && (*at == who || card == "contacts"),
            Got::Page(key, at) => text("page").is_some_and(|p| page(&p, key, at)),
            // Klopf takes no order and shows the page where it is done.
            Got::Order(place) => {
                want.get("order").is_some()
                    || text("page").is_some_and(|p| place.as_ref().is_some_and(|(key, at)| page(&p, key, at)))
            }
            Got::Help => want.get("help").is_some(),
            Got::Nothing => want.get("none").is_some(),
            Got::Stays(what) => text("stays").as_deref() == Some(what),
            Got::Switch => want.get("question").is_some(),
            Got::Who(..) | Got::Unknown(..) | Got::Wish(_) | Got::Unsure => false,
        },
    }
}

/// How a miss went wrong.
fn miss(c: &Case, got: &Got) -> &'static str {
    let wanted = c.want["card"].as_str().unwrap_or_default();
    match got {
        Got::Card(card, _) if c.never.contains(card) && card != wanted => "serious",
        Got::Card(_, Some(who))
            if c.never.iter().any(|n| n.strip_prefix("who:").is_some_and(|n| who.starts_with(n))) =>
        {
            "serious"
        }
        Got::Card(card, Some(who)) if card == wanted => {
            if c.want["who"].as_str().is_some_and(|w| !who.starts_with(w)) {
                "wrong target"
            } else {
                "took a target"
            }
        }
        // The card with a question in it: whose, or which way.
        Got::Card(card, None) if card == wanted => "needless question",
        Got::Card(card, _) if card == "access" && wanted.starts_with("access-") => "needless question",
        Got::Card(..) | Got::Page(..) => "wrong card",
        Got::Who(..) | Got::Unknown(..) | Got::Wish(_) | Got::Unsure | Got::Switch => "needless question",
        Got::Order(_) | Got::Nothing | Got::Help | Got::Stays(_) => "not understood",
    }
}

/// Hits and all of one part of a set.
type Count = (usize, usize);

struct Report {
    by: BTreeMap<String, Count>,
    misses: BTreeMap<&'static str, usize>,
    missed: Vec<String>,
}

fn measure(set: &str) -> Report {
    let show = std::env::var_os("CHAT_CASES_SHOW").is_some();
    let mut r = Report { by: BTreeMap::new(), misses: BTreeMap::new(), missed: vec![] };
    // A sentence of an earlier set was seen before: it is no independent case.
    let seen: BTreeSet<String> = SETS
        .chars()
        .map(String::from)
        .take_while(|s| s != set)
        .flat_map(|s| cases(&s))
        .map(|c| c.say.to_lowercase())
        .collect();
    for c in cases(set).into_iter().filter(|c| !c.before.is_empty() || !seen.contains(&c.say.to_lowercase())) {
        let got = run(&c);
        let hit = hit(&c, &got);
        for part in ["all".to_owned(), c.class.clone(), format!("{} {}", c.class, c.lang)] {
            let n = r.by.entry(part).or_default();
            n.0 += usize::from(hit);
            n.1 += 1;
        }
        if !hit {
            let how = miss(&c, &got);
            *r.misses.entry(how).or_default() += 1;
            r.missed.push(c.id.clone());
            if show {
                println!("{} {how}: {:?} {:?}\n     want {} got {got:?}", c.id, c.before, c.say, c.want);
            }
        }
    }
    println!("set {set}: misses {:?}", r.misses);
    for (part, (hit, all)) in &r.by {
        println!("  {part:14} {hit:3} of {all:3} = {:.1} %", 100.0 * *hit as f64 / *all as f64);
    }
    r
}

#[test]
fn the_rules_read_the_cases() {
    if let Ok(sets) = std::env::var("CHAT_CASES") {
        for set in sets.chars() {
            measure(&set.to_string());
        }
        return;
    }
    let missed: Vec<String> = SETS.chars().flat_map(|set| measure(&set.to_string()).missed).collect();
    let new: Vec<&String> = missed.iter().filter(|id| !KNOWN.iter().any(|(known, _)| known == id)).collect();
    assert!(new.is_empty(), "CHAT_CASES=… CHAT_CASES_SHOW=1 shows them: {new:?}");
}

/// The same from the field of the start page to the card it shows, with real computers: the
/// last set, one sentence after the other. Prints how long the page took.
#[tokio::test]
async fn the_page_shows_what_the_rules_read() {
    let lookup = iroh::address_lookup::memory::MemoryLookup::new();
    let mut others = vec![];
    for (name, device) in [
        ("Anna", "Büroserver"),
        ("Ben", "Laptop"),
        ("Carla", "Studio Mac"),
        ("Ben", "Bürorechner"),
        ("Dmitri", "Werkstatt"),
    ] {
        let d = start(&lookup).await;
        set_up(&d, name, device);
        others.push((format!("{name}/{device}"), d));
    }
    let mut here = BTreeMap::new();
    for name in ["w0", "w1", "w2"] {
        let d = start(&lookup).await;
        set_up(&d, "Robin", "Arbeitszimmer");
        for c in world(name) {
            link_by_invite(&d, &others.iter().find(|(id, _)| *id == c.id).unwrap().1).await;
        }
        here.insert(name, d);
    }
    let short = |id: &String| others.iter().find(|(_, d)| d.id().to_string() == *id).expect("a contact").0.clone();
    let mut took = vec![];
    for c in cases(&SETS[SETS.len() - 1..]) {
        let d = &here[c.world.as_str()];
        let token = d.shared().token();
        let (status, _) = post_form(d, "/chat/clear", &[("token", token)]).await;
        assert!(status.is_success());
        let contacts = world(&c.world);
        for before in &c.before {
            match before {
                Value::String(words) => post_form(d, "/chat", &[("token", token), ("q", words)]).await,
                button => {
                    let who = button["who"].as_str().map(|w| id_of(w, &contacts));
                    let who = who.map(|w| others.iter().find(|(id, _)| *id == w).unwrap().1.id().to_string());
                    let mut form = vec![("token", token), ("do", button["button"].as_str().unwrap())];
                    form.extend(who.as_deref().map(|w| ("who", w)));
                    post_form(d, "/chat", &form).await
                }
            };
        }
        let making = |d: &TestDaemon| (d.shared().chat.making(), d.shared().chat.agent());
        let before = making(d);
        let began = std::time::Instant::now();
        let (status, html) = post_form(d, "/chat", &[("token", token), ("q", &c.say)]).await;
        took.push(began.elapsed());
        assert!(status.is_success(), "{}", c.id);
        let turn = d.shared().chat.turns().pop().expect("a turn");
        let stays = c.want["stays"]
            .as_str()
            .filter(|_| making(d) != before)
            .map(|s| if s == "tool" { "tool" } else { "agent" });
        let got = match got(&turn.step, &c.say, &contacts, stays) {
            Got::Card(card, who) => Got::Card(card, who.as_ref().map(short)),
            Got::Page(page, who) => Got::Page(page, who.as_ref().map(short)),
            Got::Who(card, ids) => Got::Who(card, ids.iter().map(short).collect()),
            other => other,
        };
        let known = KNOWN.iter().any(|(id, _)| *id == c.id);
        // An order is checked with the made-up contacts; the page here knows others.
        let order = matches!(got, Got::Order(_));
        assert!(known || order || hit(&c, &got), "{} {:?}: want {} got {got:?}", c.id, c.say, c.want);
        let last = html.split(r#"id="last""#).nth(1).expect("the last turn");
        let last = last.split(r#"class="askbox""#).next().unwrap();
        assert!(last.contains(&esc(&c.say)), "{}: the sentence stands there", c.id);
        if let Got::Card(_, Some(who)) = &got {
            assert!(last.contains(who.split('/').next().unwrap()), "{}: the card names {who}", c.id);
        }
    }
    took.sort();
    println!(
        "{} sentences on the page: median {:?}, p95 {:?}",
        took.len(),
        took[took.len() / 2],
        took[took.len() * 95 / 100]
    );
}
