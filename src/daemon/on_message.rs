//! What happens when a message for an agent is stored (SPEC-STAGE3): nothing, a notice, or
//! the agent's command. No level acts while a waiting inbox call of the agent is open: the
//! message goes to that call.
//!
//! A message that may not start the command gives a notice instead, which says why: from a
//! sender who is not linked, not verified with a PIN or not chosen under "Started by", while
//! the command is paused, and in a conversation that reached its limit of messages.

use anyhow::Result;

use super::{
    Shared,
    notices::{self, Cause},
    runner,
};
use crate::store::{Agent, ContactState, Level, RunReason};

/// What a stored message leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Nothing,
    Notify,
    /// The agent has a command, but this message may not start it: a notice says why.
    NotStarted(Why),
    /// The sender may start the agent's command.
    Start,
}

/// Why a message did not start the agent's command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The sender is no longer a linked contact.
    NotLinked,
    /// The sender was never verified with a PIN, so it cannot be chosen.
    NotVerified,
    /// The sender is verified but not chosen under "Started by".
    NotChosen,
    /// The brake paused the command.
    Paused,
    /// The conversation reached its limit of messages.
    Braked,
}

impl Why {
    pub fn as_str(self) -> &'static str {
        match self {
            Why::NotLinked => "not_linked",
            Why::NotVerified => "not_verified",
            Why::NotChosen => "not_chosen",
            Why::Paused => "paused",
            Why::Braked => "braked",
        }
    }
}

/// Why the contact `device` may not start the command of `agent`, or `None` if it may.
fn why_not(shared: &Shared, agent: &Agent, device: &str, seq: i64) -> Result<Option<Why>> {
    let contact = shared.store.contact(device)?;
    if !contact.as_ref().is_some_and(|c| c.state == ContactState::Accepted) {
        return Ok(Some(Why::NotLinked));
    }
    if !contact.as_ref().is_some_and(|c| c.verified) {
        return Ok(Some(Why::NotVerified));
    }
    if !agent.on_message.triggers.contacts.iter().any(|d| d == device) {
        return Ok(Some(Why::NotChosen));
    }
    if agent.on_message.paused {
        return Ok(Some(Why::Paused));
    }
    if conversation_braked(shared, seq)? {
        return Ok(Some(Why::Braked));
    }
    Ok(None)
}

/// Whether the contact `device` may start the command of `agent`: it is chosen under
/// "Started by", still linked, and still verified with a PIN.
pub fn may_start(shared: &Shared, agent: &Agent, device: &str) -> Result<bool> {
    if !agent.on_message.triggers.contacts.iter().any(|d| d == device) {
        return Ok(false);
    }
    Ok(shared.store.contact(device)?.is_some_and(|c| c.state == ContactState::Accepted && c.verified))
}

/// Whether the conversation of the message `seq` holds more messages than it may hold and
/// still start a command: 20, and 20 more for every "Continue".
pub fn conversation_braked(shared: &Shared, seq: i64) -> Result<bool> {
    Ok(match shared.store.conversation_size(seq)? {
        Some((thread, size)) => size > shared.store.conversation_limit(thread)?,
        None => false,
    })
}

/// The action for the message `seq` from the contact `device` to `agent`.
pub fn action(shared: &Shared, agent: &Agent, device: &str, seq: i64) -> Result<Action> {
    if shared.waiting_inbox_calls(&agent.name) > 0 {
        return Ok(Action::Nothing);
    }
    Ok(match agent.on_message.level {
        Level::Nothing => Action::Nothing,
        Level::Notify => Action::Notify,
        Level::Command => match why_not(shared, agent, device, seq)? {
            None => Action::Start,
            Some(why) => Action::NotStarted(why),
        },
    })
}

/// The message `seq` from the contact `device` was stored in the inbox of `agent`.
pub fn arrived(shared: &Shared, device: &str, agent: &str, seq: i64) {
    if let Err(e) = try_arrived(shared, device, agent, seq) {
        tracing::error!("on message: {e:#}");
    }
}

fn try_arrived(shared: &Shared, device: &str, agent: &str, seq: i64) -> Result<()> {
    let Some(a) = shared.store.agent(agent)? else { return Ok(()) };
    match action(shared, &a, device, seq)? {
        Action::Nothing => {}
        Action::Notify => {
            let from = shared.store.contact(device)?.map(|c| c.display_name()).unwrap_or_default();
            notices::notify(shared, Cause::Message { agent: a.name, from, why: None });
        }
        Action::NotStarted(why) => {
            tracing::info!(agent = %a.name, peer = %&device[..device.len().min(10)], why = why.as_str(), "command not started");
            let from = shared.store.contact(device)?.map(|c| c.display_name()).unwrap_or_default();
            notices::notify(shared, Cause::Message { agent: a.name, from, why: Some(why) });
        }
        Action::Start => runner::wake(shared, &a.name, device, RunReason::Message),
    }
    Ok(())
}
