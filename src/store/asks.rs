//! Asks for a folder (SPEC-STAGE2, "Asking for a folder").
//!
//! Outgoing asks travel like messages: `held` until the person sends them if the contact's
//! hold switch is on, then `queued` with a deadline of 24 hours, then `done`, `rejected` or
//! `expired`. Incoming asks are `open` until the person shares a folder (`answered`) or
//! dismisses them.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use super::Store;
use crate::proto::msg::now;

/// At most this many open asks from one contact.
pub const MAX_OPEN_FROM_CONTACT: i64 = 5;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub seq: i64,
    pub id: String,
    /// `in` or `out`.
    pub direction: String,
    pub contact: String,
    pub own_agent: String,
    pub peer_agent: String,
    /// For an incoming ask: text from another device. Shown to the person only, escaped, and
    /// never given to an agent.
    pub note: String,
    pub state: String,
    pub deadline: Option<String>,
    #[serde(skip)]
    pub next_try_at: Option<String>,
    #[serde(skip)]
    pub tries: u32,
    /// Why an outgoing ask was rejected: a code of the other side, or `discarded`.
    pub error: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
}

const COLUMNS: &str = "seq, id, direction, contact, own_agent, peer_agent, note, state, deadline, next_try_at, \
                       tries, error, created_at, decided_at";

fn row(r: &Row<'_>) -> rusqlite::Result<Ask> {
    Ok(Ask {
        seq: r.get(0)?,
        id: r.get(1)?,
        direction: r.get(2)?,
        contact: r.get(3)?,
        own_agent: r.get(4)?,
        peer_agent: r.get(5)?,
        note: r.get(6)?,
        state: r.get(7)?,
        deadline: r.get(8)?,
        next_try_at: r.get(9)?,
        tries: r.get(10)?,
        error: r.get(11)?,
        created_at: r.get(12)?,
        decided_at: r.get(13)?,
    })
}

/// What an incoming ask found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
    New(i64),
    /// The pair of contact and `id` is known: the ask arrived before.
    Known,
    /// An ask between these two agents is open, or five from the contact are.
    Busy,
}

impl Store {
    /// Stores an outgoing ask: `held`, or `queued` until `deadline`.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_ask(
        &self,
        id: &str,
        contact: &str,
        own_agent: &str,
        peer_agent: &str,
        note: &str,
        held: bool,
        deadline: &str,
    ) -> Result<Ask> {
        let now = now();
        let conn = self.conn();
        conn.execute(
            "INSERT INTO asks (id, direction, contact, own_agent, peer_agent, note, state, deadline, next_try_at, created_at)
             VALUES (?1, 'out', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                contact,
                own_agent,
                peer_agent,
                note,
                if held { "held" } else { "queued" },
                (!held).then_some(deadline),
                (!held).then_some(&now),
                now
            ],
        )?;
        let seq = conn.last_insert_rowid();
        Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM asks WHERE seq = ?1"), [seq], row)?)
    }

    pub fn ask(&self, seq: i64) -> Result<Option<Ask>> {
        Ok(self.conn().query_row(&format!("SELECT {COLUMNS} FROM asks WHERE seq = ?1"), [seq], row).optional()?)
    }

    pub fn outgoing_ask(&self, id: &str) -> Result<Option<Ask>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM asks WHERE direction = 'out' AND id = ?1"), [id], row)
            .optional()?)
    }

    /// Asks of one direction, newest first, optionally only in the given states.
    pub fn asks(&self, direction: &str, states: &[&str], limit: u32) -> Result<Vec<Ask>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {COLUMNS} FROM asks WHERE direction = ?1 ORDER BY seq DESC LIMIT ?2"))?;
        let all = stmt.query_map(params![direction, limit], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(all.into_iter().filter(|a| states.is_empty() || states.contains(&a.state.as_str())).collect())
    }

    /// Incoming asks the person has not decided on, oldest first.
    pub fn open_asks(&self) -> Result<Vec<Ask>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM asks WHERE direction = 'in' AND state = 'open'
               AND contact IN (SELECT device_id FROM contacts WHERE state = 'accepted')
             ORDER BY seq"
        ))?;
        Ok(stmt.query_map([], row)?.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Outgoing asks that wait for the person's Send, oldest first.
    pub fn held_asks(&self) -> Result<Vec<Ask>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(&format!("SELECT {COLUMNS} FROM asks WHERE direction = 'out' AND state = 'held' ORDER BY seq"))?;
        Ok(stmt.query_map([], row)?.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Stores an incoming ask after the responder's checks 1 and 2. Check 3 runs here, in the
    /// same transaction as the insert.
    pub fn receive_ask(&self, contact: &str, id: &str, from: &str, to: &str, note: &str) -> Result<Received> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let known = tx
            .query_row(
                "SELECT 1 FROM asks WHERE direction = 'in' AND contact = ?1 AND id = ?2",
                params![contact, id],
                |_| Ok(()),
            )
            .optional()?;
        if known.is_some() {
            return Ok(Received::Known);
        }
        let (between, from_contact): (i64, i64) = tx.query_row(
            "SELECT coalesce(sum(peer_agent = ?2 AND own_agent = ?3), 0), count(*) FROM asks
             WHERE direction = 'in' AND contact = ?1 AND state = 'open'",
            params![contact, from, to],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if between > 0 || from_contact >= MAX_OPEN_FROM_CONTACT {
            return Ok(Received::Busy);
        }
        tx.execute(
            "INSERT INTO asks (id, direction, contact, own_agent, peer_agent, note, state, created_at)
             VALUES (?1, 'in', ?2, ?3, ?4, ?5, 'open', ?6)",
            params![id, contact, to, from, note, now()],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Received::New(seq))
    }

    /// Dismisses an open incoming ask. Returns false if it is not open.
    pub fn dismiss_ask(&self, seq: i64) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE asks SET state = 'dismissed', decided_at = ?2 WHERE seq = ?1 AND direction = 'in' AND state = 'open'",
            params![seq, now()],
        )?;
        Ok(n == 1)
    }

    /// A folder was shared with `contact` by `own_agent` for `peer_agent` (or every agent):
    /// the open asks it answers are answered.
    pub fn answer_asks(&self, contact: &str, own_agent: &str, peer_agent: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE asks SET state = 'answered', decided_at = ?4
             WHERE direction = 'in' AND state = 'open' AND contact = ?1
               AND (own_agent = ?2 OR ?2 = '*') AND (peer_agent = ?3 OR ?3 = '*')",
            params![contact, own_agent, peer_agent, now()],
        )?)
    }

    /// The note with this `id` asks the contact for a folder, from person to person. It
    /// travels as the note it is, so the row is `done` from the start: nothing sends it.
    pub fn note_asks_folder(&self, id: &str, contact: &str) -> Result<()> {
        let now = now();
        self.conn().execute(
            "INSERT OR IGNORE INTO asks (id, direction, contact, own_agent, peer_agent, note, state, created_at, decided_at)
             VALUES (?1, 'out', ?2, ?3, ?3, '', 'done', ?4, ?4)",
            params![id, contact, super::PERSON, now],
        )?;
        Ok(())
    }

    /// The note was refused and never leaves.
    pub fn forget_folder_note(&self, id: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM asks WHERE direction = 'out' AND id = ?1 AND own_agent = ?2",
            params![id, super::PERSON],
        )?;
        Ok(())
    }

    /// Whether [`Store::note_asks_folder`] was said of an outgoing note.
    pub fn is_folder_note(&self, id: &str) -> Result<bool> {
        Ok(self.outgoing_ask(id)?.is_some_and(|a| a.own_agent == super::PERSON))
    }

    /// Send or Discard for a held ask. Send starts its deadline. Returns false if it is not held.
    pub fn decide_held_ask(&self, seq: i64, send: bool, deadline: &str) -> Result<bool> {
        let now = now();
        let n = if send {
            self.conn().execute(
                "UPDATE asks SET state = 'queued', deadline = ?2, next_try_at = ?3, decided_at = ?3
                 WHERE seq = ?1 AND direction = 'out' AND state = 'held'",
                params![seq, deadline, now],
            )?
        } else {
            self.conn().execute(
                "UPDATE asks SET state = 'rejected', error = 'discarded', decided_at = ?2
                 WHERE seq = ?1 AND direction = 'out' AND state = 'held'",
                params![seq, now],
            )?
        };
        Ok(n == 1)
    }

    /// Queued asks whose next try is due, oldest first.
    pub fn due_asks(&self, now: &str) -> Result<Vec<Ask>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM asks WHERE direction = 'out' AND state = 'queued' AND next_try_at <= ?1 ORDER BY seq"
        ))?;
        Ok(stmt.query_map([now], row)?.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn next_ask_event(&self) -> Result<Option<String>> {
        Ok(self.conn().query_row(
            "SELECT min(min(next_try_at, deadline)) FROM asks WHERE direction = 'out' AND state = 'queued'",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn retry_ask(&self, seq: i64, next_try_at: &str, tries: u32) -> Result<()> {
        self.conn().execute(
            "UPDATE asks SET next_try_at = ?2, tries = ?3 WHERE seq = ?1 AND state = 'queued'",
            params![seq, next_try_at, tries],
        )?;
        Ok(())
    }

    /// Moves a queued ask to `done`, `rejected` or `expired`.
    pub fn finish_ask(&self, seq: i64, state: &str, error: Option<&str>) -> Result<()> {
        self.conn().execute(
            "UPDATE asks SET state = ?2, error = ?3, decided_at = ?4, next_try_at = NULL WHERE seq = ?1 AND state = 'queued'",
            params![seq, state, error, now()],
        )?;
        Ok(())
    }

    /// Ends queued asks past their deadline, and held ones created before `held_before`.
    pub fn expire_asks(&self, now: &str, held_before: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE asks SET state = 'expired', decided_at = ?1, next_try_at = NULL
             WHERE direction = 'out' AND ((state = 'queued' AND deadline <= ?1) OR (state = 'held' AND created_at <= ?2))",
            params![now, held_before],
        )?)
    }

    /// Makes every queued ask to a contact due now.
    pub fn retry_asks_now(&self, contact: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE asks SET next_try_at = ?1
             WHERE direction = 'out' AND state = 'queued' AND contact = ?2 AND next_try_at > ?1",
            params![now(), contact],
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn the_responder_checks_open_asks() {
        let (_d, s) = store();
        assert_eq!(s.receive_ask("anna", "a1", "tax", "books", "n").unwrap(), Received::New(1));
        assert_eq!(s.receive_ask("anna", "a1", "tax", "books", "n").unwrap(), Received::Known);
        assert_eq!(s.receive_ask("anna", "a2", "tax", "books", "n").unwrap(), Received::Busy, "same two agents");
        for (i, from) in ["a", "b", "c", "d"].iter().enumerate() {
            assert!(matches!(s.receive_ask("anna", &format!("b{i}"), from, "books", "n").unwrap(), Received::New(_)));
        }
        assert_eq!(s.receive_ask("anna", "c1", "e", "books", "n").unwrap(), Received::Busy, "five from anna");
        assert!(matches!(s.receive_ask("carl", "c1", "e", "books", "n").unwrap(), Received::New(_)));
        assert!(s.dismiss_ask(1).unwrap());
        assert!(!s.dismiss_ask(1).unwrap());
        assert!(matches!(s.receive_ask("anna", "a3", "tax", "books", "n").unwrap(), Received::New(_)));
        assert_eq!(s.answer_asks("anna", "books", "*").unwrap(), 5);
    }

    #[test]
    fn a_held_ask_waits_for_send_or_discard() {
        let (_d, s) = store();
        let a = s.queue_ask("x1", "anna", "books", "tax", "n", true, "2099-01-01T00:00:00Z").unwrap();
        assert_eq!((a.state.as_str(), a.deadline.as_deref()), ("held", None));
        assert!(s.due_asks("2099-01-01T00:00:00Z").unwrap().is_empty());
        assert!(s.decide_held_ask(a.seq, true, "2099-01-02T00:00:00Z").unwrap());
        assert!(!s.decide_held_ask(a.seq, false, "").unwrap());
        assert_eq!(s.due_asks(&now()).unwrap().len(), 1);

        let b = s.queue_ask("x2", "anna", "books", "tax", "n", true, "").unwrap();
        assert!(s.decide_held_ask(b.seq, false, "").unwrap());
        let b = s.ask(b.seq).unwrap().unwrap();
        assert_eq!((b.state.as_str(), b.error.as_deref()), ("rejected", Some("discarded")));

        let c = s.queue_ask("x3", "anna", "books", "tax", "n", true, "").unwrap();
        assert_eq!(s.expire_asks(&now(), "2000-01-01T00:00:00Z").unwrap(), 0);
        assert_eq!(s.expire_asks(&now(), "2999-01-01T00:00:00Z").unwrap(), 1);
        assert_eq!(s.ask(c.seq).unwrap().unwrap().state, "expired");
    }
}
