//! Tasks (SPEC-TASKS), T1: the toolbox.
//!
//! **The customer's side.** A message to the agent `tasks` is no message for an inbox: Klopf
//! reads it itself. A proposal is checked, its programs are fetched from the folder the
//! proposer shares with `tasks`, and then it waits for the person as an approval. Every
//! request gets one answer, a reply from `tasks`, through the outbox.
//!
//! **The operator's side.** A proposal is a message from an own agent to `<contact>/tasks`.
//! The answer to a proposal arrives in that agent's inbox; the answer to `task.tools` is kept
//! out of every inbox, for the one who waits for it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use chrono::Utc;
use iroh::EndpointId;

use super::{
    Shared,
    documents::{self, DocError, Read, Target},
};
use crate::{
    proto::msg::{Request, new_id},
    store::{Contact, ContactState, Decided, GrantDirection, GrantState, Lookup, ProposalRow, Stored},
    tasks::{
        DIAGNOSE_AGENT, TASKS_AGENT,
        proposal::{self, Answer, Incoming, Refusal, code, state},
        toolbox::{self, MAX_PROGRAM, Tool},
    },
};

/// A proposal not answered within this time expires.
pub const PROPOSAL_DAYS: i64 = 7;
/// How long the outbox tries to deliver the answer to a proposal.
const ANSWER_DEADLINE: chrono::Duration = chrono::Duration::days(PROPOSAL_DAYS);
/// How long the outbox tries to deliver the toolbox.
const TOOLS_DEADLINE: chrono::Duration = chrono::Duration::minutes(10);
/// How often the worker looks at proposals without being woken.
const ROUND: Duration = Duration::from_secs(60);
/// How long one fetch of a program may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(120);

fn after(d: chrono::Duration) -> String {
    (Utc::now() + d).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Whether messages to `agent` are Klopf's to read, not an inbox's.
pub fn is_klopf_agent(shared: &Shared, agent: &str) -> Result<bool> {
    Ok((agent == TASKS_AGENT || agent == DIAGNOSE_AGENT) && shared.store.is_klopf_agent(agent)?)
}

// ---------- the customer's side: a request arrives ----------

/// Handles a message to `tasks`. The caller checked the frame, the deadline and the rate.
/// The sender always gets `done`: what Klopf makes of it comes back as a reply.
pub fn receive(shared: &Shared, remote: EndpointId, req: &Request, text: &str) -> Result<()> {
    let device = remote.to_string();
    if !shared.store.mark_seen(&device, &req.id)? {
        return Ok(());
    }
    let Some(contact) = shared.store.contact(&device)? else { return Ok(()) };
    let answer = |a: &Answer, d: chrono::Duration| queue_answer(shared, &device, &req.from, &req.id, a, d);
    if let Err(r) = allowed(shared, &contact)? {
        tracing::info!(peer = %remote.fmt_short(), code = r.code, "proposal refused");
        return answer(&Answer::refused(&r), ANSWER_DEADLINE);
    }
    match proposal::parse(text) {
        Err(r) => {
            tracing::info!(peer = %remote.fmt_short(), code = r.code, "proposal refused");
            answer(&Answer::refused(&r), ANSWER_DEADLINE)
        }
        Ok(Incoming::Tools) => {
            let tools = shared.store.toolbox(&device)?.into_iter().map(|t| t.tool).collect();
            answer(&Answer { tools: Some(tools), ..Answer::state(state::DONE) }, TOOLS_DEADLINE)
        }
        Ok(Incoming::Propose(p)) => {
            let toolbox = shared.store.toolbox(&device)?;
            if let Some(r) = p.remove.iter().find(|r| !toolbox.iter().any(|t| &t.tool.name == *r)) {
                let r = Refusal::new(code::BAD_PROPOSAL, format!("The toolbox has no tool {r} to remove."));
                return answer(&Answer::refused(&r), ANSWER_DEADLINE);
            }
            let expires = after(chrono::Duration::days(PROPOSAL_DAYS));
            if let Some(seq) = shared.store.insert_proposal(&device, &req.id, &req.from, &p, &expires)? {
                tracing::info!(peer = %remote.fmt_short(), seq, "proposal received");
                shared.tasks_wakeup.notify_one();
            }
            Ok(())
        }
    }
}

/// Only a verified contact with "may propose tasks" on can propose.
fn allowed(shared: &Shared, contact: &Contact) -> Result<Result<(), Refusal>> {
    if !shared.store.may_propose(&contact.device_id)? {
        // Said to the proposer: the name is ours, as our card gives it.
        let me = shared.store.setting(crate::store::keys::NAME)?.unwrap_or_else(|| "This contact".into());
        return Ok(Err(Refusal::new(code::NOT_ALLOWED, format!("{me} has not allowed you to propose tasks."))));
    }
    if !contact.verified {
        return Ok(Err(Refusal::new(code::NOT_VERIFIED, "Check a PIN with this contact first.")));
    }
    if contact.locked {
        let me = shared.store.setting(crate::store::keys::NAME)?.unwrap_or_else(|| "This contact".into());
        return Ok(Err(Refusal::new(code::LOCKED, format!("{me} has locked everything from you."))));
    }
    Ok(Ok(()))
}

fn queue_answer(
    shared: &Shared,
    device: &str,
    to: &str,
    reply_to: &str,
    a: &Answer,
    deadline: chrono::Duration,
) -> Result<()> {
    shared.store.queue_message(&new_id(), device, TASKS_AGENT, to, &a.text(), Some(reply_to), &after(deadline))?;
    shared.bump();
    shared.wake_outbox();
    Ok(())
}

fn answer_proposal(shared: &Shared, p: &ProposalRow, a: &Answer) -> Result<()> {
    queue_answer(shared, &p.contact, &p.from_agent, &p.request_id, a, ANSWER_DEADLINE)
}

// ---------- the customer's side: fetching, waiting, deciding ----------

/// Fetches the programs of new proposals, puts them before the person, and expires those
/// not answered in time.
pub fn spawn_worker(shared: Arc<Shared>) {
    tokio::spawn(async move {
        loop {
            if let Err(e) = round(&shared).await {
                tracing::warn!("proposals: {e:#}");
            }
            tokio::select! {
                _ = tokio::time::sleep(ROUND) => {}
                _ = shared.tasks_wakeup.notified() => {}
                _ = shared.endpoint.closed() => break,
            }
        }
    });
}

async fn round(shared: &Arc<Shared>) -> Result<()> {
    for p in shared.store.expire_proposals()? {
        tracing::info!(seq = p.seq, "proposal expired");
        let r = Refusal::new(code::EXPIRED, "Not answered within 7 days.");
        answer_proposal(shared, &p, &Answer { state: state::EXPIRED.into(), ..Answer::refused(&r) })?;
    }
    let fetching: Vec<ProposalRow> = shared
        .store
        .proposals(None)?
        .into_iter()
        .filter(|p| p.state == crate::store::ProposalState::Fetching)
        .collect();
    for p in fetching.into_iter().rev() {
        match prepare(shared, &p).await? {
            Prepared::Ready => {
                if let Some(approval) = shared.store.open_proposal(p.seq)? {
                    tracing::info!(seq = p.seq, approval, "proposal waits");
                    shared.bump();
                    let from = name_of(shared, &p.contact)?;
                    super::notices::notify(shared, super::notices::Cause::ProposalWaits { from });
                }
            }
            Prepared::Refused(r) => {
                if shared.store.refuse_proposal(p.seq, r.code, &r.reason)? {
                    tracing::info!(seq = p.seq, code = r.code, "proposal refused");
                    answer_proposal(shared, &p, &Answer::refused(&r))?;
                }
            }
            Prepared::Later => {}
        }
    }
    Ok(())
}

fn name_of(shared: &Shared, device: &str) -> Result<String> {
    Ok(shared
        .store
        .contact(device)?
        .map(|c| c.display_name())
        .unwrap_or_else(|| crate::http::html::short(device).to_owned()))
}

enum Prepared {
    Ready,
    Refused(Refusal),
    /// The proposer's computer cannot be reached: the next round tries again.
    Later,
}

/// Checks a proposal against this computer: the contact still may propose, each program a
/// tool runs exists, and each delivered program is here, with its hash.
async fn prepare(shared: &Shared, p: &ProposalRow) -> Result<Prepared> {
    let Some(contact) = shared.store.contact(&p.contact)? else {
        return Ok(Prepared::Refused(Refusal::new(code::NOT_ALLOWED, "This contact is gone.")));
    };
    if let Err(r) = allowed(shared, &contact)? {
        return Ok(Prepared::Refused(r));
    }
    for tool in &p.body.tools {
        if let Some(r) = missing_runner(tool) {
            return Ok(Prepared::Refused(r));
        }
        let (Some(sha), Some((label, path))) = (&tool.sha256, tool.source_parts()) else { continue };
        if program_path(shared, &p.contact, sha)?.is_ok() {
            continue;
        }
        match fetch_program(shared, &contact, &p.from_agent, label, path, sha).await? {
            Ok(()) => {}
            Err(Some(r)) => return Ok(Prepared::Refused(r)),
            Err(None) => return Ok(Prepared::Later),
        }
    }
    Ok(Prepared::Ready)
}

/// The first argument of `run` must be a file on this computer.
fn missing_runner(tool: &Tool) -> Option<Refusal> {
    let first = tool.run.first()?;
    if first.starts_with('{') || Path::new(first).is_file() {
        return None;
    }
    Some(Refusal::new(code::BAD_PROGRAM, format!("{}: {first} does not exist on this computer.", tool.name)))
}

/// The folder delivered programs are kept in.
pub fn tools_dir(shared: &Shared) -> PathBuf {
    shared.data_dir.join("tools")
}

/// The stored copy of a delivered program, after checking that it is the approved bytes.
/// A copy that is gone is written again from the database; a copy that changed is refused.
pub fn program_path(shared: &Shared, contact: &str, sha256: &str) -> Result<Result<PathBuf, String>> {
    let Some(version) = shared.store.tool_version(contact, sha256)? else {
        return Ok(Err("Klopf does not have this program.".into()));
    };
    let path = tools_dir(shared).join(sha256);
    match std::fs::read(&path) {
        Ok(bytes) if crate::tasks::sha256_hex(&bytes) == sha256 => Ok(Ok(path)),
        Ok(_) => {
            Ok(Err(format!("The stored program {} changed on this computer. Klopf does not run it.", path.display())))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            write_program(shared, sha256, version.program.as_bytes())?;
            Ok(Ok(path))
        }
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Writes a checked program, read-only.
fn write_program(shared: &Shared, sha256: &str, bytes: &[u8]) -> Result<()> {
    let dir = tools_dir(shared);
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(sha256);
    let tmp = dir.join(format!(".{sha256}.{}", new_id()));
    super::files::create_private(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o400))?;
    }
    std::fs::rename(&tmp, &path).with_context(|| format!("placing {}", path.display()))?;
    Ok(())
}

/// Fetches one program as `tasks`. `Err(None)`: try again later.
async fn fetch_program(
    shared: &Shared,
    contact: &Contact,
    proposer: &str,
    label: &str,
    path: &str,
    sha256: &str,
) -> Result<Result<(), Option<Refusal>>> {
    let source = format!("{label}/{path}");
    let no_program = |why: String| Ok(Err(Some(Refusal::new(code::NO_PROGRAM, format!("{source}: {why}")))));
    let Some(device) = crate::proto::link::parse_device_id(&contact.device_id) else {
        return no_program("unknown contact".into());
    };
    let grants: Vec<_> = shared
        .store
        .grants(GrantDirection::Received, Some(&contact.device_id))?
        .into_iter()
        .filter(|g| {
            g.state == GrantState::Active
                && g.label == label
                && (g.own_agent == TASKS_AGENT || g.own_agent == crate::store::ALL)
        })
        .collect();
    let Some(grant) = grants.iter().find(|g| g.peer_agent == proposer).or(grants.first()) else {
        return no_program(format!("share the folder {label} with my agent tasks first."));
    };
    let t = Target { contact: device, from: TASKS_AGENT, to: &grant.peer_agent, grant: &grant.id, deadline: None };
    let id = new_id();
    let read = tokio::time::timeout(FETCH_TIMEOUT, documents::read(shared, &t, &id, path, MAX_PROGRAM as u64));
    let bytes = match read.await {
        Err(_) | Ok(Err(DocError::Peer(_))) => return Ok(Err(None)),
        Ok(Ok(Read::Done { bytes, .. })) => bytes,
        Ok(Ok(Read::NeedsApproval)) => {
            return no_program(format!("the folder {label} asks before each read. Share it without asking."));
        }
        Ok(Err(DocError::TooLarge | DocError::Quota)) => {
            return Ok(Err(Some(Refusal::new(
                code::BAD_PROGRAM,
                format!("{source}: the program is larger than 1 MiB."),
            ))));
        }
        Ok(Err(e)) => return no_program(e.to_string()),
    };
    if let Err(why) = toolbox::check_program(&bytes, sha256) {
        return Ok(Err(Some(Refusal::new(code::BAD_PROGRAM, format!("{source}: {why}")))));
    }
    write_program(shared, sha256, &bytes)?;
    let text = String::from_utf8(bytes).expect("checked");
    shared.store.store_tool_version(&contact.device_id, sha256, &text, proposer)?;
    tracing::info!(peer = %device.fmt_short(), sha256, "program fetched");
    Ok(Ok(()))
}

/// Approves or declines a waiting proposal and tells the proposer. Returns false if it does
/// not wait (anymore).
pub fn decide(shared: &Shared, approval: i64, allow: bool) -> Result<bool> {
    let Some(p) = shared.store.proposal_of_approval(approval)? else { return Ok(false) };
    let decided = if allow { Decided::Approved } else { Decided::Declined };
    if !shared.store.decide_proposal(approval, decided)? {
        return Ok(false);
    }
    tracing::info!(seq = p.seq, approval, allow, "proposal decided");
    super::diagnosis::refresh(shared, &p.contact)?;
    let s = if allow { state::APPROVED } else { state::DECLINED };
    answer_proposal(shared, &p, &Answer::state(s))?;
    shared.bump();
    Ok(true)
}

// ---------- the switch ----------

/// Why the switch could not be turned on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SwitchError {
    #[error("Check a PIN with this contact first.")]
    NotVerified,
    #[error("You have an agent named tasks. Rename or delete it first: Klopf needs the name.")]
    NameTaken,
}

/// "Ben may propose tasks": on, the agent `tasks` exists and Ben sees it; off, Ben no
/// longer sees it. Only for a verified contact.
pub fn set_may_propose(shared: &Shared, contact: &Contact, on: bool) -> Result<Result<(), SwitchError>> {
    if on {
        if !contact.verified {
            return Ok(Err(SwitchError::NotVerified));
        }
        if !shared.store.add_klopf_agent(TASKS_AGENT, "Proposals of tools and tasks")? {
            return Ok(Err(SwitchError::NameTaken));
        }
    }
    shared.store.set_may_propose(&contact.device_id, on)?;
    if shared.store.is_klopf_agent(TASKS_AGENT)? {
        shared.store.set_visible(TASKS_AGENT, &contact.device_id, on)?;
    }
    tracing::info!(contact = %crate::http::html::short(&contact.device_id), on, "may propose tasks");
    shared.bump();
    Ok(Ok(()))
}

// ---------- the operator's side ----------

/// Why a request to a contact's `tasks` could not be sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OperatorError {
    #[error("{0}")]
    Send(String),
    #[error("{0}")]
    Proposal(String),
    /// `source` names a file this agent does not share with the contact's `tasks`.
    #[error("{0}")]
    Program(String),
    /// A call that cannot be sent as given.
    #[error("{0}")]
    Call(String),
}

/// What a proposal was sent as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub id: String,
    pub contact: String,
}

/// Checks a proposal here, fills in a missing `sha256` from the shared file (or checks the
/// one given), and sends it from `from` to `<contact>/tasks`.
pub fn propose(shared: &Shared, from: &str, contact: &str, text: &str) -> Result<Result<Sent, OperatorError>> {
    let mut v: serde_json::Value = match serde_json::from_str(text) {
        Ok(v @ serde_json::Value::Object(_)) => v,
        _ => return Ok(Err(OperatorError::Proposal("The proposal must be one JSON object.".into()))),
    };
    v["kind"] = proposal::PROPOSE.into();
    let target = match resolve_contact(shared, contact)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    if let Some(tools) = v.get_mut("tools").and_then(|t| t.as_array_mut()) {
        for tool in tools {
            let Some(source) = tool.get("source").and_then(|s| s.as_str()).map(str::to_owned) else { continue };
            let bytes = match shared_file(shared, from, &target, &source)? {
                Ok(b) => b,
                Err(why) => return Ok(Err(OperatorError::Program(why))),
            };
            let sha = crate::tasks::sha256_hex(&bytes);
            match tool.get("sha256").and_then(|s| s.as_str()) {
                Some(given) if given != sha => {
                    return Ok(Err(OperatorError::Program(format!(
                        "{source} does not match the sha256 given: the file has {sha}."
                    ))));
                }
                Some(_) => {}
                None => tool["sha256"] = sha.clone().into(),
            }
            if let Err(why) = toolbox::check_program(&bytes, &sha) {
                return Ok(Err(OperatorError::Program(format!("{source}: {why}"))));
            }
        }
    }
    match proposal::parse(&v.to_string()) {
        Ok(Incoming::Propose(p)) => send(shared, from, &target, &proposal::propose_text(&p)),
        Ok(Incoming::Tools) => unreachable!("the kind is set above"),
        Err(r) => Ok(Err(OperatorError::Proposal(r.reason))),
    }
}

/// The bytes of `<label>/<path>` as `from` shares them with the contact's `tasks`.
fn shared_file(shared: &Shared, from: &str, contact: &Contact, source: &str) -> Result<Result<Vec<u8>, String>> {
    let Some((label, file)) = source.split_once('/') else {
        return Ok(Err(format!("{source}: give the source as <folder>/<path>.")));
    };
    let grant = shared.store.active_given_grants(&contact.device_id)?.into_iter().find(|g| {
        g.own_agent == from && g.label == label && (g.peer_agent == TASKS_AGENT || g.peer_agent == crate::store::ALL)
    });
    let Some(grant) = grant else {
        return Ok(Err(format!("{source}: {from} does not share the folder {label} with {}/tasks.", handle(contact))));
    };
    let rules = super::serve::Rules::new(grant.exceptions.as_deref().unwrap_or_default());
    let found =
        grant.path.as_deref().and_then(|f| super::serve::resolve(Path::new(f), file, &rules, super::serve::Want::File));
    let Some(super::serve::Found::File(file, meta)) = found else {
        return Ok(Err(format!("{source}: no such file in the shared folder.")));
    };
    if meta.len() > MAX_PROGRAM as u64 {
        return Ok(Err(format!("{source}: the program is larger than 1 MiB.")));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file.into_std(), &mut bytes)?;
    Ok(Ok(bytes))
}

pub(crate) fn handle(contact: &Contact) -> String {
    super::messages::contact_handle(std::slice::from_ref(contact), &contact.device_id)
}

pub(crate) fn resolve_contact(shared: &Shared, contact: &str) -> Result<Result<Contact, OperatorError>> {
    Ok(match shared.store.find_contact(contact.trim())? {
        Lookup::Found(c) if c.state == ContactState::Accepted => Ok(*c),
        Lookup::Found(_) => Err(OperatorError::Send("You are not linked with this contact.".into())),
        Lookup::NotFound => Err(OperatorError::Send(format!("No contact {contact}."))),
        Lookup::Ambiguous => Err(OperatorError::Send(format!("Several contacts are called {contact}."))),
    })
}

fn send(shared: &Shared, from: &str, contact: &Contact, text: &str) -> Result<Result<Sent, OperatorError>> {
    let to = format!("{}/{TASKS_AGENT}", contact.device_id);
    match super::messages::send(shared, from, &to, text, None, None)? {
        Ok(m) => Ok(Ok(Sent { id: m.id, contact: contact.device_id.clone() })),
        Err(e) => Ok(Err(OperatorError::Send(e.to_string()))),
    }
}

/// Asks a contact's Klopf for the toolbox it keeps for us.
pub fn ask_tools(shared: &Shared, from: &str, contact: &str) -> Result<Result<Sent, OperatorError>> {
    let target = match resolve_contact(shared, contact)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    send(shared, from, &target, &serde_json::json!({ "kind": proposal::TOOLS }).to_string())
}

/// Waits up to `limit` for the answer to a request sent with [`send`].
pub async fn wait_answer(shared: &Shared, sent: &Sent, limit: Duration) -> Result<Option<Answer>> {
    Ok(wait_reply(shared, &sent.contact, &sent.id, limit).await?.and_then(|text| Answer::of(&text)))
}

/// Waits up to `limit` for the first reply of a contact to our message `id`, and returns its
/// text.
pub async fn wait_reply(shared: &Shared, contact: &str, id: &str, limit: Duration) -> Result<Option<String>> {
    let mut changes = shared.inbox_seq.subscribe();
    let end = tokio::time::Instant::now() + limit;
    loop {
        if let Some(m) = shared.store.answer_to(contact, id)? {
            return Ok(Some(m.text));
        }
        if tokio::time::timeout_at(end, changes.changed()).await.is_err() {
            return Ok(None);
        }
    }
}

/// On the operator's side: whether an incoming message answers our `task.tools`, and so
/// stays out of the inbox.
pub fn is_quiet_answer(shared: &Shared, device: &str, from: &str, reply_to: Option<&str>) -> Result<bool> {
    if from != TASKS_AGENT {
        return Ok(false);
    }
    let Some(sent) = reply_to.map(|r| shared.store.outgoing(r)).transpose()?.flatten() else { return Ok(false) };
    Ok(sent.contact == device
        && sent.to_agent == TASKS_AGENT
        && serde_json::from_str::<serde_json::Value>(&sent.text)
            .is_ok_and(|v| v.get("kind").and_then(|k| k.as_str()) == Some(proposal::TOOLS)))
}

/// Stores such an answer and wakes whoever waits.
pub fn store_quiet(
    shared: &Shared,
    device: &str,
    req: &Request,
    text: &str,
    reply_to: &str,
    deadline: &str,
) -> Result<()> {
    if let Stored::New(seq) =
        shared.store.store_quiet_answer(device, &req.id, &req.from, &req.to, text, reply_to, deadline)?
    {
        shared.inbox_seq.send_modify(|_| {});
        tracing::info!(seq, "toolbox answer received");
    }
    Ok(())
}

// ---------- what the person sees ----------

/// A delivered program as the approval shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramView {
    pub source: String,
    pub sha256: String,
    /// `new`, `changed` (against the approved version) or `same`.
    pub state: String,
    /// New: its lines. Changed: the lines changed. Same: 0.
    pub lines: usize,
    /// "new program, 84 lines" or "changed program, 6 lines changed".
    pub summary: String,
    /// Hint words found in it.
    pub uses: Vec<String>,
}

/// One line of a proposal.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedTool {
    pub name: String,
    /// `read`, `change` or `delete`.
    pub kind: String,
    /// The label with ‹name› for each parameter, after its sign; for a tool to remove, the
    /// sentence that says so.
    pub sentence: String,
    pub run: Vec<String>,
    /// `new`, `changed`, `same` or `remove`.
    pub change: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<ProgramView>,
}

/// A proposal that waits for the person.
#[derive(Debug, Clone)]
pub struct WaitingProposal {
    pub approval: crate::store::Approval,
    pub proposal: ProposalRow,
    /// The contact's name as shown here.
    pub name: String,
    /// The contact as an agent writes it.
    pub handle: String,
    pub tools: Vec<ProposedTool>,
}

impl WaitingProposal {
    pub fn heading(&self) -> String {
        crate::http::text::proposal_heading(&self.name)
    }

    /// "Klopf does not check what Ben's programs do. …", if it brings a program.
    pub fn responsibility(&self) -> Option<String> {
        self.tools
            .iter()
            .any(|t| t.program.as_ref().is_some_and(|p| p.state != "same"))
            .then(|| crate::http::text::programs_responsibility(&self.name))
    }
}

/// The proposals that wait, oldest first.
pub fn waiting(shared: &Shared) -> Result<Vec<WaitingProposal>> {
    let contacts = shared.store.contacts()?;
    let mut out = Vec::new();
    for a in shared.store.waiting_approvals()?.into_iter().filter(|a| a.kind == "proposal") {
        let Some(p) = shared.store.proposal_of_approval(a.seq)? else { continue };
        let tools = describe(shared, &p)?;
        out.push(WaitingProposal {
            name: name_of(shared, &p.contact)?,
            handle: super::messages::contact_handle(&contacts, &p.contact),
            approval: a,
            proposal: p,
            tools,
        });
    }
    Ok(out)
}

/// Each tool of a proposal against the toolbox it would change.
pub fn describe(shared: &Shared, p: &ProposalRow) -> Result<Vec<ProposedTool>> {
    use crate::http::text;
    let toolbox = shared.store.toolbox(&p.contact)?;
    let mut out = Vec::new();
    for tool in &p.body.tools {
        let before = toolbox.iter().find(|t| t.tool.name == tool.name).map(|t| &t.tool);
        let change = match before {
            None => "new",
            Some(b) if b == tool => "same",
            Some(_) => "changed",
        };
        let program = match (&tool.sha256, &tool.source) {
            (Some(sha), Some(source)) => {
                let text_of = |sha: &str| -> Result<Option<String>> {
                    Ok(shared.store.tool_version(&p.contact, sha)?.map(|v| v.program))
                };
                let new_text = text_of(sha)?.unwrap_or_default();
                let old = before.and_then(|b| b.sha256.clone());
                let (state, lines) = match old {
                    Some(old) if &old == sha => ("same", 0),
                    Some(old) => match text_of(&old)? {
                        Some(old_text) => {
                            ("changed", toolbox::changed_lines(&toolbox::diff_lines(&old_text, &new_text)))
                        }
                        None => ("new", new_text.lines().count()),
                    },
                    None => ("new", new_text.lines().count()),
                };
                Some(ProgramView {
                    source: source.clone(),
                    sha256: sha.clone(),
                    state: state.into(),
                    lines,
                    summary: text::program_summary(state, lines),
                    uses: toolbox::hint_words(&new_text).into_iter().map(str::to_owned).collect(),
                })
            }
            _ => None,
        };
        out.push(ProposedTool {
            name: tool.name.clone(),
            kind: tool.kind.as_str().into(),
            sentence: format!("{} {}", tool.kind.sign(), tool.sentence(&Default::default())),
            run: tool.run.clone(),
            change: change.into(),
            program,
        });
    }
    for name in &p.body.remove {
        let before = toolbox.iter().find(|t| &t.tool.name == name).map(|t| &t.tool);
        let label = before.map(|t| t.sentence(&Default::default())).unwrap_or_else(|| name.clone());
        out.push(ProposedTool {
            name: name.clone(),
            kind: before.map(|t| t.kind.as_str()).unwrap_or("read").into(),
            sentence: text::remove_tool(&label),
            run: before.map(|t| t.run.clone()).unwrap_or_default(),
            change: "remove".into(),
            program: None,
        });
    }
    Ok(out)
}

/// The text of a program a contact delivered, and the difference to the version approved
/// before it for the same tool, if there is one.
pub fn program_and_diff(
    shared: &Shared,
    contact: &str,
    tool: &str,
    sha256: &str,
) -> Result<Option<(String, Option<Vec<toolbox::DiffLine>>)>> {
    let Some(v) = shared.store.tool_version(contact, sha256)? else { return Ok(None) };
    let before = shared.store.approved_tool(contact, tool)?.and_then(|t| t.tool.sha256).filter(|s| s != sha256);
    let diff = match before.map(|s| shared.store.tool_version(contact, &s)).transpose()?.flatten() {
        Some(old) => Some(toolbox::diff_lines(&old.program, &v.program)),
        None => None,
    };
    Ok(Some((v.program, diff)))
}
