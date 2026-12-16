//! Linking: invites, knocks, and what each side stores.
//!
//! The knocking side sends `knock` and stores the other device as `pending_out` until it is
//! answered. The knocked side answers by the rules in the spec:
//!
//! - a blocked device gets no answer,
//! - a known device gets its current state,
//! - a knock from a device we are knocking at ourselves is mutual consent: accepted,
//! - a valid invite is used up and the device is accepted,
//! - anything else is stored as `pending_in` and answered `pending`.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use chrono::Utc;
use iroh::EndpointId;
use serde::Serialize;

use super::{Shared, peer::PeerError};
use crate::{
    proto::{
        link::{Secret, Target, invite_link, invite_text, parse_device_id},
        msg::{Card, ErrorCode, ErrorMsg, Knock, KnockReply, KnockState, Msg, now},
    },
    store::{Contact, ContactState, LinkedVia, keys},
};

pub const INVITE_TTL: Duration = Duration::from_secs(24 * 3600);
/// How long we keep knocking at a device that does not answer.
pub const KNOCK_WINDOW: Duration = Duration::from_secs(14 * 24 * 3600);
pub const KNOCK_BACKOFF_CAP: Duration = Duration::from_secs(600);
/// Device IDs are free to create, so the limit per ID is not enough.
pub const MAX_PENDING_IN: u64 = 20;
const KNOCK_TIMEOUT: Duration = Duration::from_secs(20);

/// One lock per device, so a knock is never in flight twice.
#[derive(Default)]
pub struct KnockLocks(Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);

impl KnockLocks {
    pub(crate) fn get(&self, device_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(device_id.to_owned()).or_default().clone()
    }
}

/// A time `d` from now, as the protocol writes it.
pub fn after(d: Duration) -> String {
    let t = Utc::now() + chrono::Duration::from_std(d).unwrap_or(chrono::TimeDelta::MAX);
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A time `d` ago, as the store writes it.
pub fn before(d: Duration) -> String {
    let t = Utc::now() - chrono::Duration::from_std(d).unwrap_or(chrono::TimeDelta::MAX);
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn older_than(timestamp: &str, d: Duration) -> bool {
    match chrono::DateTime::parse_from_rfc3339(timestamp) {
        Ok(t) => Utc::now().signed_duration_since(t).to_std().is_ok_and(|age| age > d),
        Err(_) => true,
    }
}

/// 1, 2, 4 seconds and so on, capped at 10 minutes.
fn backoff(tries: u32) -> Duration {
    Duration::from_secs(1u64 << tries.saturating_sub(1).min(20)).min(KNOCK_BACKOFF_CAP)
}

/// Our own card, as we send it with every knock.
pub fn own_card(shared: &Shared) -> Result<Card> {
    let s = &shared.store;
    Ok(Card {
        name: s.setting(keys::NAME)?.unwrap_or_default(),
        device: s.setting(keys::DEVICE_LABEL)?.unwrap_or_default(),
        card_version: s.setting(keys::CARD_VERSION)?.and_then(|v| v.parse().ok()).unwrap_or(1),
    })
}

pub fn is_set_up(shared: &Shared) -> Result<bool> {
    Ok(shared.store.setting(keys::NAME)?.is_some_and(|n| !n.trim().is_empty()))
}

// ---------- invites ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub url: String,
    pub text: String,
    pub expires_at: String,
    /// The PIN, for an invite created with one. Never logged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// Tells the Home page when this invite was used. Not part of the API.
    #[serde(skip)]
    pub key: String,
}

/// Creates an invite, with a PIN if `with_pin`. The PIN lives as long as the invite.
pub fn create_invite(shared: &Shared, with_pin: bool) -> Result<Invite> {
    let secret = Secret::generate();
    let expires_at = after(INVITE_TTL);
    let pin = with_pin.then(crate::proto::pin::new_pin);
    match &pin {
        Some(pin) => shared.store.add_invite_with_pin(&secret.hash(), pin, &now(), &expires_at)?,
        None => shared.store.add_invite(&secret.hash(), &now(), &expires_at)?,
    }
    tracing::info!(pin = with_pin, "invite created");
    Ok(Invite {
        url: invite_link(shared.id(), &secret),
        text: invite_text(shared.id(), &secret),
        expires_at,
        pin,
        key: crate::store::invite_key(&secret.hash()),
    })
}

// ---------- the knocked side ----------

/// Answers a knock. `None` means: close the stream without a frame.
pub(crate) fn handle_knock(shared: &Shared, remote: EndpointId, knock: Knock) -> Option<Msg> {
    match answer_knock(shared, remote, knock) {
        Ok(answer) => answer,
        Err(e) => {
            tracing::error!("answering a knock: {e:#}");
            Some(Msg::Error(ErrorMsg::new(ErrorCode::Internal, None)))
        }
    }
}

fn answer_knock(shared: &Shared, remote: EndpointId, knock: Knock) -> Result<Option<Msg>> {
    let store = &shared.store;
    let id = remote.to_string();
    let card = knock.card.sanitized();
    let reply = |state: KnockState| -> Result<Option<Msg>> {
        let ours = (state == KnockState::Accepted).then(|| own_card(shared)).transpose()?;
        Ok(Some(Msg::KnockReply(KnockReply::new(state, ours))))
    };
    let state = store.contact(&id)?.map(|c| c.state);

    match state {
        Some(ContactState::Blocked) => return Ok(None),
        Some(ContactState::Accepted) => {
            store.set_card(&id, &card)?;
            return reply(KnockState::Accepted);
        }
        Some(ContactState::PendingOut) => {
            // We are knocking at them ourselves: mutual consent.
            store.accept(&id, Some(&card))?;
            shared.bump();
            tracing::info!(peer = %remote.fmt_short(), "linked: mutual knock");
            return reply(KnockState::Accepted);
        }
        Some(ContactState::PendingIn | ContactState::Declined) | None => {}
    }

    let secret = knock.invite.as_deref().and_then(Secret::parse);
    // An invite with a PIN: reserved for this device, which runs the PIN check next. A device
    // without the PIN check is declined, and the person told it needs to update.
    if let Some(secret) = &secret
        && store.invite_needs_pin(&secret.hash(), &now())?
    {
        if !shared.peer_has(remote, crate::proto::feature::PIN) {
            store.invite_outdated(&secret.hash(), &card.name, &now())?;
            shared.bump();
            tracing::info!(peer = %remote.fmt_short(), "knock with a PIN invite from a device without the PIN check");
            return reply(KnockState::Declined);
        }
        let until = after(super::pin::RESERVATION);
        if store.reserve_invite(&secret.hash(), &id, &card, &until, &now())? == crate::store::Reserve::Reserved {
            tracing::info!(peer = %remote.fmt_short(), "invite reserved for the PIN check");
            return reply(KnockState::Pin);
        }
    }

    // A wrong, used or expired secret is treated as a knock without invite.
    if let Some(secret) = &secret
        && store.accept_by_invite(&secret.hash(), &id, &card, &now())?
    {
        shared.bump();
        tracing::info!(peer = %remote.fmt_short(), "linked: invite used");
        return reply(KnockState::Accepted);
    }

    // Only invites: a knock without a valid secret is dropped, from anyone not yet linked.
    if store.flag(keys::INVITE_ONLY)? {
        return Ok(None);
    }
    match state {
        Some(ContactState::Declined) => reply(KnockState::Declined),
        Some(_) => {
            store.set_card(&id, &card)?;
            store.knocked_again(&id)?;
            reply(KnockState::Pending)
        }
        None => {
            if store.pending_knocks()? >= MAX_PENDING_IN {
                let mut busy = ErrorMsg::new(ErrorCode::Busy, None);
                busy.retry_after = Some(KNOCK_BACKOFF_CAP.as_secs());
                return Ok(Some(Msg::Error(busy)));
            }
            store.add_pending_in(&id, &card)?;
            shared.bump();
            tracing::info!(peer = %remote.fmt_short(), "knock");
            super::notices::notify(shared, super::notices::Cause::Knock);
            reply(KnockState::Pending)
        }
    }
}

// ---------- the knocking side ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkOutcome {
    /// "You are linked with Ben."
    Linked,
    /// "You knocked. Waiting for an answer."
    Knocked,
    /// "This invite was already used or has expired. You knocked instead."
    InviteRefused,
    /// They declined our knock.
    Declined,
    /// The invite needs a PIN: "This invite needs a PIN."
    PinNeeded,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkResult {
    pub outcome: LinkOutcome,
    /// The contact as it stands now. Absent after a decline.
    pub contact: Option<Contact>,
}

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("Finish the setup first.")]
    NotSetUp,
    #[error("This is your own address.")]
    OwnDevice,
    #[error("You blocked this device. Remove it from your contacts first.")]
    Blocked,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

enum Attempt {
    Accepted,
    Pin,
    Pending { invite_refused: bool },
    Declined,
    NoAnswer,
}

/// Links with an invite, or knocks at an address. Waits for the first answer.
pub async fn link(shared: &Arc<Shared>, target: Target) -> Result<LinkResult, LinkError> {
    if !is_set_up(shared)? {
        return Err(LinkError::NotSetUp);
    }
    if target.device == shared.id() {
        return Err(LinkError::OwnDevice);
    }
    let id = target.device.to_string();
    let via = if target.secret.is_some() { LinkedVia::Invite } else { LinkedVia::Address };
    match shared.store.contact(&id)?.map(|c| c.state) {
        Some(ContactState::Accepted) => return recheck(shared, target, via).await,
        Some(ContactState::Blocked) => return Err(LinkError::Blocked),
        _ => {}
    }
    let secret = target.secret.as_ref().map(Secret::as_str);
    shared.store.start_knock(&id, via, secret.as_deref())?;
    shared.bump();
    knock_and_report(shared, target.device).await
}

/// Opens the door for a device that knocked at us: we knock back, which the other side
/// takes as mutual consent.
pub async fn open(shared: &Arc<Shared>, device: EndpointId) -> Result<LinkResult, LinkError> {
    let id = device.to_string();
    match shared.store.contact(&id)?.map(|c| c.state) {
        Some(ContactState::Accepted) => return result(shared, &id, LinkOutcome::Linked),
        Some(ContactState::Blocked) => return Err(LinkError::Blocked),
        _ => {}
    }
    shared.store.start_knock(&id, LinkedVia::Address, None)?;
    shared.bump();
    knock_and_report(shared, device).await
}

async fn knock_and_report(shared: &Arc<Shared>, device: EndpointId) -> Result<LinkResult, LinkError> {
    let id = device.to_string();
    let outcome = match knock_now(shared, device).await? {
        Attempt::Accepted => LinkOutcome::Linked,
        Attempt::Pin => LinkOutcome::PinNeeded,
        Attempt::Pending { invite_refused: true } => LinkOutcome::InviteRefused,
        Attempt::Pending { invite_refused: false } | Attempt::NoAnswer => LinkOutcome::Knocked,
        Attempt::Declined => LinkOutcome::Declined,
    };
    // The knocker may need to plan its next try sooner than it thought.
    shared.knock_wakeup.notify_one();
    result(shared, &id, outcome)
}

/// Linking with a device we already count as a contact. The other side may have removed us,
/// so knock once more. Linked: nothing changes but the card. They do not know us: we are
/// knocking now, with the invite if there is one. No answer: we cannot tell, it stays linked.
async fn recheck(shared: &Arc<Shared>, target: Target, via: LinkedVia) -> Result<LinkResult, LinkError> {
    let device = target.device;
    let id = device.to_string();
    let lock = shared.knock_locks.get(&id);
    let _guard = lock.lock().await;
    let knock = Msg::Knock(Knock { invite: target.secret.as_ref().map(Secret::as_str), card: own_card(shared)? });
    let answer = tokio::time::timeout(KNOCK_TIMEOUT, async {
        let peer = shared.connect(device).await?;
        let answer = peer.exchange(&knock).await;
        peer.close();
        answer
    })
    .await;
    let reply = match answer {
        Ok(Ok(Msg::KnockReply(reply))) => reply,
        _ => return result(shared, &id, LinkOutcome::Linked),
    };
    match reply.state {
        KnockState::Accepted => {
            if let Some(card) = reply.card {
                shared.store.set_card(&id, &card.sanitized())?;
                shared.bump();
            }
            result(shared, &id, LinkOutcome::Linked)
        }
        KnockState::Pending => {
            // They answered as to a stranger, so they removed us. The knock they just got is
            // ours: wait for their answer like for any knock.
            tracing::info!(peer = %device.fmt_short(), "the other side does not know us anymore");
            // A fresh row: the old link date must not count toward the 14 days of knocking.
            remove_contact(shared, &id)?;
            shared.store.start_knock(&id, via, None)?;
            shared.store.reschedule_knock(&id, &after(backoff(1)), 1, true)?;
            shared.bump();
            shared.knock_wakeup.notify_one();
            let outcome = if target.secret.is_some() { LinkOutcome::InviteRefused } else { LinkOutcome::Knocked };
            result(shared, &id, outcome)
        }
        KnockState::Pin => {
            // They removed us, and the invite needs a PIN: knock with it, wait for the digits.
            remove_contact(shared, &id)?;
            let secret = target.secret.as_ref().map(Secret::as_str);
            shared.store.start_knock(&id, via, secret.as_deref())?;
            shared.store.reschedule_knock(&id, &after(super::pin::RESERVATION), 1, false)?;
            shared.pins.set_needed(&id, true);
            shared.bump();
            result(shared, &id, LinkOutcome::PinNeeded)
        }
        KnockState::Declined => {
            remove_contact(shared, &id)?;
            shared.bump();
            result(shared, &id, LinkOutcome::Declined)
        }
    }
}

fn result(shared: &Shared, id: &str, outcome: LinkOutcome) -> Result<LinkResult, LinkError> {
    Ok(LinkResult { outcome, contact: shared.store.contact(id)? })
}

async fn knock_now(shared: &Arc<Shared>, device: EndpointId) -> Result<Attempt> {
    let lock = shared.knock_locks.get(&device.to_string());
    let _guard = lock.lock().await;
    knock_locked(shared, device).await
}

/// One knock. The caller holds the device's knock lock.
async fn knock_locked(shared: &Arc<Shared>, device: EndpointId) -> Result<Attempt> {
    let store = &shared.store;
    let id = device.to_string();
    let Some(contact) = store.contact(&id)? else { return Ok(Attempt::NoAnswer) };
    match contact.state {
        ContactState::PendingOut => {}
        ContactState::Accepted => return Ok(Attempt::Accepted),
        _ => return Ok(Attempt::NoAnswer),
    }
    if older_than(&contact.created_at, KNOCK_WINDOW) {
        remove_contact(shared, &id)?;
        shared.bump();
        tracing::info!(peer = %device.fmt_short(), "gave up knocking after 14 days");
        return Ok(Attempt::NoAnswer);
    }

    let knock = Msg::Knock(Knock { invite: contact.invite.clone(), card: own_card(shared)? });
    let answer = tokio::time::timeout(KNOCK_TIMEOUT, async {
        let peer = shared.connect(device).await?;
        let answer = peer.exchange(&knock).await;
        peer.close();
        answer
    })
    .await;

    let tries = contact.knock_tries + 1;
    let retry_in = |d: Duration, drop_invite: bool| store.reschedule_knock(&id, &after(d), tries, drop_invite);
    match answer {
        Ok(Ok(Msg::KnockReply(reply))) => match reply.state {
            KnockState::Accepted => {
                store.accept(&id, reply.card.map(Card::sanitized).as_ref())?;
                shared.reached(&id);
                shared.pins.set_needed(&id, false);
                shared.bump();
                tracing::info!(peer = %device.fmt_short(), "linked");
                Ok(Attempt::Accepted)
            }
            KnockState::Pin => {
                // The invite needs a PIN. Knock again when the reservation runs out, so it
                // stays ours while the person asks for the digits.
                retry_in(super::pin::RESERVATION, false)?;
                shared.pins.set_needed(&id, true);
                shared.bump();
                Ok(Attempt::Pin)
            }
            KnockState::Pending => {
                // Had the invite been valid, the answer would have been accepted.
                retry_in(backoff(tries), true)?;
                Ok(Attempt::Pending { invite_refused: contact.invite.is_some() })
            }
            KnockState::Declined => {
                remove_contact(shared, &id)?;
                shared.bump();
                tracing::info!(peer = %device.fmt_short(), "knock declined");
                Ok(Attempt::Declined)
            }
        },
        Ok(Err(PeerError::Rejected(e))) if e.code == ErrorCode::Busy => {
            let wait = e.retry_after.map_or(backoff(tries), Duration::from_secs).min(KNOCK_BACKOFF_CAP);
            retry_in(wait, false)?;
            Ok(Attempt::NoAnswer)
        }
        other => {
            // Unreachable, a broken stream, a blocked device, or a broken answer: try again later.
            if let Ok(Err(e)) = &other {
                tracing::debug!(peer = %device.fmt_short(), "knock: {e}");
            }
            retry_in(backoff(tries), false)?;
            Ok(Attempt::NoAnswer)
        }
    }
}

/// Removes a contact. What was approved for it ends first, so nothing holds on when it links
/// again at once. Returns false if there was no such contact.
pub fn remove_contact(shared: &Shared, device_id: &str) -> Result<bool> {
    super::task_agents::end_of_contact(shared, device_id)?;
    let gone = shared.store.delete_contact(device_id)?;
    // The programs written for it in Klopf go with it.
    super::written::forget(shared, device_id);
    super::app_files::forget_contact(shared, device_id);
    // A program of the diagnosis that runs now ends too.
    shared.lock_seq.send_modify(|n| *n += 1);
    shared.bump();
    Ok(gone)
}

/// Declines or blocks a contact: its tasks end, as when it is removed.
pub fn refuse_contact(shared: &Shared, device_id: &str, state: ContactState) -> Result<bool> {
    super::task_agents::end_of_contact(shared, device_id)?;
    let found = shared.store.refuse_contact(device_id, state)?;
    super::written::forget(shared, device_id);
    super::app_files::forget_contact(shared, device_id);
    shared.lock_seq.send_modify(|n| *n += 1);
    shared.bump();
    Ok(found)
}

/// How often the knocks waiting here are checked for ones nobody repeats any more.
const SWEEP_EVERY: Duration = Duration::from_secs(3600);

/// Drops the knocks waiting here that were not repeated for 14 days: the other side has
/// given up, and the knock would count toward the limit of 20 forever.
pub fn drop_stale_knocks(shared: &Shared) -> Result<usize> {
    let n = shared.store.drop_stale_knocks(&before(KNOCK_WINDOW))?;
    if n > 0 {
        tracing::info!(count = n, "dropped knocks that were not repeated for 14 days");
        shared.bump();
    }
    Ok(n)
}

/// Repeats our own knocks until they are answered, for up to 14 days, and drops the knocks
/// waiting here that nobody repeats.
pub fn spawn_knocker(shared: Arc<Shared>) {
    if let Err(e) = shared.store.knock_with_invites_now() {
        tracing::error!("planning knocks with invites: {e:#}");
    }
    tokio::spawn(async move {
        let mut last_sweep: Option<std::time::Instant> = None;
        loop {
            if last_sweep.is_none_or(|t| t.elapsed() > SWEEP_EVERY) {
                if let Err(e) = drop_stale_knocks(&shared) {
                    tracing::error!("dropping old knocks: {e:#}");
                }
                last_sweep = Some(std::time::Instant::now());
            }
            match shared.store.due_knocks(&now()) {
                Ok(due) => {
                    for contact in due {
                        let Some(device) = parse_device_id(&contact.device_id) else {
                            let _ = remove_contact(&shared, &contact.device_id);
                            continue;
                        };
                        // Skip devices that a link or open is knocking at right now.
                        let Ok(guard) = shared.knock_locks.get(&contact.device_id).try_lock_owned() else {
                            continue;
                        };
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            if let Err(e) = knock_locked(&shared, device).await {
                                tracing::error!("knocking: {e:#}");
                            }
                            drop(guard);
                        });
                    }
                }
                Err(e) => tracing::error!("reading due knocks: {e:#}"),
            }

            let wait = shared
                .store
                .next_knock_due()
                .ok()
                .flatten()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
                .and_then(|t| t.signed_duration_since(Utc::now()).to_std().ok())
                .unwrap_or(Duration::from_secs(30))
                .clamp(Duration::from_secs(1), Duration::from_secs(30));
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = shared.knock_wakeup.notified() => {}
                _ = shared.endpoint.closed() => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_and_caps() {
        let secs: Vec<u64> = (1..=12).map(|t| backoff(t).as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 600, 600]);
        assert_eq!(backoff(1000).as_secs(), 600);
    }

    #[test]
    fn age() {
        assert!(older_than("2020-01-01T00:00:00Z", KNOCK_WINDOW));
        assert!(!older_than(&now(), KNOCK_WINDOW));
        assert!(older_than("garbage", KNOCK_WINDOW));
    }
}
