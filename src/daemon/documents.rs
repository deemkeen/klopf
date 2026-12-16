//! `documents.list` and `documents.read` (SPEC-STAGE2, "Handling a request", "Serving a
//! folder" and "Receipts"): the serving side, which answers by itself, and the calls of the
//! requesting side.
//!
//! The common checks of a request run in [`super::messages::handle_request`]. What follows here
//! are the seven steps of the document actions. No agent and no language model takes part.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::Utc;
use data_encoding::HEXLOWER;
use iroh::EndpointId;
use sha2::{Digest, Sha256};

use super::{
    Shared,
    messages::normalize_time,
    peer::PeerError,
    serve::{self, Found, MAX_LIST_FRAME, MAX_READ, ReadError, Rules, Want},
};
use crate::{
    proto::{
        msg::{
            DOCUMENTS_LIST, DOCUMENTS_READ, Entry, EntryKind, ErrorCode, ErrorMsg, ListArgs, Msg, ReadArgs, ReceiptAck,
            ReceiptBody, Request, ResultMsg, StatusMsg, new_id,
        },
        path,
        signed::{Context, Signed, sign_ack, verify_ack},
    },
    store::{
        APPROVAL_PREFIX, Approval, ApprovalState, ERROR_PREFIX, EventKind, Grant, GrantState, NewApproval, NewEvent,
        NewReceipt, Opened, RECEIPT_PREFIX, ReceiptDirection, StoredRead,
    },
};

/// At most this many reads per contact run at the same time.
pub const MAX_READS: usize = 2;
/// The `retryAfter` of a read over that limit, in seconds.
pub const READS_RETRY_AFTER: u64 = 2;
/// Events are kept this long.
pub const EVENTS_KEPT_DAYS: i64 = 90;
/// The `retryAfter` of a read when 20 approvals of the contact wait already, in seconds.
pub const APPROVALS_RETRY_AFTER: u64 = 60;
/// How long after a read was served the same `id` may get the file again: as long as a fetch
/// keeps trying.
pub const REPEAT_WINDOW: chrono::TimeDelta = chrono::TimeDelta::hours(24);

/// What the responder sends back for a request.
pub enum Reply {
    /// One frame, and the exchange is over.
    Frame(Msg),
    /// A served read: the `result`, the raw bytes, then the acknowledgement is awaited.
    Read(Served),
}

/// A read that is served now. It holds its place among the reads of the contact until the
/// exchange is over.
pub struct Served {
    pub result: Msg,
    pub bytes: Vec<u8>,
    pub request_id: String,
    pub receipt_id: String,
    pub receipt_hash: [u8; 32],
    _slot: ReadSlot,
}

/// The reads running per contact.
#[derive(Default, Clone)]
pub struct ReadSlots(Arc<Mutex<HashMap<String, usize>>>);

pub struct ReadSlot {
    slots: ReadSlots,
    contact: String,
}

impl ReadSlots {
    fn take(&self, contact: &str) -> Option<ReadSlot> {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let n = map.entry(contact.to_owned()).or_default();
        if *n >= MAX_READS {
            return None;
        }
        *n += 1;
        Some(ReadSlot { slots: self.clone(), contact: contact.to_owned() })
    }
}

impl Drop for ReadSlot {
    fn drop(&mut self) {
        let mut map = self.slots.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = map.get_mut(&self.contact) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&self.contact);
            }
        }
    }
}

fn error(code: ErrorCode, id: &str) -> Msg {
    Msg::Error(ErrorMsg::new(code, Some(id.to_owned())))
}

fn internal(e: anyhow::Error, id: &str) -> Msg {
    tracing::error!("serving documents: {e:#}");
    error(ErrorCode::Internal, id)
}

// ---------- serving ----------

/// Steps 1 to 3 of the document actions: the grant.
fn grant_for(shared: &Shared, device: &str, req: &Request) -> anyhow::Result<Result<Grant, ErrorCode>> {
    let Some(grant) = req.grant.as_deref().map(|id| shared.store.given_grant(id)).transpose()?.flatten() else {
        return Ok(Err(ErrorCode::NoGrant));
    };
    // 1. Given to this contact through the agent `to`, and active. Anything else looks the
    // same from outside.
    if grant.contact != device || grant.own_agent != req.to || grant.state != GrantState::Active {
        return Ok(Err(ErrorCode::NoGrant));
    }
    // 2. By our clock.
    if grant.expires_at.as_deref().and_then(normalize_time).is_some_and(|end| end <= Utc::now()) {
        return Ok(Err(ErrorCode::GrantExpired));
    }
    // 3.
    if grant.peer_agent != crate::store::ALL && grant.peer_agent != req.from {
        return Ok(Err(ErrorCode::NoGrant));
    }
    Ok(Ok(grant))
}

fn record(shared: &Shared, device: &str, req: &Request, kind: EventKind, path: &str, code: Option<ErrorCode>) {
    let event = NewEvent {
        contact: device,
        own_agent: &req.to,
        peer_agent: &req.from,
        kind,
        grant_id: req.grant.as_deref(),
        // Only a path that passed the rules is kept.
        path: path::valid_path(path).then_some(path),
        code: code.map(ErrorCode::as_str),
    };
    if let Err(e) = shared.store.record_event(&event) {
        tracing::error!("recording an event: {e:#}");
    }
    shared.bump();
}

fn folder(grant: &Grant) -> Option<&std::path::Path> {
    grant.path.as_deref().map(std::path::Path::new)
}

fn rules(grant: &Grant) -> Rules {
    Rules::new(grant.exceptions.as_deref().unwrap_or_default())
}

/// `documents.list`, after the common checks. A list is not stored.
pub fn serve_list(shared: &Shared, remote: EndpointId, req: &Request) -> Msg {
    let device = remote.to_string();
    let ListArgs { path: dir, after } = req.list_args().expect("checked in step 1");
    let refuse = |code: ErrorCode| {
        record(shared, &device, req, EventKind::Refused, &dir, Some(code));
        error(code, &req.id)
    };
    let grant = match grant_for(shared, &device, req) {
        Ok(Ok(g)) => g,
        Ok(Err(code)) => return refuse(code),
        Err(e) => return internal(e, &req.id),
    };
    // 4.
    let rules = rules(&grant);
    let found = folder(&grant).and_then(|f| serve::resolve(f, &dir, &rules, Want::Dir));
    let Some(Found::Dir(handle)) = found else { return refuse(ErrorCode::NotFound) };
    // 7. As many entries as fit: the frame is measured with the longest `next` there can be.
    let mut answer = ResultMsg {
        entries: Some(vec![]),
        next: Some(Some("x".repeat(path::MAX_SEGMENT_BYTES))),
        ..ResultMsg::done(&req.id)
    };
    let base = crate::proto::msg::encode(&Msg::Result(answer.clone())).len();
    let segs = path::segments(&dir).expect("resolved");
    let (entries, more) = serve::page(&handle, &segs, &rules, after.as_deref(), MAX_LIST_FRAME.saturating_sub(base));
    answer.next = Some(more.then(|| entries.last().map(|e| e.name.clone())).flatten());
    answer.entries = Some(entries);
    record(shared, &device, req, EventKind::List, &dir, None);
    tracing::info!(peer = %remote.fmt_short(), grant = req.grant.as_deref().unwrap_or(""), "folder listed");
    Msg::Result(answer)
}

/// `documents.read`, after the common checks.
pub fn serve_read(shared: &Shared, remote: EndpointId, req: &Request) -> Reply {
    serve_read_with(shared, remote, req, None)
}

/// `documents.read`. With `allowed`, the stored outcome `approval:<seq>` of a read the person
/// allowed: step 6 is passed, the receipt says `approved`, and the outcome is replaced.
fn serve_read_with(shared: &Shared, remote: EndpointId, req: &Request, allowed: Option<&str>) -> Reply {
    let device = remote.to_string();
    let ReadArgs { path: file } = req.read_args().expect("checked in step 1");
    // A refusal is the outcome of this `id`: a repeat gets the same error.
    let refuse = |code: ErrorCode| {
        record(shared, &device, req, EventKind::Refused, &file, Some(code));
        match shared.store.store_read_error(&device, &req.id, code.as_str(), allowed) {
            Ok(None) => Reply::Frame(error(code, &req.id)),
            Ok(Some(known)) => repeat(shared, remote, req, &known),
            Err(e) => Reply::Frame(internal(e, &req.id)),
        }
    };
    let grant = match grant_for(shared, &device, req) {
        Ok(Ok(g)) => g,
        Ok(Err(code)) => return refuse(code),
        Err(e) => return Reply::Frame(internal(e, &req.id)),
    };
    // 4.
    let rules = rules(&grant);
    let found = folder(&grant).and_then(|f| serve::resolve(f, &file, &rules, Want::File));
    let Some(Found::File(handle, meta)) = found else { return refuse(ErrorCode::NotFound) };
    // 5.
    if meta.len() > MAX_READ {
        return refuse(ErrorCode::TooLarge);
    }
    // 6. Without a decision the person is asked: the approval is the outcome of this `id`.
    let segs = path::segments(&file).expect("resolved");
    if allowed.is_none() && rules.asks(&segs) {
        return ask_person(shared, remote, req, &grant, &file);
    }
    let Some(slot) = shared.reads.take(&device) else {
        let mut e = ErrorMsg::new(ErrorCode::Busy, Some(req.id.clone()));
        e.retry_after = Some(READS_RETRY_AFTER);
        return Reply::Frame(Msg::Error(e));
    };
    // 7.
    let bytes = match serve::read_all(handle, &meta) {
        Ok(b) => b,
        Err(ReadError::TooLarge) => return refuse(ErrorCode::TooLarge),
        Err(ReadError::Failed) => {
            return Reply::Frame(internal(anyhow::anyhow!("reading a shared file failed"), &req.id));
        }
    };
    let sha256 = HEXLOWER.encode(&Sha256::digest(&bytes));
    let body = ReceiptBody {
        v: 1,
        kind: "receipt".into(),
        request: req.id.clone(),
        grant: grant.id.clone(),
        grant_version: grant.version,
        server: shared.id().to_string(),
        client: device.clone(),
        from: req.from.clone(),
        to: req.to.clone(),
        action: DOCUMENTS_READ.into(),
        label: grant.label.clone(),
        path: file.clone(),
        size: bytes.len() as u64,
        sha256: sha256.clone(),
        approved: allowed.is_some(),
        at: crate::proto::msg::now(),
    };
    let body = match serde_json::to_vec(&body) {
        Ok(b) => b,
        Err(e) => return Reply::Frame(internal(e.into(), &req.id)),
    };
    let receipt = Signed::new(shared.endpoint.secret_key(), Context::Receipt, &body);
    let hash: [u8; 32] = Sha256::digest(&body).into();
    let receipt_id = HEXLOWER.encode(&hash);
    let stored = shared.store.store_served_read(
        &NewReceipt {
            id: &receipt_id,
            contact: &device,
            request_id: &req.id,
            grant_id: &grant.id,
            path: &file,
            size: bytes.len() as u64,
            sha256: &sha256,
            signed: &receipt,
        },
        allowed,
    );
    match stored {
        Ok(StoredRead::New) => {}
        // The same request arrived twice at once: the first one's outcome counts.
        Ok(StoredRead::Known(known)) => {
            drop(slot);
            return repeat(shared, remote, req, &known);
        }
        Err(e) => return Reply::Frame(internal(e, &req.id)),
    }
    shared.bump();
    tracing::info!(peer = %remote.fmt_short(), size = bytes.len(), "file served");
    let result = ResultMsg {
        size: Some(bytes.len() as u64),
        sha256: Some(sha256),
        receipt: Some(receipt),
        ..ResultMsg::done(&req.id)
    };
    Reply::Read(Served {
        result: Msg::Result(result),
        bytes,
        request_id: req.id.clone(),
        receipt_id,
        receipt_hash: hash,
        _slot: slot,
    })
}

/// Step 6 without a decision: stores an approval for the person and answers `needs_approval`.
/// Its deadline is the request's.
fn ask_person(shared: &Shared, remote: EndpointId, req: &Request, grant: &Grant, file: &str) -> Reply {
    let device = remote.to_string();
    let Some(deadline) = normalize_time(&req.deadline) else {
        return Reply::Frame(error(ErrorCode::BadRequest, &req.id));
    };
    let deadline = deadline.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let opened = shared.store.open_approval(&NewApproval {
        contact: &device,
        request_id: &req.id,
        grant_id: &grant.id,
        peer_agent: &req.from,
        path: file,
        deadline: &deadline,
    });
    match opened {
        Ok(Opened::New(seq)) => {
            shared.bump();
            tracing::info!(peer = %remote.fmt_short(), seq, "a read waits for the person's decision");
            super::notices::notify(shared, super::notices::Cause::ReadWaits);
            Reply::Frame(Msg::Status(StatusMsg::new(&req.id, "needs_approval")))
        }
        // The same request arrived twice at once: the first one's outcome counts.
        Ok(Opened::Known(known)) => repeat(shared, remote, req, &known),
        Ok(Opened::Full) => {
            let mut e = ErrorMsg::new(ErrorCode::Busy, Some(req.id.clone()));
            e.retry_after = Some(APPROVALS_RETRY_AFTER);
            Reply::Frame(Msg::Error(e))
        }
        Err(e) => Reply::Frame(internal(e, &req.id)),
    }
}

/// A repeat of a read that waited for the person. Waiting: the same `status`. Declined:
/// `denied`. No decision before the deadline: `deadline_passed`. Allowed: the read goes on.
fn repeat_approval(shared: &Shared, remote: EndpointId, req: &Request, outcome: &str, approval: Approval) -> Reply {
    // The repeat must ask for what was approved. Another path under the same `id` is not.
    let same = req.read_args().is_some_and(|a| a.path == approval.path)
        && req.grant.as_deref() == Some(approval.grant_id.as_str())
        && req.from == approval.peer_agent;
    if !same {
        tracing::info!(peer = %remote.fmt_short(), "a repeat asked for something other than its approval");
        return Reply::Frame(error(ErrorCode::BadRequest, &req.id));
    }
    match approval.state {
        ApprovalState::Waiting if approval.is_open() => {
            Reply::Frame(Msg::Status(StatusMsg::new(&req.id, "needs_approval")))
        }
        ApprovalState::Waiting | ApprovalState::Expired => Reply::Frame(error(ErrorCode::DeadlinePassed, &req.id)),
        ApprovalState::Declined => Reply::Frame(error(ErrorCode::Denied, &req.id)),
        ApprovalState::Allowed => serve_read_with(shared, remote, req, Some(outcome)),
    }
}

/// The answer to a request whose `id` is known, from its stored outcome. A served read is read
/// again: the same bytes get the same receipt, other bytes get `changed`.
pub fn repeat(shared: &Shared, remote: EndpointId, req: &Request, outcome: &str) -> Reply {
    let device = remote.to_string();
    if let Some(seq) = outcome.strip_prefix(APPROVAL_PREFIX) {
        return match seq.parse().map(|seq| shared.store.approval(seq)) {
            Ok(Ok(Some(a))) if a.contact == device => repeat_approval(shared, remote, req, outcome, a),
            Ok(Ok(_)) | Err(_) => Reply::Frame(internal(anyhow::anyhow!("a stored approval is missing"), &req.id)),
            Ok(Err(e)) => Reply::Frame(internal(e, &req.id)),
        };
    }
    if let Some(code) = outcome.strip_prefix(ERROR_PREFIX) {
        let code: ErrorCode = serde_json::from_value(serde_json::Value::from(code)).unwrap_or(ErrorCode::Internal);
        return Reply::Frame(error(code, &req.id));
    }
    let Some(receipt_id) = outcome.strip_prefix(RECEIPT_PREFIX) else {
        return Reply::Frame(internal(anyhow::anyhow!("unknown stored outcome {outcome:?}"), &req.id));
    };
    let receipt = match shared.store.receipt(ReceiptDirection::Issued, receipt_id) {
        Ok(Some(r)) if r.contact == device => r,
        Ok(_) => return Reply::Frame(internal(anyhow::anyhow!("a stored receipt is missing"), &req.id)),
        Err(e) => return Reply::Frame(internal(e, &req.id)),
    };
    // The repeat must ask for what was served. Another path under the same `id` is not.
    let same = req.read_args().is_some_and(|a| a.path == receipt.path)
        && req.grant.as_deref() == Some(receipt.grant_id.as_str());
    if !same {
        tracing::info!(peer = %remote.fmt_short(), "a repeat asked for something other than what was served");
        return Reply::Frame(error(ErrorCode::BadRequest, &req.id));
    }
    // A fetch keeps trying for 24 hours. Later, a repeat is no longer one.
    let served_at = normalize_time(&receipt.created_at);
    if served_at.is_none_or(|t| t + REPEAT_WINDOW <= Utc::now()) {
        return Reply::Frame(error(ErrorCode::DeadlinePassed, &req.id));
    }
    let Some(slot) = shared.reads.take(&device) else {
        let mut e = ErrorMsg::new(ErrorCode::Busy, Some(req.id.clone()));
        e.retry_after = Some(READS_RETRY_AFTER);
        return Reply::Frame(Msg::Error(e));
    };
    // The file is found as for any read, with the grant's folder and its "Not shared" entries
    // as they are now. Whatever keeps the same bytes from being read is `changed`.
    let grant = match shared.store.given_grant(&receipt.grant_id) {
        Ok(g) => g,
        Err(e) => return Reply::Frame(internal(e, &req.id)),
    };
    let bytes = grant.as_ref().and_then(|g| {
        let found = serve::resolve(folder(g)?, &receipt.path, &rules(g), Want::File)?;
        let Found::File(handle, meta) = found else { return None };
        serve::read_all(handle, &meta).ok()
    });
    let Some(bytes) = bytes.filter(|b| HEXLOWER.encode(&Sha256::digest(b)) == receipt.sha256) else {
        tracing::info!(peer = %remote.fmt_short(), "a repeated read found a changed file");
        return Reply::Frame(error(ErrorCode::Changed, &req.id));
    };
    let Some(hash) = receipt.signed.body_sha256() else {
        return Reply::Frame(internal(anyhow::anyhow!("a stored receipt is not base64"), &req.id));
    };
    tracing::info!(peer = %remote.fmt_short(), "file served again for a repeated request");
    let result = ResultMsg {
        size: Some(receipt.size),
        sha256: Some(receipt.sha256.clone()),
        receipt: Some(receipt.signed.clone()),
        ..ResultMsg::done(&req.id)
    };
    Reply::Read(Served {
        result: Msg::Result(result),
        bytes,
        request_id: req.id.clone(),
        receipt_id: receipt.id,
        receipt_hash: hash,
        _slot: slot,
    })
}

/// An acknowledgement that came on the stream of its read, or as its own exchange. Returns
/// whether it was valid.
pub fn take_ack(shared: &Shared, remote: EndpointId, receipt_id: &str, hash: &[u8; 32], ack: &ReceiptAck) -> bool {
    if !verify_ack(&remote, hash, &ack.sig) {
        tracing::info!(peer = %remote.fmt_short(), "an acknowledgement did not verify");
        return false;
    }
    match shared.store.set_receipt_ack(receipt_id, &ack.sig) {
        Ok(true) => {
            shared.bump();
            tracing::info!(peer = %remote.fmt_short(), "receipt acknowledged");
        }
        Ok(false) => {}
        Err(e) => tracing::error!("storing an acknowledgement: {e:#}"),
    }
    true
}

/// `receipt.ack` as its own exchange, for an acknowledgement that did not make it on the
/// stream of its read.
pub fn handle_ack(shared: &Shared, remote: EndpointId, ack: ReceiptAck) -> Msg {
    if let Some(refusal) = super::grants::admit(shared, remote, Some(&ack.id)) {
        return refusal;
    }
    let receipt = match shared.store.issued_receipt_for(&remote.to_string(), &ack.id) {
        Ok(Some(r)) => r,
        Ok(None) => return error(ErrorCode::NotFound, &ack.id),
        Err(e) => return internal(e, &ack.id),
    };
    let Some(hash) = receipt.signed.body_sha256() else {
        return internal(anyhow::anyhow!("a stored receipt is not base64"), &ack.id);
    };
    if !take_ack(shared, remote, &receipt.id, &hash, &ack) {
        return error(ErrorCode::BadRequest, &ack.id);
    }
    Msg::Result(ResultMsg::done(&ack.id))
}

// ---------- requesting ----------

/// Why a list or a read on the requesting side did not succeed.
#[derive(Debug, thiserror::Error)]
pub enum DocError {
    /// A path we were about to send breaks the path rules. Nothing was sent.
    #[error("the path breaks the path rules")]
    BadPath,
    /// The other device does not list the feature `grants`. Nothing was sent.
    #[error("the other device needs to update Klopf")]
    NeedsUpdate,
    #[error(transparent)]
    Peer(#[from] PeerError),
    /// The answer, the bytes or the receipt did not match. Nothing is kept.
    #[error("the answer did not match: {0}")]
    Corrupt(&'static str),
    /// The answer announced more than 10 MiB. The stream was closed before a byte was read.
    #[error("the file is larger than 10 MiB")]
    TooLarge,
    /// The answer announced more bytes than the contact's inbox folder has room for. The
    /// stream was closed before a byte was read.
    #[error("the inbox folder for this contact is full")]
    Quota,
    /// The hold switch is on and the contact has not listed this path. Nothing was sent.
    #[error("the contact has not listed this path")]
    NotListed,
    /// The hold switch is on and the agent is not visible to the contact. Nothing was sent.
    #[error("the agent is hidden from this contact")]
    AgentHidden,
}

// ---------- listed paths (the hold switch) ----------

/// Listings are remembered this long.
pub const LISTING_TTL: Duration = Duration::from_secs(10 * 60);
/// At most this many pages of one directory are asked for to find a name.
pub const MAX_LISTED_PAGES: usize = 20;

/// The names a contact returned per directory of a grant, for the hold switch.
#[derive(Default)]
pub struct Listings(Mutex<HashMap<(String, String, String), Listing>>);

struct Listing {
    at: Instant,
    names: HashSet<String>,
    /// The `next` of the last page seen; `None` once the last page was seen.
    next: Option<String>,
    pages: usize,
}

impl Listings {
    fn key(t: &Target<'_>, dir: &str) -> (String, String, String) {
        (t.contact.to_string(), t.grant.to_owned(), dir.to_owned())
    }

    /// Notes a page the contact returned for `dir`. `after` is the name it started after.
    fn note(&self, t: &Target<'_>, dir: &str, after: Option<&str>, page: &Page) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(Self::key(t, dir)).or_insert_with(|| Listing {
            at: Instant::now(),
            names: HashSet::new(),
            next: None,
            pages: 0,
        });
        if entry.at.elapsed() > LISTING_TTL || after.is_none() {
            *entry = Listing { at: Instant::now(), names: HashSet::new(), next: None, pages: 0 };
        }
        entry.names.extend(page.entries.iter().map(|e| e.name.clone()));
        entry.next = page.next.clone();
        entry.pages += 1;
    }

    /// Whether the contact returned `name` for `dir` within the last 10 minutes. `Err` holds
    /// where to go on paging: the `next` of the last page, if there are more pages to ask for.
    fn has(&self, t: &Target<'_>, dir: &str, name: &str) -> Result<(), Option<(Option<String>, usize)>> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(&Self::key(t, dir)).filter(|l| l.at.elapsed() <= LISTING_TTL) {
            Some(l) if l.names.contains(name) => Ok(()),
            Some(l) => Err(l.next.clone().map(|n| (Some(n), l.pages))),
            None => Err(Some((None, 0))),
        }
    }
}

/// With the hold switch on: whether the contact has the switch on, and the agent may send.
fn hold_check(shared: &Shared, t: &Target<'_>) -> Result<bool, DocError> {
    let id = t.contact.to_string();
    let contact = shared.store.contact(&id).ok().flatten();
    // The person acts in person: nothing of theirs waits for their own OK.
    if t.from == crate::store::PERSON {
        return Ok(false);
    }
    // A path is text that reaches the contact: "Ask me before it sends" of an app counts too.
    let app_asks = shared.store.app(t.from).ok().flatten().is_some_and(|a| a.ask_first);
    let Some(c) = contact.filter(|c| c.hold_outgoing || app_asks) else { return Ok(false) };
    let visible = shared.store.agent(t.from).ok().flatten().is_some_and(|a| a.visible_to_contact(&c.device_id));
    if visible { Ok(true) } else { Err(DocError::AgentHidden) }
}

/// Checks that every segment of `path` is a name the contact listed in its parent, starting at
/// the root of the shared folder. Lists what it has to on `peer`, at most 20 pages per
/// directory.
async fn ensure_listed(
    shared: &Shared,
    peer: &super::peer::PeerConn,
    t: &Target<'_>,
    path: &str,
) -> Result<(), DocError> {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    for i in 0..segments.len() {
        let dir = segments[..i].join("/");
        let name = segments[i];
        loop {
            let after = match shared.listings.has(t, &dir, name) {
                Ok(()) => break,
                Err(None) => return Err(DocError::NotListed),
                Err(Some((_, pages))) if pages >= MAX_LISTED_PAGES => return Err(DocError::NotListed),
                Err(Some((after, _))) => after,
            };
            let page = list_on(peer, t, &dir, after.as_deref()).await?;
            shared.listings.note(t, &dir, after.as_deref(), &page);
        }
    }
    Ok(())
}

async fn list_on(
    peer: &super::peer::PeerConn,
    t: &Target<'_>,
    dir: &str,
    after: Option<&str>,
) -> Result<Page, DocError> {
    let request = list_request(t, dir, after);
    let answer = peer.exchange(&request).await;
    let Msg::Result(result) = answer? else { return Err(DocError::Corrupt("not a result")) };
    let Msg::Request(req) = &request else { unreachable!() };
    if result.id != req.id || result.state != "done" {
        return Err(DocError::Corrupt("another request's answer"));
    }
    Ok(checked_page(result))
}

/// One page of a listed folder, after the checks of the requesting side.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub next: Option<String>,
    /// Entries left out because their name broke the rules or their kind is unknown.
    pub dropped: usize,
}

/// A read file, checked against its receipt and acknowledged.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    Done {
        bytes: Vec<u8>,
        sha256: String,
        receipt: Signed,
        receipt_id: String,
    },
    /// The person on the other side decides first.
    NeedsApproval,
}

/// What the requester names in a document request.
#[derive(Debug, Clone)]
pub struct Target<'a> {
    pub contact: EndpointId,
    /// Our agent.
    pub from: &'a str,
    /// The contact's agent.
    pub to: &'a str,
    pub grant: &'a str,
    /// The deadline of a read: a fetch's own, so that an approval waits as long as the fetch.
    /// Without it, two minutes from now.
    pub deadline: Option<&'a str>,
}

fn deadline() -> String {
    (Utc::now() + chrono::Duration::minutes(2)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn list_request(t: &Target<'_>, dir: &str, after: Option<&str>) -> Msg {
    Msg::Request(Request {
        id: new_id(),
        from: t.from.to_owned(),
        to: t.to.to_owned(),
        action: DOCUMENTS_LIST.into(),
        grant: Some(t.grant.to_owned()),
        args: ListArgs { path: dir.to_owned(), after: after.map(str::to_owned) }.into(),
        deadline: deadline(),
    })
}

pub fn read_request(t: &Target<'_>, id: &str, file: &str) -> Msg {
    Msg::Request(Request {
        id: id.to_owned(),
        from: t.from.to_owned(),
        to: t.to.to_owned(),
        action: DOCUMENTS_READ.into(),
        grant: Some(t.grant.to_owned()),
        args: ReadArgs { path: file.to_owned() }.into(),
        deadline: t.deadline.map_or_else(deadline, str::to_owned),
    })
}

/// A connection to a device that speaks Stage 2. A Stage 2 message goes only to a peer that
/// listed the feature in its `hello`.
async fn connect(shared: &Shared, contact: EndpointId) -> Result<super::peer::PeerConn, DocError> {
    let peer = shared.connect(contact).await?;
    if !peer.remote_hello().known_features().contains(&crate::proto::feature::GRANTS) {
        peer.close();
        return Err(DocError::NeedsUpdate);
    }
    Ok(peer)
}

/// Lists one directory of a folder shared with us.
pub async fn list(shared: &Shared, t: &Target<'_>, dir: &str, after: Option<&str>) -> Result<Page, DocError> {
    if !path::valid_path(dir) || after.is_some_and(|a| !path::valid_segment(a)) {
        return Err(DocError::BadPath);
    }
    let held = hold_check(shared, t)?;
    if held
        && let Some(a) = after
        && shared.listings.has(t, dir, a).is_err()
    {
        // `after` must be a name the contact returned for this directory.
        return Err(DocError::NotListed);
    }
    let peer = connect(shared, t.contact).await?;
    let outcome = async {
        if held {
            ensure_listed(shared, &peer, t, dir).await?;
        }
        let page = list_on(&peer, t, dir, after).await?;
        shared.listings.note(t, dir, after, &page);
        Ok(page)
    }
    .await;
    peer.close();
    outcome
}

/// The requester's checks on a list: every name passes the path rules, once, and the kind is
/// known; a file has a size.
pub fn checked_page(result: ResultMsg) -> Page {
    let all = result.entries.unwrap_or_default();
    let total = all.len();
    let mut seen = std::collections::HashSet::new();
    let entries: Vec<Entry> = all
        .into_iter()
        .filter(|e| {
            path::valid_segment(&e.name)
                && e.kind != EntryKind::Other
                && (e.kind != EntryKind::File || e.size.is_some())
                && seen.insert(e.name.clone())
        })
        .map(|mut e| {
            if e.kind == EntryKind::Dir {
                e.size = None;
                e.modified = None;
            }
            e.modified = e.modified.filter(|m| normalize_time(m).is_some());
            e
        })
        .collect();
    let next = result.next.flatten().filter(|n| path::valid_segment(n));
    Page { dropped: total - entries.len(), entries, next }
}

/// Reads one file of a folder shared with us, with the request `id` given, so that a repeat
/// after a broken stream uses the same one. `room` is the number of bytes the file may have
/// at most, for the quota. The size is checked before a byte is read; the bytes are checked
/// against the answer and the receipt, then the receipt is acknowledged and stored.
pub async fn read(shared: &Shared, t: &Target<'_>, id: &str, file: &str, room: u64) -> Result<Read, DocError> {
    if file.is_empty() || !path::valid_path(file) {
        return Err(DocError::BadPath);
    }
    let held = hold_check(shared, t)?;
    let request = read_request(t, id, file);
    let peer = connect(shared, t.contact).await?;
    let outcome = async {
        if held {
            ensure_listed(shared, &peer, t, file).await?;
        }
        read_on(shared, &peer, t, id, file, &request, room).await
    }
    .await;
    peer.close();
    outcome
}

async fn read_on(
    shared: &Shared,
    peer: &super::peer::PeerConn,
    t: &Target<'_>,
    id: &str,
    file: &str,
    request: &Msg,
    room: u64,
) -> Result<Read, DocError> {
    let (answer, mut stream) = peer.start_read(request).await?;
    let result = match answer {
        Msg::Result(r) => r,
        Msg::Status(s) if s.id == id && s.state == "needs_approval" => {
            stream.abandon();
            return Ok(Read::NeedsApproval);
        }
        Msg::Error(e) => {
            stream.abandon();
            return Err(PeerError::Rejected(e).into());
        }
        _ => {
            stream.abandon();
            return Err(DocError::Corrupt("not a result"));
        }
    };
    let (Some(size), Some(sha256), Some(receipt)) = (result.size, result.sha256.clone(), result.receipt.clone()) else {
        stream.abandon();
        return Err(DocError::Corrupt("a result without size, checksum or receipt"));
    };
    if result.id != id || result.state != "done" {
        stream.abandon();
        return Err(DocError::Corrupt("the result does not fit the request"));
    }
    // Step 1 of the checks on arrival, before a byte is read.
    if size > MAX_READ || size > room {
        stream.abandon();
        return Err(if size > MAX_READ { DocError::TooLarge } else { DocError::Quota });
    }
    let bytes = stream.bytes(size as usize).await?;
    let checked = check_receipt(shared, t, id, file, &bytes, &sha256, &receipt);
    let (hash, receipt_id) = match checked {
        Ok(v) => v,
        Err(e) => {
            stream.abandon();
            return Err(e);
        }
    };
    let sig = sign_ack(shared.endpoint.secret_key(), &hash);
    let stored = shared.store.store_received_receipt(
        &NewReceipt {
            id: &receipt_id,
            contact: &t.contact.to_string(),
            request_id: id,
            grant_id: t.grant,
            path: file,
            size,
            sha256: &sha256,
            signed: &receipt,
        },
        &sig,
    );
    if let Err(e) = stored {
        tracing::error!("storing a received receipt: {e:#}");
    }
    // The file is here and checked. An acknowledgement that does not get through now goes
    // out again as its own exchange.
    let delivered = if shared.skip_ack_on_stream.load(std::sync::atomic::Ordering::Relaxed) {
        stream.abandon();
        false
    } else {
        match stream.finish_with(&Msg::ReceiptAck(ReceiptAck { id: id.to_owned(), sig })).await {
            Ok(()) => true,
            Err(e) => {
                tracing::info!("the acknowledgement did not get through: {e}");
                false
            }
        }
    };
    if delivered {
        if let Err(e) = shared.store.ack_delivered(&receipt_id) {
            tracing::error!("noting an acknowledgement: {e:#}");
        }
    } else {
        shared.wake_acks();
    }
    Ok(Read::Done { bytes, sha256, receipt, receipt_id })
}

/// The requester's checks on the bytes and the receipt. Returns the receipt's hash and ID.
fn check_receipt(
    shared: &Shared,
    t: &Target<'_>,
    id: &str,
    file: &str,
    bytes: &[u8],
    sha256: &str,
    receipt: &Signed,
) -> Result<([u8; 32], String), DocError> {
    if HEXLOWER.encode(&Sha256::digest(bytes)) != sha256 {
        return Err(DocError::Corrupt("the bytes do not match their checksum"));
    }
    let Some(body) = receipt.open_as::<ReceiptBody>(&t.contact, Context::Receipt) else {
        return Err(DocError::Corrupt("the receipt does not verify"));
    };
    let fits = body.v == 1
        && body.kind == "receipt"
        && body.request == id
        && body.grant == t.grant
        && body.server == t.contact.to_string()
        && body.client == shared.id().to_string()
        && body.from == t.from
        && body.to == t.to
        && body.action == DOCUMENTS_READ
        && body.path == file
        && body.size == bytes.len() as u64
        && body.sha256 == sha256;
    if !fits {
        return Err(DocError::Corrupt("the receipt does not fit the request"));
    }
    let hash = receipt.body_sha256().ok_or(DocError::Corrupt("the receipt is not base64"))?;
    Ok((hash, HEXLOWER.encode(&hash)))
}

/// Writes a served read onto its stream and waits for the acknowledgement.
pub(crate) async fn send_served(
    shared: &Shared,
    remote: EndpointId,
    served: Served,
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
) {
    use crate::proto::frame::{read_frame, write_frame};
    if write_frame(send, &crate::proto::msg::encode(&served.result)).await.is_err()
        || send.write_all(&served.bytes).await.is_err()
    {
        tracing::info!(peer = %remote.fmt_short(), "the stream broke while a file was sent");
        return;
    }
    let ack = tokio::time::timeout(std::time::Duration::from_secs(30), read_frame(recv)).await;
    match ack.map(|r| r.map(|b| crate::proto::msg::decode(&b))) {
        Ok(Ok(Ok(Msg::ReceiptAck(ack)))) if ack.id == served.request_id => {
            take_ack(shared, remote, &served.receipt_id, &served.receipt_hash, &ack);
        }
        Ok(Ok(_)) => tracing::info!(peer = %remote.fmt_short(), "no valid acknowledgement on the stream"),
        Ok(Err(_)) | Err(_) => tracing::info!(peer = %remote.fmt_short(), "delivered, not confirmed"),
    }
}

/// Forgets events older than 90 days.
pub fn prune_events(shared: &Shared) -> anyhow::Result<usize> {
    let before =
        (Utc::now() - chrono::Duration::days(EVENTS_KEPT_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    shared.store.prune_events(&before)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: EntryKind, size: Option<u64>) -> Entry {
        Entry { name: name.into(), kind, size, modified: None, ask: false }
    }

    /// The requester's checks on a list: a name that breaks the rules, a repeated name, an
    /// unknown kind and a file without a size never reach an agent.
    #[test]
    fn a_page_keeps_only_entries_that_pass_the_checks() {
        let result = ResultMsg {
            entries: Some(vec![
                entry("a.pdf", EntryKind::File, Some(10)),
                entry("no-size.pdf", EntryKind::File, None),
                entry("2026", EntryKind::Dir, Some(99)),
                entry("../x", EntryKind::File, Some(1)),
                entry("a.pdf", EntryKind::File, Some(11)),
                entry("odd", EntryKind::Other, None),
            ]),
            next: Some(Some("2026".into())),
            ..ResultMsg::done("r1")
        };
        let page = checked_page(result);
        let kept: Vec<(&str, Option<u64>)> = page.entries.iter().map(|e| (e.name.as_str(), e.size)).collect();
        assert_eq!(kept, [("a.pdf", Some(10)), ("2026", None)]);
        assert_eq!(page.dropped, 4);
        assert_eq!(page.next.as_deref(), Some("2026"));
    }
}
