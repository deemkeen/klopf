//! The runs of an AI program that wrote things to do for the person (SPEC-WRITE, "Data
//! model"). A row says when, which program, for which contact and how it ended. It holds
//! neither the person's words nor what the program wrote.

use anyhow::Result;
use rusqlite::params;

use super::Store;
use crate::proto::msg::now;

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteResult {
    /// Its things went into the draft.
    Ok,
    /// It ended well, and what it printed did not pass the checks.
    BadAnswer,
    /// It ended with another exit code than 0.
    Failed,
    Timeout,
    /// The person stopped it, or the daemon stopped while it ran.
    Stopped,
    NotStarted,
}

impl WriteResult {
    pub fn as_str(self) -> &'static str {
        match self {
            WriteResult::Ok => "ok",
            WriteResult::BadAnswer => "bad_answer",
            WriteResult::Failed => "failed",
            WriteResult::Timeout => "timeout",
            WriteResult::Stopped => "stopped",
            WriteResult::NotStarted => "not_started",
        }
    }
}

/// One row of `writes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRun {
    pub seq: i64,
    pub contact: String,
    /// `claude`, `opencode` or `codex`.
    pub program: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub exit_code: Option<i32>,
    /// How many things went into the draft.
    pub things: u32,
    pub result: Option<String>,
}

impl Store {
    /// Records the start of a run. Returns its `seq`.
    pub fn start_write(&self, contact: &str, program: &str) -> Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO writes (contact, program, started_at) VALUES (?1, ?2, ?3)",
            params![contact, program, now()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn finish_write(&self, seq: i64, result: WriteResult, exit_code: Option<i32>, things: u32) -> Result<()> {
        self.conn().execute(
            "UPDATE writes SET ended_at = ?2, result = ?3, exit_code = ?4, things = ?5 WHERE seq = ?1",
            params![seq, now(), result.as_str(), exit_code, things],
        )?;
        Ok(())
    }

    /// At the start of the daemon: a run that the daemon before left open ended with it.
    /// Nobody knows when, so it gets no end.
    pub fn close_open_writes(&self) -> Result<usize> {
        Ok(self.conn().execute("UPDATE writes SET result = 'stopped' WHERE result IS NULL", [])?)
    }

    /// The runs, newest first, for Activity.
    pub fn all_writes(&self, limit: u32) -> Result<Vec<WriteRun>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT seq, contact, program, started_at, ended_at, exit_code, things, result FROM writes
             ORDER BY seq DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            Ok(WriteRun {
                seq: r.get(0)?,
                contact: r.get(1)?,
                program: r.get(2)?,
                started_at: r.get(3)?,
                ended_at: r.get(4)?,
                exit_code: r.get::<_, Option<i64>>(5)?.map(|c| c as i32),
                things: r.get::<_, i64>(6)?.clamp(0, i64::from(u32::MAX)) as u32,
                result: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn prune_writes(&self, before: &str) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM writes WHERE started_at < ?1", [before])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        let a = s.start_write("3f9a", "claude").unwrap();
        let b = s.start_write("3f9a", "codex").unwrap();
        assert!(s.start_write("3f9a", "vim").is_err(), "only the programs Klopf knows");
        s.finish_write(a, WriteResult::Ok, Some(0), 2).unwrap();
        let all = s.all_writes(10).unwrap();
        assert_eq!(all.iter().map(|w| w.seq).collect::<Vec<_>>(), [b, a], "newest first");
        assert_eq!((all[1].result.as_deref(), all[1].things, all[1].exit_code), (Some("ok"), 2, Some(0)));
        assert_eq!((all[0].result.as_deref(), all[0].ended_at.as_deref()), (None, None));

        // A run the daemon left open ended with it.
        assert_eq!(s.close_open_writes().unwrap(), 1);
        let all = s.all_writes(10).unwrap();
        assert_eq!(all[0].result.as_deref(), Some("stopped"));
        assert_eq!(all[0].ended_at, None, "nobody knows when it ended");
        assert_eq!(s.close_open_writes().unwrap(), 0);
        assert_eq!(all[1].result.as_deref(), Some("ok"), "an ended run stays as it was");

        for result in [
            WriteResult::BadAnswer,
            WriteResult::Failed,
            WriteResult::Timeout,
            WriteResult::Stopped,
            WriteResult::NotStarted,
        ] {
            s.finish_write(b, result, Some(1), 0).unwrap();
            assert_eq!(s.all_writes(1).unwrap()[0].result.as_deref(), Some(result.as_str()));
        }
        assert_eq!(s.prune_writes("9999").unwrap(), 2);
        assert!(s.all_writes(10).unwrap().is_empty());
    }
}
