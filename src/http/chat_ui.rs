//! "Ask Klopf" (CHAT-SPEC, C1 to C7): what the person asks, in Klopf's conversation on the start
//! page. The shortcuts, a field for a question, and the answers. [`super::klopf_ui`] puts them
//! in one stream with what Klopf says by itself.
//!
//! Every page of the portal stays. The forms post to `/chat`, which was a page of its own
//! before. A shortcut and a question go the same way, through [`chat::route`], and end in a
//! card. There are four kinds: the welcome, a card that shows, a card that asks back, and a
//! card that says why nothing happened.
//!
//! A card that shows is made from what this computer holds at that moment: the contacts, what
//! each may do here, what the person may do there as far as earlier answers told, the folders
//! shared, the draft, the agents. Making it asks nobody. Two things on this page ask
//! another computer, each with a button of its own and each as the page that exists does it:
//! opening a folder of a contact asks that contact's computer for its list ([`list_theirs`],
//! as the folders window), and "Get" starts a fetch ([`fetches::start_for_person`]). Typed
//! words do neither. Everything else leads on with links, and
//! each says before the click whether opening it asks another computer. The field is not the
//! note field: no word typed here becomes a note, a message or a call.
//!
//! A fourth button stands only under a sentence the rules did not understand: "Understand
//! with …" starts one of the person's AI programs once, for that sentence
//! ([`understand`]). Before the click the card says which program, which sentence, that it
//! goes to the program's provider and that it may cost. The answer chooses a card and
//! nothing more; no answer, a wrong one and "Stop" lead back to the choices Klopf offers.
//!
//! Since CHAT-SPEC, section 11, the person can turn on once that one of their programs reads
//! every sentence typed here first ([`chat_lead`], [`understand::LEAD`]). Then typing starts
//! that program, with Klopf's rules, the sentence and a few lines this page makes
//! ([`lead_prompt`]); buttons start none. Its answer still only chooses what Klopf shows, or
//! is one short sentence shown as the program's; where it gives none, Klopf's rules read the
//! sentence. Two cards came with it ([`chat_use`]): what the person can do on a contact's
//! computer now, with the work page's "Do it" as the one more button that reaches another
//! computer, and their tasks there.
//!
//! A tool for a contact's computer is made here from the first words to "Send to …" (C5):
//! the cards are in [`chat_tool`], and what its buttons do is what the draft's page does.
//! An agent of the person's own is made here from its name to "Use this script" and to who
//! sees it (C6): the cards are in [`chat_agent`], and what its buttons do is what the Agents
//! page and the script's page do, one thing each.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use axum::{
    extract::State,
    response::{Redirect, Response},
};
use chrono::{DateTime, Local};

use super::{
    chat_agent, chat_agents, chat_apps, chat_guide, chat_tool, chat_use,
    conversation::{klopf_bubble, local, waiting_count, work_link_from, you_bubble},
    folders_ui::{active, clean_dir, day_of, list_theirs},
    html::{Page, esc, short},
    klopf_ui::waits,
    notes,
    sheet::day,
    side, text,
    ui::{Fields, render, stale, token_ok},
    work_ui::{WhyNot, why},
};
use crate::{
    daemon::{
        Shared,
        chat::{
            self, Act, AgentAct, AgentAt, By, Intent, Now, Outcome, Place, Reason, Said, Seen, Step, Talk, Turn,
            UseOutcome, Which, understand,
        },
        fetches, linking, work,
        writers::{self, Program},
        writing,
    },
    proto::{
        msg::{Entry, EntryKind},
        path::valid_segment,
    },
    store::{Contact, ContactState, Fetch, FetchState, Grant, GrantDirection, Level, TaskState},
    tasks::toolbox::{self, Piece},
};

/// Where a card stands: in "Ask Klopf", or beside one contact's conversation (C7). The
/// buttons of a card answer where the card stands, the list of a folder is kept there, and
/// a full view opened from the card knows the way back there.
pub(super) struct At<'a> {
    /// The conversation the card is part of.
    pub(super) talk: &'a Talk,
    /// Where the forms of the card post to.
    pub(super) action: String,
    /// What the link to a full view carries: `chat`, or `klopf` beside a contact.
    pub(super) from: &'static str,
    /// The same place again, for "Show the state now".
    pub(super) again: String,
}

impl<'a> At<'a> {
    /// In "Ask Klopf".
    pub(super) fn klopf(shared: &'a Shared) -> At<'a> {
        At { talk: &shared.chat, action: "/chat".into(), from: "chat", again: "/#last".into() }
    }

    /// The link to a full view, with where the person comes from.
    pub(super) fn larger(&self, url: &str) -> String {
        format!("{url}{}from={}", if url.contains('?') { '&' } else { '?' }, self.from)
    }
}

/// `GET /chat`, where "Ask Klopf" was a page of its own: the conversation is at `/` now.
pub(super) async fn chat_get() -> Redirect {
    Redirect::to("/")
}

/// A shortcut or an answer to a question back (`do`, with `who` where the button names a
/// contact), a button of a folder (`open`, `back`, `pick`, `get`), or typed words (`q`). Each
/// is kept as a turn of the conversation and answered by the page. Two buttons do more than
/// that: `open` asks the contact's computer for the folder's list, and `get` starts a fetch.
pub(super) async fn chat_post(State(shared): State<Arc<Shared>>, axum::Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    // "Stop" is no turn: it ends the program that reads, and the page waits a moment for
    // that, so that it can say so without the script.
    if f.contains_key("stop") {
        stop_reading(&shared).await;
        return render(&shared, page(&shared));
    }
    if linking::is_set_up(&shared).unwrap_or(false)
        && let Some(said) = said(&f).map(|s| as_button(&shared, s))
        && let Err(e) = take(&shared, said).await
    {
        return render(&shared, Err(e));
    }
    render(&shared, page(&shared))
}

/// The words on a shortcut, typed, are the shortcut: "Find files" is nobody's name. Not while
/// a tool or an agent is being made, where words may be its name or what it should do.
fn as_button(shared: &Shared, said: Said) -> Said {
    let Said::Words(words) = &said else { return said };
    let chat = &shared.chat;
    if (chat.making().is_some() && !chat.paused()) || (chat.agent().is_some() && !chat.agent_paused()) {
        return said;
    }
    let is = |i: &Intent| label(*i).eq_ignore_ascii_case(words.trim());
    match Intent::SHORTCUTS.iter().find(|i| is(i)) {
        Some(intent) => Said::Button(*intent, None),
        None => said,
    }
}

/// What a form of this page says.
pub(super) fn said(f: &HashMap<String, String>) -> Option<Said> {
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    let place = |dir: &str| Place { who: get("who"), grant: get("grant"), dir: clean_dir(Some(dir)) };
    let file = |k: &str| f.get(k).filter(|name| valid_segment(name)).cloned();
    if let Some(dir) = f.get("open") {
        return Some(Said::Open(place(dir)));
    }
    if f.contains_key("back") {
        return Some(Said::Back(place(&get("dir"))));
    }
    if f.contains_key("get") {
        return file("get").map(|name| Said::Get(place(&get("dir")), name));
    }
    if f.contains_key("pick") {
        return file("pick").map(|name| Said::Pick(place(&get("dir")), name));
    }
    if let Some(program) = f.get("understand") {
        return Program::parse(program).map(Said::Understand);
    }
    if f.contains_key("run") {
        return chat_use::said(f);
    }
    if f.contains_key("read") {
        return chat_guide::said(f);
    }
    if f.contains_key("app") {
        return chat_apps::said(f);
    }
    if let Some(make) = f.get("make") {
        return act(make, f).map(Said::Make);
    }
    if let Some(button) = f.get("agent") {
        return agent_act(button, f).map(Said::Agent);
    }
    match f.get("do") {
        Some(key) => Intent::of(key).map(|i| Said::Button(i, f.get("who").cloned())),
        None => f.get("q").and_then(|q| Said::words(q)),
    }
}

/// A button of the tool in the making, as its form names it.
fn act(make: &str, f: &HashMap<String, String>) -> Option<Act> {
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    Some(match make {
        "describe" => Act::Describe { words: get("words"), who: f.get("who").cloned() },
        "take" => Act::Take,
        "anew" => Act::Anew,
        "stop" => Act::Stop,
        "review" => Act::Review,
        "resume" => Act::Resume,
        "leave" => Act::Leave,
        "send" => Act::Send(get("version")),
        "other" => Act::Other(get("who")),
        other => {
            let (kind, program) = other.split_once(':')?;
            let program = Program::parse(program)?;
            match kind {
                "write" => Act::Write { program, words: get("words") },
                "revise" => Act::Revise { program, tool: get("tool") },
                _ => return None,
            }
        }
    })
}

/// A button of the agent in the making, as its form names it. `of` is the agent the card
/// was about.
fn agent_act(button: &str, f: &HashMap<String, String>) -> Option<AgentAct> {
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    Some(match button {
        "describe" => AgentAct::Describe { name: get("name"), words: get("words") },
        "add" => AgentAct::Add { name: get("name"), words: get("words") },
        "new" => AgentAct::New,
        "take" => AgentAct::Take,
        "anew" => AgentAct::Anew,
        "stop" => AgentAct::Stop,
        "review" => AgentAct::Review,
        "resume" => AgentAct::Resume,
        "other" => AgentAct::Other,
        "leave" => AgentAct::Leave,
        "use" => AgentAct::Use { agent: get("of"), sha256: get("sha256"), contacts: super::script_ui::ticked(f) },
        other => {
            let (kind, value) = other.split_once(':')?;
            match kind {
                "view" => AgentAct::View(value.to_owned()),
                "show" => AgentAct::Show { agent: get("of"), contact: value.to_owned() },
                "hide" => AgentAct::Hide { agent: get("of"), contact: value.to_owned() },
                "write" => AgentAct::Write { program: Program::parse(value)?, words: get("words"), agent: get("of") },
                "revise" => AgentAct::Revise { program: Program::parse(value)?, of: get("card"), agent: get("of") },
                _ => return None,
            }
        }
    })
}

/// The contact of the tool in the making, while they are one.
fn making_contact(shared: &Shared) -> anyhow::Result<Option<Contact>> {
    let Some(id) = shared.chat.making().and_then(|m| m.who) else { return Ok(None) };
    Ok(shared.store.contact(&id)?.filter(|c| c.state == ContactState::Accepted))
}

/// A button of the tool in the making. The turn is kept; three buttons do more, each as the
/// draft's page does it: "Write it with …" and "Let … change it" start the person's AI
/// program for the draft, "Stop" ends it, and "Send to …" hands the draft over if it is
/// the version the person read.
async fn make(shared: &Arc<Shared>, act: Act) -> anyhow::Result<()> {
    let known = understand::known(shared)?;
    match &act {
        Act::Send(version) => {
            let Some(c) = making_contact(shared)? else {
                shared.chat.say(Said::Make(act), &known);
                return Ok(());
            };
            shared.writing.forget(&c.device_id);
            let outcome = chat_tool::send(shared, &c, version).await?;
            shared.chat.did(Said::Make(act), Step::Sent(outcome));
            return Ok(());
        }
        Act::Stop => {
            // The page waits a moment for the end, so that it can say so without the script.
            if let Some(c) = making_contact(shared)?
                && writing::stop(shared, &c.device_id)
            {
                for _ in 0..100 {
                    if shared.writing.now(&c.device_id).is_none() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            }
        }
        _ => {}
    }
    // The words about a change, before the turn: "Let … change it" uses them.
    let change = shared.chat.making().and_then(|m| m.change).unwrap_or_default();
    shared.chat.say(Said::Make(act.clone()), &known);
    let (Some(m), Some(c)) = (shared.chat.making(), making_contact(shared)?) else { return Ok(()) };
    if !matches!(act, Act::Resume | Act::Stop) {
        // The person acts on the tool: the sentence about the last run goes.
        shared.writing.forget(&c.device_id);
    }
    let started = match &act {
        Act::Write { program, .. } => chat_tool::start(shared, &c, *program, &m.words, None)?,
        Act::Revise { program, tool } => chat_tool::start(shared, &c, *program, &change, Some(tool))?,
        _ => Ok(()),
    };
    if let Err(why) = started {
        shared.chat.tell(why);
    }
    Ok(())
}

/// Ends the program that reads a sentence, and waits a moment until it is gone.
async fn stop_reading(shared: &Arc<Shared>) {
    if writing::stop(shared, understand::KEY) {
        for _ in 0..100 {
            if shared.writing.now(understand::KEY).is_none() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

/// `POST /chat/lead`: the person turns on that one of their AI programs reads every
/// sentence typed here (`lead` names it), or turns it off. The one thing of this page that
/// Klopf keeps over a restart. It starts no program.
pub(super) async fn chat_lead(State(shared): State<Arc<Shared>>, axum::Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let chosen = f.get("lead").and_then(|p| Program::parse(p)).filter(|p| understand::reads(*p));
    let before = understand::lead_chosen(&shared);
    let set = shared.store.set_setting(understand::LEAD, chosen.map(Program::command).unwrap_or_default());
    if chosen != before && shared.chat.waits_for().is_some() {
        stop_reading(&shared).await;
    }
    shared.chat.lead_anew();
    // Turned on from the card under a sentence the rules did not understand: the program
    // reads that sentence first.
    let read = match &set {
        Ok(()) if chosen.is_some() && f.contains_key("this") => match shared.chat.take_open_words() {
            Some(words) => take(&shared, Said::Words(words)).await,
            None => Ok(()),
        },
        _ => Ok(()),
    };
    match set.and(read) {
        Ok(()) => render(&shared, page(&shared)),
        Err(e) => render(&shared, Err(e)),
    }
}

/// What a program that leads gets beside Klopf's rules: what Klopf waits for, the names of
/// the contacts, up to four questions typed since the person turned it on, with what Klopf
/// showed, and the sentence. Klopf adds nothing of a contact's but the name the person sees,
/// and nothing of a file, a tool or a script; what the person types themselves goes as typed.
fn lead_prompt(shared: &Shared, typed: &str, known: &[chat::Known]) -> String {
    let line = |s: &str, max: usize| -> String {
        s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(max).collect::<String>().trim().to_owned()
    };
    let turns = shared.chat.turns();
    let open = match turns.last().map(|t| &t.step) {
        Some(
            Step::Show(Intent::Tool, _)
            | Step::Unsure(..)
            | Step::Change
            | Step::Review
            | Step::Second(_)
            | Step::Leave
            | Step::Switch(_),
        ) if shared.chat.making().is_some() => {
            "a new tool is being described: Klopf waits for what it should do, for what should be different, or for an answer to its question"
        }
        Some(Step::Show(Intent::Agent, _) | Step::Agent(_) | Step::Switch(_)) if shared.chat.agent().is_some() => {
            "an agent of the person's own is being made: Klopf waits for its name, for what it should do, or for what should be different"
        }
        Some(Step::Show(Intent::Access, Some(_))) => "Klopf asked which way of permissions is meant: here or there",
        Some(Step::Show(intent, None) | Step::Choose(intent, ..)) if intent.about_a_contact() => {
            "Klopf asked which contact is meant"
        }
        Some(Step::Several(..)) => "Klopf asked which of several views is meant",
        Some(Step::Folder(_) | Step::File(..) | Step::WhichFile(..)) => {
            "a shared folder is open: a file name in the sentence chooses a file of it"
        }
        _ => "nothing",
    };
    let contacts: Vec<String> = known
        .iter()
        .map(|c| match line(&c.device, 40) {
            device if device.is_empty() => line(&c.name, 40),
            device => format!("{} ({device})", line(&c.name, 40)),
        })
        .collect();
    let mut before: Vec<String> = turns
        .iter()
        .rev()
        .filter(|t| t.by.as_ref().is_some_and(|by| by.again))
        .filter_map(|t| match &t.said {
            Said::Words(words) => Some(format!("- \"{}\" -> {}", line(words, 160), earlier_words(&t.step))),
            _ => None,
        })
        .take(4)
        .collect();
    before.reverse();
    format!(
        "Open: {open}\nContacts: {}\nBefore:\n{}\nSentence: {}",
        if contacts.is_empty() { "none".to_owned() } else { contacts.join("; ") },
        if before.is_empty() { "- nothing".to_owned() } else { before.join("\n") },
        line(typed, chat::MAX_WORDS),
    )
}

/// What the portal holds of the tool or the agent in the making. Whether the draft holds a
/// tool an AI program wrote: words about it then say what shall be different.
fn held_now(shared: &Shared) -> anyhow::Result<Now> {
    let written = match making_contact(shared)? {
        Some(c) => !work::draft(shared, &c.device_id)?.written_by.is_empty(),
        None => false,
    };
    let (agent, agent_begun) = chat_agent::now(shared)?;
    Ok(Now { written, tool_begun: chat_tool::begun(shared, &contacts(shared)?)?, agent, agent_begun })
}

/// Keeps the turn, and does what its button stands for: "Open" lists, "Get" fetches,
/// "Understand with …" starts that program for the sentence above it. Words and every other
/// button do nothing here.
pub(super) async fn take(shared: &Arc<Shared>, said: Said) -> anyhow::Result<()> {
    if let Said::Understand(program) = said {
        // Only where a sentence is open; the turn is kept before the program starts, so
        // that its answer finds it.
        let now = held_now(shared)?;
        if let Some((words, seq)) = shared.chat.ask(program, now)
            && let Err(why) = writing::start_understand(shared, program, &words, seq)?
        {
            shared.chat.asked(seq, program, Step::NotUnderstood(Reason::Unknown), Some(why));
        }
        return Ok(());
    }
    // The person went on: a program that still reads the sentence before is ended, and its
    // answer would belong to nothing. Where it leads, Klopf's rules read that sentence
    // instead; the page waits a moment for that, so that the next sentence finds the
    // program free.
    if shared.chat.waits_for().is_some() {
        if shared.chat.waits_led() {
            stop_reading(shared).await;
        } else {
            writing::stop(shared, understand::KEY);
        }
    }
    // Words a tool of the draft was written from are used up, whatever comes next.
    if let Some(m) = shared.chat.making().filter(|m| !m.words.is_empty())
        && let Some(c) = making_contact(shared)?
        && work::draft(shared, &c.device_id)?.written_by.values().any(|w| w.words == m.words)
    {
        shared.chat.words_used();
    }
    chat_agent::words_used(shared)?;
    if let Said::Make(act) = said {
        return make(shared, act).await;
    }
    let known = understand::known(shared)?;
    if let Said::Agent(act) = said {
        return chat_agent::act(shared, act, &known).await;
    }
    let now = held_now(shared)?;
    // A program leads: it reads the sentence first. The turn is kept before it starts, so
    // that its answer finds it; where it cannot start, Klopf's rules read the sentence.
    if let Said::Words(typed) = &said
        && let Some(program) = understand::lead_program(shared)
    {
        let prompt = lead_prompt(shared, typed, &known);
        let seq = shared.chat.lead(typed.clone(), program, now);
        if let Err(why) = writing::start_lead(shared, program, typed, prompt, seq)? {
            shared.chat.led(seq, program, chat::Verdict::Rules, &known, Some(why));
        }
        return Ok(());
    }
    let step = shared.chat.say_with(said.clone(), &known, now);
    // "Do it": the one call, after the turn is kept, so that the card can say what came of it.
    if let Said::Run { .. } = &said {
        return chat_use::run(shared, &shared.chat, &said);
    }
    if let Said::MarkRead(marks) = &said {
        return chat_guide::mark(shared, &shared.chat, marks);
    }
    if let Said::AppFor { .. } = &said {
        return chat_apps::save(shared, &shared.chat, &said);
    }
    let Step::Folder(place) = &step else { return Ok(()) };
    match &said {
        Said::Open(_) => list(shared, &shared.chat, place).await?,
        // The list Klopf holds stays as it is: "Get" asks for no list.
        Said::Get(_, file) => {
            if let Some((_, g)) = share(shared, place)?
                && let Err(e) = fetches::start_for_person(shared, &g, &path_in(&place.dir, file))?
            {
                shared.chat.note(e.to_string());
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn path_in(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") }
}

/// A place as a card names it: the share's name, and the folder in it.
fn shown_path(label: &str, dir: &str) -> String {
    if dir.is_empty() { label.to_owned() } else { format!("{label}/{dir}") }
}

/// The contact and the share of a place, while both hold.
pub(super) fn share(shared: &Shared, place: &Place) -> anyhow::Result<Option<(Contact, Grant)>> {
    let Some(c) = shared.store.contact(&place.who)?.filter(|c| c.state == ContactState::Accepted) else {
        return Ok(None);
    };
    let g = active(shared, &c, GrantDirection::Received)?.into_iter().find(|g| g.id == place.grant);
    Ok(g.map(|g| (c, g)))
}

/// Asks the contact's computer for the list of a folder, as the folders window does, and
/// keeps the answer: the list, or why there is none.
pub(super) async fn list(shared: &Arc<Shared>, talk: &Talk, place: &Place) -> anyhow::Result<()> {
    let Some((c, g)) = share(shared, place)? else { return Ok(()) };
    let (entries, more, problem) = match list_theirs(shared, &c, &g, &place.dir, None, false).await? {
        Ok((entries, next)) => (entries, next.is_some(), None),
        Err(why) => (vec![], false, Some(why)),
    };
    talk.see(Seen {
        place: place.clone(),
        at: Local::now().format("%H:%M").to_string(),
        entries,
        more,
        problem,
        note: None,
    });
    Ok(())
}

/// "Clear my questions": the turns are forgotten. Drafts, decisions and records are
/// not part of it and stay.
pub(super) async fn chat_clear(State(shared): State<Arc<Shared>>, axum::Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    if shared.chat.waits_for().is_some() {
        writing::stop(&shared, understand::KEY);
    }
    shared.chat.clear();
    render(&shared, page(&shared))
}

pub(super) fn label(intent: Intent) -> &'static str {
    match intent {
        Intent::Contacts => text::CHAT_DO_CONTACTS,
        Intent::Files => text::CHAT_DO_FILES,
        Intent::Access => text::CHAT_DO_ACCESS,
        Intent::AccessHere => text::CHAT_DO_ACCESS_HERE,
        Intent::AccessThere => text::CHAT_DO_ACCESS_THERE,
        Intent::Tool => text::CHAT_DO_TOOL,
        Intent::Agent => text::CHAT_DO_AGENT,
        Intent::Pending => text::CHAT_DO_PENDING,
        Intent::Use => text::CHAT_DO_USE,
        Intent::Tasks => text::CHAT_DO_TASKS,
        Intent::Unread => text::CHAT_DO_UNREAD,
        Intent::TheirAgents => text::CHAT_DO_THEIR_AGENTS,
        Intent::MyAgents => text::CHAT_DO_MY_AGENTS,
        Intent::Apps => text::CHAT_DO_APPS,
    }
}

/// Buttons that each name what the person wants to see, as one form. `who`: the contact
/// they are about, where one is known.
pub(super) fn wishes(token: &str, intents: &[Intent], who: Option<&str>) -> String {
    wishes_at("/chat", token, intents, who)
}

/// As [`wishes`], for a form that posts to `action`.
pub(super) fn wishes_at(action: &str, token: &str, intents: &[Intent], who: Option<&str>) -> String {
    let buttons: String = intents
        .iter()
        .map(|i| format!(r#"<button class="pill" name="do" value="{}">{}</button>"#, i.key(), esc(label(*i))))
        .collect();
    let who = who.map(|id| format!(r#"<input type="hidden" name="who" value="{}">"#, esc(id))).unwrap_or_default();
    format!(
        r#"<form method="post" action="{}" class="shortcuts"><input type="hidden" name="token" value="{}">{who}{buttons}</form>"#,
        esc(action),
        esc(token)
    )
}

/// Buttons of other cards for a row that has links too ([`row`]): the same buttons as
/// [`wishes_at`], with no box of their own, so that all of them stand in one line.
pub(super) fn also(action: &str, token: &str, intents: &[Intent], who: Option<&str>) -> String {
    wishes_at(action, token, intents, who).replacen(r#" class="shortcuts""#, "", 1)
}

/// The row at the foot of a card: what one can do next, side by side and of one size.
pub(super) fn row(inner: &str) -> String {
    format!(r#"<div class="replies replies--left card-row">{inner}</div>"#)
}

/// The shortcuts.
fn shortcuts(token: &str) -> String {
    wishes(token, &Intent::SHORTCUTS, None)
}

/// The contacts the person is linked with, by name.
pub(super) fn contacts(shared: &Shared) -> anyhow::Result<Vec<Contact>> {
    let mut all: Vec<Contact> =
        shared.store.contacts()?.into_iter().filter(|c| c.state == ContactState::Accepted).collect();
    all.sort_by_key(|c| (c.display_name().to_lowercase(), c.device_label.clone(), c.device_id.clone()));
    Ok(all)
}

fn device_of(c: &Contact) -> &str {
    c.device_label.as_deref().map(str::trim).unwrap_or_default()
}

/// A contact as a card names them: the name and the computer. Two contacts with the same
/// name and computer are told apart by the beginning of their device ID. The names come
/// from another computer: escaped, and each in `<bdi>`.
pub(super) fn who_html(c: &Contact, all: &[Contact]) -> String {
    let (name, device) = (c.display_name(), device_of(c));
    let mut out = format!("<bdi>{}</bdi>", esc(&name));
    if !device.is_empty() {
        out.push_str(&format!(" · <bdi>{}</bdi>", esc(device)));
    }
    let twin = |o: &&Contact| o.device_id != c.device_id && o.display_name() == name && device_of(o) == device;
    if all.iter().any(|o| twin(&o)) {
        out.push_str(&format!(" · <code>{}</code>", esc(short(&c.device_id))));
    }
    out
}

/// The four kinds of card.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Welcome,
    /// Shows what the person asked for, or leads to it.
    Shows,
    /// Asks back: whom, or which.
    Asks,
    /// Says why nothing happened.
    Nothing,
}

/// A card: a heading, sentences, and what leads on. `title` is HTML.
pub(super) fn card(kind: Kind, title: &str, lines: &[&str], rest: &str) -> String {
    let class = match kind {
        Kind::Welcome => " bubble--wide ask-card ask-card--welcome",
        Kind::Shows => " bubble--wide ask-card ask-card--shows",
        Kind::Asks => " bubble--wide ask-card ask-card--asks",
        Kind::Nothing => " bubble--wide ask-card ask-card--nothing",
    };
    let lines: String = lines.iter().map(|l| format!(r#"<p class="quiet">{}</p>"#, esc(l))).collect();
    klopf_bubble(&format!("<h3>{title}</h3>{lines}{rest}"), class)
}

/// One link that leads on.
fn leads(href: &str, says: &str) -> String {
    format!(
        r#"<div class="replies replies--left"><a class="pill pill--primary" href="{}">{}</a></div>"#,
        esc(href),
        esc(says)
    )
}

/// Nobody to choose from: what to do first. The link opens the guide, which creates nothing
/// by itself.
pub(super) fn nobody() -> String {
    card(Kind::Shows, &esc(text::CHAT_NO_CONTACTS), &[text::CHAT_NO_CONTACTS_NEXT], &leads("/link", text::LINK_NEW))
}

/// A link named after a contact. The name is one piece of text inside the button.
pub(super) fn who_link(c: &Contact, all: &[Contact], href: &str) -> String {
    format!(r#"<a class="pill" href="{}"><span>{}</span></a>"#, esc(href), who_html(c, all))
}

/// One button per contact, as one form: pressing one is the next turn, about that contact.
fn pick(token: &str, intent: Intent, among: &[&Contact], all: &[Contact]) -> String {
    let buttons: String = among
        .iter()
        .map(|c| {
            format!(
                r#"<button class="pill" name="who" value="{}"><span>{}</span></button>"#,
                esc(&c.device_id),
                who_html(c, all)
            )
        })
        .collect();
    format!(
        r#"<form method="post" action="/chat" class="shortcuts"><input type="hidden" name="token" value="{}"><input type="hidden" name="do" value="{}">{buttons}</form>"#,
        esc(token),
        intent.key()
    )
}

/// Whether Klopf has not heard since it started what the person may do on this contact's
/// computer. Asking for that runs in the background, as for every page that needs it.
pub(super) fn not_heard(shared: &Shared, c: &Contact) -> anyhow::Result<bool> {
    Ok(!c.locked && matches!(why(shared, c)?, Some(WhyNot::NotKnown)))
}

/// Why the person cannot propose a tool to this contact now, as HTML. `None`: they can.
pub(super) fn no_tool(shared: &Shared, c: &Contact) -> anyhow::Result<Option<String>> {
    let who = c.display_name();
    if c.locked {
        return Ok(Some(esc(&text::locked_banner(&who))));
    }
    Ok(match why(shared, c)? {
        None => None,
        // The page that asks is one click away, and the card says that it asks.
        Some(WhyNot::NotKnown) => Some(format!(
            r#"{} <a href="/contacts/{}/work">{}</a>"#,
            esc(&text::chat_tool_not_known(&who)),
            esc(&c.device_id),
            esc(&text::work_on(&who))
        )),
        Some(other) => Some(esc(&other.words(&who))),
    })
}

/// How many lines of a kind a card shows before it says "and n more".
const SHOW: usize = 5;
/// How many entries of a folder a card shows.
const FILES: usize = 12;

/// Lines of a card, each from somewhere else: escaped, and in `<bdi>`. `none`: what the card
/// says where there is none.
pub(super) fn items(all: &[String], none: &str) -> String {
    if all.is_empty() {
        return format!(r#"<p class="quiet">{}</p>"#, esc(none));
    }
    let mut out: String = all.iter().take(SHOW).map(|i| format!("<li><bdi>{}</bdi></li>", esc(i))).collect();
    if all.len() > SHOW {
        out.push_str(&format!(r#"<li class="quiet">{}</li>"#, esc(&text::chat_and_more(all.len() - SHOW))));
    }
    format!("<ul>{out}</ul>")
}

/// The facts of a card: what each line is about, and what holds. The second is HTML.
fn facts(rows: &[(&str, String)]) -> String {
    let rows: String = rows.iter().map(|(what, holds)| format!("<dt>{}</dt><dd>{holds}</dd>", esc(what))).collect();
    format!(r#"<dl class="facts">{rows}</dl>"#)
}

/// A tool or a look as a sentence, with its blanks named.
fn worded(label: &str) -> String {
    match toolbox::pieces(label) {
        Some(parts) => parts
            .iter()
            .map(|p| match p {
                Piece::Text(t) => (*t).to_owned(),
                Piece::Slot(s) => format!("‹{s}›"),
            })
            .collect(),
        None => label.to_owned(),
    }
}

/// Folders as a card names them: the name and how long the share lasts.
fn folder_lines(folders: &[Grant]) -> Vec<String> {
    folders
        .iter()
        .map(|g| {
            let label = format!("“{}”", g.label);
            match &g.expires_at {
                Some(t) => text::chat_until(&label, &day(t)),
                None => text::chat_no_end(&label),
            }
        })
        .collect()
}

/// What the side list knows of a contact: when Klopf last got through, and what waits. "reached
/// 10:05" is something Klopf saw, never a promise that someone is there.
pub(super) fn reach_words(r: &side::Row) -> String {
    let mut says = vec![r.mark.words(Local::now().date_naive()).unwrap_or_else(|| text::CHAT_NEVER_REACHED.to_owned())];
    if r.waiting + r.new_notes > 0 {
        says.push(text::side_badge_with_notes(r.waiting, r.new_notes));
    }
    says.join(" · ")
}

/// What a contact may do on this computer, from what this computer holds.
pub(super) fn here(shared: &Shared, c: &Contact) -> anyhow::Result<String> {
    let (id, name) = (&c.device_id, c.display_name());
    let toolbox = shared.store.toolbox(id)?;
    let chosen = shared.store.diagnosis(id)?;
    let sentence = |t: &toolbox::Tool| t.sentence(&Default::default());
    let any_time: Vec<String> = toolbox
        .iter()
        .filter(|t| t.tool.kind == toolbox::Kind::Read && chosen.contains(&t.tool.name))
        .map(|t| sentence(&t.tool))
        .collect();
    let approved: Vec<String> = toolbox.iter().map(|t| sentence(&t.tool)).collect();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let tasks: Vec<String> = shared
        .store
        .tasks(Some(id))?
        .iter()
        .filter(|t| t.state == TaskState::Active && t.ends_at > now)
        .map(|t| text::chat_until(&t.name, &day(&t.ends_at)))
        .collect();
    let folders = folder_lines(&active(shared, c, GrantDirection::Given)?);
    let agents = shared.store.agents()?;
    let sees: Vec<String> = agents.iter().filter(|a| a.visible_to_contact(id)).map(|a| a.name.clone()).collect();
    // A message of this contact starts the agent's command: only while the agent is shown to
    // them, runs a command, and names them.
    let starts: Vec<String> = agents
        .iter()
        .filter(|a| {
            let on = &a.on_message;
            a.visible_to_contact(id) && on.level == Level::Command && !on.paused && on.triggers.contacts.contains(id)
        })
        .map(|a| a.name.clone())
        .collect();

    let mut approved_html = items(&approved, text::CHAT_NONE);
    if !approved.is_empty() {
        approved_html.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(text::CHAT_APPROVED_HOW)));
    }
    let propose =
        if c.may_propose { text::chat_may_propose(c.max_days) } else { text::CHAT_MAY_NOT_PROPOSE.to_owned() };
    let mut folders_html = items(&folders, &text::shares_none(&name));
    if !folders.is_empty() {
        folders_html.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(text::CHAT_FOLDERS_READ_ONLY)));
    }
    let mut agents_html = if sees.is_empty() {
        format!(r#"<p class="quiet">{}</p>"#, esc(text::CHAT_SEES_NONE))
    } else {
        format!("<p><bdi>{}</bdi></p>", esc(&text::chat_sees(&text::chat_some(&sees, SHOW))))
    };
    if !starts.is_empty() {
        agents_html
            .push_str(&format!("<p><bdi>{}</bdi></p>", esc(&text::chat_starts(&text::chat_some(&starts, SHOW)))));
    }
    let locked = if c.locked {
        format!("<p>{} {}</p>", esc(&text::locked_banner(&name)), esc(text::LOCKED_BANNER_REST))
    } else {
        String::new()
    };
    Ok(format!(
        "{locked}{}",
        facts(&[
            (text::CHAT_FACT_ANY_TIME, items(&any_time, text::CHAT_NONE)),
            (text::CHAT_FACT_APPROVED, approved_html),
            (text::CHAT_FACT_TASKS, items(&tasks, text::CHAT_NONE)),
            (text::CHAT_FACT_PROPOSE, format!("<p>{}</p>", esc(&propose))),
            (text::CHAT_FACT_FOLDERS, folders_html),
            (text::CHAT_FACT_AGENTS, agents_html),
        ])
    ))
}

/// What the person may do on a contact's computer, as far as this computer knows it from
/// earlier answers. Nothing here asks that computer.
pub(super) fn there(shared: &Shared, c: &Contact) -> anyhow::Result<String> {
    let (id, name) = (&c.device_id, c.display_name());
    let looks: Vec<String> = work::looks(shared, id)?.unwrap_or_default().iter().map(|o| worded(&o.label)).collect();
    let tools: Vec<String> = work::known_tools(shared, id)?.values().map(|t| t.sentence(&Default::default())).collect();
    let told = match work::toolbox(shared, id)? {
        Some((at, _)) => text::chat_told_on(&name, &day(&at)),
        None => text::approved_not_yet(&name),
    };
    let tasks: Vec<String> = work::tasks(shared, id)?
        .into_iter()
        .filter_map(|t| {
            let state = match t.state {
                work::TaskState::Asked => text::CHAT_TASK_ASKED,
                work::TaskState::Running => text::CHAT_TASK_RUNNING,
                work::TaskState::Locked => text::CHAT_TASK_LOCKED,
                work::TaskState::Ended => return None,
            };
            let says = text::chat_task_state(&t.name, state);
            Some(match t.ends_at.filter(|_| t.state == work::TaskState::Running) {
                Some(end) => text::chat_until(&says, &day(&end)),
                None => says,
            })
        })
        .collect();
    let folders = folder_lines(&active(shared, c, GrantDirection::Received)?);
    Ok(facts(&[
        (text::CHAT_FACT_THERE_ANY_TIME, items(&looks, text::CHAT_NONE)),
        (
            text::CHAT_FACT_THERE_TOOLS,
            format!(r#"{}<p class="quiet">{}</p>"#, items(&tools, text::CHAT_NONE), esc(&told)),
        ),
        (text::CHAT_FACT_THERE_TASKS, items(&tasks, text::CHAT_NONE)),
        (text::CHAT_FACT_THEIR_FOLDERS, items(&folders, &text::shared_by_none(&name))),
    ]))
}

/// Where the state of now on the contact's computer is: the page that asks it, or why the
/// person cannot work there.
pub(super) fn there_leads(shared: &Shared, at: &At, c: &Contact, class: &str) -> anyhow::Result<String> {
    there_leads_and(shared, at, c, class, "", "")
}

/// As [`there_leads`], with one more sentence (`says`) and more buttons ([`also`]) in the
/// same row.
pub(super) fn there_leads_and(
    shared: &Shared,
    at: &At,
    c: &Contact,
    class: &str,
    says: &str,
    more: &str,
) -> anyhow::Result<String> {
    let says = if says.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(says)) };
    // The page knows the way back to the card.
    let work = work_link_from(shared, c, class, Some(at.from))?;
    Ok(if work.is_empty() {
        let reason = no_tool(shared, c)?.unwrap_or_else(|| esc(&text::locked_banner(&c.display_name())));
        let more = if more.is_empty() { String::new() } else { row(more) };
        format!(r#"<p class="quiet">{reason}</p>{says}{more}"#)
    } else {
        format!(
            r#"<p class="quiet">{}</p>{says}{}"#,
            esc(&text::chat_there_asks(&c.display_name())),
            row(&format!("{work}{more}"))
        )
    })
}

/// The folders a contact shares with the person, as this computer knows them. Opening one is
/// a button: it asks the contact's computer.
pub(super) fn shares(shared: &Shared, at: &At, c: &Contact) -> anyhow::Result<String> {
    let (id, name) = (&c.device_id, c.display_name());
    let title = esc(&text::chat_files_of(&name));
    let folders = format!("/contacts/{id}/folders");
    let (larger, asks) = (esc(&at.larger(&folders)), esc(&at.larger(&format!("{folders}?mode=ask"))));
    let theirs = active(shared, c, GrantDirection::Received)?;
    if theirs.is_empty() {
        return Ok(card(
            Kind::Shows,
            &title,
            &[&text::shared_by_none(&name)],
            &format!(
                r#"<div class="replies replies--left"><a class="pill" href="{asks}">{}</a><a class="pill" href="{larger}">{}</a></div>"#,
                esc(&text::chat_ask_for_folder(&name)),
                esc(&text::chat_open_folders(&name)),
            ),
        ));
    }
    let rows: String = theirs
        .iter()
        .map(|g| {
            let mut says = match &g.expires_at {
                Some(t) => text::chat_until(text::CHAT_SHARED, &day(t)),
                None => text::chat_no_end(text::CHAT_SHARED),
            };
            if g.asks_first {
                says.push_str(&format!(" · {}", text::needs_ok(&name)));
            }
            format!(
                r#"<li><button class="pill" name="grant" value="{}"><span><bdi>{}</bdi></span></button><span class="quiet">{}</span></li>"#,
                esc(&g.id),
                esc(&text::chat_open_folder(&g.label)),
                esc(&says)
            )
        })
        .collect();
    Ok(card(
        Kind::Shows,
        &title,
        &[&text::chat_shares_hint(&name)],
        &format!(
            r#"<form method="post" action="{action}" class="folder"><input type="hidden" name="token" value="{token}"><input type="hidden" name="who" value="{who}"><input type="hidden" name="open" value=""><ul class="choices">{rows}</ul></form><div class="replies replies--left"><a class="pill" href="{larger}">{open}</a></div>"#,
            action = esc(&at.action),
            token = esc(shared.token()),
            who = esc(id),
            open = esc(&text::chat_open_folders(&name)),
        ),
    ))
}

/// A form about one place of a shared folder: its buttons open, choose or fetch there.
fn place_form(at: &At, token: &str, place: &Place, inner: &str) -> String {
    format!(
        r#"<form method="post" action="{}" class="folder"><input type="hidden" name="token" value="{}"><input type="hidden" name="who" value="{}"><input type="hidden" name="grant" value="{}"><input type="hidden" name="dir" value="{}">{inner}</form>"#,
        esc(&at.action),
        esc(token),
        esc(&place.who),
        esc(&place.grant),
        esc(&place.dir)
    )
}

/// The folder of a place as Klopf holds it: listed, and with what was fetched from it.
struct Opened {
    c: Contact,
    g: Grant,
    seen: Seen,
    /// The newest fetch of each file of the share, by its path.
    fetched: HashMap<String, Fetch>,
    /// The heading: the folder, and whose it is. HTML.
    title: String,
    /// The link to the folders window at this place.
    larger: String,
}

/// The folder of a place, or the card to show in its stead: the share is gone, Klopf holds no
/// list of it, or the contact's computer gave none. No list is never shown as an empty folder.
fn opened(shared: &Shared, at: &At, place: &Place, all: &[Contact]) -> anyhow::Result<Result<Opened, String>> {
    let token = shared.token();
    let Some(c) = all.iter().find(|c| c.device_id == place.who) else {
        return Ok(Err(whose(shared, Intent::Files, all)?));
    };
    let name = c.display_name();
    let Some(g) = active(shared, c, GrantDirection::Received)?.into_iter().find(|g| g.id == place.grant) else {
        return Ok(Err(card(
            Kind::Nothing,
            &esc(text::CHAT_SHARE_GONE),
            &[],
            &wishes_at(&at.action, token, &[Intent::Files], Some(&c.device_id)),
        )));
    };
    let title = format!("<bdi>{}</bdi> · {}", esc(&shown_path(&g.label, &place.dir)), who_html(c, all));
    let mut larger = format!("/contacts/{}/folders?f=theirs:{}", c.device_id, notes::urlencode(&g.id));
    if !place.dir.is_empty() {
        larger.push_str(&format!("&dir={}", notes::urlencode(&place.dir)));
    }
    let larger = at.larger(&larger);
    let again = |says: &str| {
        place_form(
            at,
            token,
            place,
            &format!(
                r#"<div class="replies replies--left"><button class="pill" name="open" value="{}">{}</button><a class="pill" href="{}">{}</a></div>"#,
                esc(&place.dir),
                esc(says),
                esc(&larger),
                esc(text::CHAT_OPEN_LARGER)
            ),
        )
    };
    let open = text::chat_open_folder(&shown_path(&g.label, &place.dir));
    let Some(seen) = at.talk.seen().filter(|s| s.place == *place) else {
        return Ok(Err(card(Kind::Shows, &title, &[text::CHAT_NO_LIST_NOW], &again(&open))));
    };
    if let Some(problem) = &seen.problem {
        return Ok(Err(card(Kind::Shows, &title, &[problem, &text::chat_not_listed(&name)], &again(text::TRY_AGAIN))));
    }
    let mut fetched: HashMap<String, Fetch> = HashMap::new();
    for f in shared.store.fetches(Some(&c.device_id), 500)?.into_iter().filter(|f| f.grant_id == g.id) {
        if fetched.get(&f.path).is_none_or(|o| o.seq < f.seq) {
            fetched.insert(f.path.clone(), f);
        }
    }
    Ok(Ok(Opened { c: c.clone(), g, seen, fetched, title, larger }))
}

/// One file of the open folder: what it is, and "Get" or what became of it.
fn file_row(o: &Opened, e: &Entry) -> String {
    let who = o.c.display_name();
    let mut says = vec![text::bytes(e.size.unwrap_or_default())];
    let modified = day_of(e.modified.as_deref());
    if !modified.is_empty() {
        says.push(modified);
    }
    if e.ask {
        says.push(text::fm_asked_first(&who));
    }
    let get = |label: &str| {
        format!(r#"<button class="pill small" name="get" value="{}">{}</button>"#, esc(&e.name), esc(label))
    };
    let state = |class: &str, says: &str| format!(r#"<span class="files__state{class}">{}</span>"#, esc(says));
    let act = match o.fetched.get(&path_in(&o.seen.place.dir, &e.name)) {
        None => get(text::GET),
        Some(f) if f.state == FetchState::Done => state(" files__state--done", text::FETCHED_HERE),
        Some(f) if f.state == FetchState::Working => {
            let why = fetches::reason(f, &who).filter(|_| f.tries > 0);
            state("", &why.unwrap_or_else(|| text::GETTING.to_owned()))
        }
        Some(f) => format!(
            "{}{}",
            state(" files__state--bad", &fetches::reason(f, &who).unwrap_or_default()),
            get(text::TRY_AGAIN)
        ),
    };
    format!(
        r#"<li class="files__file"><span class="files__name"><bdi>{}</bdi><small>{}</small></span><span class="files__act">{act}</span></li>"#,
        esc(&e.name),
        esc(&says.join(" · "))
    )
}

/// Whether a fetch from this place is on its way: the page then follows it by itself.
pub(super) fn fetching(shared: &Shared, place: &Place) -> bool {
    shared.store.fetches(Some(&place.who), 500).is_ok_and(|all| {
        let mut newest: HashMap<&str, &Fetch> = HashMap::new();
        for f in all.iter().filter(|f| f.grant_id == place.grant) {
            if newest.get(f.path.as_str()).is_none_or(|o| o.seq < f.seq) {
                newest.insert(&f.path, f);
            }
        }
        newest.values().any(|f| f.state == FetchState::Working)
    })
}

/// What stands under a list: why "Get" did not start, the way to the folders window, and
/// what typed words do here.
fn under(at: &At, o: &Opened, working: bool) -> String {
    let note = o.seen.note.as_deref().map(|n| format!(r#"<p class="feedback bad">{}</p>"#, esc(n))).unwrap_or_default();
    let again = if working {
        format!(r##"<a class="pill" href="{}">{}</a>"##, esc(&at.again), esc(text::CHAT_LOOK_AGAIN))
    } else {
        String::new()
    };
    format!(
        r#"{note}<div class="replies replies--left"><a class="pill" href="{}">{}</a>{again}</div><p class="quiet">{} {}</p>"#,
        esc(&o.larger),
        esc(text::CHAT_OPEN_LARGER),
        esc(text::CHAT_WORDS_FETCH_NOTHING),
        esc(text::CHAT_LARGER_ASKS),
    )
}

/// The compact view of a folder a contact shares: its folders and files as their computer
/// listed them, each file with "Get".
pub(super) fn folder(shared: &Shared, at: &At, place: &Place, all: &[Contact]) -> anyhow::Result<String> {
    let o = match opened(shared, at, place, all)? {
        Ok(o) => o,
        Err(card) => return Ok(card),
    };
    let name = o.c.display_name();
    // Folders first, then files, each by name as a person reads it.
    let mut entries: Vec<&Entry> = o.seen.entries.iter().collect();
    entries.sort_by_cached_key(|e| (e.kind != EntryKind::Dir, e.name.to_lowercase()));
    let mut rows = String::new();
    if let Some((up, _)) = format!("/{}", place.dir).rsplit_once('/').filter(|_| !place.dir.is_empty()) {
        rows.push_str(&format!(
            r#"<li class="files__dir"><button class="linklike" name="open" value="{}">{}</button></li>"#,
            esc(up.trim_start_matches('/')),
            esc(text::POINT_UP)
        ));
    }
    for e in entries.iter().take(FILES) {
        if e.kind == EntryKind::Dir {
            rows.push_str(&format!(
                r#"<li class="files__dir"><button class="linklike" name="open" value="{}"><bdi>{}</bdi>/</button></li>"#,
                esc(&path_in(&place.dir, &e.name)),
                esc(&e.name)
            ));
        } else {
            rows.push_str(&file_row(&o, e));
        }
    }
    if entries.is_empty() {
        rows.push_str(&format!(r#"<li class="quiet">{}</li>"#, esc(text::CHAT_FOLDER_EMPTY)));
    }
    let mut more = String::new();
    if entries.len() > FILES {
        more.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(&text::chat_more_files(entries.len() - FILES))));
    }
    if o.seen.more {
        more.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(text::CHAT_FOLDER_LONGER)));
    }
    let listed = text::chat_listed_at(&name, &o.seen.at);
    let needs_ok = text::needs_ok(&name);
    let mut lines = vec![listed.as_str()];
    if o.g.asks_first {
        lines.push(&needs_ok);
    }
    Ok(card(
        Kind::Shows,
        &o.title,
        &lines,
        &format!(
            r#"{}{more}{}"#,
            place_form(at, shared.token(), place, &format!(r#"<ul class="files">{rows}</ul>"#)),
            under(at, &o, fetching(shared, place))
        ),
    ))
}

/// One file of the open folder, chosen by name: "Get" stays a button.
pub(super) fn file(shared: &Shared, at: &At, place: &Place, name: &str, all: &[Contact]) -> anyhow::Result<String> {
    let o = match opened(shared, at, place, all)? {
        Ok(o) => o,
        Err(card) => return Ok(card),
    };
    let Some(e) = o.seen.entries.iter().find(|e| e.kind == EntryKind::File && e.name == name) else {
        return folder(shared, at, place, all);
    };
    let inner = format!(
        r#"<ul class="files">{}</ul><div class="replies replies--left"><button class="pill" name="back" value="1">{}</button></div>"#,
        file_row(&o, e),
        esc(text::CHAT_BACK_TO_FOLDER)
    );
    Ok(card(
        Kind::Shows,
        &o.title,
        &[&text::chat_listed_at(&o.c.display_name(), &o.seen.at)],
        &format!("{}{}", place_form(at, shared.token(), place, &inner), under(at, &o, fetching(shared, place))),
    ))
}

/// Several files fit the words: Klopf asks which, among those the list still holds.
pub(super) fn which_file(
    shared: &Shared,
    at: &At,
    place: &Place,
    names: &[String],
    all: &[Contact],
) -> anyhow::Result<String> {
    let o = match opened(shared, at, place, all)? {
        Ok(o) => o,
        Err(card) => return Ok(card),
    };
    let held: BTreeSet<&str> =
        o.seen.entries.iter().filter(|e| e.kind == EntryKind::File).map(|e| e.name.as_str()).collect();
    let buttons: String = names
        .iter()
        .filter(|n| held.contains(n.as_str()))
        .map(|n| {
            format!(
                r#"<button class="pill" name="pick" value="{}"><span><bdi>{}</bdi></span></button>"#,
                esc(n),
                esc(n)
            )
        })
        .collect();
    if buttons.is_empty() {
        return folder(shared, at, place, all);
    }
    Ok(card(
        Kind::Asks,
        &esc(text::CHAT_WHICH_FILE),
        &[text::CHAT_SEVERAL_FILES, text::CHAT_WORDS_FETCH_NOTHING],
        &place_form(at, shared.token(), place, &format!(r#"<div class="shortcuts">{buttons}</div>"#)),
    ))
}

/// The card about one contact.
pub(super) fn about(shared: &Shared, at: &At, intent: Intent, c: &Contact, all: &[Contact]) -> anyhow::Result<String> {
    let (id, name, who) = (&c.device_id, c.display_name(), who_html(c, all));
    let sheet = at.larger(&format!("/contacts/{id}/sheet"));
    Ok(match intent {
        Intent::Contacts => {
            let mut says = vec![text::linked_on(&day(c.verified_at.as_deref().unwrap_or(&c.created_at)), c.verified)];
            if let Some(r) = side::rows(shared)?.iter().find(|r| r.contact.device_id == *id) {
                says.push(reach_words(r));
            }
            card(
                Kind::Shows,
                &who,
                &[&says.join(" · "), text::CHAT_REACHED_HINT, text::CHAT_CONTACT_HINT],
                &leads(&format!("/contacts/{id}"), &text::open_conversation(&name)),
            )
        }
        Intent::Files => shares(shared, at, c)?,
        Intent::AccessHere => card(
            Kind::Shows,
            &esc(&text::chat_here_of(&name)),
            &[text::CHAT_HOLDS_NOW],
            &format!(
                r#"{}<p class="quiet">{}</p>{}"#,
                here(shared, c)?,
                esc(text::CHAT_HERE_CHANGE),
                leads(&sheet, &text::what_may_do(&name))
            ),
        ),
        Intent::AccessThere => card(
            Kind::Shows,
            &esc(&text::chat_there_of(&name)),
            &[text::CHAT_KNOWN_EARLIER],
            &format!("{}{}", there(shared, c)?, there_leads(shared, at, c, "pill pill--primary")?),
        ),
        // The way not said: both, each under its own heading.
        Intent::Access => card(
            Kind::Shows,
            &esc(&text::chat_access_of(&name)),
            &[text::CHAT_ACCESS_WAYS],
            &format!(
                r#"<h4>{}</h4><p class="quiet">{}</p>{}<p class="quiet">{}</p><div class="replies replies--left"><a class="pill" href="{}">{}</a></div><h4>{}</h4><p class="quiet">{}</p>{}{}"#,
                esc(&text::chat_here_of(&name)),
                esc(text::CHAT_HOLDS_NOW),
                here(shared, c)?,
                esc(text::CHAT_HERE_CHANGE),
                esc(&sheet),
                esc(&text::what_may_do(&name)),
                esc(&text::chat_there_of(&name)),
                esc(text::CHAT_KNOWN_EARLIER),
                there(shared, c)?,
                there_leads(shared, at, c, "pill")?,
            ),
        ),
        Intent::Use => chat_use::uses(shared, at, c, all)?,
        Intent::Tasks => chat_use::tasks(shared, at, c, all)?,
        Intent::TheirAgents => chat_agents::theirs(shared, c, all)?,
        Intent::Tool | Intent::Agent | Intent::Pending | Intent::Unread | Intent::MyAgents | Intent::Apps => {
            unreachable!("a card of its own")
        }
    })
}

/// What waits for the person's decision, and where, one row for each place. A proposal is
/// named by its heading, which says who asks; the decision itself stays in that
/// conversation, with its own buttons and its optional check.
fn pending_rows(shared: &Shared, all: &[Contact]) -> anyhow::Result<String> {
    let mut rows = String::new();
    let n = waits(shared)?.count();
    if n > 0 {
        rows.push_str(&format!(
            r##"<li><span>{}</span><span class="replies replies--left"><a class="pill" href="/#waiting">{}</a></span></li>"##,
            esc(&text::chat_waits_klopf(n)),
            esc(text::CHAT_OPEN_KLOPF)
        ));
    }
    for c in all {
        let k = waiting_count(shared, c)?;
        if k > 0 {
            let name = c.display_name();
            let proposals: String = crate::daemon::tasks::waiting(shared)?
                .iter()
                .filter(|w| w.proposal.contact == c.device_id)
                .map(|w| format!(r#"<span class="quiet"><bdi>{}</bdi></span>"#, esc(w.heading().trim_end_matches(':'))))
                .collect();
            rows.push_str(&format!(
                r##"<li><span>{}</span>{proposals}<span class="replies replies--left"><a class="pill" href="/contacts/{}#waiting">{}</a></span></li>"##,
                esc(&text::klopf_waits_in(&name, k)),
                esc(&c.device_id),
                esc(text::CHAT_DECIDE_THERE)
            ));
        }
    }
    Ok(rows)
}

/// What waits for the person's decision, and where. The decisions stay where they are.
fn pending(shared: &Shared, all: &[Contact]) -> anyhow::Result<String> {
    let rows = pending_rows(shared, all)?;
    let title = esc(text::CHAT_PENDING_TITLE);
    // What is unread is no decision: named, with the way to its card.
    let unread = match shared.store.unread()? + super::notes::open_notes(shared)?.iter().map(|o| o.new).sum::<u64>() {
        0 => String::new(),
        n => format!(
            r#"<p class="quiet">{}</p>{}"#,
            esc(&text::chat_also_unread(n)),
            wishes(shared.token(), &[Intent::Unread], None)
        ),
    };
    Ok(if rows.is_empty() {
        card(Kind::Shows, &title, &[text::NOTHING_WAITS], &unread)
    } else {
        card(Kind::Shows, &title, &[text::CHAT_PENDING_HINT], &format!(r#"<ul class="choices">{rows}</ul>{unread}"#))
    })
}

/// A card about a contact, with none named: Klopf asks whose. A button, or the name typed,
/// is the answer.
fn whose(shared: &Shared, intent: Intent, all: &[Contact]) -> anyhow::Result<String> {
    let token = shared.token();
    let everyone: Vec<&Contact> = all.iter().collect();
    Ok(match intent {
        // Those with something waiting first, as the side list has them.
        Intent::Contacts => {
            let rows: String = side::rows(shared)?
                .iter()
                .map(|r| {
                    format!(
                        r#"<li>{}<span class="quiet">{}</span></li>"#,
                        who_link(&r.contact, all, &format!("/contacts/{}", r.contact.device_id)),
                        esc(&reach_words(r))
                    )
                })
                .collect();
            card(
                Kind::Shows,
                &esc(&text::chat_contacts(all.len())),
                &[text::CHAT_CONTACTS_HINT, text::CHAT_REACHED_HINT],
                &format!(r#"<ul class="choices">{rows}</ul>"#),
            )
        }
        Intent::Files => card(
            Kind::Asks,
            &esc(text::CHAT_FILES_TITLE),
            &[text::CHAT_TYPE_NAME],
            &pick(token, intent, &everyone, all),
        ),
        Intent::Access => card(
            Kind::Asks,
            &esc(text::CHAT_ACCESS_TITLE),
            &[text::CHAT_TYPE_NAME, text::CHAT_ACCESS_WAYS],
            &pick(token, intent, &everyone, all),
        ),
        Intent::AccessHere => {
            card(Kind::Asks, &esc(text::CHAT_HERE_TITLE), &[text::CHAT_TYPE_NAME], &pick(token, intent, &everyone, all))
        }
        Intent::AccessThere => card(
            Kind::Asks,
            &esc(text::CHAT_THERE_TITLE),
            &[text::CHAT_TYPE_NAME],
            &pick(token, intent, &everyone, all),
        ),
        Intent::Use => {
            card(Kind::Asks, &esc(text::CHAT_USE_TITLE), &[text::CHAT_TYPE_NAME], &pick(token, intent, &everyone, all))
        }
        Intent::Tasks => card(
            Kind::Asks,
            &esc(text::CHAT_TASKS_TITLE),
            &[text::CHAT_TYPE_NAME],
            &pick(token, intent, &everyone, all),
        ),
        Intent::TheirAgents => card(
            Kind::Asks,
            &esc(text::CHAT_AGENTS_WHOSE),
            &[text::CHAT_TYPE_NAME],
            &pick(token, intent, &everyone, all),
        ),
        Intent::Tool | Intent::Agent | Intent::Pending | Intent::Unread | Intent::MyAgents | Intent::Apps => {
            unreachable!("a card of its own")
        }
    })
}

/// Under a sentence the rules did not understand: first the button that lets a program read
/// this and every sentence from now on ([`chat_lead`]), then, closed, "Understand with …"
/// for this one sentence. Before each click stands what goes where and what it may cost.
/// Nothing where Klopf finds no such program.
fn understand_offer(shared: &Shared, words: &str) -> String {
    let programs: Vec<Program> =
        writers::offered(shared).into_iter().map(|(p, _)| p).filter(|p| understand::reads(*p)).collect();
    if programs.is_empty() {
        return String::new();
    }
    let names: Vec<&str> = programs.iter().map(|p| p.shown()).collect();
    let buttons: String = programs
        .iter()
        .map(|p| {
            format!(
                r#"<button class="pill" name="understand" value="{}">{}</button>"#,
                p.command(),
                esc(&text::chat_understand_with(p.shown()))
            )
        })
        .collect();
    let mut lines = vec![text::chat_understand_sends(&names, words)];
    for p in &programs {
        lines.push(
            match p {
                Program::Claude => text::CHAT_UNDERSTAND_CLAUDE,
                _ => text::CHAT_UNDERSTAND_OPENCODE,
            }
            .to_owned(),
        );
    }
    let untested: Vec<&str> = programs.iter().filter(|p| !p.checked()).map(|p| p.shown()).collect();
    if !untested.is_empty() {
        lines.push(text::write_untested(&untested));
    }
    lines.push(text::CHAT_UNDERSTAND_ONLY_CARD.to_owned());
    let lines: String = lines.iter().map(|l| format!(r#"<p class="quiet">{}</p>"#, esc(l))).collect();
    let token = esc(shared.token());
    let lead: String = programs
        .iter()
        .map(|p| {
            format!(
                r#"<button class="pill{}" name="lead" value="{}">{}</button>"#,
                if p.checked() { " pill--primary" } else { "" },
                p.command(),
                esc(&text::chat_lead_this(p.shown()))
            )
        })
        .collect();
    let what: String = lead_lines(&programs).iter().map(|l| format!(r#"<p class="quiet">{}</p>"#, esc(l))).collect();
    format!(
        r#"<div class="understand"><p>{}</p><form method="post" action="/chat/lead" class="shortcuts"><input type="hidden" name="token" value="{token}"><input type="hidden" name="this" value="1">{lead}</form>{what}<details class="askbox__more"><summary>{}</summary><form method="post" action="/chat" class="shortcuts"><input type="hidden" name="token" value="{token}">{buttons}</form>{lines}</details></div>"#,
        esc(text::CHAT_LEAD_OFFER),
        esc(text::CHAT_UNDERSTAND_ASK),
    )
}

/// What letting a program read every sentence means: what goes where, what never goes, what
/// it may do, what it may cost, and what happens where it fails.
fn lead_lines(programs: &[Program]) -> Vec<String> {
    let names: Vec<&str> = programs.iter().map(|p| p.shown()).collect();
    let mut lines = vec![
        text::chat_lead_what(if let [one] = names[..] { one } else { "The program you choose" }),
        text::CHAT_LEAD_NEVER.to_owned(),
        text::CHAT_LEAD_ONLY.to_owned(),
    ];
    for p in programs {
        lines.push(
            match p {
                Program::Claude => text::CHAT_LEAD_CLAUDE,
                _ => text::CHAT_UNDERSTAND_OPENCODE,
            }
            .to_owned(),
        );
    }
    let untested: Vec<&str> = programs.iter().filter(|p| !p.checked()).map(|p| p.shown()).collect();
    if !untested.is_empty() {
        lines.push(text::write_untested(&untested));
    }
    lines.push(text::chat_lead_fallback(understand::LIMIT.as_secs()));
    lines
}

/// A program reads the sentence: who, until when, and "Stop". Where none reads any more and
/// no answer came, the card says so.
fn reading(shared: &Shared, program: Program) -> String {
    let token = shared.token();
    if shared.writing.now(understand::KEY).is_none() {
        return card(
            Kind::Nothing,
            &esc(&text::chat_reading_lost(program.shown())),
            &[text::CHAT_READ_NEXT],
            &shortcuts(token),
        );
    }
    card(
        Kind::Asks,
        &esc(&text::chat_reading(program.shown())),
        &[&text::chat_reading_limit(understand::LIMIT.as_secs())],
        &format!(
            r##"<form method="post" action="/chat" class="shortcuts"><input type="hidden" name="token" value="{}"><button class="pill" name="stop" value="1">{}</button><a class="pill" href="/chat#last">{}</a></form>"##,
            esc(token),
            esc(text::CHAT_READING_STOP),
            esc(text::CHAT_LOOK_AGAIN),
        ),
    )
}

/// The sentence a program that leads said to the person, marked as the program's: plain
/// text, and nothing in it is a link or a button.
fn says(by: &By) -> String {
    match &by.said {
        Some(said) => format!(
            r#"<p class="quiet">{}</p><blockquote class="program-says"><bdi>{}</bdi></blockquote><p class="quiet">{}</p>"#,
            esc(&text::chat_program_says(by.program.shown())),
            esc(said),
            esc(text::CHAT_PROGRAM_SAYS_HINT)
        ),
        None => String::new(),
    }
}

/// A program that leads named no view: its sentence, where it has one, and the choices
/// Klopf offers by itself.
fn program_said(token: &str, by: &By) -> String {
    card(
        Kind::Nothing,
        &esc(&text::chat_lead_nothing(by.program.shown())),
        &[],
        &format!(
            r#"{}<p class="quiet">{} {}</p>{}"#,
            says(by),
            esc(text::CHAT_NOTHING_HAPPENED),
            esc(text::CHAT_LEAD_NEXT),
            shortcuts(token)
        ),
    )
}

/// The part under the field about a program that leads: that one reads, with "Turn off",
/// or what turning it on means, with a button for each program that can.
fn lead_part(shared: &Shared) -> String {
    let token = shared.token();
    let form = |inner: &str| {
        format!(
            r#"<form method="post" action="/chat/lead" class="askbox__lead"><input type="hidden" name="token" value="{}">{inner}</form>"#,
            esc(token)
        )
    };
    let off = format!(r#"<button class="linklike" name="lead" value="off">{}</button>"#, esc(text::CHAT_LEAD_OFF));
    if let Some(program) = understand::lead_program(shared) {
        return form(&format!(
            r#"<p class="askbox__hint askbox__hint--led">{} {off}</p>"#,
            esc(&text::chat_lead_is_on(program.shown()))
        ));
    }
    if let Some(program) = understand::lead_chosen(shared) {
        return form(&format!(
            r#"<p class="askbox__hint">{} {off}</p>"#,
            esc(&text::chat_lead_missing(program.shown()))
        ));
    }
    let programs: Vec<Program> =
        writers::offered(shared).into_iter().map(|(p, _)| p).filter(|p| understand::reads(*p)).collect();
    if programs.is_empty() {
        return String::new();
    }
    let mut lines = vec![text::CHAT_LEAD_WHY.to_owned()];
    lines.extend(lead_lines(&programs));
    let lines: String = lines.iter().map(|l| format!(r#"<p class="quiet">{}</p>"#, esc(l))).collect();
    let buttons: String = programs
        .iter()
        .map(|p| {
            format!(
                r#"<button class="pill" name="lead" value="{}">{}</button>"#,
                p.command(),
                esc(&text::chat_lead_turn_on(p.shown()))
            )
        })
        .collect();
    format!(
        r#"<details class="askbox__more askbox__leads"><summary>{}</summary>{lines}{}</details>"#,
        esc(text::CHAT_LEAD_SUMMARY),
        form(&format!(r#"<div class="shortcuts">{buttons}</div>"#))
    )
}

/// A program was asked and no card came of it: it failed, or it found no view either. Back
/// to the choices Klopf offers by itself.
fn not_read(token: &str, by: &By) -> String {
    let shown = by.program.shown();
    let (title, line) = match &by.failed {
        Some(why) => (text::chat_read_failed(shown), why.clone()),
        None => (text::chat_read_nothing(shown), text::CHAT_NOTHING_HAPPENED.to_owned()),
    };
    card(
        Kind::Nothing,
        &esc(&title),
        &[],
        &format!("<p>{}</p><p class=\"quiet\">{}</p>{}", esc(&line), esc(text::CHAT_READ_NEXT), shortcuts(token)),
    )
}

/// Why nothing happened, and what the person can do instead. `more` stands under the
/// choices: the button for a program, where there is one.
/// Why Klopf does nothing with the words, and what to do instead.
pub(super) fn reason_words(reason: Reason) -> (&'static str, &'static str) {
    match reason {
        Reason::Unknown => (text::CHAT_UNKNOWN, text::CHAT_UNKNOWN_NEXT),
        Reason::Decides => (text::CHAT_DECIDES, text::CHAT_DECIDES_NEXT),
        Reason::Negated => (text::CHAT_NEGATED, text::CHAT_NEGATED_NEXT),
        Reason::Quoted => (text::CHAT_QUOTED, text::CHAT_QUOTED_NEXT),
    }
}

fn nothing(token: &str, reason: Reason, more: &str) -> String {
    let (what, next) = reason_words(reason);
    card(
        Kind::Nothing,
        &esc(what),
        &[],
        &format!(
            "<p>{}</p><p class=\"quiet\">{}</p>{}{more}",
            esc(text::CHAT_NOTHING_HAPPENED),
            esc(next),
            shortcuts(token)
        ),
    )
}

/// What Klopf shows for the last turn. Where a program's answer chose the card, a line
/// above it says so; under a sentence the rules did not understand stands the button for a
/// program, once.
fn answer(shared: &Shared, turn: &Turn) -> anyhow::Result<String> {
    let token = shared.token();
    // A program that leads read the sentence.
    if let Some(by) = turn.by.as_ref().filter(|by| by.led) {
        let quiet = |says: &str| klopf_bubble(&format!(r#"<p class="quiet">{}</p>"#, esc(says)), "");
        let plain = Turn { by: None, ..turn.clone() };
        // Klopf's rules read it: it belongs to what is open, or the program gave no answer.
        if by.rules {
            let above = by.failed.as_deref().map(|why| quiet(&text::chat_lead_fell(why))).unwrap_or_default();
            let body = match &turn.step {
                // No button for a program under it: one was just asked.
                Step::NotUnderstood(Reason::Unknown) => nothing(token, Reason::Unknown, ""),
                _ => answer(shared, &plain)?,
            };
            return Ok(format!("{above}{body}"));
        }
        match &turn.step {
            Step::NotUnderstood(Reason::Decides) => return answer(shared, &plain),
            Step::NotUnderstood(_) => return Ok(program_said(token, by)),
            Step::Help if by.said.is_some() => {
                return Ok(format!("{}{}", klopf_bubble(&says(by), ""), shows(shared, &Step::Help)?));
            }
            _ => {}
        }
    }
    Ok(match (&turn.step, &turn.by) {
        (Step::Asked(program), _) => reading(shared, *program),
        (Step::NotUnderstood(_), Some(by)) => not_read(token, by),
        (Step::NotUnderstood(Reason::Unknown), None) => {
            let offer = match &turn.said {
                Said::Words(words) => understand_offer(shared, words),
                _ => String::new(),
            };
            nothing(token, Reason::Unknown, &offer)
        }
        (step, Some(by)) => {
            let read_as = match step {
                Step::Help => text::chat_read_as_help(by.program.shown()),
                Step::Show(intent, _) | Step::Choose(intent, _, _) => {
                    text::chat_read_as(by.program.shown(), label(*intent))
                }
                Step::Guide(page, _) => text::chat_read_as(by.program.shown(), &chat_guide::name(*page, None)),
                _ => String::new(),
            };
            let above = klopf_bubble(&format!(r#"<p class="quiet">{}</p>"#, esc(&read_as)), "");
            format!("{above}{}", shows(shared, step)?)
        }
        // "Approve" and "yes" decide nothing. Where a decision waits, the card says where
        // it is made.
        (Step::NotUnderstood(Reason::Decides), None) => {
            let all = contacts(shared)?;
            let rows = pending_rows(shared, &all)?;
            let way = chat_guide::way_of_order(shared, &At::klopf(shared), turn, None, &all)?;
            let more = if rows.is_empty() {
                String::new()
            } else {
                format!(
                    r#"<div class="understand"><p>{}</p><ul class="choices">{rows}</ul></div>"#,
                    esc(text::CHAT_DECIDES_WAITING)
                )
            };
            nothing(token, Reason::Decides, &format!("{way}{more}"))
        }
        (step, None) => shows(shared, step)?,
    })
}

/// What Klopf shows for a step, from what this computer holds now. It asks nobody: the list
/// of a folder is the one that "Open" asked for.
fn shows(shared: &Shared, step: &Step) -> anyhow::Result<String> {
    let token = shared.token();
    let all = contacts(shared)?;
    let find = |id: &String| all.iter().find(|c| c.device_id == *id);
    let at = &At::klopf(shared);
    Ok(match step {
        Step::Asked(program) => reading(shared, *program),
        // Only beside a contact's conversation; here every contact can be asked about.
        Step::Elsewhere(_) => nothing(token, Reason::Unknown, ""),
        Step::NotUnderstood(reason) => nothing(token, *reason, ""),
        Step::Help => {
            let name = all.first().map(|c| c.display_name());
            let examples: String =
                text::chat_examples(name.as_deref()).iter().map(|e| format!("<li>{}</li>", esc(e))).collect();
            card(
                Kind::Shows,
                &esc(text::CHAT_HELP_TITLE),
                &[&match understand::lead_program(shared) {
                    Some(program) => text::chat_help_how_led(program.shown()),
                    None => text::CHAT_HELP_HOW.to_owned(),
                }],
                &format!(
                    r#"<ul class="examples">{examples}</ul><p class="quiet">{}</p>{}"#,
                    esc(text::CHAT_HELP_OR),
                    shortcuts(token)
                ),
            )
        }
        Step::Several(intents, who) => {
            // An agent or a tool: Klopf says the difference in one sentence and offers both.
            let both = intents.contains(&Intent::Agent) && intents.contains(&Intent::Tool);
            let lines: &[&str] = if both { &[text::CHAT_TOOL_OR_AGENT] } else { &[text::CHAT_SEVERAL_WISHES] };
            card(
                Kind::Asks,
                &esc(text::CHAT_WHICH_WISH),
                lines,
                &wishes(token, intents, who.as_ref().and_then(find).map(|c| c.device_id.as_str())),
            )
        }
        // The agent in the making: its cards are made from the agent and the script the
        // portal has.
        Step::Show(Intent::Agent, _) | Step::Agent(_) => chat_agent::show(shared, step, &all)?,
        Step::Switch(to) => chat_agent::switch(shared, to, &all),
        Step::Folder(place) => folder(shared, at, place, &all)?,
        Step::File(place, name) => file(shared, at, place, name, &all)?,
        Step::WhichFile(place, names) => which_file(shared, at, place, names, &all)?,
        Step::Show(Intent::Pending, _) => pending(shared, &all)?,
        Step::Show(Intent::Unread, _) => chat_guide::unread(shared, at, &all)?,
        Step::Show(Intent::MyAgents, _) => chat_agents::mine(shared, at, &all)?,
        Step::Show(Intent::Apps, _) => chat_apps::apps(shared, at, &all, None)?,
        Step::Guide(page, who) => chat_guide::way(at, *page, who.as_deref(), &all),
        Step::Left => card(Kind::Shows, &esc(text::CHAT_LEFT), &[text::CHAT_LEFT_WHAT], &shortcuts(token)),
        Step::Unsure(words, wishes_read, who) => {
            chat_tool::unsure(shared, words, wishes_read, who.as_ref().and_then(find).map(|c| c.device_id.as_str()))
        }
        Step::Show(..) | Step::Choose(..) if all.is_empty() => nobody(),
        // The tool in the making: its cards are made from the draft the portal has.
        Step::Show(Intent::Tool, _) | Step::Change | Step::Review | Step::Sent(_) | Step::Second(_) | Step::Leave => {
            let m = shared.chat.making().unwrap_or_default();
            match (step, m.who.as_ref().and_then(find)) {
                (Step::Leave, c) => chat_tool::leave(shared, c)?,
                // Nobody is chosen, or the contact is one no more.
                (_, None) => chat_tool::describe(shared, &m, &all)?,
                (Step::Change, Some(c)) => chat_tool::change(shared, &m, c, &all)?,
                (Step::Review, Some(c)) => chat_tool::review(shared, c, &all, false)?,
                (Step::Sent(outcome), Some(c)) => chat_tool::sent(shared, c, &all, outcome)?,
                (Step::Second(new), Some(c)) => match find(new) {
                    Some(new) => chat_tool::second(shared, c, new, &all),
                    None => chat_tool::draft(shared, &m, c, &all)?,
                },
                (_, Some(c)) => chat_tool::draft(shared, &m, c, &all)?,
            }
        }
        Step::Show(intent, who) => match who.as_ref().and_then(find) {
            Some(c) => about(shared, at, *intent, c, &all)?,
            None => whose(shared, *intent, &all)?,
        },
        Step::Choose(intent, which, ids) => {
            // Whoever is no contact any more is no choice.
            let mut among: Vec<&Contact> = ids.iter().filter_map(find).collect();
            let (title, line) = match which {
                Which::SameName(name) => (text::chat_which_name(name), text::chat_same_name(name)),
                Which::Several => (text::CHAT_WHOM.to_owned(), text::CHAT_SEVERAL_NAMES.to_owned()),
                Which::Similar(typed) if !among.is_empty() => {
                    (text::chat_nobody_called(typed), text::CHAT_SIMILAR.to_owned())
                }
                Which::Similar(typed) | Which::Nobody(typed) => {
                    among = all.iter().collect();
                    (text::chat_nobody_called(typed), text::CHAT_YOUR_CONTACTS.to_owned())
                }
            };
            if among.is_empty() {
                among = all.iter().collect();
            }
            card(Kind::Asks, &esc(&title), &[&line], &pick(token, *intent, &among, &all))
        }
    })
}

/// An earlier turn's answer: one line that says what Klopf showed. Its links are not kept:
/// what is shown in full is always made from the state of now.
/// The card itself comes back on its button, as it is now.
pub(super) fn earlier(shared: &Shared, at: &At, turn: &Turn) -> String {
    let again = match &turn.step {
        // What is in the making has its own way back, and the list of contacts one contact's card.
        Step::Show(intent, who) if !matches!(intent, Intent::Tool | Intent::Agent) => format!(
            r#" <form method="post" action="{}"><input type="hidden" name="token" value="{}">{}<button class="linklike" name="do" value="{}" aria-label="{}">{}</button></form>"#,
            esc(&at.action),
            esc(shared.token()),
            // Beside a conversation every card is about its contact: no button names one.
            who.as_ref()
                .filter(|_| at.from == "chat")
                .map(|w| format!(r#"<input type="hidden" name="who" value="{}">"#, esc(w)))
                .unwrap_or_default(),
            intent.key(),
            esc(&text::chat_show_now_what(&said_words(shared, turn))),
            esc(text::CHAT_SHOW_NOW)
        ),
        _ => String::new(),
    };
    klopf_bubble(
        &format!(
            r#"<div class="earlier quiet"><span>{} <time datetime="{}">{}</time></span>{again}</div>"#,
            esc(&earlier_line(turn)),
            esc(&turn.at),
            esc(&super::work_ui::time(&turn.at))
        ),
        "",
    )
}

/// The turns: each with what was said and one line, the last with `answer` in full. Where
/// Klopf restarted in between, a line says what it kept.
pub(super) fn stream(shared: &Shared, at: &At, turns: &[Turn], answer: &str) -> String {
    (0..turns.len()).map(|i| turn_html(shared, at, turns, i, answer)).collect()
}

fn turn_html(shared: &Shared, at: &At, turns: &[Turn], i: usize, answer: &str) -> String {
    let t = &turns[i];
    let last = i + 1 == turns.len();
    let mut html = String::new();
    if i == 0 && t.said == Said::Kept {
        html.push_str(&format!(r#"<p class="stream__note">{}</p>"#, esc(text::CHAT_BEFORE_RESTART)));
    }
    if i > 0 && t.said != Said::Kept && turns[i - 1].said == Said::Kept {
        html.push_str(&format!(r#"<p class="stream__note">{}</p>"#, esc(text::CHAT_SINCE_RESTART)));
    }
    html.push_str(&said_bubble(shared, t, last));
    html.push_str(&if last { answer.to_owned() } else { earlier(shared, at, t) });
    html
}

/// The line of an earlier turn: what Klopf showed, and where a program read the sentence,
/// that it did and what came of it.
fn earlier_line(turn: &Turn) -> String {
    let did = earlier_words(&turn.step);
    let Some(by) = &turn.by else { return did };
    let program = by.program.shown();
    match (&by.failed, &turn.step) {
        (Some(why), _) if by.rules => format!("{} {did}", text::chat_lead_fell(why)),
        (Some(why), _) => format!("{why} {}", text::CHAT_NOTHING_HAPPENED),
        (None, _) if by.rules => did,
        (None, Step::NotUnderstood(Reason::Unknown) | Step::Help) if by.said.is_some() => {
            text::chat_earlier_said(program, by.said.as_deref().unwrap_or_default())
        }
        (None, Step::NotUnderstood(Reason::Unknown)) => text::chat_earlier_no_view(program),
        (None, Step::Show(intent, _)) => text::chat_earlier_read_as(program, label(*intent)),
        (None, Step::Guide(page, _)) => text::chat_earlier_read_as(program, &chat_guide::name(*page, None)),
        (None, _) => did,
    }
}

/// What Klopf did for an earlier turn, as a sentence.
fn earlier_words(step: &Step) -> String {
    match step {
        Step::Elsewhere(_) => text::CHAT_ABOUT_SAID_ELSEWHERE.to_owned(),
        Step::Show(intent, _) => text::chat_showed(label(*intent)),
        Step::Guide(page, _) => text::chat_showed_way(&chat_guide::name(*page, None)),
        Step::Choose(..) => text::CHAT_ASKED_WHOM.to_owned(),
        Step::Several(..) => text::CHAT_ASKED_WHICH.to_owned(),
        Step::Help => text::CHAT_SHOWED_HELP.to_owned(),
        Step::Folder(_) => text::CHAT_SHOWED_A_FOLDER.to_owned(),
        Step::File(..) => text::CHAT_SHOWED_FILE.to_owned(),
        Step::WhichFile(..) => text::CHAT_ASKED_WHICH_FILE.to_owned(),
        Step::Asked(program) => text::chat_asked_program(program.shown()),
        Step::Unsure(..) => text::CHAT_ASKED_IF_TOOL.to_owned(),
        Step::Change => text::CHAT_TOOK_CHANGE.to_owned(),
        Step::Review => text::CHAT_SHOWED_REVIEW.to_owned(),
        Step::Sent(Outcome::Went) => text::CHAT_WAS_SENT.to_owned(),
        Step::Sent(_) => text::CHAT_WAS_NOT_SENT.to_owned(),
        Step::Second(_) => text::CHAT_ASKED_SECOND.to_owned(),
        Step::Leave => text::CHAT_ASKED_LEAVE.to_owned(),
        Step::Left => text::CHAT_LEFT.to_owned(),
        Step::Agent(AgentAt::Unsure(..)) => text::CHAT_ASKED_IF_AGENT.to_owned(),
        Step::Agent(AgentAt::Change) => text::CHAT_TOOK_CHANGE.to_owned(),
        Step::Agent(AgentAt::Review) => text::CHAT_SHOWED_SCRIPT.to_owned(),
        Step::Agent(AgentAt::Used(UseOutcome::Used)) => text::CHAT_WAS_USED.to_owned(),
        Step::Agent(AgentAt::Used(_)) => text::CHAT_WAS_NOT_USED.to_owned(),
        Step::Agent(AgentAt::Leave) => text::CHAT_ASKED_LEAVE.to_owned(),
        Step::Agent(AgentAt::Left) => text::CHAT_AGENT_LEFT.to_owned(),
        Step::Switch(_) => text::CHAT_ASKED_SWITCH.to_owned(),
        Step::NotUnderstood(Reason::Decides) => text::CHAT_NO_ORDER.to_owned(),
        Step::NotUnderstood(_) => text::CHAT_NOT_UNDERSTOOD.to_owned(),
    }
}

/// What the person said, as their own bubble.
fn said_bubble(shared: &Shared, turn: &Turn, last: bool) -> String {
    let words = said_words(shared, turn);
    if last {
        format!(r#"<div class="bubble bubble--you" id="last">{}</div>"#, esc(&words))
    } else {
        you_bubble(&words)
    }
}

/// What the person said. Of a turn from before a restart only the card is kept: it is named
/// as its button would be.
fn said_words(shared: &Shared, turn: &Turn) -> String {
    let button = match (&turn.said, &turn.step) {
        (Said::Kept, Step::Show(intent, who)) => Said::Button(*intent, who.clone()),
        (Said::Kept, Step::Folder(place)) => Said::Open(place.clone()),
        (Said::Kept, Step::File(place, file)) => Said::Pick(place.clone(), file.clone()),
        (Said::Kept, Step::Guide(page, who)) => {
            let who = who.as_ref().and_then(|id| shared.store.contact(id).ok().flatten());
            return chat_guide::name(*page, who.as_ref());
        }
        (Said::Kept, Step::Review) => Said::Make(Act::Review),
        (Said::Kept, Step::Sent(_)) => Said::Make(Act::Send(String::new())),
        (Said::Kept, Step::Left) => Said::Make(Act::Leave),
        (Said::Kept, Step::Agent(AgentAt::Review)) => Said::Agent(AgentAct::Review),
        (Said::Kept, Step::Agent(AgentAt::Used(_))) => return text::SCRIPT_USE.to_owned(),
        (Said::Kept, Step::Agent(_)) => Said::Agent(AgentAct::Leave),
        (Said::Kept, _) => return text::CHAT_HELP_TITLE.to_owned(),
        (said, _) => said.clone(),
    };
    said_as(shared, &button)
}

/// What was typed, or the words of the button. A button that named a contact says whom.
fn said_as(shared: &Shared, said: &Said) -> String {
    match said {
        Said::Button(intent, None) => label(*intent).to_owned(),
        Said::Button(intent, Some(id)) => match shared.store.contact(id).ok().flatten() {
            Some(c) => text::chat_did_for(label(*intent), &c.display_name()),
            None => label(*intent).to_owned(),
        },
        Said::Open(place) => match share(shared, place).ok().flatten() {
            Some((_, g)) => text::chat_open_folder(&shown_path(&g.label, &place.dir)),
            None => text::CHAT_OPEN_A_FOLDER.to_owned(),
        },
        Said::Back(_) => text::CHAT_BACK_TO_FOLDER.to_owned(),
        Said::Pick(_, file) => file.clone(),
        Said::Get(_, file) => text::chat_get_said(file),
        Said::Understand(program) => text::chat_understand_with(program.shown()),
        Said::Run { .. } => chat_use::run_words(shared, said),
        Said::MarkRead(marks) => {
            let agents: Vec<&str> = marks.iter().map(|(agent, _)| agent.as_str()).collect();
            text::chat_did_for(text::MARK_AS_READ, &agents.join(", "))
        }
        Said::AppFor { .. } => chat_apps::said_words(shared, said),
        Said::Make(act) => {
            let name = |id: &String| shared.store.contact(id).ok().flatten().map(|c| c.display_name());
            match act {
                Act::Describe { words, who } => match (words.trim(), who.as_ref().and_then(name)) {
                    ("", Some(who)) => text::chat_for(&who),
                    ("", None) => text::CHAT_MAKE_KEEP.to_owned(),
                    (words, Some(who)) => format!("{words} · {}", text::chat_for(&who)),
                    (words, None) => words.to_owned(),
                },
                Act::Take => text::CHAT_UNSURE_YES.to_owned(),
                Act::Write { program, .. } => text::write_with(program.shown()),
                Act::Revise { program, .. } => text::improve_with(program.shown()),
                Act::Anew => text::CHAT_CHANGE_ANEW.to_owned(),
                Act::Stop => text::WRITE_STOP.to_owned(),
                Act::Review => text::CHAT_MAKE_REVIEW.to_owned(),
                Act::Send(_) => match shared.chat.making().and_then(|m| m.who).as_ref().and_then(name) {
                    Some(who) => text::send_to(&who),
                    None => text::SEND.to_owned(),
                },
                Act::Resume => text::CHAT_GO_ON.to_owned(),
                Act::Other(id) => match name(id) {
                    Some(who) => text::chat_second_start(&who),
                    None => text::CHAT_MAKE_TITLE.to_owned(),
                },
                Act::Leave => text::CHAT_LEAVE_TOOL.to_owned(),
            }
        }
        Said::Agent(act) => {
            let name = |id: &String| shared.store.contact(id).ok().flatten().map(|c| c.display_name());
            match act {
                AgentAct::Describe { name, words } | AgentAct::Add { name, words } => {
                    let button =
                        if matches!(act, AgentAct::Add { .. }) { text::ADD_AGENT_BUTTON } else { text::CHAT_MAKE_KEEP };
                    match (name.trim(), words.trim()) {
                        ("", "") => button.to_owned(),
                        (name, "") => format!("{button}: {name}"),
                        ("", words) => words.to_owned(),
                        (name, words) => format!("{button}: {name} · {words}"),
                    }
                }
                AgentAct::View(name) => text::chat_agent_view(name),
                AgentAct::New => text::CHAT_AGENT_ANOTHER.to_owned(),
                AgentAct::Take => text::CHAT_AGENT_UNSURE_YES.to_owned(),
                AgentAct::Write { program, .. } => text::write_with(program.shown()),
                AgentAct::Revise { program, .. } => text::improve_with(program.shown()),
                AgentAct::Anew => text::CHAT_AGENT_ANEW.to_owned(),
                AgentAct::Stop => text::WRITE_STOP.to_owned(),
                AgentAct::Review => text::CHAT_AGENT_REVIEW.to_owned(),
                AgentAct::Use { .. } => text::SCRIPT_USE.to_owned(),
                AgentAct::Show { contact, .. } => text::script_show_to(&name(contact).unwrap_or_default()),
                AgentAct::Hide { contact, .. } => text::chat_agent_hide_from(&name(contact).unwrap_or_default()),
                AgentAct::Resume => text::CHAT_AGENT_GO_ON.to_owned(),
                AgentAct::Other => text::CHAT_SWITCH_AGENT.to_owned(),
                AgentAct::Leave => text::CHAT_AGENT_LEAVE.to_owned(),
            }
        }
        Said::Words(words) => words.clone(),
        Said::Help => text::FIRST_LOOK.to_owned(),
        Said::Kept => String::new(),
    }
}

/// Klopf's conversation after something was asked or pressed here: it stands at the answer.
pub(super) fn page(shared: &Shared) -> anyhow::Result<Page> {
    // The person is back from a full view they opened from a card.
    shared.chat.came_back();
    super::ui::home_after_turn(shared)
}

/// What the person asked, as Klopf's conversation at `/` shows it ([`super::klopf_ui`]).
pub(super) struct Asked {
    /// The turns with when they were said, oldest first. The last has its answer in full.
    pub(super) turns: Vec<(DateTime<Local>, String)>,
    /// What stands under the conversation: the field, and what goes with it.
    pub(super) foot: String,
    /// Whether the page may follow what changes. It may not while the person reads the whole
    /// of a draft or a script they are about to send or use, unless a program writes it.
    pub(super) live: bool,
}

/// What Klopf offers while nothing was asked yet.
pub(super) fn welcome(shared: &Shared) -> String {
    card(Kind::Welcome, &esc(text::CHAT_QUESTION), &[text::CHAT_GREETING], &shortcuts(shared.token()))
}

pub(super) fn asked(shared: &Shared) -> anyhow::Result<Asked> {
    let token = shared.token();
    let turns: Vec<Turn> = shared.chat.turns();
    let lead = understand::lead_program(shared);
    let mut said = vec![];
    if let Some(last) = turns.last() {
        let answer = answer(shared, last)?;
        for (i, t) in turns.iter().enumerate() {
            let at = local(&t.at).unwrap_or_else(Local::now);
            said.push((at, turn_html(shared, &At::klopf(shared), &turns, i, &answer)));
        }
    }

    // The question field: a form of its own, with its own button and its own words.
    let mut foot = format!(
        r#"<form method="post" action="/chat" class="askbox__row"><input type="hidden" name="token" value="{token}"><label class="visually-hidden" for="ask-text">{field}</label><input class="askbox__text" id="ask-text" name="q" maxlength="{max}" placeholder="{placeholder}" autocomplete="off" enterkeyhint="go"><button class="pill pill--primary">{ask}</button></form><p class="askbox__hint">{hint}</p>"#,
        token = esc(token),
        field = esc(text::CHAT_FIELD),
        max = chat::MAX_WORDS,
        placeholder = esc(text::CHAT_PLACEHOLDER),
        ask = esc(text::CHAT_ASK),
        hint = esc(&match lead {
            Some(program) => text::chat_field_hint_led(program.shown()),
            None => text::CHAT_FIELD_HINT.to_owned(),
        }),
    );
    // The card under a sentence nobody understood has the same choice, in full.
    let offered = lead.is_none() && understand::lead_chosen(shared).is_none() && shared.chat.open_words().is_some();
    if !offered {
        foot.push_str(&lead_part(shared));
    }
    // A tool in the making stays one click away while the conversation is about something else.
    foot.push_str(&chat_tool::go_on(shared, &contacts(shared)?)?);
    foot.push_str(&chat_agent::go_on(shared)?);
    // What goes with the field, in one row. Each opens under it.
    let shown = if turns.is_empty() {
        String::new()
    } else {
        format!(
            r#"<details class="askbox__more" id="chat-shortcuts"><summary>{}</summary>{}</details>"#,
            esc(text::CHAT_SHORTCUTS),
            shortcuts(token)
        )
    };
    let clear = if turns.is_empty() {
        String::new()
    } else {
        format!(
            r#"<form method="post" action="/chat/clear" class="askbox__clear"><input type="hidden" name="token" value="{}"><button class="linklike">{}</button></form>"#,
            esc(token),
            esc(text::CHAT_CLEAR)
        )
    };
    foot.push_str(&format!(
        r#"<div class="askbox__foot">{shown}<details class="askbox__more" id="chat-more"><summary>{}</summary><p class="quiet">{}</p><p class="quiet">{}</p><p class="quiet">{}</p><p class="quiet">{}</p></details>{clear}</div>"#,
        esc(text::CHAT_MORE),
        esc(&match lead {
            Some(program) => text::chat_private_led(program.shown()),
            None => text::CHAT_PRIVATE.to_owned(),
        }),
        esc(text::CHAT_TWO_BUTTONS),
        esc(text::CHAT_PAGES),
        esc(text::CHAT_KEPT),
    ));
    let live = match turns.last().map(|t| &t.step) {
        Some(Step::Review) => match making_contact(shared)? {
            Some(c) => shared.writing.now(&c.device_id).is_some() || not_heard(shared, &c)?,
            None => false,
        },
        Some(Step::Agent(AgentAt::Review)) => chat_agent::follows(shared)?,
        _ => true,
    };
    Ok(Asked { turns: said, foot, live })
}
