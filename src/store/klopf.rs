//! Klopf's own conversation (SPEC-UI, U2): what belongs to no contact. The daily summary,
//! and what the person answered to a knock, a PIN check or a share that ends.
//!
//! A row is what Klopf said, with the label of the button the person pressed before it.
//! Knocks, PIN offers and ending shares that wait are not rows: they come from the contacts
//! and the shares as they are now.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use super::Store;
use crate::proto::msg::now;

/// The kinds of a row.
pub mod kind {
    /// The daily summary; `day` is the local date it was made for.
    pub const SUMMARY: &str = "summary";
    /// "Open the door".
    pub const OPENED: &str = "opened";
    /// "Not now" to a knock.
    pub const KNOCK_LATER: &str = "knock_later";
    /// "Block" to a knock.
    pub const BLOCKED: &str = "blocked";
    /// "Check with a PIN" after opening the door.
    pub const PIN_SHOWN: &str = "pin_shown";
    /// "Later" to the PIN check.
    pub const PIN_LATER: &str = "pin_later";
    /// "30 more days" for a share that ends.
    pub const EXTENDED: &str = "extended";
    /// "Let it end".
    pub const LET_END: &str = "let_end";
}

/// One thing Klopf said in its own conversation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KlopfMessage {
    pub seq: i64,
    pub at: String,
    pub kind: String,
    /// The contact it is about, if any.
    pub contact: Option<String>,
    /// The label of the button the person pressed, shown as their bubble before it.
    pub label: Option<String>,
    /// What was asked, for the record: "Someone knocks. They call themselves …".
    pub about: Option<String>,
    /// What Klopf said, one sentence per line.
    pub body: String,
}

impl KlopfMessage {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            seq: r.get(0)?,
            at: r.get(1)?,
            kind: r.get(2)?,
            contact: r.get(3)?,
            label: r.get(4)?,
            about: r.get(5)?,
            body: r.get(6)?,
        })
    }
}

const COLUMNS: &str = "seq, at, kind, contact, label, about, body";

impl Store {
    /// Stores what Klopf answered to a button.
    pub fn add_klopf_message(
        &self,
        kind: &str,
        contact: Option<&str>,
        label: Option<&str>,
        about: Option<&str>,
        body: &str,
    ) -> Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO klopf_messages (at, kind, contact, label, about, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now(), kind, contact, label, about, body],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Stores the daily summary for a local date, once. Returns whether it is new.
    pub fn add_summary(&self, day: &str, body: &str) -> Result<bool> {
        let n = self.conn().execute(
            "INSERT OR IGNORE INTO klopf_messages (at, kind, body, day) VALUES (?1, ?2, ?3, ?4)",
            params![now(), kind::SUMMARY, body, day],
        )?;
        Ok(n == 1)
    }

    /// Whether the summary for a local date exists.
    pub fn has_summary(&self, day: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row("SELECT 1 FROM klopf_messages WHERE day = ?1", [day], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Klopf's messages since a time, oldest first.
    pub fn klopf_messages(&self, since: &str) -> Result<Vec<KlopfMessage>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {COLUMNS} FROM klopf_messages WHERE at >= ?1 ORDER BY at, seq"))?;
        let rows = stmt.query_map([since], KlopfMessage::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The calls that finished between two times, for the daily summary: the contact, the
    /// tool and the answer.
    pub fn calls_finished_between(&self, from: &str, to: &str) -> Result<Vec<(String, String, Option<String>)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT contact, op, answer FROM task_calls WHERE state = 'done' AND finished_at >= ?1 AND finished_at < ?2
             ORDER BY finished_at",
        )?;
        let rows = stmt.query_map([from, to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest message about a contact, of one of these kinds.
    pub fn last_klopf_message(&self, contact: &str, kinds: &[&str]) -> Result<Option<KlopfMessage>> {
        let conn = self.conn();
        let marks = vec!["?"; kinds.len()].join(", ");
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM klopf_messages WHERE contact = ? AND kind IN ({marks}) ORDER BY at DESC, seq DESC LIMIT 1"
        ))?;
        let mut values: Vec<&dyn rusqlite::ToSql> = vec![&contact];
        for k in kinds {
            values.push(k);
        }
        Ok(stmt.query_row(values.as_slice(), KlopfMessage::from_row).optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_is_stored_once_a_day_and_the_last_answer_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        assert!(s.add_summary("2026-12-11", "Nobody worked on this computer yesterday.").unwrap());
        assert!(!s.add_summary("2026-12-11", "again").unwrap());
        assert!(s.has_summary("2026-12-11").unwrap() && !s.has_summary("2026-12-12").unwrap());
        s.add_klopf_message(kind::OPENED, Some("dana"), Some("Open the door"), Some("Someone knocks."), "Linked.")
            .unwrap();
        s.add_klopf_message(kind::PIN_LATER, Some("dana"), Some("Later"), None, "Later.").unwrap();
        let last = s.last_klopf_message("dana", &[kind::OPENED, kind::PIN_LATER, kind::PIN_SHOWN]).unwrap().unwrap();
        assert_eq!(last.kind, kind::PIN_LATER);
        assert!(s.last_klopf_message("ben", &[kind::OPENED]).unwrap().is_none());
        let all = s.klopf_messages("2000-01-01T00:00:00Z").unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].kind, kind::SUMMARY);
    }
}
