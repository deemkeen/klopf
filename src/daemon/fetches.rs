//! Fetching a file from a folder a contact shares (SPEC-STAGE2, "A fetch from start to end"
//! and "Checks on arrival"). An own agent starts a fetch; the daemon does the rest and the
//! agent gets a local path, never bytes.
//!
//! Steps 1 to 4 of the checks on arrival run in [`documents::read`]: the size and the quota
//! before a byte is read, the length, the checksum and the receipt. Steps 5 and 6, the type
//! check and the scanner, run here, and then the file is placed and marked.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use chrono::Utc;
use iroh::EndpointId;

use super::{
    Shared,
    documents::{self, DocError, Read, Target},
    inbox,
    linking::after,
    messages::{RETRY_CAP, backoff, normalize_time},
    peer::PeerError,
    scanner::SCAN_TIMEOUT,
    settings, typecheck,
};
use crate::{
    http::text,
    proto::{
        link::parse_device_id,
        msg::{ErrorCode, Retry, new_id, now},
        path,
    },
    store::{Contact, ContactState, Fetch, FetchEnd, FetchState, Grant, GrantDirection, GrantState, Lookup},
};

/// How long a fetch keeps trying.
pub const FETCH_DEADLINE: Duration = Duration::from_secs(24 * 3600);
/// How long `POST /fetches` waits for a final state.
pub const FIRST_WAIT: Duration = Duration::from_secs(30);
/// The first repeat of a read that needs approval, doubling up to [`RETRY_CAP`].
pub const APPROVAL_FIRST: Duration = Duration::from_secs(5);
/// So many files of one contact may be on their way before Klopf gets no more by itself.
const MOST_BY_ITSELF: usize = 20;
/// When Klopf looks again for the folder of a file it gets by itself: the message can be here
/// before the share is.
const LOOK_AGAIN: [Duration; 4] =
    [Duration::from_secs(1), Duration::from_secs(4), Duration::from_secs(15), Duration::from_secs(60)];
/// The default quota of one contact's folder in the inbox, in MiB.
pub const DEFAULT_QUOTA_MB: u64 = 500;
/// The longest one attempt may take: connecting, the answer, 10 MiB and the acknowledgement.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(200);

/// Local codes a fetch can end with, besides the wire codes (SPEC-STAGE2, "Checks on arrival").
pub mod codes {
    pub const QUOTA: &str = "quota";
    pub const CORRUPT: &str = "corrupt";
    pub const TYPE_BLOCKED: &str = "type_blocked";
    pub const WRONG_CONTENT: &str = "wrong_content";
    pub const SCANNER: &str = "scanner";
    pub const BAD_PATH: &str = "bad_path";
    /// The contact's Klopf does not list the feature `grants`.
    pub const NEEDS_UPDATE: &str = "needs_update";
    /// The hold switch is on and the contact has not listed this path.
    pub const NOT_LISTED: &str = "not_listed";
    /// The hold switch is on and the agent is not visible to the contact.
    pub const AGENT_HIDDEN: &str = "agent_hidden";
}

/// 5, 10, 20 seconds and so on, capped at 5 minutes.
pub fn approval_backoff(tries: u32) -> Duration {
    (APPROVAL_FIRST * (1u32 << tries.saturating_sub(1).min(8))).min(RETRY_CAP)
}

/// The quota of one contact's folder, in bytes.
pub fn quota_bytes(shared: &Shared) -> u64 {
    let mb = shared
        .store
        .setting(crate::store::keys::INBOX_QUOTA_MB)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_QUOTA_MB);
    mb.saturating_mul(1024 * 1024)
}

/// Why a fetch or a list could not start. Nothing was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    #[error("You have no agent with that name.")]
    NoSuchAgent,
    #[error("Write the source as contact/agent, for example ben/books.")]
    BadSource,
    #[error("More than one contact fits. Use more characters of the device ID.")]
    Ambiguous,
    #[error("This agent has no folder with this name from this contact. Look with klopf_shares.")]
    NoShare,
    #[error("The path breaks the path rules.")]
    BadPath,
}

impl StartError {
    /// The local error code of SPEC-STAGE2, where one applies.
    pub fn code(self) -> Option<&'static str> {
        match self {
            StartError::NoShare => Some("no_share"),
            StartError::BadPath => Some(codes::BAD_PATH),
            _ => None,
        }
    }
}

/// A folder a contact shares with an own agent, found from what an agent named.
#[derive(Debug, Clone)]
pub struct Source {
    pub contact: Contact,
    pub device: EndpointId,
    pub grant: Grant,
}

impl Source {
    pub fn target<'a>(&'a self, agent: &'a str) -> Target<'a> {
        Target { contact: self.device, from: agent, to: &self.grant.peer_agent, grant: &self.grant.id, deadline: None }
    }
}

/// Finds the active received grant with label `share` from `from` (`contact/agent`) for the
/// own agent `agent`. An unknown contact and one that shares nothing get the same answer.
pub fn find_share(shared: &Shared, agent: &str, from: &str, share: &str) -> Result<Result<Source, StartError>> {
    if shared.store.agent(agent)?.is_none() {
        return Ok(Err(StartError::NoSuchAgent));
    }
    // `ben/books`, or `ben` for a folder Ben shares directly.
    let Some((contact_ref, their_agent)) = super::messages::parse_target(from) else {
        return Ok(Err(StartError::BadSource));
    };
    let contact = match shared.store.find_contact(contact_ref.trim())? {
        Lookup::Found(c) if c.state == ContactState::Accepted => c,
        Lookup::Ambiguous => return Ok(Err(StartError::Ambiguous)),
        _ => return Ok(Err(StartError::NoShare)),
    };
    let Some(device) = parse_device_id(&contact.device_id) else { return Ok(Err(StartError::NoShare)) };
    let grant = shared.store.grants(GrantDirection::Received, Some(&contact.device_id))?.into_iter().find(|g| {
        g.state == GrantState::Active
            && g.label == share
            && g.peer_agent == their_agent
            && (g.own_agent == agent || g.own_agent == crate::store::ALL)
    });
    Ok(match grant {
        Some(grant) => Ok(Source { contact: *contact, device, grant }),
        None => Err(StartError::NoShare),
    })
}

/// Starts a fetch: the local checks, then a fetch in state `working` with a deadline of 24
/// hours, due now.
pub fn start(shared: &Shared, agent: &str, from: &str, share: &str, file: &str) -> Result<Result<Fetch, StartError>> {
    let source = match find_share(shared, agent, from, share)? {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    if file.is_empty() || !path::valid_path(file) {
        return Ok(Err(StartError::BadPath));
    }
    let deadline = after(FETCH_DEADLINE);
    let f =
        shared.store.insert_fetch(&new_id(), &source.contact.device_id, agent, &source.grant.id, file, &deadline)?;
    tracing::info!(peer = %source.device.fmt_short(), agent, seq = f.seq, "fetch started");
    changed(shared);
    shared.fetch_wakeup.notify_one();
    Ok(Ok(f))
}

/// "Get the file" under a note (SPEC-UI, U6): fetches the file a contact's message points to,
/// through the folder with that label the contact shares with this computer. The share given
/// to one of the own agents is fetched as that agent; one given to all of them as the first
/// own agent, or as the person if there is none, so an older Klopf on the other side still
/// knows the name. Returns `NoShare` if no active share with that label is there.
pub fn start_for_note(shared: &Shared, m: &crate::store::Message) -> Result<Result<Fetch, StartError>> {
    let (Some(label), Some(file)) = (m.ref_label.as_deref(), m.ref_path.as_deref()) else {
        return Ok(Err(StartError::NoShare));
    };
    if file.is_empty() || !path::valid_path(file) {
        return Ok(Err(StartError::BadPath));
    }
    let grants: Vec<Grant> = shared
        .store
        .grants(GrantDirection::Received, Some(&m.contact))?
        .into_iter()
        .filter(|g| g.state == GrantState::Active && g.label == label)
        .collect();
    // The share of the agent that wrote, if it was one; else any share with the label.
    let Some(grant) = grants.iter().find(|g| g.peer_agent == m.from_agent).or(grants.first()).cloned() else {
        return Ok(Err(StartError::NoShare));
    };
    let agent = local_agent(shared, &grant)?;
    let f = shared.store.insert_fetch(&new_id(), &m.contact, &agent, &grant.id, file, &after(FETCH_DEADLINE))?;
    tracing::info!(agent, seq = f.seq, "fetch for a note started");
    changed(shared);
    shared.fetch_wakeup.notify_one();
    Ok(Ok(f))
}

/// The fetch of the file a message points to: `note_fetch:{message seq}` → fetch seq.
const OF_MESSAGE: &str = "note_fetch:";
/// The same key says that Klopf began it by itself.
const BY_ITSELF: &str = "note_by_itself:";

/// The fetch of the file a message points to, if one was begun.
pub fn of_message(shared: &Shared, m: &crate::store::Message) -> Result<Option<Fetch>> {
    match shared.store.setting(&format!("{OF_MESSAGE}{}", m.seq))?.and_then(|s| s.parse::<i64>().ok()) {
        Some(seq) => shared.store.fetch_by_seq(seq),
        None => Ok(None),
    }
}

/// Whether the switch began it and not the person.
pub fn was_by_itself(shared: &Shared, m: &crate::store::Message) -> Result<bool> {
    Ok(shared.store.setting(&format!("{BY_ITSELF}{}", m.seq))?.is_some())
}

/// Remembers the fetch of a message. The person's own "Try again" is no longer by itself.
pub fn set_of_message(shared: &Shared, m: &crate::store::Message, f: &Fetch, by_itself: bool) -> Result<()> {
    let key = format!("{BY_ITSELF}{}", m.seq);
    if by_itself {
        shared.store.set_setting(&key, "1")?;
    } else {
        shared.store.delete_setting(&key)?;
    }
    shared.store.set_setting(&format!("{OF_MESSAGE}{}", m.seq), &f.seq.to_string())
}

/// "Get files from Ben without asking me", for a message that just entered an inbox. Returns
/// whether it has to look again, since the folder is not known here yet.
pub fn get_by_itself(shared: &Shared, seq: i64) -> Result<bool> {
    let Some(m) = shared.store.message(seq)?.filter(|m| m.direction.is_in()) else { return Ok(false) };
    let (Some(label), Some(file)) = (m.ref_label.as_deref(), m.ref_path.as_deref()) else { return Ok(false) };
    let on = shared
        .store
        .contact(&m.contact)?
        .is_some_and(|c| c.state == ContactState::Accepted && c.get_files && !c.locked);
    if !on || of_message(shared, &m)?.is_some() {
        return Ok(false);
    }
    if shared.store.open_fetches(&m.contact)? >= MOST_BY_ITSELF {
        tracing::info!(seq, "too many files of this contact are on their way: the file waits for the person");
        return Ok(false);
    }
    let started = if m.to_agent == crate::store::PERSON {
        start_for_note(shared, &m)?
    } else {
        // The agent it is for gets it, through a folder that agent may read.
        let mut grants = shared.store.grants(GrantDirection::Received, Some(&m.contact))?;
        grants.retain(|g| {
            g.state == GrantState::Active
                && g.label == label
                && (g.own_agent == m.to_agent || g.own_agent == crate::store::ALL)
        });
        // The folder of the agent that wrote, if it was one; else the one with the label.
        grants.sort_by_key(|g| g.peer_agent != m.from_agent);
        match grants.into_iter().next() {
            // A folder for all is not read as an app, which has not asked for this file.
            Some(g) if shared.store.app(&m.to_agent)?.is_some() => start_for_person(shared, &g, file)?,
            Some(g) => start_as(shared, &m.to_agent, &g, file)?,
            None => Err(StartError::NoShare),
        }
    };
    match started {
        Ok(f) => {
            tracing::info!(message = seq, fetch = f.seq, "getting a file without asking");
            set_of_message(shared, &m, &f, true)?;
            shared.bump();
            Ok(false)
        }
        Err(e) => Ok(e == StartError::NoShare),
    }
}

/// [`get_by_itself`] for a message that came from outside just now, and again for a while if its
/// folder is not known here yet.
pub fn get_soon(shared: &Shared, seq: i64) {
    match get_by_itself(shared, seq) {
        Ok(false) => return,
        Ok(true) => {}
        Err(e) => return tracing::error!("getting a file without asking: {e:#}"),
    }
    let Some(shared) = shared.me.upgrade() else { return };
    tokio::spawn(async move {
        for wait in LOOK_AGAIN {
            tokio::time::sleep(wait).await;
            let device = shared.store.message(seq).ok().flatten().and_then(|m| parse_device_id(&m.contact));
            let Some(device) = device else { return };
            if let Err(e) = super::grants::pull(&shared, device).await {
                tracing::warn!("pulling shares: {e:#}");
            }
            match get_by_itself(&shared, seq) {
                Ok(true) => {}
                Ok(false) => return,
                Err(e) => return tracing::error!("getting a file without asking: {e:#}"),
            }
        }
    });
}

/// The own mailbox that uses a folder a contact shares: the agent it was given to, or for one
/// given to all of them the first own agent, or the person if there is none, so an older
/// Klopf on the other side still knows the name.
pub fn local_agent(shared: &Shared, grant: &Grant) -> Result<String> {
    Ok(if grant.own_agent == crate::store::ALL {
        shared
            .store
            .agents_without_apps()?
            .into_iter()
            .next()
            .map_or_else(|| crate::store::PERSON.to_owned(), |a| a.name)
    } else {
        grant.own_agent.clone()
    })
}

/// "Get" in the folder window (SPEC-UI, U8): fetches `file` from a folder the contact shares.
pub fn start_for_person(shared: &Shared, grant: &Grant, file: &str) -> Result<Result<Fetch, StartError>> {
    start_as(shared, &local_agent(shared, grant)?, grant, file)
}

/// Fetches `file` from a share the caller has found, as the own agent `agent`.
pub fn start_as(shared: &Shared, agent: &str, grant: &Grant, file: &str) -> Result<Result<Fetch, StartError>> {
    if grant.state != GrantState::Active || grant.direction != GrantDirection::Received {
        return Ok(Err(StartError::NoShare));
    }
    if file.is_empty() || !path::valid_path(file) {
        return Ok(Err(StartError::BadPath));
    }
    let f = shared.store.insert_fetch(&new_id(), &grant.contact, agent, &grant.id, file, &after(FETCH_DEADLINE))?;
    tracing::info!(agent, seq = f.seq, "fetch started");
    changed(shared);
    shared.fetch_wakeup.notify_one();
    Ok(Ok(f))
}

/// Waits up to `limit` for a fetch to reach a final state. Returns it as it is then.
pub async fn wait_for(shared: &Shared, seq: i64, limit: Duration) -> Result<Option<Fetch>> {
    let mut changes = shared.fetch_changed.subscribe();
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let f = shared.store.fetch_by_seq(seq)?;
        if f.as_ref().is_none_or(|f| f.state.is_final()) {
            return Ok(f);
        }
        if tokio::time::timeout_at(deadline, changes.changed()).await.is_err() {
            return Ok(f);
        }
    }
}

fn changed(shared: &Shared) {
    shared.bump();
    shared.fetch_changed.send_modify(|n| *n += 1);
}

/// The fetches running now, so that one fetch never runs twice at a time.
#[derive(Default)]
pub struct Running(Mutex<HashSet<i64>>);

struct RunningGuard<'a>(&'a Running, i64);

impl Running {
    fn take(&self, seq: i64) -> Option<RunningGuard<'_>> {
        // The lock is released before a guard exists: a guard made and dropped while the lock
        // is held would lock it again in `drop`, and end the fetch that runs.
        let free = self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(seq);
        free.then(|| RunningGuard(self, seq))
    }
}

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

/// Runs due fetches until each one is final or its deadline passes.
pub fn spawn_fetcher(shared: Arc<Shared>) {
    if let Err(e) = shared.store.wake_fetches() {
        tracing::error!("fetches: {e:#}");
    }
    tokio::spawn(async move {
        loop {
            if let Err(e) = round(&shared) {
                tracing::error!("fetches: {e:#}");
            }
            let wait = match shared.store.next_fetch_event() {
                Ok(Some(t)) => normalize_time(&t)
                    .map(|t| (t - Utc::now()).to_std().unwrap_or_default())
                    .unwrap_or(Duration::from_secs(30)),
                _ => Duration::from_secs(30),
            }
            .clamp(Duration::from_millis(200), Duration::from_secs(30));
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = shared.fetch_wakeup.notified() => {}
                _ = shared.endpoint.closed() => break,
            }
        }
    });
}

fn round(shared: &Arc<Shared>) -> Result<()> {
    let now = now();
    if shared.store.expire_fetches(&now)? > 0 {
        changed(shared);
    }
    for f in shared.store.due_fetches(&now)? {
        if shared.fetching.0.lock().unwrap_or_else(|e| e.into_inner()).contains(&f.seq) {
            continue;
        }
        let shared = shared.clone();
        tokio::spawn(async move {
            let Some(_guard) = shared.fetching.take(f.seq) else { return };
            if let Err(e) = attempt(&shared, &f).await {
                tracing::error!("fetch {}: {e:#}", f.seq);
                // Try again later rather than spin.
                let _ = shared.store.retry_fetch(f.seq, f.state, &after(backoff(f.tries + 1)), f.tries + 1);
            }
            changed(&shared);
            shared.fetch_wakeup.notify_one();
        });
    }
    Ok(())
}

/// What one attempt led to.
#[derive(Debug)]
enum Outcome {
    Done {
        local_path: PathBuf,
        size: u64,
        sha256: String,
    },
    Rejected(String),
    /// Again after `wait`, in this state.
    Again(FetchState, Duration),
    /// The file changed: once more with a new `id`.
    Restart,
}

async fn attempt(shared: &Arc<Shared>, f: &Fetch) -> Result<()> {
    let outcome = run(shared, f).await?;
    let tries = f.tries + 1;
    match outcome {
        Outcome::Done { local_path, size, sha256 } => {
            let end = FetchEnd {
                local_path: Some(&local_path.to_string_lossy()),
                size: Some(size),
                sha256: Some(&sha256),
                ..Default::default()
            };
            shared.store.finish_fetch(f.seq, FetchState::Done, &end)?;
            tracing::info!(seq = f.seq, size, "fetched");
        }
        Outcome::Rejected(code) => {
            shared.store.finish_fetch(
                f.seq,
                FetchState::Rejected,
                &FetchEnd { error: Some(&code), ..Default::default() },
            )?;
            tracing::info!(seq = f.seq, code, "fetch rejected");
        }
        Outcome::Again(state, wait) => shared.store.retry_fetch(f.seq, state, &after(wait), tries)?,
        Outcome::Restart => {
            tracing::info!(seq = f.seq, "the file changed; fetching it once more with a new id");
            shared.store.restart_fetch(f.seq, &new_id())?;
        }
    }
    Ok(())
}

async fn run(shared: &Arc<Shared>, f: &Fetch) -> Result<Outcome> {
    let rejected = |code: &str| Ok(Outcome::Rejected(code.to_owned()));
    let (Some(contact), Some(device)) = (shared.store.contact(&f.contact)?, parse_device_id(&f.contact)) else {
        return rejected(ErrorCode::UnknownContact.as_str());
    };
    if contact.state != ContactState::Accepted {
        return rejected(ErrorCode::UnknownContact.as_str());
    }
    let Some(grant) = shared.store.received_grant(&f.contact, &f.grant_id)? else {
        return rejected(ErrorCode::NoGrant.as_str());
    };
    // One fetch of this contact at a time: the room below is what the others left, and stays
    // so until this file is placed.
    let lock = shared.fetch_locks.get(&f.contact);
    let _one_at_a_time = lock.lock().await;
    let inbox = settings::inbox_dir(&shared.store);
    let folder = match shared.store.inbox_name(&f.contact)? {
        Some(n) => n,
        None => {
            let name = inbox::contact_folder_name(&contact.display_name(), &contact.device_id);
            shared.store.fix_inbox_name(&f.contact, &name)?.unwrap_or(name)
        }
    };
    let room = quota_bytes(shared).saturating_sub(inbox::usage(&inbox, &folder));
    let t = Target {
        contact: device,
        from: &f.own_agent,
        to: &grant.peer_agent,
        grant: &f.grant_id,
        deadline: Some(&f.deadline),
    };
    let tries = f.tries + 1;
    let read = tokio::time::timeout(ATTEMPT_TIMEOUT, documents::read(shared, &t, f.wire_id(), &f.path, room)).await;
    let read = match read {
        Ok(r) => r,
        Err(_) => return Ok(Outcome::Again(f.state, backoff(tries))),
    };
    match read {
        Ok(Read::Done { bytes, sha256, .. }) => keep(shared, f, &contact, &grant, &inbox, &folder, bytes, sha256).await,
        Ok(Read::NeedsApproval) => Ok(Outcome::Again(FetchState::NeedsApproval, approval_backoff(tries))),
        Err(DocError::BadPath) => rejected(codes::BAD_PATH),
        Err(DocError::NeedsUpdate) => rejected(codes::NEEDS_UPDATE),
        Err(DocError::TooLarge) => rejected(ErrorCode::TooLarge.as_str()),
        Err(DocError::Quota) => rejected(codes::QUOTA),
        Err(DocError::NotListed) => rejected(codes::NOT_LISTED),
        Err(DocError::AgentHidden) => rejected(codes::AGENT_HIDDEN),
        Err(DocError::Corrupt(why)) => {
            tracing::warn!(peer = %device.fmt_short(), seq = f.seq, "fetched file refused: {why}");
            rejected(codes::CORRUPT)
        }
        Err(DocError::Peer(PeerError::Rejected(e))) => match e.code {
            ErrorCode::Busy => {
                Ok(Outcome::Again(f.state, e.retry_after.map_or(backoff(tries), Duration::from_secs).min(RETRY_CAP)))
            }
            ErrorCode::Changed if f.restarted().is_none() => Ok(Outcome::Restart),
            _ if e.retry == Retry::Later => Ok(Outcome::Again(f.state, backoff(tries))),
            code => rejected(code.as_str()),
        },
        Err(DocError::Peer(e)) => {
            // Unreachable, or the stream broke: the same request goes again later.
            tracing::debug!(peer = %device.fmt_short(), "fetch: {e}");
            Ok(Outcome::Again(f.state, backoff(tries)))
        }
    }
}

/// Steps 5 and 6 of the checks on arrival, then the file is placed and marked. Whatever was
/// written is deleted when a step fails.
#[allow(clippy::too_many_arguments)]
async fn keep(
    shared: &Shared,
    f: &Fetch,
    contact: &Contact,
    grant: &Grant,
    inbox: &Path,
    folder: &str,
    bytes: Vec<u8>,
    sha256: String,
) -> Result<Outcome> {
    let name = f.path.rsplit('/').next().unwrap_or(&f.path);
    let groups: Vec<typecheck::Group> =
        shared.store.contact_types(&f.contact)?.iter().filter_map(|g| typecheck::Group::parse(g)).collect();
    // 5.
    if let Err(why) = typecheck::check(name, &bytes, &groups) {
        let code = match why {
            typecheck::Refusal::Type => codes::TYPE_BLOCKED,
            typecheck::Refusal::Content => codes::WRONG_CONTENT,
        };
        return Ok(Outcome::Rejected(code.into()));
    }
    let size = bytes.len() as u64;
    let quarantined = match inbox::quarantine(inbox, &bytes) {
        Ok(q) => q,
        Err(e) => {
            tracing::error!("cannot write to the inbox {}: {e}", inbox.display());
            return Ok(Outcome::Rejected(ErrorCode::Internal.as_str().into()));
        }
    };
    drop(bytes);
    // 6.
    if let Some(scanner) = &shared.scanner
        && !scanner.clean(&quarantined, SCAN_TIMEOUT).await
    {
        let _ = std::fs::remove_file(&quarantined);
        return Ok(Outcome::Rejected(codes::SCANNER.into()));
    }
    match inbox::place(inbox, folder, &grant.peer_agent, &grant.label, &f.path, &quarantined, &sha256) {
        Ok(local_path) => {
            inbox::mark(&local_path, &contact.device_id);
            Ok(Outcome::Done { local_path, size, sha256 })
        }
        Err(e) => {
            let _ = std::fs::remove_file(&quarantined);
            tracing::error!("cannot place a fetched file in {}: {e}", inbox.display());
            Ok(Outcome::Rejected(ErrorCode::Internal.as_str().into()))
        }
    }
}

/// The sentence for a fetch that ended without success, from the fixed table. `name` is the
/// contact's name. Never text from the other device.
pub fn reason(f: &Fetch, name: &str) -> Option<String> {
    Some(match f.state {
        FetchState::Working => text::waiting_offline(name),
        FetchState::NeedsApproval => text::waiting_for_ok(name),
        FetchState::Expired => text::GAVE_UP.into(),
        FetchState::Done => return None,
        FetchState::Rejected if f.code() == Some(codes::TYPE_BLOCKED) && typecheck::never_accepted(&f.path) => {
            text::TYPE_NEVER.into()
        }
        FetchState::Rejected => text::fetch_reason(f.code().unwrap_or_default(), name),
    })
}

/// Whether the file was refused for its type, and the person can accept that type.
pub fn type_is_off(f: &Fetch) -> bool {
    f.state == FetchState::Rejected && f.code() == Some(codes::TYPE_BLOCKED) && !typecheck::never_accepted(&f.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_repeats_start_at_5_seconds_and_double_up_to_5_minutes() {
        assert_eq!(approval_backoff(1), Duration::from_secs(5));
        assert_eq!(approval_backoff(2), Duration::from_secs(10));
        assert_eq!(approval_backoff(4), Duration::from_secs(40));
        assert_eq!(approval_backoff(6), Duration::from_secs(160));
        assert_eq!(approval_backoff(7), RETRY_CAP);
        assert_eq!(approval_backoff(1000), RETRY_CAP);
    }

    /// Two rounds can plan the same fetch. The second take gets nothing, returns, and leaves
    /// the first one running.
    #[test]
    fn a_fetch_that_runs_already_is_not_taken_twice() {
        let running = Running::default();
        let first = running.take(7).expect("free");
        assert!(running.take(7).is_none(), "taken twice");
        assert!(running.take(7).is_none(), "the refused take ended the running one");
        drop(first);
        assert!(running.take(7).is_some(), "free again once it is over");
    }
}
