//! Acknowledgements that did not get through on the stream of their read (SPEC-STAGE2,
//! "Receipts"): the fetching daemon sends them again as their own exchange, `receipt.ack`,
//! with the backoff of the outbox, for 24 hours.
//!
//! A received receipt keeps `acked_at` empty until the serving side is known to have the
//! acknowledgement: it took it on the stream, or answered the exchange with `result`. The
//! tries are counted in memory; after a restart every open acknowledgement is tried once more.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::Utc;

use super::{Shared, messages::backoff, peer::PeerError};
use crate::{
    proto::{
        link::parse_device_id,
        msg::{Msg, ReceiptAck},
    },
    store::Receipt,
};

/// Acknowledgements are sent again for this long after their read.
pub const ACK_HOURS: i64 = 24;
/// How long the sender sleeps when nothing is due.
const IDLE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
struct Try {
    tries: u32,
    next: Instant,
    /// The serving side refused it for good, for example because it has no such receipt.
    given_up: bool,
}

/// The tries per received receipt.
#[derive(Default)]
pub struct Pending(Mutex<HashMap<String, Try>>);

pub fn spawn_ack_sender(shared: Arc<Shared>) {
    tokio::spawn(async move {
        loop {
            let wait = match round(&shared).await {
                Ok(w) => w,
                Err(e) => {
                    tracing::error!("acknowledgements: {e:#}");
                    IDLE
                }
            };
            tokio::select! {
                _ = shared.ack_wakeup.notified() => {}
                _ = tokio::time::sleep(wait) => {}
                _ = shared.endpoint.closed() => break,
            }
        }
    });
}

/// Sends every acknowledgement that is due. Returns how long to wait for the next one.
async fn round(shared: &Shared) -> anyhow::Result<Duration> {
    let since = (Utc::now() - chrono::Duration::hours(ACK_HOURS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut wait = IDLE;
    for r in shared.store.unconfirmed_acks(&since)? {
        let now = Instant::now();
        let t = shared.acks.0.lock().unwrap_or_else(|e| e.into_inner()).get(&r.id).copied();
        match t {
            Some(t) if t.given_up => continue,
            Some(t) if t.next > now => {
                wait = wait.min(t.next - now);
                continue;
            }
            _ => {}
        }
        let tries = t.map_or(0, |t| t.tries) + 1;
        let outcome = send(shared, &r).await;
        let mut map = shared.acks.0.lock().unwrap_or_else(|e| e.into_inner());
        match outcome {
            Sent::Taken => {
                map.remove(&r.id);
                if shared.store.ack_delivered(&r.id)? {
                    shared.bump();
                }
                tracing::info!("an acknowledgement arrived as its own exchange");
            }
            Sent::Refused(code) => {
                tracing::info!(code, "an acknowledgement was refused; it is not sent again");
                map.insert(r.id.clone(), Try { tries, next: now, given_up: true });
            }
            Sent::Later => {
                let next = backoff(tries);
                wait = wait.min(next);
                map.insert(r.id.clone(), Try { tries, next: Instant::now() + next, given_up: false });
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

async fn send(shared: &Shared, r: &Receipt) -> Sent {
    let (Some(device), Some(sig)) = (parse_device_id(&r.contact), r.ack.clone()) else {
        return Sent::Refused("unusable");
    };
    let peer = match shared.connect(device).await {
        Ok(p) => p,
        Err(_) => return Sent::Later,
    };
    if !peer.remote_hello().known_features().contains(&crate::proto::feature::GRANTS) {
        peer.close();
        return Sent::Refused("needs_update");
    }
    let answer = peer.exchange(&Msg::ReceiptAck(ReceiptAck { id: r.request_id.clone(), sig })).await;
    peer.close();
    match answer {
        Ok(Msg::Result(res)) if res.id == r.request_id && res.state == "done" => Sent::Taken,
        Ok(_) | Err(PeerError::Protocol(_)) => Sent::Later,
        Err(PeerError::Unreachable(_)) => Sent::Later,
        Err(PeerError::Rejected(e)) if e.code == crate::proto::msg::ErrorCode::Busy => Sent::Later,
        Err(PeerError::Rejected(e)) => Sent::Refused(e.code.as_str()),
    }
}
