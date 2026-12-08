//! What happens when a message for an agent is stored (SPEC-STAGE3): nothing, a notice, or
//! the agent's command. No level acts while a waiting inbox call of the agent is open: the
//! message goes to that call.

use anyhow::Result;

use super::{
    Shared,
    notices::{self, Cause},
};
use crate::store::{Agent, ContactState, Level};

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

/// The action for a message from the contact `device` to `agent`.
pub fn action(shared: &Shared, agent: &Agent, device: &str) -> Result<Action> {
    if shared.waiting_inbox_calls(&agent.name) > 0 {
        return Ok(Action::Nothing);
    }
    Ok(match agent.on_message.level {
        Level::Nothing => Action::Nothing,
        Level::Notify => Action::Notify,
        Level::Command if may_start(shared, agent, device)? => Action::Start,
        Level::Command => Action::Notify,
    })
}

/// A message from the contact `device` was stored in the inbox of `agent`.
pub fn arrived(shared: &Shared, device: &str, agent: &str) {
    if let Err(e) = try_arrived(shared, device, agent) {
        tracing::error!("on message: {e:#}");
    }
}

fn try_arrived(shared: &Shared, device: &str, agent: &str) -> Result<()> {
    let Some(a) = shared.store.agent(agent)? else { return Ok(()) };
    match action(shared, &a, device)? {
        Action::Nothing => {}
        Action::Notify => {
            let from = shared.store.contact(device)?.map(|c| c.display_name()).unwrap_or_default();
            notices::notify(shared, Cause::Message { agent: a.name, from });
        }
        // The runner comes with M16.
        Action::Start => {}
    }
    Ok(())
}
