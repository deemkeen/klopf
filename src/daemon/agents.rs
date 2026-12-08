//! `agents.list`: both sides.
//!
//! The responder answers only an accepted contact, and only with the agents visible to it.
//! A hidden agent never leaves this device.

use std::{sync::Arc, time::Duration};

use iroh::EndpointId;

use super::{Shared, peer::PeerError};
use crate::{
    proto::{
        frame::MAX_FRAME,
        msg::{AgentInfo, Agents, AgentsList, ErrorCode, ErrorMsg, Msg, encode},
    },
    store::{Agent, ContactState, clean_description, valid_agent_name},
};

/// How long fetching a contact's list may take, connection included.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Answers `agents.list` from `remote`.
pub fn handle_agents_list(shared: &Shared, remote: EndpointId) -> Msg {
    let device = remote.to_string();
    match shared.store.contact(&device) {
        Ok(Some(c)) if c.state == ContactState::Accepted => {}
        Ok(_) => return Msg::Error(ErrorMsg::new(ErrorCode::UnknownContact, None)),
        Err(e) => {
            tracing::warn!("reading a contact: {e:#}");
            return Msg::Error(ErrorMsg::new(ErrorCode::Internal, None));
        }
    }
    let agents = match shared.store.agents_visible_to_contact(&device) {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!("reading agents: {e:#}");
            return Msg::Error(ErrorMsg::new(ErrorCode::Internal, None));
        }
    };
    let mut agents: Vec<AgentInfo> =
        agents.into_iter().map(|a| AgentInfo { name: a.name, description: a.description }).collect();
    // A list too long for one frame is cut, never split.
    loop {
        let msg = Msg::Agents(Agents::new(agents.clone()));
        if encode(&msg).len() <= MAX_FRAME || agents.is_empty() {
            tracing::info!(peer = %remote.fmt_short(), shown = agents.len(), "agents.list");
            return msg;
        }
        agents.pop();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("not an accepted contact")]
    NotAContact,
    #[error("the contact could not be reached")]
    Unreachable,
    #[error("the contact answered {}", .0.as_str())]
    Rejected(ErrorCode),
    #[error("{0}")]
    Internal(String),
}

/// Asks an accepted contact which of its agents we may see.
pub async fn fetch(shared: &Arc<Shared>, device: EndpointId) -> Result<Vec<AgentInfo>, FetchError> {
    match shared.store.contact(&device.to_string()) {
        Ok(Some(c)) if c.state == ContactState::Accepted => {}
        Ok(_) => return Err(FetchError::NotAContact),
        Err(e) => return Err(FetchError::Internal(format!("{e:#}"))),
    }
    let answer = tokio::time::timeout(FETCH_TIMEOUT, async {
        let peer = shared.connect(device).await?;
        let answer = peer.exchange(&Msg::AgentsList(AgentsList {})).await;
        peer.close();
        answer
    })
    .await;
    match answer {
        Err(_elapsed) => Err(FetchError::Unreachable),
        Ok(Ok(Msg::Agents(a))) => Ok(a.sanitized()),
        Ok(Ok(other)) => {
            tracing::debug!(peer = %device.fmt_short(), "agents.list answered with {}", other.type_name());
            Err(FetchError::Rejected(ErrorCode::BadRequest))
        }
        Ok(Err(PeerError::Unreachable(e))) => {
            tracing::debug!(peer = %device.fmt_short(), "agents.list: {e}");
            Err(FetchError::Unreachable)
        }
        Ok(Err(PeerError::Rejected(e))) => Err(FetchError::Rejected(e.code)),
        Ok(Err(PeerError::Protocol(e))) => {
            tracing::debug!(peer = %device.fmt_short(), "agents.list: {e}");
            Err(FetchError::Rejected(ErrorCode::BadRequest))
        }
    }
}

// ---------- own agents, shared by the API, the web UI and the MCP server ----------

/// Why an agent could not be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    #[error("Use 1 to 32 characters: lowercase letters, digits and dashes, starting with a letter or digit.")]
    BadName,
    #[error("You already have an agent with that name.")]
    Taken,
}

/// Adds a hidden agent.
pub fn add(shared: &Shared, name: &str, description: &str) -> anyhow::Result<Result<Agent, AddError>> {
    let name = name.trim();
    if !valid_agent_name(name) {
        return Ok(Err(AddError::BadName));
    }
    if !shared.store.add_agent(name, &clean_description(description))? {
        return Ok(Err(AddError::Taken));
    }
    tracing::info!(agent = name, "agent added, hidden");
    shared.bump();
    Ok(Ok(shared.store.agent(name)?.expect("just added")))
}

/// Adds the agent if it does not exist yet. For `klopf mcp --agent <name>`.
pub fn ensure(shared: &Shared, name: &str) -> anyhow::Result<Result<Agent, AddError>> {
    match shared.store.agent(name)? {
        Some(a) => Ok(Ok(a)),
        None => add(shared, name, ""),
    }
}

pub fn delete(shared: &Shared, name: &str) -> anyhow::Result<bool> {
    // Requests are addressed to the agent: what it shares ends with it.
    if let Some(me) = shared.me.upgrade() {
        super::grants::end_for_agent(&me, name)?;
    }
    let gone = shared.store.delete_agent(name)?;
    if gone {
        tracing::info!(agent = name, "agent deleted");
        shared.bump();
    }
    Ok(gone)
}

/// Replaces who sees an agent. `contacts` holds device IDs of accepted contacts, or `*`.
pub fn set_visibility(shared: &Shared, name: &str, contacts: &[String]) -> anyhow::Result<()> {
    shared.store.set_visibility(name, contacts)?;
    shared.bump();
    Ok(())
}

/// Shows an agent to one contact (or `*`), or hides it from them.
pub fn set_visible(shared: &Shared, name: &str, contact: &str, visible: bool) -> anyhow::Result<()> {
    shared.store.set_visible(name, contact, visible)?;
    shared.bump();
    Ok(())
}
