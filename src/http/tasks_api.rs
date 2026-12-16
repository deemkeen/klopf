//! The HTTP API of tasks (SPEC-TASKS), T1: the toolbox on the customer's side, proposing and
//! reading toolboxes on the operator's side.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use super::{
    api::{error, error_with_code, internal, lookup},
    text,
};
use crate::{
    daemon::{
        Shared, calls,
        messages::contact_handle,
        tasks::{self, OperatorError},
    },
    store::TimelineEntry,
    tasks::{
        DIAGNOSE_AGENT, TASKS_AGENT,
        call::CallAnswer,
        proposal::state,
        toolbox::{DiffLine, Tool},
    },
};

/// How long `POST /tasks/tools` waits for the contact's Klopf.
pub const TOOLS_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
pub struct ToolboxQuery {
    pub contact: String,
    pub tool: Option<String>,
    pub version: Option<String>,
}

/// One approved tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolView {
    pub tool: Tool,
    /// The sign and the label, with ‹name› for each parameter.
    pub sentence: String,
    pub approved_at: String,
}

/// A contact's toolbox here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolboxView {
    /// The contact, as an agent writes it.
    pub contact: String,
    pub may_propose: bool,
    /// The read tools the contact may run at any time.
    #[serde(default)]
    pub diagnosis: Vec<String>,
    /// "Lock everything from Ben" is on.
    #[serde(default)]
    pub locked: bool,
    pub tools: Vec<ToolView>,
}

/// One delivered version of a program.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionView {
    pub sha256: String,
    pub delivered_by: String,
    pub delivered_at: String,
    pub approved_at: Option<String>,
}

/// One tool, its program and every version the contact delivered for it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDetail {
    pub contact: String,
    /// The approved tool; `None` while only a proposal holds it.
    pub tool: Option<Tool>,
    /// The program shown: `version`, or the approved one.
    pub sha256: Option<String>,
    pub program: Option<String>,
    /// The difference to the approved version, for another version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Vec<DiffLine>>,
    pub versions: Vec<VersionView>,
}

fn view(t: &Tool, approved_at: &str) -> ToolView {
    ToolView {
        sentence: format!("{} {}", t.kind.sign(), t.sentence(&Default::default())),
        tool: t.clone(),
        approved_at: approved_at.to_owned(),
    }
}

/// `GET /toolbox?contact=<c>[&tool=<name>[&version=<sha256>]]`.
pub async fn get_toolbox(State(shared): State<Arc<Shared>>, Query(q): Query<ToolboxQuery>) -> Response {
    let contact = match lookup(&shared, &q.contact) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let result = (|| -> anyhow::Result<Response> {
        let handle = contact_handle(&shared.store.contacts()?, &contact.device_id);
        let toolbox = shared.store.toolbox(&contact.device_id)?;
        let Some(name) = q.tool.as_deref() else {
            let tools = toolbox.iter().map(|t| view(&t.tool, &t.approved_at)).collect();
            let diagnosis = shared.store.diagnosis(&contact.device_id)?;
            let view = ToolboxView {
                contact: handle,
                may_propose: contact.may_propose,
                diagnosis,
                locked: contact.locked,
                tools,
            };
            return Ok(Json(view).into_response());
        };
        let approved = toolbox.into_iter().find(|t| t.tool.name == name).map(|t| t.tool);
        // A tool only proposed so far has its versions too: the newest proposal names them.
        let proposed: Vec<String> = shared
            .store
            .proposals(Some(&contact.device_id))?
            .iter()
            .flat_map(|p| p.body.tools.iter().filter(|t| t.name == name).filter_map(|t| t.sha256.clone()))
            .collect();
        if approved.is_none() && proposed.is_empty() && q.version.is_none() {
            return Ok(error(StatusCode::NOT_FOUND, text::NO_SUCH_TOOL));
        }
        if approved.is_none()
            && q.version.is_none()
            && let Some(first) = proposed.first()
        {
            return Ok(error(StatusCode::NOT_FOUND, &text::tool_only_proposed(name, first)));
        }
        let sha = q.version.clone().or_else(|| approved.as_ref().and_then(|t| t.sha256.clone()));
        let (program, diff) = match &sha {
            Some(s) => match tasks::program_and_diff(&shared, &contact.device_id, name, s)? {
                Some((p, d)) => (Some(p), d),
                None => return Ok(error(StatusCode::NOT_FOUND, text::NO_SUCH_VERSION)),
            },
            None => (None, None),
        };
        let mut shas: Vec<String> = approved.iter().filter_map(|t| t.sha256.clone()).chain(proposed).collect();
        shas.extend(sha.clone());
        let versions = shared
            .store
            .tool_versions(&contact.device_id)?
            .into_iter()
            .filter(|v| shas.contains(&v.sha256))
            .map(|v| VersionView {
                sha256: v.sha256,
                delivered_by: v.delivered_by,
                delivered_at: v.delivered_at,
                approved_at: v.approved_at,
            })
            .collect();
        Ok(Json(ToolDetail { contact: handle, tool: approved, sha256: sha, program, diff, versions }).into_response())
    })();
    result.unwrap_or_else(internal)
}

#[derive(Debug, Deserialize)]
pub struct RemoveToolQuery {
    pub contact: String,
    pub tool: String,
}

/// `DELETE /toolbox?contact=<c>&tool=<name>`: takes a tool out of the toolbox here.
pub async fn remove_tool(State(shared): State<Arc<Shared>>, Query(q): Query<RemoveToolQuery>) -> Response {
    use crate::daemon::task_agents::{self, RemoveToolError};
    let contact = match lookup(&shared, &q.contact) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match task_agents::remove_tool(&shared, &contact.device_id, &q.tool) {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e @ RemoveToolError::NoSuchTool)) => error(StatusCode::NOT_FOUND, &e.to_string()),
        Ok(Err(e @ RemoveToolError::InUse { .. })) => error(StatusCode::CONFLICT, &e.to_string()),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct ProposeBody {
    /// Your agent that sends; it shares the folder with the programs with `<contact>/tasks`.
    pub from: String,
    pub contact: String,
    /// The proposal: `tools` and `remove`.
    pub proposal: serde_json::Value,
    /// Wait up to this many seconds for an answer that comes by itself, such as a refusal.
    #[serde(default)]
    pub wait: Option<u64>,
}

/// What a proposal was sent as.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposeAnswer {
    /// The ID of the message: the answer replies to it.
    pub id: String,
    pub to: String,
    pub message: String,
    /// "Ask me before anything is sent" holds it until the person releases it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// The answer, if it came within `wait` seconds: above all a refusal, which comes at once.
    /// It is in the inbox too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<crate::tasks::proposal::Answer>,
}

/// The longest wait for an answer to a proposal, an amendment or an end.
const MAX_ANSWER_WAIT: u64 = 60;
/// How long after the delivery an answer that comes by itself takes. What comes later waits
/// for a person.
const ANSWER_AFTER_DELIVERY: Duration = Duration::from_secs(3);

/// What was sent, with its answer if one comes within `wait` seconds. Stops early when the
/// message was delivered and no answer follows: then a person decides.
async fn sent_answer(shared: &Shared, sent: tasks::Sent, to: String, message: String, wait: Option<u64>) -> Response {
    let mut out = ProposeAnswer { id: sent.id.clone(), to, message, held: sent.held, answer: None };
    let until = tokio::time::Instant::now() + Duration::from_secs(wait.unwrap_or(0).min(MAX_ANSWER_WAIT));
    let mut delivered: Option<tokio::time::Instant> = None;
    while !sent.held && out.answer.is_none() {
        let now = tokio::time::Instant::now();
        if now >= until || delivered.is_some_and(|d| now >= d + ANSWER_AFTER_DELIVERY) {
            break;
        }
        let step = Duration::from_millis(250).min(until - now);
        out.answer = match tasks::wait_answer(shared, &sent, step).await {
            Ok(a) => a,
            Err(e) => return internal(e),
        };
        if delivered.is_none() && matches!(shared.store.outgoing(&sent.id), Ok(Some(m)) if m.state == "done") {
            delivered = Some(tokio::time::Instant::now());
        }
    }
    Json(out).into_response()
}

/// Nothing was sent: no such contact or agent here, not linked, or the agent may not send.
pub const NOT_SENT: &str = "not_sent";
/// A call that cannot be sent as given: the address, the operation's name, a parameter or
/// the deadline.
pub const BAD_CALL: &str = "bad_call";

fn operator_error(e: &OperatorError) -> Response {
    let code = match e {
        OperatorError::Send(_) => Some(NOT_SENT),
        OperatorError::Proposal(_) => Some(crate::tasks::proposal::code::BAD_PROPOSAL),
        OperatorError::Program(_) => Some(crate::tasks::proposal::code::BAD_PROGRAM),
        OperatorError::Call(_) => Some(BAD_CALL),
        OperatorError::Refused(code, _) => Some(*code),
    };
    error_with_code(StatusCode::BAD_REQUEST, &e.to_string(), code)
}

/// `POST /tasks/propose`.
pub async fn propose(State(shared): State<Arc<Shared>>, Json(b): Json<ProposeBody>) -> Response {
    match tasks::propose(&shared, &b.from, &b.contact, &b.proposal.to_string()) {
        Ok(Ok(sent)) => {
            let to = format!("{}/{TASKS_AGENT}", handle_of(&shared, &sent.contact));
            let message = if sent.held { text::proposal_held(&to, &b.from) } else { text::proposal_sent(&to, &b.from) };
            sent_answer(&shared, sent, to, message, b.wait).await
        }
        Ok(Err(e)) => operator_error(&e),
        Err(e) => internal(e),
    }
}

fn handle_of(shared: &Shared, device: &str) -> String {
    shared.store.contacts().map(|c| contact_handle(&c, device)).unwrap_or_else(|_| device.to_owned())
}

#[derive(Debug, Deserialize)]
pub struct ToolsBody {
    pub from: String,
    pub contact: String,
}

/// The toolbox a contact keeps for us.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteToolbox {
    pub contact: String,
    pub tools: Vec<Tool>,
}

/// `POST /tasks/tools`: asks and waits up to 30 seconds for the answer.
pub async fn tools(State(shared): State<Arc<Shared>>, Json(b): Json<ToolsBody>) -> Response {
    let sent = match tasks::ask_tools(&shared, &b.from, &b.contact) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return operator_error(&e),
        Err(e) => return internal(e),
    };
    let contact = handle_of(&shared, &sent.contact);
    match tasks::wait_answer(&shared, &sent, TOOLS_WAIT).await {
        Ok(Some(a)) if a.state == state::DONE => {
            Json(RemoteToolbox { contact, tools: a.tools.unwrap_or_default() }).into_response()
        }
        Ok(Some(a)) => {
            error_with_code(StatusCode::CONFLICT, a.reason.as_deref().unwrap_or(text::INTERNAL), a.error.as_deref())
        }
        Ok(None) => error_with_code(StatusCode::GATEWAY_TIMEOUT, &text::no_toolbox_answer(&contact), Some("no_answer")),
        Err(e) => internal(e),
    }
}

/// How long `POST /tasks/call` waits for the answer unless the caller says otherwise, and the
/// longest it may wait.
pub const CALL_WAIT: Duration = Duration::from_secs(60);
pub const MAX_CALL_WAIT: Duration = Duration::from_secs(600);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallBody {
    pub from: String,
    /// `<contact>/<name>`: a task, or `diagnose`.
    pub to: String,
    pub op: String,
    #[serde(default)]
    pub params: serde_json::Map<String, serde_json::Value>,
    /// The call's deadline in minutes, 1 to 1440. Default 15.
    #[serde(default)]
    pub deadline_minutes: Option<i64>,
    /// How long to wait for the answer, in seconds, at most 600. Default 60.
    #[serde(default)]
    pub wait: Option<u64>,
}

/// A call and its answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallResult {
    /// The request ID: the answer replies to it.
    pub id: String,
    pub to: String,
    pub answer: CallAnswer,
}

/// `POST /tasks/call`: sends a call and waits for its answer.
pub async fn call(State(shared): State<Arc<Shared>>, Json(b): Json<CallBody>) -> Response {
    let wait = b.wait.map_or(CALL_WAIT, Duration::from_secs).min(MAX_CALL_WAIT);
    let sent = match calls::send_call(&shared, &b.from, &b.to, &b.op, &b.params, b.deadline_minutes) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return operator_error(&e),
        Err(e) => return internal(e),
    };
    if sent.held {
        let body = serde_json::json!({
            "error": text::call_held(&sent.to, &b.from, &sent.id),
            "code": "held",
            "id": sent.id,
            "to": sent.to,
        });
        return (StatusCode::CONFLICT, Json(body)).into_response();
    }
    match calls::wait_call(&shared, &sent, wait).await {
        Ok(calls::CallOutcome::Answered(answer)) => {
            Json(CallResult { id: sent.id, to: sent.to, answer }).into_response()
        }
        Ok(calls::CallOutcome::NotDelivered { state, error }) => error_with_code(
            StatusCode::CONFLICT,
            &text::call_not_delivered(&sent.to, &state, error.as_deref()),
            Some(error.as_deref().unwrap_or(&state)),
        ),
        Ok(calls::CallOutcome::AnswerHeld) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": text::call_answer_held(&sent.to, &b.from, &sent.id),
                "code": "held",
                "id": sent.id,
                "to": sent.to,
            })),
        )
            .into_response(),
        Ok(calls::CallOutcome::Waiting) => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(serde_json::json!({
                "error": text::no_call_answer(&sent.to, &b.from, &sent.id),
                "code": "no_answer",
                "id": sent.id,
                "to": sent.to,
            })),
        )
            .into_response(),
        Err(e) => internal(e),
    }
}

/// One line of a timeline as the person reads it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineLine {
    #[serde(flatten)]
    pub entry: TimelineEntry,
    /// The contact as the person calls it.
    pub who: String,
    pub sentence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineView {
    pub agent: String,
    /// A task: what it is; the diagnosis has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskView>,
    pub timeline: Vec<TimelineLine>,
}

/// A task as the person reads it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub agent: String,
    pub name: String,
    /// The contact as an agent writes it, and its name.
    pub contact: String,
    pub who: String,
    pub purpose: String,
    /// `active`, `locked` or `ended`.
    pub state: String,
    pub ask_each_time: bool,
    pub created_at: String,
    pub ends_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// `you`, `proposer`, `days` or `contact`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<String>,
    /// Its operations, one sentence each.
    pub ops: Vec<String>,
    /// The sentence the Tasks page shows.
    pub sentence: String,
    /// What it may do at most, and whether it asks: "⚠️ May delete, without asking you." Not for
    /// an ended task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rights: Option<String>,
    /// The folder on this computer its programs run in, once one has run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Everything from its contact is locked: no call of it runs, whatever its `state`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contact_locked: bool,
}

pub fn task_view(shared: &Shared, t: &crate::store::TaskRow) -> anyhow::Result<TaskView> {
    let contacts = shared.store.contacts()?;
    let who = contacts
        .iter()
        .find(|c| c.device_id == t.contact)
        .map(|c| c.display_name())
        .unwrap_or_else(|| text::removed_contact(&t.contact[..8.min(t.contact.len())]));
    let contact = contacts.iter().find(|c| c.device_id == t.contact);
    // No longer verified locks a task like "Lock everything" (task_agents::refusal).
    let unverified = contact.is_some_and(|c| !c.verified);
    let contact_locked = contact.is_some_and(|c| c.locked) || unverified;
    let ops_of = crate::daemon::task_agents::ops_of(shared, t)?;
    let rights = (t.state != crate::store::TaskState::Ended)
        .then(|| text::task_rights(ops_of.iter().map(|o| o.tool.kind), t.ask_each_time));
    let ops = ops_of
        .iter()
        .map(|o| match o.changed {
            true if t.state == crate::store::TaskState::Ended => text::op_gone(o.name()),
            true => text::op_changed(o.name()),
            false => format!("{} {}", o.tool.kind.sign(), o.tool.sentence(&o.fixed)),
        })
        .collect();
    Ok(TaskView {
        agent: t.agent.clone(),
        name: t.name.clone(),
        contact: contact_handle(&contacts, &t.contact),
        sentence: text::task_sentence(
            &who,
            &t.name,
            t.state.as_str(),
            &super::ui::date(&t.ends_at),
            contact.is_some_and(|c| c.locked),
            unverified,
        ),
        contact_locked,
        who,
        purpose: t.purpose.clone(),
        state: t.state.as_str().into(),
        ask_each_time: t.ask_each_time,
        created_at: t.created_at.clone(),
        ends_at: t.ends_at.clone(),
        ended_at: t.ended_at.clone(),
        ended_by: t.ended_by.clone(),
        ops,
        rights,
        folder: crate::daemon::calls::work_dir_here(shared, &t.agent).map(|d| d.display().to_string()),
    })
}

/// `GET /tasks`: every task here, newest first.
pub async fn list_tasks(State(shared): State<Arc<Shared>>) -> Response {
    let result = (|| -> anyhow::Result<Vec<TaskView>> {
        shared.store.tasks(None)?.iter().map(|t| task_view(&shared, t)).collect()
    })();
    match result {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

fn find_task(shared: &Shared, agent: &str) -> Result<crate::store::TaskRow, Response> {
    match shared.store.task(agent) {
        Ok(Some(t)) => Ok(t),
        Ok(None) => Err(error(StatusCode::NOT_FOUND, text::NO_SUCH_TASK)),
        Err(e) => Err(internal(e)),
    }
}

/// `POST /tasks/{agent}/{action}`: `lock`, `unlock` or `end`.
pub async fn task_action(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path((agent, action)): axum::extract::Path<(String, String)>,
) -> Response {
    let task = match find_task(&shared, &agent) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let done = match action.as_str() {
        "lock" | "unlock" if task.state == crate::store::TaskState::Ended => {
            return error(StatusCode::CONFLICT, text::TASK_ENDED);
        }
        "lock" => crate::daemon::task_agents::set_locked(&shared, &agent, true),
        "unlock" => crate::daemon::task_agents::set_locked(&shared, &agent, false),
        "end" => crate::daemon::task_agents::end(&shared, &agent, "you"),
        _ => return error(StatusCode::NOT_FOUND, text::NO_SUCH_TASK),
    };
    if let Err(e) = done {
        return internal(e);
    }
    match shared.store.task(&agent).map(|t| t.map(|t| task_view(&shared, &t))) {
        Ok(Some(Ok(v))) => Json(v).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, text::NO_SUCH_TASK),
        Ok(Some(Err(e))) | Err(e) => internal(e),
    }
}

/// `DELETE /tasks/{agent}`: removes an ended task, its timeline and its folder.
pub async fn delete_task(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(agent): axum::extract::Path<String>,
) -> Response {
    use crate::daemon::task_agents::{RemoveError, remove};
    match remove(&shared, &agent) {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => {
            let status = match e {
                RemoveError::NoSuchTask => StatusCode::NOT_FOUND,
                RemoveError::NotEnded => StatusCode::CONFLICT,
                RemoveError::Folder(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            error(status, &e.to_string())
        }
        Err(e) => internal(e),
    }
}

/// `GET /tasks/{agent}/export`: the customer's evidence of one task.
pub async fn export_task(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(agent): axum::extract::Path<String>,
) -> Response {
    let task = match find_task(&shared, &agent) {
        Ok(t) => t,
        Err(r) => return r,
    };
    match crate::daemon::task_agents::export(&shared, &task) {
        Ok(x) => Json(x).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct AmendBody {
    pub from: String,
    /// `<contact>/<name>`.
    pub to: String,
    /// `ops`, and optionally `days` more.
    pub amendment: serde_json::Value,
    /// Wait up to this many seconds for an answer that comes by itself, such as a refusal.
    #[serde(default)]
    pub wait: Option<u64>,
}

/// `POST /tasks/amend`: sends an amendment of a task we proposed.
pub async fn amend(State(shared): State<Arc<Shared>>, Json(b): Json<AmendBody>) -> Response {
    match tasks::amend(&shared, &b.from, &b.to, &b.amendment.to_string()) {
        Ok(Ok(sent)) => {
            let to = format!("{}/{TASKS_AGENT}", handle_of(&shared, &sent.contact));
            let message = if sent.held { text::proposal_held(&to, &b.from) } else { text::proposal_sent(&to, &b.from) };
            sent_answer(&shared, sent, to, message, b.wait).await
        }
        Ok(Err(e)) => operator_error(&e),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct EndBody {
    pub from: String,
    pub to: String,
    /// Wait up to this many seconds for an answer that comes by itself, such as a refusal.
    #[serde(default)]
    pub wait: Option<u64>,
}

/// `POST /tasks/end`: ends a task we proposed.
pub async fn end(State(shared): State<Arc<Shared>>, Json(b): Json<EndBody>) -> Response {
    match tasks::end_task(&shared, &b.from, &b.to) {
        Ok(Ok(sent)) => {
            let to = format!("{}/{TASKS_AGENT}", handle_of(&shared, &sent.contact));
            let message = if sent.held { text::proposal_held(&to, &b.from) } else { text::end_sent(&b.to, &b.from) };
            sent_answer(&shared, sent, to, message, b.wait).await
        }
        Ok(Err(e)) => operator_error(&e),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct TimelineQuery {
    pub contact: Option<String>,
}

/// `GET /tasks/{agent}`: a task and its timeline, or the timeline of the diagnosis.
pub async fn get_task(
    State(shared): State<Arc<Shared>>,
    axum::extract::Path(agent): axum::extract::Path<String>,
    Query(q): Query<TimelineQuery>,
) -> Response {
    if agent != DIAGNOSE_AGENT {
        let task = match find_task(&shared, &agent) {
            Ok(t) => t,
            Err(r) => return r,
        };
        let view = task_view(&shared, &task);
        return match (view, timeline(&shared, &agent, Some(&task.contact))) {
            (Ok(v), Ok(timeline)) => Json(TimelineView { agent, task: Some(v), timeline }).into_response(),
            (Err(e), _) | (_, Err(e)) => internal(e),
        };
    }
    let contact = match q.contact.as_deref().map(|c| lookup(&shared, c)).transpose() {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match timeline(&shared, &agent, contact.as_ref().map(|c| c.device_id.as_str())) {
        Ok(timeline) => Json(TimelineView { agent, task: None, timeline }).into_response(),
        Err(e) => internal(e),
    }
}

/// The timeline of `agent` in sentences.
pub fn timeline(shared: &Shared, agent: &str, contact: Option<&str>) -> anyhow::Result<Vec<TimelineLine>> {
    lines_of(shared, agent, shared.store.timeline(agent, contact)?, false)
}

/// As [`timeline`], from `since` on, for a conversation: the lines name their task.
pub fn timeline_since(shared: &Shared, agent: &str, contact: &str, since: &str) -> anyhow::Result<Vec<TimelineLine>> {
    lines_of(shared, agent, shared.store.timeline_since(agent, Some(contact), Some(since))?, true)
}

/// The newest line from `since` that a conversation shows, built alone.
pub fn timeline_newest(
    shared: &Shared,
    agent: &str,
    contact: &str,
    since: &str,
) -> anyhow::Result<Option<TimelineLine>> {
    let entries: Vec<_> = shared.store.timeline_newest(agent, contact, since)?.into_iter().collect();
    Ok(lines_of(shared, agent, entries, true)?.pop())
}

fn lines_of(
    shared: &Shared,
    agent: &str,
    entries: Vec<crate::store::TimelineEntry>,
    named: bool,
) -> anyhow::Result<Vec<TimelineLine>> {
    let contacts = shared.store.contacts()?;
    let mut tools: std::collections::HashMap<String, Vec<Tool>> = Default::default();
    let task = shared.store.task(agent)?;
    let name = task.as_ref().filter(|_| named).map(|t| t.name.as_str());
    // A task's fixed values, for calls refused before their values were recorded.
    let fixed: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>> = match &task {
        Some(t) => {
            crate::daemon::task_agents::ops_of(shared, t)?.into_iter().map(|o| (o.tool.name.clone(), o.fixed)).collect()
        }
        None => Default::default(),
    };
    let mut out = vec![];
    for entry in entries {
        let who = contacts
            .iter()
            .find(|c| c.device_id == entry.contact)
            .map(|c| c.display_name())
            .unwrap_or_else(|| contact_handle(&contacts, &entry.contact));
        let sentence = if entry.kind == "call" {
            if !tools.contains_key(&entry.contact) {
                let box_ = shared.store.toolbox(&entry.contact)?.into_iter().map(|t| t.tool).collect();
                tools.insert(entry.contact.clone(), box_);
            }
            // The tool as it ran; a call that did not run, as approved now.
            let ran: Option<Tool> = entry.tool.as_deref().and_then(|t| serde_json::from_str(t).ok());
            let tool = ran.as_ref().or_else(|| tools[&entry.contact].iter().find(|t| t.name == entry.op));
            let mut values: std::collections::BTreeMap<String, String> =
                entry.params.as_deref().and_then(|p| serde_json::from_str(p).ok()).unwrap_or_default();
            // A call recorded without its values (a task locked or ended then): the task's
            // fixed values, so that the sentence names what it was about.
            if entry.params.is_none() {
                for (k, v) in fixed.get(&entry.op).into_iter().flatten() {
                    values.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            let answer = entry.answer.as_deref().and_then(CallAnswer::of);
            let waits = match entry.state.as_deref() {
                Some("waiting") if entry.allowed => text::CallWait::Allowed,
                Some("waiting") => text::CallWait::ForYou,
                _ => text::CallWait::No,
            };
            text::timeline_call(&who, tool, &entry.op, &values, answer.as_ref(), waits)
        } else {
            text::timeline_event(&who, agent, &entry.kind, &entry.op, name)
        };
        out.push(TimelineLine { entry, who, sentence });
    }
    Ok(out)
}
