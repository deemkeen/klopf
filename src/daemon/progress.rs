//! What became of a message (SPEC-STATUS): Klopf tells the sender of a message that started an
//! agent's command that it is worked on, that the run ended without an answer, or that it
//! stopped early. Never why.
//!
//! The runner says so through [`Told`], one for the messages a run handles. The frames of one
//! contact go out one after the other, from memory only: [`Outbox`]. On the other side
//! [`handle_progress`] keeps the newest state at the message, and an answer ends it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use iroh::EndpointId;

use super::{
    Shared,
    messages::{RETRY_CAP, SEND_TIMEOUT, backoff, valid_id},
    on_message,
    peer::PeerError,
};
use crate::{
    proto::{
        feature,
        link::parse_device_id,
        msg::{ErrorCode, ErrorMsg, Msg, Progress, ResultMsg, now},
    },
    store::{Agent, ContactState, PERSON, Progressed, RunResult},
};

/// A `working` holds this much longer than the run may take.
const GRACE: Duration = Duration::from_secs(60);
/// The longest a `working` holds, whatever the other side says: the longest run, 120 minutes,
/// and [`GRACE`].
pub const LONGEST: Duration = Duration::from_secs(120 * 60 + 60);
/// A frame that could not be sent for this long is dropped.
const GIVE_UP: Duration = Duration::from_secs(10 * 60);
/// At most the newest messages of one contact that a run tells about.
const MOST_PER_CONTACT: usize = 20;

// ---------- the sending side ----------

/// Whether the contact `device` may hear how the agent gets on with its messages: it may start
/// the command, the agent's switch is on, and nothing between the two waits for the person. A
/// state would give away that a message was held.
fn may_hear(shared: &Shared, agent: &Agent, device: &str) -> Result<bool> {
    if !agent.on_message.tell_progress || !on_message::may_start(shared, agent, device)? {
        return Ok(false);
    }
    Ok(shared.store.contact(device)?.is_some_and(|c| !c.locked && !c.hold_incoming && !c.hold_outgoing))
}

/// A message a run handles: the contact and the message's ID.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Handled {
    contact: String,
    id: String,
}

/// The messages one run handles, whose senders may hear of it.
pub struct Told {
    shared: Arc<Shared>,
    agent: String,
    messages: Vec<Handled>,
    /// The run is over: no `working` any more.
    over: Arc<Mutex<bool>>,
}

impl Told {
    /// A run of the agent's command starts, which fetches the waiting messages itself. `limit`
    /// is how long it may take.
    pub fn of_command(shared: &Shared, agent: &Agent, limit: Duration) -> Result<Option<Told>> {
        let mut per_contact: HashMap<String, Option<usize>> = HashMap::new();
        let mut messages = vec![];
        for (contact, seq) in shared.store.unread_messages(&agent.name)?.into_iter().rev() {
            let room = match per_contact.get_mut(&contact) {
                Some(room) => room,
                None => {
                    let room = may_hear(shared, agent, &contact)?.then_some(MOST_PER_CONTACT);
                    per_contact.entry(contact.clone()).or_insert(room)
                }
            };
            let Some(left @ 1..) = room else { continue };
            let Some(m) = shared.store.message(seq)? else { continue };
            // An agent's answer asks nothing. One the person passed on stays a secret, also when
            // the switch is off by now.
            if m.from_agent != PERSON && m.reply_to.is_some()
                || m.was_held()
                || on_message::conversation_braked(shared, seq)?
            {
                continue;
            }
            *left -= 1;
            messages.push(Handled { contact, id: m.id });
        }
        Ok(Self::begin(shared, &agent.name, messages, limit))
    }

    /// The agent's script starts for one message.
    pub fn of_script(
        shared: &Shared,
        agent: &Agent,
        m: &crate::store::Message,
        limit: Duration,
    ) -> Result<Option<Told>> {
        let messages = match !m.was_held() && may_hear(shared, agent, &m.contact)? {
            true => vec![Handled { contact: m.contact.clone(), id: m.id.clone() }],
            false => vec![],
        };
        Ok(Self::begin(shared, &agent.name, messages, limit))
    }

    fn begin(shared: &Shared, agent: &str, messages: Vec<Handled>, limit: Duration) -> Option<Told> {
        let shared = shared.me.upgrade()?;
        if messages.is_empty() {
            return None;
        }
        let told = Told { shared, agent: agent.to_owned(), messages, over: Default::default() };
        let (shared, agent) = (told.shared.clone(), told.agent.clone());
        let (messages, over) = (told.messages.clone(), told.over.clone());
        let until = Instant::now() + limit + GRACE;
        tokio::spawn(async move {
            // Most scripts answer at once: then nothing is said.
            tokio::time::sleep(shared.runner.timing.tell).await;
            let over = over.lock().unwrap_or_else(|e| e.into_inner());
            if *over {
                return;
            }
            for m in &messages {
                say(&shared, &agent, m, Progressed::Working, Some(until));
            }
        });
        Some(told)
    }

    /// The run ended. A message that got an answer needs no word more.
    pub fn end(self, result: RunResult) -> Result<()> {
        *self.over.lock().unwrap_or_else(|e| e.into_inner()) = true;
        // Klopf itself stops: that says nothing about the message.
        if self.shared.endpoint.is_closed() {
            return Ok(());
        }
        let state = if result == RunResult::Ok { Progressed::Finished } else { Progressed::Stopped };
        for m in &self.messages {
            if !self.shared.store.answer_sent(&m.contact, &m.id)? {
                say(&self.shared, &self.agent, m, state, None);
            }
        }
        Ok(())
    }
}

/// A state that waits to be sent.
#[derive(Debug, Clone)]
struct Waiting {
    agent: String,
    id: String,
    state: Progressed,
    /// For `working`: when it ends.
    until: Option<Instant>,
    since: Instant,
}

/// The states to send, per contact, in order. A contact is in the map while a task sends to it.
#[derive(Default)]
pub struct Outbox(Mutex<HashMap<String, Vec<Waiting>>>);

fn say(shared: &Arc<Shared>, agent: &str, m: &Handled, state: Progressed, until: Option<Instant>) {
    // Known to be too old for it. Unknown: the hello of the connection tells.
    if let Some(device) = parse_device_id(&m.contact)
        && shared.peer_features(device).is_some_and(|f| !f.contains(&feature::PROGRESS))
    {
        return;
    }
    let new = Waiting { agent: agent.to_owned(), id: m.id.clone(), state, until, since: Instant::now() };
    let mut map = shared.progress.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(waiting) = map.get_mut(&m.contact) {
        waiting.retain(|w| w.id != new.id);
        waiting.push(new);
        return;
    }
    map.insert(m.contact.clone(), vec![new]);
    let (shared, contact) = (shared.clone(), m.contact.clone());
    tokio::spawn(async move { send_all(&shared, &contact).await });
}

/// Sends what waits for the contact until nothing does.
async fn send_all(shared: &Shared, contact: &str) {
    let mut tries = 0;
    loop {
        let wait = match send_round(shared, contact).await {
            Round::Empty => return,
            Round::Later(wait) => {
                tries += 1;
                wait.unwrap_or_else(|| backoff(tries))
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = shared.endpoint.closed() => return,
        }
    }
}

enum Round {
    /// Nothing waits any more, and the contact is out of the map.
    Empty,
    /// After this time, or after the backoff.
    Later(Option<Duration>),
}

/// The oldest state that waits and is still worth sending. Without one the contact leaves the
/// map, under the same lock, so that a new state starts a task of its own.
fn next(shared: &Shared, contact: &str) -> Option<Waiting> {
    let mut map = shared.progress.0.lock().unwrap_or_else(|e| e.into_inner());
    let waiting = map.get_mut(contact)?;
    let now = Instant::now();
    waiting.retain(|w| now.duration_since(w.since) < GIVE_UP && w.until.is_none_or(|u| u > now));
    let first = waiting.first().cloned();
    if first.is_none() {
        map.remove(contact);
    }
    first
}

/// `sent` is out: it goes, unless a newer state of the message took its place meanwhile.
fn done(shared: &Shared, contact: &str, sent: &Waiting) {
    let mut map = shared.progress.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(waiting) = map.get_mut(contact) {
        waiting.retain(|w| !(w.id == sent.id && w.state == sent.state && w.since == sent.since));
    }
}

fn forget(shared: &Shared, contact: &str) -> Round {
    shared.progress.0.lock().unwrap_or_else(|e| e.into_inner()).remove(contact);
    Round::Empty
}

async fn send_round(shared: &Shared, contact: &str) -> Round {
    if next(shared, contact).is_none() {
        return Round::Empty;
    }
    let Some(device) = parse_device_id(contact) else { return forget(shared, contact) };
    let peer = match shared.connect(device).await {
        Ok(p) => p,
        Err(_) => return Round::Later(None),
    };
    let round = if peer.remote_hello().known_features().contains(&feature::PROGRESS) {
        loop {
            let Some(w) = next(shared, contact) else { break Round::Empty };
            // The person may have turned a switch while it waited.
            let agent = shared.store.agent(&w.agent).ok().flatten();
            if !agent.is_some_and(|a| may_hear(shared, &a, contact).unwrap_or(false)) {
                done(shared, contact, &w);
                continue;
            }
            let frame = Msg::Progress(Progress {
                id: w.id.clone(),
                state: w.state.as_str().to_owned(),
                seconds: w.until.map(|u| u.saturating_duration_since(Instant::now()).as_secs().max(1)),
            });
            match tokio::time::timeout(SEND_TIMEOUT, peer.exchange(&frame)).await {
                Ok(Ok(_)) => {
                    tracing::debug!(peer = %device.fmt_short(), state = w.state.as_str(), "told what became of a message");
                    done(shared, contact, &w);
                }
                Ok(Err(PeerError::Rejected(e))) if e.code == ErrorCode::Busy => {
                    break Round::Later(e.retry_after.map(|s| Duration::from_secs(s).min(RETRY_CAP)));
                }
                // Not linked any more, or it cannot take it: a state is not worth more tries.
                Ok(Err(PeerError::Rejected(_))) => done(shared, contact, &w),
                Ok(Err(_)) | Err(_) => break Round::Later(None),
            }
        }
    } else {
        forget(shared, contact)
    };
    peer.close();
    round
}

// ---------- the receiving side ----------

/// How many states a contact sent in the last minute.
pub fn heard(shared: &Shared, contact: &str) -> usize {
    shared.progress_rate.counted(contact)
}

/// Lets open pages look again when a `working` ends by itself: nothing else changes then.
pub(super) fn spawn_ends(shared: Arc<Shared>) {
    tokio::spawn(async move {
        let mut since = now();
        loop {
            let next = shared.store.next_progress_end(&since).unwrap_or_else(|e| {
                tracing::error!("when a state ends: {e:#}");
                None
            });
            if next.as_ref().is_some_and(|until| *until <= now()) {
                since = now();
                shared.bump();
                continue;
            }
            // Looks again after a minute at most: the clock goes on while the computer sleeps.
            let left = next.and_then(|u| chrono::DateTime::parse_from_rfc3339(&u).ok()).map(|u| {
                let left = u.signed_duration_since(chrono::Utc::now()).to_std().unwrap_or_default();
                left.clamp(Duration::from_millis(50), Duration::from_secs(60))
            });
            tokio::select! {
                _ = tokio::time::sleep(left.unwrap_or_default()), if left.is_some() => {}
                _ = shared.progress_heard.notified() => {}
                _ = shared.endpoint.closed() => return,
            }
        }
    });
}

/// `progress` from another device: kept at the message it is about, if this device sent that
/// message to it and has no answer yet. The answer is the same whether it was or not.
pub fn handle_progress(shared: &Shared, remote: EndpointId, p: Progress) -> Msg {
    let contact = remote.to_string();
    let answer = || -> Result<Msg> {
        if !shared.store.contact(&contact)?.is_some_and(|c| c.state == ContactState::Accepted) {
            return Ok(Msg::Error(ErrorMsg::new(ErrorCode::UnknownContact, None)));
        }
        if !valid_id(&p.id) {
            return Ok(Msg::Error(ErrorMsg::new(ErrorCode::BadRequest, None)));
        }
        // Counted apart from requests: states never use up the room for messages.
        if let Err(wait) = shared.progress_rate.check(&contact) {
            let mut e = ErrorMsg::new(ErrorCode::Busy, Some(p.id.clone()));
            e.retry_after = Some(wait);
            return Ok(Msg::Error(e));
        }
        if let Some(state) = Progressed::parse(&p.state) {
            let holds = Duration::from_secs(p.seconds.unwrap_or(GRACE.as_secs())).min(LONGEST);
            let until = (state == Progressed::Working).then(|| super::linking::after(holds));
            if shared.store.set_progress(&contact, &p.id, state, until.as_deref())? {
                shared.bump();
            }
            shared.progress_heard.notify_one();
        }
        Ok(Msg::Result(ResultMsg::done(&p.id)))
    };
    answer().unwrap_or_else(|e| {
        tracing::error!("handling what became of a message: {e:#}");
        Msg::Error(ErrorMsg::new(ErrorCode::Internal, None))
    })
}
