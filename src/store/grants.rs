//! Grants: folders shared with a contact (`given`) and folders a contact shares with us
//! (`received`). The UI calls a grant a shared folder.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::Store;
use crate::proto::{msg::now, signed::Signed};

/// At most this many active grants to one contact.
pub const MAX_ACTIVE: u64 = 50;
/// At most this many exceptions per grant.
pub const MAX_EXCEPTIONS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantDirection {
    Given,
    Received,
}

impl GrantDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            GrantDirection::Given => "given",
            GrantDirection::Received => "received",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantState {
    Active,
    Revoked,
    Expired,
}

impl GrantState {
    pub fn as_str(self) -> &'static str {
        match self {
            GrantState::Active => "active",
            GrantState::Revoked => "revoked",
            GrantState::Expired => "expired",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "active" => GrantState::Active,
            "expired" => GrantState::Expired,
            _ => GrantState::Revoked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionMode {
    /// "Ask me first": names are listed, reading needs the person's click.
    Ask,
    /// "Not shared": as if it did not exist.
    Hide,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exception {
    pub path: String,
    pub mode: ExceptionMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub direction: GrantDirection,
    /// The contact's device ID.
    pub contact: String,
    pub id: String,
    pub version: u64,
    /// Our agent. For a received grant for all our agents, `*`.
    pub own_agent: String,
    /// The contact's agent, or `*` for all of them.
    pub peer_agent: String,
    pub label: String,
    /// The absolute local folder. Only for given grants, and never sent to another device.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Only for given grants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exceptions: Option<Vec<Exception>>,
    pub expires_at: Option<String>,
    pub state: GrantState,
    /// Whether an "Ask me first" exception exists, as the body says.
    pub asks_first: bool,
    /// The signed body as it was sent or received.
    #[serde(skip)]
    pub signed: Signed,
    pub created_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
}

pub(super) const COLUMNS: &str = "direction, contact, id, version, own_agent, peer_agent, label, path, exceptions, expires_at, \
                       state, body, sig, created_at, updated_at, ended_at";

pub(super) fn row(r: &Row<'_>) -> rusqlite::Result<Grant> {
    let direction = match r.get::<_, String>(0)?.as_str() {
        "given" => GrantDirection::Given,
        _ => GrantDirection::Received,
    };
    let exceptions: Option<String> = r.get(8)?;
    let exceptions: Option<Vec<Exception>> = exceptions.and_then(|e| serde_json::from_str(&e).ok());
    let signed = Signed { body: r.get(11)?, sig: r.get(12)? };
    let asks_first = match &exceptions {
        Some(list) => list.iter().any(|e| e.mode == ExceptionMode::Ask),
        None => asks_first_of(&signed),
    };
    Ok(Grant {
        direction,
        contact: r.get(1)?,
        id: r.get(2)?,
        version: r.get::<_, i64>(3)? as u64,
        own_agent: r.get(4)?,
        peer_agent: r.get(5)?,
        label: r.get(6)?,
        path: r.get(7)?,
        exceptions,
        expires_at: r.get(9)?,
        state: GrantState::parse(&r.get::<_, String>(10)?),
        signed,
        asks_first,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
        ended_at: r.get(15)?,
    })
}

/// `asksFirst` from a stored body. Received bodies passed their checks when they were stored.
fn asks_first_of(signed: &Signed) -> bool {
    data_encoding::BASE64
        .decode(signed.body.as_bytes())
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("asksFirst").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// A given grant, before it is stored.
pub struct NewGrant<'a> {
    pub contact: &'a str,
    pub id: &'a str,
    pub own_agent: &'a str,
    pub peer_agent: &'a str,
    pub label: &'a str,
    pub path: &'a str,
    pub exceptions: &'a [Exception],
    pub expires_at: Option<&'a str>,
    pub signed: &'a Signed,
}

/// What became of a grant we received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Received {
    /// New, or a higher version than the stored one.
    Stored,
    /// The stored version is the same or higher: nothing changed.
    Stale,
}

/// The fields of a received grant, from its checked body.
pub struct ReceivedGrant<'a> {
    pub contact: &'a str,
    pub id: &'a str,
    pub version: u64,
    pub own_agent: &'a str,
    pub peer_agent: &'a str,
    pub label: &'a str,
    pub expires_at: Option<&'a str>,
    pub signed: &'a Signed,
}

impl Store {
    /// Stores a new given grant. `Ok(false)` if the label is taken by another active grant of
    /// the same own agent to the same contact.
    pub fn insert_given_grant(&self, g: &NewGrant<'_>) -> Result<bool> {
        let now = now();
        let exceptions = serde_json::to_string(g.exceptions)?;
        let r = self.conn().execute(
            "INSERT INTO grants (direction, contact, id, version, own_agent, peer_agent, label, path, exceptions,
                                 expires_at, state, body, sig, created_at, updated_at)
             VALUES ('given', ?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, ?8, 'active', ?9, ?10, ?11, ?11)",
            params![
                g.contact,
                g.id,
                g.own_agent,
                g.peer_agent,
                g.label,
                g.path,
                exceptions,
                g.expires_at,
                g.signed.body,
                g.signed.sig,
                now
            ],
        );
        match r {
            Ok(_) => Ok(true),
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Writes a new version of a given grant: end date, exceptions, state and the signed body.
    /// `Ok(false)` if an active grant with the same label exists, when this one becomes active.
    pub fn update_given_grant(
        &self,
        id: &str,
        version: u64,
        exceptions: &[Exception],
        expires_at: Option<&str>,
        state: GrantState,
        signed: &Signed,
    ) -> Result<bool> {
        let now = now();
        let ended = if state == GrantState::Active { None } else { Some(now.as_str()) };
        let r = self.conn().execute(
            "UPDATE grants SET version = ?2, exceptions = ?3, expires_at = ?4, state = ?5, body = ?6, sig = ?7,
                    updated_at = ?8, ended_at = CASE WHEN ?5 = 'active' THEN NULL ELSE coalesce(ended_at, ?9) END
             WHERE direction = 'given' AND id = ?1",
            params![
                id,
                version as i64,
                serde_json::to_string(exceptions)?,
                expires_at,
                state.as_str(),
                signed.body,
                signed.sig,
                now,
                ended
            ],
        );
        match r {
            Ok(_) => Ok(true),
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// A given grant by its ID. Our own IDs are unique.
    pub fn given_grant(&self, id: &str) -> Result<Option<Grant>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM grants WHERE direction = 'given' AND id = ?1"), [id], row)
            .optional()?)
    }

    pub fn received_grant(&self, contact: &str, id: &str) -> Result<Option<Grant>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLUMNS} FROM grants WHERE direction = 'received' AND contact = ?1 AND id = ?2"),
                [contact, id],
                row,
            )
            .optional()?)
    }

    /// Grants in one direction, for one contact or all, newest first.
    pub fn grants(&self, direction: GrantDirection, contact: Option<&str>) -> Result<Vec<Grant>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM grants WHERE direction = ?1 AND (?2 IS NULL OR contact = ?2)
             ORDER BY state = 'active' DESC, label, created_at DESC"
        ))?;
        let rows = stmt.query_map(params![direction.as_str(), contact], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The active grants given to a contact.
    pub fn active_given_grants(&self, contact: &str) -> Result<Vec<Grant>> {
        Ok(self
            .grants(GrantDirection::Given, Some(contact))?
            .into_iter()
            .filter(|g| g.state == GrantState::Active)
            .collect())
    }

    /// Active given grants that end at or before `by`, unless the person clicked "Let it end"
    /// for that end date. Soonest first.
    pub fn ending_given_grants(&self, by: &str) -> Result<Vec<Grant>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM grants
             WHERE direction = 'given' AND state = 'active' AND expires_at IS NOT NULL AND expires_at <= ?1
               AND (reminder_dismissed IS NULL OR reminder_dismissed != expires_at)
               AND contact IN (SELECT device_id FROM contacts WHERE state = 'accepted')
             ORDER BY expires_at"
        ))?;
        Ok(stmt.query_map([by], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// "Let it end": the reminder for the grant's current end date goes away.
    pub fn dismiss_reminder(&self, id: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE grants SET reminder_dismissed = expires_at WHERE direction = 'given' AND id = ?1 AND state = 'active'",
            [id],
        )?;
        Ok(n == 1)
    }

    pub fn count_active_given(&self, contact: &str) -> Result<u64> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM grants WHERE direction = 'given' AND contact = ?1 AND state = 'active'",
            [contact],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    /// How many folders each own agent shares, counting active grants.
    pub fn active_given_per_agent(&self) -> Result<Vec<(String, u64)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT own_agent, COUNT(*) FROM grants WHERE direction = 'given' AND state = 'active' GROUP BY own_agent",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Given grants whose end has passed by `now`, moved to `expired`, with a raised version.
    /// Returns them as they were, so the caller can sign the new version and tell the grantee.
    pub fn due_given_grants(&self, now: &str) -> Result<Vec<Grant>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM grants WHERE direction = 'given' AND state = 'active'
             AND expires_at IS NOT NULL AND expires_at <= ?1"
        ))?;
        let rows = stmt.query_map([now], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Stores a received grant whose checks 1 to 3 passed. Check 4: only a higher version
    /// changes anything.
    pub fn store_received_grant(&self, g: &ReceivedGrant<'_>) -> Result<Received> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let stored: Option<i64> = tx
            .query_row(
                "SELECT version FROM grants WHERE direction = 'received' AND contact = ?1 AND id = ?2",
                [g.contact, g.id],
                |r| r.get(0),
            )
            .optional()?;
        if stored.is_some_and(|v| v as u64 >= g.version) {
            return Ok(Received::Stale);
        }
        let now = now();
        // A share that ended took its ticks along, also when it comes back.
        tx.execute(
            "DELETE FROM app_folders WHERE contact = ?1 AND grant_id = ?2 AND EXISTS (
                 SELECT 1 FROM grants WHERE direction = 'received' AND contact = ?1 AND id = ?2
                    AND (state != 'active' OR julianday(expires_at) <= julianday(?3)))",
            params![g.contact, g.id, now],
        )?;
        tx.execute(
            "INSERT INTO grants (direction, contact, id, version, own_agent, peer_agent, label, expires_at, state,
                                 body, sig, created_at, updated_at)
             VALUES ('received', ?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', ?8, ?9, ?10, ?10)
             ON CONFLICT (direction, contact, id) DO UPDATE SET
                version = excluded.version, own_agent = excluded.own_agent, peer_agent = excluded.peer_agent,
                label = excluded.label, expires_at = excluded.expires_at, state = 'active', body = excluded.body,
                sig = excluded.sig, updated_at = excluded.updated_at, ended_at = NULL",
            params![
                g.contact,
                g.id,
                g.version as i64,
                g.own_agent,
                g.peer_agent,
                g.label,
                g.expires_at,
                g.signed.body,
                g.signed.sig,
                now
            ],
        )?;
        tx.commit()?;
        Ok(Received::Stored)
    }

    /// Marks a received grant as revoked, if `version` is not older than the stored one.
    /// Returns whether something changed.
    pub fn revoke_received_grant(&self, contact: &str, id: &str, version: u64) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE grants SET state = 'revoked', version = ?3, updated_at = ?4, ended_at = ?4
             WHERE direction = 'received' AND contact = ?1 AND id = ?2 AND state = 'active' AND version <= ?3",
            params![contact, id, version as i64, now()],
        )?;
        Ok(n > 0)
    }

    /// After a full `grants` answer: every active received grant of the contact that is not
    /// in `active_ids` is revoked. Returns how many changed.
    pub fn revoke_received_missing(&self, contact: &str, active_ids: &[&str]) -> Result<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids: Vec<String> = {
            let mut stmt =
                tx.prepare("SELECT id FROM grants WHERE direction = 'received' AND contact = ?1 AND state = 'active'")?;
            stmt.query_map([contact], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let now = now();
        let mut changed = 0;
        for id in ids.iter().filter(|id| !active_ids.contains(&id.as_str())) {
            changed += tx.execute(
                "UPDATE grants SET state = 'revoked', updated_at = ?3, ended_at = ?3
                 WHERE direction = 'received' AND contact = ?1 AND id = ?2",
                params![contact, id, now],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Forgets every grant with a contact, in both directions. For a removed contact.
    pub fn delete_grants_of(&self, contact: &str) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM grants WHERE contact = ?1", [contact])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        (dir, s)
    }

    fn signed(n: u8) -> Signed {
        Signed { body: format!("body{n}"), sig: format!("sig{n}") }
    }

    fn given<'a>(id: &'a str, label: &'a str, s: &'a Signed, ex: &'a [Exception]) -> NewGrant<'a> {
        NewGrant {
            contact: "anna",
            id,
            own_agent: "books",
            peer_agent: "tax",
            label,
            path: "/Users/ben/Receipts",
            exceptions: ex,
            expires_at: Some("2027-01-06T22:59:59Z"),
            signed: s,
        }
    }

    #[test]
    fn a_given_grant_round_trips() {
        let (_d, s) = store();
        let sig = signed(1);
        let ex = [Exception { path: "private".into(), mode: ExceptionMode::Ask }];
        assert!(s.insert_given_grant(&given("g-1", "receipts", &sig, &ex)).unwrap());
        let g = s.given_grant("g-1").unwrap().unwrap();
        assert_eq!((g.version, g.state, g.label.as_str()), (1, GrantState::Active, "receipts"));
        assert_eq!(g.exceptions.as_deref(), Some(&ex[..]));
        assert!(g.asks_first);
        assert_eq!(g.path.as_deref(), Some("/Users/ben/Receipts"));
        assert_eq!(s.count_active_given("anna").unwrap(), 1);
        assert_eq!(s.active_given_per_agent().unwrap(), [("books".to_owned(), 1)]);
    }

    #[test]
    fn a_label_is_unique_among_active_grants() {
        let (_d, s) = store();
        let sig = signed(1);
        assert!(s.insert_given_grant(&given("g-1", "receipts", &sig, &[])).unwrap());
        assert!(!s.insert_given_grant(&given("g-2", "receipts", &sig, &[])).unwrap());
        // Ended, the label is free again, and the old one cannot come back while it is taken.
        assert!(s.update_given_grant("g-1", 2, &[], None, GrantState::Revoked, &signed(2)).unwrap());
        assert!(s.insert_given_grant(&given("g-2", "receipts", &sig, &[])).unwrap());
        assert!(!s.update_given_grant("g-1", 3, &[], None, GrantState::Active, &signed(3)).unwrap());
        assert_eq!(s.given_grant("g-1").unwrap().unwrap().state, GrantState::Revoked);
    }

    #[test]
    fn ending_and_coming_back() {
        let (_d, s) = store();
        s.insert_given_grant(&given("g-1", "receipts", &signed(1), &[])).unwrap();
        s.update_given_grant("g-1", 2, &[], Some("2026-01-01T00:00:00Z"), GrantState::Expired, &signed(2)).unwrap();
        let g = s.given_grant("g-1").unwrap().unwrap();
        assert_eq!((g.version, g.state), (2, GrantState::Expired));
        assert!(g.ended_at.is_some());
        assert_eq!(s.count_active_given("anna").unwrap(), 0);
        s.update_given_grant("g-1", 3, &[], None, GrantState::Active, &signed(3)).unwrap();
        let g = s.given_grant("g-1").unwrap().unwrap();
        assert_eq!((g.version, g.state, g.ended_at, g.expires_at), (3, GrantState::Active, None, None));
        assert_eq!(g.signed, signed(3));
    }

    #[test]
    fn due_grants_are_found_by_time() {
        let (_d, s) = store();
        s.insert_given_grant(&given("g-1", "a", &signed(1), &[])).unwrap();
        let one = signed(1);
        let mut no_end = given("g-2", "b", &one, &[]);
        no_end.expires_at = None;
        s.insert_given_grant(&no_end).unwrap();
        assert!(s.due_given_grants("2027-01-06T22:59:58Z").unwrap().is_empty());
        let due = s.due_given_grants("2027-01-06T22:59:59Z").unwrap();
        assert_eq!(due.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["g-1"]);
    }

    fn received<'a>(id: &'a str, version: u64, s: &'a Signed) -> ReceivedGrant<'a> {
        ReceivedGrant {
            contact: "ben",
            id,
            version,
            own_agent: "tax",
            peer_agent: "books",
            label: "receipts",
            expires_at: None,
            signed: s,
        }
    }

    #[test]
    fn a_received_grant_needs_a_higher_version() {
        let (_d, s) = store();
        assert_eq!(s.store_received_grant(&received("g-1", 2, &signed(2))).unwrap(), Received::Stored);
        assert_eq!(s.store_received_grant(&received("g-1", 2, &signed(9))).unwrap(), Received::Stale);
        assert_eq!(s.store_received_grant(&received("g-1", 1, &signed(9))).unwrap(), Received::Stale);
        assert_eq!(s.received_grant("ben", "g-1").unwrap().unwrap().signed, signed(2));
        assert_eq!(s.store_received_grant(&received("g-1", 3, &signed(3))).unwrap(), Received::Stored);
        assert_eq!(s.received_grant("ben", "g-1").unwrap().unwrap().version, 3);
        // Another contact may use the same ID.
        let one = signed(1);
        let mut other = received("g-1", 1, &one);
        other.contact = "carl";
        assert_eq!(s.store_received_grant(&other).unwrap(), Received::Stored);
    }

    #[test]
    fn revoking_a_received_grant() {
        let (_d, s) = store();
        s.store_received_grant(&received("g-1", 2, &signed(2))).unwrap();
        // An older revoke does nothing.
        assert!(!s.revoke_received_grant("ben", "g-1", 1).unwrap());
        assert!(s.revoke_received_grant("ben", "g-1", 3).unwrap());
        assert_eq!(s.received_grant("ben", "g-1").unwrap().unwrap().state, GrantState::Revoked);
        // A newer offer makes it active again.
        assert_eq!(s.store_received_grant(&received("g-1", 4, &signed(4))).unwrap(), Received::Stored);
        assert_eq!(s.received_grant("ben", "g-1").unwrap().unwrap().state, GrantState::Active);
    }

    #[test]
    fn a_full_answer_revokes_what_is_missing() {
        let (_d, s) = store();
        for id in ["g-1", "g-2", "g-3"] {
            s.store_received_grant(&received(id, 1, &signed(1))).unwrap();
        }
        assert_eq!(s.revoke_received_missing("ben", &["g-2"]).unwrap(), 2);
        let states: Vec<_> =
            ["g-1", "g-2", "g-3"].iter().map(|id| s.received_grant("ben", id).unwrap().unwrap().state).collect();
        assert_eq!(states, [GrantState::Revoked, GrantState::Active, GrantState::Revoked]);
        assert_eq!(s.delete_grants_of("ben").unwrap(), 3);
    }
}
