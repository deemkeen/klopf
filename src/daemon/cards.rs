//! A new name or device label goes to every linked contact by itself, as `card`. A contact
//! answers with its own card, so both sides end up with the other's current one.
//!
//! Each contact keeps the version of our card it is known to have (`contacts.card_sent`). The
//! sender looks for contacts behind the current version: after any change, such as one in the
//! settings or a new contact, at startup, and with the backoff of the outbox for a contact that
//! is not reachable. A contact
//! whose Klopf does not know `card` yet is left alone until the next start.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use iroh::EndpointId;

use super::{Shared, linking::own_card, messages::backoff, peer::PeerError, picture};
use crate::{
    proto::{
        feature,
        link::parse_device_id,
        msg::{CardUpdate, ErrorCode, ErrorMsg, Msg},
    },
    store::ContactState,
};

/// How long the sender sleeps when nothing is due.
const IDLE: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy)]
struct Try {
    tries: u32,
    next: Instant,
    /// Their Klopf cannot take it, or does not know us: not again until the next start.
    given_up: bool,
}

/// The tries per contact.
#[derive(Default)]
pub struct Pending(Mutex<HashMap<String, Try>>);

pub fn spawn_card_sender(shared: Arc<Shared>) {
    tokio::spawn(async move {
        loop {
            let wait = match round(&shared).await {
                Ok(w) => w,
                Err(e) => {
                    tracing::error!("sending the card: {e:#}");
                    IDLE
                }
            };
            tokio::select! {
                _ = shared.card_wakeup.notified() => {}
                _ = tokio::time::sleep(wait) => {}
                _ = shared.endpoint.closed() => break,
            }
        }
    });
}

/// Sends the card to every contact that is due. Returns how long to wait for the next one.
async fn round(shared: &Shared) -> anyhow::Result<Duration> {
    let card = own_card(shared)?;
    if card.name.trim().is_empty() {
        return Ok(IDLE);
    }
    let update = CardUpdate { card: card.clone(), picture: picture::own_for_card(shared)? };
    let mut wait = IDLE;
    for id in shared.store.without_card(card.card_version)? {
        let now = Instant::now();
        let t = shared.cards.0.lock().unwrap_or_else(|e| e.into_inner()).get(&id).copied();
        match t {
            Some(t) if t.given_up => continue,
            Some(t) if t.next > now => {
                wait = wait.min(t.next - now);
                continue;
            }
            _ => {}
        }
        let tries = t.map_or(0, |t| t.tries) + 1;
        let outcome = send(shared, &id, &update).await;
        let mut map = shared.cards.0.lock().unwrap_or_else(|e| e.into_inner());
        match outcome {
            Sent::Taken => {
                map.remove(&id);
                tracing::info!(peer = %short(&id), version = card.card_version, "the new card arrived");
            }
            Sent::Refused(why) => {
                tracing::info!(peer = %short(&id), why, "the card is not sent to this contact before the next start");
                map.insert(id, Try { tries, next: now, given_up: true });
            }
            Sent::Later => {
                let next = backoff(tries);
                wait = wait.min(next);
                map.insert(id, Try { tries, next: Instant::now() + next, given_up: false });
            }
        }
    }
    Ok(wait)
}

enum Sent {
    Taken,
    Refused(&'static str),
    Later,
}

async fn send(shared: &Shared, id: &str, update: &CardUpdate) -> Sent {
    let Some(device) = parse_device_id(id) else {
        return Sent::Refused("unusable");
    };
    let peer = match shared.connect(device).await {
        Ok(p) => p,
        Err(_) => return Sent::Later,
    };
    if !peer.remote_hello().known_features().contains(&feature::CARD) {
        peer.close();
        return Sent::Refused("needs_update");
    }
    let answer = peer.exchange(&Msg::Card(update.clone())).await;
    peer.close();
    match answer {
        Ok(Msg::Card(theirs)) => match took(shared, id, theirs, update.card.card_version) {
            Ok(()) => Sent::Taken,
            Err(e) => {
                tracing::error!("keeping a contact's card: {e:#}");
                Sent::Later
            }
        },
        Ok(_) | Err(PeerError::Protocol(_) | PeerError::Unreachable(_)) => Sent::Later,
        Err(PeerError::Rejected(e)) if e.code == ErrorCode::Busy || e.code == ErrorCode::Internal => Sent::Later,
        Err(PeerError::Rejected(e)) => Sent::Refused(e.code.as_str()),
    }
}

/// The contact has our card of `version`, and sent its own.
fn took(shared: &Shared, id: &str, theirs: CardUpdate, version: u32) -> anyhow::Result<()> {
    shared.store.card_sent(id, version)?;
    if keep(shared, id, theirs)? {
        shared.bump();
    }
    Ok(())
}

/// `card` from another device: kept if it is a linked contact, answered with our card.
pub fn handle_card(shared: &Shared, remote: EndpointId, update: CardUpdate) -> Msg {
    let id = remote.to_string();
    let answer = || -> anyhow::Result<Msg> {
        match shared.store.contact(&id)?.map(|c| c.state) {
            Some(ContactState::Accepted) => {}
            _ => return Ok(Msg::Error(ErrorMsg::new(ErrorCode::UnknownContact, None))),
        }
        if keep(shared, &id, update)? {
            tracing::info!(peer = %remote.fmt_short(), "a contact has a new name, device label or picture");
            shared.bump();
        }
        let ours = own_card(shared)?;
        shared.store.card_sent(&id, ours.card_version)?;
        Ok(Msg::Card(CardUpdate { card: ours, picture: picture::own_for_card(shared)? }))
    };
    answer().unwrap_or_else(|e| {
        tracing::error!("handling a card: {e:#}");
        Msg::Error(ErrorMsg::new(ErrorCode::Internal, None))
    })
}

/// Keeps a contact's card and picture, unless a newer card is held. A picture Klopf does not
/// take counts as none.
fn keep(shared: &Shared, id: &str, update: CardUpdate) -> anyhow::Result<bool> {
    let picture = picture::received(update.picture.as_deref());
    shared.store.newer_card(id, &update.card.sanitized(), picture.as_ref().map(|(b, k)| (b.as_slice(), *k)))
}

fn short(id: &str) -> &str {
    id.get(..10).unwrap_or(id)
}
