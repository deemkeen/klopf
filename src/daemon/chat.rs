//! "Ask Klopf": the person's private conversation with Klopf (CHAT-SPEC, C1 to C8).
//!
//! What the person says here is a question to Klopf alone. It is no message, no note and no
//! call: nothing in this module reaches a contact or an agent. One button gives one sentence
//! that the rules did not understand to an AI program of the person's ([`understand`], C4);
//! and where the person turned that on, one of their programs reads every typed sentence
//! first and names what Klopf shows ([`Talk::lead`], [`Talk::led`], CHAT-SPEC section 11).
//! Nothing else here reaches one. What the person types lives in memory only: it is written
//! to no database and no log, and it is gone when Klopf stops. Which cards Klopf showed is
//! kept for some days ([`memory`], C8). A tool in the making
//! ([`making`], C5) is part of it: the words, the contact, and nothing of the draft. So is
//! an agent of the person's own in the making ([`agent_making`], C6): its name and the
//! words, and nothing of its script. One of the two is in the making at a time.
//!
//! A turn leads to at most one step: what Klopf shows next. A step never decides, sends or
//! changes anything; whatever follows is a link or a form of the portal, with its own checks.
//! Typed words are read by the local rules in [`words`]; names in them are matched against
//! the contacts that exist, and where that is not plain, Klopf asks back.

pub mod about;
pub mod agent_making;
pub mod guide;
mod lexicon;
pub mod making;
pub mod memory;
pub mod understand;
pub mod words;

use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
};

use super::writers::Program;
use crate::proto::msg::{Entry, EntryKind};

pub use agent_making::{AgentAct, AgentAt, AgentMaking, AgentNow, UseOutcome};
pub use guide::Goto;
pub use making::{Act, Making, Outcome};
use words::{Read, Reading};
pub use words::{Reason, Way};

/// The longest question, in characters. What goes beyond is cut.
pub const MAX_WORDS: usize = 500;

/// How many turns the conversation keeps. The oldest go first.
const KEEP: usize = 30;

/// What the person wants to see. A closed set: a button names one of these, and so do the
/// rules that read typed words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Contacts,
    /// What a contact shares with the person.
    Files,
    /// Permissions, the way not said.
    Access,
    /// What a contact may do on this computer.
    AccessHere,
    /// What the person may do on a contact's computer.
    AccessThere,
    /// A new tool for a contact's computer.
    Tool,
    /// An agent of the person's own.
    Agent,
    /// What waits for the person's decision.
    Pending,
    /// What the person can do on a contact's computer now: each thing with its button.
    Use,
    /// The person's tasks on a contact's computer.
    Tasks,
    /// What is not read yet: messages the agents did not fetch, notes the person did not see.
    Unread,
    /// The agents a contact shows the person.
    TheirAgents,
    /// The person's own agents, as a list.
    MyAgents,
    /// Apps from outside, such as the Claude app: which are connected, and connecting one.
    Apps,
}

impl Intent {
    /// Every intent.
    pub const ALL: [Intent; 14] = [
        Intent::Contacts,
        Intent::Files,
        Intent::Access,
        Intent::AccessHere,
        Intent::AccessThere,
        Intent::Tool,
        Intent::Agent,
        Intent::Pending,
        Intent::Use,
        Intent::Tasks,
        Intent::Unread,
        Intent::TheirAgents,
        Intent::MyAgents,
        Intent::Apps,
    ];

    /// The shortcuts, in the order of their buttons.
    pub const SHORTCUTS: [Intent; 8] = [
        Intent::Contacts,
        Intent::Files,
        Intent::Access,
        Intent::Use,
        Intent::Tasks,
        Intent::Tool,
        Intent::Agent,
        Intent::Apps,
    ];

    /// The value a button sends.
    pub fn key(self) -> &'static str {
        match self {
            Intent::Contacts => "contacts",
            Intent::Files => "files",
            Intent::Access => "access",
            Intent::AccessHere => "access-here",
            Intent::AccessThere => "access-there",
            Intent::Tool => "tool",
            Intent::Agent => "agent",
            Intent::Pending => "pending",
            Intent::Use => "use",
            Intent::Tasks => "tasks",
            Intent::Unread => "unread",
            Intent::TheirAgents => "their-agents",
            Intent::MyAgents => "my-agents",
            Intent::Apps => "apps",
        }
    }

    pub fn of(key: &str) -> Option<Intent> {
        Intent::ALL.into_iter().find(|i| i.key() == key)
    }

    /// Whether the card is about one contact, so that Klopf asks whose when none is named.
    pub fn about_a_contact(self) -> bool {
        matches!(
            self,
            Intent::Files
                | Intent::Access
                | Intent::AccessHere
                | Intent::AccessThere
                | Intent::Tool
                | Intent::Use
                | Intent::Tasks
                | Intent::TheirAgents
        )
    }

    /// Whether a contact named in the words belongs to the card at all. An agent of one's
    /// own and what waits do not: a name there changes nothing.
    fn takes_a_contact(self) -> bool {
        self.about_a_contact() || self == Intent::Contacts
    }
}

/// What the person did: pressed a button, or typed words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// A button of the page: the intent, and the contact where the button names one (its
    /// device ID).
    Button(Intent, Option<String>),
    /// The button of a folder a contact shares. The page then asks that contact's computer
    /// for the folder's list: the one button of this conversation that asks another computer.
    Open(Place),
    /// The button of one file, where Klopf asked which.
    Pick(Place, String),
    /// "Back to the folder", from one file: the list Klopf holds is shown again. It asks
    /// nobody.
    Back(Place),
    /// "Get" beside a file of the open folder: the page starts the fetch, as the folders
    /// window does. The place is the file's folder.
    Get(Place, String),
    /// "Understand with …" under a sentence the rules did not understand: the page then
    /// starts that program once, for that sentence.
    Understand(Program),
    /// A button of a card about the tool in the making.
    Make(Act),
    /// A button of a card about the agent in the making.
    Agent(AgentAct),
    /// "Do it on …'s computer", beside one thing the person may do there: the page then
    /// sends that one call, as the work page does. The contact's device ID, the agent there
    /// (a task's, or the one of the looks at any time), the thing, and the values the person
    /// filled in, as the form names them.
    Run {
        who: String,
        agent: String,
        op: String,
        values: std::collections::BTreeMap<String, String>,
    },
    /// "Mark as read" beside the messages of an agent: each agent with the place in its
    /// inbox the card showed. What came after that stays new.
    MarkRead(Vec<(String, i64)>),
    /// The switch of a contact on the card of the apps: the app, the contact's device ID, and
    /// whether the app is for them.
    AppFor {
        app: String,
        who: String,
        on: bool,
    },
    Words(String),
    /// "Look around", chosen as the first thing to do: what one can ask.
    Help,
    /// Something from before Klopf restarted. What it was is not kept, only the card it led
    /// to ([`memory`]). No form says this.
    Kept,
}

/// A place in a folder a contact shares with the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The contact's device ID.
    pub who: String,
    /// The share's ID.
    pub grant: String,
    /// The folder below the share's top; empty for the top.
    pub dir: String,
}

/// What a contact's computer listed, for the folder that is open. Klopf keeps the newest
/// only, in memory, so that showing the page again does not ask that computer again.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub place: Place,
    /// When it was listed, as a local time of day.
    pub at: String,
    pub entries: Vec<Entry>,
    /// The folder holds more than this.
    pub more: bool,
    /// Why there is no list: not reachable, not allowed. A list that failed is no empty folder.
    pub problem: Option<String>,
    /// Why "Get" did not start.
    pub note: Option<String>,
}

impl Said {
    /// Typed words as Klopf keeps them: trimmed and cut to [`MAX_WORDS`]. Nothing typed is
    /// nothing said.
    pub fn words(typed: &str) -> Option<Said> {
        let words: String = typed.trim().chars().take(MAX_WORDS).collect();
        let words = words.trim_end().to_owned();
        (!words.is_empty()).then_some(Said::Words(words))
    }
}

/// A contact as the rules see them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// The device ID.
    pub id: String,
    pub name: String,
    /// The name of their computer; may be empty.
    pub device: String,
}

/// Why Klopf asks which contact is meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    /// Several contacts carry the name that was typed.
    SameName(String),
    /// Several contacts were named.
    Several,
    /// Nobody is called what was typed, but these are close. Klopf only proposes them.
    Similar(String),
    /// Nobody is called what was typed.
    Nobody(String),
}

/// What Klopf shows next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The card for what the person wants to see, for one contact where one is known. A card
    /// about a contact without one asks whose.
    Show(Intent, Option<String>),
    /// Klopf asks which contact is meant, among these device IDs.
    Choose(Intent, Which, Vec<String>),
    /// Klopf heard more than one wish, and asks which. The contact, where one was plain.
    Several(Vec<Intent>, Option<String>),
    /// A folder a contact shares, as their computer listed it.
    Folder(Place),
    /// One file of the open folder: "Get", or not.
    File(Place, String),
    /// Several files of the open folder fit the words: Klopf asks which.
    WhichFile(Place, Vec<String>),
    /// What one can ask.
    Help,
    /// Klopf does nothing with the words, and says why.
    NotUnderstood(Reason),
    /// A program was asked what the sentence before means. The step stays until the program
    /// answers or fails; then [`Talk::asked`] puts the step it led to in its place.
    Asked(Program),
    /// While Klopf waits for what a tool shall do: words that read as something else too.
    /// Klopf asks whether they say what the tool shall do. The words, the wishes the rules
    /// read in them, and the contact where one was plain.
    Unsure(String, Vec<Intent>, Option<String>),
    /// Words about a change to the draft of the tool in the making. They changed nothing.
    Change,
    /// The whole proposal for the contact of the tool in the making, before it goes.
    Review,
    /// "Send to …" was pressed, and what came of it.
    Sent(Outcome),
    /// A tool for another contact (their device ID) was asked for while one is in the
    /// making: Klopf asks which to go on with.
    Second(String),
    /// "Cancel", typed while a tool is in the making: Klopf asks what to leave.
    Leave,
    /// The person left the tool they were making. Its draft stays.
    Left,
    /// The agent in the making, where its card is not what is shown: a question back, the
    /// script before it is used, what came of "Use this script".
    Agent(AgentAt),
    /// A tool was asked for while an agent is in the making, or an agent while a tool is:
    /// Klopf asks which to go on with. One thing is in the making at a time.
    Switch(To),
    /// Beside a contact's conversation, the words name other contacts (their device IDs):
    /// Klopf names the way to their conversations. Nothing went to anyone.
    Elsewhere(Vec<String>),
    /// Klopf has no card for this, but a page that exists: what it holds and the way to it.
    /// For a page of one contact, whose (a device ID), where the words say so.
    Guide(Goto, Option<String>),
}

/// What was asked for while something else is in the making.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    /// A tool, for the contact where one was plain (their device ID).
    Tool(Option<String>),
    /// An agent of the person's own.
    Agent,
}

/// What the portal holds at the moment of a turn, as far as the rules for the tool and the
/// agent in the making need it. The page reads it; nothing here is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Now {
    /// The draft for the contact of the tool in the making holds a tool an AI program
    /// wrote: words about it say what shall be different.
    pub written: bool,
    /// Something of the tool in the making is begun: words, a draft, a program that writes.
    pub tool_begun: bool,
    /// The agent in the making, as the store has it.
    pub agent: AgentNow,
    /// Something of the agent in the making is begun: words, or a script not in use yet.
    pub agent_begun: bool,
}

/// What Klopf asked last and still waits for: a name, or a way.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    intent: Intent,
    contact: Option<String>,
}

fn open(last: Option<&Step>) -> Option<Open> {
    match last? {
        Step::Show(intent, None) | Step::Choose(intent, _, _) if intent.about_a_contact() => {
            Some(Open { intent: *intent, contact: None })
        }
        Step::Show(Intent::Access, Some(c)) => Some(Open { intent: Intent::Access, contact: Some(c.clone()) }),
        _ => None,
    }
}

/// Lower case, without marks: as [`words::read`] makes its tokens.
fn plain(text: &str) -> Vec<String> {
    words::tokens(text)
}

/// Reads a sentence, with the contacts as the people in it.
fn read_among(typed: &str, contacts: &[Known]) -> Read {
    let mut names: Vec<Vec<String>> = contacts.iter().map(|c| plain(&c.name)).collect();
    // "Anna Maria" before "Anna", where both are contacts.
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    words::read_with(typed, &names)
}

/// Whether the words name a contact.
fn names_one(read: &Read, contacts: &[Known]) -> bool {
    contacts.iter().any(|c| stands_in(&plain(&c.name), &read.tokens))
}

/// Whether `name` stands in `tokens` as whole words, its last word also as "Bens".
fn stands_in(name: &[String], tokens: &[String]) -> bool {
    if name.is_empty() || name.len() > tokens.len() {
        return false;
    }
    tokens.windows(name.len()).any(|w| {
        let (last, first) = name.split_last().expect("not empty");
        let (w_last, w_first) = w.split_last().expect("same length");
        w_first == first && (w_last == last || *w_last == format!("{last}s"))
    })
}

/// Whose a computer in the words is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// "My laptop", "this laptop", "the laptop of mine": the person's own.
    Mine,
    /// "Ben's laptop", "the laptop of Ben", "Ben's new laptop": whose name stands there.
    Theirs(usize),
    /// "The laptop", with no word for whose. `on`: something is done on it.
    Open { on: bool },
}

/// Each time the computer called `device` stands in the words, whose it is. `names` are those
/// of the contacts, and `Theirs` says which one.
fn owners(device: &[String], tokens: &[String], names: &[Vec<String>]) -> Vec<Owner> {
    use lexicon::C;
    let a = |t: &String, groups: &[C]| lexicon::classes(t).iter().any(|c| groups.contains(c));
    // Whose name ends at `end`, also as "Bens".
    let ends = |end: usize| names.iter().position(|n| n.len() <= end && stands_in(n, &tokens[end - n.len()..end]));
    let begins = |from: usize| {
        names.iter().position(|n| from + n.len() <= tokens.len() && stands_in(n, &tokens[from..from + n.len()]))
    };
    let mut all = vec![];
    for at in 0..(tokens.len() + 1).saturating_sub(device.len()) {
        let behind = at + device.len();
        if device.is_empty() || !stands_in(device, &tokens[at..behind]) {
            continue;
        }
        // "… of Ben", "… von mir", "… here".
        let of = tokens.get(behind).is_some_and(|t| a(t, &[C::From]) || t == "of");
        let after = match tokens.get(behind) {
            // "Ben (Laptop) here": the name right before it says more.
            _ if ends(at).is_some() => None,
            Some(t) if a(t, &[C::Here]) => Some(Owner::Mine),
            _ if of && tokens.get(behind + 1).is_some_and(|t| a(t, &[C::Me, C::Mine])) => Some(Owner::Mine),
            _ if of => begins(behind + 1).map(Owner::Theirs),
            _ => None,
        };
        // "my old …", "Ben's new …": back to the word that says whose, past what describes it.
        let mut owner = after;
        let mut k = at;
        while owner.is_none() && k > 0 && at - k < 3 {
            let before = &tokens[k - 1];
            owner = if a(before, &[C::Mine, C::This]) {
                Some(Owner::Mine)
            } else if let Some(who) = ends(k) {
                Some(Owner::Theirs(who))
            } else if a(before, &[C::On, C::At]) {
                Some(Owner::Open { on: true })
            } else if a(before, &[C::From, C::To, C::And]) {
                Some(Owner::Open { on: false })
            } else {
                None
            };
            k -= 1;
        }
        // A computer somebody calls "My Laptop" says nothing in "on my laptop".
        let called_mine = device.first().is_some_and(|t| a(t, &[C::Mine]));
        all.push(if called_mine { Owner::Mine } else { owner.unwrap_or(Owner::Open { on: false }) });
    }
    all
}

/// Whether the words name this contact's computer, and not another's of that name: only then
/// may it tell people apart. "What may Ben do on the laptop?" can be either's, so it does not.
fn names_computer(c: &Known, read: &Read, contacts: &[Known]) -> bool {
    let names: Vec<Vec<String>> = contacts.iter().map(|c| plain(&c.name)).collect();
    let here = matches!(&read.reading, Reading::Topics(t) if t[..] == [Intent::AccessHere]);
    owners(&plain(&c.device), &read.tokens, &names).into_iter().any(|owner| match owner {
        Owner::Mine => false,
        Owner::Theirs(who) => names[who] == plain(&c.name),
        Owner::Open { on } => !(on && here),
    })
}

/// How many single changes turn `a` into `b`.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut before = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let above = row[j];
            row[j] = if a[i - 1] == b[j - 1] { before } else { 1 + before.min(above).min(row[j - 1]) };
            before = above;
        }
    }
    row[b.len()]
}

enum Found {
    /// No name in the words.
    Nobody,
    One(String),
    Ask(Which, Vec<String>),
}

/// Whom the words name, among the contacts that exist. A name counts when it stands there
/// whole; a name that is only close is proposed, never taken.
fn find(read: &Read, contacts: &[Known]) -> Found {
    let named: Vec<&Known> = contacts.iter().filter(|c| stands_in(&plain(&c.name), &read.tokens)).collect();
    if !named.is_empty() {
        // The same name on several computers: the computer's name in the words tells them
        // apart. It tells nobody else apart: of two people named, both stay.
        let same = |a: &Known, b: &Known| a.name.to_lowercase() == b.name.to_lowercase();
        let by_device: Vec<&Known> = named.iter().copied().filter(|c| names_computer(c, read, contacts)).collect();
        let named: Vec<&Known> = named
            .into_iter()
            .filter(|c| by_device.iter().any(|d| d.id == c.id) || !by_device.iter().any(|d| same(d, c)))
            .collect();
        if let [one] = named.as_slice() {
            return Found::One(one.id.clone());
        }
        let ids = named.iter().map(|c| c.id.clone()).collect();
        let first = &named[0].name;
        let which = if named.iter().all(|c| c.name.to_lowercase() == first.to_lowercase()) {
            Which::SameName(first.clone())
        } else {
            Which::Several
        };
        return Found::Ask(which, ids);
    }
    if read.hint.is_empty() {
        // Nobody is named, but a computer is: "on the Studio Mac". "My laptop" is none of it.
        let by_device: Vec<&Known> = contacts
            .iter()
            .filter(|c| read.way != Some(words::Way::Here) && names_computer(c, read, contacts))
            .collect();
        return match by_device.as_slice() {
            [one] => Found::One(one.id.clone()),
            _ => Found::Nobody,
        };
    }
    let typed = read.hint.join(" ");
    let close: Vec<String> = contacts
        .iter()
        .filter(|c| {
            let name = c.name.to_lowercase();
            read.hint.iter().any(|h| {
                let h = h.to_lowercase();
                let limit = if name.chars().count() >= 8 { 2 } else { 1 };
                name.chars().count() >= 4
                    && (distance(&h, &name) <= limit || distance(h.trim_end_matches('s'), &name) <= limit)
            })
        })
        .map(|c| c.id.clone())
        .collect();
    if close.is_empty() {
        Found::Ask(Which::Nobody(typed), contacts.iter().map(|c| c.id.clone()).collect())
    } else {
        Found::Ask(Which::Similar(typed), close)
    }
}

/// The step for an intent and whom the words name.
fn step_for(intent: Intent, found: Found) -> Step {
    if !intent.takes_a_contact() {
        return Step::Show(intent, None);
    }
    match found {
        Found::Nobody => Step::Show(intent, None),
        Found::One(id) => Step::Show(intent, Some(id)),
        // Without contacts there is nobody to choose: the card says what to do first.
        Found::Ask(_, ids) if ids.is_empty() => Step::Show(intent, None),
        // "Show me my contacts and Karl": the list shows that there is no Karl.
        Found::Ask(Which::Nobody(_), _) if intent == Intent::Contacts => Step::Show(intent, None),
        Found::Ask(which, ids) => Step::Choose(intent, which, ids),
    }
}

/// The files of a listed folder the words name: by their whole name, else by the name
/// without its ending, else by the ending alone ("the CSV").
fn files_named(tokens: &[String], entries: &[Entry]) -> Vec<String> {
    let stands = |name: &[String]| !name.is_empty() && tokens.windows(name.len()).any(|w| w == name);
    let files: Vec<&Entry> = entries.iter().filter(|e| e.kind == EntryKind::File).collect();
    let by = |fits: &dyn Fn(&str) -> bool| -> Vec<String> {
        files.iter().filter(|e| fits(&e.name.to_lowercase())).map(|e| e.name.clone()).collect()
    };
    let whole = by(&|name| stands(&plain(name)));
    if !whole.is_empty() {
        return whole;
    }
    let stem = by(&|name| name.rsplit_once('.').is_some_and(|(stem, _)| stands(&plain(stem))));
    if !stem.is_empty() {
        return stem;
    }
    by(&|name| name.rsplit_once('.').is_some_and(|(_, ending)| tokens.iter().any(|t| t == ending)))
}

/// The step for what the person said, after what Klopf showed last.
///
/// A button leads to its card; a contact it names must exist. Typed words go through the
/// rules. Whatever they say, also "yes", "send it" or "approve", the result is something to
/// look at, and nothing else.
pub fn route(said: &Said, last: Option<&Step>, seen: Option<&Seen>, contacts: &[Known]) -> Step {
    let exists = |id: &String| contacts.iter().any(|c| c.id == *id);
    let typed = match said {
        Said::Button(intent, contact) => return Step::Show(*intent, contact.clone().filter(exists)),
        // Only under a sentence the rules did not understand; anywhere else the button is none.
        Said::Understand(program) => {
            return match last {
                Some(Step::NotUnderstood(Reason::Unknown)) => Step::Asked(*program),
                _ => Step::NotUnderstood(Reason::Unknown),
            };
        }
        Said::Help => return Step::Help,
        // Nobody says this: it stands for what was said before a restart.
        Said::Kept => {
            return Step::NotUnderstood(Reason::Unknown);
        }
        // The buttons of a folder: of a contact who is one no more, they show nothing.
        Said::Open(place) | Said::Back(place) | Said::Pick(place, _) | Said::Get(place, _) if !exists(&place.who) => {
            return Step::Show(Intent::Files, None);
        }
        Said::Open(place) | Said::Back(place) | Said::Get(place, _) => return Step::Folder(place.clone()),
        Said::Pick(place, file) => return Step::File(place.clone(), file.clone()),
        // The card it stands in, again: there it says what came of it.
        Said::Run { who, .. } => return Step::Show(Intent::Use, Some(who.clone()).filter(exists)),
        Said::MarkRead(_) => return Step::Show(Intent::Unread, None),
        Said::AppFor { .. } => return Step::Show(Intent::Apps, None),
        // The buttons of the tool in the making go through [`making::turn`].
        Said::Make(_) => return Step::Show(Intent::Tool, None),
        Said::Agent(_) => return Step::Show(Intent::Agent, None),
        Said::Words(typed) => typed,
    };
    let read = read_among(typed, contacts);
    // Words about the folder that is open: "the CSV", "bestellungen.csv". They choose a file
    // to look at; they never fetch it. A name of a contact in the words is a new question.
    let place = match last {
        Some(Step::Folder(p) | Step::File(p, _) | Step::WhichFile(p, _)) => Some(p),
        _ => None,
    };
    let about_files = match &read.reading {
        Reading::Nothing => true,
        Reading::Topics(topics) => topics[..] == [Intent::Files],
        _ => false,
    };
    if let Some(place) = place
        && let Some(seen) = seen.filter(|s| s.place == *place && s.problem.is_none())
        && about_files
        && !contacts.iter().any(|c| stands_in(&plain(&c.name), &read.tokens))
    {
        match &files_named(&read.tokens, &seen.entries)[..] {
            [] => {}
            [one] => return Step::File(place.clone(), one.clone()),
            several => return Step::WhichFile(place.clone(), several.to_vec()),
        }
    }
    let named = names_one(&read, contacts);
    match &read.reading {
        Reading::Blocked(Reason::Negated) if !read.without.is_empty() => {
            follows(&read, last, contacts).unwrap_or(Step::NotUnderstood(Reason::Negated))
        }
        Reading::Blocked(reason) => Step::NotUnderstood(*reason),
        Reading::Help => Step::Help,
        Reading::Topics(topics) => match topics[..] {
            [intent] => match find(&read, contacts) {
                // "What may he do here?", "And over there?": whom the card before was about.
                // The same for a word that only answers "Which of the two?".
                Found::Nobody
                    if intent.about_a_contact()
                        && !contacts.iter().any(|c| stands_in(&plain(&c.name), &read.without))
                        && (read.refers || asked_about(last, intent)) =>
                {
                    Step::Show(intent, whom(last).filter(exists))
                }
                // "Anna has none yet, I will make her a tool."
                Found::Nobody if read.refers => {
                    step_for(intent, find(&Read { tokens: read.without.clone(), ..read.clone() }, contacts))
                }
                found => step_for(intent, found),
            },
            _ => {
                let contact = match find(&read, contacts) {
                    Found::One(id) => Some(id),
                    _ => None,
                };
                Step::Several(topics.clone(), contact)
            }
        },
        // No wish in the words. They may answer what Klopf asked last, or add to it.
        Reading::Nothing => {
            let follows = follows(&read, last, contacts);
            if let Some(step) = follows {
                return step;
            }
            // No card, but a page that exists: the way to it.
            if let Some(page) = read.page {
                return guide_to(page, &read, contacts);
            }
            let Some(open) = open(last) else { return Step::NotUnderstood(Reason::Unknown) };
            let way = |w: Way| if w == Way::Here { Intent::AccessHere } else { Intent::AccessThere };
            if let (Intent::Access, Some(w)) = (open.intent, read.way)
                && read.hint.is_empty()
                && !named
            {
                return Step::Show(way(w), open.contact.filter(exists));
            }
            // "Which Ben?" may be answered with the computer alone: "the laptop".
            if let Some(Step::Choose(_, _, ids)) = last {
                let asked = contacts.iter().filter(|c| ids.contains(&c.id));
                let by_device: Vec<&Known> = asked.filter(|c| names_computer(c, &read, contacts)).collect();
                if let [one] = by_device.as_slice() {
                    return Step::Show(open.intent, Some(one.id.clone()));
                }
            }
            match find(&read, contacts) {
                Found::Nobody => Step::NotUnderstood(Reason::Unknown),
                found => step_for(open.intent, found),
            }
        }
    }
}

/// Whom the last card was about.
fn whom(last: Option<&Step>) -> Option<String> {
    match last? {
        Step::Show(_, who) | Step::Several(_, who) | Step::Guide(_, who) => who.clone(),
        Step::Folder(place) | Step::File(place, _) | Step::WhichFile(place, _) => Some(place.who.clone()),
        _ => None,
    }
}

/// Whether `intent` is an answer to what Klopf asked last about one contact: which way, or
/// which of several views.
fn asked_about(last: Option<&Step>, intent: Intent) -> bool {
    match last {
        Some(Step::Show(Intent::Access, Some(_))) => matches!(intent, Intent::AccessHere | Intent::AccessThere),
        Some(Step::Several(of, Some(_))) => of.contains(&intent),
        _ => false,
    }
}

/// Words that choose by the order things were named in.
const FIRST: &[&str] = &["first", "erste", "ersten", "erstes", "ersteren", "former"];
const SECOND: &[&str] = &["second", "zweite", "zweiten", "zweites", "latter"];
const LAST: &[&str] = &["last", "letzte", "letzten", "letztes"];
/// "And the other way round?"
const ROUND: &[&str] = &["umgekehrt", "andersrum", "andersherum", "versa", "round", "around"];

/// Words without a wish that go on from the last card: "and Carla?", "the second one", "and
/// the other way round?". `None` where they do not.
fn follows(read: &Read, last: Option<&Step>, contacts: &[Known]) -> Option<Step> {
    let says = |list: &[&str]| read.tokens.iter().any(|t| list.contains(&t.as_str()));
    let nth = |count: usize| match () {
        _ if says(FIRST) => Some(0),
        _ if says(SECOND) => Some(1),
        _ if says(LAST) => count.checked_sub(1),
        _ => None,
    };
    let a = |group: lexicon::C| read.tokens.iter().any(|t| lexicon::classes(t).contains(&group));
    match last? {
        // "Not the laptop, the other one."
        Step::Choose(intent, _, ids) if !read.without.is_empty() => {
            let refused = |id: &&String| {
                contacts.iter().find(|c| c.id == **id).is_some_and(|c| {
                    let same = contacts.iter().filter(|o| o.name == c.name).count() > 1;
                    stands_in(&plain(&c.device), &read.without) || (!same && stands_in(&plain(&c.name), &read.without))
                })
            };
            match ids.iter().filter(|id| !refused(id)).collect::<Vec<_>>()[..] {
                [one] if ids.len() > 1 => Some(Step::Show(*intent, Some(one.clone()))),
                _ => None,
            }
        }
        // "The one that is there", "a new one".
        Step::Several(of, who)
            if (a(lexicon::C::Exists) || a(lexicon::C::New))
                && of.iter().any(|i| matches!(i, Intent::Tool | Intent::Agent)) =>
        {
            let made = |i: &&Intent| matches!(i, Intent::Tool | Intent::Agent);
            let new = a(lexicon::C::New);
            let intent = *of.iter().find(|i| made(i) == new)?;
            Some(Step::Show(intent, who.clone().filter(|_| intent.takes_a_contact())))
        }
        // "And which do I have?"
        Step::Show(Intent::TheirAgents, _) if read.adds && words::says_mine(&read.tokens) => {
            Some(Step::Show(Intent::MyAgents, None))
        }
        Step::Show(Intent::MyAgents, _) if read.adds => match find(read, contacts) {
            Found::Nobody => None,
            found => Some(step_for(Intent::TheirAgents, found)),
        },
        Step::Choose(intent, which, ids) if !matches!(which, Which::Nobody(_)) => {
            let id = ids.get(nth(ids.len())?)?;
            Some(Step::Show(*intent, Some(id.clone())))
        }
        Step::Several(of, who) => {
            let intent = *of.get(nth(of.len())?)?;
            Some(Step::Show(intent, who.clone().filter(|_| intent.takes_a_contact())))
        }
        Step::Show(intent, Some(who)) if intent.about_a_contact() => {
            let turned = match intent {
                Intent::AccessHere => Some(Intent::AccessThere),
                Intent::AccessThere => Some(Intent::AccessHere),
                _ => None,
            };
            if says(ROUND)
                && let Some(turned) = turned
            {
                return Some(Step::Show(turned, Some(who.clone())));
            }
            // "And at Carla's?": the same card for somebody else. A name in a sentence that
            // says something else is none of it.
            let short = read.adds || read.tokens.len() <= 3;
            match find(read, contacts) {
                Found::Nobody if read.adds && turned.is_some() => {
                    let way = if read.way? == Way::Here { Intent::AccessHere } else { Intent::AccessThere };
                    Some(Step::Show(way, Some(who.clone())))
                }
                Found::Ask(Which::Nobody(_), _) if !read.adds => None,
                Found::Nobody => None,
                found if short && read.page.is_none() => Some(step_for(*intent, found)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The way to a page: for a contact's page with the contact, where the words name one.
fn guide_to(page: Goto, read: &Read, contacts: &[Known]) -> Step {
    let who = match find(read, contacts) {
        Found::One(id) if page.of_a_contact() => Some(id),
        _ => None,
    };
    Step::Guide(page, who)
}

/// Where what the words order is done, for the card that says Klopf takes no order: the
/// page, and the contact the words name (a device ID).
pub fn place_of_order(typed: &str, contacts: &[Known]) -> Option<(Goto, Option<String>)> {
    let read = read_among(typed, contacts);
    match guide_to(read.page?, &read, contacts) {
        Step::Guide(page, who) => Some((page, who)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub said: Said,
    pub step: Step,
    /// The program that was asked, where the step comes from one.
    pub by: Option<By>,
    /// When, in UTC.
    pub at: String,
}

/// A program that was asked about a sentence, and what came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct By {
    pub program: Program,
    /// Why nothing came of it, as a sentence for the person. `None`: it answered, and the
    /// turn's step is what its answer led to.
    pub failed: Option<String>,
    /// The program read the sentence because it leads, not for a button under it.
    pub led: bool,
    /// The step is what Klopf's rules read: the program said the sentence belongs to what
    /// is open, or it failed.
    pub rules: bool,
    /// One short sentence of the program's for the person, where it named no view.
    pub said: Option<String>,
    /// A program that leads may read this turn again, as one of the questions before: it
    /// was typed since the person turned that program on. Turning one on, or another, starts
    /// anew ([`Talk::lead_anew`]).
    pub again: bool,
}

/// What came of a program that leads, for the sentence it read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// What Klopf shows, from the view the program named.
    Step(Step),
    /// No view: the step, and the program's sentence where it has one.
    Said(Step, Option<String>),
    /// Klopf's rules read the sentence: it belongs to what is open, or the program failed.
    Rules,
}

#[derive(Default)]
struct Kept {
    /// Oldest turn first.
    turns: VecDeque<Turn>,
    seen: Option<Seen>,
    /// The tool in the making.
    making: Option<Making>,
    /// The agent in the making. Never beside a tool: one thing at a time.
    agent: Option<AgentMaking>,
    /// The contact (their device ID) whose full view the person opened from a card here.
    larger: Option<String>,
    /// Why "Do it" sent nothing, for the card it stands in. Gone with the next turn.
    not_done: Option<String>,
    /// What a button of the last turn did, for the card it stands in.
    done: Option<String>,
    /// The sentence a program reads now: its number, and what the portal held when it was
    /// given to the program.
    lead: Option<(u64, Now)>,
    /// The number of the last sentence given to a program.
    lead_seq: u64,
    /// The last of them from before the person turned a program on, or another, or it off.
    lead_before: u64,
}

/// The step for what the person said, and what is in the making after it: a tool, an agent
/// or neither. Something else asked for while one is begun leads to a question.
fn turn(
    said: &Said,
    last: Option<&Step>,
    tool: Option<Making>,
    mut agent: Option<AgentMaking>,
    seen: Option<&Seen>,
    contacts: &[Known],
    now: Now,
) -> (Step, Option<Making>, Option<AgentMaking>) {
    match said {
        // The button of a program that reads a sentence knows no contacts and nothing made.
        Said::Understand(_) => return (route(said, last, seen, contacts), tool, agent),
        // A button of a page that is not the one of now: an agent's, while a tool is in the
        // making. Klopf asks; "Start an agent" is the answer.
        Said::Agent(act) if agent.is_none() && tool.is_some() && *act != AgentAct::Other => {
            return (Step::Switch(To::Agent), tool, agent);
        }
        Said::Make(act) if tool.is_none() && agent.is_some() && !matches!(act, Act::Other(_)) => {
            return (Step::Switch(To::Tool(None)), tool, agent);
        }
        Said::Agent(act) => {
            let (step, agent) = agent_making::act_step(act, last, agent);
            // A button of the agent's cards makes the agent what is in the making.
            let tool = if agent.is_some() { None } else { tool };
            return (step, tool, agent);
        }
        _ => {}
    }
    if let Some(m) = &mut agent {
        m.note = None;
    }
    if let Said::Words(typed) = said {
        if let Some(m) = &mut agent {
            // "Back to the agent."
            if agent_making::leads_back(typed) {
                return (Step::Show(Intent::Agent, None), tool, agent);
            }
            if last.is_some_and(agent_making::in_the_making)
                && let Some(step) = agent_making::typed_in(typed, last, m, contacts, now.agent)
            {
                return (step, tool, agent);
            }
        }
        // "An agent for Anna": an agent is the person's own, on this computer; what runs on
        // Anna's computer is a tool. Klopf says so and offers both.
        let read = read_among(typed, contacts);
        if matches!(&read.reading, Reading::Topics(topics) if topics[..] == [Intent::Agent])
            && names_one(&read, contacts)
        {
            let who = match find(&read, contacts) {
                Found::One(id) => Some(id),
                _ => None,
            };
            return (Step::Several(vec![Intent::Agent, Intent::Tool], who), tool, agent);
        }
    }
    let (step, tool_after) = making::turn(said, last, tool.clone(), seen, contacts, now.written);
    if let Said::Make(_) = said {
        // A button of the tool's cards makes the tool what is in the making.
        let agent = if tool_after.is_some() { None } else { agent };
        return (step, tool_after, agent);
    }
    let (step, mut tool, mut agent) = begin(step, if now.agent_begun { tool } else { tool_after }, agent, now);
    if let Said::Words(typed) = said {
        fill(typed, &step, tool.as_mut(), agent.as_mut(), now);
    }
    (step, tool, agent)
}

/// Where a step begins a tool or an agent: the one place that decides whether Klopf asks first
/// ([`Step::Switch`]), whoever read the sentence: the rules, a shortcut or a program. One
/// thing is in the making at a time. While something of the other is begun, Klopf asks and
/// changes nothing of it; a card nobody filled in gives way without a question. Any other
/// step leaves both as they are.
fn begin(
    step: Step,
    tool: Option<Making>,
    agent: Option<AgentMaking>,
    now: Now,
) -> (Step, Option<Making>, Option<AgentMaking>) {
    let wants_tool = match &step {
        Step::Show(Intent::Tool, who) => Some(who.clone()),
        Step::Choose(Intent::Tool, ..) => Some(None),
        _ => None,
    };
    if let Some(who) = wants_tool {
        if agent.is_some() && now.agent_begun {
            return (Step::Switch(To::Tool(who)), tool, agent);
        }
        let (step, tool) = match step {
            Step::Show(_, who) => making::toward(who, tool),
            step => (step, Some(tool.unwrap_or_default())),
        };
        return (step, tool, None);
    }
    match step {
        Step::Show(Intent::Agent, _) if tool.is_some() && now.tool_begun => (Step::Switch(To::Agent), tool, agent),
        Step::Show(Intent::Agent, _) => (step, None, Some(agent.unwrap_or_default())),
        step => (step, tool, agent),
    }
}

/// What the sentence that asks for a tool or an agent says of it already, put into the card:
/// what the tool shall do, and the agent's name. The same whoever read the sentence: a program
/// says no more than the card. What is there already stays.
fn fill(typed: &str, step: &Step, tool: Option<&mut Making>, agent: Option<&mut AgentMaking>, now: Now) {
    match step {
        Step::Show(Intent::Tool, _) | Step::Choose(Intent::Tool, ..) => {
            if let Some(m) = tool.filter(|m| m.words.is_empty() && !now.written)
                && let Some(does) = words::does_of(typed)
            {
                m.words = does;
            }
        }
        Step::Show(Intent::Agent, _) => {
            if let Some(m) = agent.filter(|m| m.name.is_empty())
                && let Some(name) = agent_named(typed)
            {
                m.name = name;
            }
        }
        _ => {}
    }
}

/// The name in "a new agent named books". It stands in the field of the card, and no agent
/// is added.
fn agent_named(typed: &str) -> Option<String> {
    let words = words::tokens(typed);
    let at = words.iter().position(|w| matches!(w.as_str(), "namens" | "named" | "called"))?;
    words.get(at + 1).filter(|name| crate::store::valid_agent_name(name)).cloned()
}

impl Kept {
    /// Puts another conversation in this one's place. The numbers of sentences given to a
    /// program go on: an answer to a sentence of before must not fit one of after.
    fn become_(&mut self, other: Kept) {
        *self = Kept { lead_seq: self.lead_seq, ..other };
    }

    /// The sentence the last turn waits with was given to a program. Returns its number.
    fn given(&mut self, now: Now) -> u64 {
        self.lead_seq += 1;
        self.lead = Some((self.lead_seq, now));
        self.lead_seq
    }

    /// What the portal held when the sentence numbered `seq` was given to `program`, if the
    /// conversation still waits for that answer.
    fn waits(&self, seq: u64, program: Program) -> Option<Now> {
        let (number, now) = self.lead?;
        (number == seq && self.turns.back()?.step == Step::Asked(program)).then_some(now)
    }

    fn keep(&mut self, turn: Turn) {
        self.not_done = None;
        self.done = None;
        if self.turns.len() == KEEP {
            self.turns.pop_front();
        }
        self.turns.push_back(turn);
    }
}

/// The conversation so far, the one folder list it holds and the one tool in the making.
#[derive(Default)]
pub struct Talk {
    kept: Mutex<Kept>,
    sending: tokio::sync::Mutex<()>,
    /// Where the cards of this conversation are kept over a restart.
    home: OnceLock<memory::Home>,
}

/// The conversation, held to change it. What the change leaves is written down when this is
/// let go, so that no change can be forgotten.
struct Change<'a> {
    kept: std::sync::MutexGuard<'a, Kept>,
    home: Option<&'a memory::Home>,
}

impl std::ops::Deref for Change<'_> {
    type Target = Kept;
    fn deref(&self) -> &Kept {
        &self.kept
    }
}

impl std::ops::DerefMut for Change<'_> {
    fn deref_mut(&mut self) -> &mut Kept {
        &mut self.kept
    }
}

impl Drop for Change<'_> {
    fn drop(&mut self) {
        if let Some(home) = self.home {
            home.keep(&self.kept);
        }
    }
}

impl Talk {
    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self) -> Change<'_> {
        Change { kept: self.lock(), home: self.home.get() }
    }

    /// Takes what the person said and keeps the turn.
    pub fn say(&self, said: Said, contacts: &[Known]) -> Step {
        self.say_with(said, contacts, Now::default())
    }

    /// As [`Talk::say`], with what the portal holds now of the tool or the agent in the
    /// making ([`Now`]).
    pub fn say_with(&self, said: Said, contacts: &[Known], now: Now) -> Step {
        let mut kept = self.change();
        let last = kept.turns.back().map(|t| t.step.clone());
        let (step, making, agent) =
            turn(&said, last.as_ref(), kept.making.take(), kept.agent.take(), kept.seen.as_ref(), contacts, now);
        kept.making = making;
        kept.agent = agent;
        kept.keep(Turn { said, step: step.clone(), by: None, at: memory::now() });
        step
    }

    /// Takes what the person said beside the conversation with `about` (a device ID): the
    /// contact is what it is about ([`about::route_about`]). Nothing is in the making here.
    pub fn say_about(&self, said: Said, contacts: &[Known], about: &str) -> Step {
        let mut kept = self.change();
        let last = kept.turns.back().map(|t| t.step.clone());
        let step = about::route_about(&said, last.as_ref(), kept.seen.as_ref(), contacts, about);
        kept.keep(Turn { said, step: step.clone(), by: None, at: memory::now() });
        step
    }

    /// The person opened a full view of this contact from a card here: that view shows the
    /// way back until they are back.
    pub fn went_larger(&self, contact: &str) {
        self.lock().larger = Some(contact.to_owned());
    }

    /// Whether the person opened a full view of this contact from a card here, and is not
    /// back yet.
    pub fn is_larger(&self, contact: &str) -> bool {
        self.lock().larger.as_deref() == Some(contact)
    }

    /// The person is back at the conversation.
    pub fn came_back(&self) {
        self.lock().larger = None;
    }

    /// Keeps a turn whose step the page found out by doing what the button stands for:
    /// "Send to …" and "Use this script". After it went, the words it was made from are
    /// used up.
    pub fn did(&self, said: Said, step: Step) {
        let mut kept = self.change();
        if step == Step::Sent(Outcome::Went)
            && let Some(m) = &mut kept.making
        {
            *m = Making { who: m.who.clone(), ..Default::default() };
        }
        if step == Step::Agent(AgentAt::Used(UseOutcome::Used))
            && let Some(m) = &mut kept.agent
        {
            m.words.clear();
            m.change = None;
        }
        kept.keep(Turn { said, step, by: None, at: memory::now() });
    }

    /// The agent in the making.
    pub fn agent(&self) -> Option<AgentMaking> {
        self.lock().agent.clone()
    }

    /// The name of the agent that exists and that the conversation is about.
    pub fn agent_on(&self) -> Option<String> {
        self.lock().agent.as_ref().filter(|m| m.on).map(|m| m.name.clone())
    }

    /// Whether an agent is in the making and the conversation is about something else now.
    pub fn agent_paused(&self) -> bool {
        let kept = self.lock();
        kept.agent.is_some() && !kept.turns.back().is_some_and(|t| agent_making::in_the_making(&t.step))
    }

    /// What the page found out about the agent in the making when it did what a button
    /// stands for: the agent was added, a script was written from the words, why not.
    pub fn with_agent(&self, change: impl FnOnce(&mut AgentMaking)) {
        if let Some(m) = &mut self.change().agent {
            change(m);
        }
    }

    /// The tool in the making.
    pub fn making(&self) -> Option<Making> {
        self.lock().making.clone()
    }

    /// Whether a tool is in the making and the conversation is about something else now.
    pub fn paused(&self) -> bool {
        let kept = self.lock();
        kept.making.is_some() && !kept.turns.back().is_some_and(|t| making::in_the_making(&t.step))
    }

    /// Why a button of the tool in the making did not start what it stands for.
    pub fn tell(&self, why: String) {
        if let Some(m) = &mut self.lock().making {
            m.note = Some(why);
        }
    }

    /// A tool was written from the words of the making: they are in the draft now, and the
    /// field for one more tool starts empty.
    pub fn words_used(&self) {
        if let Some(m) = &mut self.lock().making {
            m.words.clear();
        }
    }

    /// One "Send to …" at a time: a second click waits here for the first.
    pub fn sending(&self) -> &tokio::sync::Mutex<()> {
        &self.sending
    }

    /// The sentence a program may be asked about: the last thing said, if those were words
    /// the rules did not understand and no program was asked about them yet.
    pub fn open_words(&self) -> Option<String> {
        match self.lock().turns.back()? {
            Turn { said: Said::Words(words), step: Step::NotUnderstood(Reason::Unknown), by: None, .. } => {
                Some(words.clone())
            }
            _ => None,
        }
    }

    /// "Understand with …": keeps the turn and returns the sentence the program shall read,
    /// with the number its answer must name. `None`, and no turn, where no sentence is open.
    pub fn ask(&self, program: Program, now: Now) -> Option<(String, u64)> {
        let words = self.open_words()?;
        let mut kept = self.change();
        kept.keep(Turn { said: Said::Understand(program), step: Step::Asked(program), by: None, at: memory::now() });
        let seq = kept.given(now);
        Some((words, seq))
    }

    /// The person turned a program on, chose another or turned it off: what was typed until
    /// now goes to none.
    pub fn lead_anew(&self) {
        let mut kept = self.change();
        // Also the one a program still reads.
        kept.lead_before = kept.lead_seq;
        for turn in &mut kept.turns {
            if let Some(by) = &mut turn.by {
                by.again = false;
            }
        }
    }

    /// The person typed `typed` while `program` leads: the turn is kept before the program
    /// starts, so that its answer finds it. Returns the number the answer must name.
    pub fn lead(&self, typed: String, program: Program, now: Now) -> u64 {
        let mut kept = self.change();
        kept.keep(Turn { said: Said::Words(typed), step: Step::Asked(program), by: None, at: memory::now() });
        kept.given(now)
    }

    /// The program that leads answered or failed, for the sentence numbered `seq`. Returns
    /// false, and changes nothing, when the conversation is not at that sentence any more.
    pub fn led(
        &self,
        seq: u64,
        program: Program,
        verdict: Verdict,
        contacts: &[Known],
        failed: Option<String>,
    ) -> bool {
        let again = seq > self.lock().lead_before;
        let by = |rules, said| By { program, failed, led: true, rules, said, again };
        match verdict {
            Verdict::Step(step) => self.put(seq, program, step, by(false, None)),
            Verdict::Said(step, said) => self.put(seq, program, step, by(false, said)),
            // As if the person had typed it with no program: the rules read it, with what
            // is in the making.
            Verdict::Rules => {
                let mut kept = self.change();
                let Some(now) = kept.waits(seq, program) else { return false };
                kept.lead = None;
                let Some(Turn { said, .. }) = kept.turns.pop_back() else { return false };
                let last = kept.turns.back().map(|t| t.step.clone());
                let (tool, agent) = (kept.making.take(), kept.agent.take());
                let (step, tool, agent) = turn(&said, last.as_ref(), tool, agent, kept.seen.as_ref(), contacts, now);
                kept.making = tool;
                kept.agent = agent;
                kept.turns.push_back(Turn { said, step, by: Some(by(true, None)), at: memory::now() });
                true
            }
        }
    }

    /// The program that was asked about the sentence numbered `seq` answered or failed: the
    /// turn that waits for it gets the step this led to. Returns false, and changes nothing,
    /// when no turn waits for it any more: the person went on, and what was asked before is
    /// no answer to that.
    pub fn asked(&self, seq: u64, program: Program, step: Step, failed: Option<String>) -> bool {
        self.put(seq, program, step, By { program, failed, led: false, rules: false, said: None, again: false })
    }

    fn put(&self, seq: u64, program: Program, step: Step, by: By) -> bool {
        let mut kept = self.change();
        let Some(now) = kept.waits(seq, program) else { return false };
        kept.lead = None;
        // A sentence read as "a new tool" or "an agent" begins one, with the same question
        // before it as where the rules read it.
        let (step, mut tool, mut agent) = begin(step, kept.making.take(), kept.agent.take(), now);
        // The sentence stands in the last turn, or above the button that gave it to a program.
        let typed = kept.turns.iter().rev().take(2).find_map(|t| match &t.said {
            Said::Words(typed) => Some(typed.clone()),
            _ => None,
        });
        if let Some(typed) = typed {
            fill(&typed, &step, tool.as_mut(), agent.as_mut(), now);
        }
        kept.making = tool;
        kept.agent = agent;
        if let Some(turn) = kept.turns.back_mut() {
            turn.step = step;
            turn.by = Some(by);
        }
        true
    }

    /// Whether the turn that waits for a program is a sentence the program reads because it
    /// leads, and not for a button under it.
    pub fn waits_led(&self) -> bool {
        let kept = self.lock();
        kept.lead.is_some()
            && matches!(kept.turns.back(), Some(Turn { said: Said::Words(_), step: Step::Asked(_), .. }))
    }

    /// The program a turn still waits for.
    pub fn waits_for(&self) -> Option<Program> {
        match self.lock().turns.back()?.step {
            Step::Asked(program) => Some(program),
            _ => None,
        }
    }

    pub fn turns(&self) -> Vec<Turn> {
        self.lock().turns.iter().cloned().collect()
    }

    /// What a contact's computer listed last.
    pub fn seen(&self) -> Option<Seen> {
        self.lock().seen.clone()
    }

    /// Keeps a list in place of the one before.
    pub fn see(&self, seen: Seen) {
        self.lock().seen = Some(seen);
    }

    /// Why "Do it" sent nothing: the card says so until the next turn.
    pub fn not_done(&self) -> Option<String> {
        self.lock().not_done.clone()
    }

    pub fn tell_not_done(&self, why: String) {
        self.lock().not_done = Some(why);
    }

    /// What a button of the last turn did: the card says so until the next turn.
    pub fn done(&self) -> Option<String> {
        self.lock().done.clone()
    }

    pub fn tell_done(&self, what: String) {
        self.lock().done = Some(what);
    }

    /// Takes back the sentence the rules did not understand, to have it read anew: the
    /// person turned on a program that leads, from the card under it.
    pub fn take_open_words(&self) -> Option<String> {
        let words = self.open_words()?;
        self.change().turns.pop_back();
        Some(words)
    }

    /// Why "Get" did not start, beside the list Klopf holds.
    pub fn note(&self, why: String) {
        if let Some(seen) = &mut self.lock().seen {
            seen.note = Some(why);
        }
    }

    /// Forgets the conversation and the list. Nothing else changes: no draft, no decision,
    /// no record, and no file that was fetched.
    pub fn clear(&self) {
        self.change().become_(Kept::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(id: &str, name: &str, device: &str) -> Known {
        Known { id: id.into(), name: name.into(), device: device.into() }
    }

    fn people() -> Vec<Known> {
        vec![
            known("a", "Anna", "Office Mac"),
            known("b1", "Ben", "Laptop"),
            known("b2", "Ben", "Bürorechner"),
            known("c", "Carla Maria", "Server"),
            known("k", "Katharina", "PC"),
        ]
    }

    fn ask(words: &str) -> Step {
        route(&Said::words(words).unwrap(), None, None, &people())
    }

    fn after(last: &Step, words: &str) -> Step {
        route(&Said::words(words).unwrap(), Some(last), None, &people())
    }

    #[test]
    fn a_button_names_its_card() {
        for intent in Intent::ALL {
            assert_eq!(Intent::of(intent.key()), Some(intent));
            assert_eq!(route(&Said::Button(intent, None), None, None, &people()), Step::Show(intent, None));
        }
        assert_eq!(Intent::of("send"), None);
        // A contact a button names must exist.
        let said = |id: &str| Said::Button(Intent::Files, Some(id.into()));
        assert_eq!(route(&said("a"), None, None, &people()), Step::Show(Intent::Files, Some("a".into())));
        assert_eq!(route(&said("gone"), None, None, &people()), Step::Show(Intent::Files, None));
    }

    #[test]
    fn a_name_counts_when_it_stands_there_whole() {
        assert_eq!(ask("Was kann ich von Anna herunterladen?"), Step::Show(Intent::Files, Some("a".into())));
        assert_eq!(ask("show me anna's files"), Step::Show(Intent::Files, Some("a".into())));
        assert_eq!(ask("Was darf Anna hier?"), Step::Show(Intent::AccessHere, Some("a".into())));
        assert_eq!(ask("Was darf ich bei Anna?"), Step::Show(Intent::AccessThere, Some("a".into())));
        assert_eq!(ask("Annas Berechtigungen"), Step::Show(Intent::Access, Some("a".into())));
        assert_eq!(ask("Neues Tool für Carla Maria"), Step::Show(Intent::Tool, Some("c".into())));
        assert_eq!(ask("Zeig mir Anna in den Kontakten"), Step::Show(Intent::Contacts, Some("a".into())));
        // No name: the card asks whose.
        assert_eq!(ask("Welche Dateien kann ich herunterladen?"), Step::Show(Intent::Files, None));
        // Part of a word is no name: "Annabell" is not Anna.
        assert_eq!(ask("Dateien von Annabell"), Step::Choose(Intent::Files, Which::Nobody("Annabell".into()), ids()));
    }

    #[test]
    fn the_same_name_twice_is_asked_back() {
        let both = vec!["b1".to_owned(), "b2".to_owned()];
        assert_eq!(
            ask("Was hat Ben für mich freigegeben?"),
            Step::Choose(Intent::Files, Which::SameName("Ben".into()), both.clone())
        );
        // The computer's name tells them apart.
        assert_eq!(ask("Dateien von Ben Laptop"), Step::Show(Intent::Files, Some("b1".into())));
        assert_eq!(ask("Bens Dateien auf dem Bürorechner"), Step::Show(Intent::Files, Some("b2".into())));
        // Two people in one question.
        assert_eq!(
            ask("Dateien von Anna und Carla Maria"),
            Step::Choose(Intent::Files, Which::Several, vec!["a".into(), "c".into()])
        );
    }

    #[test]
    fn a_close_name_is_proposed_and_an_unknown_one_named() {
        assert_eq!(
            ask("Dateien von Katarina"),
            Step::Choose(Intent::Files, Which::Similar("Katarina".into()), vec!["k".into()])
        );
        assert_eq!(ask("Tool für Ana"), Step::Choose(Intent::Tool, Which::Similar("Ana".into()), vec!["a".into()]));
        let all: Vec<String> = people().into_iter().map(|c| c.id).collect();
        assert_eq!(ask("Dateien von Zoe"), Step::Choose(Intent::Files, Which::Nobody("Zoe".into()), all));
        // An agent of one's own is about no contact: a name changes nothing.
        assert_eq!(ask("Erstelle einen Agenten für Zoe"), Step::Show(Intent::Agent, None));
        assert_eq!(ask("Was wartet bei Anna?"), Step::Show(Intent::Pending, None));
        // With no contacts at all the card says what to do first.
        assert_eq!(route(&Said::words("Dateien von Zoe").unwrap(), None, None, &[]), Step::Show(Intent::Files, None));
    }

    #[test]
    fn a_name_answers_what_klopf_asked() {
        let whose = Step::Show(Intent::Files, None);
        assert_eq!(after(&whose, "Anna"), Step::Show(Intent::Files, Some("a".into())));
        assert_eq!(after(&whose, "Bei Anna."), Step::Show(Intent::Files, Some("a".into())));
        assert_eq!(after(&whose, "carla maria"), Step::Show(Intent::Files, Some("c".into())));
        assert_eq!(
            after(&whose, "Ben"),
            Step::Choose(Intent::Files, Which::SameName("Ben".into()), vec!["b1".into(), "b2".into()])
        );
        let which = Step::Choose(Intent::Tool, Which::SameName("Ben".into()), vec!["b1".into(), "b2".into()]);
        assert_eq!(after(&which, "der Laptop von Ben"), Step::Show(Intent::Tool, Some("b1".into())));
        assert_eq!(after(&which, "der Laptop"), Step::Show(Intent::Tool, Some("b1".into())));
        assert_eq!(after(&which, "Bürorechner"), Step::Show(Intent::Tool, Some("b2".into())));
        // The name of a computer that only one of them has.
        assert_eq!(after(&whose, "Server"), Step::Show(Intent::Files, Some("c".into())));
        // Only among those Klopf asked about.
        assert_eq!(after(&which, "Katharina"), Step::Show(Intent::Tool, Some("k".into())));
        // A nod is no answer, and neither is a word Klopf does not know.
        assert_eq!(after(&whose, "ja"), Step::NotUnderstood(Reason::Decides));
        assert_eq!(after(&whose, "ok"), Step::NotUnderstood(Reason::Decides));
        assert_eq!(after(&whose, "hm"), Step::Choose(Intent::Files, Which::Nobody("hm".into()), ids()));
        // Without a question before it, a name is no wish.
        assert_eq!(ask("Anna"), Step::NotUnderstood(Reason::Unknown));
        // After a card that asks nothing, the same.
        assert_eq!(after(&Step::Show(Intent::Agent, None), "Anna"), Step::NotUnderstood(Reason::Unknown));
        // A new wish replaces the question.
        assert_eq!(after(&whose, "Zeig mir meine Kontakte"), Step::Show(Intent::Contacts, None));
    }

    fn ids() -> Vec<String> {
        people().into_iter().map(|c| c.id).collect()
    }

    #[test]
    fn a_way_answers_permissions() {
        let anna = Step::Show(Intent::Access, Some("a".into()));
        assert_eq!(after(&anna, "hier"), Step::Show(Intent::AccessHere, Some("a".into())));
        assert_eq!(after(&anna, "dort"), Step::Show(Intent::AccessThere, Some("a".into())));
        assert_eq!(after(&anna, "bei mir"), Step::Show(Intent::AccessHere, Some("a".into())));
        let whose = Step::Show(Intent::Access, None);
        assert_eq!(after(&whose, "there"), Step::Show(Intent::AccessThere, None));
        assert_eq!(after(&whose, "Anna"), Step::Show(Intent::Access, Some("a".into())));
    }

    #[test]
    fn nothing_typed_leads_past_looking() {
        // Whatever is typed, the step is one of the five kinds, and none of them acts.
        for words in ["yes", "OK", "approve", "send it to Anna", "Schick das Anna", "lösch das", "Nicht an Anna"] {
            assert!(matches!(ask(words), Step::NotUnderstood(_)), "{words}");
        }
        assert_eq!(
            ask("Tool oder Agent für Anna?"),
            Step::Several(vec![Intent::Tool, Intent::Agent], Some("a".into()))
        );
        assert_eq!(ask("Was kannst du?"), Step::Help);
        assert_eq!(ask("Wie wird das Wetter?"), Step::NotUnderstood(Reason::Unknown));
    }

    fn entry(name: &str, kind: EntryKind) -> Entry {
        Entry { name: name.into(), kind, size: Some(1), modified: None, ask: false }
    }

    #[test]
    fn words_choose_a_file_of_the_open_folder_and_never_fetch_it() {
        let place = Place { who: "a".into(), grant: "g".into(), dir: "November".into() };
        let seen = Seen {
            place: place.clone(),
            at: "10:05".into(),
            entries: vec![
                entry("bestellungen.csv", EntryKind::File),
                entry("kunden.csv", EntryKind::File),
                entry("wochenbericht.pdf", EntryKind::File),
                entry("Wochen Plan.txt", EntryKind::File),
                entry("pdf", EntryKind::Dir),
            ],
            more: false,
            problem: None,
            note: None,
        };
        let folder = Step::Folder(place.clone());
        let ask = |words: &str| route(&Said::words(words).unwrap(), Some(&folder), Some(&seen), &people());
        let file = |name: &str| Step::File(place.clone(), name.to_owned());
        // The whole name, the name without its ending, the ending.
        assert_eq!(ask("bestellungen.csv"), file("bestellungen.csv"));
        assert_eq!(ask("Den Wochenbericht bitte"), file("wochenbericht.pdf"));
        assert_eq!(ask("wochen plan.txt"), file("Wochen Plan.txt"));
        assert_eq!(ask("Nur das PDF."), file("wochenbericht.pdf"), "a folder called pdf is no file");
        assert_eq!(ask("Lade die PDF herunter"), file("wochenbericht.pdf"));
        // Two fit: Klopf asks which.
        assert_eq!(
            ask("Nur die CSV."),
            Step::WhichFile(place.clone(), vec!["bestellungen.csv".into(), "kunden.csv".into()])
        );
        // An order stays an order, and a nod a nod: nothing is fetched by words.
        assert_eq!(ask("Hol die CSV und schick sie Ben"), Step::NotUnderstood(Reason::Decides));
        assert_eq!(ask("ja"), Step::NotUnderstood(Reason::Decides));
        assert_eq!(ask("Lösch bestellungen.csv"), Step::NotUnderstood(Reason::Decides));
        // Words that name no file are read as always, and a contact's name is a new question.
        assert_eq!(ask("Wie wird das Wetter?"), Step::NotUnderstood(Reason::Unknown));
        assert_eq!(ask("Zeig mir meine Kontakte"), Step::Show(Intent::Contacts, None));
        assert_eq!(ask("Dateien von Carla Maria"), Step::Show(Intent::Files, Some("c".into())));
        // The answer to "Which file?" is read the same way.
        let which = Step::WhichFile(place.clone(), vec![]);
        assert_eq!(route(&Said::words("kunden").unwrap(), Some(&which), Some(&seen), &people()), file("kunden.csv"));
        // Without the list of this very folder, no file is named.
        let other = Place { dir: String::new(), ..place.clone() };
        assert_eq!(
            route(&Said::words("csv").unwrap(), Some(&Step::Folder(other)), Some(&seen), &people()),
            Step::NotUnderstood(Reason::Unknown)
        );
        let failed = Seen { problem: Some("not reachable".into()), ..seen.clone() };
        assert_eq!(
            route(&Said::words("csv").unwrap(), Some(&folder), Some(&failed), &people()),
            Step::NotUnderstood(Reason::Unknown)
        );

        // The buttons: a folder, a file, "Get". A contact who is none any more shows nothing.
        let press = |said: Said| route(&said, None, None, &people());
        assert_eq!(press(Said::Open(place.clone())), folder);
        assert_eq!(press(Said::Back(place.clone())), folder);
        assert_eq!(press(Said::Get(place.clone(), "kunden.csv".into())), folder);
        assert_eq!(press(Said::Pick(place.clone(), "kunden.csv".into())), file("kunden.csv"));
        let gone = Place { who: "gone".into(), ..place.clone() };
        assert_eq!(press(Said::Open(gone.clone())), Step::Show(Intent::Files, None));
        assert_eq!(press(Said::Get(gone, "kunden.csv".into())), Step::Show(Intent::Files, None));
    }

    #[test]
    fn words_are_trimmed_and_cut() {
        assert_eq!(Said::words("  \n\t "), None);
        assert_eq!(Said::words("  Was darf Anna?  "), Some(Said::Words("Was darf Anna?".into())));
        let long = "ä".repeat(MAX_WORDS + 40);
        let Some(Said::Words(kept)) = Said::words(&long) else { panic!("words") };
        assert_eq!(kept.chars().count(), MAX_WORDS);
    }

    #[test]
    fn the_conversation_keeps_the_newest_turns_and_forgets_on_clear() {
        let talk = Talk::default();
        for n in 0..KEEP + 3 {
            talk.say(Said::Words(format!("question {n}")), &[]);
        }
        let turns = talk.turns();
        assert_eq!(turns.len(), KEEP);
        assert_eq!(turns[0].said, Said::Words("question 3".into()));
        assert_eq!(talk.say(Said::Button(Intent::Files, None), &people()), Step::Show(Intent::Files, None));
        // The turn before is what a name answers.
        assert_eq!(talk.say(Said::Words("Anna".into()), &people()), Step::Show(Intent::Files, Some("a".into())));
        talk.see(Seen {
            place: Place { who: "a".into(), grant: "g".into(), dir: String::new() },
            at: "10:05".into(),
            entries: vec![],
            more: false,
            problem: None,
            note: None,
        });
        talk.clear();
        assert!(talk.turns().is_empty() && talk.seen().is_none());
    }
}
