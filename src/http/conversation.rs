//! The conversation with one contact (SPEC-UI, U1): everything that happened, oldest first,
//! with what waits for the person at the end.
//!
//! Three voices, never mixed: Klopf's bubbles (white, with the Klopf mark) say what Klopf
//! knows from approved data; the other side's own words (a purpose, what their program
//! printed) sit in a tinted bubble under "Ben wrote"; the person's decisions sit on the
//! right. A reply button is always under a bubble of Klopf's, never under their words.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    response::Response,
};
use chrono::{DateTime, Duration, Local, NaiveDate};

use super::{
    html::{Nav, Page, esc, form, linked},
    side::{KLOPF_ICON, Mark},
    text,
    ui::render,
};
use crate::{
    daemon::{Shared, approvals::Changes, checks},
    store::{Contact, ContactState, PERSON, ReceiptDirection, TaskState},
};

/// How many days a conversation shows before "Earlier".
pub const DAYS: i64 = 7;
/// Lines of a program's output shown before "Show all".
const OUTPUT_LINES: usize = 4;

/// What the page shows beyond the stream.
#[derive(Debug, Clone, Default)]
pub struct View {
    /// How many days back.
    pub days: Option<i64>,
    /// A step of the guided approval of a task: the approval, the step, the choice of step 2.
    pub step: Option<(i64, u8, Option<Changes>)>,
    /// The proposal whose check was clicked, and why none started.
    pub check: Option<(i64, Option<String>)>,
    /// The decision just made: the label of the button and Klopf's sentence.
    pub done: Option<(String, String)>,
    /// A step of unlocking a locked contact.
    pub unlock: Option<Unlock>,
    /// The file the paper clip points to, as `label/path`, for the note field.
    pub attach: Option<String>,
    /// The contact's agent the note goes to; none is the person (SPEC-UI, U9).
    pub to: Option<String>,
    /// The words of a note that was not sent, back in the field.
    pub draft: Option<String>,
    /// Why the note was not sent.
    pub notice: Option<String>,
    /// Of the two fields under the conversation, the private one shows: "Ask Klopf about
    /// …" (CHAT-SPEC, C7). The person chose it, or just asked there.
    pub ask: bool,
}

/// The steps of unlocking (SPEC-UI 11), in the query: nothing is stored before "Yes, unlock".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlock {
    /// "Unlock Tom" with tasks that may run again: "One thing first."
    Ask,
    /// "Keep it locked".
    Kept,
}

/// The tasks that may run again after unlocking: their names and last days.
pub(super) fn open_tasks(shared: &Shared, c: &Contact) -> anyhow::Result<Vec<(String, String)>> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    Ok(shared
        .store
        .tasks(Some(&c.device_id))?
        .into_iter()
        .filter(|t| t.state == crate::store::TaskState::Active && t.ends_at > now)
        .map(|t| (t.name.clone(), local(&t.ends_at).map(|d| d.format("%-d %B").to_string()).unwrap_or_default()))
        .collect())
}

#[derive(serde::Deserialize, Default)]
pub struct Params {
    days: Option<i64>,
    approval: Option<i64>,
    step: Option<u8>,
    changes: Option<String>,
    unlock: Option<String>,
    attach: Option<String>,
    to: Option<String>,
    /// The private field shows: "Ask Klopf about …".
    klopf: Option<String>,
}

pub(super) async fn conversation_get(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Query(q): Query<Params>,
) -> Response {
    let step = match (q.approval, q.step) {
        (Some(a), Some(s)) if (1..=3).contains(&s) => Some((a, s, q.changes.as_deref().and_then(Changes::parse))),
        _ => None,
    };
    let unlock = match q.unlock.as_deref() {
        Some("ask") => Some(Unlock::Ask),
        Some("kept") => Some(Unlock::Kept),
        _ => None,
    };
    let attach = q.attach.filter(|a| a.split_once('/').is_some_and(|(l, p)| !l.is_empty() && !p.is_empty()));
    let to = q.to.filter(|a| crate::store::valid_agent_name(a));
    let ask = q.klopf.is_some();
    render(&shared, page(&shared, &id, View { days: q.days, step, unlock, attach, to, ask, ..Default::default() }))
}

/// The kind of thing that happened: its mark has a shape and an icon, never only a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// They looked or read: round, blue.
    Look,
    /// They changed something: square, orange.
    Change,
    /// They deleted something: square, orange, with the warning sign.
    Delete,
    /// Klopf refused: square, pink.
    Refused,
    /// The person did it: round, ink.
    You,
    /// Something else that happened.
    Note,
}

impl Kind {
    pub(super) fn html(self) -> String {
        let (class, icon) = match self {
            Kind::Look => (
                "kind",
                r#"<path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#,
            ),
            Kind::Change => ("kind kind--change", r#"<path d="M4 20h4L19 9l-4-4L4 16z"/>"#),
            Kind::Delete => ("kind kind--change", r#"<path d="M12 4 2 20h20z"/><path d="M12 10v4M12 17v.5"/>"#),
            Kind::Refused => ("kind kind--refused", r#"<path d="M6 6l12 12M18 6 6 18"/>"#),
            Kind::You => ("kind kind--you", r#"<path d="M5 12l5 5 9-10"/>"#),
            Kind::Note => ("kind kind--note", r#"<circle cx="12" cy="12" r="3"/>"#),
        };
        format!(r#"<span class="{class}" aria-hidden="true"><svg class="icon" viewBox="0 0 24 24">{icon}</svg></span>"#)
    }
}

/// A sentence that starts with a tool's sign: the kind it names, and the rest.
fn split_sign(sentence: &str) -> (Option<Kind>, &str) {
    for (sign, kind) in [("🔍", Kind::Look), ("✏️", Kind::Change), ("⚠️", Kind::Delete)] {
        if let Some(rest) = sentence.strip_prefix(sign) {
            return (Some(kind), rest.trim_start());
        }
    }
    (None, sentence)
}

/// One thing that happened.
struct Item {
    at: DateTime<Local>,
    html: String,
    /// The plain line for the side list, where the markup has none to take.
    line: Option<String>,
    /// A look: its sentence. Several in a row with the same one fold into the last.
    look: Option<String>,
}

impl Item {
    fn new(at: DateTime<Local>, html: String) -> Item {
        Item { at, html, line: None, look: None }
    }
}

/// From how many equal looks in a row the earlier ones fold.
const SAME_LOOKS: usize = 3;

/// The items of the stream, with a line for each day. Equal looks in a row, such as a program
/// that reads the disk every minute, show once: the last, with the earlier ones folded above.
fn stream_of(items: &[Item], today: NaiveDate) -> String {
    let mut out = String::new();
    let mut last_day: Option<NaiveDate> = None;
    let mut i = 0;
    while i < items.len() {
        let day = items[i].at.date_naive();
        if last_day != Some(day) {
            out.push_str(&day_line(day, today));
            last_day = Some(day);
        }
        let same = match &items[i].look {
            Some(look) => {
                items[i..].iter().take_while(|n| n.look.as_ref() == Some(look) && n.at.date_naive() == day).count()
            }
            None => 1,
        };
        if same >= SAME_LOOKS {
            let earlier: String = items[i..i + same - 1].iter().map(|n| n.html.as_str()).collect();
            out.push_str(&format!(
                r#"<details class="again" id="again-{at}"><summary>{says}</summary>{earlier}</details>"#,
                at = items[i].at.timestamp_millis(),
                says = esc(&text::same_before(same - 1)),
            ));
            i += same - 1;
        }
        out.push_str(&items[i].html);
        i += 1;
    }
    out
}

pub(super) fn local(t: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(t).ok().map(|t| t.with_timezone(&Local))
}

pub(super) fn event(kind: Kind, sentence: &str, at: DateTime<Local>, below: &str) -> String {
    format!(
        r#"<div class="event">{kind}<span class="event__text">{sentence}</span><span class="time">{time}</span></div>{below}"#,
        kind = kind.html(),
        time = at.format("%H:%M"),
    )
}

/// The other side's own words, under "Ben wrote". `face` is the avatar's HTML, from
/// [`super::side::face`].
/// "Did not work" above the words of an answer that says so, or nothing.
pub(super) fn failed_mark(failed: bool) -> String {
    if failed {
        format!(r#"<span class="state bad failed-mark">{}</span>"#, esc(text::DID_NOT_WORK))
    } else {
        String::new()
    }
}

pub(super) fn their_bubble(who_line: &str, body: &str, face: &str) -> String {
    format!(
        r#"<div class="msg msg--them"><span class="avatar avatar--s" aria-hidden="true">{face}</span><div class="bubble bubble--them"><span class="bubble__who">{who_line}</span>{body}</div></div>"#,
        who_line = esc(who_line),
    )
}

/// Words one of the person's own agents wants to send: on the person's side, but plain, so
/// they never pass for the person's own words or the other side's.
pub(super) fn own_agent_bubble(agent: &str, body: &str) -> String {
    format!(
        r#"<div class="bubble bubble--agent"><span class="bubble__who">{who}</span>{body}</div>"#,
        who = esc(&text::your_agent_wrote(agent)),
    )
}

/// Klopf's bubble.
pub(super) fn klopf_bubble(inner: &str, extra_class: &str) -> String {
    format!(r#"<div class="msg">{KLOPF_ICON}<div class="bubble{extra_class}">{inner}</div></div>"#)
}

/// The person's bubble: the label of the button they pressed.
pub(super) fn you_bubble(label: &str) -> String {
    format!(r#"<div class="bubble bubble--you">{}</div>"#, esc(label))
}

/// The person's bubble at a step of the guided approval, which the next link scrolls to.
fn you_bubble_at(label: &str, id: &str) -> String {
    format!(r#"<div class="bubble bubble--you" id="{}">{}</div>"#, esc(id), esc(label))
}

/// What a program printed: the other side's words, cut to a few lines. One line more than that
/// is shown too: a button that hides a single line saves nothing.
fn output_bubble(said: &str, output: &str, initial: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    let cut = if lines.len() > OUTPUT_LINES + 1 { OUTPUT_LINES } else { lines.len() };
    let rest = if lines.len() > cut {
        format!(
            r#"<details class="more"><summary>{}</summary><pre class="code output">{}</pre></details>"#,
            esc(&text::show_more_lines(lines.len() - cut)),
            esc(&lines[cut..].join("\n"))
        )
    } else {
        String::new()
    };
    let shown = lines[..cut].join("\n");
    their_bubble(said, &format!(r#"<pre class="code output">{}</pre>{rest}"#, esc(&shown)), initial)
}

pub(super) fn day_line(day: NaiveDate, today: NaiveDate) -> String {
    let words = if day == today {
        text::TODAY.to_owned()
    } else if Some(day) == today.pred_opt() {
        text::YESTERDAY.to_owned()
    } else {
        day.format("%A, %-d %B").to_string()
    };
    format!(r#"<h2 class="day">{}</h2>"#, esc(&words))
}

/// The things that happened with a contact since a time, oldest first. `to` is the agent the
/// note field writes to.
fn history(shared: &Shared, c: &Contact, since: &str, to: Option<&str>) -> anyhow::Result<Vec<Item>> {
    items(shared, c, since, false, to)
}

/// The conversation's items from `since`, oldest first. With `newest`, each source gives only
/// its newest item, and a note only its line: enough for the side list's last line.
fn items(shared: &Shared, c: &Contact, since: &str, newest: bool, to: Option<&str>) -> anyhow::Result<Vec<Item>> {
    let who = c.display_name();
    let initial = super::side::face(c);
    let mut items: Vec<Item> = vec![];
    let mut agents: Vec<String> = vec![crate::tasks::DIAGNOSE_AGENT.to_owned()];
    let tasks = shared.store.tasks(Some(&c.device_id))?;
    agents.extend(tasks.iter().map(|t| t.agent.clone()));

    for agent in &agents {
        let lines = if newest {
            super::tasks_api::timeline_newest(shared, agent, &c.device_id, since)?.into_iter().collect()
        } else {
            super::tasks_api::timeline_since(shared, agent, &c.device_id, since)?
        };
        for line in lines {
            let e = &line.entry;
            if e.at.as_str() < since {
                continue;
            }
            let Some(at) = local(&e.at) else { continue };
            if e.kind == "call" {
                // A call that waits is a decision at the end, not something that happened.
                if e.state.as_deref() == Some("waiting") {
                    continue;
                }
                // Their Klopf asks by itself what they may run here: nothing anyone did. The
                // records keep it.
                if e.op == crate::tasks::toolbox::HELP {
                    continue;
                }
                let answer = e.answer.as_deref().and_then(crate::tasks::call::CallAnswer::of);
                let (sign, rest) = split_sign(&line.sentence);
                let kind = match answer.as_ref().and_then(|a| a.error.as_deref()) {
                    Some("refused_by_customer") => Kind::You,
                    Some("failed") | None => sign.unwrap_or(Kind::Note),
                    Some(_) if answer.as_ref().is_some_and(|a| a.ended_while_running()) => sign.unwrap_or(Kind::Note),
                    Some(_) => Kind::Refused,
                };
                let output = answer
                    .and_then(|a| a.output)
                    .filter(|o| !o.trim().is_empty())
                    .map(|o| output_bubble(&text::program_said(&who), &o, &initial))
                    .unwrap_or_default();
                let look = (kind == Kind::Look).then(|| rest.to_owned());
                items.push(Item { look, ..Item::new(at, event(kind, &esc(rest), at, &output)) });
            } else {
                // The end of a task has a bubble of its own. A lock is told once, by the
                // diagnosis line; each open task's record keeps its own copy.
                if matches!(e.kind.as_str(), "ended" | "contact_locked" | "contact_unlocked") {
                    continue;
                }
                let kind = match e.kind.as_str() {
                    "proposed" | "given_back" => Kind::Note,
                    _ => Kind::You,
                };
                items.push(Item::new(at, event(kind, &esc(&line.sentence), at, "")));
            }
        }
    }

    for a in shared.store.decided_reads(&c.device_id, since)? {
        let Some(at) = local(a.decided_at.as_deref().unwrap_or(&a.deadline)) else { continue };
        let (kind, sentence) = match a.state.as_str() {
            "allowed" => (Kind::You, text::read_allowed(&who, &a.path)),
            "declined" => (Kind::You, text::read_declined(&who, &a.path)),
            _ => (Kind::Note, text::read_expired(&who, &a.path)),
        };
        items.push(Item::new(at, event(kind, &esc(&sentence), at, "")));
    }

    // Oldest first, so that receipts of one second keep their order.
    for r in shared
        .store
        .receipts(ReceiptDirection::Issued, Some(&c.device_id), if newest { 1 } else { 500 })?
        .into_iter()
        .rev()
    {
        if r.created_at.as_str() < since {
            continue;
        }
        let Some(at) = local(&r.created_at) else { continue };
        let label = shared.store.given_grant(&r.grant_id)?.map(|g| g.label).unwrap_or_default();
        let file = r.path.rsplit('/').next().unwrap_or(&r.path);
        let sentence = format!(
            r#"{}. <a href="/receipts/{}">{}</a>"#,
            esc(&text::served_sentence(&who, file, text::folder_or_gone(&label))),
            esc(&r.id),
            esc(text::RECEIPT_SAVED)
        );
        items.push(Item::new(at, event(Kind::Look, &sentence, at, "")));
    }

    for t in tasks.iter().filter(|t| t.state == TaskState::Ended) {
        let Some(ended) = t.ended_at.as_deref().filter(|e| *e >= since) else { continue };
        let Some(at) = local(ended) else { continue };
        let inner = format!(
            r#"<p><strong>{title}</strong> {record}</p><div class="replies replies--left"><a class="pill" href="/tasks/{agent}">{open}</a><a class="pill pill--lock" href="/tasks/{agent}/export" download="{agent}.json">{export}</a></div>"#,
            title = esc(&text::task_ended(&who, &t.name, t.ended_by.as_deref().unwrap_or(""))),
            record = esc(text::RECORD_HOLDS),
            agent = esc(&t.agent),
            open = esc(text::OPEN_RECORD),
            export = esc(text::EXPORT_RECORD),
        );
        items.push(Item::new(at, klopf_bubble(&inner, "")));
    }

    // The person's own work on the contact's computer (SPEC-UI, U7).
    let mut work = work_items(shared, c, since, &initial)?;
    work.sort_by_key(|i| i.at);
    if newest {
        items.extend(work.pop());
    } else {
        items.extend(work);
    }

    if newest {
        if let Some(m) = shared.store.last_person_note(&c.device_id, since)?
            && let Some(at) = local(&m.created_at)
        {
            items.push(Item { line: Some(m.text), ..Item::new(at, String::new()) });
        }
    } else {
        for n in super::notes::history(shared, c, since, to)? {
            items.push(Item { line: Some(n.line), ..Item::new(n.at, n.html) });
        }
    }

    items.sort_by_key(|i| i.at);
    Ok(items)
}

/// What the person asked and did on the contact's computer, and what came of it, since
/// `since`. Asking what the person may do there is quiet.
fn work_items(shared: &Shared, c: &Contact, since: &str, initial: &str) -> anyhow::Result<Vec<Item>> {
    use crate::{
        daemon::work::{self, Asked, CallOutcome, Outcome},
        tasks::proposal::state,
    };
    let who = c.display_name();
    let mut out = vec![];
    let requests = work::requests(shared, &c.device_id)?;
    // What each thing does, in its own sentence, also of those that are gone.
    let mut labels: std::collections::HashMap<String, String> = Default::default();
    let told = work::toolbox(shared, &c.device_id)?.map(|(_, tools)| tools).unwrap_or_default();
    for t in told.iter().chain(requests.iter().flat_map(|r| match &r.asked {
        Asked::Propose(p) => p.tools.as_slice(),
        _ => &[],
    })) {
        let label = t.sentence(&Default::default()).trim_end_matches('.').to_owned();
        labels.insert(t.name.clone(), label);
    }
    for r in requests {
        let asked = match &r.asked {
            Asked::Propose(p) => match &p.task {
                Some(t) => (text::you_asked_task(&who, &t.name, t.days.unwrap_or(1)), Some(t.name.clone())),
                None => {
                    let named = |names: Vec<&str>| {
                        let says = |n: &str| labels.get(n).cloned().unwrap_or_else(|| n.to_owned());
                        names.into_iter().map(says).collect::<Vec<_>>().join("; ")
                    };
                    let new = named(p.tools.iter().map(|t| t.name.as_str()).collect());
                    let gone = named(p.remove.iter().map(String::as_str).collect());
                    (text::you_asked_things(&who, &new, &gone), None)
                }
            },
            Asked::Change(t) => (text::you_asked_change(&who, &t.name), Some(t.name.clone())),
            Asked::End(name) => (text::you_asked_end(name), None),
            Asked::Toolbox => continue,
        };
        if r.message.created_at.as_str() >= since
            && let Some(at) = local(&r.message.created_at)
        {
            out.push(Item::new(at, event(Kind::You, &esc(&asked.0), at, "")));
        }
        let (kind, sentence, when) = match &r.outcome {
            None => continue,
            Some(Outcome::NotDelivered { .. }) => {
                (Kind::Refused, text::not_delivered(&who), r.message.created_at.clone())
            }
            Some(Outcome::Answered { answer, at, .. }) => {
                let sentence = match answer.state.as_str() {
                    state::APPROVED | state::DONE if matches!(r.asked, Asked::End(_)) => continue,
                    // Given back: it works at once, and the line above says it.
                    state::APPROVED if r.gives_back() => continue,
                    state::APPROVED | state::DONE => match (&asked.1, answer.ends_at.as_deref()) {
                        (Some(name), Some(ends)) => text::they_approved_until(
                            &who,
                            name,
                            &local(ends).map(|t| t.format("%-d %B").to_string()).unwrap_or_default(),
                        ),
                        _ => match &r.asked {
                            Asked::Propose(p) if !p.tools.is_empty() => text::they_approved_things(&who, p.tools.len()),
                            _ => text::they_approved(&who),
                        },
                    },
                    state::DECLINED => text::they_declined(&who),
                    state::EXPIRED => text::work_refusal(crate::tasks::proposal::code::EXPIRED, None, &who),
                    _ => text::klopf_refused_it(
                        &who,
                        &text::work_refusal(
                            answer.error.as_deref().unwrap_or_default(),
                            answer.reason.as_deref(),
                            &who,
                        ),
                    ),
                };
                let kind = if answer.state == state::REFUSED { Kind::Refused } else { Kind::Note };
                (kind, sentence, at.clone())
            }
        };
        if when.as_str() >= since
            && let Some(at) = local(&when)
        {
            out.push(Item::new(at, event(kind, &esc(&sentence), at, "")));
        }
    }

    let calls = work::calls(shared, &c.device_id)?;
    if calls.iter().all(|k| k.sent_at.as_str() < since) {
        return Ok(out);
    }
    let tools = work::known_tools(shared, &c.device_id)?;
    let tasks = work::tasks(shared, &c.device_id)?;
    let looks = work::looks(shared, &c.device_id)?.unwrap_or_default();
    for call in calls.iter().filter(|k| k.sent_at.as_str() >= since) {
        if call.op == crate::tasks::toolbox::HELP {
            continue;
        }
        let Some(at) = local(&call.sent_at) else { continue };
        let mut values = call.values.clone();
        if let Some(op) = tasks
            .iter()
            .find(|t| t.agent.as_deref() == Some(&call.agent))
            .and_then(|t| t.ops.iter().find(|o| o.tool == call.op))
        {
            for (k, v) in &op.fix {
                values.insert(k.clone(), v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()));
            }
        }
        let (sign, label) = match (tools.get(&call.op), looks.iter().find(|l| l.op == call.op)) {
            (Some(t), _) if call.agent != crate::tasks::DIAGNOSE_AGENT => (t.kind, t.sentence(&values)),
            (_, Some(l)) => {
                let label = crate::tasks::toolbox::pieces(&l.label)
                    .map(|parts| {
                        parts
                            .iter()
                            .map(|p| match p {
                                crate::tasks::toolbox::Piece::Text(t) => (*t).to_owned(),
                                crate::tasks::toolbox::Piece::Slot(s) => {
                                    values.get(*s).cloned().unwrap_or_else(|| format!("‹{s}›"))
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_else(|| l.label.clone());
                (
                    if l.kind == "read" {
                        crate::tasks::toolbox::Kind::Read
                    } else {
                        crate::tasks::toolbox::Kind::Change
                    },
                    label,
                )
            }
            _ => (crate::tasks::toolbox::Kind::Read, call.op.clone()),
        };
        let did = text::you_did(&who, label.trim_end_matches('.'));
        let (kind, result, output) = match &call.outcome {
            None => (Kind::You, text::sent_at(&at.format("%H:%M").to_string(), &who), None),
            Some(CallOutcome::NotDelivered { .. }) => (Kind::Refused, text::not_delivered(&who), None),
            Some(CallOutcome::Answered(a)) => {
                let kind = match (a.ok, a.error.as_deref()) {
                    (true, _) | (false, Some("failed")) => match sign {
                        crate::tasks::toolbox::Kind::Read => Kind::Look,
                        crate::tasks::toolbox::Kind::Change => Kind::Change,
                        crate::tasks::toolbox::Kind::Delete => Kind::Delete,
                    },
                    _ => Kind::Refused,
                };
                (kind, text::work_call_result(a, &who), a.output.clone().filter(|o| !o.trim().is_empty()))
            }
        };
        let below = output.map(|o| output_bubble(&text::computer_said(&who), &o, initial)).unwrap_or_default();
        let says = format!("{did} {result}");
        let look = (kind == Kind::Look).then(|| says.clone());
        out.push(Item { look, ..Item::new(at, event(kind, &esc(&says), at, &below)) });
    }
    Ok(out)
}

/// The last thing that happened with a contact, as one plain sentence, for the side list.
pub fn last_line(shared: &Shared, c: &Contact) -> anyhow::Result<Option<String>> {
    let since = (Local::now() - Duration::days(DAYS)).with_timezone(&chrono::Utc);
    let since = since.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let line = items(shared, c, &since, true, None)?.pop().and_then(line_of);
    // The quick way must say what the whole conversation says; every test checks it.
    #[cfg(debug_assertions)]
    {
        let full = history(shared, c, &since, None)?.pop().and_then(line_of);
        // Something may have arrived between the two: then the quick way says it now as well.
        if line != full {
            let again = items(shared, c, &since, true, None)?.pop().and_then(line_of);
            let full = history(shared, c, &since, None)?.pop().and_then(line_of);
            debug_assert_eq!(again, full, "the side list's last line differs from the conversation's");
        }
    }
    Ok(line)
}

/// An item's sentence, without its markup.
fn line_of(item: Item) -> Option<String> {
    if item.line.is_some() {
        return item.line;
    }
    let text = item.html.split(r#"<span class="event__text">"#).nth(1).or_else(|| item.html.split("<strong>").nth(1));
    text.map(|t| {
        let t = t.split("</span>").next().unwrap_or(t).split("</strong>").next().unwrap_or(t);
        let plain = t.split(r#". <a "#).next().unwrap_or(t);
        html_unescape(&strip_tags(plain))
    })
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

fn html_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// A form with one button that sends its own label, so that the answer can show it.
pub(super) fn reply(action: &str, token: &str, label: &str, class: &str, back: &str, extra: &[(&str, &str)]) -> String {
    let mut fields = format!(r#"<input type="hidden" name="back" value="{}">"#, esc(back));
    for (k, v) in extra {
        fields.push_str(&format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(k), esc(v)));
    }
    form(
        action,
        token,
        &format!(
            r#"{fields}<button class="pill {class}" name="label" value="{label}">{label}</button>"#,
            label = esc(label)
        ),
    )
}

/// The decisions that wait in this conversation, at its end.
fn decisions(shared: &Shared, c: &Contact, view: &View) -> anyhow::Result<(u64, String)> {
    let token = shared.token();
    let who = c.display_name();
    let initial = super::side::face(c);
    let back = format!("/contacts/{}", c.device_id);
    let mut n = 0;
    let mut out = String::new();

    // Reads of a file that asks first.
    for w in crate::daemon::approvals::waiting(shared)?.into_iter().filter(|w| w.approval.contact == c.device_id) {
        n += 1;
        let seq = w.approval.seq;
        let file = &w.approval.path;
        let inner = format!(
            r#"<h3>{title}</h3><div class="filecard"><span class="filecard__icon" aria-hidden="true"><svg class="icon" viewBox="0 0 24 24"><path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4"/></svg></span><span><span class="filecard__name">{file}</span><br><span class="filecard__meta">{meta}</span></span></div>"#,
            title = esc(&text::read_asks(&who)),
            file = esc(file),
            meta = esc(&text::in_your_folder(&w.label)),
        );
        out.push_str(&klopf_bubble(&inner, ""));
        out.push_str(&format!(
            r#"<div class="replies">{}{}</div>"#,
            reply(&format!("/approvals/{seq}/allow"), token, text::ALLOW_ONCE, "pill--primary", &back, &[]),
            reply(&format!("/approvals/{seq}/decline"), token, text::DECLINE, "", &back, &[]),
        ));
    }

    // Proposals: a task (guided), a change of a task, or tools alone.
    for w in crate::daemon::tasks::waiting(shared)?.into_iter().filter(|w| w.proposal.contact == c.device_id) {
        n += 1;
        let seq = w.approval.seq;
        if let Some(p) = w.purpose() {
            out.push_str(&their_bubble(&text::they_wrote(&who), &format!("<p>{}</p>", esc(&p)), &initial));
        }
        if w.asks_changes() {
            let step = view.step.filter(|(a, ..)| *a == seq);
            out.push_str(&guided(shared, c, &w, step, token, &back, &super::check_ui::part(shared, c, &w, view)?)?);
        } else if w.proposal.is_amendment() {
            let mut lines = String::new();
            // A tool the change brings says below how it runs; an operation of any other
            // tool says it itself.
            let brought = |name: &str| w.tools.iter().any(|t| t.name == name && t.change != "same");
            for o in w.ops.iter().filter(|o| o.change != "same") {
                let runs = if brought(&o.tool) { String::new() } else { runs_html(&op_run(shared, c, &w, o)?, &[]) };
                lines.push_str(&mark_line(&o.sentence, &runs));
            }
            for t in w.tools.iter().filter(|t| t.change != "same") {
                lines.push_str(&tool_line(shared, c, t)?);
            }
            let inner = format!(
                r#"<h3>{title}</h3><div class="new"><span class="new__label">{new}</span><ul class="lines">{lines}</ul></div><p class="quiet">{rest}</p>"#,
                title = esc(&w.heading()),
                new = esc(text::NEW_LABEL),
                rest = esc(text::EVERYTHING_ELSE_STAYS),
            );
            out.push_str(&klopf_bubble(&inner, ""));
            if let Some(r) = w.responsibility() {
                out.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&r)), " bubble--warn"));
            }
            out.push_str(&super::check_ui::part(shared, c, &w, view)?);
            out.push_str(&format!(
                r#"<div class="replies">{}{}</div>"#,
                reply(&format!("/approvals/{seq}/allow"), token, text::APPROVE_CHANGE, "pill--primary", &back, &[]),
                reply(&format!("/approvals/{seq}/decline"), token, text::DECLINE, "", &back, &[]),
            ));
        } else {
            let mut lines = String::new();
            for t in &w.tools {
                lines.push_str(&tool_line(shared, c, t)?);
            }
            out.push_str(&klopf_bubble(
                &format!(r#"<h3>{}</h3><ul class="lines">{lines}</ul>"#, esc(&w.heading())),
                "",
            ));
            if let Some(r) = w.responsibility() {
                out.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&r)), " bubble--warn"));
            }
            out.push_str(&super::check_ui::part(shared, c, &w, view)?);
            out.push_str(&looks_choice(&who, &w));
            out.push_str(&format!(
                r#"<div class="replies">{}{}</div>"#,
                approve_form(seq, token, text::APPROVE, &back, &[]),
                reply(&format!("/approvals/{seq}/decline"), token, text::DECLINE, "", &back, &[]),
            ));
        }
    }

    // Calls under "ask me each time".
    for v in
        crate::daemon::task_agents::waiting_call_views(shared)?.into_iter().filter(|v| v.call.contact == c.device_id)
    {
        n += 1;
        let seq = v.call.approval;
        let (_, label) = split_sign(&v.op.sentence);
        let values: String = v
            .values
            .iter()
            .map(|(k, val)| format!(r#"<div class="kv"><dt>{}</dt><dd><code>{}</code></dd></div>"#, esc(k), esc(val)))
            .collect();
        let values = if values.is_empty() { String::new() } else { format!("<dl>{values}</dl>") };
        let inner = format!(
            r#"<h3>{title}</h3><p class="quiet">{task}</p>{values}"#,
            title = esc(&text::ready_to(&who, label)),
            task = esc(&text::in_the_task(&v.task_name)),
        );
        out.push_str(&klopf_bubble(&inner, ""));
        out.push_str(&format!(
            r#"<div class="replies">{}{}</div>"#,
            reply(&format!("/approvals/{seq}/allow"), token, text::RUN, "pill--primary", &back, &[]),
            reply(&format!("/approvals/{seq}/decline"), token, text::REFUSE, "", &back, &[]),
        ));
    }

    // Messages and asks held for your OK: the words first, then Klopf's question.
    for h in super::asks::held_items(shared)?.into_iter().filter(|h| h.contact == c.device_id) {
        n += 1;
        let base = format!("/waiting/{}/{}", h.kind, h.seq);
        let incoming = h.kind == "message_in";
        let own = if incoming { h.to.as_str() } else { h.from.as_str() };
        if !h.text.is_empty() {
            let body = format!("{}<p>{}</p>", failed_mark(h.failed), linked(&h.text));
            out.push_str(&if incoming {
                their_bubble(&text::they_wrote(&who), &body, &initial)
            } else {
                own_agent_bubble(own, &body)
            });
        }
        if let Some(f) = &h.file {
            out.push_str(&own_agent_bubble(
                own,
                &match &f.text {
                    Some(t) => format!(
                        r#"<p>{}</p><pre class="code held-file" tabindex="0">{}</pre>"#,
                        esc(&text::held_file(&f.name)),
                        esc(t)
                    ),
                    None => format!("<p>{}</p>", esc(&text::held_other_file(&f.name, f.size))),
                },
            ));
        }
        let (question, go, go_label) = match h.kind.as_str() {
            "message_in" => (text::held_in_waits(&who, own), "pass", text::PASS_ON),
            "ask" => (text::held_ask_waits(own, &who), "send", text::SEND),
            _ => (text::held_out_waits(own, &who), "send", text::SEND),
        };
        out.push_str(&klopf_bubble(&format!("<h3>{}</h3>", esc(&question)), ""));
        out.push_str(&format!(
            r#"<div class="replies">{}{}</div>"#,
            reply(&format!("{base}/{go}"), token, go_label, "pill--primary", &back, &[]),
            reply(&format!("{base}/discard"), token, text::DISCARD, "", &back, &[]),
        ));
    }

    // Asks for a folder from them.
    for a in shared.store.open_asks()?.into_iter().filter(|a| a.contact == c.device_id) {
        n += 1;
        // Asked by the person, in a note that stands above: the folders window is the answer.
        if a.own_agent == PERSON {
            out.push_str(&klopf_bubble(&format!("<h3>{}</h3>", esc(&text::asks_you_for_folder(&who))), ""));
            out.push_str(&format!(
                r#"<div class="replies"><a class="pill pill--primary" href="{back}/folders?mode=share">{}</a>{}</div>"#,
                esc(text::CHOOSE_A_FOLDER),
                reply(&format!("/waiting/incoming/{}/dismiss", a.seq), token, text::NOT_NOW, "", &back, &[]),
            ));
            continue;
        }
        if !a.note.is_empty() {
            out.push_str(&their_bubble(&text::they_wrote(&who), &format!("<p>{}</p>", esc(&a.note)), &initial));
        }
        let share = format!(
            "/contacts/{}/share?agent={}&to={}",
            esc(&c.device_id),
            esc(&super::ui::url_encode(&a.own_agent)),
            esc(&super::ui::url_encode(&a.peer_agent))
        );
        out.push_str(&klopf_bubble(&format!("<h3>{}</h3>", esc(&text::asks_for_folder(&who, &a.own_agent))), ""));
        out.push_str(&format!(
            r#"<div class="replies"><a class="pill pill--primary" href="{share}">{}</a>{}</div>"#,
            esc(text::SHARE_A_FOLDER),
            reply(&format!("/waiting/incoming/{}/dismiss", a.seq), token, text::DISMISS, "", &back, &[]),
        ));
    }
    Ok((n, out))
}

/// "Ben may look at this at any time", ticked: the choice that goes with "Approve" when the
/// proposal brings new things that only look and no task of it uses. Never for one that
/// changes or deletes. The box belongs to the form of "Approve" by its id.
fn looks_choice(who: &str, w: &crate::daemon::tasks::WaitingProposal) -> String {
    if w.looks.is_empty() {
        return String::new();
    }
    let others = w.tools.iter().any(|t| t.change != "same" && !w.looks.contains(&t.name));
    format!(
        r#"<label class="tick looks-choice"><input type="checkbox" name="looks" value="1" form="approve-{}" checked> <span>{}</span></label>"#,
        w.approval.seq,
        esc(&text::may_look_any_time(who, w.looks.len(), others)),
    )
}

/// The form of "Approve" for a proposal, with the id that [`looks_choice`] names.
fn approve_form(seq: i64, token: &str, label: &str, back: &str, extra: &[(&str, &str)]) -> String {
    let form = reply(&format!("/approvals/{seq}/allow"), token, label, "pill--primary", back, extra);
    form.replacen("<form ", &format!(r#"<form id="approve-{seq}" "#), 1)
}

/// How many decisions wait in a contact's conversation.
pub(super) fn waiting_count(shared: &Shared, c: &Contact) -> anyhow::Result<u64> {
    Ok(decisions(shared, c, &View::default())?.0)
}

/// How a thing runs, under its sentence: "runs:" and the command, then one line for each
/// value a caller may pass. The sentence and its sign are the other side's words; this is what
/// the computer would start. Each argument stands by itself, and a character nobody can see
/// is written as its number, so that none hides a part of the command.
pub(super) fn runs_html(run: &[String], params: &[String]) -> String {
    let mut out = String::new();
    if !run.is_empty() {
        let args: Vec<String> = run
            .iter()
            .map(|arg| {
                let mut shown = String::with_capacity(arg.len());
                for ch in arg.chars() {
                    if checks::unseen(ch) { shown.extend(ch.escape_unicode()) } else { shown.push(ch) }
                }
                format!("<code>{}</code>", esc(&shown))
            })
            .collect();
        out.push_str(&format!(r#"<span class="runs">{} {}</span>"#, esc(text::RUNS), args.join(" ")));
    }
    for p in params {
        out.push_str(&format!(r#"<span class="runs">{}</span>"#, esc(p)));
    }
    out
}

/// How the tool of an operation runs: as the proposal brings it, else as it was approved.
fn op_run(
    shared: &Shared,
    c: &Contact,
    w: &crate::daemon::tasks::WaitingProposal,
    o: &crate::daemon::tasks::ProposedOp,
) -> anyhow::Result<Vec<String>> {
    if let Some(t) = w.tools.iter().find(|t| t.name == o.tool && t.change != "remove") {
        return Ok(t.run.clone());
    }
    Ok(shared.store.approved_tool(&c.device_id, &o.tool)?.map(|t| t.tool.run).unwrap_or_default())
}

/// One line with its mark: an operation of a task, or "New:" for a change. `below` is how it
/// runs; an operation that goes away shows none.
fn mark_line(sentence: &str, below: &str) -> String {
    // A removed operation comes as "No longer: ✏️ …": the mark goes first, the words stay.
    let no_longer = text::remove_op("");
    let (removed, sentence) = match sentence.strip_prefix(&no_longer) {
        Some(rest) => (true, rest),
        None => (false, sentence),
    };
    let (kind, rest) = split_sign(sentence);
    let words = if removed { text::remove_op(rest) } else { rest.to_owned() };
    let below = if removed { "" } else { below };
    format!(r#"<li class="line">{}<span>{}{below}</span></li>"#, kind.unwrap_or(Kind::Note).html(), esc(&words))
}

/// A tool of a proposal: its sentence, what comes with its program, the program to show, and
/// how it runs. A tool that goes away shows no command: nothing of it will run.
fn tool_line(shared: &Shared, c: &Contact, t: &crate::daemon::tasks::ProposedTool) -> anyhow::Result<String> {
    let (kind, rest) = split_sign(&t.sentence);
    let mut below = String::new();
    if let Some(p) = t.program.as_ref().filter(|p| p.state != "same") {
        let mut summary = p.summary.clone();
        if !p.uses.is_empty() {
            summary = format!("{summary} · {}", text::uses_words(&p.uses));
        }
        below.push_str(&format!(r#"<span class="quiet">{}</span>"#, esc(&summary)));
        below.push_str(&program(shared, c, &t.name, &p.sha256)?);
    }
    if let Some(u) = &t.used_by {
        below.push_str(&format!(r#" <span class="quiet">{}</span>"#, esc(u)));
    }
    let runs = if t.change == "remove" { String::new() } else { runs_html(&t.run, &t.params) };
    Ok(format!(
        r#"<li class="line">{}<span>{}{}{runs}</span></li>"#,
        kind.unwrap_or(Kind::Note).html(),
        esc(rest),
        if below.is_empty() { String::new() } else { format!("<br>{below}") }
    ))
}

/// "Show the program", folded: the whole text, or its changed lines marked.
fn program(shared: &Shared, c: &Contact, tool: &str, sha256: &str) -> anyhow::Result<String> {
    Ok(match super::waiting_ui::program_html(shared, &c.device_id, tool, sha256)? {
        Some(body) => format!(
            r#"<details class="program"><summary>{}</summary><pre class="code">{body}</pre></details>"#,
            esc(text::SHOW_PROGRAM)
        ),
        None => String::new(),
    })
}

/// The guided approval of a task (SPEC-UI 04): three steps, each a page load, and nothing
/// stored before the POST of the last. `check` stands between what the task may do and the
/// question that follows it.
fn guided(
    shared: &Shared,
    c: &Contact,
    w: &crate::daemon::tasks::WaitingProposal,
    step: Option<(i64, u8, Option<Changes>)>,
    token: &str,
    back: &str,
    check: &str,
) -> anyhow::Result<String> {
    let who = c.display_name();
    let seq = w.approval.seq;
    let task = w.proposal.body.task.clone().unwrap_or_default();
    let days = task.days.unwrap_or(1);
    let count = |kind: Kind| w.ops.iter().filter(|o| split_sign(&o.sentence).0 == Some(kind)).count();
    let (changes_count, deletes_count) = (count(Kind::Change), count(Kind::Delete));
    let new_programs =
        w.tools.iter().filter(|t| t.program.as_ref().is_some_and(|p| p.state == "new" || p.state == "changed")).count();
    let ends = (Local::now() + Duration::days(days as i64)).format("%A, %-d %B").to_string();
    let link = |s: u8, changes: Option<&str>| {
        let mut href = format!("{back}?approval={seq}&step={s}");
        if let Some(ch) = changes {
            href.push_str(&format!("&changes={ch}"));
        }
        format!("{href}#approval-{seq}-{s}")
    };
    let mut out = String::new();

    // Step 1: who, for how long, and what it means.
    let mut chips = String::new();
    if changes_count > 0 || deletes_count == 0 {
        let says = text::changes_things(changes_count);
        chips.push_str(&format!(r#"<span class="chip chip--change">{}</span>"#, esc(&says)));
    }
    if deletes_count > 0 {
        let says = text::deletes_things(deletes_count);
        chips.push_str(&format!(r#"<span class="chip chip--delete">{}</span>"#, esc(&says)));
    }
    if new_programs > 0 {
        chips.push_str(&format!(r#"<span class="chip">{}</span>"#, esc(&text::brings_programs(new_programs))));
    }
    chips.push_str(&format!(r#"<span class="chip">{}</span>"#, esc(&text::ends_on(&ends))));
    out.push_str(&klopf_bubble(
        &format!(
            r#"<h3 id="approval-{seq}">{title}</h3><p class="quiet">{name}</p><div class="chips">{chips}</div>"#,
            title = esc(&text::would_like_to_work(&who, days)),
            name = esc(&text::task_called(&task.name)),
        ),
        "",
    ));
    let (n, changes) = match step {
        Some((_, n, changes)) => (n, changes),
        None => (1, None),
    };
    if n == 1 {
        out.push_str(&format!(
            r#"<div class="replies"><a class="pill pill--primary" href="{more}">{more_label}</a><a class="pill" href="{back}">{not_now}</a></div>"#,
            more = esc(&link(2, None)),
            more_label = esc(text::TELL_ME_MORE),
            back = esc(back),
            not_now = esc(text::NOT_NOW),
        ));
        return Ok(out);
    }

    // Step 2: each thing it may do with how it runs, and how changes run.
    out.push_str(&you_bubble_at(text::TELL_ME_MORE, &format!("approval-{seq}-2")));
    let mut lines = String::new();
    for o in &w.ops {
        lines.push_str(&mark_line(&o.sentence, &runs_html(&op_run(shared, c, w, o)?, &[])));
    }
    // A tool the proposal brings that no operation of the task uses is approved with it: it
    // is listed apart, since the task does not hold it.
    let used = |name: &str| w.ops.iter().any(|o| o.tool == name);
    let apart = |t: &crate::daemon::tasks::ProposedTool| t.change != "same" && !used(&t.name);
    let mut beside = String::new();
    for t in w.tools.iter().filter(|t| apart(t)) {
        beside.push_str(&tool_line(shared, c, t)?);
    }
    let mut programs = String::new();
    for t in w.tools.iter().filter(|t| !apart(t) && t.program.as_ref().is_some_and(|p| p.state != "same")) {
        let Some(p) = t.program.as_ref() else { continue };
        let mut summary = p.summary.clone();
        if !p.uses.is_empty() {
            summary = format!("{summary} · {}", text::uses_words(&p.uses));
        }
        programs.push_str(&format!(
            r#"<li class="line">{}<span>{} <span class="quiet">{}</span>{}</span></li>"#,
            split_sign(&t.sentence).0.unwrap_or(Kind::Note).html(),
            esc(&text::program_of(&t.name)),
            esc(&summary),
            program(shared, c, &t.name, &p.sha256)?,
        ));
    }
    let mut may = format!(r#"<p>{}</p><ul class="lines">{lines}{programs}</ul>"#, esc(&text::may_do(&who)));
    if !beside.is_empty() {
        may.push_str(&format!(r#"<p>{}</p><ul class="lines">{beside}</ul>"#, esc(&text::tools_beside_task(&who))));
    }
    // A task that only looks has no changes to ask about: the decision comes at once. Should
    // a change of it bring one later, that one asks each time.
    let only_looks = changes_count + deletes_count == 0;
    let question = if only_looks {
        String::new()
    } else {
        format!("<p><strong>{}</strong></p>", esc(&text::changes_question(&who)))
    };
    if check.is_empty() {
        out.push_str(&klopf_bubble(&format!("{may}{question}"), ""));
    } else {
        out.push_str(&klopf_bubble(&may, ""));
        out.push_str(check);
        if !only_looks {
            out.push_str(&klopf_bubble(&question, ""));
        }
    }
    let changes = if only_looks { Some(Changes::Ask) } else { changes.filter(|_| n == 3) };
    let Some(changes) = changes else {
        out.push_str(&format!(
            r#"<div class="replies"><a class="pill pill--primary" href="{ask}">{ask_label}</a><a class="pill" href="{now}">{now_label}</a></div>"#,
            ask = esc(&link(3, Some("ask"))),
            ask_label = esc(text::ASK_EACH_TIME),
            now = esc(&link(3, Some("now"))),
            now_label = esc(text::RUN_RIGHT_AWAY),
        ));
        return Ok(out);
    };

    // Step 3: the one sentence before the decision, then the decision.
    let (choice, value) = match changes {
        Changes::Ask => (text::ASK_EACH_TIME, "ask"),
        Changes::Now => (text::RUN_RIGHT_AWAY, "now"),
    };
    if !only_looks {
        out.push_str(&you_bubble_at(choice, &format!("approval-{seq}-3")));
    }
    if new_programs > 0 {
        out.push_str(&klopf_bubble(
            &format!("<p>{}</p>", esc(&text::one_thing_before(&who, new_programs))),
            " bubble--warn",
        ));
    }
    out.push_str(&looks_choice(&who, w));
    out.push_str(&format!(
        r#"<div class="replies">{}{}</div>"#,
        approve_form(seq, token, &text::approve_for(days), back, &[("changes", value)]),
        reply(&format!("/approvals/{seq}/decline"), token, text::DECLINE, "", back, &[]),
    ));
    Ok(out)
}

/// The head of a conversation: the name, one line of facts, the lock, and the way to the sheet.
pub(super) fn head(shared: &Shared, c: &Contact, back: &str) -> anyhow::Result<String> {
    let who = c.display_name();
    let reach = shared.store.reach()?.remove(&c.device_id).unwrap_or_default();
    let mut facts: Vec<String> = vec![];
    if let Some(l) = c.device_label.as_deref().filter(|l| !l.trim().is_empty()) {
        facts.push(format!("<bdi>{}</bdi>", esc(l)));
    }
    facts.push(esc(if c.verified { text::CHECKED_WITH_PIN } else { text::NOT_CHECKED_WITH_PIN }));
    if let Some(words) = Mark::of(c, &reach).words(Local::now().date_naive()) {
        facts.push(esc(&words));
    }
    let token = shared.token();
    // Locked: the banner under the head says so, and unlocking is asked in the stream.
    let lock = if c.locked {
        String::new()
    } else {
        reply(
            &format!("/contacts/{}/lock", c.device_id),
            token,
            &text::lock_label(&who),
            "pill--lock",
            back,
            &[("page", "conversation")],
        )
    };
    let work = work_link(shared, c, "pill")?;
    Ok(format!(
        r#"<header class="head"><div class="head__top"><div class="head__who"><span class="avatar" aria-hidden="true">{initial}</span><div><h1 class="head__name"><bdi>{name}</bdi></h1><span class="head__sub">{facts}</span></div></div><div class="head__actions">{work}<a class="pill" href="/contacts/{id}/folders">{share}</a><a class="pill" href="/contacts/{id}/sheet">{sheet}</a>{lock}</div></div></header>"#,
        initial = super::side::face(c),
        name = esc(&who),
        facts = facts.join(" · "),
        id = esc(&c.device_id),
        sheet = esc(&text::what_may_do(&who)),
        share = esc(text::FOLDERS),
    ))
}

/// "Work on Anna's computer": the person's own work there (SPEC-UI, U7), once the contact lets
/// the person propose. Who proposed there before keeps the way in: the page says why it does
/// not work now.
pub(super) fn work_link(shared: &Shared, c: &Contact, class: &str) -> anyhow::Result<String> {
    work_link_from(shared, c, class, None)
}

/// As [`work_link`], from a card: `from` says where the person comes from, so that the
/// page can show the way back (CHAT-SPEC, C7).
pub(super) fn work_link_from(shared: &Shared, c: &Contact, class: &str, from: Option<&str>) -> anyhow::Result<String> {
    let way_in =
        crate::daemon::work::may_work(shared, c)? || shared.store.wrote_to(&c.device_id, crate::tasks::TASKS_AGENT)?;
    if c.locked || !way_in {
        return Ok(String::new());
    }
    let says = text::work_on(&c.display_name());
    let from = from.map(|f| format!("?from={}", esc(f))).unwrap_or_default();
    Ok(format!(r#"<a class="{class}" href="/contacts/{}/work{from}">{}</a>"#, esc(&c.device_id), esc(&says)))
}

/// The conversation with one contact.
pub fn page(shared: &Shared, id: &str, view: View) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let Some(c) = shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted) else {
        // Who is a contact no more is asked about no more.
        shared.asides.forget(id);
        return super::ui::contact_page(shared, id, Default::default());
    };
    let back = format!("/contacts/{}", c.device_id);
    let days = view.days.unwrap_or(DAYS).clamp(1, 3650);
    let today = Local::now().date_naive();
    let since_day = today - Duration::days(days - 1);
    let since = since_day
        .and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).single())
        .map(|t| t.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();

    // Showing the conversation is reading its notes.
    super::notes::mark_seen(shared, &c)?;
    let mut stream = String::new();
    if c.created_at.as_str() < since.as_str() {
        stream.push_str(&format!(
            r#"<a class="earlier" href="{back}?days={more}">{earlier}</a>"#,
            more = days + 30,
            earlier = esc(text::EARLIER),
        ));
    }
    stream.push_str(&stream_of(&history(shared, &c, &since, view.to.as_deref())?, today));
    if let Some((label, sentence)) = &view.done {
        stream.push_str(&format!(
            r#"<div id="answer" class="waiting" data-start="here">{}{}</div>"#,
            you_bubble(label),
            klopf_bubble(&format!("<p>{}</p>", esc(sentence)), "")
        ));
    }
    if c.locked && view.done.is_none() {
        stream.push_str(&unlock_steps(shared, &c, view.unlock)?);
    }
    let (mut n, mut waiting) = decisions(shared, &c, &view)?;
    let (files, offers) = super::notes::decisions(shared, &c)?;
    n += files;
    waiting.push_str(&offers);
    if n > 0 {
        stream.push_str(&format!(r#"<div id="waiting" class="waiting" data-start="here">{waiting}</div>"#));
    }
    let pill = if n > 0 {
        format!(r##"<a class="waits" href="#waiting">{}</a>"##, esc(&text::decisions_wait_below(n)))
    } else {
        format!(r#"<p class="waits waits--none">{}</p>"#, esc(text::NOTHING_WAITS))
    };
    let banner = if c.locked {
        format!(
            r#"<p class="locked-banner" role="status"><span class="locked-banner__mark" aria-hidden="true"></span><span><strong>{}</strong> {}</span></p>"#,
            esc(&text::locked_banner(&c.display_name())),
            esc(text::LOCKED_BANNER_REST)
        )
    } else {
        String::new()
    };
    // Two fields, one showing at a time: a note for the contact, or a question for Klopf
    // that goes to nobody. The answer to a decision made here is about the conversation.
    let ask = view.ask && view.done.is_none() && view.notice.is_none();
    let field = if c.locked { String::new() } else { super::notes::field(shared, &c, &view)? };
    let body = format!(
        r#"{head}{banner}<div class="stream">{pill}{stream}</div>{field}<p class="foot-link" data-start="end"><a href="/tasks#contact-{id}">{records}</a></p>"#,
        head = head(shared, &c, &back)?,
        field = super::chat_about::modes(shared, &c, ask, &field)?,
        id = esc(&c.device_id),
        records = esc(text::RECORD_OF_EACH_TASK),
    );
    let checking = view.step.is_some_and(|(a, ..)| shared.writing.now(&checks::key(&c.device_id, a)).is_some());
    let url = match (view.step, view.days) {
        (Some((a, s, ch)), _) => {
            let ch = ch.map(|c| if c == Changes::Ask { "&changes=ask" } else { "&changes=now" }).unwrap_or("");
            format!("{back}?approval={a}&step={s}{ch}")
        }
        (None, Some(d)) => format!("{back}?days={d}"),
        (None, None) => match view.unlock {
            Some(Unlock::Ask) => format!("{back}?unlock=ask"),
            Some(Unlock::Kept) => format!("{back}?unlock=kept"),
            // The private part shows: the address says so, and where the last question is.
            None if ask => {
                let url = super::notes::field_url(&back, view.attach.as_deref(), view.to.as_deref());
                let and = if url.contains('?') { '&' } else { '?' };
                format!("{url}{and}klopf=1{}", super::chat_about::place(shared, &c))
            }
            None => super::notes::field_url(
                &back,
                view.attach.as_deref().filter(|_| view.notice.is_none()),
                view.to.as_deref(),
            ),
        },
    };
    Ok(Page {
        nav: Nav::None,
        kind: "conversation",
        url: match &view.check {
            Some((seq, _)) => format!("{url}#check-{seq}"),
            None => url,
        },
        // A step of the guided approval or of unlocking is not pulled from under the person,
        // unless they wait there for a check.
        live: ((view.step.is_none() || checking) && view.unlock.is_none()).then_some(rev),
        side: true,
        body,
    })
}

/// "Do you want to let Tom work again?" and its two steps. "Unlock Tom" asks first only when
/// a task may run again.
fn unlock_steps(shared: &Shared, c: &Contact, step: Option<Unlock>) -> anyhow::Result<String> {
    let token = shared.token();
    let name = c.display_name();
    let back = format!("/contacts/{}", c.device_id);
    let tasks = open_tasks(shared, c)?;
    let unlock_label = text::unlock_label(&name);
    let mut s = format!(
        r#"<div id="unlock">{}</div>"#,
        klopf_bubble(
            &format!("<h3>{}</h3><p class=\"quiet\">{}</p>", esc(&text::let_work_again(&name)), esc(text::LOCK_NO_END)),
            ""
        )
    );
    let unlock_now = |label: &str| {
        reply(
            &format!("/contacts/{}/unlock", c.device_id),
            token,
            label,
            "pill--primary",
            &back,
            &[("page", "conversation")],
        )
    };
    match step {
        Some(Unlock::Kept) => {
            s.push_str(&you_bubble(text::KEEP_IT_LOCKED));
            s.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&text::stays_locked(&name))), ""));
        }
        Some(Unlock::Ask) if !tasks.is_empty() => {
            s.push_str(&you_bubble(&unlock_label));
            s.push_str(&klopf_bubble(
                &format!(
                    "<h3>{}</h3><p>{}</p>",
                    esc(text::ONE_THING_FIRST),
                    esc(&text::still_has_tasks(&name, &tasks))
                ),
                " bubble--warn",
            ));
            s.push_str(&format!(
                r##"<div class="replies">{}<a class="pill" href="{back}?unlock=kept#unlock">{}</a></div>"##,
                unlock_now(text::YES_UNLOCK),
                esc(text::NO_KEEP_LOCKED),
            ));
        }
        _ => {
            let first = if tasks.is_empty() {
                unlock_now(&unlock_label)
            } else {
                format!(r##"<a class="pill pill--primary" href="{back}?unlock=ask#unlock">{}</a>"##, esc(&unlock_label))
            };
            s.push_str(&format!(
                r##"<div class="replies">{first}<a class="pill" href="{back}?unlock=kept#unlock">{}</a></div>"##,
                esc(text::KEEP_IT_LOCKED),
            ));
        }
    }
    Ok(s)
}

/// The confirmation after a decision in a conversation: Klopf's one sentence.
pub fn confirmation(c: &Contact, d: &super::receipts::Decision) -> String {
    let who = c.display_name();
    match (d.kind.as_str(), d.state.as_str()) {
        (_, "declined") => text::APPROVAL_DECLINED.to_owned(),
        ("read", _) => text::ALLOWED_ONCE.to_owned(),
        ("call", _) => text::CALL_RUNS_HERE.to_owned(),
        ("amendment", _) => text::CHANGE_APPROVED.to_owned(),
        (_, _) => match d.ends_at.as_deref().and_then(local) {
            Some(end) => text::task_approved(&who, &end.format("%A, %-d %B").to_string()),
            None => text::TOOLS_APPROVED.to_owned(),
        },
    }
}
