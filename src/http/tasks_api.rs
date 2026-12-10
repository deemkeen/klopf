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
        Shared,
        messages::contact_handle,
        tasks::{self, OperatorError},
    },
    tasks::{
        TASKS_AGENT,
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
            return Ok(Json(ToolboxView { contact: handle, may_propose: contact.may_propose, tools }).into_response());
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
pub struct ProposeBody {
    /// Your agent that sends; it shares the folder with the programs with `<contact>/tasks`.
    pub from: String,
    pub contact: String,
    /// The proposal: `tools` and `remove`.
    pub proposal: serde_json::Value,
}

/// What a proposal was sent as.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposeAnswer {
    /// The ID of the message: the answer replies to it.
    pub id: String,
    pub to: String,
    pub message: String,
}

fn operator_error(e: &OperatorError) -> Response {
    let code = match e {
        OperatorError::Send(_) => None,
        OperatorError::Proposal(_) => Some(crate::tasks::proposal::code::BAD_PROPOSAL),
        OperatorError::Program(_) => Some(crate::tasks::proposal::code::BAD_PROGRAM),
    };
    error_with_code(StatusCode::BAD_REQUEST, &e.to_string(), code)
}

/// `POST /tasks/propose`.
pub async fn propose(State(shared): State<Arc<Shared>>, Json(b): Json<ProposeBody>) -> Response {
    match tasks::propose(&shared, &b.from, &b.contact, &b.proposal.to_string()) {
        Ok(Ok(sent)) => {
            let to = format!("{}/{TASKS_AGENT}", handle_of(&shared, &sent.contact));
            let message = text::proposal_sent(&to, &b.from);
            Json(ProposeAnswer { id: sent.id, to, message }).into_response()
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
