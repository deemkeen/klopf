//! The PIN check between two daemons (SPEC-STAGE2, "Verifying a contact with a PIN").
//!
//! B, the side that created the PIN, answers `pin.start` and `pin.confirm`. It holds the key K
//! of a run for 60 seconds. A run that is started and not finished counts as a wrong try: as
//! soon as the next `pin.start` of the same device arrives, else after the 60 seconds.
//!
//! A, the side whose person types the PIN, runs [`verify`]. It counts its own tries, to show
//! how many are left. B's count is the one that ends a PIN.
//!
//! Both sides take the two device IDs from their own key and from the connection, never from
//! a frame. No PIN and no key is ever logged.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, atomic::AtomicU64, atomic::Ordering},
    time::{Duration, Instant},
};

use anyhow::Result;
use iroh::EndpointId;
use serde::Serialize;

use super::{
    Shared,
    linking::{self, after},
    peer::{PeerConn, PeerError},
};
use crate::{
    proto::{
        feature,
        msg::{
            Card, ErrorCode, ErrorMsg, Knock, KnockState, Msg, PIN_RESULT_ID, PinConfirm, PinReply, PinStart,
            ResultMsg, now,
        },
        pin::{self, Devices, Key, PinError},
    },
    store::{ContactState, OpenPin, PIN_MAX_TRIES},
};

/// How long B holds the key of one run.
pub const RUN: Duration = Duration::from_secs(60);
/// How long a contact's PIN lives.
pub const CONTACT_PIN_TTL: Duration = Duration::from_secs(10 * 60);
/// How long a knock with an invite that has a PIN reserves it.
pub const RESERVATION: Duration = Duration::from_secs(10 * 60);
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(20);

/// One run at B.
struct Run {
    nonce: u64,
    key: Key,
    open: OpenPin,
    started: Instant,
    /// The `result` was sent. A repeated `pin.confirm` gets it again.
    done: bool,
}

/// What the daemon keeps in memory about PIN checks.
#[derive(Default)]
pub struct PinState {
    /// B: the runs, by the other device.
    runs: Mutex<HashMap<String, Run>>,
    next: AtomicU64,
    /// A: the wrong tries per other device.
    tries: Mutex<HashMap<String, u32>>,
    /// A: the devices whose invite answered `pin`: the page asks for the digits.
    needed: Mutex<HashSet<String>>,
    /// A: the confirmation of the last run per other device, sent again when its `result` got
    /// lost. B accepts a repeat only within the 60 seconds of its run. Never logged.
    confirms: Mutex<HashMap<String, (String, Instant)>>,
}

impl PinState {
    /// Whether linking with this device waits for the PIN.
    pub fn needed(&self, device_id: &str) -> bool {
        self.needed.lock().unwrap_or_else(|e| e.into_inner()).contains(device_id)
    }

    pub(crate) fn set_needed(&self, device_id: &str, on: bool) {
        let mut set = self.needed.lock().unwrap_or_else(|e| e.into_inner());
        if on {
            set.insert(device_id.to_owned());
        } else {
            set.remove(device_id);
        }
    }

    fn keep_confirm(&self, device_id: &str, confirm: &str) {
        let mut map = self.confirms.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (_, at)| at.elapsed() < RUN);
        map.insert(device_id.to_owned(), (confirm.to_owned(), Instant::now()));
    }

    fn forget_confirm(&self, device_id: &str) {
        self.confirms.lock().unwrap_or_else(|e| e.into_inner()).remove(device_id);
    }

    /// The confirmation of the last run with this device, while B may still hold that run.
    fn last_confirm(&self, device_id: &str) -> Option<String> {
        let map = self.confirms.lock().unwrap_or_else(|e| e.into_inner());
        map.get(device_id).filter(|(_, at)| at.elapsed() < RUN).map(|(c, _)| c.clone())
    }

    fn tries(&self, device_id: &str) -> u32 {
        *self.tries.lock().unwrap_or_else(|e| e.into_inner()).get(device_id).unwrap_or(&0)
    }

    fn set_tries(&self, device_id: &str, n: u32) {
        let mut map = self.tries.lock().unwrap_or_else(|e| e.into_inner());
        if n == 0 {
            map.remove(device_id);
        } else {
            map.insert(device_id.to_owned(), n);
        }
    }
}

fn devices(a: EndpointId, b: EndpointId) -> Devices {
    Devices { a: *a.as_bytes(), b: *b.as_bytes() }
}

fn err(code: ErrorCode) -> Msg {
    Msg::Error(ErrorMsg::new(code, None))
}

fn internal(e: anyhow::Error) -> Msg {
    tracing::error!("pin: {e:#}");
    err(ErrorCode::Internal)
}

// ---------- B: the side that created the PIN ----------

/// Counts a wrong try and tells the person's pages. The third ends the PIN.
fn count_wrong(shared: &Shared, device_id: &str, open: &OpenPin) {
    match shared.store.pin_wrong(device_id, open, &now()) {
        Ok(Some(t)) if t >= PIN_MAX_TRIES => {
            tracing::info!(peer = %crate::http::html::short(device_id), invite = open.invite.is_some(), "PIN ended after three wrong tries");
            shared.bump();
        }
        Ok(_) => tracing::info!(peer = %crate::http::html::short(device_id), "wrong PIN"),
        Err(e) => tracing::error!("pin: counting a wrong try: {e:#}"),
    }
}

/// Who may run the check: an accepted contact, or a device that reserved an invite with a PIN.
/// Within the rate limit, which every Stage 2 message counts toward.
fn admit(shared: &Shared, remote: EndpointId) -> Result<Option<Msg>> {
    let id = remote.to_string();
    let accepted = shared.store.contact(&id)?.is_some_and(|c| c.state == ContactState::Accepted);
    if !accepted && !shared.store.open_pin(&id, &now())?.is_some_and(|p| p.invite.is_some()) {
        return Ok(Some(err(ErrorCode::UnknownContact)));
    }
    if let Err(wait) = shared.rate.check(&id) {
        let mut e = ErrorMsg::new(ErrorCode::Busy, None);
        e.retry_after = Some(wait);
        return Ok(Some(Msg::Error(e)));
    }
    Ok(None)
}

/// `pin.start`.
pub(crate) fn handle_start(shared: &Arc<Shared>, remote: EndpointId, start: PinStart) -> Msg {
    match answer_start(shared, remote, start) {
        Ok(m) => m,
        Err(e) => internal(e),
    }
}

fn answer_start(shared: &Arc<Shared>, remote: EndpointId, start: PinStart) -> Result<Msg> {
    let id = remote.to_string();
    // The run before, if it was not finished, counts as a wrong try. It does so before the
    // admission check, so a run cannot be left open by being refused.
    let before = shared.pins.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    if let Some(run) = before
        && !run.done
    {
        count_wrong(shared, &id, &run.open);
    }
    if let Some(refusal) = admit(shared, remote)? {
        return Ok(refusal);
    }
    let Some(open) = shared.store.open_pin(&id, &now())? else {
        return Ok(err(ErrorCode::NotFound));
    };
    let (key, msg, confirm) = match pin::answer_b(&open.pin, devices(remote, shared.id()), &start.msg) {
        Ok(answer) => answer,
        Err(PinError::Malformed | PinError::Wrong) => return Ok(err(ErrorCode::BadRequest)),
    };
    let nonce = shared.pins.next.fetch_add(1, Ordering::Relaxed);
    shared
        .pins
        .runs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.clone(), Run { nonce, key, open, started: Instant::now(), done: false });
    // After 60 seconds the run ends. Unfinished, it was a wrong try.
    let weak = Arc::downgrade(shared);
    tokio::spawn(async move {
        tokio::time::sleep(RUN).await;
        if let Some(shared) = weak.upgrade() {
            end_run(&shared, &id, nonce);
        }
    });
    Ok(Msg::PinReply(PinReply { msg, confirm, now: now() }))
}

/// Ends a run after its 60 seconds.
fn end_run(shared: &Shared, device_id: &str, nonce: u64) {
    let mut runs = shared.pins.runs.lock().unwrap_or_else(|e| e.into_inner());
    if runs.get(device_id).is_some_and(|r| r.nonce == nonce) {
        let run = runs.remove(device_id).expect("present");
        drop(runs);
        if !run.done {
            count_wrong(shared, device_id, &run.open);
        }
    }
}

/// `pin.confirm`.
pub(crate) fn handle_confirm(shared: &Shared, remote: EndpointId, confirm: PinConfirm) -> Msg {
    match answer_confirm(shared, remote, confirm) {
        Ok(m) => m,
        Err(e) => internal(e),
    }
}

fn answer_confirm(shared: &Shared, remote: EndpointId, confirm: PinConfirm) -> Result<Msg> {
    let id = remote.to_string();
    let done = || Msg::Result(ResultMsg::done(PIN_RESULT_ID));
    let mut runs = shared.pins.runs.lock().unwrap_or_else(|e| e.into_inner());
    let Some(run) = runs.get_mut(&id).filter(|r| r.started.elapsed() < RUN) else {
        drop(runs);
        // No run: refused like any message from a stranger, or not found.
        if let Some(refusal) = admit(shared, remote)? {
            return Ok(refusal);
        }
        return Ok(err(ErrorCode::NotFound));
    };
    if let Err(wait) = shared.rate.check(&id) {
        let mut e = ErrorMsg::new(ErrorCode::Busy, None);
        e.retry_after = Some(wait);
        return Ok(Msg::Error(e));
    }
    let right = run.key.check_a(&confirm.confirm);
    if run.done {
        // A repeat within the 60 seconds: the same answer, if it is the same confirmation.
        return Ok(if right { done() } else { err(ErrorCode::Denied) });
    }
    if !right {
        let run = runs.remove(&id).expect("present");
        drop(runs);
        count_wrong(shared, &id, &run.open);
        return Ok(err(ErrorCode::Denied));
    }
    if !shared.store.pin_done(&id, &run.open, &now())? {
        // The PIN ended or was replaced in the meantime.
        runs.remove(&id);
        return Ok(err(ErrorCode::NotFound));
    }
    run.done = true;
    let invite = run.open.invite.is_some();
    drop(runs);
    shared.bump();
    tracing::info!(peer = %remote.fmt_short(), invite, "verified with a PIN");
    Ok(done())
}

/// Creates a PIN for a contact. It replaces an older one and lives 10 minutes.
pub fn create_contact_pin(shared: &Shared, device_id: &str) -> Result<(String, String)> {
    let pin = pin::new_pin();
    let expires_at = after(CONTACT_PIN_TTL);
    shared.store.set_contact_pin(device_id, &pin, &expires_at)?;
    shared.bump();
    tracing::info!(peer = %crate::http::html::short(device_id), "PIN created for a contact");
    Ok((pin, expires_at))
}

// ---------- A: the side whose person types the PIN ----------

/// How a PIN check ended, for the person who typed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Verify {
    /// Both sides are verified. After an invite they are linked too.
    Verified,
    /// "That PIN is not right. 2 tries left."
    PinWrong {
        #[serde(rename = "triesLeft")]
        tries_left: u32,
    },
    /// The invite has ended: three wrong tries, used, or expired.
    InviteEnded,
    /// The other side has no open PIN for us, or it ended after three wrong tries.
    NoPin,
}

#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("Type the six digits.")]
    NotAPin,
    #[error("no such contact")]
    NoContact,
    #[error("needs update")]
    Outdated,
    #[error("unreachable")]
    Unreachable,
    #[error("busy")]
    Busy,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<PeerError> for VerifyError {
    fn from(e: PeerError) -> Self {
        match e {
            PeerError::Rejected(e) if e.code == ErrorCode::Busy => VerifyError::Busy,
            PeerError::Rejected(e) if e.code == ErrorCode::UnsupportedVersion => VerifyError::Outdated,
            other => {
                tracing::debug!("pin: {other}");
                VerifyError::Unreachable
            }
        }
    }
}

/// What one run of the check gave, before A's own bookkeeping.
enum Ran {
    Done,
    Wrong,
    NoPin,
    /// The invite was accepted without a check we can prove: linked, not verified.
    LinkedUnverified,
}

/// Runs the check with `device`, whose person told us `typed`. The device is an accepted
/// contact, or one whose invite answered `pin`.
pub async fn verify(shared: &Arc<Shared>, device: EndpointId, typed: &str) -> Result<Verify, VerifyError> {
    let digits = pin::normalize(typed).ok_or(VerifyError::NotAPin)?;
    let id = device.to_string();
    let contact = shared.store.contact(&id)?.ok_or(VerifyError::NoContact)?;
    let invite = match contact.state {
        ContactState::Accepted => None,
        ContactState::PendingOut => Some(contact.invite.clone().ok_or(VerifyError::NoContact)?),
        _ => return Err(VerifyError::NoContact),
    };
    // The knock lock: the knocker must not use the invite while we do.
    let lock = shared.knock_locks.get(&id);
    let _guard = lock.lock().await;

    let peer = tokio::time::timeout(EXCHANGE_TIMEOUT, shared.connect(device))
        .await
        .map_err(|_| VerifyError::Unreachable)??;
    let outcome = tokio::time::timeout(EXCHANGE_TIMEOUT * 2, run(shared, &peer, invite.as_deref(), &digits)).await;
    peer.close();
    let outcome = outcome.map_err(|_| VerifyError::Unreachable)??;
    let pins = &shared.pins;
    Ok(match outcome {
        Ran::Done => {
            pins.set_tries(&id, 0);
            pins.set_needed(&id, false);
            shared.store.set_verified(&id, &now())?;
            shared.bump();
            tracing::info!(peer = %device.fmt_short(), "verified with a PIN");
            Verify::Verified
        }
        Ran::Wrong => {
            // B answered, so it has an open PIN. After three wrong tries that is a new one.
            let before = match pins.tries(&id) {
                t if t >= PIN_MAX_TRIES => 0,
                t => t,
            };
            let tries = before + 1;
            pins.set_tries(&id, tries);
            let left = PIN_MAX_TRIES.saturating_sub(tries);
            if left == 0 && invite.is_some() {
                ended(shared, &id)?;
                Verify::InviteEnded
            } else {
                Verify::PinWrong { tries_left: left }
            }
        }
        Ran::NoPin
            if invite.is_some() && !shared.store.contact(&id)?.is_some_and(|c| c.state == ContactState::Accepted) =>
        {
            ended(shared, &id)?;
            Verify::InviteEnded
        }
        Ran::NoPin => {
            pins.set_tries(&id, 0);
            Verify::NoPin
        }
        Ran::LinkedUnverified => {
            pins.set_tries(&id, 0);
            pins.set_needed(&id, false);
            pins.forget_confirm(&id);
            shared.bump();
            Verify::NoPin
        }
    })
}

/// The invite has ended: we stop knocking with it.
fn ended(shared: &Shared, device_id: &str) -> Result<()> {
    shared.pins.set_tries(device_id, 0);
    shared.pins.set_needed(device_id, false);
    if shared.store.contact(device_id)?.is_some_and(|c| c.state == ContactState::PendingOut) {
        linking::remove_contact(shared, device_id)?;
    }
    shared.bump();
    Ok(())
}

async fn run(shared: &Arc<Shared>, peer: &PeerConn, invite: Option<&str>, digits: &str) -> Result<Ran, VerifyError> {
    if !peer.remote_hello().known_features().contains(&feature::PIN) {
        return Err(VerifyError::Outdated);
    }
    let device = peer.remote_id();
    let id = device.to_string();
    if let Some(secret) = invite {
        // Knock with the invite first: it renews the reservation, or tells us it ended.
        let knock = Msg::Knock(Knock { invite: Some(secret.to_owned()), card: linking::own_card(shared)? });
        match peer.exchange(&knock).await {
            Ok(Msg::KnockReply(r)) if r.state == KnockState::Pin => {}
            Ok(Msg::KnockReply(r)) if r.state == KnockState::Accepted => {
                // Linked already, perhaps because the `result` of our last run got lost on its
                // way back. B answers a repeated `pin.confirm` within the 60 seconds with the
                // same `result`; only that proves the check. Linked another way, we stay
                // unverified.
                shared.store.accept(&id, r.card.map(Card::sanitized).as_ref())?;
                let Some(confirm) = shared.pins.last_confirm(&id) else { return Ok(Ran::LinkedUnverified) };
                return match peer.exchange(&Msg::PinConfirm(PinConfirm { confirm })).await {
                    Ok(Msg::Result(r)) if r.id == PIN_RESULT_ID => Ok(Ran::Done),
                    Ok(_) | Err(PeerError::Rejected(_)) => Ok(Ran::LinkedUnverified),
                    Err(e) => Err(e.into()),
                };
            }
            Ok(Msg::KnockReply(_)) => return Ok(Ran::NoPin),
            Ok(_) => return Err(VerifyError::Unreachable),
            Err(e) => return Err(e.into()),
        }
    }
    let (started, msg) = pin::start_a(digits, devices(shared.id(), device));
    let reply = match peer.exchange(&Msg::PinStart(PinStart { msg })).await {
        Ok(Msg::PinReply(r)) => r,
        Ok(_) => return Err(VerifyError::Unreachable),
        Err(PeerError::Rejected(e)) if matches!(e.code, ErrorCode::NotFound | ErrorCode::UnknownContact) => {
            return Ok(Ran::NoPin);
        }
        Err(e) => return Err(e.into()),
    };
    let confirm = match started.finish(&reply.msg, &reply.confirm) {
        Ok(c) => c,
        // B's confirmation does not fit: the wrong PIN, or someone in the middle. Nothing more
        // is sent.
        Err(PinError::Wrong) => return Ok(Ran::Wrong),
        Err(PinError::Malformed) => return Err(VerifyError::Unreachable),
    };
    shared.pins.keep_confirm(&id, &confirm);
    match peer.exchange(&Msg::PinConfirm(PinConfirm { confirm })).await {
        Ok(Msg::Result(r)) if r.id == PIN_RESULT_ID => {}
        Ok(_) => return Err(VerifyError::Unreachable),
        Err(PeerError::Rejected(e)) if e.code == ErrorCode::Denied => return Ok(Ran::Wrong),
        Err(PeerError::Rejected(e)) if e.code == ErrorCode::NotFound => return Ok(Ran::NoPin),
        Err(e) => return Err(e.into()),
    }
    if let Some(secret) = invite {
        // Linked on B's side now. Knock once more to get its card, as for any invite.
        let knock = Msg::Knock(Knock { invite: Some(secret.to_owned()), card: linking::own_card(shared)? });
        let card = match peer.exchange(&knock).await {
            Ok(Msg::KnockReply(r)) if r.state == KnockState::Accepted => r.card.map(Card::sanitized),
            _ => None,
        };
        shared.store.accept(&id, card.as_ref())?;
    }
    Ok(Ran::Done)
}

/// Deletes contact PINs that ran out. Runs with the minute sweep.
pub fn expire(shared: &Shared) -> Result<()> {
    if shared.store.expire_pins(&now())? > 0 {
        shared.bump();
    }
    Ok(())
}
