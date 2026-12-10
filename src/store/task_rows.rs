//! Tasks and the calls that wait for the person (SPEC-TASKS, "A task").

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use super::Store;
use crate::{proto::msg::now, tasks::proposal::OpSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Active,
    Locked,
    Ended,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Active => "active",
            TaskState::Locked => "locked",
            TaskState::Ended => "ended",
        }
    }

    fn parse(s: &str) -> TaskState {
        match s {
            "locked" => TaskState::Locked,
            "ended" => TaskState::Ended,
            _ => TaskState::Active,
        }
    }
}

/// An approved task.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    /// The agent the task is: `<contact>-<name>`.
    pub agent: String,
    pub contact: String,
    pub name: String,
    pub purpose: String,
    pub ops: Vec<OpSpec>,
    pub state: TaskState,
    /// "Ask me each time" for `change` and `delete` calls.
    pub ask_each_time: bool,
    pub created_at: String,
    pub ends_at: String,
    pub ended_at: Option<String>,
    /// `you`, `proposer` or `days`.
    pub ended_by: Option<String>,
    /// The proposal it was made from.
    pub proposal: i64,
}

const TASK_COLUMNS: &str =
    "agent, contact, name, purpose, ops, state, ask_each_time, created_at, ends_at, ended_at, ended_by, proposal";

fn task_row(r: &Row<'_>) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        agent: r.get(0)?,
        contact: r.get(1)?,
        name: r.get(2)?,
        purpose: r.get(3)?,
        ops: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        state: TaskState::parse(&r.get::<_, String>(5)?),
        ask_each_time: r.get::<_, i64>(6)? != 0,
        created_at: r.get(7)?,
        ends_at: r.get(8)?,
        ended_at: r.get(9)?,
        ended_by: r.get(10)?,
        proposal: r.get(11)?,
    })
}

/// A call under "ask me each time" that waits for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingCall {
    pub approval: i64,
    pub contact: String,
    pub agent: String,
    pub request_id: String,
    pub from_agent: String,
    pub op: String,
    /// The checked values, as JSON.
    pub params: String,
    pub sha256: Option<String>,
    pub deadline: String,
    pub created_at: String,
}

const WAITING_COLUMNS: &str = "a.seq, c.contact, c.agent, c.request_id, c.from_agent, c.op, coalesce(c.params, '{}'), \
    c.sha256, a.deadline, a.created_at";

fn waiting_row(r: &Row<'_>) -> rusqlite::Result<WaitingCall> {
    Ok(WaitingCall {
        approval: r.get(0)?,
        contact: r.get(1)?,
        agent: r.get(2)?,
        request_id: r.get(3)?,
        from_agent: r.get(4)?,
        op: r.get(5)?,
        params: r.get(6)?,
        sha256: r.get(7)?,
        deadline: r.get(8)?,
        created_at: r.get(9)?,
    })
}

impl Store {
    // ---------- tasks ----------

    pub fn task(&self, agent: &str) -> Result<Option<TaskRow>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {TASK_COLUMNS} FROM tasks WHERE agent = ?1"), [agent], task_row)
            .optional()?)
    }

    pub fn task_by_name(&self, contact: &str, name: &str) -> Result<Option<TaskRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {TASK_COLUMNS} FROM tasks WHERE contact = ?1 AND name = ?2"),
                params![contact, name],
                task_row,
            )
            .optional()?)
    }

    /// A task of the contact by its name, or else by its agent: the proposer may name it
    /// either way when it amends or ends it.
    pub fn task_by_name_or_agent(&self, contact: &str, name: &str) -> Result<Option<TaskRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {TASK_COLUMNS} FROM tasks WHERE contact = ?1 AND (name = ?2 OR agent = ?2)
                     ORDER BY name = ?2 DESC LIMIT 1"
                ),
                params![contact, name],
                task_row,
            )
            .optional()?)
    }

    /// The tasks, newest first, of one contact or of all.
    pub fn tasks(&self, contact: Option<&str>) -> Result<Vec<TaskRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {TASK_COLUMNS} FROM tasks WHERE ?1 IS NULL OR contact = ?1 ORDER BY created_at DESC, agent"
        ))?;
        Ok(stmt.query_map([contact], task_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Locks or unlocks a task that has not ended. Returns false if nothing changed.
    pub fn set_task_locked(&self, agent: &str, on: bool) -> Result<bool> {
        let (from, to) = if on { ("active", "locked") } else { ("locked", "active") };
        let n = self
            .conn()
            .execute("UPDATE tasks SET state = ?3 WHERE agent = ?1 AND state = ?2", params![agent, from, to])?;
        Ok(n == 1)
    }

    /// Ends a task, for good. `by`: `you`, `proposer` or `days`. Returns false if it had ended.
    pub fn end_task(&self, agent: &str, by: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE tasks SET state = 'ended', ended_at = ?3, ended_by = ?2 WHERE agent = ?1 AND state != 'ended'",
            params![agent, by, now()],
        )?;
        Ok(n == 1)
    }

    /// The tasks whose days ran out and that have not ended.
    pub fn tasks_past_their_days(&self) -> Result<Vec<TaskRow>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {TASK_COLUMNS} FROM tasks WHERE state != 'ended' AND ends_at <= ?1"))?;
        Ok(stmt.query_map([now()], task_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Removes an ended task and its timeline.
    pub fn delete_task(&self, agent: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute("DELETE FROM tasks WHERE agent = ?1 AND state = 'ended'", [agent])?;
        if n == 1 {
            tx.execute("DELETE FROM task_calls WHERE agent = ?1", [agent])?;
            tx.execute("DELETE FROM task_events WHERE agent = ?1", [agent])?;
            tx.execute("DELETE FROM agents WHERE name = ?1 AND kind = 'klopf'", [agent])?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    pub fn set_max_days(&self, contact: &str, days: u32) -> Result<bool> {
        let n = self
            .conn()
            .execute("UPDATE contacts SET max_days = ?2 WHERE device_id = ?1", params![contact, i64::from(days)])?;
        Ok(n == 1)
    }

    /// Records an event of a timeline at a given time.
    pub fn record_task_event_at(&self, contact: &str, agent: &str, kind: &str, detail: &str, at: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO task_events (contact, agent, kind, detail, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![contact, agent, kind, detail, at],
        )?;
        Ok(())
    }

    // ---------- calls that wait for the person ----------

    /// Stores a call that waits for the person, with its approval. `None` if the request is
    /// known already.
    #[allow(clippy::too_many_arguments)]
    pub fn wait_call(
        &self,
        contact: &str,
        agent: &str,
        request_id: &str,
        from_agent: &str,
        op: &str,
        params_json: &str,
        sha256: Option<&str>,
        deadline: &str,
    ) -> Result<Option<i64>> {
        let now = super::now_precise();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "INSERT INTO task_calls (contact, agent, request_id, from_agent, op, state, created_at, params, sha256)
             VALUES (?1, ?2, ?3, ?4, ?5, 'waiting', ?6, ?7, ?8) ON CONFLICT DO NOTHING",
            params![contact, agent, request_id, from_agent, op, now, params_json, sha256],
        )?;
        if n == 0 {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO approvals (contact, request_id, grant_id, peer_agent, path, state, deadline, created_at, kind, task)
             VALUES (?1, ?2, '', ?3, ?4, 'waiting', ?5, ?6, 'call', ?7)",
            params![contact, request_id, from_agent, op, deadline, now, agent],
        )?;
        let approval = tx.last_insert_rowid();
        tx.execute(
            "UPDATE task_calls SET approval = ?4 WHERE contact = ?1 AND agent = ?2 AND request_id = ?3",
            params![contact, agent, request_id, approval],
        )?;
        tx.commit()?;
        Ok(Some(approval))
    }

    /// The call an approval decides, while it waits.
    pub fn waiting_call(&self, approval: i64) -> Result<Option<WaitingCall>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {WAITING_COLUMNS} FROM approvals a JOIN task_calls c ON c.approval = a.seq
                     WHERE a.seq = ?1 AND a.kind = 'call' AND c.state = 'waiting'"
                ),
                [approval],
                waiting_row,
            )
            .optional()?)
    }

    /// The calls that wait, oldest first, of one task or of all.
    pub fn waiting_calls(&self, agent: Option<&str>) -> Result<Vec<WaitingCall>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WAITING_COLUMNS} FROM approvals a JOIN task_calls c ON c.approval = a.seq
             WHERE a.kind = 'call' AND a.state = 'waiting' AND c.state = 'waiting' AND (?1 IS NULL OR c.agent = ?1)
             ORDER BY a.seq"
        ))?;
        Ok(stmt.query_map([agent], waiting_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Records the person's decision on a waiting call. Returns false if it does not wait
    /// (anymore).
    pub fn decide_call(&self, approval: i64, allow: bool) -> Result<bool> {
        let now = now();
        let n = self.conn().execute(
            "UPDATE approvals SET state = ?2, decided_at = ?3
             WHERE seq = ?1 AND kind = 'call' AND state = 'waiting' AND deadline > ?3",
            params![approval, if allow { "allowed" } else { "declined" }, now],
        )?;
        Ok(n == 1)
    }

    /// Ends waiting calls without a run: their approval expires and the call gets `answer`.
    /// Those whose deadline passed (`agent` and `contact` None), or those of a task or a
    /// contact. Returns them.
    pub fn end_waiting_calls(
        &self,
        agent: Option<&str>,
        contact: Option<&str>,
        answer_of: impl Fn(&str) -> String,
    ) -> Result<Vec<WaitingCall>> {
        let now = super::now_precise();
        let calls: Vec<WaitingCall> = {
            let conn = self.conn();
            let mut stmt = conn.prepare(&format!(
                "SELECT {WAITING_COLUMNS} FROM approvals a JOIN task_calls c ON c.approval = a.seq
                 WHERE a.kind = 'call' AND c.state = 'waiting'
                   AND ((?1 IS NULL AND ?2 IS NULL AND a.deadline <= ?3) OR c.agent = ?1 OR c.contact = ?2)"
            ))?;
            stmt.query_map(params![agent, contact, now], waiting_row)?.collect::<rusqlite::Result<_>>()?
        };
        for c in &calls {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE approvals SET state = 'expired', decided_at = ?2 WHERE seq = ?1 AND state = 'waiting'",
                params![c.approval, now],
            )?;
            tx.execute(
                "UPDATE task_calls SET state = 'done', answer = ?4, finished_at = ?5
                 WHERE contact = ?1 AND agent = ?2 AND request_id = ?3",
                params![c.contact, c.agent, c.request_id, answer_of(&c.op), now],
            )?;
            tx.commit()?;
        }
        Ok(calls)
    }
}

#[cfg(test)]
mod tests {
    use crate::store::{CallSlot, Store};

    fn store() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("klopf.db")).unwrap();
        (d, s)
    }

    #[test]
    fn a_waiting_call_runs_once_when_allowed() {
        let (_d, s) = store();
        let approval =
            s.wait_call("ben", "ben-p", "r1", "dev", "renew", "{}", None, "2999-01-01T00:00:00Z").unwrap().unwrap();
        assert!(
            s.wait_call("ben", "ben-p", "r1", "dev", "renew", "{}", None, "2999-01-01T00:00:00Z").unwrap().is_none()
        );
        assert_eq!(s.call_slot("ben", "ben-p", "r1").unwrap(), CallSlot::Running, "no answer yet");
        assert_eq!(s.waiting_calls(None).unwrap().len(), 1);
        assert!(s.decide_call(approval, true).unwrap());
        assert!(!s.decide_call(approval, true).unwrap(), "once");
        assert_eq!(
            s.start_call("ben", "ben-p", "r1", "dev", "renew", 5).unwrap(),
            Some(true),
            "the waiting row starts"
        );
        assert_eq!(s.start_call("ben", "ben-p", "r1", "dev", "renew", 5).unwrap(), None, "and only once");
        assert!(s.waiting_calls(None).unwrap().is_empty());
    }

    #[test]
    fn waiting_calls_of_a_task_end_with_it() {
        let (_d, s) = store();
        s.wait_call("ben", "ben-p", "r1", "dev", "renew", "{}", None, "2999-01-01T00:00:00Z").unwrap();
        s.wait_call("ben", "ben-q", "r2", "dev", "renew", "{}", None, "2000-01-01T00:00:00Z").unwrap();
        let ended = s.end_waiting_calls(None, None, |_| "expired".into()).unwrap();
        assert_eq!(ended.iter().map(|c| c.request_id.as_str()).collect::<Vec<_>>(), ["r2"]);
        let ended = s.end_waiting_calls(Some("ben-p"), None, |_| "locked".into()).unwrap();
        assert_eq!(ended.len(), 1);
        assert_eq!(s.call_slot("ben", "ben-p", "r1").unwrap(), CallSlot::Answered("locked".into()));
    }

    #[test]
    fn an_allowed_call_that_waited_for_another_is_answered_after_a_stop() {
        let (_d, s) = store();
        let seq =
            s.wait_call("ben", "ben-p", "r1", "dev", "renew", "{}", None, "2999-01-01T00:00:00Z").unwrap().unwrap();
        s.wait_call("ben", "ben-p", "r2", "dev", "renew", "{}", None, "2999-01-01T00:00:00Z").unwrap();
        assert!(s.decide_call(seq, true).unwrap());
        let timeline = s.timeline("ben-p", None).unwrap();
        let allowed: Vec<_> = timeline.iter().map(|e| (e.request.as_deref().unwrap(), e.allowed)).collect();
        assert_eq!(allowed, [("r1", true), ("r2", false)], "only the allowed one shows as allowed");
        let ended = s.interrupt_calls(|_, started| format!("interrupted {started}")).unwrap();
        assert_eq!(ended.iter().map(|(c, st)| (c.request_id.as_str(), *st)).collect::<Vec<_>>(), [("r1", false)]);
        assert_eq!(s.call_slot("ben", "ben-p", "r1").unwrap(), CallSlot::Answered("interrupted false".into()));
        assert_eq!(s.waiting_calls(None).unwrap().len(), 1, "the one not yet decided still waits");
    }
}
