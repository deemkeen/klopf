//! What a new person wants to do first (CHAT-SPEC, C9). Klopf asks that once, after the
//! first setup, whichever way that was done: in the portal or with `klopf setup`. A Klopf
//! that was set up before this existed is never asked.
//!
//! One setting holds where that stands, so that a goal which needs a link first goes on
//! after the link, also after a restart. It decides nothing and starts nothing: the page
//! shows a card and the ways that exist. The question ends with a choice or "Not now", and
//! by itself when the person did the thing without it.

use anyhow::Result;

use super::Shared;
use crate::store::{Contact, ContactState, GrantDirection};

const KEY: &str = "first.goal";
const ASK: &str = "ask";
const SHARE: &str = "share";

/// What the page has to say about the first goal.
#[derive(Debug, Clone)]
pub enum First {
    /// What do you want to do first?
    Ask,
    /// The person wants to share a folder and is linked with nobody yet.
    ShareAfterLink,
    /// The person wants to share a folder, and may do so with these contacts.
    ShareWith(Vec<Contact>),
}

/// The computer was set up just now, for the first time.
pub fn begin(shared: &Shared) -> Result<()> {
    shared.store.set_setting(KEY, ASK)
}

/// "Choose something else": the question again. Only while a goal is open.
pub fn ask_again(shared: &Shared) -> Result<()> {
    if shared.store.setting(KEY)?.is_some() {
        shared.store.set_setting(KEY, ASK)?;
        shared.bump();
    }
    Ok(())
}

/// "Share a folder" was chosen. An old page after "Not now" starts nothing again.
pub fn share(shared: &Shared) -> Result<()> {
    if shared.store.setting(KEY)?.is_some() {
        shared.store.set_setting(KEY, SHARE)?;
        shared.bump();
    }
    Ok(())
}

/// "Not now", or a goal that needs no more of this: Klopf does not ask again.
pub fn end(shared: &Shared) -> Result<()> {
    shared.store.delete_setting(KEY)?;
    shared.bump();
    Ok(())
}

/// Where the question stands. One that ended by itself is forgotten here, so that it does
/// not come back when the link or the folder is gone again; the daemon looks at its start
/// and once an hour, and every page that shows the question does.
pub fn now(shared: &Shared) -> Result<Option<First>> {
    let Some(goal) = shared.store.setting(KEY)? else { return Ok(None) };
    let linked: Vec<Contact> =
        shared.store.contacts()?.into_iter().filter(|c| c.state == ContactState::Accepted).collect();
    let over = match goal.as_str() {
        // Linked already: the way there has told what comes next.
        ASK => !linked.is_empty(),
        // A folder was shared meanwhile, whichever way.
        SHARE => !shared.store.grants(GrantDirection::Given, None)?.is_empty(),
        _ => true,
    };
    if over {
        shared.store.delete_setting(KEY)?;
        return Ok(None);
    }
    Ok(match goal.as_str() {
        ASK => Some(First::Ask),
        SHARE if linked.is_empty() => Some(First::ShareAfterLink),
        _ => {
            let open: Vec<Contact> = linked.into_iter().filter(|c| !c.locked).collect();
            (!open.is_empty()).then_some(First::ShareWith(open))
        }
    })
}
