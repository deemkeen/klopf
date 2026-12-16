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
        toolbox::{Kind, Tool},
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

    /// Whether it only gives things back: it brings none and asks for no task.
    pub fn gives_back(&self) -> bool {
        matches!(&self.asked, Asked::Propose(p) if p.tools.is_empty() && p.task.is_none() && !p.remove.is_empty())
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
    let calls = calls_by(shared, contact, None)?;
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
    calls_by(shared, contact, Some(PERSON))
}

/// The calls to `contact` from `by`, or from everyone here. What became of a call of an app
/// tells as much about a task as one of the person's.
fn calls_by(shared: &Shared, contact: &str, by: Option<&str>) -> Result<Vec<Call>> {
    let mut out = vec![];
    for (c, params, sent_at) in shared.store.operator_calls_of(contact, by)? {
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
            // What was given back since is gone, also before the contact's computer says so.
            let at = c.answered_at.unwrap_or_default();
            let gone: Vec<String> = requests(shared, contact)?
                .iter()
                .filter(|r| match &r.outcome {
                    Some(Outcome::Answered { at: then, .. }) => r.approved().is_some() && *then >= at,
                    _ => false,
                })
                .filter_map(|r| if let Asked::Propose(p) = &r.asked { Some(p.remove.clone()) } else { None })
                .flatten()
                .collect();
            return Ok(Some(a.ops.unwrap_or_default().into_iter().filter(|o| !gone.contains(&o.op)).collect()));
        }
    }
    Ok(None)
}

/// The things the person gave back and the contact's Klopf has not confirmed yet.
pub fn given_back(requests: &[Request]) -> std::collections::BTreeSet<String> {
    requests
        .iter()
        .filter(|r| r.outcome.is_none())
        .filter_map(|r| match &r.asked {
            Asked::Propose(p) => Some(p.remove.iter().cloned()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// How old an answer to "what may I do there" may be when the person opens the page.
const TOLD_FRESH_MINUTES: i64 = 10;

/// Asks the contact's computer by itself what the person may do there and look at, so that
/// the page shows it without a click: when it never told, when the contact decided something
/// since, when it answered that a thing is gone, and with `opened` (the person opens the
/// page) when the last answer is older than ten minutes. Never while a question is under way.
pub fn ask_what_i_may(shared: &Shared, c: &Contact, opened: bool) -> Result<()> {
    let old = (chrono::Utc::now() - chrono::Duration::minutes(TOLD_FRESH_MINUTES))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let requests = requests(shared, &c.device_id)?;
    let calls = calls(shared, &c.device_id)?;
    // When the contact's computer last said that a thing is not there (any more).
    let all = calls_by(shared, &c.device_id, None)?;
    let gone = all.iter().filter_map(|k| match &k.outcome {
        Some(CallOutcome::Answered(a)) if matches!(a.error.as_deref(), Some("unknown_op" | "changed" | "ended")) => {
            k.answered_at.clone()
        }
        _ => None,
    });
    let gone = gone.max().unwrap_or_default();
    let last = requests.iter().rev().find(|r| r.asked == Asked::Toolbox);
    let ask = match last {
        None => true,
        Some(r) if r.outcome.is_none() => false,
        Some(r) => gone > r.message.created_at || (opened && r.message.created_at < old),
    };
    if ask && let Err(e) = ask_toolbox(shared, c)? {
        tracing::debug!("asking what the person may do: {e}");
    }
    if !may_look(shared, c) {
        return Ok(());
    }
    // What the contact decided last: it can have allowed a thing at any time with it.
    let decided = requests
        .iter()
        .filter(|r| r.asked != Asked::Toolbox && r.approved().is_some())
        .filter_map(|r| match &r.outcome {
            Some(Outcome::Answered { at, .. }) => Some(at.clone()),
            _ => None,
        })
        .max()
        .unwrap_or_default();
    let last = calls.iter().rev().find(|k| k.agent == DIAGNOSE_AGENT && k.op == crate::tasks::toolbox::HELP);
    let ask = match last {
        None => true,
        Some(k) if k.outcome.is_none() => false,
        Some(k) => decided >= k.sent_at || gone > k.sent_at || (opened && k.sent_at < old),
    };
    if ask && let Err(e) = ask_looks(shared, c)? {
        tracing::debug!("asking what the person may look at: {e}");
    }
    Ok(())
}

/// Whether a question to the contact's computer what the person may do there is under way.
pub fn asking(shared: &Shared, contact: &str) -> Result<bool> {
    let toolbox =
        requests(shared, contact)?.iter().rev().find(|r| r.asked == Asked::Toolbox).map(|r| r.outcome.is_none());
    let help = |k: &&Call| k.agent == DIAGNOSE_AGENT && k.op == crate::tasks::toolbox::HELP;
    let looks = calls(shared, contact)?.iter().rev().find(help).map(|k| k.outcome.is_none());
    Ok(toolbox == Some(true) || looks == Some(true))
}

/// After the contact answered the request `id` of the person's: what it shows may be new, and
/// the programs of things that were given back go from Klopf's folder on this computer.
pub fn answered(shared: &Shared, contact: &str, id: &str) -> Result<()> {
    if let Some(device) = crate::proto::link::parse_device_id(contact) {
        super::agents::ask_again(shared, device);
    }
    let requests = requests(shared, contact)?;
    let Some(at) = requests.iter().position(|r| r.message.id == id) else { return Ok(()) };
    let Asked::Propose(p) = &requests[at].asked else { return Ok(()) };
    if requests[at].approved().is_none() {
        return Ok(());
    }
    let draft = draft(shared, contact)?;
    for name in &p.remove {
        // The same short name asked for again, or waiting in the draft, needs its program.
        let again = requests[at + 1..].iter().any(|r| match &r.asked {
            Asked::Propose(p) => p.tools.iter().any(|t| &t.name == name),
            _ => false,
        });
        if !again && !draft.tools.iter().any(|t| &t.name == name) {
            super::written::forget_one(shared, contact, name);
        }
    }
    Ok(())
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

/// Gives things back: the person may not do them there any more. It needs no one's OK; an
/// older Klopf there asks its person all the same.
pub fn give_back(shared: &Shared, c: &Contact, names: &[String]) -> Result<Result<(), OperatorError>> {
    let p = ToolsProposal { tools: vec![], remove: names.to_vec(), task: None };
    Ok(super::tasks::propose_by(shared, By::Person, &c.device_id, &proposal::propose_text(&p))?.map(|_| ()))
}

/// The things only this task of the person's uses: they can be given back with its end.
pub fn only_used_by(shared: &Shared, contact: &str, name: &str) -> Result<Vec<Tool>> {
    let tasks = tasks(shared, contact)?;
    let used = |t: &Task, tool: &str| t.ops.iter().any(|o| o.tool == tool);
    let Some(task) = tasks.iter().rev().find(|t| t.name == name && t.open()) else { return Ok(vec![]) };
    let looks: Vec<String> = looks(shared, contact)?.unwrap_or_default().into_iter().map(|l| l.op).collect();
    Ok(known_tools(shared, contact)?
        .into_values()
        .filter(|t| used(task, &t.name) && !looks.contains(&t.name))
        .filter(|t| {
            !tasks.iter().any(|o| o.name != name && (o.open() || o.state == TaskState::Asked) && used(o, &t.name))
        })
        .collect())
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
    /// Klopf added the task by itself, for the things that change or delete, and the person has
    /// not changed it: it goes along with them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub task_auto: bool,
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

/// For how many days the task is that Klopf adds to a draft.
const AUTO_DAYS: u32 = 3;
/// The most characters of the name Klopf gives a task. On the other computer the person's
/// name goes before it, and both together have 32.
const AUTO_NAME: usize = 20;

/// After the person or their AI program put `tool` into the draft: a thing that changes or
/// deletes works only in a task, so the draft gets one, named after it, for three days.
/// `words`: what it is for. A task that is in the draft already takes the thing as well.
pub fn cover(shared: &Shared, contact: &str, d: &mut Draft, tool: &str, words: &str) -> Result<()> {
    let Some(t) = d.tools.iter().find(|t| t.name == tool).cloned() else { return Ok(()) };
    let has = |p: &Option<TaskPart>| p.as_ref().is_some_and(|p| p.ops.iter().any(|o| o.tool == tool));
    if t.kind != Kind::Read && !has(&d.task) && !has(&d.change) {
        // A new version of a thing that a running task uses works there.
        let tasks = tasks(shared, contact)?;
        if tasks.iter().any(|k| (k.open() || k.state == TaskState::Asked) && k.ops.iter().any(|o| o.tool == tool)) {
            return Ok(());
        }
        add_to_task(shared, contact, d, &t, words)?;
    }
    tidy(d);
    Ok(())
}

/// Puts a thing into the task of the draft; without one, makes it.
pub fn add_to_task(shared: &Shared, contact: &str, d: &mut Draft, tool: &Tool, words: &str) -> Result<()> {
    if d.task.is_none() {
        let line: String = words.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        d.task = Some(TaskPart {
            name: free_task_name(shared, contact, &tool.name)?,
            purpose: line.chars().take(proposal::MAX_PURPOSE).collect(),
            days: Some(AUTO_DAYS),
            ..Default::default()
        });
        d.task_auto = true;
    }
    if let Some(task) = &mut d.task
        && !task.ops.iter().any(|o| o.tool == tool.name)
    {
        task.ops.push(OpSpec { tool: tool.name.clone(), fix: Default::default(), open: None });
    }
    Ok(())
}

/// After something left the draft: the task in it names nothing that is gone, and one that
/// Klopf added goes when no thing is left for it.
pub fn drop_from_task(d: &mut Draft, tool: &str) {
    for part in [&mut d.task, &mut d.change].into_iter().flatten() {
        part.ops.retain(|o| o.tool != tool);
    }
    tidy(d);
}

fn tidy(d: &mut Draft) {
    // A thing that was changed to one that only looks needs no task of Klopf's.
    if d.task_auto
        && let Some(task) = &mut d.task
    {
        task.ops.retain(|o| d.tools.iter().all(|t| t.name != o.tool || t.kind != Kind::Read));
    }
    if d.task.as_ref().is_none_or(|t| t.ops.is_empty()) {
        d.task = None;
        d.task_auto = false;
    }
    if d.change.as_ref().is_some_and(|t| t.ops.is_empty()) {
        d.change = None;
    }
}

/// A task name made from the short name of a thing, that the person never used there: the
/// contact's Klopf keeps the record of an ended task under its name.
fn free_task_name(shared: &Shared, contact: &str, tool: &str) -> Result<String> {
    let used: std::collections::BTreeSet<String> = requests(shared, contact)?
        .into_iter()
        .filter_map(|r| match r.asked {
            Asked::Propose(p) => p.task.map(|t| t.name),
            _ => None,
        })
        .collect();
    let base: String = tool.replace('_', "-").chars().take(AUTO_NAME).collect();
    let base = base.trim_matches('-').to_owned();
    let base = if proposal::valid_task_name(&base) { base } else { "task".to_owned() };
    Ok(std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|n| !used.contains(n))
        .expect("there is always a next number"))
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
    send(shared, c, draft(shared, &c.device_id)?)
}

/// The fingerprint of the draft for one contact, for a page that shows the whole of it
/// before it goes: "Send" there names the version the person read ([`send_draft_as`]), and
/// whose computer it is for.
pub fn version(contact: &str, d: &Draft) -> String {
    let draft = serde_json::to_string(d).unwrap_or_default();
    crate::tasks::sha256_hex(format!("{contact}\n{draft}").as_bytes())
}

/// Sends the draft if it is the version the person read, and that very version. `Ok(false)`:
/// it is another one by now, and nothing went out.
pub fn send_draft_as(shared: &Shared, c: &Contact, read: &str) -> Result<Result<bool, OperatorError>> {
    let d = draft(shared, &c.device_id)?;
    if version(&c.device_id, &d) != read {
        return Ok(Ok(false));
    }
    Ok(send(shared, c, d)?.map(|()| true))
}

fn send(shared: &Shared, c: &Contact, mut d: Draft) -> Result<Result<(), OperatorError>> {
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
        d.task_auto = false;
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
