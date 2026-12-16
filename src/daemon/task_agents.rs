//! Tasks on the customer's side (SPEC-TASKS, "A task"): checking a proposed task against the
//! toolbox, the agent it becomes, its operations, lock, end, the days running out, and the
//! export.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use super::Shared;
use crate::{
    store::{Contact, TaskRow, TaskState, ToolVersion},
    tasks::{
        call::{CallAnswer, Op, code as call_code},
        proposal::{Refusal, TaskPart, ToolsProposal, code},
        toolbox::Tool,
    },
};

/// The contact's name reduced to `[a-z0-9-]`, for the agent `<contact>-<name>`.
pub fn contact_slug(contact: &Contact) -> String {
    let mut out = String::new();
    for c in contact.display_name().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_owned();
    if out.is_empty() { "contact".into() } else { out }
}

/// The tools a task may use: the toolbox, changed by the proposal's own tools and removals.
fn tools_after(shared: &Shared, contact: &str, body: &ToolsProposal) -> Result<Vec<Tool>> {
    let mut tools: Vec<Tool> = shared
        .store
        .toolbox(contact)?
        .into_iter()
        .map(|t| t.tool)
        .filter(|t| !body.remove.contains(&t.name) && !body.tools.iter().any(|n| n.name == t.name))
        .collect();
    tools.extend(body.tools.iter().cloned());
    Ok(tools)
}

/// Checks the task of a proposal (`amend` false) or an amendment against the toolbox and the
/// person's rules, sets its agent, and puts each fixed value in its canonical form.
pub fn check(shared: &Shared, contact: &Contact, body: &mut ToolsProposal, amend: bool) -> Result<Result<(), Refusal>> {
    let bad = |why: String| Ok(Err(Refusal::new(code::BAD_PROPOSAL, why)));
    let tools = tools_after(shared, &contact.device_id, body)?;
    // Tools a running task uses cannot leave the toolbox.
    for t in shared.store.tasks(Some(&contact.device_id))? {
        if t.state == TaskState::Ended {
            continue;
        }
        if let Some(r) = body.remove.iter().find(|r| t.ops.iter().any(|o| &&o.tool == r)) {
            return bad(format!("The tool {r} is used by the task {}; amend or end it first.", t.name));
        }
    }
    let Some(task) = body.task.as_mut() else { return Ok(Ok(())) };
    if let Err(why) = check_ops(task, &tools) {
        return bad(why);
    }
    if amend {
        let Some(existing) = shared.store.task_by_name_or_agent(&contact.device_id, &task.name)? else {
            return bad(format!("There is no task {} to amend.", task.name));
        };
        task.name.clone_from(&existing.name);
        if existing.state == TaskState::Ended {
            return Ok(Err(Refusal::new(code::ENDED, format!("The task {} has ended.", task.name))));
        }
        if let Some(more) = task.days {
            let start = parse(&existing.created_at);
            let end = parse(&existing.ends_at) + chrono::Duration::days(i64::from(more));
            if (end - start).num_days() > i64::from(contact.max_days) {
                return bad(format!("A task lasts at most {} days here.", contact.max_days));
            }
        }
        task.agent = Some(existing.agent);
        return Ok(Ok(()));
    }
    let days = task.days.unwrap_or(0);
    if days > contact.max_days {
        return bad(format!("A task lasts at most {} days here.", contact.max_days));
    }
    if shared.store.task_by_name(&contact.device_id, &task.name)?.is_some() || name_waits(shared, contact, &task.name)?
    {
        return bad(format!("There is a task {} already; choose another name.", task.name));
    }
    let agent = format!("{}-{}", contact_slug(contact), task.name);
    if !crate::store::valid_agent_name(&agent) {
        return bad(format!("The task's agent {agent} would be longer than 32 characters; choose a shorter name."));
    }
    if shared.store.agent(&agent)?.is_some() {
        return bad(format!("The name {agent} is taken on this computer; choose another name."));
    }
    task.agent = Some(agent);
    Ok(Ok(()))
}

/// Why a tool could not be taken out of a toolbox here.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoveToolError {
    #[error("{}", crate::http::text::NO_SUCH_TOOL)]
    NoSuchTool,
    #[error("{}", crate::http::text::tool_in_use(tool, agent))]
    InUse { tool: String, agent: String },
}

/// Takes one tool out of a contact's toolbox here, and out of its diagnosis. The contact can
/// propose it again, and the person decides again. A tool of a running task stays until that
/// task ends.
pub fn remove_tool(shared: &Shared, contact: &str, name: &str) -> Result<Result<(), RemoveToolError>> {
    for t in shared.store.tasks(Some(contact))? {
        if t.state != TaskState::Ended && t.ops.iter().any(|o| o.tool == name) {
            return Ok(Err(RemoveToolError::InUse { tool: name.to_owned(), agent: t.agent }));
        }
    }
    let label = shared.store.approved_tool(contact, name)?.map(|t| t.tool.sentence(&Default::default()));
    if !shared.store.remove_tool(contact, name)? {
        return Ok(Err(RemoveToolError::NoSuchTool));
    }
    let label = label.unwrap_or_else(|| name.to_owned());
    super::diagnosis::refresh(shared, contact)?;
    shared.store.record_task_event(
        contact,
        crate::tasks::DIAGNOSE_AGENT,
        "tool_removed",
        label.trim_end_matches('.'),
    )?;
    tracing::info!(contact = %crate::http::html::short(contact), tool = name, "tool removed");
    shared.bump();
    Ok(Ok(()))
}

/// Checked again when the person approves: what arrived may no longer fit since. A tool to
/// remove that a task now uses, an amendment's days past the maximum, an operation whose
/// tool left the toolbox.
pub fn no_longer_fits(shared: &Shared, p: &crate::store::ProposalRow) -> Result<Option<String>> {
    let Some(contact) = shared.store.contact(&p.contact)? else { return Ok(None) };
    let own = p.body.task.as_ref().map(|t| t.name.as_str());
    for t in shared.store.tasks(Some(&contact.device_id))? {
        if t.state == TaskState::Ended || (Some(t.name.as_str()) == own && !p.is_amendment()) {
            continue;
        }
        if let Some(r) = p.body.remove.iter().find(|r| t.ops.iter().any(|o| &&o.tool == r)) {
            return Ok(Some(format!("The tool {r} is used by the task {}.", t.name)));
        }
    }
    let Some(task) = p.body.task.as_ref() else { return Ok(None) };
    let tools = tools_after(shared, &contact.device_id, &p.body)?;
    if let Err(why) = check_ops(&mut task.clone(), &tools) {
        return Ok(Some(why));
    }
    // The person may have lowered the maximum since the proposal arrived.
    if !p.is_amendment() && task.days.unwrap_or(0) > contact.max_days {
        return Ok(Some(format!("A task lasts at most {} days here.", contact.max_days)));
    }
    if p.is_amendment()
        && let Some(more) = task.days
        && let Some(existing) = shared.store.task_by_name(&contact.device_id, &task.name)?
    {
        let end = parse(&existing.ends_at) + chrono::Duration::days(i64::from(more));
        if (end - parse(&existing.created_at)).num_days() > i64::from(contact.max_days) {
            return Ok(Some(format!("A task lasts at most {} days here.", contact.max_days)));
        }
    }
    Ok(None)
}

fn name_waits(shared: &Shared, contact: &Contact, name: &str) -> Result<bool> {
    Ok(shared.store.proposals(Some(&contact.device_id))?.iter().any(|p| {
        !p.is_amendment()
            && matches!(p.state, crate::store::ProposalState::Waiting | crate::store::ProposalState::Fetching)
            && p.body.task.as_ref().is_some_and(|t| t.name == name)
    }))
}

fn check_ops(task: &mut TaskPart, tools: &[Tool]) -> Result<(), String> {
    for op in &mut task.ops {
        let Some(tool) = tools.iter().find(|t| t.name == op.tool) else {
            return Err(format!("The tool {} is not in the toolbox.", op.tool));
        };
        for (key, value) in op.fix.iter_mut() {
            let Some(param) = tool.params.get(key) else {
                return Err(format!("The tool {} has no parameter {key} to fix.", op.tool));
            };
            let canonical = param.ty.accept(value).map_err(|e| format!("{}: {key} takes {e}.", op.tool))?;
            *value = canonical.into();
        }
        op.open = Some(tool.params.keys().filter(|k| !op.fix.contains_key(*k)).cloned().collect());
    }
    Ok(())
}

fn parse(at: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(at).map(|t| t.with_timezone(&chrono::Utc)).unwrap_or_default()
}

/// The operations of a task: each op's tool as approved now, with its fixed values. An op
/// whose tool left the toolbox, one of whose fixed values no longer fits the tool's approved
/// version, or whose tool has a parameter the task did not know, stays in the list marked
/// `changed`: a task never widens by itself.
pub fn ops_of(shared: &Shared, task: &TaskRow) -> Result<Vec<Op>> {
    let toolbox = shared.store.toolbox(&task.contact)?;
    let mut out = vec![];
    for spec in &task.ops {
        let Some(row) = toolbox.iter().find(|t| t.tool.name == spec.tool) else {
            let fixed = spec.fix.iter().map(|(k, v)| (k.clone(), plain(v))).collect();
            out.push(Op { tool: gone_tool(&spec.tool), fixed, changed: true });
            continue;
        };
        let mut fixed = BTreeMap::new();
        // A parameter the approved task neither fixed nor left open: a new version added it.
        let mut changed = spec
            .open
            .as_ref()
            .is_some_and(|open| row.tool.params.keys().any(|k| !spec.fix.contains_key(k) && !open.contains(k)));
        for (k, v) in &spec.fix {
            match row.tool.params.get(k).map(|p| p.ty.accept(v)) {
                Some(Ok(canonical)) => {
                    fixed.insert(k.clone(), canonical);
                }
                _ => {
                    changed = true;
                    fixed.insert(k.clone(), plain(v));
                }
            }
        }
        out.push(Op { tool: row.tool.clone(), fixed, changed });
    }
    Ok(out)
}

fn plain(v: &serde_json::Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// A stand-in for a tool that left the toolbox: only its name is known.
fn gone_tool(name: &str) -> crate::tasks::toolbox::Tool {
    crate::tasks::toolbox::Tool {
        name: name.to_owned(),
        kind: crate::tasks::toolbox::Kind::Read,
        label: name.to_owned(),
        run: vec![],
        source: None,
        sha256: None,
        params: Default::default(),
        stdin: None,
        timeout: None,
        max_output: None,
    }
}

/// Why a task takes no call now: `ended` or `locked`. Ends a task whose days ran out.
pub fn refusal(shared: &Shared, task: &TaskRow) -> Result<Option<&'static str>> {
    if task.state != TaskState::Ended && parse(&task.ends_at) <= chrono::Utc::now() {
        end(shared, &task.agent, "days")?;
        return Ok(Some(call_code::ENDED));
    }
    if task.state == TaskState::Ended {
        return Ok(Some(call_code::ENDED));
    }
    let contact = shared.store.contact(&task.contact)?;
    if contact.as_ref().is_none_or(|c| c.state != crate::store::ContactState::Accepted) {
        end(shared, &task.agent, "contact")?;
        return Ok(Some(call_code::ENDED));
    }
    let locked = task.state == TaskState::Locked || contact.is_none_or(|c| c.locked || !c.verified);
    Ok(locked.then_some(call_code::LOCKED))
}

/// Makes the agent of a task just approved: visible only to its contact.
pub fn make_agent(shared: &Shared, contact: &str, agent: &str, purpose: &str) -> Result<bool> {
    let description = crate::store::clean_description(if purpose.is_empty() { "A task" } else { purpose });
    if !shared.store.add_klopf_agent(agent, &description)? {
        return Ok(false);
    }
    shared.store.set_visible(agent, contact, true)?;
    Ok(true)
}

/// Locks or unlocks one task. A running program of it ends; its waiting calls get `locked`.
/// Returns false if nothing changed.
pub fn set_locked(shared: &Shared, agent: &str, on: bool) -> Result<bool> {
    let Some(task) = shared.store.task(agent)? else { return Ok(false) };
    if !shared.store.set_task_locked(agent, on)? {
        return Ok(false);
    }
    shared.store.record_task_event(&task.contact, agent, if on { "locked" } else { "unlocked" }, "")?;
    if on {
        shared.lock_seq.send_modify(|n| *n += 1);
        refuse_waiting(shared, Some(agent), None, call_code::LOCKED)?;
    }
    tracing::info!(agent, on, "task locked");
    shared.bump();
    Ok(true)
}

/// Ends a task for good: `by` is `you`, `proposer` or `days`. A running program of it ends,
/// its waiting calls get `ended`, and an amendment that waits is void. Returns false if it
/// had ended.
pub fn end(shared: &Shared, agent: &str, by: &str) -> Result<bool> {
    let Some(task) = shared.store.task(agent)? else { return Ok(false) };
    if !shared.store.end_task(agent, by)? {
        return Ok(false);
    }
    shared.store.record_task_event(&task.contact, agent, "ended", by)?;
    shared.lock_seq.send_modify(|n| *n += 1);
    refuse_waiting(shared, Some(agent), None, call_code::ENDED)?;
    for p in shared.store.void_amendments(&task.contact, &task.name)? {
        let r = Refusal::new(code::ENDED, format!("The task {} ended.", task.name));
        super::tasks::answer_refused(shared, &p, &r)?;
    }
    tracing::info!(agent, by, "task ended");
    shared.bump();
    Ok(true)
}

/// Why an ended task could not be removed.
#[derive(Debug, thiserror::Error)]
pub enum RemoveError {
    #[error("{}", crate::http::text::NO_SUCH_TASK)]
    NoSuchTask,
    #[error("{}", crate::http::text::END_TASK_FIRST)]
    NotEnded,
    #[error("{0}")]
    Folder(String),
}

/// Removes an ended task with its timeline and its folder, with every file in it. A folder that
/// cannot be deleted keeps the task, so that nothing is left behind unseen.
pub fn remove(shared: &Shared, agent: &str) -> Result<std::result::Result<(), RemoveError>> {
    let Some(task) = shared.store.task(agent)? else { return Ok(Err(RemoveError::NoSuchTask)) };
    if task.state != TaskState::Ended {
        return Ok(Err(RemoveError::NotEnded));
    }
    let dir = super::calls::work_dir(shared, &task.agent);
    // A link in its place is deleted itself, not what it leads to.
    let gone = match dir.symlink_metadata() {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(&dir),
        Ok(_) => std::fs::remove_file(&dir),
        Err(e) => Err(e),
    };
    if let Err(e) = gone
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(agent, "cannot delete the folder of the task: {e}");
        return Ok(Err(RemoveError::Folder(crate::http::text::task_folder_stays(&dir.display().to_string()))));
    }
    if !shared.store.delete_task(agent)? {
        return Ok(Err(RemoveError::NotEnded));
    }
    tracing::info!(agent, "task removed");
    shared.bump();
    Ok(Ok(()))
}

/// Answers the calls that wait for the person with `code`: those of a task, of a contact,
/// or (both `None`) those whose deadline passed.
pub fn refuse_waiting(shared: &Shared, agent: Option<&str>, contact: Option<&str>, code: &str) -> Result<()> {
    let ended = shared.store.end_waiting_calls(agent, contact, |op| CallAnswer::of_op(op, code).text())?;
    for c in ended {
        super::calls::reply(
            shared,
            &c.contact,
            &c.agent,
            &c.from_agent,
            &c.request_id,
            &CallAnswer::of_op(&c.op, code),
        )?;
    }
    Ok(())
}

/// Ends the tasks of a contact that is removed or blocked.
pub fn end_of_contact(shared: &Shared, contact: &str) -> Result<()> {
    for t in shared.store.tasks(Some(contact))?.into_iter().filter(|t| t.state != TaskState::Ended) {
        end(shared, &t.agent, "contact")?;
    }
    Ok(())
}

/// Ends the tasks whose days ran out or whose contact was removed or blocked, and answers
/// waiting calls past their deadline.
pub fn sweep(shared: &Shared) -> Result<()> {
    for t in shared.store.tasks_past_their_days()? {
        end(shared, &t.agent, "days")?;
    }
    for t in shared.store.tasks(None)?.into_iter().filter(|t| t.state != TaskState::Ended) {
        let gone = shared.store.contact(&t.contact)?.is_none_or(|c| c.state != crate::store::ContactState::Accepted);
        if gone {
            end(shared, &t.agent, "contact")?;
        }
    }
    // Also for a contact that had no task.
    if shared.store.clear_gone_contacts()? > 0 {
        shared.bump();
    }
    refuse_waiting(shared, None, None, call_code::EXPIRED)
}

// ---------- the export ----------

/// One version of a tool's program, as the export holds it.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportVersion {
    pub tool: String,
    #[serde(flatten)]
    pub version: ExportProgram,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgram {
    pub sha256: String,
    pub program: String,
    pub delivered_by: String,
    pub delivered_at: String,
    pub approved_at: Option<String>,
    pub approval: Option<i64>,
}

impl From<ToolVersion> for ExportProgram {
    fn from(v: ToolVersion) -> Self {
        ExportProgram {
            sha256: v.sha256,
            program: v.program,
            delivered_by: v.delivered_by,
            delivered_at: v.delivered_at,
            approved_at: v.approved_at,
            approval: v.approval,
        }
    }
}

/// A proposal or amendment of the task, or of one of its tools, and what became of it.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProposal {
    pub seq: i64,
    pub kind: String,
    pub from: String,
    pub proposal: ToolsProposal,
    pub state: String,
    pub created_at: String,
    pub decided_at: Option<String>,
}

/// `klopf task export`: the customer's evidence of one task.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskExport {
    pub task: serde_json::Value,
    pub contact: String,
    pub proposals: Vec<ExportProposal>,
    pub versions: Vec<ExportVersion>,
    pub timeline: Vec<crate::http::tasks_api::TimelineLine>,
    pub exported_at: String,
}

pub fn export(shared: &Shared, task: &TaskRow) -> Result<TaskExport> {
    let used: Vec<&str> = task.ops.iter().map(|o| o.tool.as_str()).collect();
    let mut proposals = vec![];
    let mut shas: Vec<(String, String)> = vec![];
    for p in shared.store.proposals(Some(&task.contact))?.into_iter().rev() {
        let ours = p.body.task.as_ref().is_some_and(|t| t.name == task.name)
            || p.body.tools.iter().any(|t| used.contains(&t.name.as_str()));
        if !ours {
            continue;
        }
        for t in p.body.tools.iter().filter(|t| used.contains(&t.name.as_str())) {
            if let Some(sha) = &t.sha256
                && !shas.iter().any(|(_, s)| s == sha)
            {
                shas.push((t.name.clone(), sha.clone()));
            }
        }
        proposals.push(ExportProposal {
            seq: p.seq,
            kind: p.kind.clone(),
            from: p.from_agent.clone(),
            proposal: p.body.clone(),
            state: p.state.as_str().into(),
            created_at: p.created_at.clone(),
            decided_at: p.decided_at.clone(),
        });
    }
    let mut versions = vec![];
    for (tool, sha) in shas {
        if let Some(v) = shared.store.tool_version(&task.contact, &sha)? {
            versions.push(ExportVersion { tool, version: v.into() });
        }
    }
    let contact = shared.store.contact(&task.contact)?.map(|c| c.display_name()).unwrap_or_default();
    Ok(TaskExport {
        task: serde_json::to_value(task)?,
        contact,
        proposals,
        versions,
        timeline: crate::http::tasks_api::timeline(shared, &task.agent, Some(&task.contact))?,
        exported_at: crate::proto::msg::now(),
    })
}

/// A waiting call as the person sees it.
#[derive(Debug, Clone)]
pub struct WaitingCallView {
    pub call: crate::store::WaitingCall,
    /// The contact's name, and as an agent writes it.
    pub name: String,
    pub handle: String,
    pub task_name: String,
    pub op: super::tasks::ProposedOp,
    /// The values beyond the fixed ones, a `text` in full.
    pub values: BTreeMap<String, String>,
}

/// The calls that wait for the person, oldest first.
pub fn waiting_call_views(shared: &Shared) -> Result<Vec<WaitingCallView>> {
    let contacts = shared.store.contacts()?;
    let mut out = vec![];
    for call in shared.store.waiting_calls(None)? {
        let Some(task) = shared.store.task(&call.agent)? else { continue };
        let values: BTreeMap<String, String> = serde_json::from_str(&call.params).unwrap_or_default();
        let op = ops_of(shared, &task)?.into_iter().find(|o| o.name() == call.op);
        let sentence = match &op {
            Some(o) => format!("{} {}", o.tool.kind.sign(), o.tool.sentence(&values)),
            None => call.op.clone(),
        };
        let open = values.into_iter().filter(|(k, _)| op.as_ref().is_none_or(|o| !o.fixed.contains_key(k))).collect();
        let contact = contacts.iter().find(|c| c.device_id == call.contact);
        out.push(WaitingCallView {
            name: contact.map(|c| c.display_name()).unwrap_or_default(),
            handle: super::messages::contact_handle(&contacts, &call.contact),
            task_name: task.name.clone(),
            op: super::tasks::ProposedOp { tool: call.op.clone(), sentence, change: "call".into() },
            values: open,
            call,
        });
    }
    Ok(out)
}
