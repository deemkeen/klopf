//! Fetches: files an own agent asked for from a folder a contact shares (SPEC-STAGE2, "A fetch
//! from start to end").

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use super::Store;
use crate::proto::msg::now;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchState {
    Working,
    NeedsApproval,
    Done,
    Rejected,
    Expired,
}

impl FetchState {
    pub fn as_str(self) -> &'static str {
        match self {
            FetchState::Working => "working",
            FetchState::NeedsApproval => "needs_approval",
            FetchState::Done => "done",
            FetchState::Rejected => "rejected",
            FetchState::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> FetchState {
        match s {
            "needs_approval" => FetchState::NeedsApproval,
            "done" => FetchState::Done,
            "rejected" => FetchState::Rejected,
            "expired" => FetchState::Expired,
            _ => FetchState::Working,
        }
    }

    /// Whether nothing more happens to the fetch.
    pub fn is_final(self) -> bool {
        matches!(self, FetchState::Done | FetchState::Rejected | FetchState::Expired)
    }
}

/// While a fetch is open, `error` holds `changed:<id>` once the serving side said `changed` and
/// the fetch started again with that new request `id`. A second `changed` ends it. The fetch
/// keeps its first `id`, the one the agent holds.
pub const CHANGED_PREFIX: &str = "changed:";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fetch {
    pub seq: i64,
    pub id: String,
    /// The contact's device ID.
    pub contact: String,
    pub own_agent: String,
    pub grant_id: String,
    /// The path inside the shared folder.
    pub path: String,
    pub state: FetchState,
    pub error: Option<String>,
    pub local_path: Option<String>,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub deadline: String,
    pub next_try_at: Option<String>,
    pub tries: u32,
    pub created_at: String,
    pub done_at: Option<String>,
}

impl Fetch {
    /// The `id` of the request on the wire: the fetch's own, or the new one after `changed`.
    pub fn wire_id(&self) -> &str {
        self.restarted().unwrap_or(&self.id)
    }

    /// The new request `id`, if the fetch started again after `changed`.
    pub fn restarted(&self) -> Option<&str> {
        if self.state.is_final() { None } else { self.error.as_deref()?.strip_prefix(CHANGED_PREFIX) }
    }

    /// The code a fetch ended with. Nothing while it is open.
    pub fn code(&self) -> Option<&str> {
        if self.state.is_final() { self.error.as_deref() } else { None }
    }
}

pub(super) const COLUMNS: &str = "seq, id, contact, own_agent, grant_id, path, state, error, local_path, size, sha256, \
                       deadline, next_try_at, tries, created_at, done_at";

pub(super) fn row(r: &Row) -> rusqlite::Result<Fetch> {
    let state: String = r.get(6)?;
    let size: Option<i64> = r.get(9)?;
    Ok(Fetch {
        seq: r.get(0)?,
        id: r.get(1)?,
        contact: r.get(2)?,
        own_agent: r.get(3)?,
        grant_id: r.get(4)?,
        path: r.get(5)?,
        state: FetchState::parse(&state),
        error: r.get(7)?,
        local_path: r.get(8)?,
        size: size.map(|s| s.max(0) as u64),
        sha256: r.get(10)?,
        deadline: r.get(11)?,
        next_try_at: r.get(12)?,
        tries: r.get(13)?,
        created_at: r.get(14)?,
        done_at: r.get(15)?,
    })
}

/// What ends a fetch.
#[derive(Debug, Clone, Default)]
pub struct FetchEnd<'a> {
    pub error: Option<&'a str>,
    pub local_path: Option<&'a str>,
    pub size: Option<u64>,
    pub sha256: Option<&'a str>,
}

impl Store {
    /// Stores a new fetch in state `working`, due now.
    pub fn insert_fetch(
        &self,
        id: &str,
        contact: &str,
        own_agent: &str,
        grant_id: &str,
        path: &str,
        deadline: &str,
    ) -> Result<Fetch> {
        let now = now();
        let conn = self.conn();
        conn.execute(
            "INSERT INTO fetches (id, contact, own_agent, grant_id, path, state, deadline, next_try_at, tries, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'working', ?6, ?7, 0, ?7)",
            params![id, contact, own_agent, grant_id, path, deadline, now],
        )?;
        let seq = conn.last_insert_rowid();
        Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM fetches WHERE seq = ?1"), [seq], row)?)
    }

    /// How many fetches from a contact are still on their way.
    pub fn open_fetches(&self, contact: &str) -> Result<usize> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM fetches WHERE contact = ?1 AND state IN ('working', 'needs_approval')",
            [contact],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    pub fn fetch_by_seq(&self, seq: i64) -> Result<Option<Fetch>> {
        Ok(self.conn().query_row(&format!("SELECT {COLUMNS} FROM fetches WHERE seq = ?1"), [seq], row).optional()?)
    }

    pub fn fetch_by_id(&self, id: &str) -> Result<Option<Fetch>> {
        Ok(self.conn().query_row(&format!("SELECT {COLUMNS} FROM fetches WHERE id = ?1"), [id], row).optional()?)
    }

    /// Fetches that are not final and due by `now`.
    pub fn due_fetches(&self, now: &str) -> Result<Vec<Fetch>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM fetches
             WHERE state IN ('working', 'needs_approval') AND (next_try_at IS NULL OR next_try_at <= ?1)
             ORDER BY seq"
        ))?;
        Ok(stmt.query_map([now], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The next time a fetch is due or ends, if any is open.
    pub fn next_fetch_event(&self) -> Result<Option<String>> {
        Ok(self.conn().query_row(
            "SELECT min(min(coalesce(next_try_at, deadline), deadline)) FROM fetches
             WHERE state IN ('working', 'needs_approval')",
            [],
            |r| r.get(0),
        )?)
    }

    /// Ends the open fetches whose deadline has passed. Returns how many.
    pub fn expire_fetches(&self, now: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE fetches SET state = 'expired', next_try_at = NULL, done_at = ?1
             WHERE state IN ('working', 'needs_approval') AND deadline <= ?1",
            [now],
        )?)
    }

    /// Schedules the next attempt of an open fetch, in `state`.
    pub fn retry_fetch(&self, seq: i64, state: FetchState, next_try_at: &str, tries: u32) -> Result<()> {
        self.conn().execute(
            "UPDATE fetches SET state = ?2, next_try_at = ?3, tries = ?4
             WHERE seq = ?1 AND state IN ('working', 'needs_approval')",
            params![seq, state.as_str(), next_try_at, tries],
        )?;
        Ok(())
    }

    /// Gives an open fetch a new request `id` after `changed`, due now.
    pub fn restart_fetch(&self, seq: i64, new_id: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE fetches SET state = 'working', error = ?2, next_try_at = ?3
             WHERE seq = ?1 AND state IN ('working', 'needs_approval')",
            params![seq, format!("{CHANGED_PREFIX}{new_id}"), now()],
        )?;
        Ok(())
    }

    /// Ends an open fetch. Returns false if it had ended already.
    pub fn finish_fetch(&self, seq: i64, state: FetchState, end: &FetchEnd<'_>) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE fetches SET state = ?2, error = ?3, local_path = ?4, size = ?5, sha256 = ?6,
                                next_try_at = NULL, done_at = ?7
             WHERE seq = ?1 AND state IN ('working', 'needs_approval')",
            params![seq, state.as_str(), end.error, end.local_path, end.size.map(|s| s as i64), end.sha256, now()],
        )?;
        Ok(n == 1)
    }

    /// The newest fetches, of one contact or of all, newest first.
    pub fn fetches(&self, contact: Option<&str>, limit: u32) -> Result<Vec<Fetch>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM fetches WHERE ?1 IS NULL OR contact = ?1 ORDER BY seq DESC LIMIT ?2"
        ))?;
        Ok(stmt.query_map(params![contact, limit], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Makes every open fetch due now, for a daemon that just started.
    pub fn wake_fetches(&self) -> Result<usize> {
        Ok(self
            .conn()
            .execute("UPDATE fetches SET next_try_at = ?1 WHERE state IN ('working', 'needs_approval')", [now()])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("s.sqlite")).unwrap();
        (dir, s)
    }

    #[test]
    fn a_fetch_moves_through_its_states() {
        let (_d, s) = store();
        let f = s.insert_fetch("01A", "dev", "tax", "g-1", "a.pdf", "2099-01-01T00:00:00Z").unwrap();
        assert_eq!(f.state, FetchState::Working);
        assert_eq!(s.due_fetches(&now()).unwrap().len(), 1);
        s.retry_fetch(f.seq, FetchState::NeedsApproval, "2098-01-01T00:00:00Z", 1).unwrap();
        assert!(s.due_fetches(&now()).unwrap().is_empty());
        assert_eq!(s.next_fetch_event().unwrap().as_deref(), Some("2098-01-01T00:00:00Z"));
        s.restart_fetch(f.seq, "01B").unwrap();
        let f2 = s.fetch_by_seq(f.seq).unwrap().unwrap();
        assert_eq!((f2.id.as_str(), f2.wire_id(), f2.code(), f2.state), ("01A", "01B", None, FetchState::Working));
        let end = FetchEnd { local_path: Some("/x/a.pdf"), size: Some(3), sha256: Some("ab"), ..Default::default() };
        assert!(s.finish_fetch(f.seq, FetchState::Done, &end).unwrap());
        assert!(!s.finish_fetch(f.seq, FetchState::Rejected, &FetchEnd::default()).unwrap(), "final stays final");
        let done = s.fetch_by_id("01A").unwrap().unwrap();
        assert_eq!(
            (done.state, done.size, done.error.as_deref(), done.wire_id()),
            (FetchState::Done, Some(3), None, "01A")
        );
        assert_eq!(s.next_fetch_event().unwrap(), None);
    }

    #[test]
    fn a_fetch_past_its_deadline_expires() {
        let (_d, s) = store();
        s.insert_fetch("01A", "dev", "tax", "g-1", "a.pdf", "2000-01-01T00:00:00Z").unwrap();
        s.insert_fetch("01B", "dev", "tax", "g-1", "b.pdf", "2099-01-01T00:00:00Z").unwrap();
        assert_eq!(s.expire_fetches(&now()).unwrap(), 1);
        assert_eq!(s.fetch_by_id("01A").unwrap().unwrap().state, FetchState::Expired);
        assert_eq!(s.fetches(Some("dev"), 10).unwrap().len(), 2);
    }
}
