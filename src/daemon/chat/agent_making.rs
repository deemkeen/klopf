//! The agent of the person's own that is made in "Ask Klopf" (CHAT-SPEC, way E, C6).
//!
//! One thing is in the making at a time: a tool for a contact's computer ([`super::making`])
//! or an agent of the person's own. What Klopf keeps of the agent here is small and in
//! memory: its name, the words that say what it shall do with a message, and words about a
//! change until a button uses them. The agent itself and its script are what the portal has
//! ([`crate::daemon::agents`], [`crate::daemon::scripts`]); this module holds no copy, and
//! nothing here adds an agent, writes a script, puts one in use or shows the agent to
//! anybody. A button of the page does that, each one thing, with the checks of the page.
//!
//! Typed words never add, write, use or show. Inside the making they are read as what Klopf
//! asked for last: the name, what the agent shall do, or what shall be different. Words that
//! could be a question to Klopf lead to a question back.

use super::{
    Intent, Known, Reason, Step, names_one, read_among,
    words::{self, Reading},
};
use crate::{daemon::writers::Program, store::valid_agent_name};

/// The most characters of what the agent shall do: as much as an AI program gets.
pub const MAX_WORDS: usize = crate::write::MAX_WORDS;

/// The agent in the making.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentMaking {
    /// The name the person gave: of an agent that is not added yet, or of one that is.
    /// Whether it is one, the store says.
    pub name: String,
    /// What the agent shall do with a message, in the person's words. They are in no
    /// script: an AI program writes from them on its button, or the person writes it.
    pub words: String,
    /// What shall be different in the script, in the person's words, until a button uses
    /// them.
    pub change: Option<String>,
    /// What a button of the last turn led to, and whether that is good news.
    pub note: Option<(String, bool)>,
    /// The conversation is about the agent that exists with this name: "View" or "Add
    /// agent" was pressed for it. A name that is only typed is a name for a new agent, also
    /// where one of that name exists; the card then says so and offers "View".
    pub on: bool,
}

/// A button of a card about the agent in the making.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAct {
    /// "Keep these words": the fields of the card.
    Describe {
        name: String,
        words: String,
    },
    /// "Add agent", with the fields of the card. The page adds it, hidden.
    Add {
        name: String,
        words: String,
    },
    /// "View", beside an agent that exists: it is the one the conversation is about now.
    View(String),
    /// "Another agent": the card that asks for a name, with empty fields.
    New,
    /// "Yes, the agent shall do this", where Klopf asked whether the words say that.
    Take,
    /// "Write it with …": the page starts that program for the script of `agent`, the agent
    /// the card was about.
    Write {
        program: Program,
        words: String,
        agent: String,
    },
    /// "Let … change it": the page starts that program for the draft or the script in use
    /// (`of`) of `agent`.
    Revise {
        program: Program,
        of: String,
        agent: String,
    },
    /// "Write a new script from these words": the words about a change become what the
    /// agent shall do.
    Anew,
    /// "Stop": the page ends the program that writes for this agent.
    Stop,
    /// "Read the script before it is used".
    Review,
    /// "Use this script", with the agent the card was about, the fingerprint of the script
    /// the person read and the contacts ticked under "Who may start it". The page puts it
    /// in use.
    Use {
        agent: String,
        sha256: String,
        contacts: Vec<String>,
    },
    /// "Show it to …" and "Hide it from …": the agent the card was about and a contact's
    /// device ID. The page changes who sees the agent.
    Show {
        agent: String,
        contact: String,
    },
    Hide {
        agent: String,
        contact: String,
    },
    /// "Go on with the agent".
    Resume,
    /// "Start an agent", where one was asked for while a tool is in the making.
    Other,
    /// "Leave it for now": the agent is in the making no more. It stays as it is.
    Leave,
}

/// What came of "Use this script".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UseOutcome {
    /// The agent answers with it from now on.
    Used,
    /// The draft is not the script the person read: nothing changed, and Klopf shows it
    /// again.
    Changed,
    /// No draft waits: it is in use already, or thrown away.
    Nothing,
    /// It is not in use, and why.
    Failed(String),
}

/// Where the conversation about the agent stands, beside its card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAt {
    /// While Klopf waits for what the agent shall do: words that read as something else
    /// too. The words, and the wishes the rules read in them.
    Unsure(String, Vec<Intent>),
    /// Words about a change to the script. They changed nothing.
    Change,
    /// The whole script, with who may start it, before it is used.
    Review,
    /// "Use this script" was pressed, and what came of it.
    Used(UseOutcome),
    /// "Cancel", typed while an agent is in the making: Klopf asks what to leave.
    Leave,
    /// The person left the agent they were making. It stays as it is.
    Left,
}

/// What the store says about the agent in the making, at the moment of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AgentNow {
    /// An agent of that name exists.
    pub exists: bool,
    /// It has a script: a draft, or one in use.
    pub scripted: bool,
}

/// Words that would leave or stop something.
const LEAVES: &[&str] = &["cancel", "abbrechen", "brich", "stop", "stopp", "stoppe", "stoppen"];
/// Words that would put the script in use.
const USES: &[&str] = &[
    "use",
    "verwende",
    "verwenden",
    "benutze",
    "benutzen",
    "nutze",
    "nutzen",
    "nimm",
    "aktiviere",
    "aktivieren",
    "activate",
    "enable",
    "start",
    "starte",
    "starten",
    "run",
];
/// Words about who sees the agent.
const SEES: &[&str] = &[
    "sichtbar",
    "visible",
    "veröffentliche",
    "veröffentlichen",
    "publish",
    "freigeben",
    "verbergen",
    "verstecken",
    "verborgen",
    "hide",
    "hidden",
];
/// Words that lead back: "zurück zum Agenten", "back to the agent".
const BACK: &[&str] = &["zurück", "zurueck", "weiter", "wieder", "back", "continue", "on"];

/// Whether a step belongs to the agent in the making: words typed after it are read in it.
pub(super) fn in_the_making(step: &Step) -> bool {
    match step {
        Step::Show(Intent::Agent, _) => true,
        Step::Agent(at) => *at != AgentAt::Left,
        _ => false,
    }
}

/// The words as Klopf keeps them: trimmed and cut.
fn clean(words: &str) -> String {
    let cut: String = words.trim().chars().take(MAX_WORDS).collect();
    cut.trim_end().to_owned()
}

/// A name as Klopf keeps it: without space around it, in lower case, and not longer than a
/// field takes. Whether it can be a name the page says.
fn clean_name(name: &str) -> String {
    name.trim().to_lowercase().chars().filter(|c| !c.is_control()).take(64).collect()
}

/// One word that can be the name of an agent.
fn name_in(typed: &str) -> Option<String> {
    let word = typed.trim().trim_end_matches(['.', '!']);
    let name = word.to_lowercase();
    (!word.contains(char::is_whitespace) && valid_agent_name(&name)).then_some(name)
}

fn show(m: AgentMaking) -> (Step, Option<AgentMaking>) {
    (Step::Show(Intent::Agent, None), Some(m))
}

/// Whether the words ask for the agent and say "back" or "on", and nothing else the rules
/// know.
pub(super) fn leads_back(typed: &str) -> bool {
    let read = words::read(typed);
    matches!(&read.reading, Reading::Topics(topics) if topics[..] == [Intent::Agent])
        && read.tokens.iter().any(|t| BACK.contains(&t.as_str()))
}

/// The step a button of the agent's cards leads to, and the agent in the making after it.
pub(super) fn act_step(
    act: &AgentAct,
    last: Option<&Step>,
    making: Option<AgentMaking>,
) -> (Step, Option<AgentMaking>) {
    let mut m = making.unwrap_or_default();
    m.note = None;
    match act {
        AgentAct::Leave => (Step::Agent(AgentAt::Left), None),
        AgentAct::New | AgentAct::Other => show(AgentMaking::default()),
        AgentAct::View(name) => {
            // What was typed about an agent that is not added stays in the field.
            let name = clean_name(name);
            if m.name != name {
                m.change = None;
            }
            m.name = name;
            m.on = true;
            show(m)
        }
        AgentAct::Describe { name, words } | AgentAct::Add { name, words } => {
            let name = clean_name(name);
            if m.name != name {
                m.on = false;
            }
            m.name = name;
            m.words = clean(words);
            m.change = None;
            show(m)
        }
        AgentAct::Take => {
            if let Some(Step::Agent(AgentAt::Unsure(words, _))) = last {
                m.words = clean(words);
                m.change = None;
            }
            show(m)
        }
        AgentAct::Write { words, .. } => {
            if !words.trim().is_empty() {
                m.words = clean(words);
            }
            m.change = None;
            show(m)
        }
        AgentAct::Anew => {
            if let Some(change) = m.change.take() {
                m.words = change;
            }
            show(m)
        }
        AgentAct::Revise { .. } | AgentAct::Stop | AgentAct::Resume | AgentAct::Show { .. } | AgentAct::Hide { .. } => {
            show(m)
        }
        AgentAct::Review | AgentAct::Use { .. } if m.on => (Step::Agent(AgentAt::Review), Some(m)),
        AgentAct::Review | AgentAct::Use { .. } => show(m),
    }
}

/// Words typed while the agent is what the conversation is about. `None`: they are not
/// about it, and the rules read them as anywhere.
pub(super) fn typed_in(
    typed: &str,
    last: Option<&Step>,
    m: &mut AgentMaking,
    contacts: &[Known],
    now: AgentNow,
) -> Option<Step> {
    let read = read_among(typed, contacts);
    let has = |list: &[&str]| read.tokens.iter().any(|t| list.contains(&t.as_str()));
    let named = names_one(&read, contacts);
    // "Which agents does Ben have?" is a question, not what this one shall do.
    if matches!(&read.reading, Reading::Topics(t) if t.iter().any(|i| matches!(i, Intent::TheirAgents | Intent::MyAgents)))
    {
        return None;
    }
    let short = words::tokens(typed).len() <= 3;
    // Klopf asked what the agent shall do, and nothing says it yet.
    let awaits = m.words.is_empty()
        && !now.scripted
        && matches!(last, Some(Step::Show(Intent::Agent, _) | Step::Agent(AgentAt::Unsure(..))));
    let card = Some(Step::Show(Intent::Agent, None));
    let unsure = |topics: &[Intent]| Some(Step::Agent(AgentAt::Unsure(clean(typed), topics.to_vec())));
    // "Use it" and "make it visible to Anna" decide nothing: the script before it is used,
    // and the card with who sees the agent.
    // "It should only use my notes" says what it does; "use it" wants it in use.
    let use_it = has(USES)
        && (words::tokens(typed).len() <= 5 || read.tokens.first().is_some_and(|t| USES.contains(&t.as_str())));
    if short || !awaits {
        if use_it && !has(LEAVES) {
            return if now.exists && now.scripted { Some(Step::Agent(AgentAt::Review)) } else { card };
        }
        if has(SEES) && now.exists {
            return card;
        }
    }
    // What it shall do is said, and Klopf showed the card with it: a sentence that asks
    // nothing and names nobody says more about it, also where it speaks of files or of
    // starting something.
    // "It should be friendly", "let it read only the notes": that is what it shall do.
    let says_it = read.tokens.first().is_some_and(|t| matches!(t.as_str(), "it" | "er" | "es"))
        || (read.tokens.first().is_some_and(|t| matches!(t.as_str(), "let" | "lass"))
            && read.tokens.get(1).is_some_and(|t| matches!(t.as_str(), "it" | "ihn" | "es")));
    let more = (!m.words.is_empty() || now.scripted || (awaits && says_it))
        && !named
        && (!read.asks || (awaits && says_it))
        && read.tokens.len() >= 4
        && !matches!(&read.reading, Reading::Topics(t) if t.iter().any(|i| matches!(i, Intent::Tool | Intent::Agent)))
        && !matches!(read.reading, Reading::Blocked(Reason::Quoted) | Reading::Help)
        && !has(LEAVES)
        && !use_it;
    let reading = if more { &Reading::Nothing } else { &read.reading };
    match reading {
        Reading::Help => None,
        // "The agent shall answer questions about our documents" may be what it shall do.
        // With a contact's name it is a question, or a tool: the rules ask.
        Reading::Topics(topics) if topics[..] == [Intent::Agent] => {
            if awaits && !named && read.tokens.len() >= 5 {
                unsure(&topics[..])
            } else {
                None
            }
        }
        Reading::Topics(topics)
            if awaits
                && !(read.asks && words::says_mine(&read.tokens))
                && !(read.wants && topics[..] == [Intent::Use])
                && !named
                && topics.iter().all(|t| {
                    matches!(
                        t,
                        Intent::Files
                            | Intent::Access
                            | Intent::AccessHere
                            | Intent::AccessThere
                            | Intent::Agent
                            | Intent::Use
                            | Intent::Apps
                    )
                }) =>
        {
            unsure(&topics[..])
        }
        Reading::Topics(_) => None,
        Reading::Blocked(reason) => {
            if *reason == Reason::Decides && (short || !awaits) && has(LEAVES) {
                return Some(Step::Agent(AgentAt::Leave));
            }
            // "Delete mails older than a year" may be what the agent shall do. A nod is not.
            if awaits && !short { unsure(&[]) } else { None }
        }
        Reading::Nothing => {
            // One word that can be a name is the name, as long as no agent is added.
            if !now.exists
                && let Some(name) = name_in(typed)
            {
                m.name = name;
                m.on = false;
                return card;
            }
            // A script is there: the words say what shall be different.
            if now.exists && now.scripted {
                m.change = Some(clean(typed));
                return Some(Step::Agent(AgentAt::Change));
            }
            // What the agent shall do, or more of it.
            let more = clean(typed);
            m.words = if m.words.is_empty() { more } else { clean(&format!("{}\n{more}", m.words)) };
            card
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<Known> {
        vec![Known { id: "a".into(), name: "Anna".into(), device: "Office Mac".into() }]
    }

    /// A conversation about an agent: each line is typed, or a button.
    struct Talked {
        last: Option<Step>,
        m: Option<AgentMaking>,
        now: AgentNow,
    }

    impl Talked {
        fn new() -> Talked {
            let (step, m) = act_step(&AgentAct::New, None, None);
            Talked { last: Some(step), m, now: AgentNow::default() }
        }

        /// What typed words lead to; `None` where they are not about the agent.
        fn type_(&mut self, typed: &str) -> Option<Step> {
            let mut m = self.m.clone().unwrap();
            let step = typed_in(typed, self.last.as_ref(), &mut m, &people(), self.now);
            if let Some(step) = &step {
                self.m = Some(m);
                self.last = Some(step.clone());
            }
            step
        }

        fn press(&mut self, act: AgentAct) -> Step {
            let (step, m) = act_step(&act, self.last.as_ref(), self.m.take());
            self.m = m;
            self.last = Some(step.clone());
            step
        }

        fn m(&self) -> AgentMaking {
            self.m.clone().unwrap()
        }
    }

    const CARD: Step = Step::Show(Intent::Agent, None);

    #[test]
    fn a_name_and_what_it_shall_do_are_kept_and_add_nothing() {
        let mut t = Talked::new();
        assert_eq!(t.type_("Er soll Fragen zu unserer Projektdokumentation beantworten."), Some(CARD));
        assert_eq!(t.m().words, "Er soll Fragen zu unserer Projektdokumentation beantworten.");
        assert_eq!(t.m().name, "");
        // One word that can be a name is the name; a second one takes its place.
        assert_eq!(t.type_("Doku"), Some(CARD));
        assert_eq!(t.type_("doku-bot."), Some(CARD));
        assert_eq!(t.m().name, "doku-bot");
        // More words are more of what it shall do.
        t.type_("Antworte kurz und auf Deutsch.");
        assert!(t.m().words.ends_with("\nAntworte kurz und auf Deutsch."), "{:?}", t.m());
        // The button carries the fields; the page adds, not this.
        t.press(AgentAct::Add { name: " Doku-Bot ".into(), words: "Antworte kurz.".into() });
        assert_eq!((t.m().name.as_str(), t.m().words.as_str(), t.m().on), ("doku-bot", "Antworte kurz.", false));
    }

    #[test]
    fn once_the_agent_is_added_a_word_is_no_name_and_words_are_no_change_without_a_script() {
        let mut t = Talked::new();
        t.press(AgentAct::View("books".into()));
        t.now = AgentNow { exists: true, scripted: false };
        assert_eq!(t.type_("Zusammenfassen"), Some(CARD));
        assert_eq!((t.m().name.as_str(), t.m().words.as_str()), ("books", "Zusammenfassen"));
        // With a script, words say what shall be different, and change nothing.
        t.now.scripted = true;
        assert_eq!(t.type_("Antworte auf Englisch."), Some(Step::Agent(AgentAt::Change)));
        assert_eq!(t.m().change.as_deref(), Some("Antworte auf Englisch."));
        assert_eq!(t.m().words, "Zusammenfassen");
        t.press(AgentAct::Anew);
        assert_eq!((t.m().words.as_str(), t.m().change), ("Antworte auf Englisch.", None));
    }

    #[test]
    fn use_it_and_make_it_visible_decide_nothing() {
        let mut t = Talked::new();
        t.press(AgentAct::View("books".into()));
        t.now = AgentNow { exists: true, scripted: true };
        for words in ["Verwende es", "use it", "Starte das Skript", "aktiviere ihn"] {
            assert_eq!(t.type_(words), Some(Step::Agent(AgentAt::Review)), "{words}");
        }
        for words in ["Mach ihn für Anna sichtbar", "publish it", "Zeig ihn Anna, sichtbar für alle"] {
            assert_eq!(t.type_(words), Some(CARD), "{words}");
        }
        assert_eq!(t.m().change, None, "none of them is a change");
        // Without a script there is nothing to read before it is used.
        t.now.scripted = false;
        assert_eq!(t.type_("use it"), Some(CARD));
        // The button leads to the script as it is; the page puts it in use, not this.
        let used = t.press(AgentAct::Use { agent: "books".into(), sha256: "x".into(), contacts: vec!["a".into()] });
        assert_eq!(used, Step::Agent(AgentAt::Review));
    }

    #[test]
    fn words_that_could_be_a_question_lead_to_a_question_back() {
        let mut t = Talked::new();
        let asks = |words: &str, topics: &[Intent]| Some(Step::Agent(AgentAt::Unsure(words.into(), topics.to_vec())));
        let words = "Der Agent soll Fragen zu unseren Dateien beantworten";
        assert!(matches!(t.type_(words), Some(Step::Agent(AgentAt::Unsure(w, _))) if w == words), "{:?}", t.last);
        assert_eq!(t.m().words, "", "nothing is taken before the person says so");
        t.press(AgentAct::Take);
        assert_eq!(t.m().words, words);
        // An order may be what it shall do too; a nod is not.
        let mut t = Talked::new();
        let words = "Lösche Mails, die älter als ein Jahr sind";
        assert_eq!(t.type_(words), asks(words, &[]));
        assert_eq!(t.type_("ja"), None);
        // A few words that name the agent lead to its card, not to a question.
        assert_eq!(t.type_("zurück zum Agenten"), None);
        assert!(leads_back("zurück zum Agenten") && !leads_back("Was macht mein Agent?"));
    }

    #[test]
    fn cancel_asks_what_to_leave_and_leaving_keeps_nothing_of_the_words() {
        let mut t = Talked::new();
        t.type_("Antworte auf Fragen zur Doku.");
        assert_eq!(t.type_("Abbrechen"), Some(Step::Agent(AgentAt::Leave)));
        assert!(t.m.is_some(), "asking leaves nothing");
        assert_eq!(t.press(AgentAct::Resume), CARD);
        assert_eq!(t.press(AgentAct::Leave), Step::Agent(AgentAt::Left));
        assert_eq!(t.m, None);
        assert!(!in_the_making(&Step::Agent(AgentAt::Left)) && in_the_making(&CARD));
    }
}
