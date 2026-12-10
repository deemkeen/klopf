//! The person's side of approvals (SPEC-STAGE2, "Approvals"): what waits, in a sentence built
//! from fixed words and values Klopf has checked, and the decision.

use anyhow::Result;

use super::{Shared, messages::contact_handle};
use crate::{
    http::text,
    store::{Approval, Contact},
};

/// An approval that waits, with the words to show it.
#[derive(Debug, Clone)]
pub struct Waiting {
    pub approval: Approval,
    /// The contact's name, as this computer shows it.
    pub name: String,
    /// The contact as an agent writes it, for example `anna`.
    pub handle: String,
    /// The label of the shared folder.
    pub label: String,
}

impl Waiting {
    /// "Anna's agent tax wants to read private/bank-2026.pdf from receipts." The agent name and
    /// the path passed the rules, the label is our own, the name is the contact's as shown here.
    pub fn sentence(&self) -> String {
        text::approval_sentence(&self.name, &self.approval.peer_agent, &self.approval.path, &self.label)
    }
}

/// The approvals that wait, oldest first.
pub fn waiting(shared: &Shared) -> Result<Vec<Waiting>> {
    let contacts: Vec<Contact> = shared.store.contacts()?;
    let mut out = vec![];
    for a in shared.store.waiting_approvals()?.into_iter().filter(|a| a.kind == "read") {
        let Some(grant) = shared.store.given_grant(&a.grant_id)? else { continue };
        let name = contacts
            .iter()
            .find(|c| c.device_id == a.contact)
            .map(Contact::display_name)
            .unwrap_or_else(|| crate::http::html::short(&a.contact).to_owned());
        out.push(Waiting { handle: contact_handle(&contacts, &a.contact), name, label: grant.label, approval: a });
    }
    Ok(out)
}

/// How a decision ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decided {
    /// A read, allowed once.
    Allowed,
    /// A proposal: its tools are in the contact's toolbox.
    Approved,
    Declined,
}

impl Decided {
    pub fn as_str(self) -> &'static str {
        match self {
            Decided::Allowed => "allowed",
            Decided::Approved => "approved",
            Decided::Declined => "declined",
        }
    }

    /// The sentence after the decision.
    pub fn sentence(self) -> &'static str {
        match self {
            Decided::Allowed => text::ALLOWED_ONCE,
            Decided::Approved => text::APPROVED,
            Decided::Declined => text::APPROVAL_DECLINED,
        }
    }
}

/// Allows or declines one waiting approval: a read or a proposal. `None` if it does not
/// wait (anymore).
pub fn decide(shared: &Shared, seq: i64, allow: bool) -> Result<Option<Decided>> {
    // Only what the person can see waiting can be decided.
    let Some(a) = shared.store.waiting_approvals()?.into_iter().find(|a| a.seq == seq) else {
        return Ok(None);
    };
    let done = if a.kind == "proposal" {
        super::tasks::decide(shared, seq, allow)?
    } else {
        shared.store.decide_approval(seq, allow)?
    };
    if !done {
        return Ok(None);
    }
    shared.bump();
    tracing::info!(seq, allow, kind = %a.kind, "approval decided");
    Ok(Some(match (allow, a.kind.as_str()) {
        (false, _) => Decided::Declined,
        (true, "proposal") => Decided::Approved,
        (true, _) => Decided::Allowed,
    }))
}

/// Marks approvals whose deadline passed as expired. Runs with the minute sweep.
pub fn expire(shared: &Shared) -> Result<()> {
    if shared.store.expire_approvals()? > 0 {
        shared.bump();
    }
    Ok(())
}
