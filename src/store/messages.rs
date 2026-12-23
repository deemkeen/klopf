//! Messages: the outbox, the inbox, and what each contact has already sent us.
//!
//! One table holds both directions. `seq` is the local key. An incoming message is stored once
//! per pair of contact and request `id`, together with the outcome in `seen_requests`, in one
//! transaction.
//!
//! The inbox cursor moves over `inbox_pos`, not `seq` (Stage 3). A message gets its position
//! from one counter when it enters an inbox, so one that enters later than it arrived, such as
//! a held message that is passed on, comes after everything an agent has already read.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::Store;
use crate::proto::msg::now;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    In,
    Out,
}

/// States of an outgoing message. Incoming messages are stored as `received`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutState {
    /// The contact's hold switch is on: waits for the person's Send.
    Held,
    Queued,
    Done,
    Rejected,
    Expired,
}

impl OutState {
    pub fn as_str(self) -> &'static str {
        match self {
            OutState::Held => "held",
            OutState::Queued => "queued",
            OutState::Done => "done",
            OutState::Rejected => "rejected",
            OutState::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub seq: i64,
    pub id: String,
    pub direction: Direction,
    /// The other device.
    pub contact: String,
    pub from_agent: String,
    pub to_agent: String,
    /// For incoming messages: text from another device. Escape before showing.
    pub text: String,
    pub reply_to: Option<String>,
    /// `queued`, `done`, `rejected` or `expired` going out; `received` coming in.
    pub state: String,
    pub deadline: String,
    pub next_try_at: Option<String>,
    pub created_at: String,
    pub done_at: Option<String>,
    pub tries: u32,
    /// The error code that rejected an outgoing message.
    pub error: Option<String>,
    /// The label of the shared folder a message points to, and the path in it.
    pub ref_label: Option<String>,
    pub ref_path: Option<String>,
    /// For an incoming message in an inbox: its place there. The inbox cursor moves over it.
    pub inbox_pos: Option<i64>,
    /// An answer whose sender says that what was asked did not work (SPEC-STATUS).
    pub failed: bool,
    /// Going out: what the contact's Klopf last said became of it, and until when it holds.
    /// Read it with [`Message::progress`].
    #[serde(skip)]
    pub progress: Option<String>,
    #[serde(skip)]
    pub progress_until: Option<String>,
}

/// What became of a message that started an agent, as the Klopf of that agent says
/// (SPEC-STATUS). A claim: nothing follows from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progressed {
    Working,
    /// The run ended without an answer.
    Finished,
    /// The run failed, ran out of time or could not start.
    Stopped,
}

impl Progressed {
    pub fn as_str(self) -> &'static str {
        match self {
            Progressed::Working => "working",
            Progressed::Finished => "finished",
            Progressed::Stopped => "stopped",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Progressed::Working, Progressed::Finished, Progressed::Stopped].into_iter().find(|p| p.as_str() == s)
    }
}

impl Message {
    /// Coming in: whether it waited for the person before it entered the inbox.
    pub fn was_held(&self) -> bool {
        self.direction.is_in() && self.done_at.as_deref() != Some(self.created_at.as_str())
    }

    /// What became of it, unless that ran out of time or an answer came.
    pub fn progress(&self) -> Option<Progressed> {
        let state = Progressed::parse(self.progress.as_deref()?)?;
        let over = state == Progressed::Working && self.progress_until.as_deref().is_none_or(|u| u <= now().as_str());
        (!over).then_some(state)
    }
}

pub(super) const COLUMNS: &str = "seq, id, direction, contact, from_agent, to_agent, text, reply_to, state, deadline, next_try_at, created_at, done_at, tries, error, ref_label, ref_path, inbox_pos, failed, progress, progress_until";
/// The number of columns in [`COLUMNS`]: the index of a column added after them.
const N_COLUMNS: usize = 21;

pub(super) fn from_row(r: &Row) -> rusqlite::Result<Message> {
    let direction: String = r.get(2)?;
    Ok(Message {
        seq: r.get(0)?,
        id: r.get(1)?,
        direction: if direction == "in" { Direction::In } else { Direction::Out },
        contact: r.get(3)?,
        from_agent: r.get(4)?,
        to_agent: r.get(5)?,
        text: r.get(6)?,
        reply_to: r.get(7)?,
        state: r.get(8)?,
        deadline: r.get(9)?,
        next_try_at: r.get(10)?,
        created_at: r.get(11)?,
        done_at: r.get(12)?,
        tries: r.get::<_, i64>(13)? as u32,
        error: r.get(14)?,
        ref_label: r.get(15)?,
        ref_path: r.get(16)?,
        inbox_pos: r.get(17)?,
        failed: r.get::<_, i64>(18)? != 0,
        progress: r.get(19)?,
        progress_until: r.get(20)?,
    })
}

/// Takes the next number from the counter of inbox positions. Never below a position in use.
fn next_inbox_pos(conn: &rusqlite::Connection) -> rusqlite::Result<i64> {
    let counter: i64 = conn
        .query_row("SELECT CAST(value AS INTEGER) FROM settings WHERE key = ?1", [super::keys::INBOX_POS], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    let used: i64 = conn.query_row("SELECT COALESCE(MAX(inbox_pos), 0) FROM messages", [], |r| r.get(0))?;
    let next = counter.max(used) + 1;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![super::keys::INBOX_POS, next.to_string()],
    )?;
    Ok(next)
}

/// What an incoming request did to the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    /// New: stored in the inbox, with this `seq`.
    New(i64),
    /// New, but the person holds messages from this contact: stored as `held_in`, in no inbox.
    Held(i64),
    /// Seen before: nothing changed. The stored outcome.
    Known,
}

/// The filters of the activity page.
#[derive(Debug, Clone, Default)]
pub struct ActivityFilter {
    /// An own agent: messages it sent or received.
    pub agent: Option<String>,
    /// A contact's device ID.
    pub contact: Option<String>,
    /// Only what Klopf's own agents sent and received, the steps of tasks, or only the rest.
    pub klopf: Option<bool>,
}

/// Sets `thread` for one stored message: the thread of the message it answers, or its own
/// `seq`. A message answers another only with the same contact, between the same two
/// agents, in the other direction. `reply_to` comes from another device for incoming
/// messages, so nothing else counts.
fn set_thread(conn: &rusqlite::Connection, seq: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE messages AS m SET thread = COALESCE(
            (SELECT p.thread FROM messages AS p
             WHERE p.direction <> m.direction AND p.contact = m.contact AND p.id = m.reply_to
               AND p.from_agent = m.to_agent AND p.to_agent = m.from_agent AND p.seq < m.seq),
            m.seq)
         WHERE m.seq = ?1",
        [seq],
    )?;
    Ok(())
}

/// Fills in `thread` for messages stored before conversations existed, oldest first, so a
/// message's parent always has its thread already.
pub(super) fn fill_threads(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let seqs: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT seq FROM messages WHERE thread IS NULL ORDER BY seq")?;
        stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    for seq in seqs {
        set_thread(conn, seq)?;
    }
    Ok(())
}

/// One row of the activity page: the newest message of a conversation, and how many it has.
#[derive(Debug, Clone)]
pub struct ActivityRow {
    pub latest: Message,
    pub count: u32,
}

/// The messages an agent has not fetched yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub agent: String,
    pub count: u64,
    /// The `inbox_pos` of the newest.
    pub upto: i64,
}

pub(super) fn cursor_key(agent: &str) -> String {
    format!("inbox_cursor:{agent}")
}

impl Store {
    // ---------- outgoing ----------

    /// Queues an outgoing message, to be tried at once.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_message(
        &self,
        id: &str,
        contact: &str,
        from_agent: &str,
        to_agent: &str,
        text: &str,
        reply_to: Option<&str>,
        deadline: &str,
    ) -> Result<Message> {
        self.queue_message_with_ref(id, contact, from_agent, to_agent, text, reply_to, false, None, deadline, false)
    }

    /// Queues an outgoing message that may point to a shared file: `(label, path)`. `failed`
    /// marks an answer: what was asked did not work.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_message_with_ref(
        &self,
        id: &str,
        contact: &str,
        from_agent: &str,
        to_agent: &str,
        text: &str,
        reply_to: Option<&str>,
        failed: bool,
        file_ref: Option<(&str, &str)>,
        deadline: &str,
        held: bool,
    ) -> Result<Message> {
        let now = now();
        let conn = self.conn();
        conn.execute(
            "INSERT INTO messages (id, direction, contact, from_agent, to_agent, text, reply_to, state, deadline, next_try_at, created_at, ref_label, ref_path, failed)
             VALUES (?1, 'out', ?2, ?3, ?4, ?5, ?6, ?11, ?7, ?8, ?12, ?9, ?10, ?13)",
            params![
                id,
                contact,
                from_agent,
                to_agent,
                text,
                reply_to,
                deadline,
                (!held).then_some(&now),
                file_ref.map(|r| r.0),
                file_ref.map(|r| r.1),
                if held { OutState::Held.as_str() } else { OutState::Queued.as_str() },
                now,
                failed
            ],
        )?;
        let seq = conn.last_insert_rowid();
        set_thread(&conn, seq)?;
        Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM messages WHERE seq = ?1"), [seq], from_row)?)
    }

    pub fn outgoing(&self, id: &str) -> Result<Option<Message>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM messages WHERE direction = 'out' AND id = ?1"), [id], from_row)
            .optional()?)
    }

    pub fn message(&self, seq: i64) -> Result<Option<Message>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM messages WHERE seq = ?1"), [seq], from_row)
            .optional()?)
    }

    /// Queued messages whose next try is due, oldest first.
    pub fn due_messages(&self, now: &str) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM messages WHERE direction = 'out' AND state = 'queued' AND next_try_at <= ?1 ORDER BY seq"
        ))?;
        let rows = stmt.query_map([now], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The earliest moment the outbox has something to do: a next try or a deadline.
    pub fn next_outbox_event(&self) -> Result<Option<String>> {
        Ok(self.conn().query_row(
            "SELECT min(min(next_try_at, deadline)) FROM messages WHERE direction = 'out' AND state = 'queued'",
            [],
            |r| r.get(0),
        )?)
    }

    /// Ends every queued message whose deadline has passed. Returns how many.
    pub fn expire_messages(&self, now: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE messages SET state = 'expired', done_at = ?1, next_try_at = NULL
             WHERE direction = 'out' AND state = 'queued' AND deadline <= ?1",
            [now],
        )?)
    }

    /// Outgoing messages that wait for the person's Send, oldest first.
    pub fn held_messages(&self) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM messages WHERE direction = 'out' AND state = 'held' ORDER BY seq"
        ))?;
        Ok(stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Send or Discard for a held message. Send starts its deadline. Returns false if it is
    /// not held.
    pub fn decide_held_message(&self, seq: i64, send: bool, deadline: &str) -> Result<bool> {
        let now = now();
        let n = if send {
            self.conn().execute(
                "UPDATE messages SET state = 'queued', deadline = ?2, next_try_at = ?3
                 WHERE seq = ?1 AND direction = 'out' AND state = 'held'",
                params![seq, deadline, now],
            )?
        } else {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            let n = tx.execute(
                "UPDATE messages SET state = 'rejected', error = 'discarded', done_at = ?2
                 WHERE seq = ?1 AND direction = 'out' AND state = 'held'",
                params![seq, now],
            )?;
            if n == 1 {
                tx.execute("DELETE FROM held_files WHERE message = ?1", [seq])?;
            }
            tx.commit()?;
            n
        };
        Ok(n == 1)
    }

    /// Keeps the file of a held message until the person decides.
    pub fn hold_file(&self, seq: i64, name: &str, bytes: &[u8]) -> Result<()> {
        self.conn()
            .execute("INSERT INTO held_files (message, name, bytes) VALUES (?1, ?2, ?3)", params![seq, name, bytes])?;
        Ok(())
    }

    /// The name of that file and its size in bytes. A card and a page ask for it again and again,
    /// and the content can be 10 MiB.
    pub fn held_file_head(&self, seq: i64) -> Result<Option<(String, usize)>> {
        let head = "SELECT name, length(bytes) FROM held_files WHERE message = ?1";
        Ok(self.conn().query_row(head, [seq], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize))).optional()?)
    }

    /// The name and the content of the file that waits with a held message.
    pub fn held_file(&self, seq: i64) -> Result<Option<(String, Vec<u8>)>> {
        Ok(self
            .conn()
            .query_row("SELECT name, bytes FROM held_files WHERE message = ?1", [seq], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    /// The file of a held message is in its folder now: the message points to it, and nothing
    /// waits any more. Returns false if the message is not held.
    pub fn held_file_placed(&self, seq: i64, label: &str, path: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "UPDATE messages SET ref_label = ?2, ref_path = ?3
             WHERE seq = ?1 AND direction = 'out' AND state = 'held'",
            params![seq, label, path],
        )?;
        tx.execute("DELETE FROM held_files WHERE message = ?1", [seq])?;
        tx.commit()?;
        Ok(n == 1)
    }

    /// Ends held messages created before `before`.
    pub fn expire_held_messages(&self, before: &str) -> Result<usize> {
        let conn = self.conn();
        let n = conn.execute(
            "UPDATE messages SET state = 'expired', done_at = ?2
             WHERE direction = 'out' AND state = 'held' AND created_at <= ?1",
            params![before, now()],
        )?;
        conn.execute(
            "DELETE FROM held_files WHERE message NOT IN (SELECT seq FROM messages WHERE state = 'held')",
            [],
        )?;
        Ok(n)
    }

    /// Moves a queued message to `done`, `rejected` or `expired`.
    pub fn finish_message(&self, seq: i64, state: OutState, error: Option<&str>) -> Result<()> {
        self.conn().execute(
            "UPDATE messages SET state = ?2, error = ?3, done_at = ?4, next_try_at = NULL WHERE seq = ?1 AND state = 'queued'",
            params![seq, state.as_str(), error, now()],
        )?;
        Ok(())
    }

    pub fn retry_message(&self, seq: i64, next_try_at: &str, tries: u32) -> Result<()> {
        self.conn().execute(
            "UPDATE messages SET next_try_at = ?2, tries = ?3 WHERE seq = ?1 AND state = 'queued'",
            params![seq, next_try_at, tries],
        )?;
        Ok(())
    }

    /// Queues a sent message again, due now, with the same ID. For tests.
    #[doc(hidden)]
    pub fn queue_again(&self, id: &str) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE messages SET state = 'queued', error = NULL, done_at = NULL, next_try_at = ?2
             WHERE direction = 'out' AND id = ?1",
            params![id, now()],
        )? > 0)
    }

    /// Makes every queued message to a contact due now, for example because it just
    /// connected to us. Returns how many.
    pub fn retry_now(&self, contact: Option<&str>) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE messages SET next_try_at = ?1
             WHERE direction = 'out' AND state = 'queued' AND (?2 IS NULL OR contact = ?2) AND next_try_at > ?1",
            params![now(), contact],
        )?)
    }

    // ---------- incoming ----------

    /// Keeps what the contact says became of our message `id` to it, if it was sent there and no
    /// answer came. `queued` counts too: its result may have got lost on the way. Returns whether
    /// the state is a new one.
    pub fn set_progress(&self, contact: &str, id: &str, state: Progressed, until: Option<&str>) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let found: Option<Message> = tx
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM messages AS m WHERE direction = 'out' AND contact = ?1 AND id = ?2
                     AND state IN ('done', 'queued')
                     AND NOT EXISTS (SELECT 1 FROM messages AS a WHERE a.thread = m.thread AND a.direction = 'in'
                                     AND a.contact = m.contact AND a.reply_to = m.id)"
                ),
                params![contact, id],
                from_row,
            )
            .optional()?;
        let Some(m) = found else { return Ok(false) };
        tx.execute(
            "UPDATE messages SET progress = ?2, progress_until = ?3 WHERE seq = ?1",
            params![m.seq, state.as_str(), until],
        )?;
        tx.commit()?;
        Ok(m.progress() != Some(state))
    }

    /// When the first `working` after `since` ends by itself.
    pub fn next_progress_end(&self, since: &str) -> Result<Option<String>> {
        Ok(self.conn().query_row(
            "SELECT MIN(progress_until) FROM messages
             WHERE direction = 'out' AND progress = 'working' AND progress_until > ?1",
            [since],
            |r| r.get(0),
        )?)
    }

    /// Whether one of our agents answered the contact's message `id`, or its answer is on the way.
    pub fn answer_sent(&self, contact: &str, id: &str) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM messages AS a JOIN messages AS m ON a.thread = m.thread
                            WHERE m.direction = 'in' AND m.contact = ?1 AND m.id = ?2 AND a.direction = 'out'
                            AND a.contact = m.contact AND a.reply_to = m.id)",
            params![contact, id],
            |r| r.get(0),
        )?)
    }

    /// Stores an incoming request once per pair of contact and `id`, and records the
    /// outcome under the pair, in one transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn store_incoming(
        &self,
        contact: &str,
        id: &str,
        from_agent: &str,
        to_agent: &str,
        text: &str,
        reply_to: Option<&str>,
        deadline: &str,
    ) -> Result<Stored> {
        self.store_incoming_with_ref(contact, id, from_agent, to_agent, text, reply_to, false, None, deadline)
    }

    /// As [`Store::store_incoming`], for a message that may point to a shared file.
    #[allow(clippy::too_many_arguments)]
    pub fn store_incoming_with_ref(
        &self,
        contact: &str,
        id: &str,
        from_agent: &str,
        to_agent: &str,
        text: &str,
        reply_to: Option<&str>,
        failed: bool,
        file_ref: Option<(&str, &str)>,
        deadline: &str,
    ) -> Result<Stored> {
        let now = now();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let known: Option<String> = tx
            .query_row(
                "SELECT outcome FROM seen_requests WHERE contact = ?1 AND request_id = ?2",
                params![contact, id],
                |r| r.get(0),
            )
            .optional()?;
        if known.is_some() {
            return Ok(Stored::Known);
        }
        // Read in the same transaction, so a message is held exactly when the switch was on.
        let hold: bool = tx
            .query_row("SELECT hold_incoming FROM contacts WHERE device_id = ?1", [contact], |r| r.get::<_, i64>(0))
            .optional()?
            .is_some_and(|v| v != 0)
            // A note to the person is already where the person reads it.
            && to_agent != super::PERSON;
        let (state, done_at, pos) =
            if hold { ("held_in", None, None) } else { ("received", Some(&now), Some(next_inbox_pos(&tx)?)) };
        tx.execute(
            "INSERT INTO messages (id, direction, contact, from_agent, to_agent, text, reply_to, state, deadline, created_at, done_at, ref_label, ref_path, inbox_pos, failed)
             VALUES (?1, 'in', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                id,
                contact,
                from_agent,
                to_agent,
                text,
                reply_to,
                state,
                deadline,
                now,
                done_at,
                file_ref.map(|r| r.0),
                file_ref.map(|r| r.1),
                pos,
                failed
            ],
        )?;
        let seq = tx.last_insert_rowid();
        set_thread(&tx, seq)?;
        // An answer ends what was said of the message it answers.
        if let Some(asked) = reply_to {
            tx.execute(
                "UPDATE messages SET progress = NULL, progress_until = NULL
                 WHERE direction = 'out' AND contact = ?1 AND id = ?2",
                params![contact, asked],
            )?;
        }
        tx.execute(
            "INSERT INTO seen_requests (contact, request_id, outcome, created_at) VALUES (?1, ?2, 'done', ?3)",
            params![contact, id, now],
        )?;
        tx.commit()?;
        Ok(if hold { Stored::Held(seq) } else { Stored::New(seq) })
    }

    /// Stores an answer of a contact's Klopf to a request of ours (SPEC-TASKS) outside every
    /// inbox: the one who asked waits for it by the ID it sent, and no agent starts.
    #[allow(clippy::too_many_arguments)]
    pub fn store_quiet_answer(
        &self,
        contact: &str,
        id: &str,
        from_agent: &str,
        to_agent: &str,
        text: &str,
        reply_to: &str,
        deadline: &str,
    ) -> Result<Stored> {
        let now = now();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "INSERT INTO seen_requests (contact, request_id, outcome, created_at) VALUES (?1, ?2, 'done', ?3)
             ON CONFLICT DO NOTHING",
            params![contact, id, now],
        )?;
        if n == 0 {
            return Ok(Stored::Known);
        }
        tx.execute(
            "INSERT INTO messages (id, direction, contact, from_agent, to_agent, text, reply_to, state, deadline, created_at, done_at)
             VALUES (?1, 'in', ?2, ?3, ?4, ?5, ?6, 'received', ?7, ?8, ?8)",
            params![id, contact, from_agent, to_agent, text, reply_to, deadline, now],
        )?;
        let seq = tx.last_insert_rowid();
        set_thread(&tx, seq)?;
        tx.commit()?;
        Ok(Stored::New(seq))
    }

    /// The first message a contact sent in answer to our message `id`, unless it is held for
    /// the person ("Show me messages from … first"): then no agent gets it yet.
    pub fn answer_to(&self, contact: &str, id: &str) -> Result<Option<Message>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM messages WHERE direction = 'in' AND contact = ?1 AND reply_to = ?2
                     AND state != 'held_in' ORDER BY seq LIMIT 1"
                ),
                params![contact, id],
                from_row,
            )
            .optional()?)
    }

    /// Whether an answer to our message `id` arrived and is held for the person.
    pub fn answer_held(&self, contact: &str, id: &str) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE direction = 'in' AND contact = ?1 AND reply_to = ?2
             AND state = 'held_in')",
            params![contact, id],
            |r| r.get(0),
        )?)
    }

    /// Records a request as handled. Returns false if it was handled before.
    pub fn mark_seen(&self, contact: &str, id: &str) -> Result<bool> {
        let n = self.conn().execute(
            "INSERT INTO seen_requests (contact, request_id, outcome, created_at) VALUES (?1, ?2, 'done', ?3)
             ON CONFLICT DO NOTHING",
            params![contact, id, now()],
        )?;
        Ok(n == 1)
    }

    /// An incoming message by the contact and the sender's ID.
    pub fn incoming(&self, contact: &str, id: &str) -> Result<Option<Message>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLUMNS} FROM messages WHERE direction = 'in' AND contact = ?1 AND id = ?2"),
                params![contact, id],
                from_row,
            )
            .optional()?)
    }

    /// Incoming messages the person holds, oldest first.
    pub fn held_incoming(&self) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM messages WHERE direction = 'in' AND state = 'held_in' ORDER BY seq"
        ))?;
        Ok(stmt.query_map([], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn count_held_incoming(&self) -> Result<u64> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM messages WHERE direction = 'in' AND state = 'held_in'",
            [],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    /// "Pass on": the held message enters its agent's inbox with the next `inbox_pos`, so a
    /// cursor already past its `seq` still finds it. Returns the message, or None if it is
    /// not held.
    pub fn pass_held_incoming(&self, seq: i64) -> Result<Option<Message>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let held: bool = tx
            .query_row(
                "SELECT 1 FROM messages WHERE seq = ?1 AND direction = 'in' AND state = 'held_in'",
                [seq],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !held {
            return Ok(None);
        }
        let pos = next_inbox_pos(&tx)?;
        tx.execute(
            "UPDATE messages SET state = 'received', done_at = ?2, inbox_pos = ?3 WHERE seq = ?1",
            params![seq, now(), pos],
        )?;
        let m = tx.query_row(&format!("SELECT {COLUMNS} FROM messages WHERE seq = ?1"), [seq], from_row)?;
        tx.commit()?;
        Ok(Some(m))
    }

    /// "Discard" for a held incoming message: it ends, and stays in Activity. Returns false if
    /// it is not held.
    pub fn discard_held_incoming(&self, seq: i64) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE messages SET state = 'discarded', done_at = ?2
             WHERE seq = ?1 AND direction = 'in' AND state = 'held_in'",
            params![seq, now()],
        )?;
        Ok(n == 1)
    }

    /// The stored outcome of a request this contact sent before, if it is still kept.
    pub fn seen_outcome(&self, contact: &str, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT outcome FROM seen_requests WHERE contact = ?1 AND request_id = ?2",
                params![contact, id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Forgets outcomes older than `before`. The messages themselves stay.
    pub fn prune_seen_requests(&self, before: &str) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM seen_requests WHERE created_at < ?1", [before])?)
    }

    /// Incoming messages in one agent's inbox with an `inbox_pos` above `after`, in the order
    /// they entered it.
    pub fn inbox(&self, agent: &str, after: i64, limit: u32) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM messages WHERE direction = 'in' AND to_agent = ?1 AND inbox_pos > ?2
             ORDER BY inbox_pos LIMIT ?3"
        ))?;
        let rows = stmt.query_map(params![agent, after, limit], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The highest `inbox_pos` an agent has fetched.
    pub fn inbox_cursor(&self, agent: &str) -> Result<i64> {
        Ok(self.setting(&cursor_key(agent))?.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    /// Records that an agent fetched up to `pos`. The cursor never goes back.
    pub fn advance_inbox_cursor(&self, agent: &str, pos: i64) -> Result<bool> {
        if pos <= self.inbox_cursor(agent)? {
            return Ok(false);
        }
        self.set_setting(&cursor_key(agent), &pos.to_string())?;
        Ok(true)
    }

    /// Incoming messages no agent has fetched yet. Those to an agent that was deleted do not
    /// count: nobody can fetch them.
    pub fn unread(&self) -> Result<u64> {
        Ok(self.unread_by_agent()?.iter().map(|u| u.count).sum())
    }

    /// The agents with messages they have not fetched yet, by name.
    pub fn unread_by_agent(&self) -> Result<Vec<Unread>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT m.to_agent, COUNT(*), MAX(m.inbox_pos) FROM messages m JOIN agents a ON a.name = m.to_agent
             WHERE m.direction = 'in' AND m.inbox_pos > coalesce(
                (SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'inbox_cursor:' || m.to_agent), 0)
             GROUP BY m.to_agent ORDER BY m.to_agent",
        )?;
        let rows = stmt
            .query_map([], |r| Ok(Unread { agent: r.get(0)?, count: r.get::<_, i64>(1)? as u64, upto: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---------- activity ----------

    /// Conversations in both directions, the one with the newest message first, and whether
    /// there are more. A conversation is between one own agent and one contact's agent, so
    /// the filters keep or drop whole conversations.
    pub fn activity(&self, filter: &ActivityFilter, offset: u32, limit: u32) -> Result<(Vec<ActivityRow>, bool)> {
        let conn = self.conn();
        let columns = COLUMNS.split(", ").map(|c| format!("m.{c}")).collect::<Vec<_>>().join(", ");
        let mut stmt = conn.prepare(&format!(
            "SELECT {columns}, t.n FROM messages AS m
             JOIN (SELECT MAX(seq) AS last, COUNT(*) AS n FROM messages
                   WHERE (?1 IS NULL OR (direction = 'out' AND from_agent = ?1) OR (direction = 'in' AND to_agent = ?1))
                     AND (?2 IS NULL OR contact = ?2)
                     -- The person's own notes live in the conversation with the contact.
                     AND NOT (direction = 'out' AND from_agent = '_person')
                     AND NOT (direction = 'in' AND to_agent = '_person')
                     AND (?5 IS NULL OR ?5 = (CASE direction WHEN 'out' THEN from_agent ELSE to_agent END
                                              IN (SELECT name FROM agents WHERE kind = 'klopf')))
                   GROUP BY thread) AS t ON m.seq = t.last
             ORDER BY m.seq DESC LIMIT ?3 OFFSET ?4"
        ))?;
        let mut rows = stmt
            .query_map(params![filter.agent, filter.contact, limit + 1, offset, filter.klopf], |r| {
                Ok(ActivityRow { latest: from_row(r)?, count: r.get::<_, i64>(N_COLUMNS)? as u32 })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        Ok((rows, more))
    }

    // ---------- the person's notes ----------

    /// What the person sent to `contact`'s agent `to_agent`, oldest first (SPEC-UI, U7).
    pub fn person_requests(&self, contact: &str, to_agent: &str) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM messages WHERE direction = 'out' AND from_agent = ?3 AND to_agent = ?2 AND contact = ?1
             ORDER BY seq"
        ))?;
        Ok(stmt.query_map(params![contact, to_agent, super::PERSON], from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether the person or an own agent ever wrote to an agent of `contact`.
    pub fn wrote_to(&self, contact: &str, to_agent: &str) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE direction = 'out' AND contact = ?1 AND to_agent = ?2)",
            params![contact, to_agent],
            |r| r.get(0),
        )?)
    }

    /// What the person sent to an agent of `contact` as `id`: a request of the person's own
    /// work on that computer (SPEC-UI, U7), not a note to one of the agents there (U9).
    pub fn person_work_request(&self, contact: &str, id: &str) -> Result<Option<Message>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM messages
                     WHERE direction = 'out' AND id = ?1 AND contact = ?2 AND from_agent = ?3 AND {WORK}"
                ),
                params![id, contact, super::PERSON],
                from_row,
            )
            .optional()?)
    }

    /// The agents of `contact` that Klopf runs there for work, as far as this computer knows
    /// from the calls it sent: no one reads a note to them.
    pub fn called_agents(&self, contact: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT DISTINCT agent FROM operator_calls WHERE contact = ?1")?;
        Ok(stmt.query_map([contact], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The answers of `contact`'s `tasks` to anyone here, as they came.
    pub fn task_answers(&self, contact: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT text FROM messages WHERE direction = 'in' AND contact = ?1 AND from_agent = ?2 AND reply_to IS NOT NULL",
        )?;
        Ok(stmt
            .query_map(params![contact, crate::tasks::TASKS_AGENT], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The person's notes with a contact since a time, oldest first (SPEC-UI, U6): what the
    /// person wrote, also to one of the contact's agents (U9), and what the contact's person
    /// or agents wrote to the person.
    pub fn person_notes(&self, contact: &str, since: &str) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM messages WHERE direction = 'out' AND from_agent = ?3 AND contact = ?1 AND created_at >= ?2 AND NOT {WORK}
             UNION ALL
             SELECT {COLUMNS} FROM messages WHERE direction = 'in' AND to_agent = ?3 AND contact = ?1 AND created_at >= ?2 AND {NOT_WORK}
             ORDER BY seq",
            NOT_WORK = not_work("?3")
        ))?;
        Ok(stmt.query_map(params![contact, since, super::PERSON], from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest note to or from the person in a conversation since `since`.
    pub fn last_person_note(&self, contact: &str, since: &str) -> Result<Option<Message>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM messages WHERE direction = 'out' AND from_agent = ?3 AND contact = ?1 AND created_at >= ?2 AND NOT {WORK}
                     UNION ALL
                     SELECT {COLUMNS} FROM messages WHERE direction = 'in' AND to_agent = ?3 AND contact = ?1 AND created_at >= ?2 AND {NOT_WORK}
                     ORDER BY seq DESC LIMIT 1",
                    NOT_WORK = not_work("?3")
                ),
                params![contact, since, super::PERSON],
                from_row,
            )
            .optional()?)
    }

    /// How many notes to the person from a contact since `since` came after the message
    /// `seq`, and the newest one's seq.
    pub fn person_notes_after(&self, contact: &str, since: &str, seq: i64) -> Result<(u64, Option<i64>)> {
        Ok(self.conn().query_row(
            &format!(
                "SELECT COUNT(*), MAX(seq) FROM messages
                 WHERE direction = 'in' AND to_agent = ?2 AND contact = ?1 AND seq > ?3 AND created_at >= ?4 AND {}",
                not_work("?2")
            ),
            params![contact, super::PERSON, seq, since],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
        )?)
    }

    /// The notes to the person from a contact since `since` that point to a file, oldest first.
    pub fn person_file_notes(&self, contact: &str, since: &str) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM messages
             WHERE direction = 'in' AND to_agent = ?2 AND contact = ?1 AND created_at >= ?3 AND ref_path IS NOT NULL
               AND {}
             ORDER BY seq",
            not_work("?2")
        ))?;
        Ok(stmt.query_map(params![contact, super::PERSON, since], from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    // ---------- conversation ----------

    /// The message `m` answers, by the rule of [`set_thread`].
    pub fn answered_by(&self, m: &Message) -> Result<Option<Message>> {
        let Some(reply_to) = &m.reply_to else { return Ok(None) };
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM messages
                     WHERE direction = ?1 AND contact = ?2 AND id = ?3 AND from_agent = ?4 AND to_agent = ?5 AND seq < ?6"
                ),
                params![m.direction.other().as_str(), m.contact, reply_to, m.to_agent, m.from_agent, m.seq],
                from_row,
            )
            .optional()?)
    }

    /// The conversation `m` belongs to, oldest first: at most `limit` messages around `m`.
    /// A message without replies is a conversation of one.
    pub fn conversation(&self, m: &Message, limit: usize) -> Result<Vec<Message>> {
        let half = (limit / 2) as i64;
        let conn = self.conn();
        let thread: i64 =
            conn.query_row("SELECT COALESCE(thread, seq) FROM messages WHERE seq = ?1", [m.seq], |r| r.get(0))?;
        let mut before = conn
            .prepare(&format!(
                "SELECT {COLUMNS} FROM messages WHERE thread = ?1 AND seq < ?2 ORDER BY seq DESC LIMIT ?3"
            ))?
            .query_map(params![thread, m.seq, limit as i64], from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let after = conn
            .prepare(&format!("SELECT {COLUMNS} FROM messages WHERE thread = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3"))?
            .query_map(params![thread, m.seq, limit as i64], from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Half the lines before the open message, unless there are fewer after it.
        let room_before = (limit as i64 - 1 - (after.len() as i64).min(half)).max(0) as usize;
        before.truncate(room_before);
        before.reverse();
        let room_after = limit.saturating_sub(before.len() + 1);
        let mut all = before;
        all.push(m.clone());
        all.extend(after.into_iter().take(room_after));
        Ok(all)
    }

    pub fn count_messages(&self) -> Result<u64> {
        let n: i64 = self.conn().query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
        Ok(n as u64)
    }
}

impl Direction {
    pub fn is_in(self) -> bool {
        self == Direction::In
    }

    pub fn other(self) -> Direction {
        match self {
            Direction::In => Direction::Out,
            Direction::Out => Direction::In,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Direction::In => "in",
            Direction::Out => "out",
        }
    }
}

/// What the person sends for work on a contact's computer (SPEC-UI, U7): a request to its
/// `tasks`, or a call. Anything else the person sends is a note.
const WORK: &str = "(to_agent = 'tasks' OR id IN (SELECT id FROM operator_calls))";

/// A message to the person that answers the person's own work on a contact's computer
/// (SPEC-UI, U7) is no note: it replies to a request or a call the person sent there.
/// `p` is the SQL parameter that holds the person's mailbox.
fn not_work(p: &str) -> String {
    format!(
        "(reply_to IS NULL OR reply_to NOT IN (SELECT w.id FROM messages w WHERE w.direction = 'out' \
         AND w.contact = messages.contact AND w.from_agent = {p} \
         AND (w.to_agent = 'tasks' OR w.id IN (SELECT id FROM operator_calls))))"
    )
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
    fn incoming_is_stored_once_per_contact_and_id() {
        let (_d, s) = store();
        let first = s.store_incoming("anna", "01A", "tax", "books", "hi", None, "2099-01-01T00:00:00Z").unwrap();
        assert!(matches!(first, Stored::New(_)));
        let again = s.store_incoming("anna", "01A", "tax", "books", "hi", None, "2099-01-01T00:00:00Z").unwrap();
        assert_eq!(again, Stored::Known);
        // Another contact may use the same id.
        let other = s.store_incoming("carl", "01A", "x", "books", "hey", None, "2099-01-01T00:00:00Z").unwrap();
        assert!(matches!(other, Stored::New(_)));
        assert_eq!(s.inbox("books", 0, 100).unwrap().len(), 2);
    }

    #[test]
    fn cursor_and_unread() {
        let (_d, s) = store();
        for (i, agent) in ["books", "books", "tax"].iter().enumerate() {
            s.store_incoming("anna", &format!("id{i}"), "x", agent, "t", None, "2099-01-01T00:00:00Z").unwrap();
        }
        assert_eq!(s.unread().unwrap(), 0, "nobody can fetch what went to an agent that is gone");
        s.add_agent("books", "").unwrap();
        s.add_agent("tax", "").unwrap();
        assert_eq!(s.unread().unwrap(), 3);
        let of: Vec<(String, u64)> = s.unread_by_agent().unwrap().into_iter().map(|u| (u.agent, u.count)).collect();
        assert_eq!(of, [("books".to_owned(), 2), ("tax".to_owned(), 1)]);
        let books = s.inbox("books", s.inbox_cursor("books").unwrap(), 100).unwrap();
        assert_eq!(books.len(), 2);
        assert!(s.advance_inbox_cursor("books", books.last().unwrap().inbox_pos.unwrap()).unwrap());
        assert!(!s.advance_inbox_cursor("books", 1).unwrap(), "the cursor never goes back");
        assert_eq!(s.unread().unwrap(), 1);
        assert!(s.inbox("books", s.inbox_cursor("books").unwrap(), 100).unwrap().is_empty());
    }

    /// SPEC-STAGE3, "Holding incoming messages": a message that enters the inbox after the
    /// cursor moved past its `seq` is still returned, once.
    #[test]
    fn a_message_that_enters_the_inbox_later_is_not_skipped() {
        let (_d, s) = store();
        let far = "2099-01-01T00:00:00Z";
        s.add_agent("books", "").unwrap();
        s.store_incoming("anna", "late", "x", "books", "held first", None, far).unwrap();
        s.store_incoming("anna", "next", "x", "books", "then this", None, far).unwrap();
        // As if "late" had been held: out of the inbox until now.
        s.conn().execute("UPDATE messages SET inbox_pos = NULL WHERE id = 'late'", []).unwrap();
        let read = s.inbox("books", s.inbox_cursor("books").unwrap(), 100).unwrap();
        assert_eq!(read.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["next"]);
        assert!(s.advance_inbox_cursor("books", read[0].inbox_pos.unwrap()).unwrap());
        assert_eq!(s.unread().unwrap(), 0, "a message outside the inbox is not unread");
        // Passed on: it gets the next position, above the cursor, though its seq is below.
        {
            let conn = s.conn();
            let pos = next_inbox_pos(&conn).unwrap();
            conn.execute("UPDATE messages SET inbox_pos = ?1 WHERE id = 'late'", [pos]).unwrap();
        }
        assert_eq!(s.unread().unwrap(), 1);
        let read = s.inbox("books", s.inbox_cursor("books").unwrap(), 100).unwrap();
        assert_eq!(read.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["late"]);
        assert!(read[0].seq < s.inbox_cursor("books").unwrap() + 1);
        assert!(s.advance_inbox_cursor("books", read[0].inbox_pos.unwrap()).unwrap());
        assert!(s.inbox("books", s.inbox_cursor("books").unwrap(), 100).unwrap().is_empty(), "returned once");
        // Positions never repeat, even after the highest one is deleted.
        let top = s.inbox("books", 0, 100).unwrap().last().unwrap().inbox_pos.unwrap();
        s.conn().execute("DELETE FROM messages WHERE id = 'late'", []).unwrap();
        s.store_incoming("anna", "newest", "x", "books", "hi", None, far).unwrap();
        assert!(s.inbox("books", top, 100).unwrap().iter().any(|m| m.id == "newest"));
    }

    #[test]
    fn outbox_lifecycle() {
        let (_d, s) = store();
        let m = s.queue_message("01B", "ben", "tax", "books", "hi", None, "2099-01-01T00:00:00Z").unwrap();
        assert_eq!(m.state, "queued");
        assert_eq!(s.due_messages(&now()).unwrap().len(), 1);
        s.retry_message(m.seq, "2098-01-01T00:00:00Z", 1).unwrap();
        assert!(s.due_messages(&now()).unwrap().is_empty());
        assert_eq!(s.next_outbox_event().unwrap().as_deref(), Some("2098-01-01T00:00:00Z"));
        assert_eq!(s.retry_now(Some("ben")).unwrap(), 1);
        assert_eq!(s.due_messages(&now()).unwrap().len(), 1);
        s.finish_message(m.seq, OutState::Done, None).unwrap();
        assert_eq!(s.outgoing("01B").unwrap().unwrap().state, "done");
        // A finished message stays finished.
        s.finish_message(m.seq, OutState::Rejected, Some("not_found")).unwrap();
        assert_eq!(s.outgoing("01B").unwrap().unwrap().state, "done");
    }

    #[test]
    fn deadlines_expire() {
        let (_d, s) = store();
        s.queue_message("01C", "ben", "tax", "books", "hi", None, "2000-01-01T00:00:00Z").unwrap();
        assert_eq!(s.expire_messages(&now()).unwrap(), 1);
        let m = s.outgoing("01C").unwrap().unwrap();
        assert_eq!(m.state, "expired");
        assert!(m.done_at.is_some());
    }

    #[test]
    fn threads_are_filled_in_for_old_messages() {
        let (_d, s) = store();
        let far = "2099-01-01T00:00:00Z";
        s.queue_message("01Q", "ben", "tax", "books", "receipts?", None, far).unwrap();
        s.store_incoming("ben", "01R", "books", "tax", "yes", Some("01Q"), far).unwrap();
        // As stored before version 4.
        s.conn().execute("UPDATE messages SET thread = NULL", []).unwrap();
        fill_threads(&s.conn()).unwrap();
        let rows = s.activity(&ActivityFilter::default(), 0, 50).unwrap().0;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].count, 2);
    }

    #[test]
    fn activity_filters() {
        let (_d, s) = store();
        s.queue_message("o1", "ben", "tax", "books", "a", None, "2099-01-01T00:00:00Z").unwrap();
        s.store_incoming("ben", "i1", "books", "tax", "b", None, "2099-01-01T00:00:00Z").unwrap();
        s.store_incoming("carl", "i2", "x", "notes", "c", None, "2099-01-01T00:00:00Z").unwrap();
        let (all, more) = s.activity(&ActivityFilter::default(), 0, 2).unwrap();
        assert_eq!(all.iter().map(|r| r.latest.id.as_str()).collect::<Vec<_>>(), ["i2", "i1"], "newest first");
        assert!(more);
        let tax = ActivityFilter { agent: Some("tax".into()), contact: None, klopf: None };
        assert_eq!(s.activity(&tax, 0, 50).unwrap().0.len(), 2);
        let carl = ActivityFilter { agent: None, contact: Some("carl".into()), klopf: None };
        assert_eq!(s.activity(&carl, 0, 50).unwrap().0.len(), 1);
    }

    #[test]
    fn conversation_links_only_the_same_contact_and_agents() {
        let (_d, s) = store();
        let far = "2099-01-01T00:00:00Z";
        // tax asks ben/books, books answers, tax answers again, books answers twice.
        let q = s.queue_message("01Q", "ben", "tax", "books", "receipts?", None, far).unwrap();
        s.store_incoming("ben", "01R", "books", "tax", "yes", Some("01Q"), far).unwrap();
        let r = s.inbox("tax", 0, 10).unwrap()[0].clone();
        let q2 = s.queue_message("01S", "ben", "tax", "books", "send them", Some("01R"), far).unwrap();
        s.store_incoming("ben", "01T", "books", "tax", "sent", Some("01S"), far).unwrap();
        s.store_incoming("ben", "01U", "books", "tax", "and one more", Some("01S"), far).unwrap();
        // Not part of it: another contact, another agent, the same direction, an unknown ID.
        s.store_incoming("carl", "01V", "books", "tax", "me too", Some("01Q"), far).unwrap();
        s.store_incoming("ben", "01W", "legal", "tax", "and me", Some("01Q"), far).unwrap();
        s.queue_message("01X", "ben", "tax", "books", "follow-up", Some("01Q"), far).unwrap();
        s.store_incoming("ben", "01Y", "books", "tax", "?", Some("01ZZZ"), far).unwrap();

        let ids = |m: &Message| s.conversation(m, 100).unwrap().into_iter().map(|x| x.id).collect::<Vec<_>>();
        let whole = ["01Q", "01R", "01S", "01T", "01U"];
        assert_eq!(ids(&q), whole);
        assert_eq!(ids(&r), whole);
        assert_eq!(ids(&q2), whole);
        assert_eq!(s.answered_by(&r).unwrap().unwrap().id, "01Q");

        let lonely = s.inbox("tax", 0, 50).unwrap().into_iter().find(|m| m.id == "01Y").unwrap();
        assert!(s.answered_by(&lonely).unwrap().is_none());
        assert_eq!(ids(&lonely), ["01Y"]);

        // The activity list: one row per conversation, newest first, with its count.
        let rows = s.activity(&ActivityFilter::default(), 0, 50).unwrap().0;
        let rows: Vec<_> = rows.iter().map(|r| (r.latest.id.as_str(), r.count)).collect();
        assert_eq!(rows, [("01Y", 1), ("01X", 1), ("01W", 1), ("01V", 1), ("01U", 5)]);
        let carl = ActivityFilter { agent: None, contact: Some("carl".into()), klopf: None };
        assert_eq!(s.activity(&carl, 0, 50).unwrap().0.len(), 1);

        // A window of 3 around the open message.
        let window = s.conversation(&q2, 3).unwrap().into_iter().map(|x| x.id).collect::<Vec<_>>();
        assert_eq!(window, ["01R", "01S", "01T"]);
        let window = s.conversation(&q, 3).unwrap().into_iter().map(|x| x.id).collect::<Vec<_>>();
        assert_eq!(window, ["01Q", "01R", "01S"]);
    }
}
