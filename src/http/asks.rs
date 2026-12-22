//! The API paths of M12 (SPEC-STAGE2, "Local HTTP API"): asks for a folder, held items, PINs
//! and the reminder before an end date.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use super::{
    api::{error, error_with_code},
    text,
};
use crate::{
    daemon::{
        Shared,
        asks::{self, AskError},
        grants,
        messages::{self, contact_handle},
        pin::{self, Verify, VerifyError},
    },
    proto::link::parse_device_id,
    store::{Ask, Contact, ContactState, Lookup, Message},
};

fn internal(e: anyhow::Error) -> Response {
    tracing::error!("api: {e:#}");
    error(StatusCode::INTERNAL_SERVER_ERROR, text::INTERNAL)
}

fn ask_error(e: AskError) -> Response {
    let status = match e {
        AskError::NoSuchAgent | AskError::NoSuchContact => StatusCode::NOT_FOUND,
        AskError::Ambiguous | AskError::NotLinked => StatusCode::CONFLICT,
        AskError::AgentHidden => StatusCode::FORBIDDEN,
        _ => StatusCode::BAD_REQUEST,
    };
    error_with_code(status, &e.to_string(), e.code())
}

// ---------- asks ----------

#[derive(Debug, Deserialize)]
pub struct NewAsk {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskAnswer {
    pub id: String,
    pub state: String,
}

/// `POST /asks`.
pub async fn post_ask(State(shared): State<Arc<Shared>>, Json(new): Json<NewAsk>) -> Response {
    match asks::ask(&shared, &new.from, &new.to, &new.note) {
        Ok(Ok(a)) => (StatusCode::CREATED, Json(AskAnswer { id: a.id, state: a.state })).into_response(),
        Ok(Err(e)) => ask_error(e),
        Err(e) => internal(e),
    }
}

/// One ask, as listed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskView {
    pub seq: i64,
    pub id: String,
    pub direction: String,
    /// The contact, as an agent writes it.
    pub contact: String,
    pub own_agent: String,
    pub peer_agent: String,
    /// Text from another device for an incoming ask. Never given to an agent.
    pub note: String,
    pub state: String,
    pub error: Option<String>,
    pub created_at: String,
}

pub fn ask_view(contacts: &[Contact], a: Ask) -> AskView {
    AskView {
        contact: contact_handle(contacts, &a.contact),
        seq: a.seq,
        id: a.id,
        direction: a.direction,
        own_agent: a.own_agent,
        peer_agent: a.peer_agent,
        note: a.note,
        state: a.state,
        error: a.error,
        created_at: a.created_at,
    }
}

#[derive(Debug, Deserialize)]
pub struct AsksQuery {
    pub direction: Option<String>,
}

/// `GET /asks?direction=in`: newest first.
pub async fn list_asks(State(shared): State<Arc<Shared>>, Query(q): Query<AsksQuery>) -> Response {
    let direction = match q.direction.as_deref() {
        None | Some("") | Some("in") => "in",
        Some("out") => "out",
        Some(_) => return error(StatusCode::BAD_REQUEST, text::BAD_ASK_DIRECTION),
    };
    let list = (|| -> anyhow::Result<Vec<AskView>> {
        let contacts = shared.store.contacts()?;
        Ok(shared.store.asks(direction, &[], 500)?.into_iter().map(|a| ask_view(&contacts, a)).collect())
    })();
    match list {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

/// `POST /asks/{seq}/dismiss`.
pub async fn dismiss_ask(State(shared): State<Arc<Shared>>, Path(seq): Path<i64>) -> Response {
    match asks::dismiss(&shared, seq) {
        Ok(true) => Json(AskAnswer { id: seq.to_string(), state: "dismissed".into() }).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, text::NO_SUCH_ASK),
        Err(e) => internal(e),
    }
}

// ---------- held items ----------

/// A held message or ask.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldItem {
    /// `message` or `ask`, held before sending, or `message_in`, an incoming message held
    /// before it enters an inbox.
    pub kind: String,
    pub seq: i64,
    pub id: String,
    /// The own agent, or `contact/agent` for `message_in`.
    pub from: String,
    /// `contact/agent`, or the own agent for `message_in`.
    pub to: String,
    /// The message's full text, or the ask's note.
    pub text: String,
    /// Only there when true: an answer that says that what was asked did not work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    pub created_at: String,
    /// The sentence the web UI shows.
    pub sentence: String,
    /// The text file an app's message brings. It goes to the contact with the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<HeldFile>,
    /// The contact's device ID: in whose conversation it waits.
    #[serde(skip, default)]
    pub contact: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeldFile {
    pub name: String,
    /// In bytes.
    pub size: usize,
    /// Of a text file of at most 100,000 bytes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

fn held_file(shared: &Shared, m: &Message) -> anyhow::Result<Option<HeldFile>> {
    use crate::daemon::{app_files, typecheck};
    let Some((name, size)) = shared.store.held_file_head(m.seq)? else {
        // In the contact's folder already, when Klopf ended between that and the message.
        let placed = app_files::placed_size(shared, m);
        return Ok(m.ref_path.clone().zip(placed).map(|(name, size)| HeldFile { name, size, text: None }));
    };
    let text = if typecheck::is_text_name(&name) && size <= app_files::MAX_GIVEN {
        shared.store.held_file(m.seq)?.and_then(|(_, bytes)| String::from_utf8(bytes).ok())
    } else {
        None
    };
    Ok(Some(HeldFile { name, size, text }))
}

pub fn held_items(shared: &Shared) -> anyhow::Result<Vec<HeldItem>> {
    let contacts = shared.store.contacts()?;
    let to = |contact: &str, agent: &str| format!("{}/{agent}", contact_handle(&contacts, contact));
    let mut items: Vec<HeldItem> = shared
        .store
        .held_messages()?
        .into_iter()
        .map(|m: Message| {
            let to = to(&m.contact, &m.to_agent);
            let file = held_file(shared, &m)?;
            Ok(HeldItem {
                file,
                kind: "message".into(),
                sentence: text::held_message(&m.from_agent, &to),
                contact: m.contact.clone(),
                seq: m.seq,
                id: m.id,
                from: m.from_agent,
                to,
                text: m.text,
                failed: m.failed,
                created_at: m.created_at,
            })
        })
        .collect::<anyhow::Result<_>>()?;
    items.extend(shared.store.held_asks()?.into_iter().map(|a| {
        let to = to(&a.contact, &a.peer_agent);
        HeldItem {
            kind: "ask".into(),
            file: None,
            sentence: text::held_ask(&a.own_agent, &to),
            contact: a.contact.clone(),
            seq: a.seq,
            id: a.id,
            from: a.own_agent,
            to,
            text: a.note,
            failed: false,
            created_at: a.created_at,
        }
    }));
    items.extend(shared.store.held_incoming()?.into_iter().map(|m| {
        let from = crate::daemon::messages::address(&contact_handle(&contacts, &m.contact), &m.from_agent);
        HeldItem {
            kind: "message_in".into(),
            file: None,
            sentence: text::sent_sentence(&from, &m.to_agent),
            contact: m.contact.clone(),
            seq: m.seq,
            id: m.id,
            from,
            to: m.to_agent,
            text: m.text,
            failed: m.failed,
            created_at: m.created_at,
        }
    }));
    items.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(items)
}

/// `GET /held`: held messages and asks, outgoing and incoming, oldest first.
pub async fn list_held(State(shared): State<Arc<Shared>>) -> Response {
    match held_items(&shared) {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeldDecision {
    pub seq: i64,
    pub state: String,
}

fn held_answer(done: anyhow::Result<bool>, seq: i64, send: bool) -> Response {
    match done {
        Ok(true) => {
            let state = if send { "queued" } else { "rejected" };
            Json(HeldDecision { seq, state: state.into() }).into_response()
        }
        Ok(false) => error(StatusCode::NOT_FOUND, text::NO_SUCH_HELD),
        Err(e) => internal(e),
    }
}

/// `POST /messages/{seq}/send`, `/pass` and `/discard`. Send is for a held outgoing message,
/// Pass on for a held incoming one, Discard for both.
pub async fn decide_message(State(shared): State<Arc<Shared>>, Path((seq, decision)): Path<(i64, String)>) -> Response {
    let incoming = match shared.store.message(seq) {
        Ok(m) => m.is_some_and(|m| m.direction.is_in()),
        Err(e) => return internal(e),
    };
    if incoming {
        let (done, state) = match decision.as_str() {
            "pass" => (messages::pass_held_incoming(&shared, seq), "received"),
            "discard" => (messages::discard_held_incoming(&shared, seq), "discarded"),
            _ => return error(StatusCode::NOT_FOUND, text::NO_SUCH_HELD),
        };
        return match done {
            Ok(true) => Json(HeldDecision { seq, state: state.into() }).into_response(),
            Ok(false) => error(StatusCode::NOT_FOUND, text::NO_SUCH_HELD),
            Err(e) => internal(e),
        };
    }
    let send = match decision.as_str() {
        "send" => true,
        "discard" => false,
        _ => return error(StatusCode::NOT_FOUND, text::NO_SUCH_HELD),
    };
    match messages::decide_held(&shared, seq, send).await {
        Ok(Err(why)) => error(StatusCode::CONFLICT, &why),
        Ok(Ok(done)) => held_answer(Ok(done), seq, send),
        Err(e) => held_answer(Err(e), seq, send),
    }
}

/// `POST /asks/{seq}/send` and `/discard`.
pub async fn decide_ask(State(shared): State<Arc<Shared>>, Path((seq, decision)): Path<(i64, String)>) -> Response {
    let send = match decision.as_str() {
        "send" => true,
        "discard" => false,
        "dismiss" => return dismiss_ask(State(shared), Path(seq)).await,
        _ => return error(StatusCode::NOT_FOUND, text::NO_SUCH_HELD),
    };
    held_answer(asks::decide_held(&shared, seq, send), seq, send)
}

// ---------- PINs ----------

fn linked_contact(shared: &Shared, reference: &str, pending_ok: bool) -> Result<Contact, Response> {
    let found = shared.store.find_contact(reference);
    match found {
        Ok(Lookup::Found(c)) if c.state == ContactState::Accepted => Ok(*c),
        Ok(Lookup::Found(c)) if pending_ok && c.state == ContactState::PendingOut => Ok(*c),
        Ok(Lookup::Found(_)) => Err(error(StatusCode::CONFLICT, text::NOT_LINKED)),
        Ok(Lookup::NotFound) => Err(error(StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT)),
        Ok(Lookup::Ambiguous) => Err(error(StatusCode::CONFLICT, text::AMBIGUOUS_CONTACT)),
        Err(e) => Err(internal(e)),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinAnswer {
    pub pin: String,
    pub expires_at: String,
}

/// `POST /contacts/{id}/pin`: a PIN for this contact, for 10 minutes.
pub async fn create_pin(State(shared): State<Arc<Shared>>, Path(reference): Path<String>) -> Response {
    let c = match linked_contact(&shared, &reference, false) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match pin::create_contact_pin(&shared, &c.device_id) {
        Ok((pin, expires_at)) => (StatusCode::CREATED, Json(PinAnswer { pin, expires_at })).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct VerifyBody {
    pub pin: String,
}

/// The answer to `/verify`: `state` is `verified`, `pin_wrong` with `triesLeft`, `invite_ended`
/// or `no_pin`, with the sentence for a person.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyAnswer {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries_left: Option<u32>,
    pub message: String,
}

pub fn verify_answer(v: &Verify, name: &str) -> VerifyAnswer {
    let (state, tries_left, message) = match v {
        Verify::Verified => ("verified", None, text::verified_with(name)),
        Verify::PinWrong { tries_left: 0 } => ("pin_wrong", Some(0), text::pin_ended(name)),
        Verify::PinWrong { tries_left } => ("pin_wrong", Some(*tries_left), text::pin_wrong(*tries_left)),
        Verify::InviteEnded => ("invite_ended", None, text::INVITE_ENDED.to_owned()),
        Verify::NoPin => ("no_pin", None, text::no_open_pin(name)),
    };
    VerifyAnswer { state: state.into(), tries_left, message }
}

/// The sentence for a check that could not run.
pub fn verify_error_sentence(e: &VerifyError, name: &str) -> String {
    match e {
        VerifyError::NotAPin => text::TYPE_SIX_DIGITS.into(),
        VerifyError::NoContact => text::NOT_LINKED.into(),
        VerifyError::Outdated => text::needs_update(name),
        VerifyError::Unreachable => text::not_reachable(name),
        VerifyError::Busy => text::reason(crate::proto::msg::ErrorCode::Busy, name),
        VerifyError::Internal(_) => text::INTERNAL.into(),
    }
}

/// `POST /contacts/{id}/verify`: runs the PIN check with the contact, or with the device of an
/// invite that needs a PIN.
pub async fn verify(
    State(shared): State<Arc<Shared>>,
    Path(reference): Path<String>,
    Json(body): Json<VerifyBody>,
) -> Response {
    let c = match linked_contact(&shared, &reference, true) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Some(device) = parse_device_id(&c.device_id) else {
        return error(StatusCode::NOT_FOUND, text::NO_SUCH_CONTACT);
    };
    let name = c.display_name();
    match pin::verify(&shared, device, &body.pin).await {
        Ok(v) => {
            let name = shared.store.contact(&c.device_id).ok().flatten().map(|c| c.display_name()).unwrap_or(name);
            Json(verify_answer(&v, &name)).into_response()
        }
        Err(VerifyError::Internal(e)) => internal(e),
        Err(e) => {
            let status = match e {
                VerifyError::NotAPin => StatusCode::BAD_REQUEST,
                VerifyError::NoContact => StatusCode::CONFLICT,
                VerifyError::Busy => StatusCode::TOO_MANY_REQUESTS,
                _ => StatusCode::BAD_GATEWAY,
            };
            error(status, &verify_error_sentence(&e, &name))
        }
    }
}

// ---------- the reminder ----------

/// A share that ends within three days.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndingView {
    pub id: String,
    pub label: String,
    pub contact: String,
    pub expires_at: String,
    pub days: i64,
    pub sentence: String,
}

pub fn ending_views(shared: &Shared) -> anyhow::Result<Vec<EndingView>> {
    let contacts = shared.store.contacts()?;
    Ok(grants::ending(shared)?
        .into_iter()
        .map(|e| EndingView {
            sentence: text::share_ends_in(&e.grant.label, &e.name, e.days),
            id: e.grant.id,
            label: e.grant.label,
            contact: contact_handle(&contacts, &e.grant.contact),
            expires_at: e.grant.expires_at.unwrap_or_default(),
            days: e.days,
        })
        .collect())
}
