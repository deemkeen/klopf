//! `message.send`: the responder's checks, the sender's outbox, and the inbox.
//!
//! The responder checks a request in the spec's order and stops at the first failure. The
//! outbox sends every queued message with the same `id` until a `result` or a final `error`
//! arrives, or the deadline passes. The responder stores each pair of device ID and `id`
//! once, so a retry after a lost answer never makes a second inbox entry.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use chrono::Utc;
use iroh::EndpointId;

use super::{
    Shared,
    documents::{self, Reply},
    linking::after,
    peer::PeerError,
};
use crate::{
    proto::{
        link::parse_device_id,
        msg::{
            DOCUMENTS_LIST, DOCUMENTS_READ, ErrorCode, ErrorMsg, MESSAGE_SEND, Msg, Request, RequestArgs, ResultMsg,
            Retry, new_id, now,
        },
    },
    store::{
        Contact, ContactState, Lookup, Message, OutState, PERSON, Stored, find_in, valid_agent_name, valid_mailbox,
    },
};

/// The longest message text, in bytes.
pub const MAX_TEXT: usize = 16_384;
/// The deadline of a message unless the sender sets one.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(24 * 3600);
/// The longest deadline a sender may set, in minutes: 24 hours (SPEC-STAGE3).
pub const MAX_DEADLINE_MINUTES: i64 = 24 * 60;

/// A deadline of 1 to 1,440 minutes, or `None` for any other number.
pub fn deadline_of_minutes(minutes: i64) -> Option<Duration> {
    (1..=MAX_DEADLINE_MINUTES).contains(&minutes).then(|| Duration::from_secs(minutes as u64 * 60))
}
/// Requests per contact per minute.
pub const RATE_LIMIT: usize = 60;
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// Outcomes are kept this long; a retry after that would be stored again.
pub const SEEN_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
pub const RETRY_CAP: Duration = Duration::from_secs(300);
pub(super) const SEND_TIMEOUT: Duration = Duration::from_secs(20);

/// 1, 2, 4 seconds and so on, capped at 5 minutes.
pub fn backoff(tries: u32) -> Duration {
    Duration::from_secs(1u64 << tries.saturating_sub(1).min(9)).min(RETRY_CAP)
}

/// Requests per contact in the last minute.
#[derive(Default)]
pub struct RateLimiter(Mutex<HashMap<String, VecDeque<Instant>>>);

impl RateLimiter {
    /// Counts a request. `Err` holds the seconds until the contact may send again.
    pub(crate) fn check(&self, contact: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let window = map.entry(contact.to_owned()).or_default();
        while window.front().is_some_and(|t| now.duration_since(*t) >= RATE_WINDOW) {
            window.pop_front();
        }
        if window.len() >= RATE_LIMIT {
            let oldest = *window.front().expect("full");
            return Err((RATE_WINDOW - now.duration_since(oldest)).as_secs() + 1);
        }
        window.push_back(now);
        Ok(())
    }

    /// How many were counted in the last minute.
    pub(crate) fn counted(&self, contact: &str) -> usize {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(contact).map_or(0, |w| w.iter().filter(|t| t.elapsed() < RATE_WINDOW).count())
    }
}

/// The time format of the store, for a deadline from another device.
pub(crate) fn normalize_time(s: &str) -> Option<chrono::DateTime<Utc>> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&Utc))
}

fn fmt_time(t: chrono::DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= Request::MAX_ID && id.bytes().all(|b| b.is_ascii_graphic())
}

// ---------- the responder ----------

/// Answers a `request` from `remote`: the checks of SPEC-STAGE2, "Handling a request", in
/// order. After the six common steps `message.send` goes on here, the document actions in
/// [`documents`].
pub fn handle_request(shared: &Shared, remote: EndpointId, req: Request) -> Reply {
    let device = remote.to_string();
    let id = req.id.clone();
    let err = |code: ErrorCode| Reply::Frame(Msg::Error(ErrorMsg::new(code, Some(id.clone()))));
    let internal = |e: anyhow::Error| {
        tracing::error!("handling a request: {e:#}");
        err(ErrorCode::Internal)
    };

    // Notes to the person come only from a contact checked with a PIN and not locked.
    let may_note = match shared.store.contact(&device) {
        Ok(Some(c)) if c.state == ContactState::Accepted => c.verified && !c.locked,
        Ok(_) => return err(ErrorCode::UnknownContact),
        Err(e) => return internal(e),
    };
    // 1. The frame parsed; now every field must make sense, with the fields of its `do`.
    let deadline = normalize_time(&req.deadline);
    let (Some(deadline), true, true) = (deadline, valid_id(&req.id), valid_mailbox(&req.from)) else {
        return err(ErrorCode::BadRequest);
    };
    let fields = match req.action.as_str() {
        MESSAGE_SEND => req.message_args().is_some_and(|a| a.reply_to.as_deref().is_none_or(valid_id)),
        DOCUMENTS_LIST => req.grant.as_deref().is_some_and(valid_id) && req.list_args().is_some(),
        DOCUMENTS_READ => req.grant.as_deref().is_some_and(valid_id) && req.read_args().is_some(),
        _ => true,
    };
    if !fields {
        return err(ErrorCode::BadRequest);
    }
    // 2.
    if ![MESSAGE_SEND, DOCUMENTS_LIST, DOCUMENTS_READ].contains(&req.action.as_str()) {
        return err(ErrorCode::UnknownAction);
    }
    // 3. A known request gets its stored outcome and nothing else happens. It was handled
    // already, so a deadline that passed, the rate limit or an agent hidden since must not
    // turn a delivered message into a refused one for the sender. A list is not stored.
    match shared.store.seen_outcome(&device, &req.id) {
        Ok(Some(outcome)) if outcome == "done" => {
            if req.action == MESSAGE_SEND
                && req.to != crate::tasks::TASKS_AGENT
                && super::tasks::is_klopf_agent(shared, &req.to).unwrap_or(false)
                && let Err(e) = super::calls::receive_again(shared, &device, &req)
            {
                return internal(e);
            }
            tracing::info!(peer = %remote.fmt_short(), "message received again, already stored");
            return Reply::Frame(Msg::Result(ResultMsg::done(&req.id)));
        }
        Ok(Some(outcome)) => {
            // A repeated document request can read a file again, so it goes on only within its
            // deadline and counts toward the limit, unlike a delivered message.
            if deadline <= Utc::now() {
                return err(ErrorCode::DeadlinePassed);
            }
            if let Err(wait) = shared.rate.check(&device) {
                let mut e = ErrorMsg::new(ErrorCode::Busy, Some(id.clone()));
                e.retry_after = Some(wait);
                return Reply::Frame(Msg::Error(e));
            }
            return documents::repeat(shared, remote, &req, &outcome);
        }
        Ok(None) => {}
        Err(e) => return internal(e),
    }
    // 4.
    if deadline <= Utc::now() {
        return err(ErrorCode::DeadlinePassed);
    }
    // 5.
    if let Err(wait) = shared.rate.check(&device) {
        let mut e = ErrorMsg::new(ErrorCode::Busy, Some(id.clone()));
        e.retry_after = Some(wait);
        return Reply::Frame(Msg::Error(e));
    }
    // 6. A hidden agent and a missing one get the same answer. The agent `tasks` answers
    // everyone with a proposal, so a contact learns why it may not propose (SPEC-TASKS),
    // also before any contact had the switch on and the agent exists.
    let to_tasks = req.action == MESSAGE_SEND && req.to == crate::tasks::TASKS_AGENT;
    let tasks_here = to_tasks
        && match shared.store.agent(&req.to) {
            Ok(None) => true,
            Ok(Some(_)) => shared.store.is_klopf_agent(&req.to).unwrap_or(false),
            Err(e) => return internal(e),
        };
    // The person's own mailbox takes notes from contacts checked with a PIN and not locked,
    // and nothing else.
    let to_person = req.to == PERSON;
    match shared.store.agent(&req.to) {
        _ if to_person && req.action == MESSAGE_SEND && may_note => {}
        // A folder the person shares: the grant decides, as for an agent's.
        _ if to_person && [DOCUMENTS_LIST, DOCUMENTS_READ].contains(&req.action.as_str()) => {}
        _ if to_person => return err(ErrorCode::NotFound),
        _ if tasks_here => {}
        Ok(Some(a)) if a.visible_to_contact(&device) => {}
        Ok(_) => return err(ErrorCode::NotFound),
        Err(e) => return internal(e),
    }
    match req.action.as_str() {
        DOCUMENTS_LIST => return Reply::Frame(documents::serve_list(shared, remote, &req)),
        DOCUMENTS_READ => return documents::serve_read(shared, remote, &req),
        _ => {}
    }
    let args = req.message_args().expect("checked in step 1");
    // 7.
    if args.text.len() > MAX_TEXT {
        return err(ErrorCode::TooLarge);
    }
    if args.file_ref.as_ref().is_some_and(|r| !r.is_valid()) {
        return err(ErrorCode::BadRequest);
    }
    // Messages to an agent Klopf runs itself are Klopf's to read, and an answer to our
    // `task.tools` waits for whoever asked, outside the inbox.
    match super::tasks::is_klopf_agent(shared, &req.to).map(|k| (k || tasks_here) && !to_person) {
        Ok(true) if req.to != crate::tasks::TASKS_AGENT => {
            // A call: its run may take a while, so it goes on in the background, and the
            // answer follows as a reply.
            if let Err(e) = shared.store.mark_seen(&device, &req.id) {
                return internal(e);
            }
            super::calls::receive(shared, &device, &req, &args.text, deadline);
            return Reply::Frame(Msg::Result(ResultMsg::done(&req.id)));
        }
        Ok(true) => {
            return match super::tasks::receive(shared, remote, &req, &args.text) {
                Ok(()) => Reply::Frame(Msg::Result(ResultMsg::done(&req.id))),
                Err(e) => internal(e),
            };
        }
        // A call to an agent that is neither a task nor the diagnosis: no such operation here.
        Ok(false) if args.call => return err(ErrorCode::NotFound),
        Ok(false) => {}
        Err(e) => return internal(e),
    }
    let reply_to = args.reply_to.as_deref();
    let quiet = super::tasks::is_quiet_answer(shared, &device, &req.from, reply_to)
        .and_then(|q| Ok(q || super::app_tools::is_answer(shared, &device, &req.from, &req.to, reply_to)?));
    match quiet {
        Ok(true) => {
            let reply_to = args.reply_to.as_deref().expect("checked");
            return match super::tasks::store_quiet(shared, &device, &req, &args.text, reply_to, &fmt_time(deadline)) {
                Ok(()) => Reply::Frame(Msg::Result(ResultMsg::done(&req.id))),
                Err(e) => internal(e),
            };
        }
        Ok(false) => {}
        Err(e) => return internal(e),
    }
    // 8. Stored, and the outcome recorded, in one transaction. It checks the pair again, for
    // two copies of one request that arrive at the same time.
    let stored = shared.store.store_incoming_with_ref(
        &device,
        &req.id,
        &req.from,
        &req.to,
        &args.text,
        args.reply_to.as_deref(),
        // Without a message it answers, the mark says nothing.
        args.failed && args.reply_to.is_some(),
        args.file_ref.as_ref().map(|r| (r.label.as_str(), r.path.as_str())),
        &fmt_time(deadline),
    );
    match stored {
        Ok(Stored::New(seq)) => {
            tracing::info!(peer = %remote.fmt_short(), from = %req.from, to = %req.to, seq, "message received");
            shared.bump();
            shared.inbox_seq.send_replace(seq);
            super::fetches::get_soon(shared, seq);
            if to_person {
                // A note for the person: no agent starts, the person hears of it. An answer
                // to the person's own work there (SPEC-UI, U7) is no note: the person hears
                // of an answer to what they asked to do, and not of each call's.
                let from = shared.store.contact(&device).ok().flatten().map(|c| c.display_name()).unwrap_or_default();
                let file = args.file_ref.is_some();
                // Person to person only. The words are the note; what waits is the question.
                let asks_folder = args.asks_folder && req.from == PERSON;
                if asks_folder && let Err(e) = shared.store.receive_ask(&device, &req.id, PERSON, PERSON, "") {
                    tracing::error!("a note that asks for a folder: {e:#}");
                }
                let work = args.reply_to.as_deref().map(|r| shared.store.person_work_request(&device, r)).transpose();
                match work {
                    Ok(Some(Some(asked))) if asked.to_agent == crate::tasks::TASKS_AGENT => {
                        if let Err(e) = super::work::answered(shared, &device, &asked.id) {
                            tracing::error!("after an answer to the person's work: {e:#}");
                        }
                        super::notices::notify(shared, super::notices::Cause::WorkAnswer { from })
                    }
                    Ok(Some(Some(_))) => {}
                    _ if asks_folder => super::notices::notify(shared, super::notices::Cause::AskForFolder { from }),
                    _ => super::notices::notify(shared, super::notices::Cause::Note { from, file }),
                }
            } else {
                super::on_message::arrived(shared, &device, &req.to, seq);
            }
            Reply::Frame(Msg::Result(ResultMsg::done(&req.id)))
        }
        Ok(Stored::Held(seq)) => {
            // The person holds messages from this contact: in no inbox, nothing starts. The
            // sender gets `done` as always and does not learn that it waits.
            tracing::info!(peer = %remote.fmt_short(), from = %req.from, to = %req.to, seq, "message received and held");
            shared.bump();
            super::notices::notify(shared, super::notices::Cause::HeldWaits);
            Reply::Frame(Msg::Result(ResultMsg::done(&req.id)))
        }
        Ok(Stored::Known) => {
            tracing::info!(peer = %remote.fmt_short(), "message received again, already stored");
            Reply::Frame(Msg::Result(ResultMsg::done(&req.id)))
        }
        Err(e) => internal(e),
    }
}

// ---------- sending ----------

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    #[error("You have no agent with that name.")]
    NoSuchAgent,
    #[error("Write the receiver as contact/agent, for example ben/books, or the contact alone, ben, for the person.")]
    BadTarget,
    #[error("There is no contact with that name or ID.")]
    NoSuchContact,
    #[error("More than one contact fits. Use more characters of the device ID.")]
    Ambiguous,
    #[error("You can only send messages to linked contacts.")]
    NotLinked,
    #[error("The message is empty.")]
    Empty,
    #[error("The message is too long. Use at most 16,384 bytes.")]
    TooLong,
    #[error("replyTo is not a message ID.")]
    BadReplyTo,
    #[error("Only an answer can say that something did not work. Give the ID of the message it answers.")]
    FailedNeedsReply,
    #[error("This agent shares no folder with this name with this contact. Look with klopf_shares.")]
    NoShare,
    #[error("The path breaks the path rules.")]
    BadPath,
    #[error("There is no such file in the shared folder.")]
    NotShared,
    #[error("This agent is hidden from this contact. Your user can show it under Advanced, in Agents.")]
    AgentHidden,
    /// A note to a contact whose Klopf is from before notes.
    #[error("This contact needs to update Klopf to get notes.")]
    NeedsUpdate,
    /// Only the person meets this: several own agents share a folder under this name with the
    /// contact, and the other side could fetch from the wrong one.
    #[error(
        "You share more than one folder with this name with this contact, from different agents. Stop sharing one of them on the contact's sheet, or share it again under another name."
    )]
    SameName,
    /// Only the person meets this: an agent of the contact opens a file through a folder the
    /// person shares in person with it, or with all of the contact's agents.
    #[error(
        "This agent cannot open that folder. Share it yourself with all of the contact's agents, or send the file to the person."
    )]
    NotForAgent,
}

impl SendError {
    /// The local error code of SPEC-STAGE2, where one applies.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            SendError::NoShare => Some("no_share"),
            SendError::BadPath => Some("bad_path"),
            SendError::AgentHidden => Some("agent_hidden"),
            SendError::NeedsUpdate => Some("needs_update"),
            _ => None,
        }
    }
}

/// Queues a message from an own agent to `contact/agent`, and wakes the outbox.
pub fn send(
    shared: &Shared,
    from: &str,
    to: &str,
    text: &str,
    reply_to: Option<&str>,
    deadline: Option<Duration>,
) -> Result<Result<Message, SendError>> {
    send_with_ref(shared, from, to, text, reply_to, false, None, deadline)
}

/// As [`send`], for a message that points to a file `(label, path)` in a folder the sending
/// agent shares with the contact. The daemon accepts it only if `from` has an active given
/// grant with this label to the contact and the file is shared. `failed` marks an answer:
/// what was asked did not work.
#[allow(clippy::too_many_arguments)]
pub fn send_with_ref(
    shared: &Shared,
    from: &str,
    to: &str,
    text: &str,
    reply_to: Option<&str>,
    failed: bool,
    file_ref: Option<(&str, &str)>,
    deadline: Option<Duration>,
) -> Result<Result<Message, SendError>> {
    send_message(shared, from, to, text, reply_to, failed, file_ref, deadline, Hold::AsSet, None, false)
}

/// As [`send`], for a call with the ID it was recorded under, so that it goes out marked
/// as a call: the contact's Klopf then refuses it with `not_found` if no task or diagnosis
/// of theirs has that name, instead of handing it to an ordinary agent.
pub fn send_call(
    shared: &Shared,
    from: &str,
    to: &str,
    text: &str,
    id: &str,
    deadline: Duration,
) -> Result<Result<Message, SendError>> {
    send_message(shared, from, to, text, None, false, None, Some(deadline), Hold::AsSet, Some(id), false)
}

/// As [`send`], for a request that carries nothing of the person's, such as reading a
/// contact's toolbox: like a folder list, it goes out with the hold switch on.
pub fn send_unheld(shared: &Shared, from: &str, to: &str, text: &str) -> Result<Result<Message, SendError>> {
    send_message(shared, from, to, text, None, false, None, None, Hold::Never, None, false)
}

/// A note the person writes in a conversation (SPEC-UI, U6) to the contact's person, with a
/// file of a folder this computer shares with the contact if `file_ref` is given.
pub fn send_as_person(
    shared: &Shared,
    contact: &Contact,
    text: &str,
    file_ref: Option<(&str, &str)>,
) -> Result<Result<Message, SendError>> {
    // The device ID finds exactly this contact, whatever it is called.
    send_message(shared, PERSON, &contact.device_id, text, None, false, file_ref, None, Hold::Never, None, true)
}

/// "Ask for a folder": a note to the contact's person that also says it asks for a folder.
pub fn ask_folder_as_person(shared: &Shared, contact: &Contact, text: &str) -> Result<Result<Message, SendError>> {
    // Known before the note can leave: the outbox reads it while it sends.
    let id = new_id();
    shared.store.note_asks_folder(&id, &contact.device_id)?;
    let sent =
        send_message(shared, PERSON, &contact.device_id, text, None, false, None, None, Hold::Never, Some(&id), true)?;
    if sent.is_err() {
        shared.store.forget_folder_note(&id)?;
    }
    Ok(sent)
}

/// A note the person writes to one of the contact's agents (SPEC-UI, U9), in answer to
/// `reply_to` if the agent wrote last. The agent answers to the contact alone, `anna`, and
/// the answer comes to the conversation.
pub fn send_as_person_to_agent(
    shared: &Shared,
    contact: &Contact,
    agent: &str,
    text: &str,
    file_ref: Option<(&str, &str)>,
    reply_to: Option<&str>,
) -> Result<Result<Message, SendError>> {
    if !valid_agent_name(agent) || crate::tasks::RESERVED_AGENTS.contains(&agent) {
        return Ok(Err(SendError::BadTarget));
    }
    let to = format!("{}/{agent}", contact.device_id);
    send_message(shared, PERSON, &to, text, reply_to, false, file_ref, None, Hold::Never, None, true)
}

/// Who sends a request of the operator's side (SPEC-TASKS; SPEC-UI, U7): an own agent, or
/// the person through the portal. Only the portal builds `Person`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By<'a> {
    Agent(&'a str),
    Person,
}

impl By<'_> {
    /// The mailbox it sends from, and its answers come back to.
    pub fn mailbox(&self) -> &str {
        match self {
            By::Agent(a) => a,
            By::Person => PERSON,
        }
    }
}

/// A request of the operator's side to `contact/agent`: a proposal, a call, a question for
/// the toolbox. The person's own goes out at once: the person sends it in the portal, so
/// "Ask me before anything is sent" does not hold it.
pub(crate) fn send_by(
    shared: &Shared,
    by: By,
    to: &str,
    text: &str,
    call_id: Option<&str>,
    deadline: Option<Duration>,
    may_hold: bool,
) -> Result<Result<Message, SendError>> {
    let person = by == By::Person;
    let hold = if may_hold && !person { Hold::AsSet } else { Hold::Never };
    send_message(shared, by.mailbox(), to, text, None, false, None, deadline, hold, call_id, person)
}

/// Whether a message of an agent waits for the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    /// If the contact's hold switch or the app's "Ask me before it sends" is on.
    AsSet,
    Never,
    Always,
}

/// A message of an app with a text file. `file_ref` points to the file if it is in its folder
/// by now; without it the message waits for the person, and the file with it. The caller asked
/// [`super::asks::held_for`] which of the two it is.
#[allow(clippy::too_many_arguments)]
pub(super) fn send_with_app_file(
    shared: &Shared,
    from: &str,
    to: &str,
    text: &str,
    reply_to: Option<&str>,
    failed: bool,
    file_ref: Option<(&str, &str)>,
    deadline: Option<Duration>,
) -> Result<Result<Message, SendError>> {
    let hold = if file_ref.is_some() { Hold::Never } else { Hold::Always };
    send_message(shared, from, to, text, reply_to, failed, file_ref, deadline, hold, None, false)
}

#[allow(clippy::too_many_arguments)]
fn send_message(
    shared: &Shared,
    from: &str,
    to: &str,
    text: &str,
    reply_to: Option<&str>,
    failed: bool,
    file_ref: Option<(&str, &str)>,
    deadline: Option<Duration>,
    hold: Hold,
    id: Option<&str>,
    as_person: bool,
) -> Result<Result<Message, SendError>> {
    if from != PERSON && shared.store.agent(from)?.is_none() {
        return Ok(Err(SendError::NoSuchAgent));
    }
    // Only the portal writes as the person, through `send_as_person` and
    // `send_as_person_to_agent`: an agent never can.
    if from == PERSON && !as_person {
        return Ok(Err(SendError::NoSuchAgent));
    }
    let Some((contact_ref, agent)) = parse_target(to) else {
        return Ok(Err(SendError::BadTarget));
    };
    let contact = match shared.store.find_contact(contact_ref)? {
        Lookup::Found(c) if c.state == ContactState::Accepted => *c,
        Lookup::Found(_) => return Ok(Err(SendError::NotLinked)),
        Lookup::NotFound => return Ok(Err(SendError::NoSuchContact)),
        Lookup::Ambiguous => return Ok(Err(SendError::Ambiguous)),
    };
    // A Klopf from before the person's mailbox would refuse it on arrival.
    if (from == PERSON || agent == PERSON) && shared.lacks_person(&contact.device_id) {
        return Ok(Err(SendError::NeedsUpdate));
    }
    if text.trim().is_empty() {
        return Ok(Err(SendError::Empty));
    }
    if text.len() > MAX_TEXT {
        return Ok(Err(SendError::TooLong));
    }
    let reply_to = reply_to.map(str::trim).filter(|r| !r.is_empty());
    if reply_to.is_some_and(|r| !valid_id(r)) {
        return Ok(Err(SendError::BadReplyTo));
    }
    if failed && reply_to.is_none() {
        return Ok(Err(SendError::FailedNeedsReply));
    }
    if let Some((label, file)) = file_ref {
        let shared_file = crate::proto::msg::FileRef { label: label.to_owned(), path: file.to_owned() };
        if !shared_file.is_valid() {
            return Ok(Err(SendError::BadPath));
        }
        let given = shared.store.active_given_grants(&contact.device_id)?;
        // The agent is told the folder is the person's (`anna`), so only such a one will do.
        let to_agent = from == PERSON && agent != PERSON;
        if from == PERSON && !to_agent && given.iter().filter(|g| g.label == label).count() > 1 {
            return Ok(Err(SendError::SameName));
        }
        let grant = given
            .into_iter()
            // Shared with the receiving agent, or with all of the contact's: else it cannot fetch.
            // The person points to any folder of this computer's shared with the contact: the
            // contact's person fetches it through the share, whoever it was given to.
            .find(|g| {
                g.label == label
                    && (from == PERSON && !to_agent
                        || g.own_agent == from && (g.peer_agent == agent || g.peer_agent == crate::store::ALL))
            });
        let Some(grant) = grant else {
            return Ok(Err(if to_agent { SendError::NotForAgent } else { SendError::NoShare }));
        };
        let rules = super::serve::Rules::new(grant.exceptions.as_deref().unwrap_or_default());
        let found = grant
            .path
            .as_deref()
            .and_then(|f| super::serve::resolve(std::path::Path::new(f), file, &rules, super::serve::Want::File));
        if !matches!(found, Some(super::serve::Found::File(..))) {
            return Ok(Err(SendError::NotShared));
        }
    }
    // With the hold switch on, the message waits for the person, and only an agent visible to
    // the contact may send to it.
    // What the person wrote in person waits for nobody.
    let held = if from == PERSON {
        false
    } else {
        match super::asks::held_for(shared, &contact, from)? {
            Ok(h) => hold == Hold::Always || h && hold == Hold::AsSet,
            Err(_) => return Ok(Err(SendError::AgentHidden)),
        }
    };
    let deadline = after(deadline.unwrap_or(DEFAULT_DEADLINE));
    let m = shared.store.queue_message_with_ref(
        &id.map_or_else(new_id, str::to_owned),
        &contact.device_id,
        from,
        agent,
        text,
        reply_to,
        failed,
        file_ref,
        &deadline,
        held,
    )?;
    tracing::info!(peer = %crate::http::html::short(&contact.device_id), from, to = agent, held, "message queued");
    shared.bump();
    if held {
        super::notices::notify(shared, super::notices::Cause::HeldWaits);
    } else {
        shared.outbox_wakeup.notify_one();
    }
    Ok(Ok(m))
}

/// "Pass on" for a held incoming message: it enters its agent's inbox and from then on counts
/// like a message that just arrived. Returns false if it is not held.
pub fn pass_held_incoming(shared: &Shared, seq: i64) -> Result<bool> {
    let Some(m) = shared.store.pass_held_incoming(seq)? else {
        return Ok(false);
    };
    tracing::info!(seq, to = %m.to_agent, "held message passed on");
    shared.bump();
    shared.inbox_seq.send_replace(seq);
    if let Err(e) = super::fetches::get_by_itself(shared, seq) {
        tracing::error!("getting a file without asking: {e:#}");
    }
    super::on_message::arrived(shared, &m.contact, &m.to_agent, seq);
    Ok(true)
}

/// "Discard" for a held incoming message. Returns false if it is not held.
pub fn discard_held_incoming(shared: &Shared, seq: i64) -> Result<bool> {
    let done = shared.store.discard_held_incoming(seq)?;
    if done {
        shared.bump();
    }
    Ok(done)
}

/// Send or Discard for a held message. Send starts its deadline: as long as the sender chose,
/// counted from now. A text file of an app goes with it. Returns false if it is not held, and
/// a sentence for the person if it cannot go and stays held.
///
/// It goes through to the end even if the page that asked is closed: between the share of the
/// file and the message, the contact could read a file whose message still waits here.
pub async fn decide_held(shared: &Arc<Shared>, seq: i64, send: bool) -> Result<Result<bool, String>> {
    let shared = shared.clone();
    tokio::spawn(async move { decide_to_the_end(&shared, seq, send).await }).await?
}

async fn decide_to_the_end(shared: &Arc<Shared>, seq: i64, send: bool) -> Result<Result<bool, String>> {
    if send && let Err(why) = super::app_files::release(shared, seq).await? {
        return Ok(Err(why));
    }
    let done = decide(shared, seq, send)?;
    super::app_files::clear(shared, seq)?;
    Ok(Ok(done))
}

fn decide(shared: &Shared, seq: i64, send: bool) -> Result<bool> {
    let length = shared
        .store
        .message(seq)?
        .and_then(|m| Some(normalize_time(&m.deadline)? - normalize_time(&m.created_at)?))
        .and_then(|d| d.to_std().ok())
        .filter(|d| !d.is_zero() && *d <= DEFAULT_DEADLINE)
        .unwrap_or(DEFAULT_DEADLINE);
    let done = shared.store.decide_held_message(seq, send, &after(length))?;
    if done {
        changed(shared);
        if send {
            shared.outbox_wakeup.notify_one();
        }
        tracing::info!(seq, send, "held message decided");
    }
    Ok(done)
}

/// Waits up to `limit` for a queued message to leave `queued`, so a caller can often answer
/// "done" right away. Returns the message as it is then.
pub async fn wait_for_outcome(shared: &Shared, seq: i64, limit: Duration) -> Result<Option<Message>> {
    let mut changes = shared.outbox_changed.subscribe();
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let m = shared.store.message(seq)?;
        if m.as_ref().is_none_or(|m| m.state != OutState::Queued.as_str()) {
            return Ok(m);
        }
        if tokio::time::timeout_at(deadline, changes.changed()).await.is_err() {
            return Ok(m);
        }
    }
}

fn changed(shared: &Shared) {
    shared.bump();
    shared.outbox_changed.send_modify(|n| *n += 1);
}

/// Repeats queued messages until each one is answered or its deadline passes.
pub fn spawn_outbox(shared: Arc<Shared>) {
    tokio::spawn(async move {
        let mut last_prune: Option<Instant> = None;
        loop {
            if let Err(e) = outbox_round(&shared, &mut last_prune) {
                tracing::error!("outbox: {e:#}");
            }
            let wait = match shared.store.next_outbox_event() {
                Ok(Some(t)) => normalize_time(&t)
                    .map(|t| (t - Utc::now()).to_std().unwrap_or_default())
                    .unwrap_or(Duration::from_secs(30)),
                _ => Duration::from_secs(30),
            }
            .clamp(Duration::from_millis(500), Duration::from_secs(30));
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = shared.outbox_wakeup.notified() => {}
                _ = shared.endpoint.closed() => break,
            }
        }
    });
}

fn outbox_round(shared: &Arc<Shared>, last_prune: &mut Option<Instant>) -> Result<()> {
    let now = now();
    if shared.store.expire_messages(&now)? > 0 {
        changed(shared);
    }
    super::app_files::drop_old_uploads(shared);
    if last_prune.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) {
        let before = fmt_time(Utc::now() - chrono::Duration::from_std(SEEN_TTL)?);
        shared.store.prune_seen_requests(&before)?;
        documents::prune_events(shared)?;
        super::runner::prune_runs(shared)?;
        super::writing::prune(shared)?;
        super::chat::memory::prune(shared)?;
        super::first::now(shared)?;
        *last_prune = Some(Instant::now());
    }
    let mut by_contact: HashMap<String, Vec<Message>> = HashMap::new();
    for m in shared.store.due_messages(&now)? {
        by_contact.entry(m.contact.clone()).or_default().push(m);
    }
    for (contact, messages) in by_contact {
        // One delivery per contact at a time; a busy one is picked up next round.
        let Ok(guard) = shared.outbox_locks.get(&contact).try_lock_owned() else { continue };
        let shared = shared.clone();
        tokio::spawn(async move {
            if let Err(e) = deliver(&shared, &contact, messages).await {
                tracing::error!("outbox: {e:#}");
            }
            drop(guard);
        });
    }
    Ok(())
}

/// Sends one contact's due messages over one connection.
async fn deliver(shared: &Arc<Shared>, contact: &str, messages: Vec<Message>) -> Result<()> {
    let store = &shared.store;
    let device = match (store.contact(contact)?, parse_device_id(contact)) {
        (Some(c), Some(device)) if c.state == ContactState::Accepted => device,
        _ => {
            // Removed or blocked since the message was queued.
            for m in &messages {
                store.finish_message(m.seq, OutState::Rejected, Some(ErrorCode::UnknownContact.as_str()))?;
            }
            changed(shared);
            return Ok(());
        }
    };
    let retry_all = |from: usize| -> Result<()> {
        for m in &messages[from..] {
            store.retry_message(m.seq, &after(backoff(m.tries + 1)), m.tries + 1)?;
        }
        Ok(())
    };
    let peer = match tokio::time::timeout(SEND_TIMEOUT, shared.connect(device)).await {
        Ok(Ok(peer)) => peer,
        Ok(Err(PeerError::Rejected(e))) if e.retry != Retry::Later => {
            // No common version: no message to this device can work.
            for m in &messages {
                store.finish_message(m.seq, OutState::Rejected, Some(e.code.as_str()))?;
            }
            changed(shared);
            return Ok(());
        }
        other => {
            if let Ok(Err(e)) = other {
                tracing::debug!(peer = %device.fmt_short(), "outbox: {e}");
            }
            shared.unreachable(contact);
            retry_all(0)?;
            return Ok(());
        }
    };

    for (i, m) in messages.iter().enumerate() {
        // Stopped while this connection was made, such as by "Disconnect" of an app.
        if store.message(m.seq)?.is_none_or(|now| now.state != OutState::Queued.as_str()) {
            continue;
        }
        if normalize_time(&m.deadline).is_some_and(|d| d <= Utc::now()) {
            store.finish_message(m.seq, OutState::Expired, None)?;
            changed(shared);
            continue;
        }
        let request = Msg::Request(Request {
            id: m.id.clone(),
            from: m.from_agent.clone(),
            to: m.to_agent.clone(),
            action: MESSAGE_SEND.into(),
            grant: None,
            args: RequestArgs {
                text: m.text.clone(),
                reply_to: m.reply_to.clone(),
                call: store.operator_call(&m.id)?.is_some(),
                failed: m.failed,
                asks_folder: m.from_agent == PERSON && m.to_agent == PERSON && store.is_folder_note(&m.id)?,
                file_ref: m
                    .ref_label
                    .clone()
                    .zip(m.ref_path.clone())
                    .map(|(label, path)| crate::proto::msg::FileRef { label, path }),
            }
            .into(),
            deadline: m.deadline.clone(),
        });
        let tries = m.tries + 1;
        match tokio::time::timeout(SEND_TIMEOUT, peer.exchange(&request)).await {
            Ok(Ok(Msg::Result(r))) if r.id == m.id => {
                store.finish_message(m.seq, OutState::Done, None)?;
                tracing::info!(peer = %device.fmt_short(), seq = m.seq, "message delivered");
                changed(shared);
            }
            Ok(Err(PeerError::Rejected(e))) if e.code == ErrorCode::Busy => {
                let wait = e.retry_after.map_or(backoff(tries), Duration::from_secs).min(RETRY_CAP);
                // The rest would be busy too.
                for later in &messages[i..] {
                    store.retry_message(later.seq, &after(wait), later.tries + 1)?;
                }
                break;
            }
            Ok(Err(PeerError::Rejected(e))) if e.retry == Retry::Later => {
                store.retry_message(m.seq, &after(backoff(tries)), tries)?;
            }
            Ok(Err(PeerError::Rejected(e))) => {
                tracing::info!(peer = %device.fmt_short(), seq = m.seq, code = e.code.as_str(), "message rejected");
                store.finish_message(m.seq, OutState::Rejected, Some(e.code.as_str()))?;
                changed(shared);
            }
            other => {
                // Unreachable, a broken stream, or an answer that makes no sense: the same
                // frame goes again later, and the rest wait for the next connection.
                if let Ok(Err(e)) = &other {
                    tracing::debug!(peer = %device.fmt_short(), "outbox: {e}");
                }
                retry_all(i)?;
                break;
            }
        }
    }
    peer.close();
    Ok(())
}

// ---------- names ----------

/// The receiver of a message: `contact/agent` for an agent, the contact alone for the person.
pub fn parse_target(to: &str) -> Option<(&str, &str)> {
    let to = to.trim();
    let (contact, agent) = to.rsplit_once('/').unwrap_or((to, PERSON));
    (!contact.trim().is_empty() && valid_mailbox(agent) && (agent == PERSON) == !to.contains('/'))
        .then_some((contact.trim(), agent))
}

/// How a mailbox of a contact is written: `ben/books` for an agent, `ben` for the person.
pub fn address(handle: &str, agent: &str) -> String {
    if agent == PERSON { handle.to_owned() } else { format!("{handle}/{agent}") }
}

/// How an agent refers to a contact in `contact/agent`: the lowercase nickname or name if
/// that finds exactly this contact, else the shortest unique prefix of the device ID.
/// A device that is no longer a contact shows as its first 8 characters, never in full.
pub fn contact_handle(all: &[Contact], device_id: &str) -> String {
    let Some(c) = all.iter().find(|c| c.device_id == device_id) else {
        return device_id[..8.min(device_id.len())].to_owned();
    };
    let name = c.display_name().to_lowercase();
    if !name.contains('/') && matches!(find_in(all, &name), Lookup::Found(f) if f.device_id == device_id) {
        return name;
    }
    for len in [8, 12, 16, 64] {
        let prefix = &device_id[..len.min(device_id.len())];
        if matches!(find_in(all, prefix), Lookup::Found(f) if f.device_id == device_id) {
            return prefix.to_owned();
        }
    }
    device_id.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_person_is_the_contact_alone() {
        assert_eq!(parse_target("ben/books"), Some(("ben", "books")));
        assert_eq!(parse_target(" ben "), Some(("ben", PERSON)));
        assert_eq!(parse_target("ben/_person"), None, "the person is never written as an agent");
        assert_eq!(parse_target("ben/"), None);
        assert_eq!(parse_target("/books"), None);
        assert_eq!(parse_target(""), None);
        assert_eq!(address("ben", PERSON), "ben");
        assert_eq!(address("ben", "books"), "ben/books");
    }

    #[test]
    fn a_device_that_is_no_longer_a_contact_shows_short() {
        let id = "3f9a2c1e".to_owned() + &"0".repeat(56);
        assert_eq!(contact_handle(&[], &id), "3f9a2c1e");
    }

    #[test]
    fn backoff_doubles_up_to_five_minutes() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(2), Duration::from_secs(2));
        assert_eq!(backoff(4), Duration::from_secs(8));
        assert_eq!(backoff(9), Duration::from_secs(256));
        assert_eq!(backoff(10), RETRY_CAP);
        assert_eq!(backoff(1000), RETRY_CAP);
    }

    #[test]
    fn rate_limit() {
        let r = RateLimiter::default();
        for _ in 0..RATE_LIMIT {
            r.check("anna").unwrap();
        }
        let wait = r.check("anna").unwrap_err();
        assert!((1..=60).contains(&wait));
        r.check("ben").unwrap();
    }
}
