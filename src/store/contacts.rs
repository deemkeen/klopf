//! Contacts: other devices, and where linking with each one stands.

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::Store;
use crate::proto::msg::{Card, now};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactState {
    /// They knocked at us. We have not answered.
    PendingIn,
    /// We knocked at them. They have not answered.
    PendingOut,
    Accepted,
    /// We declined their knock.
    Declined,
    /// We blocked them: their knocks get no answer.
    Blocked,
}

impl ContactState {
    pub fn as_str(self) -> &'static str {
        match self {
            ContactState::PendingIn => "pending_in",
            ContactState::PendingOut => "pending_out",
            ContactState::Accepted => "accepted",
            ContactState::Declined => "declined",
            ContactState::Blocked => "blocked",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending_in" => ContactState::PendingIn,
            "pending_out" => ContactState::PendingOut,
            "accepted" => ContactState::Accepted,
            "declined" => ContactState::Declined,
            "blocked" => ContactState::Blocked,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkedVia {
    Invite,
    Address,
}

impl LinkedVia {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkedVia::Invite => "invite",
            LinkedVia::Address => "address",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub device_id: String,
    /// From their card. Text from another device: escape before showing.
    pub name: Option<String>,
    pub device_label: Option<String>,
    pub card_version: Option<u32>,
    /// Our own name for them.
    pub nickname: Option<String>,
    pub state: ContactState,
    pub linked_via: Option<LinkedVia>,
    /// When the knock started, or, once accepted, when the link was made.
    pub created_at: String,
    pub updated_at: String,
    /// The invite secret we knock with, until the knock is answered. Never serialized.
    #[serde(skip)]
    pub invite: Option<String>,
    #[serde(skip)]
    pub next_knock_at: Option<String>,
    #[serde(skip)]
    pub knock_tries: u32,
    /// When a PIN check with this contact succeeded.
    #[serde(default)]
    pub verified_at: Option<String>,
    #[serde(default)]
    pub verified: bool,
    /// "Ask me before anything is sent to Anna".
    #[serde(default)]
    pub hold_outgoing: bool,
    /// "Show me messages from Ben before my agents get them".
    #[serde(default)]
    pub hold_incoming: bool,
    /// "Get files from Ben without asking me".
    #[serde(default)]
    pub get_files: bool,
    /// Whether the contact sent a profile picture. The picture itself is read on its own.
    #[serde(default)]
    pub has_picture: bool,
    /// "Ben may propose tasks" (SPEC-TASKS).
    #[serde(default)]
    pub may_propose: bool,
    /// "Lock everything from Ben": no call runs and no proposal is taken.
    #[serde(default)]
    pub locked: bool,
    /// The longest task this contact may propose, in days.
    #[serde(default = "default_max_days", rename = "maxDays")]
    pub max_days: u32,
}

fn default_max_days() -> u32 {
    crate::tasks::proposal::DEFAULT_MAX_DAYS
}

impl Contact {
    pub fn short_id(&self) -> &str {
        &self.device_id[..self.device_id.len().min(8)]
    }

    /// Nickname, else their name, else the short device ID.
    pub fn display_name(&self) -> String {
        [&self.nickname, &self.name]
            .into_iter()
            .flatten()
            .find(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| self.short_id().to_owned())
    }

    /// What tells this contact from another linked one of the same name: the computer, or else
    /// the short device ID. `None` when the name is enough. Two computers of one person are
    /// two contacts.
    pub fn apart(&self, all: &[Contact]) -> Option<String> {
        let name = self.display_name().to_lowercase();
        let same = all.iter().filter(|c| {
            c.device_id != self.device_id
                && c.state == ContactState::Accepted
                && c.display_name().to_lowercase() == name
        });
        let label = |c: &Contact| c.device_label.clone().filter(|l| !l.trim().is_empty());
        let others: Vec<Option<String>> = same.map(label).collect();
        if others.is_empty() {
            return None;
        }
        Some(match label(self) {
            Some(mine) if !others.contains(&Some(mine.clone())) => mine,
            _ => self.short_id().to_owned(),
        })
    }

    /// The name, with [`Contact::apart`] beside it where it is needed: "Ben · Laptop".
    pub fn told_apart(&self, all: &[Contact]) -> String {
        match self.apart(all) {
            Some(what) => format!("{} · {what}", self.display_name()),
            None => self.display_name(),
        }
    }
}

const COLUMNS: &str = "device_id, name, device_label, card_version, nickname, state, linked_via, \
                       created_at, updated_at, invite, next_knock_at, knock_tries, verified_at, hold_outgoing, \
                       hold_incoming, may_propose, locked_at, max_days, get_files, picture IS NOT NULL";

fn from_row(r: &Row) -> rusqlite::Result<Contact> {
    let state: String = r.get(5)?;
    let via: Option<String> = r.get(6)?;
    Ok(Contact {
        device_id: r.get(0)?,
        name: r.get(1)?,
        device_label: r.get(2)?,
        card_version: r.get(3)?,
        nickname: r.get(4)?,
        state: ContactState::parse(&state).unwrap_or(ContactState::Blocked),
        linked_via: via.as_deref().map(|v| if v == "invite" { LinkedVia::Invite } else { LinkedVia::Address }),
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        invite: r.get(9)?,
        next_knock_at: r.get(10)?,
        knock_tries: r.get(11)?,
        verified: r.get::<_, Option<String>>(12)?.is_some(),
        verified_at: r.get(12)?,
        hold_outgoing: r.get::<_, i64>(13)? != 0,
        hold_incoming: r.get::<_, i64>(14)? != 0,
        may_propose: r.get::<_, i64>(15)? != 0,
        locked: r.get::<_, Option<String>>(16)?.is_some(),
        max_days: r.get::<_, i64>(17)?.clamp(1, i64::from(crate::tasks::proposal::MAX_DAYS)) as u32,
        get_files: r.get::<_, i64>(18)? != 0,
        has_picture: r.get::<_, i64>(19)? != 0,
    })
}

/// Stores a device as accepted, creating the row if needed. Used inside invite transactions too.
pub(super) fn upsert_accepted(
    conn: &Connection,
    device_id: &str,
    card: Option<&Card>,
    via: Option<LinkedVia>,
) -> Result<()> {
    let now = now();
    conn.execute(
        "INSERT INTO contacts (device_id, name, device_label, card_version, state, linked_via, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'accepted', ?5, ?6, ?6)
         ON CONFLICT (device_id) DO UPDATE SET
            name          = coalesce(excluded.name, contacts.name),
            device_label  = coalesce(excluded.device_label, contacts.device_label),
            card_version  = coalesce(excluded.card_version, contacts.card_version),
            linked_via    = coalesce(excluded.linked_via, contacts.linked_via),
            created_at    = CASE WHEN contacts.state = 'accepted' THEN contacts.created_at ELSE excluded.created_at END,
            state         = 'accepted',
            updated_at    = excluded.updated_at,
            invite        = NULL,
            next_knock_at = NULL,
            knock_tries   = 0",
        params![
            device_id,
            card.map(|c| &c.name),
            card.map(|c| &c.device),
            card.map(|c| c.card_version),
            via.map(LinkedVia::as_str),
            now,
        ],
    )?;
    Ok(())
}

/// What Klopf knows about reaching a contact: the times behind the mark in the side list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach {
    /// The last time a connection with that computer succeeded.
    pub reached_at: Option<String>,
    /// When a connection to it first failed after the last success.
    pub unreachable_since: Option<String>,
    /// Messages and asks queued for that computer.
    pub queued: u64,
}

impl Store {
    /// A connection with a contact's computer succeeded. Returns whether it was unreachable
    /// before, so that pages showing the mark can be refreshed.
    pub fn note_reached(&self, device_id: &str) -> Result<bool> {
        let conn = self.conn();
        let was: Option<Option<String>> = conn
            .query_row("SELECT unreachable_since FROM contacts WHERE device_id = ?1", [device_id], |r| r.get(0))
            .optional()?;
        conn.execute(
            "UPDATE contacts SET reached_at = ?2, unreachable_since = NULL WHERE device_id = ?1",
            params![device_id, now()],
        )?;
        Ok(matches!(was, Some(Some(_))))
    }

    /// A connection to a contact's computer failed. Keeps the time of the first failure.
    /// Returns whether it was reachable before.
    pub fn note_unreachable(&self, device_id: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE contacts SET unreachable_since = ?2 WHERE device_id = ?1 AND unreachable_since IS NULL",
            params![device_id, now()],
        )?;
        Ok(n == 1)
    }

    /// The reachability of every contact, by device ID.
    pub fn reach(&self) -> Result<std::collections::HashMap<String, Reach>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT c.device_id, c.reached_at, c.unreachable_since,
                    (SELECT count(*) FROM messages m WHERE m.direction = 'out' AND m.state = 'queued'
                                                       AND m.contact = c.device_id)
                  + (SELECT count(*) FROM asks a WHERE a.direction = 'out' AND a.state = 'queued'
                                                   AND a.contact = c.device_id)
             FROM contacts c",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Reach { reached_at: r.get(1)?, unreachable_since: r.get(2)?, queued: r.get::<_, i64>(3)? as u64 },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The time of the last thing that happened with each contact: a message, a read, a
    /// fetch, a call, a proposal, a decision or an event of a task. Only for the order of
    /// the side list.
    pub fn last_activity(&self) -> Result<std::collections::HashMap<String, String>> {
        let conn = self.conn();
        // Times are compared by their first 19 characters, as some carry milliseconds.
        let mut stmt = conn.prepare(
            "SELECT contact, max(substr(at, 1, 19)) FROM (
                 SELECT contact, created_at AS at FROM messages
                 UNION ALL SELECT contact, coalesce(decided_at, created_at) FROM approvals
                 UNION ALL SELECT contact, created_at FROM receipts
                 UNION ALL SELECT contact, created_at FROM fetches
                 UNION ALL SELECT contact, coalesce(finished_at, started_at, created_at) FROM task_calls
                 UNION ALL SELECT contact, at FROM task_events
                 UNION ALL SELECT contact, created_at FROM asks
             ) GROUP BY contact",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn contact(&self, device_id: &str) -> Result<Option<Contact>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM contacts WHERE device_id = ?1"), [device_id], from_row)
            .optional()?)
    }

    /// All contacts, oldest first.
    pub fn contacts(&self) -> Result<Vec<Contact>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM contacts ORDER BY created_at, device_id"))?;
        let rows = stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn count_contacts(&self, state: ContactState) -> Result<u64> {
        let n: i64 =
            self.conn().query_row("SELECT COUNT(*) FROM contacts WHERE state = ?1", [state.as_str()], |r| r.get(0))?;
        Ok(n as u64)
    }

    /// Records a knock that came without a valid invite. Fails if the device is already known.
    pub fn add_pending_in(&self, device_id: &str, card: &Card) -> Result<()> {
        let now = now();
        self.conn().execute(
            "INSERT INTO contacts (device_id, name, device_label, card_version, state, linked_via, created_at, updated_at, last_knock_at)
             VALUES (?1, ?2, ?3, ?4, 'pending_in', 'address', ?5, ?5, ?5)",
            params![device_id, card.name, card.device, card.card_version, now],
        )?;
        Ok(())
    }

    /// Notes that a device whose knock is waiting here knocked again.
    pub fn knocked_again(&self, device_id: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE contacts SET last_knock_at = ?2 WHERE device_id = ?1 AND state = 'pending_in'",
            params![device_id, now()],
        )?;
        Ok(())
    }

    /// Drops the knocks waiting here whose device last knocked before `before`. The knocking
    /// side gives up after 14 days, so such a knock would wait forever. Returns how many.
    pub fn drop_stale_knocks(&self, before: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM contacts WHERE state = 'pending_in' AND coalesce(last_knock_at, updated_at) < ?1",
            [before],
        )?)
    }

    /// Starts our own knock at a device, due at once. Keeps what we already know about them.
    pub fn start_knock(&self, device_id: &str, via: LinkedVia, invite: Option<&str>) -> Result<()> {
        let now = now();
        let changed = self.conn().execute(
            "INSERT INTO contacts (device_id, state, linked_via, created_at, updated_at, invite, next_knock_at, knock_tries)
             VALUES (?1, 'pending_out', ?2, ?3, ?3, ?4, ?3, 0)
             ON CONFLICT (device_id) DO UPDATE SET
                state         = 'pending_out',
                linked_via    = excluded.linked_via,
                created_at    = CASE WHEN contacts.state = 'pending_out' THEN contacts.created_at ELSE excluded.created_at END,
                updated_at    = excluded.updated_at,
                invite        = coalesce(excluded.invite, contacts.invite),
                next_knock_at = excluded.next_knock_at,
                knock_tries   = 0
             WHERE contacts.state NOT IN ('accepted', 'blocked')",
            params![device_id, via.as_str(), now, invite],
        )?;
        if changed == 0 {
            bail!("contact {device_id} is accepted or blocked");
        }
        Ok(())
    }

    /// Marks a device as accepted, with its card if we got one.
    pub fn accept(&self, device_id: &str, card: Option<&Card>) -> Result<()> {
        upsert_accepted(&self.conn(), device_id, card, None)
    }

    pub fn set_card(&self, device_id: &str, card: &Card) -> Result<()> {
        self.conn().execute(
            "UPDATE contacts SET name = ?2, device_label = ?3, card_version = ?4 WHERE device_id = ?1",
            params![device_id, card.name, card.device, card.card_version],
        )?;
        Ok(())
    }

    /// Declines or blocks a contact. It may propose nothing and look at nothing from now on,
    /// also if it is linked again later. Returns false if there is no such contact.
    pub fn refuse_contact(&self, device_id: &str, state: ContactState) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM diagnosis WHERE contact = ?1", [device_id])?;
        tx.execute("DELETE FROM settings WHERE key = 'refused_proposal:' || ?1", [device_id])?;
        tx.execute(
            "DELETE FROM visibility WHERE contact = ?1 AND agent IN (SELECT name FROM agents WHERE kind = 'klopf' \
             UNION SELECT agent FROM apps)",
            [device_id],
        )?;
        let n = tx.execute(
            "UPDATE contacts SET state = ?2, updated_at = ?3, invite = NULL, next_knock_at = NULL, may_propose = 0
             WHERE device_id = ?1",
            params![device_id, state.as_str(), now()],
        )?;
        tx.commit()?;
        Ok(n == 1)
    }

    /// Own knocks that still carry an invite are due now. At start: whether an invite waits for
    /// a PIN is known only from its answer, and that is kept in memory.
    pub fn knock_with_invites_now(&self) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE contacts SET next_knock_at = ?1 WHERE state = 'pending_out' AND invite IS NOT NULL",
            [crate::proto::msg::now()],
        )?)
    }

    /// The switch "Ask me before anything is sent to Anna".
    pub fn set_hold_outgoing(&self, device_id: &str, on: bool) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE contacts SET hold_outgoing = ?2, updated_at = ?3 WHERE device_id = ?1",
            params![device_id, on as i64, now()],
        )?;
        Ok(n == 1)
    }

    /// The switch "Show me messages from Ben before my agents get them". Messages held
    /// already stay held until the person decides.
    pub fn set_hold_incoming(&self, device_id: &str, on: bool) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE contacts SET hold_incoming = ?2, updated_at = ?3 WHERE device_id = ?1",
            params![device_id, on as i64, now()],
        )?;
        Ok(n == 1)
    }

    /// The switch "Get files from Ben without asking me". It counts for messages from now on.
    /// Linked contacts that may not have our card of this version yet.
    pub fn without_card(&self, version: u32) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT device_id FROM contacts WHERE state = 'accepted' AND coalesce(card_sent, 0) < ?1 ORDER BY device_id",
        )?;
        let ids = stmt.query_map(params![version], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(ids)
    }

    /// The contact has our card of this version.
    pub fn card_sent(&self, device_id: &str, version: u32) -> Result<()> {
        self.conn().execute(
            "UPDATE contacts SET card_sent = max(coalesce(card_sent, 0), ?2) WHERE device_id = ?1",
            params![device_id, version],
        )?;
        Ok(())
    }

    /// Takes a contact's card and picture unless we hold a newer card. Returns whether
    /// anything changed. The picture must have been checked.
    pub fn newer_card(&self, device_id: &str, card: &Card, picture: Option<(&[u8], &str)>) -> Result<bool> {
        let (bytes, kind) = picture.map_or((None, None), |(b, k)| (Some(b), Some(k)));
        let n = self.conn().execute(
            "UPDATE contacts SET name = ?2, device_label = ?3, card_version = ?4, picture = ?5, picture_type = ?6
             WHERE device_id = ?1 AND coalesce(card_version, 0) <= ?4
               AND (name IS NOT ?2 OR device_label IS NOT ?3 OR card_version IS NOT ?4
                    OR picture IS NOT ?5 OR picture_type IS NOT ?6)",
            params![device_id, card.name, card.device, card.card_version, bytes, kind],
        )?;
        Ok(n == 1)
    }

    /// A contact's profile picture and its media type.
    pub fn contact_picture(&self, device_id: &str) -> Result<Option<(Vec<u8>, String)>> {
        let row = self
            .conn()
            .query_row(
                "SELECT picture, picture_type FROM contacts WHERE device_id = ?1 AND picture IS NOT NULL",
                params![device_id],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(b, t)| t.map(|t| (b, t))))
    }

    pub fn set_get_files(&self, device_id: &str, on: bool) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE contacts SET get_files = ?2, updated_at = ?3 WHERE device_id = ?1",
            params![device_id, on as i64, now()],
        )?;
        Ok(n == 1)
    }

    pub fn set_nickname(&self, device_id: &str, nickname: Option<&str>) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE contacts SET nickname = ?2, updated_at = ?3 WHERE device_id = ?1",
            params![device_id, nickname, now()],
        )?;
        Ok(n == 1)
    }

    /// The groups of files accepted from a contact, as stored: `documents`, `images`, `code`.
    /// Unknown words are left out.
    pub fn contact_types(&self, device_id: &str) -> Result<Vec<String>> {
        let raw: Option<String> = self
            .conn()
            .query_row("SELECT types FROM contacts WHERE device_id = ?1", [device_id], |r| r.get(0))
            .optional()?;
        Ok(raw.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
    }

    pub fn set_contact_types(&self, device_id: &str, types: &[&str]) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE contacts SET types = ?2, updated_at = ?3 WHERE device_id = ?1",
            params![device_id, serde_json::to_string(types)?, now()],
        )?;
        Ok(n == 1)
    }

    /// The name of the contact's folder in the inbox, fixed at the first fetch.
    pub fn inbox_name(&self, device_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT inbox_name FROM contacts WHERE device_id = ?1", [device_id], |r| r.get(0))
            .optional()?
            .flatten())
    }

    /// Fixes the name of the contact's inbox folder unless it has one. Returns the one that holds.
    pub fn fix_inbox_name(&self, device_id: &str, name: &str) -> Result<Option<String>> {
        self.conn().execute(
            "UPDATE contacts SET inbox_name = ?2 WHERE device_id = ?1 AND inbox_name IS NULL",
            params![device_id, name],
        )?;
        self.inbox_name(device_id)
    }

    /// Deletes a contact and what it could see, so a new link starts with everything hidden.
    pub fn delete_contact(&self, device_id: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM visibility WHERE contact = ?1", [device_id])?;
        // Shared folders in both directions go with the contact: linking again starts over.
        tx.execute("DELETE FROM grants WHERE contact = ?1", [device_id])?;
        tx.execute("DELETE FROM pins WHERE device_id = ?1", [device_id])?;
        tx.execute("DELETE FROM diagnosis WHERE contact = ?1", [device_id])?;
        tx.execute("DELETE FROM settings WHERE key = 'refused_proposal:' || ?1", [device_id])?;
        let n = tx.execute("DELETE FROM contacts WHERE device_id = ?1", [device_id])?;
        tx.commit()?;
        Ok(n == 1)
    }

    /// Our own knocks whose next try is due.
    pub fn due_knocks(&self, now: &str) -> Result<Vec<Contact>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(&format!("SELECT {COLUMNS} FROM contacts WHERE state = 'pending_out' AND next_knock_at <= ?1"))?;
        let rows = stmt.query_map([now], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// When the next of our own knocks is due.
    pub fn next_knock_due(&self) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT min(next_knock_at) FROM contacts WHERE state = 'pending_out'", [], |r| r.get(0))?)
    }

    pub fn reschedule_knock(&self, device_id: &str, next_at: &str, tries: u32, drop_invite: bool) -> Result<()> {
        self.conn().execute(
            "UPDATE contacts SET next_knock_at = ?2, knock_tries = ?3,
                    invite = CASE WHEN ?4 THEN NULL ELSE invite END
             WHERE device_id = ?1 AND state = 'pending_out'",
            params![device_id, next_at, tries, drop_invite],
        )?;
        Ok(())
    }
}

/// The result of looking up a contact by how a person names it.
#[derive(Debug)]
pub enum Lookup {
    Found(Box<Contact>),
    NotFound,
    /// More than one contact fits.
    Ambiguous,
}

impl Store {
    /// Finds a contact by its full device ID, its nickname, its name if unique, or the first
    /// 8 or more characters of its device ID. Letter case is ignored.
    pub fn find_contact(&self, reference: &str) -> Result<Lookup> {
        Ok(find_in(&self.contacts()?, reference))
    }
}

/// [`Store::find_contact`] over a list, for clients that got the list from the API.
pub fn find_in(all: &[Contact], reference: &str) -> Lookup {
    let r = reference.trim().to_lowercase();
    let pick = |matches: Vec<&Contact>| match matches.as_slice() {
        [] => None,
        [one] => Some(Lookup::Found(Box::new((*one).clone()))),
        _ => Some(Lookup::Ambiguous),
    };
    let is = |field: &Option<String>| field.as_deref().is_some_and(|v| v.trim().to_lowercase() == r);
    if r.is_empty() {
        return Lookup::NotFound;
    }
    if let Some(c) = all.iter().find(|c| c.device_id == r) {
        return Lookup::Found(Box::new(c.clone()));
    }
    if let Some(found) = pick(all.iter().filter(|c| is(&c.nickname)).collect()) {
        return found;
    }
    if let Some(found) = pick(all.iter().filter(|c| is(&c.name)).collect()) {
        return found;
    }
    if r.len() >= 8
        && r.bytes().all(|b| b.is_ascii_hexdigit())
        && let Some(found) = pick(all.iter().filter(|c| c.device_id.starts_with(&r)).collect())
    {
        return found;
    }
    Lookup::NotFound
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        (dir, store)
    }

    fn card(name: &str) -> Card {
        Card { name: name.into(), device: "Laptop".into(), card_version: 1 }
    }

    #[test]
    fn knock_in_then_accept() {
        let (_d, s) = store();
        s.add_pending_in("aa", &card("Anna")).unwrap();
        assert!(s.add_pending_in("aa", &card("Anna")).is_err(), "one pending knock per device");
        assert_eq!(s.pending_knocks().unwrap(), 1);
        s.accept("aa", None).unwrap();
        let c = s.contact("aa").unwrap().unwrap();
        assert_eq!(c.state, ContactState::Accepted);
        assert_eq!(c.name.as_deref(), Some("Anna"), "accept without a card keeps the old one");
        assert_eq!(c.linked_via, Some(LinkedVia::Address));
    }

    #[test]
    fn own_knock_lifecycle() {
        let (_d, s) = store();
        s.start_knock("bb", LinkedVia::Invite, Some("secret")).unwrap();
        let c = s.contact("bb").unwrap().unwrap();
        assert_eq!(c.state, ContactState::PendingOut);
        assert_eq!(c.invite.as_deref(), Some("secret"));
        assert_eq!(s.due_knocks(&now()).unwrap().len(), 1);

        s.reschedule_knock("bb", "2999-01-01T00:00:00Z", 3, true).unwrap();
        let c = s.contact("bb").unwrap().unwrap();
        assert_eq!((c.knock_tries, c.invite), (3, None));
        assert!(s.due_knocks(&now()).unwrap().is_empty());
        assert_eq!(s.next_knock_due().unwrap().as_deref(), Some("2999-01-01T00:00:00Z"));

        s.accept("bb", Some(&card("Ben"))).unwrap();
        let c = s.contact("bb").unwrap().unwrap();
        assert_eq!(c.state, ContactState::Accepted);
        assert_eq!(c.display_name(), "Ben");
        assert_eq!(c.next_knock_at, None);
        assert!(s.start_knock("bb", LinkedVia::Address, None).is_err(), "accepted stays accepted");
    }

    #[test]
    fn knocks_not_repeated_for_14_days_are_dropped() {
        let (_d, s) = store();
        for id in ["old", "renewed", "fresh", "friend", "no"] {
            s.add_pending_in(id, &card(id)).unwrap();
        }
        s.accept("friend", None).unwrap();
        s.refuse_contact("no", ContactState::Declined).unwrap();
        s.conn()
            .execute("UPDATE contacts SET last_knock_at = '2026-01-01T00:00:00Z', updated_at = '2026-01-01T00:00:00Z' WHERE device_id != 'fresh'", [])
            .unwrap();
        // Knocking again counts as a new knock.
        s.knocked_again("renewed").unwrap();
        s.knocked_again("friend").unwrap();

        assert_eq!(s.drop_stale_knocks("2026-06-01T00:00:00Z").unwrap(), 1);
        assert!(s.contact("old").unwrap().is_none(), "not repeated: dropped");
        for id in ["renewed", "fresh"] {
            assert_eq!(s.contact(id).unwrap().unwrap().state, ContactState::PendingIn, "{id}");
        }
        assert_eq!(s.contact("friend").unwrap().unwrap().state, ContactState::Accepted, "only knocks are dropped");
        assert_eq!(s.contact("no").unwrap().unwrap().state, ContactState::Declined, "a declined knock stays declined");
        assert_eq!(s.pending_knocks().unwrap(), 2);
    }

    #[test]
    fn blocked_cannot_be_knocked_at() {
        let (_d, s) = store();
        s.add_pending_in("cc", &card("Eve")).unwrap();
        s.refuse_contact("cc", ContactState::Blocked).unwrap();
        assert!(s.start_knock("cc", LinkedVia::Address, None).is_err());
    }

    #[test]
    fn find_by_reference() {
        let (_d, s) = store();
        let ben = "b".repeat(64);
        let ben2 = format!("{}c", "b".repeat(63));
        let anna = "a".repeat(64);
        s.add_pending_in(&ben, &card("Ben")).unwrap();
        s.add_pending_in(&ben2, &card("Ben")).unwrap();
        s.add_pending_in(&anna, &card("Anna")).unwrap();
        let found = |r: &str| match s.find_contact(r).unwrap() {
            Lookup::Found(c) => Some(c.device_id),
            Lookup::NotFound => None,
            Lookup::Ambiguous => Some("ambiguous".into()),
        };
        assert_eq!(found("anna"), Some(anna.clone()));
        assert_eq!(found("Ben").as_deref(), Some("ambiguous"), "two contacts named Ben");
        assert_eq!(found("aaaaaaaa"), Some(anna.clone()));
        assert_eq!(found("aaaaaaa"), None, "7 characters are not enough");
        assert_eq!(found(&"b".repeat(20)).as_deref(), Some("ambiguous"));
        assert_eq!(found(&ben), Some(ben.clone()));
        s.set_nickname(&ben2, Some("Benny")).unwrap();
        assert_eq!(found("benny"), Some(ben2));
        assert_eq!(found(""), None);
    }

    #[test]
    fn two_contacts_of_one_name_are_told_apart_by_their_computer() {
        let (_d, s) = store();
        let of = |label: &str| Card { device: label.into(), ..card("Ben") };
        for (id, label) in [("11", "Laptop"), ("22", "Office"), ("33", "Office")] {
            s.add_pending_in(&id.repeat(8), &of(label)).unwrap();
            s.accept(&id.repeat(8), None).unwrap();
        }
        s.add_pending_in(&"44".repeat(8), &card("Anna")).unwrap();
        let all = s.contacts().unwrap();
        let said = |id: &str| all.iter().find(|c| c.device_id == id.repeat(8)).unwrap().told_apart(&all);
        assert_eq!(said("11"), "Ben · Laptop");
        assert_eq!(said("22"), "Ben · 22222222", "two of the same label too");
        assert_eq!(said("44"), "Anna");
    }

    #[test]
    fn display_name_order() {
        let (_d, s) = store();
        s.add_pending_in("0123456789abcdef", &card("")).unwrap();
        assert_eq!(s.contact("0123456789abcdef").unwrap().unwrap().display_name(), "01234567");
        s.set_card("0123456789abcdef", &card("Anna")).unwrap();
        assert_eq!(s.contact("0123456789abcdef").unwrap().unwrap().display_name(), "Anna");
        s.set_nickname("0123456789abcdef", Some("Mum")).unwrap();
        assert_eq!(s.contact("0123456789abcdef").unwrap().unwrap().display_name(), "Mum");
    }
}
