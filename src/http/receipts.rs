//! The API paths for approvals and receipts (SPEC-STAGE2, "Local HTTP API"): `/approvals`,
//! `/approvals/{seq}/allow` and `/decline`, `/receipts` and `/receipts/{id}`.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use super::{api::error, text};
use crate::{
    daemon::{Shared, approvals, messages::contact_handle},
    proto::receipt::{self, Export},
    store::{Contact, Lookup, Receipt, ReceiptDirection},
};

fn internal(e: anyhow::Error) -> Response {
    tracing::error!("api: {e:#}");
    error(StatusCode::INTERNAL_SERVER_ERROR, text::INTERNAL)
}

// ---------- approvals ----------

/// A read or a proposal that waits for the person's decision.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalView {
    pub seq: i64,
    /// `read`, or `proposal` for tools a contact proposes (SPEC-TASKS).
    #[serde(default = "read_kind")]
    pub kind: String,
    /// The contact, as an agent writes it.
    pub contact: String,
    /// The contact's agent that asks.
    pub agent: String,
    pub share: String,
    pub path: String,
    pub deadline: String,
    pub created_at: String,
    /// The sentence the web UI shows.
    pub text: String,
    /// A proposal: its tools, one line each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<crate::daemon::tasks::ProposedTool>,
    /// A proposal with programs: who is responsible for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// A task, an amendment or a call: its operations, one line each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<crate::daemon::tasks::ProposedOp>,
    /// The proposer's words about the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// Approving needs `changes`: `now` or `ask`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_changes: bool,
    /// The new tools that only read and no task of the proposal uses: approving with `looks`
    /// lets the contact run them at any time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<String>,
    /// A call: the task, and the values it brings beyond the fixed ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub values: std::collections::BTreeMap<String, String>,
    /// The contact's device ID, and its name as shown here.
    #[serde(default)]
    pub contact_id: String,
    #[serde(default)]
    pub who: String,
    /// A call: its request ID; the answer is in the task's timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
}

fn read_kind() -> String {
    "read".into()
}

pub fn approval_views(shared: &Shared) -> anyhow::Result<Vec<ApprovalView>> {
    let proposals = crate::daemon::tasks::waiting(shared)?.into_iter().map(|w| ApprovalView {
        seq: w.approval.seq,
        kind: "proposal".into(),
        text: w.heading(),
        note: w.responsibility(),
        purpose: w.purpose(),
        needs_changes: w.asks_changes(),
        looks: w.looks.clone(),
        task: w.proposal.body.task.as_ref().and_then(|t| t.agent.clone()),
        values: Default::default(),
        contact_id: w.proposal.contact.clone(),
        who: w.name.clone(),
        request: None,
        contact: w.handle,
        agent: w.proposal.from_agent,
        share: String::new(),
        path: String::new(),
        deadline: w.approval.deadline,
        created_at: w.approval.created_at,
        tools: w.tools,
        ops: w.ops,
    });
    let calls = crate::daemon::task_agents::waiting_call_views(shared)?.into_iter().map(|c| ApprovalView {
        seq: c.call.approval,
        kind: "call".into(),
        text: text::call_heading(&c.name, &c.task_name),
        note: None,
        purpose: None,
        needs_changes: false,
        looks: vec![],
        task: Some(c.call.agent.clone()),
        values: c.values,
        contact_id: c.call.contact.clone(),
        who: c.name,
        request: Some(c.call.request_id.clone()),
        contact: c.handle,
        agent: c.call.from_agent,
        share: String::new(),
        path: String::new(),
        deadline: c.call.deadline,
        created_at: c.call.created_at,
        tools: vec![],
        ops: vec![c.op],
    });
    let mut all: Vec<ApprovalView> = approvals::waiting(shared)?
        .into_iter()
        .map(|w| ApprovalView {
            kind: read_kind(),
            tools: Vec::new(),
            ops: Vec::new(),
            purpose: None,
            needs_changes: false,
            looks: vec![],
            task: None,
            values: Default::default(),
            contact_id: w.approval.contact.clone(),
            who: w.name.clone(),
            request: None,
            note: None,
            text: w.sentence(),
            seq: w.approval.seq,
            contact: w.handle,
            agent: w.approval.peer_agent,
            share: w.label,
            path: w.approval.path,
            deadline: w.approval.deadline,
            created_at: w.approval.created_at,
        })
        .chain(proposals)
        .chain(calls)
        .collect();
    all.sort_by_key(|a| a.seq);
    Ok(all)
}

/// `GET /approvals`: the waiting approvals, oldest first.
pub async fn list_approvals(State(shared): State<Arc<Shared>>) -> Response {
    match approval_views(&shared) {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decision {
    pub seq: i64,
    pub state: String,
    /// `read`, `proposal`, `amendment` or `call`.
    #[serde(default)]
    pub kind: String,
    /// An approved task: its agent and when it ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, rename = "endsAt", skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
}

impl Decision {
    /// What the person is told: the same on Home, in `klopf allow`/`deny` and in `watch`.
    pub fn sentence(&self) -> String {
        match (self.state.as_str(), self.kind.as_str(), &self.agent, &self.ends_at) {
            ("approved", "amendment", _, _) => text::AMENDMENT_APPROVED.into(),
            ("approved", _, Some(agent), Some(ends)) => text::watch_approved(agent, &text::weekday_time(ends)),
            ("approved", _, _, _) => text::APPROVED.into(),
            ("ran", _, _, _) => text::CALL_RUNS.into(),
            ("declined", "call", _, _) => text::CALL_REFUSED.into(),
            ("declined", _, _, _) => text::APPROVAL_DECLINED.into(),
            _ => text::ALLOWED_ONCE.into(),
        }
    }
}

/// Decides one approval and says what came of it, for the API and for Home.
pub(crate) fn decide_one(
    shared: &Shared,
    seq: i64,
    allow: bool,
    choice: approvals::Choice,
) -> anyhow::Result<Result<Option<Decision>, approvals::DecideError>> {
    // The task a proposal starts, to name it in the answer, and what is decided.
    let proposal = shared.store.proposal_of_approval(seq)?;
    let kind = match (&proposal, shared.store.approval(seq)?) {
        (Some(p), _) if p.is_amendment() => "amendment".to_owned(),
        (_, Some(a)) => a.kind.as_str().to_owned(),
        (_, None) => String::new(),
    };
    let task = proposal.filter(|p| !p.is_amendment()).and_then(|p| p.body.task.map(|t| (p.contact, t.name)));
    Ok(match approvals::decide_with(shared, seq, allow, choice)? {
        Ok(Some(d)) => {
            let started = match (&task, d) {
                (Some((contact, name)), approvals::Decided::Approved) => shared.store.task_by_name(contact, name)?,
                _ => None,
            };
            Ok(Some(Decision {
                seq,
                state: d.as_str().into(),
                kind,
                agent: started.as_ref().map(|t| t.agent.clone()),
                ends_at: started.map(|t| t.ends_at),
            }))
        }
        Ok(None) => Ok(None),
        Err(e) => Err(e),
    })
}

async fn decide(shared: &Shared, seq: i64, allow: bool, body: &AllowBody) -> Response {
    let changes = match body.changes.as_deref().map(|c| approvals::Changes::parse(c).ok_or(())) {
        None => None,
        Some(Ok(c)) => Some(c),
        Some(Err(())) => return error(StatusCode::BAD_REQUEST, text::BAD_CHANGES),
    };
    match decide_one(shared, seq, allow, approvals::Choice { changes, looks: body.looks }) {
        Ok(Ok(Some(d))) => Json(d).into_response(),
        Ok(Ok(None)) => error(StatusCode::NOT_FOUND, text::NO_SUCH_APPROVAL),
        Ok(Err(e @ (approvals::DecideError::NameTaken(_) | approvals::DecideError::NoLongerFits(_)))) => {
            error(StatusCode::CONFLICT, &e.to_string())
        }
        Ok(Err(e)) => error(StatusCode::BAD_REQUEST, &e.to_string()),
        Err(e) => internal(e),
    }
}

/// The body of an allow: `changes` for a proposal of a task, `looks` for one with new tools that
/// only read.
#[derive(Debug, Default, Deserialize)]
pub struct AllowBody {
    #[serde(default)]
    pub changes: Option<String>,
    #[serde(default)]
    pub looks: bool,
}

/// `POST /approvals/{seq}/allow`: Allow once, approve, or run.
pub async fn allow(State(shared): State<Arc<Shared>>, Path(seq): Path<i64>, body: Option<Json<AllowBody>>) -> Response {
    let body = body.map(|Json(b)| b).unwrap_or_default();
    decide(&shared, seq, true, &body).await
}

/// `POST /approvals/{seq}/decline`.
pub async fn decline(State(shared): State<Arc<Shared>>, Path(seq): Path<i64>) -> Response {
    decide(&shared, seq, false, &AllowBody::default()).await
}

// ---------- receipts ----------

/// One receipt, as listed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptView {
    pub id: String,
    /// `issued` or `received`.
    pub direction: String,
    /// The contact, as an agent writes it.
    pub contact: String,
    /// The agent that read, and the agent that served.
    pub from: String,
    pub to: String,
    pub share: String,
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// The person allowed this read by hand.
    pub approved: bool,
    /// Issued: the acknowledgement is here. Received: ours arrived at the other side.
    pub confirmed: bool,
    pub at: String,
}

pub fn receipt_view(contacts: &[Contact], r: &Receipt) -> Option<ReceiptView> {
    let checked = receipt::check(&Export::new(&r.signed, r.ack.as_deref())).ok()?;
    let b = checked.body;
    Some(ReceiptView {
        id: r.id.clone(),
        direction: r.direction.as_str().into(),
        contact: contact_handle(contacts, &r.contact),
        from: b.from,
        to: b.to,
        share: b.label,
        path: b.path,
        size: b.size,
        sha256: b.sha256,
        approved: b.approved,
        confirmed: match r.direction {
            ReceiptDirection::Issued => r.ack.is_some(),
            ReceiptDirection::Received => r.acked_at.is_some(),
        },
        at: b.at,
    })
}

#[derive(Debug, Deserialize)]
pub struct ReceiptsQuery {
    pub contact: Option<String>,
    pub direction: Option<String>,
}

/// `GET /receipts?contact=<id>&direction=issued`: newest first. Without `direction`, both.
pub async fn list_receipts(State(shared): State<Arc<Shared>>, Query(q): Query<ReceiptsQuery>) -> Response {
    let contact = match q.contact.as_deref().filter(|c| !c.is_empty()) {
        Some(reference) => match shared.store.find_contact(reference) {
            Ok(Lookup::Found(c)) => Some(c.device_id),
            Ok(Lookup::NotFound) => return error(StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT),
            Ok(Lookup::Ambiguous) => return error(StatusCode::CONFLICT, text::AMBIGUOUS_CONTACT),
            Err(e) => return internal(e),
        },
        None => None,
    };
    let directions = match q.direction.as_deref() {
        None | Some("") => vec![ReceiptDirection::Issued, ReceiptDirection::Received],
        Some("issued") => vec![ReceiptDirection::Issued],
        Some("received") => vec![ReceiptDirection::Received],
        Some(_) => return error(StatusCode::BAD_REQUEST, text::BAD_RECEIPT_DIRECTION),
    };
    let list = (|| -> anyhow::Result<Vec<ReceiptView>> {
        let contacts = shared.store.contacts()?;
        let mut all = vec![];
        for d in directions {
            all.extend(shared.store.receipts(d, contact.as_deref(), 500)?);
        }
        all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(all.iter().filter_map(|r| receipt_view(&contacts, r)).collect())
    })();
    match list {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

/// Finds one receipt by its ID or by the start of it, at least 8 characters.
pub enum Found {
    One(Box<Receipt>),
    None,
    Several,
}

pub fn find_receipt(shared: &Shared, id: &str) -> anyhow::Result<Found> {
    if id.len() < 8 {
        return Ok(Found::None);
    }
    let mut hits = shared.store.receipts_by_prefix(id, 3)?;
    // A receipt we served to ourselves is the same receipt twice; one is enough.
    hits.dedup_by(|a, b| a.id == b.id);
    Ok(match hits.len() {
        0 => Found::None,
        1 => Found::One(Box::new(hits.remove(0))),
        _ => Found::Several,
    })
}

/// `GET /receipts/{id}`: `body`, `sig` and `ack`, the form that `klopf receipt verify` checks.
pub async fn get_receipt(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    match find_receipt(&shared, &id) {
        Ok(Found::One(r)) => Json(Export::new(&r.signed, r.ack.as_deref())).into_response(),
        Ok(Found::None) => error(StatusCode::NOT_FOUND, text::RECEIPT_GONE),
        Ok(Found::Several) => error(StatusCode::CONFLICT, text::RECEIPT_AMBIGUOUS),
        Err(e) => internal(e),
    }
}
