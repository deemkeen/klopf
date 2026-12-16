//! Asking a contact's agent for a folder (SPEC-STAGE2, "Asking for a folder"), and holding
//! what own agents send (SPEC-STAGE2, "Holding outgoing messages").
//!
//! An ask travels like a message: queued, sent with the same `id` and the same backoff, until
//! a deadline of 24 hours. With the contact's hold switch on it waits as `held` until the
//! person clicks Send. The asker learns nothing about the decision.

use std::{sync::Arc, time::Duration};

use anyhow::Result;
use chrono::Utc;
use iroh::EndpointId;

use super::{
    Shared,
    linking::{after, before},
    messages::{DEFAULT_DEADLINE, backoff, valid_id},
    peer::PeerError,
};
use crate::{
    proto::{
        feature,
        link::parse_device_id,
        msg::{ErrorCode, ErrorMsg, GrantAsk, Msg, ResultMsg, Retry, new_id, now},
    },
    store::{Ask, AskReceived, Contact, ContactState, Lookup, valid_agent_name},
};

/// A held item that is not decided within this time ends as `expired`.
pub const HELD_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// The note of the checkbox "Ask Anna for a folder in return".
pub const IN_RETURN_NOTE: &str = "A folder for results, please.";
const SEND_TIMEOUT: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AskError {
    #[error("You have no agent with that name.")]
    NoSuchAgent,
    #[error("Write the receiver as contact/agent, for example ben/books.")]
    BadTarget,
    #[error("There is no contact with that name or ID.")]
    NoSuchContact,
    #[error("More than one contact fits. Use more characters of the device ID.")]
    Ambiguous,
    #[error("You can only ask linked contacts.")]
    NotLinked,
    #[error("The note is too long. Use at most 280 bytes.")]
    TooLong,
    #[error("This agent is hidden from this contact. Your user can show it under Advanced, in Agents.")]
    AgentHidden,
}

impl AskError {
    /// The local error code of SPEC-STAGE2, where one applies.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            AskError::AgentHidden => Some("agent_hidden"),
            _ => None,
        }
    }
}

/// Whether what `from` sends to `contact` is held. With the hold switch on, only agents the
/// person made visible to the contact may send to it at all.
pub fn held_for(shared: &Shared, contact: &Contact, from: &str) -> Result<Result<bool, AskError>> {
    // "Ask me before it sends" of an app (SPEC-APPS) holds as the contact's switch does.
    let app_asks = shared.store.app(from)?.is_some_and(|a| a.ask_first);
    if !contact.hold_outgoing && !app_asks {
        return Ok(Ok(false));
    }
    let visible = shared.store.agent(from)?.is_some_and(|a| a.visible_to_contact(&contact.device_id));
    Ok(if visible { Ok(true) } else { Err(AskError::AgentHidden) })
}

/// Queues an ask from an own agent to `contact/agent`, held if the hold switch is on.
pub fn ask(shared: &Shared, from: &str, to: &str, note: &str) -> Result<Result<Ask, AskError>> {
    if shared.store.agent(from)?.is_none() {
        return Ok(Err(AskError::NoSuchAgent));
    }
    let Some((contact_ref, agent)) = to.trim().rsplit_once('/') else {
        return Ok(Err(AskError::BadTarget));
    };
    if !valid_agent_name(agent) || contact_ref.trim().is_empty() {
        return Ok(Err(AskError::BadTarget));
    }
    let contact = match shared.store.find_contact(contact_ref)? {
        Lookup::Found(c) if c.state == ContactState::Accepted => *c,
        Lookup::Found(_) => return Ok(Err(AskError::NotLinked)),
        Lookup::NotFound => return Ok(Err(AskError::NoSuchContact)),
        Lookup::Ambiguous => return Ok(Err(AskError::Ambiguous)),
    };
    ask_contact(shared, from, &contact, agent, note)
}

/// As [`ask`], for a contact already found.
pub fn ask_contact(
    shared: &Shared,
    from: &str,
    contact: &Contact,
    agent: &str,
    note: &str,
) -> Result<Result<Ask, AskError>> {
    if note.len() > GrantAsk::MAX_NOTE {
        return Ok(Err(AskError::TooLong));
    }
    let held = match held_for(shared, contact, from)? {
        Ok(h) => h,
        Err(e) => return Ok(Err(e)),
    };
    let a = shared.store.queue_ask(&new_id(), &contact.device_id, from, agent, note, held, &after(DEFAULT_DEADLINE))?;
    tracing::info!(peer = %crate::http::html::short(&contact.device_id), from, to = agent, held, "ask queued");
    shared.bump();
    if held {
        super::notices::notify(shared, super::notices::Cause::HeldWaits);
    } else {
        shared.ask_wakeup.notify_one();
    }
    Ok(Ok(a))
}

/// Send or Discard for a held ask. Returns false if it is not held.
pub fn decide_held(shared: &Shared, seq: i64, send: bool) -> Result<bool> {
    let done = shared.store.decide_held_ask(seq, send, &after(DEFAULT_DEADLINE))?;
    if done {
        shared.bump();
        if send {
            shared.ask_wakeup.notify_one();
        }
        tracing::info!(seq, send, "held ask decided");
    }
    Ok(done)
}

/// Dismisses an open incoming ask. Returns false if it is not open.
pub fn dismiss(shared: &Shared, seq: i64) -> Result<bool> {
    let done = shared.store.dismiss_ask(seq)?;
    if done {
        shared.bump();
    }
    Ok(done)
}

// ---------- the responder ----------

/// `grant.ask` from `remote`.
pub(crate) fn handle_ask(shared: &Shared, remote: EndpointId, ask: GrantAsk) -> Msg {
    let id = ask.id.clone();
    let err = |code: ErrorCode| Msg::Error(ErrorMsg::new(code, Some(id.clone())));
    if let Some(refusal) = super::grants::admit(shared, remote, Some(&ask.id)) {
        return refusal;
    }
    if !valid_id(&ask.id) || !valid_agent_name(&ask.from) || !valid_agent_name(&ask.to) {
        return err(ErrorCode::BadRequest);
    }
    let device = remote.to_string();
    // 1. A hidden agent and a missing one get the same answer.
    match shared.store.agent(&ask.to) {
        Ok(Some(a)) if a.visible_to_contact(&device) => {}
        Ok(_) => return err(ErrorCode::NotFound),
        Err(e) => {
            tracing::error!("asks: {e:#}");
            return err(ErrorCode::Internal);
        }
    }
    // 2.
    if ask.note.len() > GrantAsk::MAX_NOTE {
        return err(ErrorCode::TooLarge);
    }
    // 3., and stored.
    match shared.store.receive_ask(&device, &ask.id, &ask.from, &ask.to, &ask.note) {
        Ok(AskReceived::New(seq)) => {
            tracing::info!(peer = %remote.fmt_short(), from = %ask.from, to = %ask.to, seq, "ask for a folder received");
            shared.bump();
            let from = shared.store.contact(&device).ok().flatten().map(|c| c.display_name()).unwrap_or_default();
            super::notices::notify(shared, super::notices::Cause::AskForFolder { from });
            Msg::Result(ResultMsg::done(&ask.id))
        }
        Ok(AskReceived::Known) => Msg::Result(ResultMsg::done(&ask.id)),
        Ok(AskReceived::Busy) => err(ErrorCode::Busy),
        Err(e) => {
            tracing::error!("asks: {e:#}");
            err(ErrorCode::Internal)
        }
    }
}

// ---------- the sender ----------

/// Sends queued asks until each is answered or its deadline passes, and ends held items after
/// 7 days.
pub fn spawn_ask_sender(shared: Arc<Shared>) {
    tokio::spawn(async move {
        loop {
            if let Err(e) = round(&shared).await {
                tracing::error!("asks: {e:#}");
            }
            let wait = match shared.store.next_ask_event() {
                Ok(Some(t)) => chrono::DateTime::parse_from_rfc3339(&t)
                    .ok()
                    .and_then(|t| t.with_timezone(&Utc).signed_duration_since(Utc::now()).to_std().ok())
                    .unwrap_or_default(),
                _ => IDLE,
            }
            .clamp(Duration::from_millis(500), IDLE);
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = shared.ask_wakeup.notified() => {}
                _ = shared.endpoint.closed() => break,
            }
        }
    });
}

async fn round(shared: &Arc<Shared>) -> Result<()> {
    let now = now();
    let mut changed = shared.store.expire_asks(&now, &before(HELD_TTL))? > 0;
    changed |= shared.store.expire_held_messages(&before(HELD_TTL))? > 0;
    if changed {
        shared.bump();
    }
    let mut by_contact: std::collections::HashMap<String, Vec<Ask>> = Default::default();
    for a in shared.store.due_asks(&now)? {
        by_contact.entry(a.contact.clone()).or_default().push(a);
    }
    for (contact, asks) in by_contact {
        let shared = shared.clone();
        tokio::spawn(async move {
            if let Err(e) = deliver(&shared, &contact, asks).await {
                tracing::error!("asks: {e:#}");
            }
        });
    }
    Ok(())
}

async fn deliver(shared: &Shared, contact: &str, asks: Vec<Ask>) -> Result<()> {
    let store = &shared.store;
    let finish = |a: &Ask, state: &str, code: Option<&str>| -> Result<()> {
        store.finish_ask(a.seq, state, code)?;
        shared.bump();
        Ok(())
    };
    let retry = |a: &Ask, wait: Duration| store.retry_ask(a.seq, &after(wait), a.tries + 1);
    let device = match (store.contact(contact)?, parse_device_id(contact)) {
        (Some(c), Some(d)) if c.state == ContactState::Accepted => d,
        _ => {
            for a in &asks {
                finish(a, "rejected", Some(ErrorCode::UnknownContact.as_str()))?;
            }
            return Ok(());
        }
    };
    let peer = match tokio::time::timeout(SEND_TIMEOUT, shared.connect(device)).await {
        Ok(Ok(p)) => p,
        _ => {
            shared.unreachable(contact);
            for a in &asks {
                retry(a, backoff(a.tries + 1))?;
            }
            return Ok(());
        }
    };
    if !peer.remote_hello().known_features().contains(&feature::GRANTS) {
        peer.close();
        for a in &asks {
            finish(a, "rejected", Some(super::fetches::codes::NEEDS_UPDATE))?;
        }
        return Ok(());
    }
    for (i, a) in asks.iter().enumerate() {
        if a.deadline.as_deref().is_some_and(|d| d <= now().as_str()) {
            finish(a, "expired", None)?;
            continue;
        }
        let frame = Msg::GrantAsk(GrantAsk {
            id: a.id.clone(),
            from: a.own_agent.clone(),
            to: a.peer_agent.clone(),
            note: a.note.clone(),
        });
        match tokio::time::timeout(SEND_TIMEOUT, peer.exchange(&frame)).await {
            Ok(Ok(Msg::Result(r))) if r.id == a.id => {
                finish(a, "done", None)?;
                tracing::info!(peer = %device.fmt_short(), seq = a.seq, "ask delivered");
            }
            Ok(Err(PeerError::Rejected(e))) if e.code == ErrorCode::Busy && e.retry_after.is_some() => {
                retry(a, Duration::from_secs(e.retry_after.unwrap_or(60)).min(super::messages::RETRY_CAP))?;
            }
            Ok(Err(PeerError::Rejected(e))) if e.retry == Retry::Later && e.code != ErrorCode::Busy => {
                retry(a, backoff(a.tries + 1))?;
            }
            Ok(Err(PeerError::Rejected(e))) => {
                // `busy` without a wait is the responder's check 3: an ask is open already.
                tracing::info!(peer = %device.fmt_short(), seq = a.seq, code = e.code.as_str(), "ask rejected");
                finish(a, "rejected", Some(e.code.as_str()))?;
            }
            _ => {
                for later in &asks[i..] {
                    retry(later, backoff(later.tries + 1))?;
                }
                break;
            }
        }
    }
    peer.close();
    Ok(())
}
