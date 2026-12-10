//! Runs of an agent's command, its pauses and changes, and the brake per conversation
//! (SPEC-STAGE3, "Records" and "Brakes").

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{RunSummary, Store};
use crate::proto::msg::now;

/// Why a run started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunReason {
    /// A message from someone who may start it.
    Message,
    /// Messages that arrived during the run before.
    Again,
    /// Messages that waited when the daemon started.
    Startup,
}

impl RunReason {
    pub fn as_str(self) -> &'static str {
        match self {
            RunReason::Message => "message",
            RunReason::Again => "again",
            RunReason::Startup => "startup",
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunResult {
    Ok,
    Failed,
    Timeout,
    NotStarted,
}

impl RunResult {
    pub fn as_str(self) -> &'static str {
        match self {
            RunResult::Ok => "ok",
            RunResult::Failed => "failed",
            RunResult::Timeout => "timeout",
            RunResult::NotStarted => "not_started",
        }
    }
}

/// `started_by` of a run that one of the person's own agents started.
pub const OWN: &str = "own";

/// One row of `runs`, as `GET /api/runs` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub seq: i64,
    pub agent: String,
    /// `message`, `again` or `startup`.
    pub reason: String,
    /// A device ID, or `own`.
    pub started_by: String,
    pub new_count: u32,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub exit_code: Option<i32>,
    /// `ok`, `failed`, `timeout` or `not_started`; `None` while it runs.
    pub result: Option<String>,
}

/// Where a change of a command came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangedBy {
    Page,
    Api,
}

impl ChangedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangedBy::Page => "page",
            ChangedBy::Api => "api",
        }
    }
}

/// A changed or paused command, as Activity shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEvent {
    pub seq: i64,
    pub at: String,
    pub agent: String,
    /// `command_changed`, `command_paused` or `limit_changed`.
    pub kind: String,
    /// For a change: `page` or `api`. For a pause: the limit then. For the limit: "old new".
    pub source: Option<String>,
}

/// How many starts a pause recorded before the limit was a setting came after.
const OLD_LIMIT: u32 = 20;

const RUN_COLUMNS: &str = "seq, agent, reason, started_by, new_count, started_at, ended_at, exit_code, result";

fn run_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        seq: r.get(0)?,
        agent: r.get(1)?,
        reason: r.get(2)?,
        started_by: r.get(3)?,
        new_count: r.get::<_, i64>(4)?.clamp(0, i64::from(u32::MAX)) as u32,
        started_at: r.get(5)?,
        ended_at: r.get(6)?,
        exit_code: r.get::<_, Option<i64>>(7)?.map(|c| c as i32),
        result: r.get(8)?,
    })
}

fn allow_key(thread: i64) -> String {
    format!("conversation_allow:{thread}")
}

impl Store {
    // ---------- runs ----------

    /// Records the start of a run. Returns its `seq`.
    pub fn start_run(&self, agent: &str, reason: RunReason, started_by: &str, new_count: u32) -> Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO runs (agent, reason, started_by, new_count, started_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![agent, reason.as_str(), started_by, new_count, now()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Records the end of a run.
    pub fn finish_run(&self, seq: i64, result: RunResult, exit_code: Option<i32>) -> Result<()> {
        self.conn().execute(
            "UPDATE runs SET ended_at = ?2, result = ?3, exit_code = ?4 WHERE seq = ?1",
            params![seq, now(), result.as_str(), exit_code],
        )?;
        Ok(())
    }

    /// Runs a daemon left open when it stopped: they ended with it. Returns how many.
    pub fn close_open_runs(&self) -> Result<usize> {
        Ok(self
            .conn()
            .execute("UPDATE runs SET ended_at = ?1, result = 'failed' WHERE ended_at IS NULL", params![now()])?)
    }

    /// The runs of an agent, newest first.
    pub fn runs(&self, agent: &str, limit: u32) -> Result<Vec<Run>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {RUN_COLUMNS} FROM runs WHERE agent = ?1 ORDER BY seq DESC LIMIT ?2"))?;
        Ok(stmt.query_map(params![agent, limit], run_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The runs of all agents, newest first, for Activity.
    pub fn all_runs(&self, limit: u32) -> Result<Vec<Run>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {RUN_COLUMNS} FROM runs ORDER BY seq DESC LIMIT ?1"))?;
        Ok(stmt.query_map(params![limit], run_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn last_run(&self, agent: &str) -> Result<Option<RunSummary>> {
        Ok(self.runs(agent, 1)?.into_iter().next().map(|r| RunSummary {
            started_at: r.started_at,
            ended_at: r.ended_at,
            result: r.result,
        }))
    }

    /// Starts of an agent since `since`, and after its last pause: the runs the brake counts.
    pub fn starts_since(&self, agent: &str, since: &str) -> Result<u32> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM runs WHERE agent = ?1 AND started_at >= ?2
               AND started_at > COALESCE((SELECT MAX(at) FROM events
                                          WHERE kind = 'command_paused' AND own_agent = ?1), '')",
            params![agent, since],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }

    /// Forgets runs that started before `before`.
    pub fn prune_runs(&self, before: &str) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM runs WHERE started_at < ?1", [before])?)
    }

    // ---------- pauses and changes ----------

    /// Pauses an agent's command and records it. Returns false if it was paused already or
    /// there is no such agent.
    pub fn pause_command(&self, agent: &str, limit: u32) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let at = now();
        let n =
            tx.execute("UPDATE agents SET paused_at = ?2 WHERE name = ?1 AND paused_at IS NULL", params![agent, at])?;
        if n == 1 {
            tx.execute(
                "INSERT INTO events (at, direction, contact, own_agent, peer_agent, kind, code)
                 VALUES (?1, 'local', '', ?2, '', 'command_paused', ?3)",
                params![at, agent, limit.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// After how many starts the agent's last pause came: the limit at that time.
    pub fn pause_limit(&self, agent: &str) -> Result<u32> {
        let code: Option<Option<String>> = self
            .conn()
            .query_row(
                "SELECT code FROM events WHERE kind = 'command_paused' AND own_agent = ?1 ORDER BY seq DESC LIMIT 1",
                [agent],
                |r| r.get(0),
            )
            .optional()?;
        Ok(code.flatten().and_then(|c| c.parse().ok()).unwrap_or(OLD_LIMIT))
    }

    /// The limit (SPEC-TASKS, "The limit").
    pub fn limit(&self) -> Result<u32> {
        Ok(self
            .setting(super::keys::LIMIT)?
            .and_then(|v| v.parse().ok())
            .filter(|n| (1..=super::MAX_LIMIT).contains(n))
            .unwrap_or(super::DEFAULT_LIMIT))
    }

    /// Sets the limit and records the change for Activity. Returns the old value.
    pub fn set_limit(&self, limit: u32) -> Result<u32> {
        let old = self.limit()?;
        if old != limit {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![super::keys::LIMIT, limit.to_string()],
            )?;
            tx.execute(
                "INSERT INTO events (at, direction, contact, own_agent, peer_agent, kind, code)
                 VALUES (?1, 'local', '', '', '', 'limit_changed', ?2)",
                params![now(), format!("{old} {limit}")],
            )?;
            tx.commit()?;
        }
        Ok(old)
    }

    /// Ends a pause. Returns false if the command was not paused.
    pub fn resume_command(&self, agent: &str) -> Result<bool> {
        let n = self
            .conn()
            .execute("UPDATE agents SET paused_at = NULL WHERE name = ?1 AND paused_at IS NOT NULL", [agent])?;
        Ok(n == 1)
    }

    /// The agents whose command is paused, by name.
    pub fn paused_agents(&self) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT name FROM agents WHERE paused_at IS NOT NULL ORDER BY name")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Records a change of an agent's command.
    pub fn record_command_change(&self, agent: &str, by: ChangedBy) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let at = now();
        tx.execute("UPDATE agents SET command_changed_at = ?2 WHERE name = ?1", params![agent, at])?;
        tx.execute(
            "INSERT INTO events (at, direction, contact, own_agent, peer_agent, kind, code)
             VALUES (?1, 'local', '', ?2, '', 'command_changed', ?3)",
            params![at, agent, by.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// When an agent's command was last changed.
    pub fn command_changed_at(&self, agent: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT command_changed_at FROM agents WHERE name = ?1", [agent], |r| r.get(0))
            .optional()?
            .flatten())
    }

    /// Changed and paused commands, newest first, for Activity.
    pub fn command_events(&self, agent: Option<&str>, limit: u32) -> Result<Vec<CommandEvent>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT seq, at, own_agent, kind, code FROM events
             WHERE kind IN ('command_changed', 'command_paused', 'limit_changed')
               AND (?1 IS NULL OR own_agent = ?1)
             ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![agent, limit], |r| {
            Ok(CommandEvent { seq: r.get(0)?, at: r.get(1)?, agent: r.get(2)?, kind: r.get(3)?, source: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---------- the brake per conversation ----------

    /// The conversation of a message: the `seq` of its first message, and how many it holds.
    pub fn conversation_size(&self, seq: i64) -> Result<Option<(i64, i64)>> {
        let conn = self.conn();
        let thread: Option<i64> = conn
            .query_row("SELECT COALESCE(thread, seq) FROM messages WHERE seq = ?1", [seq], |r| r.get(0))
            .optional()?;
        let Some(thread) = thread else { return Ok(None) };
        let n: i64 =
            conn.query_row("SELECT COUNT(*) FROM messages WHERE COALESCE(thread, seq) = ?1", [thread], |r| r.get(0))?;
        Ok(Some((thread, n)))
    }

    /// How many messages the conversation may hold and still start a command: the limit, and
    /// as many more for every "Continue".
    pub fn conversation_limit(&self, thread: i64) -> Result<i64> {
        match self.setting(&allow_key(thread))?.and_then(|v| v.parse().ok()) {
            Some(n) => Ok(n),
            None => Ok(i64::from(self.limit()?)),
        }
    }

    /// The newest row of the message with this ID, in or out.
    pub fn message_seq(&self, id: &str) -> Result<Option<i64>> {
        Ok(self.conn().query_row("SELECT MAX(seq) FROM messages WHERE id = ?1", [id], |r| r.get(0))?)
    }

    /// "Continue": the conversation may hold as many messages more than it has now as the
    /// limit says.
    pub fn continue_conversation(&self, thread: i64) -> Result<i64> {
        let size: i64 =
            self.conn()
                .query_row("SELECT COUNT(*) FROM messages WHERE COALESCE(thread, seq) = ?1", [thread], |r| r.get(0))?;
        let limit = size.max(self.conversation_limit(thread)?) + i64::from(self.limit()?);
        self.set_setting(&allow_key(thread), &limit.to_string())?;
        Ok(limit)
    }

    /// Incoming messages an agent has not fetched yet, with their senders, oldest first.
    pub fn unread_senders(&self, agent: &str) -> Result<Vec<String>> {
        Ok(self.unread_messages(agent)?.into_iter().map(|(contact, _)| contact).collect())
    }

    /// Incoming messages an agent has not fetched yet: the sender and the `seq`, oldest first.
    pub fn unread_messages(&self, agent: &str) -> Result<Vec<(String, i64)>> {
        let cursor = self.inbox_cursor(agent)?;
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT contact, seq FROM messages WHERE direction = 'in' AND to_agent = ?1 AND inbox_pos > ?2
             ORDER BY inbox_pos",
        )?;
        Ok(stmt.query_map(params![agent, cursor], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        (dir, store)
    }

    #[test]
    fn runs_round_trip() {
        let (_d, s) = store();
        s.add_agent("review", "").unwrap();
        let a = s.start_run("review", RunReason::Message, "3f9a", 2).unwrap();
        assert_eq!(s.last_run("review").unwrap().unwrap().result, None, "running");
        s.finish_run(a, RunResult::Ok, Some(0)).unwrap();
        let b = s.start_run("review", RunReason::Again, "3f9a", 1).unwrap();
        assert_eq!(s.close_open_runs().unwrap(), 1);
        let runs = s.runs("review", 10).unwrap();
        assert_eq!(runs.iter().map(|r| r.seq).collect::<Vec<_>>(), [b, a], "newest first");
        assert_eq!(runs[0].result.as_deref(), Some("failed"));
        assert_eq!((runs[1].result.as_deref(), runs[1].exit_code, runs[1].new_count), (Some("ok"), Some(0), 2));
        assert_eq!(s.starts_since("review", "2000-01-01T00:00:00Z").unwrap(), 2);
        assert_eq!(s.prune_runs("2999-01-01T00:00:00Z").unwrap(), 2);
    }

    #[test]
    fn a_pause_starts_the_count_anew() {
        let (_d, s) = store();
        s.add_agent("review", "").unwrap();
        s.start_run("review", RunReason::Message, "x", 1).unwrap();
        assert!(s.pause_command("review", 60).unwrap());
        assert!(!s.pause_command("review", 60).unwrap(), "once");
        assert_eq!(s.paused_agents().unwrap(), ["review"]);
        assert!(s.agent("review").unwrap().unwrap().on_message.paused);
        assert_eq!(s.starts_since("review", "2000-01-01T00:00:00Z").unwrap(), 0, "runs before the pause");
        assert!(s.resume_command("review").unwrap());
        assert!(!s.resume_command("review").unwrap());
        assert!(s.paused_agents().unwrap().is_empty());
        let events = s.command_events(None, 10).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!((events[0].kind.as_str(), events[0].agent.as_str()), ("command_paused", "review"));
    }

    #[test]
    fn changes_are_recorded() {
        let (_d, s) = store();
        s.add_agent("review", "").unwrap();
        assert_eq!(s.command_changed_at("review").unwrap(), None);
        s.record_command_change("review", ChangedBy::Api).unwrap();
        assert!(s.command_changed_at("review").unwrap().is_some());
        let e = &s.command_events(Some("review"), 10).unwrap()[0];
        assert_eq!((e.kind.as_str(), e.source.as_deref()), ("command_changed", Some("api")));
        assert!(s.command_events(Some("other"), 10).unwrap().is_empty());
    }

    #[test]
    fn conversations_have_a_limit() {
        let (_d, s) = store();
        let deadline = "2999-01-01T00:00:00Z";
        let mut last = 0;
        let mut reply_to: Option<String> = None;
        for i in 0..3 {
            let id = format!("m{i}");
            match s.store_incoming("ben", &id, "dev", "review", "hi", reply_to.as_deref(), deadline).unwrap() {
                super::super::Stored::New(seq) => last = seq,
                other => panic!("{other:?}"),
            }
            // The answer of `review`, which the next incoming message replies to.
            let out = format!("r{i}");
            s.queue_message(&out, "ben", "review", "dev", "ok", Some(&id), deadline).unwrap();
            reply_to = Some(out);
        }
        let (thread, size) = s.conversation_size(last).unwrap().unwrap();
        assert_eq!(size, 6, "three in, three answers, each a reply");
        assert_eq!(s.conversation_limit(thread).unwrap(), 60);
        assert_eq!(s.continue_conversation(thread).unwrap(), 120);
        assert_eq!(s.conversation_size(9999).unwrap(), None);
    }

    /// Command events are no file events: `events`, which `GET /api/events` and the file
    /// rows of Activity read, leaves them out.
    #[test]
    fn the_limit_is_60_unless_set_and_a_pause_keeps_its_own() {
        let (_d, s) = store();
        assert_eq!(s.limit().unwrap(), 60);
        s.set_setting(crate::store::keys::LIMIT, "5").unwrap();
        assert_eq!(s.limit().unwrap(), 5);
        assert_eq!(s.set_limit(7).unwrap(), 5);
        assert_eq!(s.set_limit(7).unwrap(), 7, "no change, no event");
        let changes: Vec<_> =
            s.command_events(None, 10).unwrap().into_iter().filter(|e| e.kind == "limit_changed").collect();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].source.as_deref(), Some("5 7"));
        s.set_setting(crate::store::keys::LIMIT, "5").unwrap();
        s.add_agent("review", "").unwrap();
        assert!(s.pause_command("review", 5).unwrap());
        assert_eq!(s.pause_limit("review").unwrap(), 5);
        // A pause recorded before the limit was a setting was after 20 starts.
        s.conn().execute("UPDATE events SET code = NULL WHERE kind = 'command_paused'", []).unwrap();
        assert_eq!(s.pause_limit("review").unwrap(), 20);
    }

    #[test]
    fn command_events_are_not_file_events() {
        let (_d, s) = store();
        s.add_agent("review", "").unwrap();
        s.record_command_change("review", ChangedBy::Api).unwrap();
        s.pause_command("review", 60).unwrap();
        assert_eq!(s.command_events(None, 10).unwrap().len(), 2);
        assert!(s.events(None, 10).unwrap().is_empty());
    }
}
