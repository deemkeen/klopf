//! The JSON API under `/api`. Every call needs `Authorization: Bearer <token>`.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use super::text;
use crate::{
    daemon::{
        Shared,
        agents::{self, AddError, AgentError, FetchError, OnMessageError, OnMessageUpdate},
        grants::{self, GrantError},
        linking::{self, LinkError, LinkOutcome, LinkResult},
        messages::{self, SendError, contact_handle},
        settings::{self, SettingsUpdate},
    },
    proto::link::{parse_device_id, parse_target},
    proto::msg::AgentInfo,
    store::{ALL, ChangedBy, Contact, ContactState, Exception, Grant, GrantDirection, Lookup, Message, keys},
};

/// `GET /api/status`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub device_id: String,
    /// Own name, unset until the first-run setup.
    pub name: Option<String>,
    pub device_label: Option<String>,
    /// Connected to the home relay: others can reach this computer.
    pub online: bool,
    pub pending_knocks: u64,
    pub unread: u64,
    /// Reads that wait for the person's decision.
    #[serde(default)]
    pub approvals: u64,
    /// Messages and asks that wait for the person's Send.
    #[serde(default)]
    pub held: u64,
    /// Incoming messages that wait for the person's "Pass on".
    #[serde(default)]
    pub held_in: u64,
    /// Incoming asks for a folder that are open.
    #[serde(default)]
    pub asks: u64,
    /// Shares that end within three days.
    #[serde(default)]
    pub ending_grants: u64,
    /// Agents whose command the brake paused.
    #[serde(default)]
    pub paused_agents: Vec<String>,
    /// Notes to the person not seen yet in the conversation, or whose file waits for "Get the
    /// file" or "Not now" (SPEC-UI, U6).
    #[serde(default)]
    pub notes: u64,
    pub rev: u64,
    /// The process ID of the daemon, for `klopf status` and `klopf daemon`.
    #[serde(default)]
    pub pid: u32,
    /// The Klopf version of the daemon. Every answer also carries it in `x-klopf-version`.
    #[serde(default)]
    pub version: String,
    /// The system cannot tell who connects, so other accounts on this computer are served
    /// too. A daemon that does not say it is older and serves everyone.
    #[serde(default = "yes")]
    pub others_can_reach: bool,
    /// Contacts that wanted to propose something in the last days and may not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tried_to_propose: Vec<Tried>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tried {
    /// The contact as the CLI takes it, and its name.
    pub contact: String,
    pub who: String,
    pub at: String,
}

fn yes() -> bool {
    true
}

impl Status {
    /// Everything that waits on Home: the number on the Home badge.
    pub fn waiting(&self) -> u64 {
        self.approvals + self.held + self.held_in + self.asks + self.ending_grants + self.paused_agents.len() as u64
    }
}

pub fn read_status(shared: &Shared) -> anyhow::Result<Status> {
    let store = &shared.store;
    let contacts = store.contacts()?;
    let mut tried_to_propose = vec![];
    for c in &contacts {
        if let Some(at) = crate::daemon::tasks::tried_to_propose(shared, c)? {
            tried_to_propose.push(Tried {
                contact: contact_handle(&contacts, &c.device_id),
                who: c.display_name(),
                at,
            });
        }
    }
    Ok(Status {
        device_id: shared.id().to_string(),
        name: store.setting(keys::NAME)?,
        device_label: store.setting(keys::DEVICE_LABEL)?,
        online: shared.online(),
        pending_knocks: store.pending_knocks()?,
        unread: store.unread()?,
        approvals: store.count_waiting_approvals()?,
        held: (store.held_messages()?.len() + store.held_asks()?.len()) as u64,
        held_in: store.count_held_incoming()?,
        asks: store.open_asks()?.len() as u64,
        ending_grants: grants::ending(shared)?.len() as u64,
        paused_agents: store.paused_agents()?,
        notes: super::notes::open_notes(shared)?.iter().map(|o| o.total()).sum(),
        rev: shared.rev(),
        pid: std::process::id(),
        version: crate::VERSION.to_owned(),
        others_can_reach: shared.others_can_reach,
        tried_to_propose,
    })
}

pub async fn status(State(shared): State<Arc<Shared>>) -> Response {
    match read_status(&shared) {
        Ok(s) => Json(s).into_response(),
        Err(e) => internal(e),
    }
}

/// The answer to `POST /api/shutdown`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownAnswer {
    pub stopping: bool,
    pub pid: u32,
}

/// `POST /api/shutdown`: the daemon stops, as on Ctrl-C. `klopf stop` calls it.
pub async fn shutdown(State(shared): State<Arc<Shared>>) -> Response {
    tracing::info!("stopping: asked through the local API");
    shared.request_stop();
    (StatusCode::ACCEPTED, Json(ShutdownAnswer { stopping: true, pid: std::process::id() })).into_response()
}

// ---------- settings ----------

pub async fn get_settings(State(shared): State<Arc<Shared>>) -> Response {
    match settings::read(&shared) {
        Ok(s) => Json(s).into_response(),
        Err(e) => internal(e),
    }
}

pub async fn put_settings(State(shared): State<Arc<Shared>>, Json(update): Json<SettingsUpdate>) -> Response {
    match settings::apply(&shared, update) {
        Ok(Ok(s)) => Json(s).into_response(),
        Ok(Err(invalid)) => error(StatusCode::BAD_REQUEST, &invalid.to_string()),
        Err(e) => internal(e),
    }
}

/// `GET /settings/picture`: the own profile picture, with its media type.
pub async fn get_picture(State(shared): State<Arc<Shared>>) -> Response {
    match crate::daemon::picture::own(&shared) {
        Ok(Some((bytes, kind))) => ([(axum::http::header::CONTENT_TYPE, kind)], bytes).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, text::NO_PICTURE),
        Err(e) => internal(e),
    }
}

/// `PUT /settings/picture`: a PNG, JPEG or WebP picture of at most 45 KB as the body. Every
/// linked contact gets it by itself.
pub async fn put_picture(State(shared): State<Arc<Shared>>, body: axum::body::Bytes) -> Response {
    set_picture(&shared, Some(&body))
}

#[derive(Debug, Deserialize)]
pub struct ProposalQuery {
    pub agent: String,
}

/// `PUT /settings/picture/proposal?agent=<name>`: an agent proposes a picture, or with an empty
/// body no picture. It waits for the person's OK in Klopf's conversation.
pub async fn propose_picture(
    State(shared): State<Arc<Shared>>,
    Query(q): Query<ProposalQuery>,
    body: axum::body::Bytes,
) -> Response {
    if !crate::store::valid_agent_name(&q.agent) {
        return error(StatusCode::BAD_REQUEST, "No such agent.");
    }
    let bytes = (!body.is_empty()).then_some(&body[..]);
    match crate::daemon::picture::propose(&shared, &q.agent, bytes) {
        Ok(Ok(())) => (StatusCode::ACCEPTED, Json(serde_json::json!({ "waiting": true }))).into_response(),
        Ok(Err(invalid)) => error(StatusCode::BAD_REQUEST, &invalid.to_string()),
        Err(e) => internal(e),
    }
}

/// `DELETE /settings/picture`: no picture any more.
pub async fn delete_picture(State(shared): State<Arc<Shared>>) -> Response {
    set_picture(&shared, None)
}

fn set_picture(shared: &Shared, bytes: Option<&[u8]>) -> Response {
    match crate::daemon::picture::set_own(shared, bytes) {
        Ok(Ok(())) => match settings::read(shared) {
            Ok(s) => Json(s).into_response(),
            Err(e) => internal(e),
        },
        Ok(Err(invalid)) => error(StatusCode::BAD_REQUEST, &invalid.to_string()),
        Err(e) => internal(e),
    }
}

// ---------- invites and links ----------

#[derive(Debug, Default, Deserialize)]
pub struct InviteBody {
    /// An invite with a PIN.
    #[serde(default)]
    pub pin: bool,
}

/// `POST /invites`, with an optional body `{ "pin": true }`.
pub async fn create_invite(State(shared): State<Arc<Shared>>, body: Option<Json<InviteBody>>) -> Response {
    let pin = body.is_some_and(|Json(b)| b.pin);
    match linking::create_invite(&shared, pin) {
        Ok(invite) => (StatusCode::CREATED, Json(invite)).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct LinkRequest {
    pub target: String,
}

/// The answer to `POST /api/link` and to accepting a knock.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkAnswer {
    pub outcome: String,
    /// The contact's state, absent if they declined.
    pub state: Option<ContactState>,
    pub device_id: String,
    /// What to call the contact: nickname, name or short ID.
    pub name: String,
    /// The sentence to show a person.
    pub message: String,
}

pub fn link_answer(device_id: &str, r: &LinkResult) -> LinkAnswer {
    let name = r.contact.as_ref().map(Contact::display_name).unwrap_or_default();
    LinkAnswer {
        outcome: serde_json::to_value(r.outcome).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
        state: r.contact.as_ref().map(|c| c.state),
        device_id: device_id.to_owned(),
        name: name.clone(),
        message: match r.outcome {
            LinkOutcome::Linked => text::linked_with(&name),
            LinkOutcome::Knocked => text::KNOCKED.into(),
            LinkOutcome::InviteRefused => text::INVITE_REFUSED.into(),
            LinkOutcome::Declined => text::DECLINED.into(),
            LinkOutcome::PinNeeded => text::PIN_NEEDED.into(),
        },
    }
}

pub fn link_error(e: LinkError) -> Response {
    match e {
        LinkError::Internal(e) => internal(e),
        LinkError::NotSetUp => error(StatusCode::CONFLICT, text::SETUP_FIRST),
        other => error(StatusCode::CONFLICT, &other.to_string()),
    }
}

pub async fn link(State(shared): State<Arc<Shared>>, Json(req): Json<LinkRequest>) -> Response {
    let Some(target) = parse_target(&req.target) else {
        return error(StatusCode::BAD_REQUEST, text::NOT_A_LINK);
    };
    let device_id = target.device.to_string();
    match linking::link(&shared, target).await {
        Ok(r) => Json(link_answer(&device_id, &r)).into_response(),
        Err(e) => link_error(e),
    }
}

// ---------- contacts ----------

pub async fn contacts(State(shared): State<Arc<Shared>>) -> Response {
    match shared.store.contacts() {
        Ok(all) => Json(all).into_response(),
        Err(e) => internal(e),
    }
}

/// `GET /contacts/{id}`: one contact, by nickname, name or the start of its device ID.
pub async fn get_contact(State(shared): State<Arc<Shared>>, Path(reference): Path<String>) -> Response {
    match lookup(&shared, &reference) {
        Ok(c) => Json(c).into_response(),
        Err(resp) => resp,
    }
}

/// Finds the contact named in the path, or answers 404 or 409.
pub(super) fn lookup(shared: &Shared, reference: &str) -> Result<Contact, Response> {
    match shared.store.find_contact(reference) {
        Ok(Lookup::Found(c)) => Ok(*c),
        Ok(Lookup::NotFound) => Err(error(StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT)),
        Ok(Lookup::Ambiguous) => Err(error(StatusCode::CONFLICT, text::AMBIGUOUS_CONTACT)),
        Err(e) => Err(internal(e)),
    }
}

pub async fn accept(State(shared): State<Arc<Shared>>, Path(reference): Path<String>) -> Response {
    let contact = match lookup(&shared, &reference) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if !matches!(contact.state, ContactState::PendingIn | ContactState::Declined | ContactState::Accepted) {
        return error(StatusCode::CONFLICT, text::NO_KNOCK_TO_ANSWER);
    }
    let Some(device) = parse_device_id(&contact.device_id) else {
        return error(StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT);
    };
    match linking::open(&shared, device).await {
        Ok(r) => Json(link_answer(&contact.device_id, &r)).into_response(),
        Err(e) => link_error(e),
    }
}

pub async fn decline(State(shared): State<Arc<Shared>>, Path(reference): Path<String>) -> Response {
    let contact = match lookup(&shared, &reference) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if contact.state != ContactState::PendingIn {
        return error(StatusCode::CONFLICT, text::NO_KNOCK_TO_ANSWER);
    }
    set_state(&shared, contact, ContactState::Declined)
}

pub async fn block(State(shared): State<Arc<Shared>>, Path(reference): Path<String>) -> Response {
    match lookup(&shared, &reference) {
        Ok(c) => set_state(&shared, c, ContactState::Blocked),
        Err(resp) => resp,
    }
}

fn set_state(shared: &Shared, contact: Contact, state: ContactState) -> Response {
    match linking::refuse_contact(shared, &contact.device_id, state) {
        Ok(_) => contact_json(shared, &contact.device_id),
        Err(e) => internal(e),
    }
}

fn contact_json(shared: &Shared, device_id: &str) -> Response {
    match shared.store.contact(device_id) {
        Ok(Some(c)) => Json(c).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct ContactUpdate {
    /// Empty or null removes the nickname. Left out: unchanged.
    #[serde(default, deserialize_with = "double_option")]
    pub nickname: Option<Option<String>>,
    /// The accepted groups of files: `documents`, `images`, `code`. Left out: unchanged.
    #[serde(default)]
    pub types: Option<Vec<String>>,
    /// "Ask me before anything is sent to Anna". Left out: unchanged.
    #[serde(default, rename = "holdOutgoing")]
    pub hold_outgoing: Option<bool>,
    /// "Show me messages from Ben before my agents get them". Left out: unchanged.
    #[serde(default, rename = "holdIncoming")]
    pub hold_incoming: Option<bool>,
    /// "Get files from Ben without asking me". Left out: unchanged.
    #[serde(default, rename = "getFiles")]
    pub get_files: Option<bool>,
    /// "Ben may propose tasks" (SPEC-TASKS). Only for a verified contact. Left out: unchanged.
    #[serde(default, rename = "mayPropose")]
    pub may_propose: Option<bool>,
    /// The read tools of the contact's toolbox it may run at any time; empty: none. Left
    /// out: unchanged.
    #[serde(default)]
    pub diagnose: Option<Vec<String>>,
    /// "Lock everything from Ben". Left out: unchanged.
    #[serde(default)]
    pub locked: Option<bool>,
    /// The longest task this contact may propose, 1 to 365 days. Left out: unchanged.
    #[serde(default, rename = "maxDays")]
    pub max_days: Option<u32>,
}

pub async fn patch_contact(
    State(shared): State<Arc<Shared>>,
    Path(reference): Path<String>,
    Json(update): Json<ContactUpdate>,
) -> Response {
    let contact = match lookup(&shared, &reference) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // A value that cannot be right is refused before anything changes.
    if update.max_days.is_some_and(|d| !(1..=crate::tasks::proposal::MAX_DAYS).contains(&d)) {
        return error(StatusCode::BAD_REQUEST, text::BAD_MAX_DAYS);
    }
    if let Some(types) = &update.types {
        let mut groups = vec![];
        for t in types {
            match crate::daemon::typecheck::Group::parse(t) {
                Some(g) if !groups.contains(&g.as_str()) => groups.push(g.as_str()),
                Some(_) => {}
                None => return error(StatusCode::BAD_REQUEST, text::BAD_TYPES),
            }
        }
        if let Err(e) = shared.store.set_contact_types(&contact.device_id, &groups) {
            return internal(e);
        }
        shared.bump();
    }
    if let Some(on) = update.hold_outgoing {
        if let Err(e) = shared.store.set_hold_outgoing(&contact.device_id, on) {
            return internal(e);
        }
        shared.bump();
    }
    if let Some(on) = update.may_propose {
        match crate::daemon::tasks::set_may_propose(&shared, &contact, on) {
            Ok(Ok(())) => {}
            Ok(Err(e @ crate::daemon::tasks::SwitchError::NotVerified)) => {
                return error(StatusCode::BAD_REQUEST, &e.to_string());
            }
            Ok(Err(e)) => return error(StatusCode::CONFLICT, &e.to_string()),
            Err(e) => return internal(e),
        }
    }
    if let Some(tools) = &update.diagnose {
        match crate::daemon::diagnosis::set(&shared, &contact, tools) {
            Ok(Ok(())) => {}
            Ok(Err(e @ crate::daemon::diagnosis::DiagnoseError::NotARead(_))) => {
                return error(StatusCode::BAD_REQUEST, &e.to_string());
            }
            Ok(Err(e)) => return error(StatusCode::CONFLICT, &e.to_string()),
            Err(e) => return internal(e),
        }
    }
    if let Some(on) = update.locked
        && let Err(e) = crate::daemon::diagnosis::set_locked(&shared, &contact, on)
    {
        return internal(e);
    }
    if let Some(days) = update.max_days {
        if !(1..=crate::tasks::proposal::MAX_DAYS).contains(&days) {
            return error(StatusCode::BAD_REQUEST, text::BAD_MAX_DAYS);
        }
        if let Err(e) = shared.store.set_max_days(&contact.device_id, days) {
            return internal(e);
        }
        shared.bump();
    }
    if let Some(on) = update.hold_incoming {
        if let Err(e) = shared.store.set_hold_incoming(&contact.device_id, on) {
            return internal(e);
        }
        shared.bump();
    }
    if let Some(on) = update.get_files {
        if let Err(e) = shared.store.set_get_files(&contact.device_id, on) {
            return internal(e);
        }
        shared.bump();
    }
    if let Some(nickname) = &update.nickname {
        match set_nickname(&shared, &contact.device_id, nickname.as_deref()) {
            Ok(Ok(())) => {}
            Ok(Err(msg)) => return error(StatusCode::BAD_REQUEST, msg),
            Err(e) => return internal(e),
        }
    }
    contact_json(&shared, &contact.device_id)
}

/// Shared by the API and the web UI.
pub fn set_nickname(
    shared: &Shared,
    device_id: &str,
    nickname: Option<&str>,
) -> anyhow::Result<Result<(), &'static str>> {
    let nick: Option<String> = nickname
        .map(|n| n.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_owned())
        .filter(|n| !n.is_empty());
    if nick.as_ref().is_some_and(|n| n.chars().count() > settings::MAX_LEN) {
        return Ok(Err(text::NICKNAME_TOO_LONG));
    }
    shared.store.set_nickname(device_id, nick.as_deref())?;
    shared.bump();
    Ok(Ok(()))
}

pub async fn delete_contact(State(shared): State<Arc<Shared>>, Path(reference): Path<String>) -> Response {
    let contact = match lookup(&shared, &reference) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match linking::remove_contact(&shared, &contact.device_id) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => internal(e),
    }
}

/// `GET /api/contacts/{id}/agents`: asks the contact over the network.
pub async fn contact_agents(State(shared): State<Arc<Shared>>, Path(reference): Path<String>) -> Response {
    let contact = match lookup(&shared, &reference) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match fetch_contact_agents(&shared, &contact).await {
        Ok(list) => Json(list).into_response(),
        Err((status, msg)) => error(status, &msg),
    }
}

/// Shared by the API and the web UI: the list, or the status and sentence to show instead.
pub async fn fetch_contact_agents(
    shared: &Arc<Shared>,
    contact: &Contact,
) -> Result<Vec<AgentInfo>, (StatusCode, String)> {
    let name = contact.display_name();
    let Some(device) = parse_device_id(&contact.device_id) else {
        return Err((StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT.into()));
    };
    match agents::fetch(shared, device).await {
        Ok(list) => Ok(list),
        Err(FetchError::NotAContact) => Err((StatusCode::CONFLICT, text::NOT_LINKED.into())),
        Err(FetchError::Unreachable) => Err((StatusCode::BAD_GATEWAY, text::not_reachable(&name))),
        Err(FetchError::Rejected(code)) => Err((StatusCode::BAD_GATEWAY, text::reason(code, &name))),
        Err(FetchError::Internal(e)) => {
            tracing::error!("api: {e}");
            Err((StatusCode::INTERNAL_SERVER_ERROR, text::INTERNAL.into()))
        }
    }
}

// ---------- own agents ----------

pub async fn list_agents(State(shared): State<Arc<Shared>>) -> Response {
    match shared.store.agents() {
        Ok(all) => Json(all).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAgent {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// "When a message arrives". Left out: `nothing`, as for an agent that registers itself.
    #[serde(default)]
    pub on_message: Option<OnMessageUpdate>,
}

pub async fn add_agent(State(shared): State<Arc<Shared>>, Json(new): Json<NewAgent>) -> Response {
    match agents::add_with(&shared, &new.name, &new.description, new.on_message.as_ref(), ChangedBy::Api) {
        Ok(Ok(agent)) => (StatusCode::CREATED, Json(agent)).into_response(),
        Ok(Err(AgentError::Add(e @ (AddError::BadName | AddError::Reserved)))) => {
            error(StatusCode::BAD_REQUEST, &e.to_string())
        }
        Ok(Err(AgentError::Add(e @ AddError::Taken))) => error(StatusCode::CONFLICT, &e.to_string()),
        Ok(Err(AgentError::OnMessage(e))) => on_message_error(e),
        Err(e) => internal(e),
    }
}

/// `PUT /api/agents/{name}/on-message`: level, command, folder, triggers and minutes.
pub async fn put_on_message(
    State(shared): State<Arc<Shared>>,
    Path(name): Path<String>,
    Json(update): Json<OnMessageUpdate>,
) -> Response {
    match agents::set_on_message(&shared, &name, &update, ChangedBy::Api) {
        Ok(Ok(agent)) => Json(agent).into_response(),
        Ok(Err(e)) => on_message_error(e),
        Err(e) => internal(e),
    }
}

/// `POST /api/agents/{name}/on-message/resume`: ends a pause. 409 if it was not paused.
pub async fn resume_command(State(shared): State<Arc<Shared>>, Path(name): Path<String>) -> Response {
    let run = || -> anyhow::Result<Response> {
        if shared.store.agent(&name)?.is_none() {
            return Ok(error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT));
        }
        if !crate::daemon::runner::resume(&shared, &name)? {
            return Ok(error(StatusCode::CONFLICT, &text::command_not_paused(&name)));
        }
        Ok(Json(shared.store.agent(&name)?.expect("exists")).into_response())
    };
    run().unwrap_or_else(internal)
}

#[derive(Debug, Deserialize)]
pub struct RunsQuery {
    pub agent: String,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// `GET /api/runs?agent=<name>`: the runs of an agent, newest first.
pub async fn list_runs(State(shared): State<Arc<Shared>>, Query(q): Query<RunsQuery>) -> Response {
    let run = || -> anyhow::Result<Response> {
        if shared.store.agent(&q.agent)?.is_none() {
            return Ok(error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT));
        }
        Ok(Json(shared.store.runs(&q.agent, q.limit.unwrap_or(50).clamp(1, 500))?).into_response())
    };
    run().unwrap_or_else(internal)
}

fn on_message_error(e: OnMessageError) -> Response {
    let status = match e {
        OnMessageError::NoSuchAgent | OnMessageError::NoSuchContact => StatusCode::NOT_FOUND,
        OnMessageError::Ambiguous
        | OnMessageError::NotLinked
        | OnMessageError::NotVerified
        | OnMessageError::KlopfAgent => StatusCode::CONFLICT,
        OnMessageError::BadCommand | OnMessageError::BadCwd | OnMessageError::BadMinutes => StatusCode::BAD_REQUEST,
    };
    error_with_code(status, &e.to_string(), e.code())
}

pub async fn delete_agent(State(shared): State<Arc<Shared>>, Path(name): Path<String>) -> Response {
    match shared.store.is_klopf_agent(&name) {
        Ok(true) => return error(StatusCode::CONFLICT, text::KLOPF_AGENT_DELETE),
        Ok(false) => {}
        Err(e) => return internal(e),
    }
    match agents::delete(&shared, &name) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct Visibility {
    /// Contacts by device ID, nickname, unique name or ID prefix, or `*` for all contacts.
    pub contacts: Vec<String>,
}

/// `PUT /api/agents/{name}/visibility`: replaces the list.
pub async fn put_visibility(
    State(shared): State<Arc<Shared>>,
    Path(name): Path<String>,
    Json(v): Json<Visibility>,
) -> Response {
    match shared.store.agent(&name) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT),
        Err(e) => return internal(e),
    }
    // tasks, diagnose and the task agents: Klopf sets who sees them from the contact's switches.
    match shared.store.is_klopf_agent(&name) {
        Ok(true) => return error(StatusCode::CONFLICT, &text::klopf_agent_visibility(&name)),
        Ok(false) => {}
        Err(e) => return internal(e),
    }
    let mut ids = Vec::with_capacity(v.contacts.len());
    for reference in &v.contacts {
        if reference.trim() == ALL {
            match shared.store.is_app(&name) {
                Ok(true) => return error(StatusCode::CONFLICT, text::APP_NOT_EVERYONE),
                Ok(false) => {}
                Err(e) => return internal(e),
            }
            ids.push(ALL.to_owned());
            continue;
        }
        match lookup(&shared, reference) {
            Ok(c) if c.state == ContactState::Accepted => ids.push(c.device_id),
            Ok(_) => return error(StatusCode::CONFLICT, text::ONLY_LINKED),
            Err(resp) => return resp,
        }
    }
    if let Err(e) = agents::set_visibility(&shared, &name, &ids) {
        return internal(e);
    }
    match shared.store.agent(&name) {
        Ok(Some(a)) => Json(a).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT),
        Err(e) => internal(e),
    }
}

// ---------- messages ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewMessage {
    pub from: String,
    /// `contact/agent`, for example `ben/books`, or the contact alone, `ben`, for the person.
    pub to: String,
    pub text: String,
    #[serde(default)]
    pub reply_to: Option<String>,
    /// Only with `replyTo`: what that message asked for did not work. The text says why.
    #[serde(default)]
    pub failed: bool,
    /// A file in a folder the sending agent shares with the receiver.
    #[serde(default, rename = "ref")]
    pub file_ref: Option<NewRef>,
    /// The deadline for delivery in minutes, 1 to 1,440. Default 24 hours.
    #[serde(default)]
    pub deadline_minutes: Option<i64>,
}

/// `ref` of `POST /messages`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRef {
    pub share: String,
    pub path: String,
}

/// `ref` of an inbox item: a file the sender shares, to fetch with these values.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboxRef {
    /// `contact/agent` that shares it.
    pub from: String,
    pub share: String,
    pub path: String,
}

/// An outgoing message as the API shows it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingView {
    pub id: String,
    /// `queued`, `done`, `rejected` or `expired`.
    pub state: String,
    pub from: String,
    pub to: String,
    pub reply_to: Option<String>,
    pub created_at: String,
    pub deadline: String,
    pub done_at: Option<String>,
    /// The error code of a rejected message.
    pub error: Option<String>,
    /// The sentence for a person: why it was rejected, or what it waits for.
    pub reason: Option<String>,
    /// Only there when true: an answer that says that what was asked did not work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// What became of it, as the contact's Klopf says: `working`, `finished` or `stopped`. Only
    /// there while one of them holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
}

pub fn outgoing_view(shared: &Shared, m: &Message) -> anyhow::Result<OutgoingView> {
    let contacts = shared.store.contacts()?;
    let name = contacts
        .iter()
        .find(|c| c.device_id == m.contact)
        .map(Contact::display_name)
        .unwrap_or_else(|| crate::http::html::short(&m.contact).to_owned());
    let reason = match m.state.as_str() {
        "rejected" => Some(text::message_reason(m.error.as_deref().unwrap_or_default(), &name)),
        "queued" => Some(text::waiting_offline(&name)),
        "expired" => Some(text::GAVE_UP_AT_DEADLINE.into()),
        _ => None,
    };
    Ok(OutgoingView {
        id: m.id.clone(),
        state: m.state.clone(),
        from: m.from_agent.clone(),
        to: crate::daemon::messages::address(&contact_handle(&contacts, &m.contact), &m.to_agent),
        reply_to: m.reply_to.clone(),
        created_at: m.created_at.clone(),
        deadline: m.deadline.clone(),
        done_at: m.done_at.clone(),
        error: m.error.clone(),
        reason,
        failed: m.failed,
        progress: m.progress().map(|p| p.as_str().to_owned()),
    })
}

/// How long `POST /messages` waits for the first try before it answers `queued`.
pub(crate) const FIRST_TRY_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

pub async fn post_message(State(shared): State<Arc<Shared>>, Json(new): Json<NewMessage>) -> Response {
    let file_ref = new.file_ref.as_ref().map(|r| (r.share.as_str(), r.path.as_str()));
    let deadline = match new.deadline_minutes.map(messages::deadline_of_minutes) {
        None => None,
        Some(Some(d)) => Some(d),
        Some(None) => return error(StatusCode::BAD_REQUEST, text::BAD_DEADLINE_MINUTES),
    };
    let queued = messages::send_with_ref(
        &shared,
        &new.from,
        &new.to,
        &new.text,
        new.reply_to.as_deref(),
        new.failed,
        file_ref,
        deadline,
    );
    let m = match queued {
        Ok(Ok(m)) => m,
        Ok(Err(
            e @ (SendError::NoSuchAgent | SendError::NoSuchContact | SendError::NoShare | SendError::NotShared),
        )) => {
            return error_with_code(StatusCode::NOT_FOUND, &e.to_string(), e.code());
        }
        Ok(Err(e @ (SendError::NotLinked | SendError::Ambiguous))) => {
            return error(StatusCode::CONFLICT, &e.to_string());
        }
        Ok(Err(e @ SendError::NeedsUpdate)) => {
            return error_with_code(StatusCode::CONFLICT, &e.to_string(), e.code());
        }
        Ok(Err(e @ SendError::AgentHidden)) => {
            return error_with_code(StatusCode::FORBIDDEN, &e.to_string(), e.code());
        }
        Ok(Err(e)) => return error_with_code(StatusCode::BAD_REQUEST, &e.to_string(), e.code()),
        Err(e) => return internal(e),
    };
    let m = match messages::wait_for_outcome(&shared, m.seq, FIRST_TRY_WAIT).await {
        Ok(Some(now)) => now,
        Ok(None) => m,
        Err(e) => return internal(e),
    };
    match outgoing_view(&shared, &m) {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => internal(e),
    }
}

pub async fn get_message(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    match shared.store.outgoing(&id) {
        Ok(Some(m)) => match outgoing_view(&shared, &m) {
            Ok(v) => Json(v).into_response(),
            Err(e) => internal(e),
        },
        Ok(None) => error(StatusCode::NOT_FOUND, text::NO_SUCH_MESSAGE),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct InboxQuery {
    pub agent: String,
    /// The cursor: messages with a higher `pos`. Default: what the agent fetched last.
    pub after: Option<i64>,
    /// Seconds to wait when there is nothing new, at most 60.
    #[serde(default)]
    pub wait: u64,
    /// Read without moving the cursor and without waiting, for `klopf hook`, which marks
    /// what it printed with `POST /inbox/read`.
    #[serde(default)]
    pub peek: bool,
}

/// One inbox item, as the spec shows it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItem {
    pub seq: i64,
    /// The message's place in the inbox, for `after`. Can be higher than that of a message
    /// that arrived later: a held message gets its place when it is passed on.
    pub pos: i64,
    pub id: String,
    /// `contact/agent` of the sender.
    pub from: String,
    pub reply_to: Option<String>,
    pub received_at: String,
    /// The sender's deadline for delivery: shows whether the message was urgent or is stale.
    pub deadline: String,
    /// Always true: the text comes from another person or their agent.
    pub untrusted: bool,
    /// Only there when true: an answer that says that what you asked did not work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    pub text: String,
    /// A file the sender shares, to fetch with `klopf_fetch`.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub file_ref: Option<InboxRef>,
}

/// The most items one inbox call returns.
const INBOX_LIMIT: u32 = 100;
pub const MAX_WAIT: u64 = 60;

/// Shared by the API and the MCP server: new messages for an agent, waiting up to `wait`.
/// Records what was fetched, so the web UI stops counting it as unread.
pub async fn read_inbox(shared: &Shared, agent: &str, after: Option<i64>, wait: u64) -> anyhow::Result<Vec<InboxItem>> {
    read_inbox_with(shared, agent, after, wait, true).await
}

async fn read_inbox_with(
    shared: &Shared,
    agent: &str,
    after: Option<i64>,
    wait: u64,
    advance: bool,
) -> anyhow::Result<Vec<InboxItem>> {
    let mut arrivals = shared.inbox_seq.subscribe();
    // While this call waits, a new message goes to it and no level acts.
    let _waits = (wait > 0).then(|| shared.inbox_call_waits(agent));
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(wait.min(MAX_WAIT));
    let after = match after {
        Some(a) => a,
        None => shared.store.inbox_cursor(agent)?,
    };
    let found = loop {
        let found = shared.store.inbox(agent, after, INBOX_LIMIT)?;
        if !found.is_empty() || tokio::time::timeout_at(until, arrivals.changed()).await.is_err() {
            break found;
        }
    };
    if advance
        && let Some(pos) = found.last().and_then(|m| m.inbox_pos)
        && shared.store.advance_inbox_cursor(agent, pos)?
    {
        shared.bump();
    }
    let contacts = shared.store.contacts()?;
    Ok(found
        .into_iter()
        .map(|m| InboxItem {
            seq: m.seq,
            pos: m.inbox_pos.unwrap_or_default(),
            deadline: m.deadline.clone(),
            file_ref: m.ref_label.clone().zip(m.ref_path.clone()).map(|(share, path)| InboxRef {
                from: crate::daemon::messages::address(&contact_handle(&contacts, &m.contact), &m.from_agent),
                share,
                path,
            }),
            from: crate::daemon::messages::address(&contact_handle(&contacts, &m.contact), &m.from_agent),
            id: m.id,
            reply_to: m.reply_to,
            received_at: m.created_at,
            untrusted: true,
            failed: m.failed,
            text: m.text,
        })
        .collect())
}

pub async fn inbox(State(shared): State<Arc<Shared>>, Query(q): Query<InboxQuery>) -> Response {
    match shared.store.agent(&q.agent) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT),
        Err(e) => return internal(e),
    }
    let read = if q.peek {
        read_inbox_with(&shared, &q.agent, q.after, 0, false).await
    } else {
        read_inbox(&shared, &q.agent, q.after, q.wait).await
    };
    match read {
        Ok(items) => Json(items).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct MarkRead {
    pub agent: String,
    pub pos: i64,
}

/// `POST /inbox/read`: the agent's messages up to `pos` count as read. `pos` must be the
/// place of one of its messages. The cursor never goes back.
pub async fn mark_read(State(shared): State<Arc<Shared>>, Json(m): Json<MarkRead>) -> Response {
    let run = || -> anyhow::Result<Response> {
        if shared.store.agent(&m.agent)?.is_none() {
            return Ok(error(StatusCode::NOT_FOUND, text::NO_SUCH_AGENT));
        }
        let known = shared.store.inbox(&m.agent, m.pos - 1, 1)?.first().and_then(|x| x.inbox_pos) == Some(m.pos);
        if !known {
            return Ok(error(StatusCode::BAD_REQUEST, text::NO_SUCH_INBOX_POS));
        }
        if shared.store.advance_inbox_cursor(&m.agent, m.pos)? {
            shared.bump();
        }
        let cursor = shared.store.inbox_cursor(&m.agent)?;
        Ok(Json(serde_json::json!({ "agent": m.agent, "cursor": cursor })).into_response())
    };
    run().unwrap_or_else(internal)
}

// ---------- grants ----------

#[derive(Debug, Deserialize)]
pub struct GrantsQuery {
    pub direction: Option<String>,
    pub contact: Option<String>,
}

/// `GET /grants?direction=given&contact=<id>`.
pub async fn list_grants(State(shared): State<Arc<Shared>>, Query(q): Query<GrantsQuery>) -> Response {
    let direction = match q.direction.as_deref() {
        None | Some("given") => GrantDirection::Given,
        Some("received") => GrantDirection::Received,
        Some(_) => return error(StatusCode::BAD_REQUEST, text::BAD_DIRECTION),
    };
    let contact = match q.contact.as_deref().filter(|c| !c.is_empty()) {
        Some(reference) => match lookup(&shared, reference) {
            Ok(c) => Some(c.device_id),
            Err(resp) => return resp,
        },
        None => None,
    };
    match shared.store.grants(direction, contact.as_deref()) {
        Ok(list) => Json(list).into_response(),
        Err(e) => internal(e),
    }
}

/// A field that can be left out, or set to `null`.
pub(super) fn double_option<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateGrantBody {
    pub agent: Option<String>,
    pub contact: String,
    /// One agent name, or `*` for all agents of the contact.
    pub to_agent: String,
    pub label: String,
    pub path: String,
    #[serde(default)]
    pub exceptions: Vec<Exception>,
    /// A local date such as `2027-01-06`, or `null` for no end. Left out: 30 days.
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub expires: Option<Option<String>>,
    /// Sends a `grant.ask` in return. Comes with M12.
    #[serde(default)]
    pub ask_in_return: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedGrant {
    pub grant: Grant,
    /// Entries left out because of their names.
    pub skipped: u64,
    /// The own agent was hidden from the contact and is visible now.
    pub made_visible: bool,
}

fn grant_error(e: GrantError) -> Response {
    let status = match e {
        GrantError::NoSuchContact | GrantError::NoSuchGrant | GrantError::NoSuchAgent => StatusCode::NOT_FOUND,
        GrantError::Ambiguous
        | GrantError::LabelTaken
        | GrantError::LabelOfKlopf
        | GrantError::TooMany
        | GrantError::NotVerified(_) => StatusCode::CONFLICT,
        _ => StatusCode::BAD_REQUEST,
    };
    error_with_code(status, &e.to_string(), e.code())
}

fn until_of(expires: Option<Option<&str>>) -> Result<grants::Until, GrantError> {
    match expires {
        None => Ok(grants::Until::Days(grants::DEFAULT_DAYS)),
        Some(e) => grants::parse_until(e),
    }
}

/// `POST /grants`.
pub async fn create_grant(State(shared): State<Arc<Shared>>, Json(body): Json<CreateGrantBody>) -> Response {
    let until = match until_of(body.expires.as_ref().map(|e| e.as_deref())) {
        Ok(u) => u,
        Err(e) => return grant_error(e),
    };
    let req = grants::CreateGrant {
        agent: body.agent,
        contact: body.contact,
        to_agent: body.to_agent,
        label: body.label,
        folder: body.path,
        exceptions: body.exceptions,
        until,
        ask_in_return: body.ask_in_return,
    };
    match grants::create(&shared, req) {
        Ok(Ok(created)) => {
            let folder = created.grant.path.clone().unwrap_or_default();
            let exceptions = created.grant.exceptions.clone().unwrap_or_default();
            let summary =
                tokio::task::spawn_blocking(move || grants::summarize(std::path::Path::new(&folder), &exceptions))
                    .await
                    .unwrap_or_default();
            let answer =
                CreatedGrant { grant: created.grant, skipped: summary.skipped, made_visible: created.made_visible };
            (StatusCode::CREATED, Json(answer)).into_response()
        }
        Ok(Err(e)) => grant_error(e),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeGrantBody {
    /// A local date, or `null` for no end. Left out: unchanged.
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub expires: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exceptions: Option<Vec<Exception>>,
}

/// `PATCH /grants/{id}`.
pub async fn change_grant(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Json(body): Json<ChangeGrantBody>,
) -> Response {
    let until = match body.expires.as_ref().map(|e| grants::parse_until(e.as_deref())).transpose() {
        Ok(u) => u,
        Err(e) => return grant_error(e),
    };
    match grants::change(&shared, &id, grants::ChangeGrant { until, exceptions: body.exceptions }) {
        Ok(Ok(g)) => Json(g).into_response(),
        Ok(Err(e)) => grant_error(e),
        Err(e) => internal(e),
    }
}

/// `DELETE /grants/{id}`: ends a given grant now.
pub async fn end_grant(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    match grants::end(&shared, &id) {
        Ok(Ok(g)) => Json(g).into_response(),
        Ok(Err(e)) => grant_error(e),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct FoldersQuery {
    pub path: Option<String>,
    pub files: Option<String>,
}

/// `GET /folders?path=<absolute path>&files=1`.
pub async fn folders(Query(q): Query<FoldersQuery>) -> Response {
    let files = q.files.as_deref() == Some("1");
    let listing = tokio::task::spawn_blocking(move || grants::list_folder(q.path.as_deref(), files)).await;
    match listing {
        Ok(Some(l)) => Json(l).into_response(),
        _ => error_with_code(StatusCode::BAD_REQUEST, grants::forbidden_sentence(grants::Forbidden::NotAFolder), None),
    }
}

// ---------- errors ----------

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
    /// A local error code of SPEC-STAGE2, where one applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The message the error is about, where one was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// `POST /conversations/{id}/continue`: the conversation of a message may start the command
/// again, for as many messages as the limit says. `id` is the ID of any of its messages.
pub async fn continue_conversation(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    let done = (|| -> anyhow::Result<Option<i64>> {
        let Some(seq) = shared.store.message_seq(&id)? else { return Ok(None) };
        let Some((thread, _)) = shared.store.conversation_size(seq)? else { return Ok(None) };
        let limit = shared.store.continue_conversation(thread)?;
        tracing::info!(thread, "conversation continued");
        shared.bump();
        Ok(Some(limit))
    })();
    match done {
        Ok(Some(limit)) => {
            let message = shared.store.limit().map(text::conversation_continued).unwrap_or_default();
            Json(serde_json::json!({ "limit": limit, "message": message })).into_response()
        }
        Ok(None) => error(StatusCode::NOT_FOUND, text::MESSAGE_GONE),
        Err(e) => internal(e),
    }
}

pub fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(ApiError { error: message.into(), code: None, id: None })).into_response()
}

pub fn error_with_code(status: StatusCode, message: &str, code: Option<&str>) -> Response {
    (status, Json(ApiError { error: message.into(), code: code.map(str::to_owned), id: None })).into_response()
}

pub(super) fn internal(e: anyhow::Error) -> Response {
    tracing::error!("api: {e:#}");
    error(StatusCode::INTERNAL_SERVER_ERROR, text::INTERNAL)
}
