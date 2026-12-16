//! What is left of "Ask Klopf" after a restart (CHAT-SPEC, C8).
//!
//! For each turn the database keeps which card Klopf showed, the contact, folder or file it
//! was about, and when; and of a tool or an agent in the making, whose and which. It keeps
//! nothing the person typed: no sentence, no words for a tool or a script, no value filled
//! in. Nor does it keep anything a card said, what a program answered, or the list of a
//! folder. A card shown again is made from the state of then, with the checks of then, and
//! no program is started anew.
//!
//! A turn that only asked back, or where nothing was understood, leaves nothing. What is
//! older than [`DAYS`] goes, and so does what is about someone who is a contact no more.
//!
//! It lives in two kinds of settings, one JSON text each: an older Klopf does not know them
//! and leaves them alone.

use std::{
    collections::VecDeque,
    sync::{Mutex, Weak},
};

use anyhow::Result;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use super::{
    Act, AgentAt, AgentMaking, Goto, Intent, KEEP, Kept, Making, Outcome, Place, Said, Step, Talk, To, Turn, UseOutcome,
};
use crate::{
    daemon::Shared,
    store::{ContactState, valid_agent_name},
};

/// How many days a turn is kept.
pub const DAYS: i64 = 7;

/// "Ask Klopf".
const KEY: &str = "chat.turns";
/// Beside a contact's conversation; the device ID follows.
const BESIDE: &str = "chat.turns/";
/// The form below. A text with another number is not read.
const VERSION: u32 = 1;

pub(super) fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Whether a turn of this time is still kept. A time nobody can read is none.
fn fresh(at: &str) -> bool {
    DateTime::parse_from_rfc3339(at).is_ok_and(|t| Utc::now() - t.with_timezone(&Utc) < Duration::days(DAYS))
}

#[derive(Serialize, Deserialize)]
struct Saved {
    v: u32,
    turns: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool: Option<ToolLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<AgentLine>,
}

/// One turn: the card's key, when, and what it was about.
#[derive(Serialize, Deserialize, Default)]
struct Line {
    at: String,
    card: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    who: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    share: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct ToolLine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    who: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct AgentLine {
    name: String,
    on: bool,
}

/// The card of a step, as it is kept. A question back becomes the card it was about, and
/// what holds words or only says that nothing happened becomes nothing.
fn line(turn: &Turn) -> Option<Line> {
    let card = |key: &str, who: Option<&String>| {
        Some(Line { at: turn.at.clone(), card: key.to_owned(), who: who.cloned(), ..Default::default() })
    };
    let in_folder = |key: &str, place: &Place, file: Option<&String>| {
        Some(Line {
            at: turn.at.clone(),
            card: key.to_owned(),
            who: Some(place.who.clone()),
            share: Some(place.grant.clone()),
            dir: Some(place.dir.clone()),
            file: file.cloned(),
        })
    };
    match &turn.step {
        Step::Show(intent, who) => card(intent.key(), who.as_ref()),
        Step::Choose(intent, ..) => card(intent.key(), None),
        Step::Guide(page, who) => card(page.key(), who.as_ref()),
        Step::Folder(place) | Step::WhichFile(place, _) => in_folder("folder", place, None),
        Step::File(place, file) => in_folder("file", place, Some(file)),
        Step::Help => card("help", None),
        Step::Change | Step::Sent(Outcome::Changed | Outcome::Nothing | Outcome::Failed(_)) => {
            card(Intent::Tool.key(), None)
        }
        Step::Review => card("tool-review", None),
        Step::Sent(Outcome::Went) => card("tool-sent", None),
        Step::Left => card("tool-left", None),
        Step::Agent(at) => match at {
            AgentAt::Review => card("agent-review", None),
            AgentAt::Used(UseOutcome::Used) => card("agent-used", None),
            AgentAt::Left => card("agent-left", None),
            AgentAt::Change | AgentAt::Used(_) => card(Intent::Agent.key(), None),
            AgentAt::Unsure(..) | AgentAt::Leave => None,
        },
        Step::Several(..)
        | Step::NotUnderstood(_)
        | Step::Asked(_)
        | Step::Unsure(..)
        | Step::Second(_)
        | Step::Leave
        | Step::Switch(_)
        | Step::Elsewhere(_) => None,
    }
}

/// The step a kept line stands for. `None`: a card this Klopf does not know.
fn step(line: Line) -> Option<Step> {
    if let Some(intent) = Intent::of(&line.card) {
        return Some(Step::Show(intent, line.who));
    }
    if let Some(page) = Goto::of(&line.card) {
        return Some(Step::Guide(page, line.who));
    }
    let place = |who: Option<String>, grant: Option<String>, dir: Option<String>| {
        Some(Place { who: who?, grant: grant?, dir: dir.unwrap_or_default() })
    };
    Some(match line.card.as_str() {
        "folder" => Step::Folder(place(line.who, line.share, line.dir)?),
        "file" => Step::File(place(line.who, line.share, line.dir)?, line.file?),
        "help" => Step::Help,
        "tool-review" => Step::Review,
        "tool-sent" => Step::Sent(Outcome::Went),
        "tool-left" => Step::Left,
        "agent-review" => Step::Agent(AgentAt::Review),
        "agent-used" => Step::Agent(AgentAt::Used(UseOutcome::Used)),
        "agent-left" => Step::Agent(AgentAt::Left),
        _ => return None,
    })
}

/// The conversation as the database keeps it; `None` where there is nothing to keep.
fn write(kept: &Kept) -> Option<String> {
    let turns: Vec<Line> = kept.turns.iter().filter(|t| fresh(&t.at)).filter_map(line).collect();
    let tool = kept.making.as_ref().map(|m| ToolLine { who: m.who.clone() });
    let agent =
        kept.agent.as_ref().filter(|m| valid_agent_name(&m.name)).map(|m| AgentLine { name: m.name.clone(), on: m.on });
    if turns.is_empty() {
        return None;
    }
    serde_json::to_string(&Saved { v: VERSION, turns, tool, agent }).ok()
}

/// The conversation a kept text stands for, without what is about someone who is no contact.
/// A text this Klopf cannot read is no conversation.
fn read(text: &str, is_contact: &dyn Fn(&str) -> bool) -> Kept {
    let Some(saved) = serde_json::from_str::<Saved>(text).ok().filter(|s| s.v == VERSION) else {
        return Kept::default();
    };
    let mut turns: VecDeque<Turn> = saved
        .turns
        .into_iter()
        .filter_map(|l| Some(Turn { at: l.at.clone(), step: step(l)?, said: Said::Kept, by: None }))
        .collect();
    while turns.len() > KEEP {
        turns.pop_front();
    }
    // One thing is in the making at a time.
    let making = saved.tool.map(|t| Making { who: t.who, ..Default::default() });
    let agent = saved.agent.filter(|a| making.is_none() && valid_agent_name(&a.name)).map(|a| AgentMaking {
        name: a.name,
        on: a.on,
        ..Default::default()
    });
    if turns.is_empty() {
        return Kept::default();
    }
    let mut kept = Kept { turns, making, agent, ..Default::default() };
    tidy(&mut kept, is_contact);
    kept
}

/// Takes out what is older than [`DAYS`] or about someone who is a contact no more: their
/// cards, the list of their folder, and that their tool is in the making. Contacts are told
/// apart by their device ID, never by a name. The one measure for the start and for the
/// regular clean-up, so that a restart changes nothing. No draft is touched.
fn tidy(kept: &mut Kept, is_contact: &dyn Fn(&str) -> bool) {
    let known = |who: &Option<String>| who.as_deref().is_none_or(is_contact);
    let maker = kept.making.as_ref().and_then(|m| m.who.clone());
    // Whose tool the cards without a name are about: that of the last card that says it.
    let mut tool_of = kept
        .turns
        .iter()
        .find_map(|t| match &t.step {
            Step::Show(Intent::Tool, who) => Some(who.clone()),
            _ => None,
        })
        .is_none()
        .then(|| maker.clone())
        .flatten();
    let before = kept.turns.len();
    kept.turns.retain_mut(|t| {
        let stays = match &mut t.step {
            Step::Show(Intent::Tool, who) => {
                if who.is_some() {
                    tool_of.clone_from(who);
                }
                known(who)
            }
            Step::Show(_, who) | Step::Guide(_, who) | Step::Several(_, who) | Step::Unsure(_, _, who) => known(who),
            Step::Folder(place) | Step::WhichFile(place, _) | Step::File(place, _) => is_contact(&place.who),
            Step::Switch(To::Tool(who)) => known(who),
            Step::Second(who) => is_contact(who) && known(&maker),
            Step::Elsewhere(ids) => ids.iter().all(|id| is_contact(id)),
            // "Which Ben?" names one who is gone: the question is asked anew.
            Step::Choose(intent, _, ids) if !ids.iter().all(|id| is_contact(id)) => {
                (t.step, t.said) = (Step::Show(*intent, None), Said::Kept);
                true
            }
            Step::Change | Step::Review | Step::Sent(_) | Step::Left | Step::Leave => known(&tool_of),
            _ => true,
        };
        if t.said.of().is_some_and(|who| !is_contact(who)) {
            t.said = Said::Kept;
        }
        stays && fresh(&t.at)
    });
    if kept.seen.as_ref().is_some_and(|s| !is_contact(&s.place.who)) {
        kept.seen = None;
    }
    if !known(&maker) {
        kept.making = None;
    }
    if !known(&kept.larger) {
        kept.larger = None;
    }
    // With the last card goes what was in the making: nothing here leads to it any more.
    if before > 0 && kept.turns.is_empty() {
        kept.become_(Kept::default());
    }
}

/// Where a conversation is kept.
pub(super) struct Home {
    shared: Weak<Shared>,
    key: String,
    /// What the database holds, so that only a change is written.
    held: Mutex<Option<String>>,
}

impl Home {
    /// Writes the conversation down, where that changes anything. A database that takes
    /// nothing costs the conversation after a restart, and nothing else.
    pub(super) fn keep(&self, kept: &Kept) {
        let Some(shared) = self.shared.upgrade() else { return };
        let text = write(kept);
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if *held == text {
            return;
        }
        let done = match &text {
            Some(text) => shared.store.set_setting(&self.key, text),
            None => shared.store.delete_setting(&self.key),
        };
        match done {
            Ok(()) => *held = text,
            Err(e) => tracing::warn!("keeping the conversation with Klopf: {e:#}"),
        }
    }
}

/// Gives a conversation its place in the database, and what is there.
fn settle(shared: &Shared, talk: &Talk, key: String, is_contact: &dyn Fn(&str) -> bool) -> Result<()> {
    let held = shared.store.setting(&key)?;
    let kept = held.as_deref().map(|text| read(text, is_contact)).unwrap_or_default();
    if talk.home.set(Home { shared: shared.me.clone(), key, held: Mutex::new(held) }).is_ok() {
        talk.change().become_(kept);
    }
    Ok(())
}

/// Gives the questions beside a contact's conversation their place, as they begin.
pub(super) fn settle_beside(shared: &Shared, talk: &Talk, contact: &str) {
    if let Err(e) = settle(shared, talk, format!("{BESIDE}{contact}"), &|id| id == contact) {
        tracing::warn!("reading the questions beside a conversation: {e:#}");
    }
}

/// At the start of the daemon: the conversations as they were, as far as they are kept.
pub fn startup(shared: &Shared) -> Result<()> {
    let contacts = contacts(shared)?;
    let is_contact = |id: &str| contacts.iter().any(|c| c == id);
    settle(shared, &shared.chat, KEY.to_owned(), &is_contact)?;
    shared.asides.settle(shared.me.clone());
    for key in shared.store.setting_keys(BESIDE)? {
        match key.strip_prefix(BESIDE) {
            Some(id) if is_contact(id) => drop(shared.asides.of(id)),
            _ => shared.store.delete_setting(&key)?,
        }
    }
    Ok(())
}

/// The regular clean-up: forgets what is older than [`DAYS`], and what is about who is a
/// contact no more, in every conversation ([`tidy`]). It starts nothing.
pub fn prune(shared: &Shared) -> Result<()> {
    let contacts = contacts(shared)?;
    let is_contact = |id: &str| contacts.iter().any(|c| c == id);
    shared.chat.tidy(&is_contact);
    for (id, talk) in shared.asides.all() {
        if is_contact(&id) {
            talk.tidy(&is_contact);
        } else {
            shared.asides.forget(&id);
        }
    }
    Ok(())
}

fn contacts(shared: &Shared) -> Result<Vec<String>> {
    Ok(shared
        .store
        .contacts()?
        .into_iter()
        .filter(|c| c.state == ContactState::Accepted)
        .map(|c| c.device_id)
        .collect())
}

impl Talk {
    fn tidy(&self, is_contact: &dyn Fn(&str) -> bool) {
        tidy(&mut self.change(), is_contact);
    }
}

impl Said {
    /// The contact a button is about, by their device ID.
    fn of(&self) -> Option<&str> {
        match self {
            Said::Button(_, who) | Said::Make(Act::Describe { who, .. }) => who.as_deref(),
            Said::Make(Act::Other(who)) => Some(who),
            Said::Open(place) | Said::Pick(place, _) | Said::Back(place) | Said::Get(place, _) => Some(&place.who),
            Said::Run { who, .. } | Said::AppFor { who, .. } => Some(who),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::{
        chat::{Reason, Which},
        writers::Program,
    };

    fn turn(said: Said, step: Step) -> Turn {
        Turn { said, step, by: None, at: now() }
    }

    fn kept(turns: Vec<Turn>) -> Kept {
        Kept { turns: turns.into(), ..Default::default() }
    }

    fn steps(k: &Kept) -> Vec<Step> {
        k.turns.iter().map(|t| t.step.clone()).collect()
    }

    const SECRET: &str = "geheim4711";

    #[test]
    fn every_card_comes_back_and_no_word_does() {
        let place = Place { who: "b".into(), grant: "g1".into(), dir: "berichte/2026".into() };
        let words = || Said::Words(format!("zeig mir {SECRET}"));
        let mut cards: Vec<Step> = Intent::ALL.into_iter().map(|i| Step::Show(i, Some("b".into()))).collect();
        cards.extend(Goto::ALL.into_iter().map(|g| Step::Guide(g, None)));
        cards.truncate(KEEP - 9);
        cards.extend([
            Step::Folder(place.clone()),
            Step::File(place.clone(), "a.csv".into()),
            Step::Help,
            Step::Review,
            Step::Sent(Outcome::Went),
            Step::Left,
            Step::Agent(AgentAt::Review),
            Step::Agent(AgentAt::Used(UseOutcome::Used)),
            Step::Agent(AgentAt::Left),
        ]);
        let before = kept(cards.iter().map(|s| turn(words(), s.clone())).collect());
        let text = write(&before).unwrap();
        assert!(!text.contains(SECRET), "{text}");
        let after = read(&text, &|id| id == "b");
        assert_eq!(steps(&after), cards);
        assert!(after.turns.iter().all(|t| t.said == Said::Kept && t.by.is_none()));
    }

    #[test]
    fn questions_back_and_words_leave_at_most_their_card() {
        let secret = || SECRET.to_owned();
        let of = |step: Step| {
            let text = write(&kept(vec![turn(Said::Words(secret()), step)]));
            assert!(!text.clone().unwrap_or_default().contains(SECRET), "{text:?}");
            text.map(|t| steps(&read(&t, &|_| true))).unwrap_or_default()
        };
        assert_eq!(
            of(Step::Choose(Intent::Files, Which::Nobody(secret()), vec!["b".into()])),
            [Step::Show(Intent::Files, None)]
        );
        assert_eq!(of(Step::Sent(Outcome::Failed(secret()))), [Step::Show(Intent::Tool, None)]);
        for step in [
            Step::Several(vec![Intent::Files, Intent::Tool], None),
            Step::NotUnderstood(Reason::Unknown),
            // A program that still read when Klopf stopped is not asked again.
            Step::Asked(Program::Claude),
            Step::Unsure(secret(), vec![Intent::Files], None),
            Step::Agent(AgentAt::Unsure(secret(), vec![])),
            Step::Elsewhere(vec!["b".into()]),
        ] {
            assert_eq!(of(step.clone()), [], "{step:?}");
        }
    }

    #[test]
    fn of_what_is_in_the_making_the_words_are_gone() {
        let mut k = kept(vec![turn(Said::Make(Act::Resume), Step::Show(Intent::Tool, Some("b".into())))]);
        k.making = Some(Making {
            words: SECRET.into(),
            who: Some("b".into()),
            change: Some(SECRET.into()),
            note: Some(SECRET.into()),
        });
        let text = write(&k).unwrap();
        assert!(!text.contains(SECRET), "{text}");
        let back = read(&text, &|_| true);
        assert_eq!(back.making, Some(Making { who: Some("b".into()), ..Default::default() }));
        // Whose tool it was is no contact any more: neither the card nor the making.
        let gone = read(&text, &|_| false);
        assert!(gone.making.is_none() && gone.turns.is_empty());

        let mut k = kept(vec![turn(Said::Kept, Step::Show(Intent::Agent, None))]);
        k.agent = Some(AgentMaking { name: "uhr".into(), words: SECRET.into(), on: true, ..Default::default() });
        let text = write(&k).unwrap();
        assert!(!text.contains(SECRET), "{text}");
        let agent = read(&text, &|_| true).agent.unwrap();
        assert!(agent.name == "uhr" && agent.on && agent.words.is_empty());
    }

    /// Two devices may carry one name: only the device ID says who is gone.
    #[test]
    fn who_is_a_contact_no_more_leaves_nothing_and_the_others_stay() {
        let some = |id: &str| Some(id.to_owned());
        let place = |id: &str| Place { who: id.into(), grant: "g".into(), dir: String::new() };
        let show = |i: Intent, id: &str| Step::Show(i, some(id));
        let mut k = kept(vec![
            turn(Said::Kept, Step::Show(Intent::Contacts, None)),
            turn(Said::Button(Intent::Files, some("b1")), show(Intent::Files, "b1")),
            turn(Said::Open(place("b1")), Step::Folder(place("b1"))),
            turn(Said::Kept, show(Intent::Files, "b2")),
            turn(Said::Kept, show(Intent::Tool, "a")),
            turn(Said::Kept, Step::Sent(Outcome::Went)),
            turn(
                Said::Kept,
                Step::Choose(Intent::Tasks, Which::SameName("Ben".into()), vec!["b1".into(), "b2".into()]),
            ),
            turn(Said::Kept, Step::Second("b1".into())),
            turn(Said::Kept, Step::Elsewhere(vec!["b1".into()])),
            turn(Said::Kept, show(Intent::Tool, "b1")),
            turn(Said::Kept, Step::Review),
        ]);
        k.making = Some(Making { who: some("b1"), ..Default::default() });
        k.seen = Some(super::super::Seen {
            place: place("b1"),
            at: String::new(),
            entries: vec![],
            more: false,
            problem: None,
            note: None,
        });
        let is_contact = |id: &str| id != "b1";
        let after_restart = read(&write(&k).unwrap(), &is_contact);
        tidy(&mut k, &is_contact);
        let left = [
            Step::Show(Intent::Contacts, None),
            show(Intent::Files, "b2"),
            show(Intent::Tool, "a"),
            Step::Sent(Outcome::Went),
            Step::Show(Intent::Tasks, None),
        ];
        assert_eq!((steps(&k), steps(&after_restart)), (left.to_vec(), left.to_vec()));
        assert!(k.making.is_none() && k.seen.is_none() && after_restart.making.is_none());
        let once = write(&k).unwrap();
        assert!(!once.contains("b1") && once == write(&after_restart).unwrap(), "{once}");
        tidy(&mut k, &is_contact);
        assert_eq!(write(&k).unwrap(), once, "again changes nothing");
    }

    #[test]
    fn without_a_card_nothing_is_in_the_making() {
        let old = (Utc::now() - Duration::days(DAYS) - Duration::minutes(1)).to_rfc3339();
        let saved =
            |at: &str, making: &str| format!(r#"{{"v":1,"turns":[{{"at":"{at}","card":"tool","who":"b"}}],{making}}}"#);
        for making in [r#""tool":{"who":"b"}"#, r#""agent":{"name":"uhr","on":true}"#] {
            assert!(read(&saved(&now(), making), &|_| true).turns.len() == 1);
            let k = read(&saved(&old, making), &|_| true);
            assert!(k.making.is_none() && k.agent.is_none() && k.turns.is_empty(), "{making}");
        }
        // The same while Klopf runs.
        let mut k = kept(vec![turn(Said::Kept, Step::Show(Intent::Tool, Some("b".into())))]);
        k.making = Some(Making { who: Some("b".into()), ..Default::default() });
        k.turns[0].at = old;
        tidy(&mut k, &|_| true);
        assert!(k.making.is_none() && k.turns.is_empty());
    }

    #[test]
    fn old_turns_and_texts_nobody_can_read_are_nothing() {
        let old = (Utc::now() - Duration::days(DAYS) - Duration::minutes(1)).to_rfc3339();
        let mut k = kept(vec![turn(Said::Kept, Step::Help), turn(Said::Kept, Step::Left)]);
        k.turns[0].at = old.clone();
        assert_eq!(steps(&read(&write(&k).unwrap(), &|_| true)), [Step::Left]);
        k.turns[1].at = old;
        assert_eq!(write(&k), None);
        let at = now();
        for text in [
            String::new(),
            "{}".into(),
            "[1]".into(),
            format!(r#"{{"v":2,"turns":[{{"at":"{at}","card":"help"}}]}}"#),
            format!(r#"{{"v":1,"turns":[{{"at":"{at}","card":"of-a-later-klopf"}}]}}"#),
            format!(r#"{{"v":1,"turns":[{{"at":"{at}","card":"file","who":"b"}}]}}"#),
            r#"{"v":1,"turns":[{"at":"yesterday","card":"help"}]}"#.into(),
        ] {
            assert!(read(&text, &|_| true).turns.is_empty(), "{text}");
        }
    }
}
