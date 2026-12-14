//! The person's own work on a contact's computer (SPEC-UI, U7): what the person asked there,
//! the tasks the contact approved, the things the person may do, the calls and their
//! answers, and the draft of what goes there next.
//!
//! Nothing here is stored apart: it is read from what the person sent from the person's
//! mailbox and what came back, so that it always agrees with the messages. Only the draft
//! is kept, in the settings, until it is sent.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{
    Shared,
    messages::By,
    tasks::{OperatorError, Sent},
};
use crate::{
    store::{Contact, Message, PERSON},
    tasks::{
        DIAGNOSE_AGENT, TASKS_AGENT,
        call::{CallAnswer, OpHelp},
        proposal::{self, Answer, Incoming, OpSpec, TaskPart, ToolsProposal, state},
        toolbox::Tool,
    },
};

/// What the person asked a contact's Klopf for.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// New things to do, a task, or both.
    Propose(ToolsProposal),
    /// A task's new list of things, and more days.
    Change(TaskPart),
    /// The end of a task.
    End(String),
    /// The things the person may do there.
    Toolbox,
}

/// What came of a request: an answer, or the message never arrived.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// `seq`: the answer's place among all that arrived here.
    Answered {
        answer: Answer,
        at: String,
        seq: i64,
    },
    NotDelivered {
        error: String,
    },
}

/// One request the person sent to a contact's `tasks`.
#[derive(Debug, Clone)]
pub struct Request {
    pub message: Message,
    pub asked: Asked,
    pub outcome: Option<Outcome>,
}

impl Request {
    pub fn approved(&self) -> Option<&Answer> {
        match &self.outcome {
            Some(Outcome::Answered { answer, .. })
                if answer.state == state::APPROVED || answer.state == state::DONE =>
            {
                Some(answer)
            }
            _ => None,
        }
    }
}

/// The requests the person sent to `contact`'s `tasks`, oldest first.
pub fn requests(shared: &Shared, contact: &str) -> Result<Vec<Request>> {
    let mut out = vec![];
    for m in shared.store.person_requests(contact, TASKS_AGENT)? {
        let asked = match proposal::parse(&m.text) {
            Ok(Incoming::Propose(p)) => Asked::Propose(p),
            Ok(Incoming::Amend(p)) => match p.task {
                Some(t) => Asked::Change(t),
                None => continue,
            },
            Ok(Incoming::End(name)) => Asked::End(name),
            Ok(Incoming::Tools) => Asked::Toolbox,
            Err(_) => continue,
        };
        let outcome = outcome_of(shared, &m)?;
        out.push(Request { message: m, asked, outcome });
    }
    Ok(out)
}

fn outcome_of(shared: &Shared, m: &Message) -> Result<Option<Outcome>> {
    if let Some(a) = shared.store.answer_to(&m.contact, &m.id)?
        && let Some(answer) = Answer::of(&a.text)
    {
        return Ok(Some(Outcome::Answered { answer, at: a.created_at, seq: a.seq }));
    }
    if m.state == "rejected" || m.state == "expired" {
        return Ok(Some(Outcome::NotDelivered { error: m.error.clone().unwrap_or_else(|| m.state.clone()) }));
    }
    Ok(None)
}

/// Where a task of the person's stands on the contact's computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    /// Sent; the contact has not decided.
    Asked,
    Running,
    /// The contact locked it, or everything from the person: its calls answered `locked`.
    Locked,
    Ended,
}

/// A task of the person's on a contact's computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub name: String,
    /// The agent to call there, once approved.
    pub agent: Option<String>,
    pub purpose: String,
    pub ends_at: Option<String>,
    pub ops: Vec<OpSpec>,
    pub state: TaskState,
}

impl Task {
    pub fn open(&self) -> bool {
        matches!(self.state, TaskState::Running | TaskState::Locked)
    }
}

/// The person's tasks on `contact`'s computer, in the order they were asked: from the
/// requests, their answers, and what the calls to them answered.
pub fn tasks(shared: &Shared, contact: &str) -> Result<Vec<Task>> {
    let mut out: Vec<Task> = vec![];
    for r in requests(shared, contact)? {
        match &r.asked {
            Asked::Propose(p) => {
                let Some(t) = &p.task else { continue };
                let state = match &r.outcome {
                    None => TaskState::Asked,
                    Some(_) if r.approved().is_some() => TaskState::Running,
                    Some(_) => continue,
                };
                let a = r.approved();
                out.retain(|x| x.name != t.name || x.open());
                out.push(Task {
                    name: t.name.clone(),
                    agent: a.and_then(|a| a.agent.clone()),
                    purpose: t.purpose.clone(),
                    ends_at: a.and_then(|a| a.ends_at.clone()),
                    ops: t.ops.clone(),
                    state,
                });
            }
            Asked::Change(t) => {
                if let Some(a) = r.approved()
                    && let Some(x) = out.iter_mut().rev().find(|x| x.name == t.name && x.open())
                {
                    x.ops = t.ops.clone();
                    if a.ends_at.is_some() {
                        x.ends_at = a.ends_at.clone();
                    }
                }
            }
            Asked::End(name) => {
                if r.approved().is_some()
                    && let Some(x) = out.iter_mut().rev().find(|x| &x.name == name && x.open())
                {
                    x.state = TaskState::Ended;
                }
            }
            Asked::Toolbox => {}
        }
    }
    // What the calls answered last tells whether a task was locked or ended there.
    let calls = calls(shared, contact)?;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    for t in out.iter_mut().filter(|t| t.open()) {
        let Some(agent) = &t.agent else { continue };
        let last = calls.iter().rev().find_map(|c| match &c.outcome {
            Some(CallOutcome::Answered(a)) if &c.agent == agent => Some(a.error.clone()),
            _ => None,
        });
        t.state = match last.flatten().as_deref() {
            Some("ended") => TaskState::Ended,
            Some("locked") => TaskState::Locked,
            _ => TaskState::Running,
        };
        if t.ends_at.as_deref().is_some_and(|e| e <= now.as_str()) {
            t.state = TaskState::Ended;
        }
    }
    Ok(out)
}

/// What came of a call.
#[derive(Debug, Clone, PartialEq)]
pub enum CallOutcome {
    Answered(CallAnswer),
    NotDelivered { error: String },
}

/// A call the person sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    /// The agent called there: a task's, or `diagnose`.
    pub agent: String,
    pub op: String,
    pub values: BTreeMap<String, String>,
    pub sent_at: String,
    pub outcome: Option<CallOutcome>,
    pub answered_at: Option<String>,
}

/// The calls the person sent to `contact`, oldest first.
pub fn calls(shared: &Shared, contact: &str) -> Result<Vec<Call>> {
    let mut out = vec![];
    for (c, params, sent_at) in shared.store.operator_calls_of(contact, PERSON)? {
        let values: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&params).unwrap_or_default();
        let values = values
            .into_iter()
            .map(|(k, v)| (k, v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())))
            .collect();
        let (mut outcome, mut answered_at) = (None, None);
        if let Some(a) = shared.store.answer_to(contact, &c.id)? {
            if let Some(answer) = CallAnswer::of(&a.text) {
                outcome = Some(CallOutcome::Answered(answer));
                answered_at = Some(a.created_at);
            }
        } else if let Some(m) = shared.store.outgoing(&c.id)?
            && (m.state == "rejected" || m.state == "expired")
        {
            outcome = Some(CallOutcome::NotDelivered { error: m.error.unwrap_or(m.state) });
        }
        out.push(Call { id: c.id, agent: c.agent, op: c.op, values, sent_at, outcome, answered_at });
    }
    Ok(out)
}

/// The things the person may do on `contact`'s computer, as it last told them, and when.
pub fn toolbox(shared: &Shared, contact: &str) -> Result<Option<(String, Vec<Tool>)>> {
    for r in requests(shared, contact)?.into_iter().rev() {
        if let (Asked::Toolbox, Some(Outcome::Answered { answer, at, .. })) = (&r.asked, &r.outcome)
            && let Some(tools) = &answer.tools
        {
            return Ok(Some((at.clone(), tools.clone())));
        }
    }
    Ok(None)
}

/// The definition of each thing the person may do there, by name, in the order the answers
/// came: what the contact's computer told replaces what was known, and each of the person's
/// proposals the contact approved adds its things. The order of the answers, not of the
/// requests: a proposal can be approved after a later question was answered.
pub fn known_tools(shared: &Shared, contact: &str) -> Result<BTreeMap<String, Tool>> {
    let requests = requests(shared, contact)?;
    let mut answered: Vec<(i64, &Request, &Answer)> = requests
        .iter()
        .filter_map(|r| match &r.outcome {
            Some(Outcome::Answered { answer, seq, .. }) => Some((*seq, r, answer)),
            _ => None,
        })
        .collect();
    answered.sort_by_key(|(seq, ..)| *seq);
    let mut out = BTreeMap::new();
    for (_, r, answer) in answered {
        match &r.asked {
            Asked::Toolbox => {
                if let Some(tools) = &answer.tools {
                    out = tools.iter().map(|t| (t.name.clone(), t.clone())).collect();
                }
            }
            Asked::Propose(p) if r.approved().is_some() => {
                for name in &p.remove {
                    out.remove(name);
                }
                for t in &p.tools {
                    out.insert(t.name.clone(), t.clone());
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The looks at any time the contact gave the person, from the last answer to `help`.
pub fn looks(shared: &Shared, contact: &str) -> Result<Option<Vec<OpHelp>>> {
    for c in calls(shared, contact)?.into_iter().rev() {
        if c.agent == DIAGNOSE_AGENT
            && c.op == crate::tasks::toolbox::HELP
            && let Some(CallOutcome::Answered(a)) = c.outcome
        {
            return Ok(Some(a.ops.unwrap_or_default()));
        }
    }
    Ok(None)
}

/// The contact's agents the person can write to (SPEC-UI, U9), as its Klopf last told: the
/// ones it shows this computer, without those Klopf runs itself for tasks and looks. Empty
/// until the contact's Klopf has answered.
pub fn agents_to_write_to(shared: &Shared, c: &Contact) -> Result<Vec<String>> {
    let Ok(id) = c.device_id.parse::<iroh::EndpointId>() else { return Ok(vec![]) };
    super::agents::ask_soon(shared, id);
    let Some(list) = super::agents::known_agents(shared, id).filter(|l| !l.is_empty()) else { return Ok(vec![]) };
    let klopfs = klopfs_agents(shared, &c.device_id)?;
    Ok(list.into_iter().map(|a| a.name).filter(|n| !klopfs.contains(n)).collect())
}

/// The agents on the contact's computer that Klopf runs itself: no one there reads a note.
pub fn klopfs_agents(shared: &Shared, contact: &str) -> Result<Vec<String>> {
    let mut out = shared.store.called_agents(contact)?;
    out.extend(crate::tasks::RESERVED_AGENTS.iter().map(|a| (*a).to_owned()));
    out.extend(shared.store.task_answers(contact)?.iter().filter_map(|t| Answer::of(t)?.agent));
    Ok(out)
}

/// Whether the contact's Klopf shows the person its agent `name`, as it last told.
fn shows(shared: &Shared, c: &Contact, name: &str) -> bool {
    let Ok(id) = c.device_id.parse::<iroh::EndpointId>() else { return false };
    super::agents::ask_soon(shared, id);
    super::agents::known_agents(shared, id).is_some_and(|list| list.iter().any(|a| a.name == name))
}

/// Whether the person may work on `c`'s computer: checked with a PIN, and its Klopf lets
/// the person propose tasks, or approved something of the person's before.
pub fn may_work(shared: &Shared, c: &Contact) -> Result<bool> {
    if !c.verified || shared.lacks_person(&c.device_id) {
        return Ok(false);
    }
    Ok(shows(shared, c, TASKS_AGENT) || requests(shared, &c.device_id)?.iter().any(|r| r.approved().is_some()))
}

/// Whether the contact gave the person the look at any time.
pub fn may_look(shared: &Shared, c: &Contact) -> bool {
    c.verified && shows(shared, c, DIAGNOSE_AGENT)
}

// ---------- the person's actions ----------

/// Asks the contact's computer which things the person may do there.
pub fn ask_toolbox(shared: &Shared, c: &Contact) -> Result<Result<Sent, OperatorError>> {
    super::tasks::ask_tools_by(shared, By::Person, &c.device_id)
}

/// Asks which looks at any time the person may take.
pub fn ask_looks(shared: &Shared, c: &Contact) -> Result<Result<super::calls::CallSent, OperatorError>> {
    let to = format!("{}/{DIAGNOSE_AGENT}", c.device_id);
    super::calls::send_call_by(shared, By::Person, &to, crate::tasks::toolbox::HELP, &Default::default(), None)
}

/// Does one thing: `op` of the agent `agent` there (a task's, or `diagnose`), with `values`.
pub fn call(
    shared: &Shared,
    c: &Contact,
    agent: &str,
    op: &str,
    values: &BTreeMap<String, serde_json::Value>,
) -> Result<Result<super::calls::CallSent, OperatorError>> {
    let to = format!("{}/{agent}", c.device_id);
    let params: serde_json::Map<String, serde_json::Value> = values.clone().into_iter().collect();
    super::calls::send_call_by(shared, By::Person, &to, op, &params, None)
}

/// Ends the person's task `name` there.
pub fn end(shared: &Shared, c: &Contact, name: &str) -> Result<Result<Sent, OperatorError>> {
    super::tasks::end_task_by(shared, By::Person, &format!("{}/{name}", c.device_id))
}

// ---------- the draft ----------

/// What the person puts together before it goes to the contact in one go.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Draft {
    /// New things to do, or new versions of approved ones.
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// A new task.
    #[serde(default)]
    pub task: Option<TaskPart>,
    /// A change of a running task: its new list, and `days` more if set.
    #[serde(default)]
    pub change: Option<TaskPart>,
    /// Approved things to take away.
    #[serde(default)]
    pub remove: Vec<String>,
    /// The program of a new thing that was written in the form, by its short name
    /// (SPEC-WRITE). It goes into Klopf's folder when the draft is sent.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, String>,
    /// The new things an AI program wrote, by short name (SPEC-WRITE). The mark stays
    /// until the thing is sent or taken out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub written_by: BTreeMap<String, WrittenBy>,
}

/// The mark of a thing in the draft that an AI program wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WrittenBy {
    /// `claude` or `codex`.
    pub program: String,
    /// The person's words it was made from.
    pub words: String,
    /// What the program assumed about the other computer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The person saved a change to it in the form.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty() && self.remove.is_empty() && self.task.is_none() && self.change.is_none()
    }
}

fn draft_key(contact: &str) -> String {
    format!("work_draft:{contact}")
}

pub fn draft(shared: &Shared, contact: &str) -> Result<Draft> {
    Ok(shared.store.setting(&draft_key(contact))?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
}

pub fn save_draft(shared: &Shared, contact: &str, d: &Draft) -> Result<()> {
    if d.is_empty() {
        shared.store.delete_setting(&draft_key(contact))?;
    } else {
        shared.store.set_setting(&draft_key(contact), &serde_json::to_string(d)?)?;
    }
    Ok(())
}

/// Sends the draft: new things, things to take away and a new task as one proposal, a change
/// as an amendment.
/// The draft is emptied of what went out; what was refused here stays, with the reason.
/// The programs of the draft that were written in the form, by short name: the text of the
/// draft, or for a thing opened and saved without one, the text that went out last.
/// `Err` names a thing whose text is nowhere.
pub fn written_texts(shared: &Shared, contact: &str, d: &Draft) -> Result<BTreeMap<String, String>, String> {
    let mut texts = BTreeMap::new();
    for t in &d.tools {
        let Some(name) = t.source.as_deref().and_then(super::written::name_of) else { continue };
        match d.texts.get(name).cloned().or_else(|| super::written::sent(shared, contact, name)) {
            Some(text) => texts.insert(name.to_owned(), text),
            None => return Err(name.to_owned()),
        };
    }
    Ok(texts)
}

/// Before a draft with written programs goes out: writes them into Klopf's folder, shares
/// it with the contact's `tasks`, and if the share is new, tells the contact and waits for
/// its answer, so that the proposal does not arrive before the share. `Err` is a sentence
/// for the person.
pub async fn place_written(shared: &std::sync::Arc<Shared>, c: &Contact) -> Result<Result<(), String>> {
    let d = draft(shared, &c.device_id)?;
    let texts = match written_texts(shared, &c.device_id, &d) {
        Ok(t) if t.is_empty() => return Ok(Ok(())),
        Ok(t) => t,
        Err(name) => return Ok(Err(crate::http::text::written_text_gone(&name))),
    };
    let by_ref: BTreeMap<&str, &str> = texts.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    match super::written::put(shared, c, &by_ref)? {
        Ok(Some(new)) => {
            super::grants::offer(shared, &new).await;
            Ok(Ok(()))
        }
        Ok(None) => Ok(Ok(())),
        Err(why) => Ok(Err(why)),
    }
}

pub fn send_draft(shared: &Shared, c: &Contact) -> Result<Result<(), OperatorError>> {
    let mut d = draft(shared, &c.device_id)?;
    if !d.tools.is_empty() || !d.remove.is_empty() || d.task.is_some() {
        let p = ToolsProposal { tools: d.tools.clone(), remove: d.remove.clone(), task: d.task.clone() };
        let text = proposal::propose_text(&p);
        if let Err(e) = super::tasks::propose_by(shared, By::Person, &c.device_id, &text)? {
            return Ok(Err(e));
        }
        d.tools.clear();
        d.texts.clear();
        d.written_by.clear();
        d.remove.clear();
        d.task = None;
        save_draft(shared, &c.device_id, &d)?;
    }
    if let Some(change) = d.change.clone() {
        let mut v = serde_json::json!({ "ops": change.ops });
        if let Some(days) = change.days {
            v["days"] = days.into();
        }
        let to = format!("{}/{}", c.device_id, change.name);
        if let Err(e) = super::tasks::amend_by(shared, By::Person, &to, &v.to_string())? {
            return Ok(Err(e));
        }
        d.change = None;
        save_draft(shared, &c.device_id, &d)?;
    }
    Ok(Ok(()))
}
