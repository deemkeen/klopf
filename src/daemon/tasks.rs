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
    messages::By,
};
use crate::{
    proto::msg::{Request, new_id},
    store::{Contact, ContactState, Decided, GrantDirection, GrantState, Lookup, ProposalRow, Stored},
    tasks::{
        TASKS_AGENT,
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
/// How long a new proposal waits for the share that brings its program. The share travels
/// on its own and may arrive after the proposal.
const SHARE_GRACE: chrono::Duration = chrono::Duration::seconds(90);

fn after(d: chrono::Duration) -> String {
    (Utc::now() + d).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Whether messages to `agent` are Klopf's to read, not an inbox's.
pub fn is_klopf_agent(shared: &Shared, agent: &str) -> Result<bool> {
    shared.store.is_klopf_agent(agent)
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
        // The person sees that something was wanted; only asking for the toolbox is nothing.
        if r.code == code::NOT_ALLOWED && matches!(proposal::parse(text), Ok(Incoming::Propose(_) | Incoming::Amend(_)))
        {
            shared.store.note_refused_proposal(&device)?;
            shared.bump();
        }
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
        Ok(Incoming::Propose(mut p)) => {
            let toolbox = shared.store.toolbox(&device)?;
            if let Some(r) = p.remove.iter().find(|r| !toolbox.iter().any(|t| &t.tool.name == *r)) {
                let r = Refusal::new(code::BAD_PROPOSAL, format!("The toolbox has no tool {r} to remove."));
                return answer(&Answer::refused(&r), ANSWER_DEADLINE);
            }
            if let Err(r) = super::task_agents::check(shared, &contact, &mut p, false)? {
                tracing::info!(peer = %remote.fmt_short(), code = r.code, "proposal refused");
                return answer(&Answer::refused(&r), ANSWER_DEADLINE);
            }
            // Giving back only takes rights away from the one who asks: it needs no one's OK.
            if p.tools.is_empty() && p.task.is_none() {
                give_back(shared, &contact, &p.remove)?;
                return answer(&Answer::state(state::APPROVED), ANSWER_DEADLINE);
            }
            let expires = after(chrono::Duration::days(PROPOSAL_DAYS));
            if let Some(seq) = shared.store.insert_proposal(&device, &req.id, &req.from, &p, &expires)? {
                tracing::info!(peer = %remote.fmt_short(), seq, "proposal received");
                shared.tasks_wakeup.notify_one();
            }
            Ok(())
        }
        Ok(Incoming::Amend(mut p)) => {
            if let Err(r) = super::task_agents::check(shared, &contact, &mut p, true)? {
                tracing::info!(peer = %remote.fmt_short(), code = r.code, "amendment refused");
                return answer(&Answer::refused(&r), ANSWER_DEADLINE);
            }
            let expires = after(chrono::Duration::days(PROPOSAL_DAYS));
            if let Some(seq) = shared.store.insert_amendment(&device, &req.id, &req.from, &p, &expires)? {
                tracing::info!(peer = %remote.fmt_short(), seq, "amendment received");
                shared.tasks_wakeup.notify_one();
            }
            Ok(())
        }
        Ok(Incoming::End(name)) => {
            let Some(task) = shared.store.task_by_name_or_agent(&device, &name)? else {
                let r = Refusal::new(code::BAD_PROPOSAL, format!("There is no task {name}."));
                return answer(&Answer::refused(&r), ANSWER_DEADLINE);
            };
            super::task_agents::end(shared, &task.agent, "proposer")?;
            answer(&Answer::state(state::DONE), ANSWER_DEADLINE)
        }
    }
}

/// Takes tools the contact gives back out of its toolbox and its diagnosis, with one line in
/// the conversation. The caller checked that they are there and that no running task uses them.
fn give_back(shared: &Shared, contact: &Contact, names: &[String]) -> Result<()> {
    let toolbox = shared.store.toolbox(&contact.device_id)?;
    let mut gone = vec![];
    for name in names {
        if shared.store.remove_tool(&contact.device_id, name)? {
            let tool = toolbox.iter().find(|t| &t.tool.name == name).map(|t| &t.tool);
            gone.push(tool.map(plain_sentence).unwrap_or_else(|| name.clone()));
        }
    }
    super::diagnosis::refresh(shared, &contact.device_id)?;
    shared.store.record_task_event(&contact.device_id, crate::tasks::DIAGNOSE_AGENT, "given_back", &gone.join("; "))?;
    tracing::info!(contact = %crate::http::html::short(&contact.device_id), tools = gone.len(), "tools given back");
    shared.bump();
    Ok(())
}

/// The sentence of a tool as a line of the conversation holds it, without a last full stop.
fn plain_sentence(t: &Tool) -> String {
    t.sentence(&Default::default()).trim_end_matches('.').to_owned()
}

/// The new read tools of a proposal the contact could also run at any time: those no task in
/// the same proposal uses and that are not in the diagnosis yet. Never one that changes or
/// deletes. Empty when one of the person's agents has the name Klopf needs for it.
pub fn looks_of(shared: &Shared, p: &ProposalRow) -> Result<Vec<String>> {
    if p.is_amendment() || !super::diagnosis::possible(shared)? {
        return Ok(vec![]);
    }
    let now = shared.store.diagnosis(&p.contact)?;
    let in_task = |name: &str| p.body.task.as_ref().is_some_and(|t| t.ops.iter().any(|o| o.tool == name));
    Ok(p.body
        .tools
        .iter()
        .filter(|t| t.kind == toolbox::Kind::Read && !now.contains(&t.name) && !in_task(&t.name))
        .map(|t| t.name.clone())
        .collect())
}

/// Tells the proposer that its proposal or amendment was refused.
pub(crate) fn answer_refused(shared: &Shared, p: &ProposalRow, r: &Refusal) -> Result<()> {
    answer_proposal(shared, p, &Answer::refused(r))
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
    let mut text = a.text();
    if text.len() > super::messages::MAX_TEXT {
        // Only a large toolbox gets here: one message carries at most MAX_TEXT bytes.
        let r = Refusal::new(code::TOO_LARGE, crate::http::text::TOOLBOX_TOO_LARGE);
        text = Answer::refused(&r).text();
    }
    shared.store.queue_message(&new_id(), device, TASKS_AGENT, to, &text, Some(reply_to), &after(deadline))?;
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
    super::task_agents::sweep(shared)?;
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
                    let task = p.body.task.as_ref().map(|t| t.name.clone());
                    let amends = p.is_amendment();
                    super::notices::notify(shared, super::notices::Cause::ProposalWaits { from, task, amends });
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
async fn prepare(shared: &Arc<Shared>, p: &ProposalRow) -> Result<Prepared> {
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
        let young = chrono::DateTime::parse_from_rfc3339(&p.created_at)
            .is_ok_and(|t| chrono::Utc::now().signed_duration_since(t) < SHARE_GRACE);
        match fetch_program(shared, &contact, &p.from_agent, label, path, sha, young).await? {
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

/// Fetches one program as `tasks`. `Err(None)`: try again later. `young`: the proposal is
/// new enough that the share with its program may still be on its way.
async fn fetch_program(
    shared: &Arc<Shared>,
    contact: &Contact,
    proposer: &str,
    label: &str,
    path: &str,
    sha256: &str,
    young: bool,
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
        if young {
            // Ask for the shares now; the round runs again when one arrives.
            super::grants::pull_soon(shared, device);
            return Ok(Err(None));
        }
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

fn op_names(t: &proposal::TaskPart) -> String {
    t.ops.iter().map(|o| o.tool.as_str()).collect::<Vec<_>>().join(" ")
}

/// Approves or declines a waiting proposal and tells the proposer. With `looks` the contact may
/// also run its new read tools at any time ([`looks_of`]). Returns false if it does not wait
/// (anymore).
pub fn decide(shared: &Shared, approval: i64, allow: bool, ask_each_time: bool, looks: bool) -> Result<bool> {
    let Some(p) = shared.store.proposal_of_approval(approval)? else { return Ok(false) };
    let at_any_time = if allow && looks { looks_of(shared, &p)? } else { vec![] };
    let decided = if allow { Decided::Approved } else { Decided::Declined };
    // A new task's agent first: a name taken since the proposal arrived declines nothing
    // but waits for the person to free it.
    let new_task = p.body.task.as_ref().filter(|_| allow && !p.is_amendment());
    if let Some(t) = new_task {
        let agent = t.agent.as_deref().unwrap_or(&t.name);
        if !super::task_agents::make_agent(shared, &p.contact, agent, &t.purpose)? {
            tracing::warn!(agent, "an own agent has the name of the task");
            return Ok(false);
        }
    }
    let toolbox = if p.body.remove.is_empty() { vec![] } else { shared.store.toolbox(&p.contact)? };
    if !shared.store.decide_proposal_asking(approval, decided, ask_each_time)? {
        return Ok(false);
    }
    tracing::info!(seq = p.seq, approval, allow, "proposal decided");
    if let Some(t) = &p.body.task {
        let agent = t.agent.clone().unwrap_or_else(|| t.name.clone());
        let store = &shared.store;
        match (allow, p.is_amendment()) {
            (true, false) => {
                store.record_task_event_at(&p.contact, &agent, "proposed", &p.from_agent, &p.created_at)?;
                store.record_task_event(&p.contact, &agent, "approved", if ask_each_time { "ask" } else { "now" })?;
            }
            (true, true) => store.record_task_event(&p.contact, &agent, "amended", &op_names(t))?,
            (false, true) => store.record_task_event(&p.contact, &agent, "amendment_declined", "")?,
            (false, false) => {}
        }
    }
    // A new version of a tool a running task uses goes into that task's timeline.
    if allow && !p.body.tools.is_empty() {
        let own = p.body.task.as_ref().map(|t| t.name.as_str());
        for task in shared.store.tasks(Some(&p.contact))? {
            if task.state == crate::store::TaskState::Ended || Some(task.name.as_str()) == own {
                continue;
            }
            let used: Vec<&str> = p
                .body
                .tools
                .iter()
                .map(|t| t.name.as_str())
                .filter(|n| task.ops.iter().any(|o| o.tool == *n))
                .collect();
            if !used.is_empty() {
                shared.store.record_task_event(&p.contact, &task.agent, "tools_approved", &used.join(" "))?;
            }
        }
    }
    let at_any_time = super::diagnosis::add(shared, &p.contact, &at_any_time)?;
    // The tools no task of the same proposal takes get a line of their own, by their sentences.
    if allow {
        let in_task = |name: &str| p.body.task.as_ref().is_some_and(|t| t.ops.iter().any(|o| o.tool == name));
        let (looks, others): (Vec<&Tool>, Vec<&Tool>) =
            p.body.tools.iter().filter(|t| !in_task(&t.name)).partition(|t| at_any_time.contains(&t.name));
        for (kind, tools) in [("looks_approved", looks), ("things_approved", others)] {
            if !tools.is_empty() {
                let names: Vec<String> = tools.into_iter().map(plain_sentence).collect();
                let agent = crate::tasks::DIAGNOSE_AGENT;
                shared.store.record_task_event(&p.contact, agent, kind, &names.join("; "))?;
            }
        }
        if !p.body.remove.is_empty() {
            let gone: Vec<String> = p
                .body
                .remove
                .iter()
                .map(|n| {
                    toolbox.iter().find(|t| &t.tool.name == n).map(|t| plain_sentence(&t.tool)).unwrap_or(n.clone())
                })
                .collect();
            let agent = crate::tasks::DIAGNOSE_AGENT;
            shared.store.record_task_event(&p.contact, agent, "given_back", &gone.join("; "))?;
        }
    }
    super::diagnosis::refresh(shared, &p.contact)?;
    let s = if allow { state::APPROVED } else { state::DECLINED };
    let mut a = Answer::state(s);
    if allow && let Some(t) = &p.body.task {
        let task = shared.store.task_by_name(&p.contact, &t.name)?;
        a.agent = task.as_ref().map(|t| t.agent.clone());
        a.ends_at = task.map(|t| t.ends_at);
    }
    answer_proposal(shared, &p, &a)?;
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
    shared.store.forget_refused_proposal(&contact.device_id)?;
    if shared.store.is_klopf_agent(TASKS_AGENT)? {
        shared.store.set_visible(TASKS_AGENT, &contact.device_id, on)?;
    }
    tracing::info!(contact = %crate::http::html::short(&contact.device_id), on, "may propose tasks");
    shared.bump();
    Ok(Ok(()))
}

/// How long Klopf says that a contact wanted to propose something and may not.
const TRIED_DAYS: i64 = 7;

/// When a contact that may not propose tried to, within the last days.
pub fn tried_to_propose(shared: &Shared, contact: &Contact) -> Result<Option<String>> {
    if contact.may_propose || contact.state != ContactState::Accepted {
        return Ok(None);
    }
    let since = after(-chrono::Duration::days(TRIED_DAYS));
    Ok(shared.store.refused_proposal(&contact.device_id)?.filter(|at| *at >= since))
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
    /// A proposal or amendment that breaks a rule, with the code the contact's Klopf would
    /// answer: `bad_proposal`, `bad_tool`, `not_json`, …
    #[error("{1}")]
    Refused(&'static str, String),
}

/// What a proposal was sent as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub id: String,
    pub contact: String,
    /// Held for the person's OK before it goes out.
    pub held: bool,
}

/// Checks a proposal here, fills in a missing `sha256` from the shared file (or checks the
/// one given), and sends it from `from` to `<contact>/tasks`.
pub fn propose(shared: &Shared, from: &str, contact: &str, text: &str) -> Result<Result<Sent, OperatorError>> {
    propose_by(shared, By::Agent(from), contact, text)
}

/// As [`propose`], from an own agent or from the person in the portal (SPEC-UI, U7).
pub fn propose_by(shared: &Shared, by: By, contact: &str, text: &str) -> Result<Result<Sent, OperatorError>> {
    let from = by.mailbox();
    let mut v: serde_json::Value = match serde_json::from_str(text) {
        Ok(v @ serde_json::Value::Object(_)) => v,
        _ => return Ok(Err(OperatorError::Refused(code::NOT_JSON, "The proposal must be one JSON object.".into()))),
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
        Ok(Incoming::Propose(p)) => send(shared, by, &target, &proposal::propose_text(&p)),
        Ok(_) => unreachable!("the kind is set above"),
        Err(r) => Ok(Err(OperatorError::Refused(r.code, r.reason))),
    }
}

/// The bytes of `<label>/<path>` as `from` shares them with the contact's `tasks`.
pub(crate) fn shared_file(
    shared: &Shared,
    from: &str,
    contact: &Contact,
    source: &str,
) -> Result<Result<Vec<u8>, String>> {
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
        Lookup::NotFound => Err(OperatorError::Send(crate::http::text::NO_SUCH_CONTACT.into())),
        Lookup::Ambiguous => Err(OperatorError::Send(crate::http::text::AMBIGUOUS_CONTACT.into())),
    })
}

/// `not_sent` if the answer could not reach `from`: an own agent the contact cannot see
/// takes no message from them, answers included.
pub(crate) fn hidden_from(shared: &Shared, from: &str, contact: &Contact) -> Result<Option<OperatorError>> {
    Ok(match shared.store.agent(from)? {
        Some(a) if !a.visible_to_contact(&contact.device_id) => {
            let contacts = shared.store.contacts()?;
            let handle = super::messages::contact_handle(&contacts, &contact.device_id);
            Some(OperatorError::Send(crate::http::text::caller_hidden(from, &contact.display_name(), &handle)))
        }
        _ => None,
    })
}

fn send(shared: &Shared, by: By, contact: &Contact, text: &str) -> Result<Result<Sent, OperatorError>> {
    if let Some(e) = hidden_from(shared, by.mailbox(), contact)? {
        return Ok(Err(e));
    }
    let to = format!("{}/{TASKS_AGENT}", contact.device_id);
    match super::messages::send_by(shared, by, &to, text, None, None, true)? {
        Ok(m) => Ok(Ok(Sent { held: m.state == "held", id: m.id, contact: contact.device_id.clone() })),
        Err(super::messages::SendError::TooLong) => {
            Ok(Err(OperatorError::Refused(code::BAD_PROPOSAL, crate::http::text::PROPOSAL_TOO_LONG.into())))
        }
        Err(e) => Ok(Err(OperatorError::Send(e.to_string()))),
    }
}

/// Sends an amendment of the task `<contact>/<name>`: `{"ops": [...], "days": n}`.
pub fn amend(shared: &Shared, from: &str, to: &str, text: &str) -> Result<Result<Sent, OperatorError>> {
    amend_by(shared, By::Agent(from), to, text)
}

/// As [`amend`], from an own agent or from the person in the portal.
pub fn amend_by(shared: &Shared, by: By, to: &str, text: &str) -> Result<Result<Sent, OperatorError>> {
    let Some((contact, name)) = to.trim().rsplit_once('/') else {
        return Ok(Err(OperatorError::Proposal(format!("{to}: give <contact>/<task name>, such as anna/proj-123."))));
    };
    let mut v: serde_json::Value = match serde_json::from_str(text) {
        Ok(v @ serde_json::Value::Object(_)) => v,
        _ => return Ok(Err(OperatorError::Refused(code::NOT_JSON, "The amendment must be one JSON object.".into()))),
    };
    v["kind"] = proposal::AMEND.into();
    v["name"] = name.into();
    let target = match resolve_contact(shared, contact)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    match proposal::parse(&v.to_string()) {
        Ok(Incoming::Amend(p)) => send(shared, by, &target, &proposal::amend_text(&p)),
        Ok(_) => unreachable!("the kind is set above"),
        Err(r) => Ok(Err(OperatorError::Refused(r.code, r.reason))),
    }
}

/// Ends the task `<contact>/<name>` that `from` proposed.
pub fn end_task(shared: &Shared, from: &str, to: &str) -> Result<Result<Sent, OperatorError>> {
    end_task_by(shared, By::Agent(from), to)
}

/// As [`end_task`], from an own agent or from the person in the portal.
pub fn end_task_by(shared: &Shared, by: By, to: &str) -> Result<Result<Sent, OperatorError>> {
    let Some((contact, name)) = to.trim().rsplit_once('/').filter(|(_, n)| proposal::valid_task_name(n)) else {
        return Ok(Err(OperatorError::Proposal(format!("{to}: give <contact>/<task name>, such as anna/proj-123."))));
    };
    let target = match resolve_contact(shared, contact)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    send(shared, by, &target, &serde_json::json!({ "kind": proposal::END, "name": name }).to_string())
}

/// Asks a contact's Klopf for the toolbox it keeps for us.
pub fn ask_tools(shared: &Shared, from: &str, contact: &str) -> Result<Result<Sent, OperatorError>> {
    ask_tools_by(shared, By::Agent(from), contact)
}

/// As [`ask_tools`], from an own agent or from the person in the portal.
pub fn ask_tools_by(shared: &Shared, by: By, contact: &str) -> Result<Result<Sent, OperatorError>> {
    let from = by.mailbox();
    let target = match resolve_contact(shared, contact)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    if let Some(e) = hidden_from(shared, from, &target)? {
        return Ok(Err(e));
    }
    let to = format!("{}/{TASKS_AGENT}", target.device_id);
    let text = serde_json::json!({ "kind": proposal::TOOLS }).to_string();
    match super::messages::send_by(shared, by, &to, &text, None, None, false)? {
        Ok(m) => Ok(Ok(Sent { held: false, id: m.id, contact: target.device_id.clone() })),
        Err(e) => Ok(Err(OperatorError::Send(e.to_string()))),
    }
}

/// Waits up to `limit` for the answer to a request sent with [`send`].
/// Stops early, with a refusal, if the request cannot arrive: rejected or expired on the way.
pub async fn wait_answer(shared: &Shared, sent: &Sent, limit: Duration) -> Result<Option<Answer>> {
    let end = tokio::time::Instant::now() + limit;
    loop {
        let step = end.saturating_duration_since(tokio::time::Instant::now()).min(Duration::from_millis(500));
        if let Some(a) = wait_reply(shared, &sent.contact, &sent.id, step).await?.and_then(|t| Answer::of(&t)) {
            return Ok(Some(a));
        }
        if let Some(m) = shared.store.outgoing(&sent.id)?
            && (m.state == "rejected" || m.state == "expired")
        {
            let code = m.error.clone().unwrap_or_else(|| m.state.clone());
            let reason = crate::http::text::request_not_delivered(&m.state, &code);
            return Ok(Some(Answer { error: Some(code), reason: Some(reason), ..Answer::state(state::REFUSED) }));
        }
        if tokio::time::Instant::now() >= end {
            return Ok(None);
        }
    }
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
        // The person's page "On Ben's computer" shows it (SPEC-UI, U7).
        shared.bump();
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
    /// For a changed tool: "Used by the diagnosis and the task proj-123."
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_by: Option<String>,
    /// One line per parameter: its name, type and allowed values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<String>,
}

/// One operation of a proposed task or amendment.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedOp {
    pub tool: String,
    /// The label with the fixed values put in and ‹name› for open ones, after its sign.
    pub sentence: String,
    /// An amendment: `new`, `changed`, `same` or `remove`; a proposal: `new`.
    pub change: String,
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
    pub ops: Vec<ProposedOp>,
    /// The new tools the person can allow at any time with the approval ([`looks_of`]).
    pub looks: Vec<String>,
}

impl WaitingProposal {
    pub fn heading(&self) -> String {
        use crate::http::text;
        match &self.proposal.body.task {
            Some(t) if self.proposal.is_amendment() => text::amendment_heading(&self.name, &t.name, t.days),
            Some(t) => text::task_heading(&self.name, t.days.unwrap_or(0)),
            None => text::proposal_heading(&self.name),
        }
    }

    /// The proposer's words about the task.
    pub fn purpose(&self) -> Option<String> {
        self.proposal.body.task.as_ref().map(|t| t.purpose.clone()).filter(|p| !p.is_empty())
    }

    /// Approving it needs the choice "run right away" or "ask me each time".
    pub fn asks_changes(&self) -> bool {
        self.proposal.body.task.is_some() && !self.proposal.is_amendment()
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
        let ops = describe_ops(shared, &p)?;
        out.push(WaitingProposal {
            ops,
            looks: looks_of(shared, &p)?,
            name: name_of(shared, &p.contact)?,
            handle: super::messages::contact_handle(&contacts, &p.contact),
            approval: a,
            proposal: p,
            tools,
        });
    }
    Ok(out)
}

/// Each operation of a proposed task, or of an amendment against the task as it is.
pub fn describe_ops(shared: &Shared, p: &ProposalRow) -> Result<Vec<ProposedOp>> {
    let Some(task) = &p.body.task else { return Ok(vec![]) };
    let mut tools: Vec<Tool> = shared.store.toolbox(&p.contact)?.into_iter().map(|t| t.tool).collect();
    for t in &p.body.tools {
        tools.retain(|x| x.name != t.name);
        tools.push(t.clone());
    }
    let sentence = |spec: &proposal::OpSpec| -> String {
        match tools.iter().find(|t| t.name == spec.tool) {
            Some(t) => {
                let values = spec
                    .fix
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())))
                    .collect();
                format!("{} {}", t.kind.sign(), t.sentence(&values))
            }
            None => spec.tool.clone(),
        }
    };
    let before = if p.is_amendment() {
        shared.store.task_by_name(&p.contact, &task.name)?.map(|t| t.ops).unwrap_or_default()
    } else {
        vec![]
    };
    let mut out: Vec<ProposedOp> = task
        .ops
        .iter()
        .map(|spec| {
            let change = match before.iter().find(|b| b.tool == spec.tool) {
                _ if !p.is_amendment() => "new",
                None => "new",
                Some(b) if b == spec => "same",
                Some(_) => "changed",
            };
            let line = match change {
                "new" if p.is_amendment() => crate::http::text::new_op(&sentence(spec)),
                "changed" => crate::http::text::changed_op(&sentence(spec)),
                _ => sentence(spec),
            };
            ProposedOp { tool: spec.tool.clone(), sentence: line, change: change.into() }
        })
        .collect();
    for gone in before.iter().filter(|b| !task.ops.iter().any(|o| o.tool == b.tool)) {
        out.push(ProposedOp {
            tool: gone.tool.clone(),
            sentence: crate::http::text::remove_op(&sentence(gone)),
            change: "remove".into(),
        });
    }
    Ok(out)
}

/// Each tool of a proposal against the toolbox it would change.
pub fn describe(shared: &Shared, p: &ProposalRow) -> Result<Vec<ProposedTool>> {
    use crate::http::text;
    let toolbox = shared.store.toolbox(&p.contact)?;
    let diagnosis = shared.store.diagnosis(&p.contact)?;
    let running: Vec<_> = shared
        .store
        .tasks(Some(&p.contact))?
        .into_iter()
        .filter(|t| t.state != crate::store::TaskState::Ended)
        .collect();
    let used_by = |name: &str| {
        let tasks: Vec<&str> =
            running.iter().filter(|t| t.ops.iter().any(|o| o.tool == name)).map(|t| t.name.as_str()).collect();
        text::used_by(diagnosis.iter().any(|d| d == name), &tasks)
    };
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
            params: tool
                .params
                .iter()
                .map(|(n, p)| text::param_line(n, p, tool.stdin.as_deref() == Some(n.as_str())))
                .collect(),
            used_by: if change == "changed" { used_by(&tool.name) } else { None },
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
            used_by: None,
            params: before
                .map(|t| {
                    t.params
                        .iter()
                        .map(|(n, p)| text::param_line(n, p, t.stdin.as_deref() == Some(n.as_str())))
                        .collect()
                })
                .unwrap_or_default(),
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
