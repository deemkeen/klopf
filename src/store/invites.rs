//! Invites. Only the hash of a secret is stored.

use anyhow::Result;
use rusqlite::params;

use super::{LinkedVia, Store, contacts::upsert_accepted};
use crate::proto::msg::Card;

/// How the Home page tells one invite from another: the start of its secret's hash.
pub fn invite_key(secret_hash: &str) -> String {
    secret_hash[..16.min(secret_hash.len())].to_owned()
}

/// Where an invite stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteState {
    Open,
    /// Used by this device: linked.
    Used(String),
    /// Three wrong PINs.
    Failed,
    /// A device too old for the PIN check tried it; its person's name.
    Outdated(String),
    Expired,
}

impl Store {
    /// Invites used at or after `since`, newest first: their key and who used them.
    pub fn invites_used_since(&self, since: &str) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT secret_hash, used_by FROM invites
             WHERE used_at IS NOT NULL AND used_at >= ?1 AND used_by IS NOT NULL
             ORDER BY used_at DESC LIMIT 5",
        )?;
        let rows = stmt
            .query_map([since], |r| Ok((invite_key(&r.get::<_, String>(0)?), r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Where the invite with this key stands, for the page that showed it. `None` if no
    /// invite has the key.
    pub fn invite_state(&self, key: &str, now: &str) -> Result<Option<InviteState>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT secret_hash, used_by, failed_at, expires_at, outdated_name FROM invites
             WHERE substr(secret_hash, 1, 16) = ?1",
        )?;
        let rows = stmt
            .query_map([key], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().find(|r| invite_key(&r.0) == key).map(|(_, used_by, failed, expires, outdated)| {
            match (used_by, failed, outdated) {
                (Some(device), _, _) => InviteState::Used(device),
                (None, Some(_), _) => InviteState::Failed,
                (None, None, Some(name)) => InviteState::Outdated(name),
                (None, None, None) if expires.as_str() <= now => InviteState::Expired,
                _ => InviteState::Open,
            }
        }))
    }

    pub fn add_invite(&self, secret_hash: &str, created_at: &str, expires_at: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO invites (secret_hash, created_at, expires_at) VALUES (?1, ?2, ?3)",
            params![secret_hash, created_at, expires_at],
        )?;
        Ok(())
    }

    /// If the invite is known, unused, not expired and needs no PIN: marks it used by `device_id` and stores the
    /// device as an accepted contact, in one transaction. Returns false otherwise.
    pub fn accept_by_invite(&self, secret_hash: &str, device_id: &str, card: &Card, now: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let used = tx.execute(
            "UPDATE invites SET used_at = ?2, used_by = ?3
             WHERE secret_hash = ?1 AND used_at IS NULL AND expires_at > ?2 AND pin IS NULL",
            params![secret_hash, now, device_id],
        )?;
        if used != 1 {
            return Ok(false);
        }
        upsert_accepted(&tx, device_id, Some(card), Some(LinkedVia::Invite))?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ContactState;

    fn card() -> Card {
        Card { name: "Anna".into(), device: "Laptop".into(), card_version: 1 }
    }

    #[test]
    fn invite_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        s.add_invite("fresh", "2026-12-06T10:00:00Z", "2026-12-07T10:00:00Z").unwrap();
        s.add_invite("old", "2026-12-04T10:00:00Z", "2026-12-05T10:00:00Z").unwrap();
        let now = "2026-12-06T12:00:00Z";

        // Unknown.
        assert!(!s.accept_by_invite("nope", "aa", &card(), now).unwrap());
        // Expired.
        assert!(!s.accept_by_invite("old", "aa", &card(), now).unwrap());
        assert!(s.contact("aa").unwrap().is_none(), "a failed invite stores nothing");
        // Fresh: works once.
        assert!(s.accept_by_invite("fresh", "aa", &card(), now).unwrap());
        let c = s.contact("aa").unwrap().unwrap();
        assert_eq!(c.state, ContactState::Accepted);
        assert_eq!(c.linked_via, Some(LinkedVia::Invite));
        // Used.
        assert!(!s.accept_by_invite("fresh", "bb", &card(), now).unwrap());
        assert!(s.contact("bb").unwrap().is_none());
    }
}
