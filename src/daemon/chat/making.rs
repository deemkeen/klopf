//! The tool the person is making in "Ask Klopf" (CHAT-SPEC, way D, C5).
//!
//! One tool is in the making at a time. What Klopf keeps of it here is small and in memory:
//! the words that say what the computer shall do, whose computer, and words about a change
//! until a button uses them. The draft itself is the one the portal has, one for each contact
//! ([`crate::daemon::work::Draft`]): this module never holds a copy of it, and nothing here
//! writes to it or sends it. A button of the page does that, with the checks of the page.
//!
//! Typed words never write, change or send. Inside the making they are read as what Klopf
//! asked for last: what the tool shall do, whose computer, or what shall be different. A
//! question about something else pauses the making; it stays as it is, and "Go on with …"
//! leads back to it. Words that could be both lead to a question back.

use super::{
    Found, Intent, Known, Reason, Said, Seen, Step, find, plain, read_among, route, stands_in,
    words::{self, Reading},
};
use crate::daemon::writers::Program;

/// The most characters of what the tool shall do: as much as an AI program gets.
pub const MAX_WORDS: usize = crate::write::MAX_WORDS;

/// The tool in the making.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Making {
    /// What the computer shall do, in the person's words. They are in no draft: an AI
    /// program writes from them on its button, or the person writes the tool in the form.
    pub words: String,
    /// Whose computer: the contact's device ID, once the person chose.
    pub who: Option<String>,
    /// What shall be different in the draft, in the person's words, until a button uses them.
    pub change: Option<String>,
    /// Why a button of the last turn did not start what it stands for.
    pub note: Option<String>,
}

/// A button of a card about the tool in the making.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// The field of the card: what the computer shall do. `who`: the contact, where the
    /// button names one.
    Describe { words: String, who: Option<String> },
    /// "Yes, the tool shall do this", where Klopf asked whether the words say that.
    Take,
    /// "Write it with …": the page starts that program for the draft. The words of the field
    /// go along.
    Write { program: Program, words: String },
    /// "Let … change it": the page starts that program for one tool of the draft.
    Revise { program: Program, tool: String },
    /// "Describe one more tool with these words": the words about a change become what a
    /// new tool shall do.
    Anew,
    /// "Stop": the page ends the program that writes for this draft.
    Stop,
    /// "Check the whole proposal".
    Review,
    /// "Send to …", with the version of the draft the person looked at. The page sends, and
    /// keeps what came of it ([`super::Talk::did`]).
    Send(String),
    /// "Go on with the tool".
    Resume,
    /// "Start one for …", where a tool for another contact was asked for: the contact.
    Other(String),
    /// "Leave it": the tool is in the making no more. Its draft stays.
    Leave,
}

/// What came of "Send to …".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It went to the contact's computer.
    Went,
    /// The draft is not the one the person looked at: nothing went, and Klopf shows it again.
    Changed,
    /// The draft is empty: sent already, or taken out. Nothing went a second time.
    Nothing,
    /// It did not go, and why.
    Failed(String),
}

/// Words that would leave or stop something.
const LEAVES: &[&str] = &["cancel", "abbrechen", "brich", "stop", "stopp", "stoppe", "stoppen"];
/// Words that would hand the draft over.
const SENDS: &[&str] = &[
    "send",
    "sende",
    "senden",
    "schick",
    "schicke",
    "schicken",
    "abschicken",
    "absenden",
    "submit",
    "approve",
    "genehmigen",
];

/// Words that lead back: "zurück zum Tool", "weiter mit dem Tool", "back to the tool".
const BACK: &[&str] = &["zurück", "zurueck", "weiter", "wieder", "back", "continue", "on"];

/// Whether a step belongs to the tool in the making: words typed after it are read in it.
pub(super) fn in_the_making(step: &Step) -> bool {
    matches!(
        step,
        Step::Show(Intent::Tool, _)
            | Step::Choose(Intent::Tool, ..)
            | Step::Unsure(..)
            | Step::Change
            | Step::Review
            | Step::Sent(_)
            | Step::Second(_)
            | Step::Leave
    )
}

/// The words as Klopf keeps them: trimmed and cut.
fn clean(words: &str) -> String {
    let cut: String = words.trim().chars().take(MAX_WORDS).collect();
    cut.trim_end().to_owned()
}

fn show(m: Making) -> (Step, Option<Making>) {
    (Step::Show(Intent::Tool, m.who.clone()), Some(m))
}

/// The card of the tool, for `who` where one was named. A tool for another contact than the
/// one in the making is a second one: Klopf asks, and moves nothing.
pub(super) fn toward(who: Option<String>, making: Option<Making>) -> (Step, Option<Making>) {
    let Some(mut m) = making else {
        return show(Making { who, ..Default::default() });
    };
    match (&m.who, who) {
        (Some(now), Some(new)) if *now != new => (Step::Second(new), Some(m)),
        (None, Some(new)) => {
            m.who = Some(new);
            show(m)
        }
        _ => show(m),
    }
}

/// The step for what the person said, and the tool in the making after it. `written`: the
/// draft for the contact in the making holds a tool an AI program wrote.
pub(super) fn turn(
    said: &Said,
    last: Option<&Step>,
    making: Option<Making>,
    seen: Option<&Seen>,
    contacts: &[Known],
    written: bool,
) -> (Step, Option<Making>) {
    // The button of a program that reads a sentence knows no contacts and no tool.
    if let Said::Understand(_) = said {
        return (route(said, last, seen, contacts), making);
    }
    let exists = |id: &str| contacts.iter().any(|c| c.id == id);
    // A tool for someone who is a contact no more is in the making no more.
    let mut making = making.filter(|m| m.who.as_deref().is_none_or(exists));
    if let Some(m) = &mut making {
        m.note = None;
    }
    match said {
        Said::Make(act) => return act_step(act, last, making, &exists),
        // "Back to the tool" names nobody: it leads to the one in the making.
        Said::Words(typed) if making.is_some() && leads_back(typed) => return toward(None, making),
        // "Which Ben?" is answered with a computer, also beside a "please".
        Said::Words(_)
            if matches!(last, Some(Step::Choose(Intent::Tool, ..)))
                && matches!(route(said, last, seen, contacts), Step::Show(Intent::Tool, Some(_))) =>
        {
            let Step::Show(_, who) = route(said, last, seen, contacts) else { return (Step::Change, making) };
            return toward(who, making);
        }
        Said::Words(typed) if last.is_some_and(in_the_making) => {
            if let Some(m) = &mut making
                && let Some(step) = typed_in(typed, last, m, contacts, written)
            {
                return (step, making);
            }
        }
        _ => {}
    }
    match route(said, last, seen, contacts) {
        Step::Show(Intent::Tool, who) => toward(who, making),
        step @ Step::Choose(Intent::Tool, ..) => (step, Some(making.unwrap_or_default())),
        step => (step, making),
    }
}

/// Whether the words ask for the tool and say "back" or "on", and nothing else the rules know.
fn leads_back(typed: &str) -> bool {
    let read = words::read(typed);
    matches!(&read.reading, Reading::Topics(topics) if topics[..] == [Intent::Tool])
        && read.tokens.iter().any(|t| BACK.contains(&t.as_str()))
}

fn act_step(
    act: &Act,
    last: Option<&Step>,
    making: Option<Making>,
    exists: &dyn Fn(&str) -> bool,
) -> (Step, Option<Making>) {
    let mut m = making.unwrap_or_default();
    match act {
        Act::Leave => (Step::Left, None),
        Act::Other(id) if exists(id) => show(Making { who: Some(id.clone()), ..Default::default() }),
        Act::Other(_) => show(Making::default()),
        Act::Describe { words, who } => {
            m.words = clean(words);
            m.change = None;
            match who.clone().filter(|id| exists(id)) {
                Some(id) => toward(Some(id), Some(m)),
                None => show(m),
            }
        }
        Act::Take => {
            if let Some(Step::Unsure(words, ..)) = last {
                m.words = clean(words);
                m.change = None;
            }
            show(m)
        }
        Act::Write { words, .. } => {
            if !words.trim().is_empty() {
                m.words = clean(words);
            }
            m.change = None;
            show(m)
        }
        Act::Anew => {
            if let Some(change) = m.change.take() {
                m.words = change;
            }
            show(m)
        }
        Act::Revise { .. } | Act::Stop | Act::Resume => show(m),
        Act::Review | Act::Send(_) if m.who.is_some() => (Step::Review, Some(m)),
        Act::Review | Act::Send(_) => show(m),
    }
}

/// Words typed while the tool is what the conversation is about. `None`: they are not about
/// it, and the rules read them as anywhere.
fn typed_in(typed: &str, last: Option<&Step>, m: &mut Making, contacts: &[Known], written: bool) -> Option<Step> {
    let read = read_among(typed, contacts);
    let has = |list: &[&str]| read.tokens.iter().any(|t| list.contains(&t.as_str()));
    let named: Vec<&Known> = contacts.iter().filter(|c| stands_in(&plain(&c.name), &read.tokens)).collect();
    // "Anna", "bei Anna", "the laptop": a few words, not a sentence.
    let short = words::tokens(typed).len() <= 3;
    // Klopf asked what the tool shall do, and nothing says it yet.
    let awaits = m.words.is_empty() && !written && matches!(last, Some(Step::Show(Intent::Tool, _) | Step::Unsure(..)));
    // What it shall do is said, and Klopf showed the card with it: a sentence that asks
    // nothing and names nobody says more about it, also where it speaks of files or of
    // starting something.
    let says_it = read.tokens.first().is_some_and(|t| matches!(t.as_str(), "it" | "es" | "er"))
        || has(&["soll", "sollen", "sollte", "should"]);
    let more = ((awaits && says_it) || !m.words.is_empty() || (written && m.who.is_some()))
        && named.is_empty()
        && !read.asks
        && (read.tokens.len() >= 4 || (says_it && read.tokens.len() == 3))
        && !matches!(&read.reading, Reading::Topics(t) if t.iter().any(|i| matches!(i, Intent::Tool | Intent::Agent)))
        && !matches!(read.reading, Reading::Blocked(Reason::Quoted) | Reading::Help)
        && !has(LEAVES)
        && !has(SENDS);
    let reading = if more { &Reading::Nothing } else { &read.reading };
    match reading {
        Reading::Help => None,
        // "Back to the tool."
        Reading::Topics(topics) if topics[..] == [Intent::Tool] => None,
        // "List the files in the folder" and "check the permissions of /srv" may be what
        // the tool shall do, or a question to Klopf. With a contact's name it is a question:
        // "Which files does Ben share?".
        Reading::Topics(topics)
            if awaits
                && !(read.asks && words::says_mine(&read.tokens))
                && !(read.wants && topics[..] == [Intent::Use])
                && named.is_empty()
                && topics.iter().all(|t| {
                    matches!(
                        t,
                        Intent::Files
                            | Intent::Access
                            | Intent::AccessHere
                            | Intent::AccessThere
                            | Intent::Unread
                            | Intent::Use
                            | Intent::Apps
                    )
                }) =>
        {
            Some(Step::Unsure(clean(typed), topics.clone(), None))
        }
        Reading::Topics(_) => None,
        Reading::Blocked(reason) => {
            if *reason == Reason::Decides && (short || !awaits) {
                if has(LEAVES) {
                    return Some(Step::Leave);
                }
                if has(SENDS) {
                    return Some(match &m.who {
                        // Whose computer comes first.
                        None => Step::Show(Intent::Tool, None),
                        // The draft belongs to one computer: it goes to no other.
                        Some(who) if !named.is_empty() && named.iter().all(|c| c.id != *who) => {
                            Step::Second(named[0].id.clone())
                        }
                        Some(_) => Step::Review,
                    });
                }
            }
            // "Delete old logs" may be what the tool shall do. A nod is not.
            (awaits && !short).then(|| Step::Unsure(clean(typed), vec![], None))
        }
        Reading::Nothing => {
            // A name alone says whose computer.
            if short && !named.is_empty() {
                return match find(&read, contacts) {
                    Found::One(id) => Some(match &m.who {
                        Some(now) if *now != id => Step::Second(id),
                        _ => {
                            m.who = Some(id);
                            Step::Show(Intent::Tool, m.who.clone())
                        }
                    }),
                    Found::Ask(which, ids) => Some(Step::Choose(Intent::Tool, which, ids)),
                    Found::Nobody => None,
                };
            }
            // So does a computer's: "on the Studio Mac".
            if m.who.is_none()
                && words::tokens(typed).len() <= 5
                && let Found::One(id) = find(&read, contacts)
            {
                m.who = Some(id);
                return Some(Step::Show(Intent::Tool, m.who.clone()));
            }
            // A tool an AI program wrote is there: the words say what shall be different.
            if written && m.who.is_some() {
                m.change = Some(clean(typed));
                return Some(Step::Change);
            }
            // Klopf asked whose computer, and nobody is called that.
            if m.who.is_none()
                && !m.words.is_empty()
                && short
                && let Found::Ask(which, ids) = find(&read, contacts)
            {
                return Some(Step::Choose(Intent::Tool, which, ids));
            }
            // What the tool shall do, or more of it.
            let more = clean(typed);
            m.words = if m.words.is_empty() { more } else { clean(&format!("{}\n{more}", m.words)) };
            Some(Step::Show(Intent::Tool, m.who.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::chat::Which;

    fn people() -> Vec<Known> {
        let known =
            |id: &str, name: &str, device: &str| Known { id: id.into(), name: name.into(), device: device.into() };
        vec![known("a", "Anna", "Office Mac"), known("b", "Ben", "Laptop"), known("c", "Carla", "Server")]
    }

    /// A conversation: each line is typed, or a button.
    struct Talked {
        last: Option<Step>,
        making: Option<Making>,
        written: bool,
    }

    impl Talked {
        fn new() -> Talked {
            Talked { last: None, making: None, written: false }
        }

        fn say(&mut self, said: Said) -> Step {
            let (step, making) = turn(&said, self.last.as_ref(), self.making.take(), None, &people(), self.written);
            self.making = making;
            self.last = Some(step.clone());
            step
        }

        fn type_(&mut self, words: &str) -> Step {
            self.say(Said::Words(words.into()))
        }

        fn press(&mut self, act: Act) -> Step {
            self.say(Said::Make(act))
        }

        fn m(&self) -> &Making {
            self.making.as_ref().expect("a tool in the making")
        }
    }

    fn tool(who: Option<&str>) -> Step {
        Step::Show(Intent::Tool, who.map(str::to_owned))
    }

    #[test]
    fn the_way_of_the_spec_from_the_first_word_to_the_whole_proposal() {
        let mut t = Talked::new();
        assert_eq!(t.type_("Erstelle ein neues Tool."), tool(None));
        assert_eq!(t.m(), &Making::default(), "nothing is known yet, and nobody is guessed");
        assert_eq!(t.type_("Bestellungen der letzten Woche zusammenfassen."), tool(None));
        assert_eq!(t.m().words, "Bestellungen der letzten Woche zusammenfassen.");
        assert_eq!(t.m().who, None, "whose computer is asked, not guessed");
        assert_eq!(t.type_("Bei Anna."), tool(Some("a")));
        assert_eq!(t.m().who.as_deref(), Some("a"));
        // Without a tool an AI program wrote, more words are more of what it shall do.
        assert_eq!(t.type_("Nimm noch den Vergleich zur Vorwoche mit rein."), tool(Some("a")));
        assert_eq!(
            t.m().words,
            "Bestellungen der letzten Woche zusammenfassen.\nNimm noch den Vergleich zur Vorwoche mit rein."
        );
        // With one, they say what shall be different, and change nothing by themselves.
        t.written = true;
        assert_eq!(t.type_("Bitte auch die Summe je Tag."), Step::Change);
        assert_eq!(t.m().change.as_deref(), Some("Bitte auch die Summe je Tag."));
        assert!(!t.m().words.contains("Summe"));
        // "Send it" shows the whole proposal. It sends nothing: that is a button there.
        assert_eq!(t.type_("Schick das Anna zum Approve."), Step::Review);
        assert_eq!(t.type_("schick es ihr"), Step::Review);
        assert_eq!(t.type_("approve"), Step::Review);
    }

    #[test]
    fn a_question_pauses_the_tool_and_changes_nothing_of_it() {
        let mut t = Talked::new();
        t.type_("Neues Tool für Anna");
        t.type_("Bestellungen zusammenfassen");
        let before = t.m().clone();
        assert_eq!(before.who.as_deref(), Some("a"));
        // Ben does not become whose computer it is for.
        assert_eq!(t.type_("Welche Dateien hat Ben?"), Step::Show(Intent::Files, Some("b".into())));
        assert_eq!(t.m(), &before);
        // Away from the tool, words are not read in it.
        assert_eq!(t.type_("und noch die Summe"), Step::NotUnderstood(Reason::Unknown));
        assert_eq!(t.type_("schick es ihr"), Step::NotUnderstood(Reason::Decides));
        assert_eq!(t.m(), &before);
        // Back, by words or by the button.
        assert_eq!(t.type_("zurück zum Tool"), tool(Some("a")));
        assert_eq!(t.type_("Welche Dateien hat Ben?"), Step::Show(Intent::Files, Some("b".into())));
        assert_eq!(t.press(Act::Resume), tool(Some("a")));
        assert_eq!(t.m(), &before);
    }

    #[test]
    fn a_tool_for_someone_else_is_a_second_one_and_moves_nothing() {
        let mut t = Talked::new();
        t.type_("Neues Tool für Anna");
        t.type_("Bestellungen zusammenfassen");
        let before = t.m().clone();
        for words in ["Neues Tool für Carla", "Carla", "Schick das Carla"] {
            assert_eq!(t.type_(words), Step::Second("c".into()), "{words}");
            assert_eq!(t.m(), &before, "{words}");
        }
        assert_eq!(t.say(Said::Button(Intent::Tool, Some("c".into()))), Step::Second("c".into()));
        // "Go on with Anna" keeps everything; "Start one for Carla" starts empty.
        assert_eq!(t.press(Act::Resume), tool(Some("a")));
        assert_eq!(t.m(), &before);
        t.type_("Carla");
        assert_eq!(t.press(Act::Other("c".into())), tool(Some("c")));
        assert_eq!(t.m(), &Making { who: Some("c".into()), ..Default::default() });
        // Someone who is no contact starts nothing for them.
        assert_eq!(t.press(Act::Other("x".into())), tool(None));
    }

    #[test]
    fn an_app_in_the_description_does_not_lead_away() {
        for words in
            ["Prüfe, ob die App auf dem Server läuft", "Can it check if the app still answers?", "Starte die App neu"]
        {
            let mut t = Talked::new();
            t.type_("Neues Tool für Anna");
            let step = t.type_(words);
            assert!(matches!(step, Step::Show(Intent::Tool, _) | Step::Unsure(..)), "{words}: {step:?}");
        }
    }

    #[test]
    fn words_that_could_be_both_lead_to_a_question_back() {
        let mut t = Talked::new();
        t.type_("Neues Tool für Anna");
        // A wish the rules know, an order, a "not", a quotation: each may be what the tool
        // shall do. Klopf asks, and takes nothing.
        let files = "Liste die größten Dateien im Ordner auf";
        assert_eq!(t.type_(files), Step::Unsure(files.into(), vec![Intent::Files], None));
        assert_eq!(t.m().words, "");
        for words in
            ["Lösche alte Logdateien im Ordner tmp", "Zeige Dienste, die nicht laufen", "Suche nach „error“ im Log"]
        {
            assert_eq!(t.type_(words), Step::Unsure(words.into(), vec![], None), "{words}");
            assert_eq!(t.m().words, "", "{words}");
        }
        // "Yes, the tool shall do this" takes the words Klopf asked about.
        assert_eq!(t.press(Act::Take), tool(Some("a")));
        assert_eq!(t.m().words, "Suche nach „error“ im Log");
        // Once it is said, a wish is a question to Klopf again.
        assert_eq!(t.type_("Zeig mir die Dateien"), Step::Show(Intent::Files, None));

        // A wish that names a contact, or one that no tool is about, is a question at once.
        let mut t = Talked::new();
        t.type_("Neues Tool für Anna");
        assert_eq!(t.type_("Welche Dateien hat Ben?"), Step::Show(Intent::Files, Some("b".into())));
        t.press(Act::Resume);
        assert_eq!(t.type_("Was wartet auf mich?"), Step::Show(Intent::Pending, None));
        assert_eq!(t.m().words, "");

        // A nod is never what a tool shall do, and "help" is help.
        let mut t = Talked::new();
        t.type_("Neues Tool für Anna");
        for words in ["ja", "ok", "mach das", "do it"] {
            assert_eq!(t.type_(words), Step::NotUnderstood(Reason::Decides), "{words}");
            assert_eq!(t.m().words, "", "{words}");
            t.press(Act::Resume);
        }
        assert_eq!(t.type_("Hilfe"), Step::Help);
    }

    #[test]
    fn cancel_asks_what_to_leave_and_leaves_nothing_by_itself() {
        let mut t = Talked::new();
        t.type_("Neues Tool für Anna");
        t.type_("Bestellungen zusammenfassen");
        let before = t.m().clone();
        for words in ["Abbrechen", "cancel", "brich das ab", "stopp"] {
            assert_eq!(t.type_(words), Step::Leave, "{words}");
            assert_eq!(t.m(), &before, "{words}");
        }
        // The button leaves the tool. What it held here is forgotten; no draft is touched here.
        assert_eq!(t.press(Act::Leave), Step::Left);
        assert_eq!(t.making, None);
        assert_eq!(t.type_("Abbrechen"), Step::NotUnderstood(Reason::Decides));
    }

    #[test]
    fn whose_computer_is_asked_and_a_name_that_is_none_is_proposed_only() {
        let mut t = Talked::new();
        t.type_("neues tool");
        // Before anything is said, a few words are what the tool shall do.
        assert_eq!(t.type_("Backup machen"), tool(None));
        assert_eq!(t.m().words, "Backup machen");
        // Then Klopf asked whose computer: nobody is called Karl, and Carla is only proposed.
        let all = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(t.type_("bei Karl"), Step::Choose(Intent::Tool, Which::Nobody("Karl".into()), all));
        assert_eq!(t.m().who, None);
        assert_eq!(t.say(Said::Button(Intent::Tool, Some("c".into()))), tool(Some("c")));
        assert_eq!(t.m().words, "Backup machen");
        // A name inside what the tool shall do chooses nobody.
        let mut t = Talked::new();
        t.type_("neues tool");
        assert_eq!(t.type_("Die Bestellungen für Anna und Ben zusammenfassen"), tool(None));
        assert_eq!(t.m().who, None);
    }

    #[test]
    fn the_buttons_keep_what_was_typed_and_start_nothing_here() {
        let mut t = Talked::new();
        assert_eq!(
            t.press(Act::Describe { words: "  Uptime zeigen  ".into(), who: Some("a".into()) }),
            tool(Some("a"))
        );
        assert_eq!(t.m().words, "Uptime zeigen");
        // "Write it with …" takes the words of the field; an empty field keeps those before.
        t.press(Act::Write { program: Program::Claude, words: "Uptime und Last zeigen".into() });
        assert_eq!(t.m().words, "Uptime und Last zeigen");
        t.press(Act::Write { program: Program::Claude, words: " ".into() });
        assert_eq!(t.m().words, "Uptime und Last zeigen");
        // Words about a change become a new tool's words only on their button.
        t.written = true;
        t.type_("auch den freien Speicher");
        assert_eq!(t.press(Act::Revise { program: Program::Claude, tool: "uptime".into() }), tool(Some("a")));
        assert_eq!(t.m().change.as_deref(), Some("auch den freien Speicher"));
        assert_eq!(t.press(Act::Anew), tool(Some("a")));
        assert_eq!((t.m().words.as_str(), &t.m().change), ("auch den freien Speicher", &None));
        // "Send" without whose computer shows the card that asks.
        let mut t = Talked::new();
        t.type_("neues tool");
        t.type_("Backup machen");
        assert_eq!(t.type_("schick es ab"), tool(None));
        assert_eq!(t.press(Act::Review), tool(None));
        assert_eq!(t.press(Act::Send("v".into())), tool(None));
    }

    #[test]
    fn a_contact_who_is_one_no_more_ends_the_making() {
        let gone = Making { words: "x".into(), who: Some("gone".into()), ..Default::default() };
        let (step, making) = turn(&Said::Make(Act::Resume), Some(&Step::Review), Some(gone), None, &people(), false);
        assert_eq!((step, making), (tool(None), Some(Making::default())));
    }
}
