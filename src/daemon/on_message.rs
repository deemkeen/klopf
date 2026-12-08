//! What happens when a message for an agent is stored (SPEC-STAGE3): nothing, a notice, or
//! the agent's command. No level acts while a waiting inbox call of the agent is open: the
//! message goes to that call.
//!
//! A message that may not start the command gives a notice instead: from a sender who may
//! not start it, while the command is paused, and in a conversation that reached its limit
//! of messages.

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
    /// The sender may start the agent's command.
    Start,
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
        Level::Command
            if may_start(shared, agent, device)? && !agent.on_message.paused && !conversation_braked(shared, seq)? =>
        {
            Action::Start
        }
        Level::Command => Action::Notify,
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
            notices::notify(shared, Cause::Message { agent: a.name, from });
        }
        Action::Start => runner::wake(shared, &a.name, device, RunReason::Message),
    }
    Ok(())
}
