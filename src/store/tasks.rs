//! The toolbox of each contact, the program versions it delivered, and its proposals
//! (SPEC-TASKS, "Data model").

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use super::Store;
use crate::{
    proto::msg::now,
    tasks::{proposal::ToolsProposal, toolbox::Tool},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    /// Its programs are being fetched; nothing is shown yet.
    Fetching,
    Waiting,
    Approved,
    Declined,
    Refused,
    Expired,
}

impl ProposalState {
    pub fn as_str(self) -> &'static str {
        match self {
            ProposalState::Fetching => "fetching",
            ProposalState::Waiting => "waiting",
            ProposalState::Approved => "approved",
            ProposalState::Declined => "declined",
            ProposalState::Refused => "refused",
            ProposalState::Expired => "expired",
        }
    }

    fn parse(s: &str) -> ProposalState {
        match s {
            "fetching" => ProposalState::Fetching,
            "approved" => ProposalState::Approved,
            "declined" => ProposalState::Declined,
            "refused" => ProposalState::Refused,
            "expired" => ProposalState::Expired,
            _ => ProposalState::Waiting,
        }
    }
}

/// A proposal a contact sent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalRow {
    pub seq: i64,
    pub contact: String,
    pub request_id: String,
    pub from_agent: String,
    pub body: ToolsProposal,
    pub state: ProposalState,
    pub error: Option<String>,
    pub reason: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub decided_at: Option<String>,
    /// The approval that waits for it, once it waits.
    pub approval: Option<i64>,
    /// `propose`, or `amend` for an amendment of a task.
    pub kind: String,
}

impl ProposalRow {
    pub fn is_amendment(&self) -> bool {
        self.kind == "amend"
    }
}

const PROPOSAL_COLUMNS: &str = "p.seq, p.contact, p.request_id, p.from_agent, p.body, p.state, p.error, p.reason, \
    p.created_at, p.expires_at, p.decided_at, (SELECT a.seq FROM approvals a WHERE a.proposal = p.seq), p.kind";

fn proposal_row(r: &Row<'_>) -> rusqlite::Result<ProposalRow> {
    Ok(ProposalRow {
        seq: r.get(0)?,
        contact: r.get(1)?,
        request_id: r.get(2)?,
        from_agent: r.get(3)?,
        body: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        state: ProposalState::parse(&r.get::<_, String>(5)?),
        error: r.get(6)?,
        reason: r.get(7)?,
        created_at: r.get(8)?,
        expires_at: r.get(9)?,
        decided_at: r.get(10)?,
        approval: r.get(11)?,
        kind: r.get(12)?,
    })
}

/// An approved tool of a contact's toolbox.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolRow {
    pub contact: String,
    pub tool: Tool,
    pub approved_at: String,
    pub approval: i64,
}

/// One version of a delivered program.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolVersion {
    pub contact: String,
    pub sha256: String,
    pub program: String,
    /// The contact's agent that delivered it.
    pub delivered_by: String,
    pub delivered_at: String,
    pub approved_at: Option<String>,
    pub approval: Option<i64>,
}

fn version_row(r: &Row<'_>) -> rusqlite::Result<ToolVersion> {
    Ok(ToolVersion {
        contact: r.get(0)?,
        sha256: r.get(1)?,
        program: r.get(2)?,
        delivered_by: r.get(3)?,
        delivered_at: r.get(4)?,
        approved_at: r.get(5)?,
        approval: r.get(6)?,
    })
}

fn refused_key(device_id: &str) -> String {
    format!("refused_proposal:{device_id}")
}

const VERSION_COLUMNS: &str = "contact, sha256, program, delivered_by, delivered_at, approved_at, approval";

/// How an approval of a proposal ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decided {
    Approved,
    Declined,
}

impl Store {
    // ---------- the switch and the agent ----------

    pub fn may_propose(&self, device_id: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row("SELECT may_propose FROM contacts WHERE device_id = ?1", [device_id], |r| r.get::<_, i64>(0))
            .optional()?
            == Some(1))
    }

    /// Returns false if there is no such contact.
    pub fn set_may_propose(&self, device_id: &str, on: bool) -> Result<bool> {
        let n = self
            .conn()
            .execute("UPDATE contacts SET may_propose = ?2 WHERE device_id = ?1", params![device_id, i64::from(on)])?;
        Ok(n == 1)
    }

    /// Adds an agent that Klopf runs itself. Returns false if an own agent has the name.
    pub fn add_klopf_agent(&self, name: &str, description: &str) -> Result<bool> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO agents (name, description, created_at, kind) VALUES (?1, ?2, ?3, 'klopf')
             ON CONFLICT (name) DO NOTHING",
            params![name, description, now()],
        )?;
        let kind: String = conn.query_row("SELECT kind FROM agents WHERE name = ?1", [name], |r| r.get(0))?;
        Ok(kind == "klopf")
    }

    /// Whether `name` is an agent Klopf runs itself.
    pub fn is_klopf_agent(&self, name: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row("SELECT kind FROM agents WHERE name = ?1", [name], |r| r.get::<_, String>(0))
            .optional()?
            .as_deref()
            == Some("klopf"))
    }

    /// Remembers that a contact tried to propose something and may not.
    pub fn note_refused_proposal(&self, device_id: &str) -> Result<()> {
        self.set_setting(&refused_key(device_id), &now())
    }

    pub fn forget_refused_proposal(&self, device_id: &str) -> Result<()> {
        self.delete_setting(&refused_key(device_id))
    }

    /// When a contact that may not propose last tried to.
    pub fn refused_proposal(&self, device_id: &str) -> Result<Option<String>> {
        self.setting(&refused_key(device_id))
    }

    // ---------- proposals ----------

    /// Stores a new proposal in state `fetching`. `None` if this request was stored before.
    pub fn insert_proposal(
        &self,
        contact: &str,
        request_id: &str,
        from_agent: &str,
        body: &ToolsProposal,
        expires_at: &str,
    ) -> Result<Option<i64>> {
        self.insert_proposal_of_kind(contact, request_id, from_agent, body, expires_at, "propose")
    }

    /// As [`Store::insert_proposal`], for an amendment of a task.
    pub fn insert_amendment(
        &self,
        contact: &str,
        request_id: &str,
        from_agent: &str,
        body: &ToolsProposal,
        expires_at: &str,
    ) -> Result<Option<i64>> {
        self.insert_proposal_of_kind(contact, request_id, from_agent, body, expires_at, "amend")
    }

    fn insert_proposal_of_kind(
        &self,
        contact: &str,
        request_id: &str,
        from_agent: &str,
        body: &ToolsProposal,
        expires_at: &str,
        kind: &str,
    ) -> Result<Option<i64>> {
        let conn = self.conn();
        let n = conn.execute(
            "INSERT INTO proposals (contact, request_id, from_agent, body, state, created_at, expires_at, kind)
             VALUES (?1, ?2, ?3, ?4, 'fetching', ?5, ?6, ?7) ON CONFLICT (contact, request_id) DO NOTHING",
            params![contact, request_id, from_agent, serde_json::to_string(body)?, now(), expires_at, kind],
        )?;
        Ok((n == 1).then(|| conn.last_insert_rowid()))
    }

    /// Voids the amendments of a task that still wait or are fetched: the task ended.
    /// Returns them.
    pub fn void_amendments(&self, contact: &str, name: &str) -> Result<Vec<ProposalRow>> {
        let open: Vec<ProposalRow> = self
            .proposals(Some(contact))?
            .into_iter()
            .filter(|p| {
                p.is_amendment()
                    && matches!(p.state, ProposalState::Waiting | ProposalState::Fetching)
                    && p.body.task.as_ref().is_some_and(|t| t.name == name)
            })
            .collect();
        let now = now();
        for p in &open {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE proposals SET state = 'refused', error = 'ended', reason = 'The task ended.', decided_at = ?2
                 WHERE seq = ?1",
                params![p.seq, now],
            )?;
            tx.execute(
                "UPDATE approvals SET state = 'expired', decided_at = ?2 WHERE proposal = ?1 AND state = 'waiting'",
                params![p.seq, now],
            )?;
            tx.commit()?;
        }
        Ok(open)
    }

    pub fn proposal(&self, seq: i64) -> Result<Option<ProposalRow>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {PROPOSAL_COLUMNS} FROM proposals p WHERE p.seq = ?1"), [seq], proposal_row)
            .optional()?)
    }

    /// The proposals, newest first, of one contact or of all.
    pub fn proposals(&self, contact: Option<&str>) -> Result<Vec<ProposalRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROPOSAL_COLUMNS} FROM proposals p WHERE ?1 IS NULL OR p.contact = ?1 ORDER BY p.seq DESC"
        ))?;
        Ok(stmt.query_map([contact], proposal_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Refuses a proposal that is still being fetched. Returns false if it is not.
    pub fn refuse_proposal(&self, seq: i64, error: &str, reason: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE proposals SET state = 'refused', error = ?2, reason = ?3, decided_at = ?4
             WHERE seq = ?1 AND state = 'fetching'",
            params![seq, error, reason, now()],
        )?;
        Ok(n == 1)
    }

    /// Puts a fetched proposal before the person: state `waiting` and an approval of kind
    /// `proposal` with the proposal's end as deadline. Returns the approval's number.
    pub fn open_proposal(&self, seq: i64) -> Result<Option<i64>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let row: Option<(String, String, String, String)> = tx
            .query_row(
                "SELECT contact, request_id, from_agent, expires_at FROM proposals WHERE seq = ?1 AND state = 'fetching'",
                [seq],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((contact, request_id, from_agent, expires_at)) = row else { return Ok(None) };
        tx.execute("UPDATE proposals SET state = 'waiting' WHERE seq = ?1", [seq])?;
        tx.execute(
            "INSERT INTO approvals (contact, request_id, grant_id, peer_agent, path, state, deadline, created_at, kind, proposal)
             VALUES (?1, ?2, '', ?3, '', 'waiting', ?4, ?5, 'proposal', ?6)",
            params![contact, request_id, from_agent, expires_at, now(), seq],
        )?;
        let approval = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Some(approval))
    }

    /// The proposal an approval decides.
    pub fn proposal_of_approval(&self, approval: i64) -> Result<Option<ProposalRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {PROPOSAL_COLUMNS} FROM proposals p
                     JOIN approvals a ON a.proposal = p.seq WHERE a.seq = ?1 AND a.kind = 'proposal'"
                ),
                [approval],
                proposal_row,
            )
            .optional()?)
    }

    /// Decides a waiting proposal. On approval, its tools go into the toolbox, its programs
    /// count as approved by this approval, and the removed tools leave: one transaction.
    /// Returns false if it does not wait (anymore).
    pub fn decide_proposal(&self, approval: i64, decided: Decided) -> Result<bool> {
        self.decide_proposal_asking(approval, decided, true)
    }

    /// As [`Store::decide_proposal`]. A proposal with a task makes the task, active, with
    /// "ask me each time" as `ask_each_time` says; an amendment replaces the task's operations
    /// and adds its days.
    pub fn decide_proposal_asking(&self, approval: i64, decided: Decided, ask_each_time: bool) -> Result<bool> {
        let now = now();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let row: Option<(i64, String, String, String)> = tx
            .query_row(
                "SELECT p.seq, p.contact, p.body, p.kind FROM proposals p JOIN approvals a ON a.proposal = p.seq
                 WHERE a.seq = ?1 AND a.state = 'waiting' AND a.deadline > ?2 AND p.state = 'waiting'",
                params![approval, now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((seq, contact, body, kind)) = row else { return Ok(false) };
        let (approval_state, proposal_state) = match decided {
            Decided::Approved => ("allowed", "approved"),
            Decided::Declined => ("declined", "declined"),
        };
        tx.execute(
            "UPDATE approvals SET state = ?2, decided_at = ?3 WHERE seq = ?1",
            params![approval, approval_state, now],
        )?;
        tx.execute(
            "UPDATE proposals SET state = ?2, decided_at = ?3 WHERE seq = ?1",
            params![seq, proposal_state, now],
        )?;
        if decided == Decided::Approved {
            let body: ToolsProposal = serde_json::from_str(&body)?;
            for tool in &body.tools {
                tx.execute(
                    "INSERT INTO toolbox (contact, name, tool, sha256, approved_at, approval) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (contact, name) DO UPDATE SET tool = excluded.tool, sha256 = excluded.sha256,
                       approved_at = excluded.approved_at, approval = excluded.approval",
                    params![contact, tool.name, serde_json::to_string(tool)?, tool.sha256, now, approval],
                )?;
                if let Some(sha) = &tool.sha256 {
                    tx.execute(
                        "UPDATE tool_versions SET approved_at = ?3, approval = ?4
                         WHERE contact = ?1 AND sha256 = ?2 AND approved_at IS NULL",
                        params![contact, sha, now, approval],
                    )?;
                }
            }
            for name in &body.remove {
                tx.execute("DELETE FROM toolbox WHERE contact = ?1 AND name = ?2", params![contact, name])?;
                tx.execute("DELETE FROM diagnosis WHERE contact = ?1 AND tool = ?2", params![contact, name])?;
            }
            // A new version stays in the diagnosis only if it still reads.
            for tool in body.tools.iter().filter(|t| t.kind != crate::tasks::toolbox::Kind::Read) {
                tx.execute("DELETE FROM diagnosis WHERE contact = ?1 AND tool = ?2", params![contact, tool.name])?;
            }
            if let Some(task) = &body.task {
                let ops = serde_json::to_string(&task.ops)?;
                let days = i64::from(task.days.unwrap_or(0));
                if kind == "amend" {
                    let ends: Option<String> = tx
                        .query_row(
                            "SELECT ends_at FROM tasks WHERE contact = ?1 AND name = ?2 AND state != 'ended'",
                            params![contact, task.name],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(ends) = ends {
                        let ends = chrono::DateTime::parse_from_rfc3339(&ends)?.with_timezone(&chrono::Utc)
                            + chrono::Duration::days(days);
                        tx.execute(
                            "UPDATE tasks SET ops = ?3, ends_at = ?4 WHERE contact = ?1 AND name = ?2",
                            params![contact, task.name, ops, ends.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)],
                        )?;
                    }
                } else {
                    let agent = task.agent.as_deref().unwrap_or(&task.name);
                    let ends = (chrono::Utc::now() + chrono::Duration::days(days))
                        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                    tx.execute(
                        "INSERT INTO tasks (agent, contact, name, purpose, ops, state, ask_each_time, created_at, ends_at, proposal)
                         VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7, ?8, ?9)",
                        params![agent, contact, task.name, task.purpose, ops, i64::from(ask_each_time), now, ends, seq],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Marks the proposals not answered by their end as expired, with their approvals.
    /// Returns them.
    pub fn expire_proposals(&self) -> Result<Vec<ProposalRow>> {
        let now = now();
        let expired: Vec<i64> = {
            let conn = self.conn();
            let mut stmt =
                conn.prepare("SELECT seq FROM proposals WHERE state IN ('waiting', 'fetching') AND expires_at <= ?1")?;
            stmt.query_map([&now], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for seq in expired {
            {
                let mut conn = self.conn();
                let tx = conn.transaction()?;
                tx.execute(
                    "UPDATE proposals SET state = 'expired', error = 'expired', decided_at = ?2 WHERE seq = ?1",
                    params![seq, now],
                )?;
                tx.execute(
                    "UPDATE approvals SET state = 'expired', decided_at = ?2 WHERE proposal = ?1 AND state = 'waiting'",
                    params![seq, now],
                )?;
                tx.commit()?;
            }
            out.extend(self.proposal(seq)?);
        }
        Ok(out)
    }

    // ---------- the toolbox and its programs ----------

    /// Stores a delivered program. A version that is stored already stays as it is.
    pub fn store_tool_version(&self, contact: &str, sha256: &str, program: &str, delivered_by: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO tool_versions (contact, sha256, program, delivered_by, delivered_at)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (contact, sha256) DO NOTHING",
            params![contact, sha256, program, delivered_by, now()],
        )?;
        Ok(())
    }

    pub fn tool_version(&self, contact: &str, sha256: &str) -> Result<Option<ToolVersion>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {VERSION_COLUMNS} FROM tool_versions WHERE contact = ?1 AND sha256 = ?2"),
                params![contact, sha256],
                version_row,
            )
            .optional()?)
    }

    /// Every version a contact delivered, oldest first.
    pub fn tool_versions(&self, contact: &str) -> Result<Vec<ToolVersion>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {VERSION_COLUMNS} FROM tool_versions WHERE contact = ?1 ORDER BY delivered_at, sha256"
        ))?;
        Ok(stmt.query_map([contact], version_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// A contact's approved tools, by name.
    pub fn toolbox(&self, contact: &str) -> Result<Vec<ToolRow>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT contact, tool, approved_at, approval FROM toolbox WHERE contact = ?1 ORDER BY name")?;
        let rows = stmt.query_map([contact], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (contact, tool, approved_at, approval) = row?;
            out.push(ToolRow { contact, tool: serde_json::from_str(&tool)?, approved_at, approval });
        }
        Ok(out)
    }

    pub fn approved_tool(&self, contact: &str, name: &str) -> Result<Option<ToolRow>> {
        Ok(self.toolbox(contact)?.into_iter().find(|t| t.tool.name == name))
    }
}

/// What is known about a call request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallSlot {
    New,
    /// Its program runs now; the answer follows.
    Running,
    Answered(String),
}

/// A call whose program was running when the daemon stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRow {
    pub contact: String,
    pub agent: String,
    pub request_id: String,
    pub from_agent: String,
    pub op: String,
    pub answer: Option<String>,
}

impl Store {
    pub fn call_slot(&self, contact: &str, agent: &str, request_id: &str) -> Result<CallSlot> {
        let row: Option<(String, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT state, answer FROM task_calls WHERE contact = ?1 AND agent = ?2 AND request_id = ?3",
                params![contact, agent, request_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            None => CallSlot::New,
            Some((_, Some(answer))) => CallSlot::Answered(answer),
            Some(_) => CallSlot::Running,
        })
    }

    /// Stores a call that was answered without running. Returns false if the request is
    /// known already.
    pub fn answer_call(
        &self,
        contact: &str,
        agent: &str,
        request_id: &str,
        from_agent: &str,
        op: &str,
        answer: &str,
    ) -> Result<bool> {
        let now = super::now_precise();
        let n = self.conn().execute(
            "INSERT INTO task_calls (contact, agent, request_id, from_agent, op, state, answer, created_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'done', ?6, ?7, ?7) ON CONFLICT DO NOTHING",
            params![contact, agent, request_id, from_agent, op, answer, now],
        )?;
        Ok(n == 1)
    }

    /// Records that a call's program starts, if the request is new and fewer than `limit`
    /// programs of this agent for this contact started in the last hour. `Ok(None)`: the
    /// request is known. `Ok(Some(false))`: the limit is reached; nothing is stored.
    pub fn start_call(
        &self,
        contact: &str,
        agent: &str,
        request_id: &str,
        from_agent: &str,
        op: &str,
        limit: u32,
    ) -> Result<Option<bool>> {
        let now = super::now_precise();
        let hour_ago =
            (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        // A call that waited for the person starts once it is allowed.
        let known: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT c.state, a.state FROM task_calls c LEFT JOIN approvals a ON a.seq = c.approval
                 WHERE c.contact = ?1 AND c.agent = ?2 AND c.request_id = ?3",
                params![contact, agent, request_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let allowed = match known.as_ref().map(|(c, a)| (c.as_str(), a.as_deref())) {
            None => false,
            Some(("waiting", Some("allowed"))) => true,
            Some(_) => return Ok(None),
        };
        let started: i64 = tx.query_row(
            "SELECT count(*) FROM task_calls WHERE agent = ?1 AND contact = ?2 AND started_at > ?3",
            params![agent, contact, hour_ago],
            |r| r.get(0),
        )?;
        if started >= i64::from(limit) {
            return Ok(Some(false));
        }
        if allowed {
            tx.execute(
                "UPDATE task_calls SET state = 'running', started_at = ?4 WHERE contact = ?1 AND agent = ?2 AND request_id = ?3",
                params![contact, agent, request_id, now],
            )?;
        } else {
            tx.execute(
                "INSERT INTO task_calls (contact, agent, request_id, from_agent, op, state, created_at, started_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6, ?6)",
                params![contact, agent, request_id, from_agent, op, now],
            )?;
        }
        tx.commit()?;
        Ok(Some(true))
    }

    pub fn finish_call(&self, contact: &str, agent: &str, request_id: &str, answer: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE task_calls SET state = 'done', answer = ?4, finished_at = ?5
             WHERE contact = ?1 AND agent = ?2 AND request_id = ?3",
            params![contact, agent, request_id, answer, super::now_precise()],
        )?;
        Ok(())
    }

    /// Ends with `answer` the calls the stop of the daemon cut off: those whose program was
    /// running (`started` true), and those the person allowed that waited for the call before
    /// them. Returns them, with whether each started.
    pub fn interrupt_calls(&self, answer_of: impl Fn(&str, bool) -> String) -> Result<Vec<(CallRow, bool)>> {
        let rows: Vec<(CallRow, bool)> = {
            let conn = self.conn();
            let mut stmt = conn.prepare(
                "SELECT contact, agent, request_id, from_agent, op, state = 'running' FROM task_calls
                 WHERE state = 'running'
                    OR (state = 'waiting' AND approval IN (SELECT seq FROM approvals WHERE state = 'allowed'))",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    CallRow {
                        contact: r.get(0)?,
                        agent: r.get(1)?,
                        request_id: r.get(2)?,
                        from_agent: r.get(3)?,
                        op: r.get(4)?,
                        answer: None,
                    },
                    r.get(5)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::with_capacity(rows.len());
        for (mut row, started) in rows {
            let answer = answer_of(&row.op, started);
            self.finish_call(&row.contact, &row.agent, &row.request_id, &answer)?;
            row.answer = Some(answer);
            out.push((row, started));
        }
        Ok(out)
    }
}

/// One line of a timeline: a call, or an event such as a lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    pub at: String,
    pub contact: String,
    pub agent: String,
    /// `call`, or the kind of the event: `diagnosis`, `locked`, `unlocked`.
    pub kind: String,
    /// A call: the operation; an event: its detail.
    pub op: String,
    /// A call: the checked values, as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
    /// A call: the program version that ran, or that runs if a waiting call is allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// A call: the answer, as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// A call: `waiting`, `running` or `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// A call: its request ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// A call that ran: the tool as approved then, as JSON. Only for the sentence.
    #[serde(skip)]
    pub tool: Option<String>,
    /// A waiting call the person allowed: it waits for the call before it.
    #[serde(skip)]
    pub allowed: bool,
}

/// A call this computer sent to a contact's task or diagnosis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorCall {
    pub id: String,
    pub contact: String,
    pub agent: String,
    pub from_agent: String,
    pub op: String,
}

impl Store {
    // ---------- the diagnosis and the lock ----------

    pub fn diagnosis(&self, contact: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT tool FROM diagnosis WHERE contact = ?1 ORDER BY tool")?;
        Ok(stmt.query_map([contact], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Takes one tool out of a contact's toolbox and its diagnosis. The delivered programs
    /// stay, as the evidence of what ran. Returns false if it has no such tool.
    pub fn remove_tool(&self, contact: &str, name: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute("DELETE FROM toolbox WHERE contact = ?1 AND name = ?2", params![contact, name])?;
        tx.execute("DELETE FROM diagnosis WHERE contact = ?1 AND tool = ?2", params![contact, name])?;
        tx.commit()?;
        Ok(n == 1)
    }

    /// Clears the diagnosis and "may propose tasks" of contacts that are gone or no longer
    /// linked, with or without tasks. Returns how many contacts it cleared.
    pub fn clear_gone_contacts(&self) -> Result<usize> {
        let conn = self.conn();
        let gone = "contact NOT IN (SELECT device_id FROM contacts WHERE state = 'accepted')";
        let a = conn.execute(&format!("DELETE FROM diagnosis WHERE {gone}"), [])?;
        let b =
            conn.execute("UPDATE contacts SET may_propose = 0 WHERE may_propose = 1 AND state != 'accepted'", [])?;
        Ok(a + b)
    }

    /// Replaces a contact's diagnosis.
    pub fn set_diagnosis(&self, contact: &str, tools: &[String]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM diagnosis WHERE contact = ?1", [contact])?;
        for t in tools {
            tx.execute("INSERT OR IGNORE INTO diagnosis (contact, tool) VALUES (?1, ?2)", params![contact, t])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Locks or unlocks everything from a contact. Returns false if nothing changed.
    pub fn set_locked(&self, contact: &str, on: bool) -> Result<bool> {
        let n = if on {
            self.conn().execute(
                "UPDATE contacts SET locked_at = ?2 WHERE device_id = ?1 AND locked_at IS NULL",
                params![contact, now()],
            )?
        } else {
            self.conn().execute(
                "UPDATE contacts SET locked_at = NULL WHERE device_id = ?1 AND locked_at IS NOT NULL",
                [contact],
            )?
        };
        Ok(n == 1)
    }

    pub fn record_task_event(&self, contact: &str, agent: &str, kind: &str, detail: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO task_events (contact, agent, kind, detail, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![contact, agent, kind, detail, super::now_precise()],
        )?;
        Ok(())
    }

    /// The values and the program version of a call that starts.
    pub fn set_call_details(
        &self,
        contact: &str,
        agent: &str,
        request_id: &str,
        params_json: &str,
        tool: &Tool,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE task_calls SET params = ?4, sha256 = ?5, tool = ?6 WHERE contact = ?1 AND agent = ?2 AND request_id = ?3",
            params![contact, agent, request_id, params_json, tool.sha256, serde_json::to_string(tool)?],
        )?;
        Ok(())
    }

    /// For a call answered without a run: the tool and the values as they were then, for the
    /// timeline. No program version: nothing ran.
    pub fn set_call_tool(
        &self,
        contact: &str,
        agent: &str,
        request_id: &str,
        params_json: &str,
        tool: &Tool,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE task_calls SET params = ?4, tool = ?5 WHERE contact = ?1 AND agent = ?2 AND request_id = ?3",
            params![contact, agent, request_id, params_json, serde_json::to_string(tool)?],
        )?;
        Ok(())
    }

    /// The timeline of an agent, oldest first, of one contact or of all: every call and every
    /// event.
    pub fn timeline(&self, agent: &str, contact: Option<&str>) -> Result<Vec<TimelineEntry>> {
        self.timeline_since(agent, contact, None)
    }

    /// As [`Store::timeline`], from `since` on, compared as text as the conversation does.
    pub fn timeline_since(
        &self,
        agent: &str,
        contact: Option<&str>,
        since: Option<&str>,
    ) -> Result<Vec<TimelineEntry>> {
        self.timeline_rows(agent, contact, since, false)
    }

    /// The newest entry from `since` that the conversation shows as a line: no call that waits,
    /// no question what the contact may do, no end of a task, no lock told by each task.
    /// `None` if there is none.
    pub fn timeline_newest(&self, agent: &str, contact: &str, since: &str) -> Result<Option<TimelineEntry>> {
        Ok(self.timeline_rows(agent, Some(contact), Some(since), true)?.pop())
    }

    fn timeline_rows(
        &self,
        agent: &str,
        contact: Option<&str>,
        since: Option<&str>,
        newest: bool,
    ) -> Result<Vec<TimelineEntry>> {
        let conn = self.conn();
        let (call_extra, event_extra) = if newest {
            (
                // By time, not as text: some times carry milliseconds and some do not.
                " AND state != 'waiting' AND op != 'help' ORDER BY julianday(coalesce(started_at, finished_at, created_at)) DESC, rowid DESC LIMIT 1",
                " AND kind NOT IN ('ended', 'contact_locked', 'contact_unlocked') ORDER BY julianday(at) DESC, rowid DESC LIMIT 1",
            )
        } else {
            ("", "")
        };
        let mut out: Vec<TimelineEntry> = {
            let mut stmt = conn.prepare(
                // A call that ended without starting ran no program version.
                &("SELECT coalesce(started_at, finished_at, created_at), contact, agent, op, params,
                        CASE WHEN state = 'done' AND started_at IS NULL THEN NULL ELSE sha256 END,
                        answer, state, request_id, tool,
                        approval IN (SELECT seq FROM approvals WHERE state = 'allowed') FROM task_calls
                 WHERE agent = ?1 AND (?2 IS NULL OR contact = ?2)
                   AND (?3 IS NULL OR coalesce(started_at, finished_at, created_at) >= ?3)"
                    .to_owned()
                    + call_extra),
            )?;
            stmt.query_map(params![agent, contact, since], |r| {
                Ok(TimelineEntry {
                    at: r.get(0)?,
                    contact: r.get(1)?,
                    agent: r.get(2)?,
                    kind: "call".into(),
                    op: r.get(3)?,
                    params: r.get(4)?,
                    sha256: r.get(5)?,
                    answer: r.get(6)?,
                    state: r.get(7)?,
                    request: r.get(8)?,
                    tool: r.get(9)?,
                    allowed: r.get::<_, Option<bool>>(10)?.unwrap_or(false),
                })
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let mut stmt = conn.prepare(
            &("SELECT at, contact, agent, kind, detail FROM task_events
               WHERE agent = ?1 AND (?2 IS NULL OR contact = ?2) AND (?3 IS NULL OR at >= ?3)"
                .to_owned()
                + event_extra),
        )?;
        let events = stmt.query_map(params![agent, contact, since], |r| {
            Ok(TimelineEntry {
                at: r.get(0)?,
                contact: r.get(1)?,
                agent: r.get(2)?,
                kind: r.get(3)?,
                op: r.get(4)?,
                params: None,
                sha256: None,
                answer: None,
                state: None,
                request: None,
                tool: None,
                allowed: false,
            })
        })?;
        for e in events {
            out.push(e?);
        }
        // By time; written to the millisecond, so that what happened in one second keeps its
        // order. A tie keeps calls before events.
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).map(|t| t.timestamp_millis()).unwrap_or(0);
        out.sort_by_key(|e| at(&e.at));
        Ok(out)
    }

    // ---------- the operator's calls ----------

    pub fn insert_operator_call(&self, c: &OperatorCall, params_json: &str) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO operator_calls (id, contact, agent, from_agent, op, params, sent_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![c.id, c.contact, c.agent, c.from_agent, c.op, params_json, now()],
        )?;
        Ok(())
    }

    /// The calls `from_agent` sent to `contact`, or everyone here, oldest first, with their values
    /// (JSON) and when they were sent.
    pub fn operator_calls_of(
        &self,
        contact: &str,
        from_agent: Option<&str>,
    ) -> Result<Vec<(OperatorCall, String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, contact, agent, from_agent, op, params, sent_at FROM operator_calls
             WHERE contact = ?1 AND (?2 IS NULL OR from_agent = ?2) ORDER BY sent_at, rowid",
        )?;
        Ok(stmt
            .query_map(params![contact, from_agent], |r| {
                Ok((
                    OperatorCall {
                        id: r.get(0)?,
                        contact: r.get(1)?,
                        agent: r.get(2)?,
                        from_agent: r.get(3)?,
                        op: r.get(4)?,
                    },
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn operator_call(&self, id: &str) -> Result<Option<OperatorCall>> {
        Ok(self
            .conn()
            .query_row("SELECT id, contact, agent, from_agent, op FROM operator_calls WHERE id = ?1", [id], |r| {
                Ok(OperatorCall {
                    id: r.get(0)?,
                    contact: r.get(1)?,
                    agent: r.get(2)?,
                    from_agent: r.get(3)?,
                    op: r.get(4)?,
                })
            })
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.db")).unwrap();
        (dir, store)
    }

    fn tool(name: &str, sha: Option<&str>) -> Tool {
        let mut v = json!({ "name": name, "kind": "read", "label": "Read", "run": ["/bin/true"] });
        if let Some(sha) = sha {
            v["source"] = json!("tools/x.sh");
            v["sha256"] = json!(sha);
            v["run"] = json!(["/bin/sh", "{program}"]);
        }
        Tool::from_value(&v).unwrap()
    }

    #[test]
    fn a_proposal_waits_and_an_approval_fills_the_toolbox() {
        let (_d, s) = store();
        let sha = "a".repeat(64);
        let body =
            ToolsProposal { tools: vec![tool("one", Some(&sha)), tool("two", None)], remove: vec![], task: None };
        let seq = s.insert_proposal("ben", "r1", "dev", &body, "2999-01-01T00:00:00Z").unwrap().unwrap();
        assert_eq!(s.insert_proposal("ben", "r1", "dev", &body, "2999-01-01T00:00:00Z").unwrap(), None, "once");
        s.store_tool_version("ben", &sha, "#!/bin/sh\n", "dev").unwrap();
        let approval = s.open_proposal(seq).unwrap().unwrap();
        assert_eq!(s.open_proposal(seq).unwrap(), None, "opened once");
        assert_eq!(s.proposal_of_approval(approval).unwrap().unwrap().seq, seq);
        assert!(s.waiting_approvals().unwrap().iter().any(|a| a.seq == approval && a.kind == "proposal"));
        assert!(s.toolbox("ben").unwrap().is_empty(), "nothing before the approval");

        assert!(s.decide_proposal(approval, Decided::Approved).unwrap());
        assert!(!s.decide_proposal(approval, Decided::Declined).unwrap(), "the first decision counts");
        let names: Vec<String> = s.toolbox("ben").unwrap().into_iter().map(|t| t.tool.name).collect();
        assert_eq!(names, ["one", "two"]);
        let v = s.tool_version("ben", &sha).unwrap().unwrap();
        assert_eq!(v.approval, Some(approval));
        assert!(s.toolbox("anna").unwrap().is_empty(), "one toolbox per contact");
        assert_eq!(s.proposal(seq).unwrap().unwrap().state, ProposalState::Approved);

        // Removing a tool.
        let body = ToolsProposal { tools: vec![], remove: vec!["two".into()], task: None };
        let seq = s.insert_proposal("ben", "r2", "dev", &body, "2999-01-01T00:00:00Z").unwrap().unwrap();
        let approval = s.open_proposal(seq).unwrap().unwrap();
        assert!(s.decide_proposal(approval, Decided::Approved).unwrap());
        assert_eq!(s.toolbox("ben").unwrap().len(), 1);
    }

    #[test]
    fn declined_refused_and_expired_proposals_change_nothing() {
        let (_d, s) = store();
        let body = ToolsProposal { tools: vec![tool("one", None)], remove: vec![], task: None };
        let seq = s.insert_proposal("ben", "r1", "dev", &body, "2999-01-01T00:00:00Z").unwrap().unwrap();
        let approval = s.open_proposal(seq).unwrap().unwrap();
        assert!(s.decide_proposal(approval, Decided::Declined).unwrap());
        assert!(s.toolbox("ben").unwrap().is_empty());

        let seq = s.insert_proposal("ben", "r2", "dev", &body, "2999-01-01T00:00:00Z").unwrap().unwrap();
        assert!(s.refuse_proposal(seq, "bad_program", "No.").unwrap());
        assert_eq!(s.open_proposal(seq).unwrap(), None, "a refused one never waits");

        let seq = s.insert_proposal("ben", "r3", "dev", &body, "2000-01-01T00:00:00Z").unwrap().unwrap();
        let approval = s.open_proposal(seq).unwrap().unwrap();
        let expired = s.expire_proposals().unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].state, ProposalState::Expired);
        assert!(!s.decide_proposal(approval, Decided::Approved).unwrap());
        assert!(s.toolbox("ben").unwrap().is_empty());
    }

    #[test]
    fn a_call_is_stored_once_and_counts_toward_the_limit() {
        let (_d, s) = store();
        assert_eq!(s.call_slot("ben", "diagnose", "r1").unwrap(), CallSlot::New);
        assert_eq!(s.start_call("ben", "diagnose", "r1", "dev", "x", 2).unwrap(), Some(true));
        assert_eq!(s.call_slot("ben", "diagnose", "r1").unwrap(), CallSlot::Running);
        assert_eq!(s.start_call("ben", "diagnose", "r1", "dev", "x", 2).unwrap(), None, "known");
        s.finish_call("ben", "diagnose", "r1", "{}").unwrap();
        assert_eq!(s.call_slot("ben", "diagnose", "r1").unwrap(), CallSlot::Answered("{}".into()));
        assert!(s.answer_call("ben", "diagnose", "r2", "dev", "x", "{\"ok\":false}").unwrap());
        assert!(!s.answer_call("ben", "diagnose", "r2", "dev", "x", "other").unwrap());
        assert_eq!(s.start_call("ben", "diagnose", "r3", "dev", "x", 2).unwrap(), Some(true));
        assert_eq!(
            s.start_call("ben", "diagnose", "r4", "dev", "x", 2).unwrap(),
            Some(false),
            "a refusal does not count"
        );
        assert_eq!(s.start_call("anna", "diagnose", "r4", "dev", "x", 2).unwrap(), Some(true), "per contact");
        let ended = s.interrupt_calls(|op, _| format!("ended {op}")).unwrap();
        assert_eq!(ended.len(), 2);
        assert!(ended.iter().all(|(_, started)| *started));
        assert_eq!(s.call_slot("ben", "diagnose", "r3").unwrap(), CallSlot::Answered("ended x".into()));
    }

    #[test]
    fn a_tool_that_no_longer_reads_leaves_the_diagnosis() {
        let (_d, s) = store();
        let body = ToolsProposal { tools: vec![tool("one", None), tool("two", None)], remove: vec![], task: None };
        let seq = s.insert_proposal("ben", "r1", "dev", &body, "2999-01-01T00:00:00Z").unwrap().unwrap();
        assert!(s.decide_proposal(s.open_proposal(seq).unwrap().unwrap(), Decided::Approved).unwrap());
        s.set_diagnosis("ben", &["one".into(), "two".into()]).unwrap();
        let mut changed = tool("one", None);
        changed.kind = crate::tasks::toolbox::Kind::Change;
        let body = ToolsProposal { tools: vec![changed], remove: vec!["two".into()], task: None };
        let seq = s.insert_proposal("ben", "r2", "dev", &body, "2999-01-01T00:00:00Z").unwrap().unwrap();
        assert!(s.decide_proposal(s.open_proposal(seq).unwrap().unwrap(), Decided::Approved).unwrap());
        assert!(s.diagnosis("ben").unwrap().is_empty());
    }

    #[test]
    fn klopf_agents_and_the_switch() {
        let (_d, s) = store();
        assert!(s.add_klopf_agent("tasks", "Proposals").unwrap());
        assert!(s.add_klopf_agent("tasks", "Proposals").unwrap(), "again");
        assert!(s.is_klopf_agent("tasks").unwrap());
        s.add_agent("diagnose", "mine").unwrap();
        assert!(!s.add_klopf_agent("diagnose", "Diagnosis").unwrap(), "an own agent keeps its name");
        assert!(!s.is_klopf_agent("diagnose").unwrap());
        assert!(!s.may_propose("ben").unwrap());
        assert!(!s.set_may_propose("ben", true).unwrap(), "no such contact");
    }
}
