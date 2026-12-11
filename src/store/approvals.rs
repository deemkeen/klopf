//! Approvals: the person's decision on one read of an "Ask me first" file (SPEC-STAGE2,
//! "Approvals"). An approval is the stored outcome of its request, `approval:<seq>` under
//! `seen_requests`, so a repeat of the request finds it and no second approval is made.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};

use super::Store;
use crate::proto::msg::now;

/// The outcome stored for a read that waits for the person: `approval:<seq>`.
pub const APPROVAL_PREFIX: &str = "approval:";
/// At most this many approvals of one contact wait at the same time.
pub const MAX_WAITING: u64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalState {
    Waiting,
    Allowed,
    Declined,
    Expired,
}

impl ApprovalState {
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalState::Waiting => "waiting",
            ApprovalState::Allowed => "allowed",
            ApprovalState::Declined => "declined",
            ApprovalState::Expired => "expired",
        }
    }

    fn parse(s: &str) -> ApprovalState {
        match s {
            "allowed" => ApprovalState::Allowed,
            "declined" => ApprovalState::Declined,
            "expired" => ApprovalState::Expired,
            _ => ApprovalState::Waiting,
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub seq: i64,
    pub contact: String,
    pub request_id: String,
    pub grant_id: String,
    /// The contact's agent that asks.
    pub peer_agent: String,
    pub path: String,
    #[serde(serialize_with = "state_str")]
    pub state: ApprovalState,
    pub deadline: String,
    pub created_at: String,
    pub decided_at: Option<String>,
    /// `read`, `proposal` for a proposal of tools or a task, or `call` for a call that waits.
    pub kind: String,
    /// The proposal it decides.
    pub proposal: Option<i64>,
    /// A call: the task it is for.
    pub task: Option<String>,
}

fn state_str<S: serde::Serializer>(s: &ApprovalState, ser: S) -> std::result::Result<S::Ok, S::Error> {
    ser.serialize_str(s.as_str())
}

impl Approval {
    /// Waiting, and its deadline has not passed.
    pub fn is_open(&self) -> bool {
        self.state == ApprovalState::Waiting && self.deadline.as_str() > now().as_str()
    }
}

const COLUMNS: &str = "seq, contact, request_id, grant_id, peer_agent, path, state, deadline, created_at, decided_at, kind, proposal, task";

fn row(r: &Row<'_>) -> rusqlite::Result<Approval> {
    Ok(Approval {
        seq: r.get(0)?,
        contact: r.get(1)?,
        request_id: r.get(2)?,
        grant_id: r.get(3)?,
        peer_agent: r.get(4)?,
        path: r.get(5)?,
        state: ApprovalState::parse(&r.get::<_, String>(6)?),
        deadline: r.get(7)?,
        created_at: r.get(8)?,
        decided_at: r.get(9)?,
        kind: r.get(10)?,
        proposal: r.get(11)?,
        task: r.get(12)?,
    })
}

/// What a read of an "Ask me first" file stores.
#[derive(Debug, Clone)]
pub struct NewApproval<'a> {
    pub contact: &'a str,
    pub request_id: &'a str,
    pub grant_id: &'a str,
    pub peer_agent: &'a str,
    pub path: &'a str,
    /// The request's deadline, as a normalized time.
    pub deadline: &'a str,
}

/// How an approval was opened.
#[derive(Debug, Clone, PartialEq)]
pub enum Opened {
    New(i64),
    /// The pair of contact and `id` was known already: its stored outcome.
    Known(String),
    /// [`MAX_WAITING`] approvals of this contact wait already. Nothing was stored.
    Full,
}

impl Store {
    /// Stores an approval and makes it the outcome of its request, in one transaction.
    pub fn open_approval(&self, a: &NewApproval<'_>) -> Result<Opened> {
        let now = now();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let known: Option<String> = tx
            .query_row(
                "SELECT outcome FROM seen_requests WHERE contact = ?1 AND request_id = ?2",
                params![a.contact, a.request_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(known) = known {
            return Ok(Opened::Known(known));
        }
        let waiting: i64 = tx.query_row(
            "SELECT count(*) FROM approvals WHERE contact = ?1 AND kind = 'read' AND state = 'waiting' AND deadline > ?2",
            params![a.contact, now],
            |r| r.get(0),
        )?;
        if waiting as u64 >= MAX_WAITING {
            return Ok(Opened::Full);
        }
        tx.execute(
            "INSERT INTO approvals (contact, request_id, grant_id, peer_agent, path, state, deadline, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'waiting', ?6, ?7)",
            params![a.contact, a.request_id, a.grant_id, a.peer_agent, a.path, a.deadline, now],
        )?;
        let seq = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO seen_requests (contact, request_id, outcome, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![a.contact, a.request_id, format!("{APPROVAL_PREFIX}{seq}"), now],
        )?;
        tx.commit()?;
        Ok(Opened::New(seq))
    }

    pub fn approval(&self, seq: i64) -> Result<Option<Approval>> {
        Ok(self.conn().query_row(&format!("SELECT {COLUMNS} FROM approvals WHERE seq = ?1"), [seq], row).optional()?)
    }

    /// The approvals that wait for the person, oldest first. Only those whose deadline has not
    /// passed and, for a read, whose grant is still active: the others can no longer be served.
    pub fn waiting_approvals(&self) -> Result<Vec<Approval>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM approvals a WHERE a.state = 'waiting' AND a.deadline > ?1
               AND (a.kind IN ('proposal', 'call')
                    OR EXISTS (SELECT 1 FROM grants g WHERE g.direction = 'given' AND g.id = a.grant_id
                               AND g.contact = a.contact AND g.state = 'active'))
             ORDER BY a.seq",
            COLUMNS.split(", ").map(|c| format!("a.{c}")).collect::<Vec<_>>().join(", ")
        ))?;
        Ok(stmt.query_map([now()], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The reads of a contact that were decided or expired since a time, oldest first: the
    /// event lines of a conversation.
    pub fn decided_reads(&self, contact: &str, since: &str) -> Result<Vec<Approval>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM approvals
             WHERE contact = ?1 AND kind = 'read' AND state != 'waiting' AND coalesce(decided_at, deadline) >= ?2
             ORDER BY seq"
        ))?;
        Ok(stmt.query_map(params![contact, since], row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn count_waiting_approvals(&self) -> Result<u64> {
        Ok(self.waiting_approvals()?.len() as u64)
    }

    /// Allows or declines an approval that is still open. Returns false if it is not.
    pub fn decide_approval(&self, seq: i64, allow: bool) -> Result<bool> {
        let now = now();
        let n = self.conn().execute(
            "UPDATE approvals SET state = ?2, decided_at = ?3
             WHERE seq = ?1 AND kind = 'read' AND state = 'waiting' AND deadline > ?3",
            params![seq, if allow { "allowed" } else { "declined" }, now],
        )?;
        Ok(n == 1)
    }

    /// Marks the approvals whose deadline has passed without a decision as expired.
    pub fn expire_approvals(&self) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE approvals SET state = 'expired', decided_at = ?1
             WHERE kind = 'read' AND state = 'waiting' AND deadline <= ?1",
            [now()],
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

    fn later() -> String {
        (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    fn new<'a>(id: &'a str, deadline: &'a str) -> NewApproval<'a> {
        NewApproval {
            contact: "anna",
            request_id: id,
            grant_id: "g-1",
            peer_agent: "tax",
            path: "private/bank.pdf",
            deadline,
        }
    }

    #[test]
    fn an_approval_is_the_outcome_of_its_request_once() {
        let (_d, s) = store();
        let deadline = later();
        let Opened::New(seq) = s.open_approval(&new("r1", &deadline)).unwrap() else { panic!() };
        assert_eq!(s.open_approval(&new("r1", &deadline)).unwrap(), Opened::Known(format!("approval:{seq}")));
        assert_eq!(s.seen_outcome("anna", "r1").unwrap(), Some(format!("approval:{seq}")));
        let a = s.approval(seq).unwrap().unwrap();
        assert!(a.is_open());
        assert_eq!((a.path.as_str(), a.peer_agent.as_str()), ("private/bank.pdf", "tax"));
    }

    #[test]
    fn at_most_twenty_wait_per_contact() {
        let (_d, s) = store();
        let deadline = later();
        let ids: Vec<String> = (0..21).map(|i| format!("r{i}")).collect();
        for id in &ids[..20] {
            assert!(matches!(s.open_approval(&new(id, &deadline)).unwrap(), Opened::New(_)));
        }
        assert_eq!(s.open_approval(&new(&ids[20], &deadline)).unwrap(), Opened::Full);
        assert_eq!(s.seen_outcome("anna", &ids[20]).unwrap(), None, "nothing stored for a full list");
        // Another contact has its own twenty.
        let other = NewApproval { contact: "carl", ..new("r0", &deadline) };
        assert!(matches!(s.open_approval(&other).unwrap(), Opened::New(_)));
        // A decided one makes room.
        assert!(s.decide_approval(1, false).unwrap());
        assert!(matches!(s.open_approval(&new(&ids[20], &deadline)).unwrap(), Opened::New(_)));
    }

    #[test]
    fn a_decision_counts_once_and_only_before_the_deadline() {
        let (_d, s) = store();
        let deadline = later();
        let Opened::New(seq) = s.open_approval(&new("r1", &deadline)).unwrap() else { panic!() };
        assert!(s.decide_approval(seq, true).unwrap());
        assert!(!s.decide_approval(seq, false).unwrap(), "the first decision counts");
        assert_eq!(s.approval(seq).unwrap().unwrap().state, ApprovalState::Allowed);

        let Opened::New(old) = s.open_approval(&new("r2", "2020-01-01T00:00:00Z")).unwrap() else { panic!() };
        assert!(!s.decide_approval(old, true).unwrap(), "too late");
        assert_eq!(s.expire_approvals().unwrap(), 1);
        assert_eq!(s.approval(old).unwrap().unwrap().state, ApprovalState::Expired);
    }
}
