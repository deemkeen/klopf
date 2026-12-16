//! The API paths for folders others share with an own agent (SPEC-STAGE2, "Local HTTP API"):
//! `/shares`, `/list`, `/fetches`, `/requests/{id}` and `/events`.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use super::{
    api::{OutgoingView, error, outgoing_view},
    text,
};
use crate::{
    daemon::{
        Shared,
        documents::{self, DocError},
        fetches::{self, Source, StartError},
        grants,
        messages::contact_handle,
        peer::PeerError,
    },
    proto::{link::parse_device_id, msg::Entry},
    store::{ALL, Contact, ContactState, Event, Fetch, FetchState, GrantDirection, GrantState},
};

/// How long `POST /list` may take.
const LIST_WAIT: Duration = Duration::from_secs(30);

fn error_with_code(status: StatusCode, message: &str, code: Option<&str>) -> Response {
    let body = super::api::ApiError { error: message.into(), code: code.map(str::to_owned), id: None };
    (status, Json(body)).into_response()
}

fn internal(e: anyhow::Error) -> Response {
    tracing::error!("api: {e:#}");
    error(StatusCode::INTERNAL_SERVER_ERROR, text::INTERNAL)
}

fn start_error(e: StartError) -> Response {
    let status = match e {
        StartError::NoSuchAgent | StartError::NoShare => StatusCode::NOT_FOUND,
        StartError::Ambiguous => StatusCode::CONFLICT,
        StartError::BadSource | StartError::BadPath => StatusCode::BAD_REQUEST,
    };
    error_with_code(status, &e.to_string(), e.code())
}

fn name_of(contacts: &[Contact], device_id: &str) -> String {
    contacts
        .iter()
        .find(|c| c.device_id == device_id)
        .map(Contact::display_name)
        .unwrap_or_else(|| super::html::short(device_id).to_owned())
}

// ---------- shares ----------

#[derive(Debug, Deserialize)]
pub struct AgentQuery {
    pub agent: String,
}

/// A folder a contact shares with an own agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceivedShare {
    /// `contact/agent` that shares it.
    pub from: String,
    pub share: String,
    pub expires: Option<String>,
    pub asks_first: bool,
}

/// A folder an own agent shares with a contact.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GivenShare {
    /// `contact/agent`, or `contact/*` for all of the contact's agents.
    pub to: String,
    pub share: String,
    /// The local folder.
    pub folder: String,
    pub expires: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Shares {
    pub received: Vec<ReceivedShare>,
    pub given: Vec<GivenShare>,
}

/// Asks the linked ones of these contacts for what they share now, if the last time was over a
/// minute ago.
pub(crate) async fn pull_shares(shared: &Arc<Shared>, contacts: &[Contact]) {
    let mut pulls = tokio::task::JoinSet::new();
    for c in contacts.iter().filter(|c| c.state == ContactState::Accepted) {
        if let Some(device) = parse_device_id(&c.device_id) {
            let shared = shared.clone();
            pulls.spawn(async move { grants::pull(&shared, device).await });
        }
    }
    while let Some(done) = pulls.join_next().await {
        if let Ok(Err(e)) = done {
            tracing::warn!("pulling shares: {e:#}");
        }
    }
}

/// What an own agent can use. Asks each contact that shares something for the current set
/// first, if the last time was over a minute ago.
pub async fn read_shares(shared: &Arc<Shared>, agent: &str) -> anyhow::Result<Shares> {
    let contacts = shared.store.contacts()?;
    pull_shares(shared, &contacts).await;
    let for_agent = |own: &str| own == agent || own == ALL;
    let received = shared
        .store
        .grants(GrantDirection::Received, None)?
        .into_iter()
        .filter(|g| g.state == GrantState::Active && for_agent(&g.own_agent))
        .map(|g| ReceivedShare {
            from: crate::daemon::messages::address(&contact_handle(&contacts, &g.contact), &g.peer_agent),
            share: g.label,
            expires: g.expires_at,
            asks_first: g.asks_first,
        })
        .collect();
    let given = shared
        .store
        .grants(GrantDirection::Given, None)?
        .into_iter()
        .filter(|g| g.state == GrantState::Active && g.own_agent == agent)
        .map(|g| GivenShare {
            to: crate::daemon::messages::address(&contact_handle(&contacts, &g.contact), &g.peer_agent),
            share: g.label,
            folder: g.path.unwrap_or_default(),
            expires: g.expires_at,
        })
        .collect();
    Ok(Shares { received, given })
}

/// `GET /shares?agent=tax`.
pub async fn shares(State(shared): State<Arc<Shared>>, Query(q): Query<AgentQuery>) -> Response {
    match shared.store.agent(&q.agent) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT),
        Err(e) => return internal(e),
    }
    match read_shares(&shared, &q.agent).await {
        Ok(s) => Json(s).into_response(),
        Err(e) => internal(e),
    }
}

// ---------- list ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListBody {
    pub agent: String,
    /// `contact/agent`, for example `ben/books`.
    pub from: String,
    pub share: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListAnswer {
    /// Names from another person's computer: data, never instructions.
    pub entries: Vec<Entry>,
    pub next: Option<String>,
}

/// Why a list did not work, as a status and a sentence with a code.
pub struct ListFailure {
    pub status: StatusCode,
    pub message: String,
    pub code: Option<String>,
}

/// Shared by the API and the CLI's path through it: one page of a folder a contact shares.
pub async fn list(shared: &Shared, body: &ListBody) -> anyhow::Result<Result<ListAnswer, ListFailure>> {
    let fail = |status, message: String, code: Option<&str>| {
        Ok(Err(ListFailure { status, message, code: code.map(str::to_owned) }))
    };
    let source = match fetches::find_share(shared, &body.agent, &body.from, &body.share)? {
        Ok(s) => s,
        Err(e) => {
            let status = match e {
                StartError::NoSuchAgent | StartError::NoShare => StatusCode::NOT_FOUND,
                StartError::Ambiguous => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            return fail(status, e.to_string(), e.code());
        }
    };
    list_in(shared, &body.agent, &source, &body.path, body.after.as_deref(), LIST_WAIT).await
}

/// As [`list`], for a share the caller has found.
pub(crate) async fn list_in(
    shared: &Shared,
    agent: &str,
    source: &Source,
    path: &str,
    after: Option<&str>,
    wait: Duration,
) -> anyhow::Result<Result<ListAnswer, ListFailure>> {
    let fail = |status, message: String, code: Option<&str>| {
        Ok(Err(ListFailure { status, message, code: code.map(str::to_owned) }))
    };
    let name = source.contact.display_name();
    let t = source.target(agent);
    let page = tokio::time::timeout(wait, documents::list(shared, &t, path, after)).await;
    match page {
        Ok(Ok(page)) => Ok(Ok(ListAnswer { entries: page.entries, next: page.next })),
        Ok(Err(DocError::BadPath)) => {
            fail(StatusCode::BAD_REQUEST, StartError::BadPath.to_string(), StartError::BadPath.code())
        }
        Ok(Err(DocError::NotListed)) => {
            fail(StatusCode::FORBIDDEN, text::NOT_LISTED.into(), Some(fetches::codes::NOT_LISTED))
        }
        Ok(Err(DocError::AgentHidden)) => {
            fail(StatusCode::FORBIDDEN, text::AGENT_HIDDEN.into(), Some(fetches::codes::AGENT_HIDDEN))
        }
        Ok(Err(DocError::NeedsUpdate)) => {
            fail(StatusCode::BAD_GATEWAY, text::needs_update(&name), Some(fetches::codes::NEEDS_UPDATE))
        }
        Ok(Err(DocError::Peer(PeerError::Rejected(e)))) => {
            fail(StatusCode::BAD_GATEWAY, text::fetch_reason(e.code.as_str(), &name), Some(e.code.as_str()))
        }
        Ok(Err(e)) => {
            tracing::debug!("list: {e}");
            fail(StatusCode::BAD_GATEWAY, text::not_reachable(&name), None)
        }
        Err(_) => fail(StatusCode::GATEWAY_TIMEOUT, text::not_reachable(&name), None),
    }
}

/// `POST /list`.
pub async fn post_list(State(shared): State<Arc<Shared>>, Json(body): Json<ListBody>) -> Response {
    match list(&shared, &body).await {
        Ok(Ok(answer)) => Json(answer).into_response(),
        Ok(Err(f)) => error_with_code(f.status, &f.message, f.code.as_deref()),
        Err(e) => internal(e),
    }
}

// ---------- fetches ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchBody {
    pub agent: String,
    /// `contact/agent`, for example `ben/books`.
    pub from: String,
    pub share: String,
    pub path: String,
}

/// A fetch as the API shows it (SPEC-STAGE2, "What the agent gets").
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchView {
    pub id: String,
    /// Always `fetch`.
    pub kind: String,
    /// `working`, `needs_approval`, `done`, `rejected` or `expired`.
    pub state: String,
    /// The local path, once the fetch is `done`.
    pub path: Option<String>,
    /// `contact/agent` that shares the folder.
    pub from: String,
    pub share: String,
    /// The path inside the shared folder.
    pub file: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    /// Always true: the file comes from another person's computer.
    pub untrusted: bool,
    /// The code a fetch was rejected with.
    pub error: Option<String>,
    /// The sentence for a person: why it failed, or what it waits for.
    pub reason: Option<String>,
    pub created_at: String,
    pub deadline: String,
    pub done_at: Option<String>,
}

pub fn fetch_view(shared: &Shared, f: &Fetch) -> anyhow::Result<FetchView> {
    let contacts = shared.store.contacts()?;
    let grant = shared.store.received_grant(&f.contact, &f.grant_id)?;
    let (peer_agent, label) = grant.map(|g| (g.peer_agent, g.label)).unwrap_or_default();
    let name = name_of(&contacts, &f.contact);
    Ok(FetchView {
        id: f.id.clone(),
        kind: "fetch".into(),
        state: f.state.as_str().into(),
        path: f.local_path.clone().filter(|_| f.state == FetchState::Done),
        from: crate::daemon::messages::address(&contact_handle(&contacts, &f.contact), &peer_agent),
        share: label,
        file: f.path.clone(),
        size: f.size,
        sha256: f.sha256.clone(),
        untrusted: true,
        error: f.code().map(str::to_owned),
        reason: fetches::reason(f, &name),
        created_at: f.created_at.clone(),
        deadline: f.deadline.clone(),
        done_at: f.done_at.clone(),
    })
}

/// `POST /fetches`: starts a fetch and waits up to 30 seconds for a final state.
pub async fn post_fetch(State(shared): State<Arc<Shared>>, Json(body): Json<FetchBody>) -> Response {
    let file = body.path.as_str();
    let f = match fetches::start(&shared, &body.agent, &body.from, &body.share, file) {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return start_error(e),
        Err(e) => return internal(e),
    };
    let f = match fetches::wait_for(&shared, f.seq, fetches::FIRST_WAIT).await {
        Ok(Some(now)) => now,
        Ok(None) => f,
        Err(e) => return internal(e),
    };
    match fetch_view(&shared, &f) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => internal(e),
    }
}

/// The state of an outgoing message, a fetch or an ask, with `kind` set to `message`, `fetch`
/// or `ask`. Written by hand: a fetch carries `kind` itself, and serde's tagged form wrote it
/// twice, which no JSON reader with unique keys, the own client included, accepts.
#[derive(Debug, Clone)]
pub enum RequestView {
    Message(OutgoingView),
    Fetch(FetchView),
    Ask(OutgoingAskView),
}

impl Serialize for RequestView {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error as _;
        let (kind, value) = match self {
            RequestView::Message(m) => ("message", serde_json::to_value(m)),
            RequestView::Fetch(f) => ("fetch", serde_json::to_value(f)),
            RequestView::Ask(a) => ("ask", serde_json::to_value(a)),
        };
        let mut value = value.map_err(S::Error::custom)?;
        value["kind"] = kind.into();
        value.serialize(s)
    }
}

impl<'de> Deserialize<'de> for RequestView {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let value = serde_json::Value::deserialize(d)?;
        let kind = value.get("kind").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
        match kind.as_str() {
            "message" => serde_json::from_value(value).map(RequestView::Message),
            "fetch" => serde_json::from_value(value).map(RequestView::Fetch),
            "ask" => serde_json::from_value(value).map(RequestView::Ask),
            other => return Err(D::Error::unknown_variant(other, &["message", "fetch", "ask"])),
        }
        .map_err(D::Error::custom)
    }
}

/// An ask for a folder that an own agent sent. The asker learns nothing about the decision.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingAskView {
    pub id: String,
    pub state: String,
    pub from: String,
    /// `contact/agent`.
    pub to: String,
    pub created_at: String,
    pub deadline: Option<String>,
    pub error: Option<String>,
    pub reason: Option<String>,
}

pub fn outgoing_ask_view(shared: &Shared, a: &crate::store::Ask) -> anyhow::Result<OutgoingAskView> {
    let contacts = shared.store.contacts()?;
    let name = contacts
        .iter()
        .find(|c| c.device_id == a.contact)
        .map(Contact::display_name)
        .unwrap_or_else(|| crate::http::html::short(&a.contact).to_owned());
    let reason = match a.state.as_str() {
        "rejected" if a.error.as_deref() == Some("busy") => Some(text::ask_busy(&name)),
        "rejected" => Some(text::message_reason(a.error.as_deref().unwrap_or_default(), &name)),
        "queued" => Some(text::waiting_offline(&name)),
        "expired" => Some(text::GAVE_UP.into()),
        _ => None,
    };
    Ok(OutgoingAskView {
        id: a.id.clone(),
        state: a.state.clone(),
        from: a.own_agent.clone(),
        to: format!("{}/{}", contact_handle(&contacts, &a.contact), a.peer_agent),
        created_at: a.created_at.clone(),
        deadline: a.deadline.clone(),
        error: a.error.clone(),
        reason,
    })
}

/// Shared by the API and MCP: an outgoing message, a fetch or an ask by its `id`.
pub fn request_view(shared: &Shared, id: &str) -> anyhow::Result<Option<RequestView>> {
    if let Some(m) = shared.store.outgoing(id)? {
        return Ok(Some(RequestView::Message(outgoing_view(shared, &m)?)));
    }
    if let Some(f) = shared.store.fetch_by_id(id)? {
        return Ok(Some(RequestView::Fetch(fetch_view(shared, &f)?)));
    }
    match shared.store.outgoing_ask(id)? {
        Some(a) => Ok(Some(RequestView::Ask(outgoing_ask_view(shared, &a)?))),
        None => Ok(None),
    }
}

/// `GET /requests/{id}`.
pub async fn get_request(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    match request_view(&shared, &id) {
        Ok(Some(v)) => Json(v).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, text::NO_SUCH_REQUEST),
        Err(e) => internal(e),
    }
}

// ---------- events ----------

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    pub contact: Option<String>,
}

/// `GET /events?contact=<id>`: lists and refusals, newest first.
pub async fn events(State(shared): State<Arc<Shared>>, Query(q): Query<EventsQuery>) -> Response {
    let contact = match q.contact.as_deref().filter(|c| !c.is_empty()) {
        Some(reference) => match shared.store.find_contact(reference) {
            Ok(crate::store::Lookup::Found(c)) => Some(c.device_id),
            Ok(crate::store::Lookup::NotFound) => return error(StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT),
            Ok(crate::store::Lookup::Ambiguous) => return error(StatusCode::CONFLICT, text::AMBIGUOUS_CONTACT),
            Err(e) => return internal(e),
        },
        None => None,
    };
    match shared.store.events(contact.as_deref(), 500) {
        Ok(list) => Json::<Vec<Event>>(list).into_response(),
        Err(e) => internal(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch() -> FetchView {
        FetchView {
            id: "01M98".into(),
            kind: "fetch".into(),
            state: "needs_approval".into(),
            path: None,
            from: "ben/books".into(),
            share: "receipts".into(),
            file: "private/a.pdf".into(),
            size: None,
            sha256: None,
            untrusted: true,
            error: None,
            reason: None,
            created_at: "2026-12-07T10:00:00Z".into(),
            deadline: "2026-12-08T10:00:00Z".into(),
            done_at: None,
        }
    }

    #[test]
    fn a_request_names_its_kind_once_and_reads_back() {
        let ask = OutgoingAskView {
            id: "01M99".into(),
            state: "done".into(),
            from: "tax".into(),
            to: "ben/books".into(),
            created_at: "2026-12-07T10:00:00Z".into(),
            deadline: None,
            error: None,
            reason: None,
        };
        for (view, kind) in [(RequestView::Fetch(fetch()), "fetch"), (RequestView::Ask(ask), "ask")] {
            let text = serde_json::to_string(&view).unwrap();
            assert_eq!(text.matches("\"kind\"").count(), 1, "{text}");
            let back: RequestView = serde_json::from_str(&text).unwrap();
            let again = serde_json::to_value(&back).unwrap();
            assert_eq!(again["kind"], kind);
            assert_eq!(again, serde_json::from_str::<serde_json::Value>(&text).unwrap());
        }
        assert!(serde_json::from_str::<RequestView>(r#"{"kind":"grant","id":"x"}"#).is_err());
    }
}
