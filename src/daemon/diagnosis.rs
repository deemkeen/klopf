//! The diagnosis (SPEC-TASKS, "Diagnosis"), and "Lock everything from Ben".
//!
//! Per contact, the person chooses which `read` tools of that contact's toolbox it may run at
//! any time. Klopf keeps the agent `diagnose`, visible to the contacts that have such tools;
//! to each it offers only its own, with their parameters open.

use anyhow::Result;

use super::Shared;
use crate::{
    store::Contact,
    tasks::{DIAGNOSE_AGENT, call::Op, toolbox::Kind},
};

/// Why a diagnosis could not be set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiagnoseError {
    #[error("{0} is no read tool in this contact's toolbox. Only read tools can be in the diagnosis.")]
    NotARead(String),
    #[error("You have an agent named diagnose. Rename or delete it first: Klopf needs the name.")]
    NameTaken,
}

/// Replaces the tools a contact may run at any time. Empty: the contact no longer sees
/// `diagnose`.
pub fn set(shared: &Shared, contact: &Contact, tools: &[String]) -> Result<Result<(), DiagnoseError>> {
    let toolbox = shared.store.toolbox(&contact.device_id)?;
    let mut names: Vec<String> = Vec::new();
    for t in tools.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        if !toolbox.iter().any(|row| row.tool.name == t && row.tool.kind == Kind::Read) {
            return Ok(Err(DiagnoseError::NotARead(t.to_owned())));
        }
        if !names.iter().any(|n| n == t) {
            names.push(t.to_owned());
        }
    }
    names.sort();
    if !names.is_empty() && !shared.store.add_klopf_agent(DIAGNOSE_AGENT, "Reads a contact may run at any time")? {
        return Ok(Err(DiagnoseError::NameTaken));
    }
    if shared.store.diagnosis(&contact.device_id)? == names {
        return Ok(Ok(()));
    }
    shared.store.set_diagnosis(&contact.device_id, &names)?;
    if shared.store.is_klopf_agent(DIAGNOSE_AGENT)? {
        shared.store.set_visible(DIAGNOSE_AGENT, &contact.device_id, !names.is_empty())?;
    }
    shared.store.record_task_event(&contact.device_id, DIAGNOSE_AGENT, "diagnosis", &names.join(" "))?;
    tracing::info!(contact = %crate::http::html::short(&contact.device_id), tools = names.len(), "diagnosis set");
    shared.bump();
    Ok(Ok(()))
}

/// Whether Klopf can keep the agent `diagnose` here: no agent of the person's has the name.
pub fn possible(shared: &Shared) -> Result<bool> {
    Ok(shared.store.is_klopf_agent(DIAGNOSE_AGENT)? || shared.store.agent(DIAGNOSE_AGENT)?.is_none())
}

/// Adds read tools to what a contact may run at any time, as the person chose with an
/// approval. The caller records it. Returns the names that were added.
pub fn add(shared: &Shared, device_id: &str, tools: &[String]) -> Result<Vec<String>> {
    let toolbox = shared.store.toolbox(device_id)?;
    let mut names = shared.store.diagnosis(device_id)?;
    let new: Vec<String> = tools
        .iter()
        .filter(|t| !names.contains(t))
        .filter(|t| toolbox.iter().any(|row| &&row.tool.name == t && row.tool.kind == Kind::Read))
        .cloned()
        .collect();
    if new.is_empty() || !shared.store.add_klopf_agent(DIAGNOSE_AGENT, "Reads a contact may run at any time")? {
        return Ok(vec![]);
    }
    names.extend(new.iter().cloned());
    names.sort();
    shared.store.set_diagnosis(device_id, &names)?;
    Ok(new)
}

/// Keeps `diagnose` visible exactly to the contacts that have tools in it, after the
/// toolbox changed.
pub fn refresh(shared: &Shared, device_id: &str) -> Result<()> {
    if shared.store.is_klopf_agent(DIAGNOSE_AGENT)? {
        let any = !shared.store.diagnosis(device_id)?.is_empty();
        shared.store.set_visible(DIAGNOSE_AGENT, device_id, any)?;
    }
    Ok(())
}

/// "Lock everything from Ben", or unlock. Returns false if nothing changed.
pub fn set_locked(shared: &Shared, contact: &Contact, on: bool) -> Result<bool> {
    if !shared.store.set_locked(&contact.device_id, on)? {
        return Ok(false);
    }
    if on {
        shared.lock_seq.send_modify(|n| *n += 1);
        super::task_agents::refuse_waiting(shared, None, Some(&contact.device_id), crate::tasks::call::code::LOCKED)?;
    }
    let kind = if on { "locked" } else { "unlocked" };
    shared.store.record_task_event(&contact.device_id, DIAGNOSE_AGENT, kind, "")?;
    let contact_kind = if on { "contact_locked" } else { "contact_unlocked" };
    for t in shared.store.tasks(Some(&contact.device_id))? {
        if t.state != crate::store::TaskState::Ended {
            shared.store.record_task_event(&contact.device_id, &t.agent, contact_kind, "")?;
        }
    }
    tracing::info!(contact = %crate::http::html::short(&contact.device_id), on, "everything from a contact locked");
    shared.bump();
    Ok(true)
}

/// What `diagnose` offers a contact: its read tools in the diagnosis, parameters open.
pub fn operations(shared: &Shared, device_id: &str) -> Result<Vec<Op>> {
    let chosen = shared.store.diagnosis(device_id)?;
    Ok(shared
        .store
        .toolbox(device_id)?
        .into_iter()
        .filter(|t| t.tool.kind == Kind::Read && chosen.contains(&t.tool.name))
        .map(|t| Op { tool: t.tool, fixed: Default::default(), changed: false })
        .collect())
}
