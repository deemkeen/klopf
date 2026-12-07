//! The SQLite store: one file, `klopf.sqlite`, in the data directory.

mod agents;
mod approvals;
mod asks;
mod contacts;
mod documents;
mod fetches;
mod grants;
mod invites;
mod messages;
mod pins;

use std::{path::Path, sync::Mutex};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

pub use agents::{ALL, Agent, MAX_DESCRIPTION, clean_description, valid_agent_name};
pub use approvals::{APPROVAL_PREFIX, Approval, ApprovalState, MAX_WAITING, NewApproval, Opened};
pub use asks::{Ask, MAX_OPEN_FROM_CONTACT, Received as AskReceived};
pub use contacts::{Contact, ContactState, LinkedVia, Lookup, find_in};
pub use documents::{
    ERROR_PREFIX, Event, EventKind, NewEvent, NewReceipt, RECEIPT_PREFIX, Receipt, ReceiptDirection, StoredRead,
};
pub use fetches::{CHANGED_PREFIX, Fetch, FetchEnd, FetchState};
pub use grants::{
    Exception, ExceptionMode, Grant, GrantDirection, GrantState, MAX_ACTIVE, MAX_EXCEPTIONS, NewGrant, Received,
    ReceivedGrant,
};
pub use invites::invite_key;
pub use messages::{ActivityFilter, ActivityRow, Direction, Message, OutState, Stored};
pub use pins::{InviteNotice, MAX_TRIES as PIN_MAX_TRIES, OpenPin, Reserve};

/// Version 1: the seven tables of the spec's data model.
const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS contacts (
    device_id    TEXT PRIMARY KEY,
    name         TEXT,
    device_label TEXT,
    card_version INTEGER,
    nickname     TEXT,
    state        TEXT NOT NULL
                 CHECK (state IN ('pending_in', 'pending_out', 'accepted', 'declined', 'blocked')),
    linked_via   TEXT CHECK (linked_via IN ('invite', 'address')),
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS agents (
    name        TEXT PRIMARY KEY,
    description TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS visibility (
    agent   TEXT NOT NULL REFERENCES agents (name) ON DELETE CASCADE,
    contact TEXT NOT NULL,
    PRIMARY KEY (agent, contact)
);

CREATE TABLE IF NOT EXISTS invites (
    secret_hash TEXT PRIMARY KEY,
    created_at  TEXT NOT NULL,
    expires_at  TEXT NOT NULL,
    used_at     TEXT,
    used_by     TEXT
);

CREATE TABLE IF NOT EXISTS messages (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    id          TEXT NOT NULL,
    direction   TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    contact     TEXT NOT NULL,
    from_agent  TEXT NOT NULL,
    to_agent    TEXT NOT NULL,
    text        TEXT NOT NULL,
    reply_to    TEXT,
    state       TEXT NOT NULL,
    deadline    TEXT NOT NULL,
    next_try_at TEXT,
    created_at  TEXT NOT NULL,
    done_at     TEXT,
    UNIQUE (direction, contact, id)
);

CREATE TABLE IF NOT EXISTS seen_requests (
    contact    TEXT NOT NULL,
    request_id TEXT NOT NULL,
    outcome    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (contact, request_id)
);
"#;

/// Version 2: what the knocking side needs to repeat a knock until it is answered.
/// `invite` keeps the secret of an invite we are using, until the knock is answered.
const SCHEMA_V2: &str = r#"
ALTER TABLE contacts ADD COLUMN invite TEXT;
ALTER TABLE contacts ADD COLUMN next_knock_at TEXT;
ALTER TABLE contacts ADD COLUMN knock_tries INTEGER NOT NULL DEFAULT 0;
CREATE INDEX IF NOT EXISTS contacts_state ON contacts (state);
"#;

/// Version 3: what the outbox needs to retry and to explain a refusal, and indexes for the
/// outbox, the inbox and the activity page.
const SCHEMA_V3: &str = r#"
ALTER TABLE messages ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN error TEXT;
CREATE INDEX IF NOT EXISTS messages_outbox ON messages (direction, state, next_try_at);
CREATE INDEX IF NOT EXISTS messages_inbox ON messages (direction, to_agent, seq);
CREATE INDEX IF NOT EXISTS seen_requests_age ON seen_requests (created_at);
"#;

/// Version 4: finding the replies to a message. Shipped with the first conversation view;
/// version 5 replaces it.
const SCHEMA_V4: &str = r#"
CREATE INDEX IF NOT EXISTS messages_reply ON messages (contact, reply_to);
"#;

/// Version 5: conversations. `thread` is the `seq` of the first message of a conversation.
/// Messages stored before are filled in by [`messages::fill_threads`].
const SCHEMA_V5: &str = r#"
DROP INDEX IF EXISTS messages_reply;
ALTER TABLE messages ADD COLUMN thread INTEGER;
CREATE INDEX IF NOT EXISTS messages_thread ON messages (thread, seq);
"#;

/// Version 6: when a device last knocked at us, so a knock nobody repeats can be dropped.
const SCHEMA_V6: &str = r#"
ALTER TABLE contacts ADD COLUMN last_knock_at TEXT;
UPDATE contacts SET last_knock_at = updated_at WHERE state = 'pending_in';
"#;

/// Version 7: Stage 2. Grants, approvals, fetches, receipts, asks, events and open PINs, and
/// the new columns of contacts and messages (SPEC-STAGE2, "Data model").
const SCHEMA_V7: &str = r#"
CREATE TABLE IF NOT EXISTS grants (
    direction   TEXT NOT NULL CHECK (direction IN ('given', 'received')),
    contact     TEXT NOT NULL,
    id          TEXT NOT NULL,
    own_agent   TEXT NOT NULL,
    peer_agent  TEXT NOT NULL,
    label       TEXT NOT NULL,
    path        TEXT,
    exceptions  TEXT,
    expires_at  TEXT,
    version     INTEGER NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('active', 'revoked', 'expired')),
    body        TEXT NOT NULL,
    sig         TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    ended_at    TEXT,
    PRIMARY KEY (direction, contact, id)
);
CREATE UNIQUE INDEX IF NOT EXISTS grants_given_label
    ON grants (contact, own_agent, label) WHERE direction = 'given' AND state = 'active';
CREATE INDEX IF NOT EXISTS grants_state ON grants (direction, state, expires_at);

CREATE TABLE IF NOT EXISTS approvals (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    contact     TEXT NOT NULL,
    request_id  TEXT NOT NULL,
    grant_id    TEXT NOT NULL,
    peer_agent  TEXT NOT NULL,
    path        TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('waiting', 'allowed', 'declined', 'expired')),
    deadline    TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    decided_at  TEXT,
    UNIQUE (contact, request_id)
);
CREATE INDEX IF NOT EXISTS approvals_state ON approvals (state, deadline);

CREATE TABLE IF NOT EXISTS fetches (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    id          TEXT NOT NULL UNIQUE,
    contact     TEXT NOT NULL,
    own_agent   TEXT NOT NULL,
    grant_id    TEXT NOT NULL,
    path        TEXT NOT NULL,
    state       TEXT NOT NULL
                CHECK (state IN ('working', 'needs_approval', 'done', 'rejected', 'expired')),
    error       TEXT,
    local_path  TEXT,
    size        INTEGER,
    sha256      TEXT,
    deadline    TEXT NOT NULL,
    next_try_at TEXT,
    tries       INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL,
    done_at     TEXT
);
CREATE INDEX IF NOT EXISTS fetches_due ON fetches (state, next_try_at);

CREATE TABLE IF NOT EXISTS receipts (
    direction   TEXT NOT NULL CHECK (direction IN ('issued', 'received')),
    id          TEXT NOT NULL,
    contact     TEXT NOT NULL,
    request_id  TEXT NOT NULL,
    grant_id    TEXT NOT NULL,
    path        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    sha256      TEXT NOT NULL,
    body        TEXT NOT NULL,
    sig         TEXT NOT NULL,
    ack         TEXT,
    acked_at    TEXT,
    created_at  TEXT NOT NULL,
    PRIMARY KEY (direction, id)
);
CREATE INDEX IF NOT EXISTS receipts_contact ON receipts (contact, created_at);
CREATE INDEX IF NOT EXISTS receipts_request ON receipts (contact, request_id);

CREATE TABLE IF NOT EXISTS asks (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    id          TEXT NOT NULL,
    direction   TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    contact     TEXT NOT NULL,
    own_agent   TEXT NOT NULL,
    peer_agent  TEXT NOT NULL,
    note        TEXT NOT NULL,
    state       TEXT NOT NULL
                CHECK (state IN ('held', 'queued', 'done', 'rejected', 'expired',
                                 'open', 'answered', 'dismissed')),
    deadline    TEXT,
    next_try_at TEXT,
    tries       INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL,
    decided_at  TEXT,
    UNIQUE (direction, contact, id)
);
CREATE INDEX IF NOT EXISTS asks_state ON asks (direction, state, next_try_at);

CREATE TABLE IF NOT EXISTS events (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    at         TEXT NOT NULL,
    direction  TEXT NOT NULL,
    contact    TEXT NOT NULL,
    own_agent  TEXT NOT NULL,
    peer_agent TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('list', 'refused')),
    grant_id   TEXT,
    path       TEXT,
    code       TEXT,
    count      INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS events_contact ON events (contact, at);
CREATE INDEX IF NOT EXISTS events_age ON events (at);

CREATE TABLE IF NOT EXISTS pins (
    device_id   TEXT PRIMARY KEY,
    pin         TEXT NOT NULL,
    invite_hash TEXT,
    tries       INTEGER NOT NULL DEFAULT 0,
    expires_at  TEXT NOT NULL
);

ALTER TABLE contacts ADD COLUMN hold_outgoing INTEGER NOT NULL DEFAULT 0;
ALTER TABLE contacts ADD COLUMN verified_at TEXT;
ALTER TABLE contacts ADD COLUMN inbox_name TEXT;
ALTER TABLE contacts ADD COLUMN types TEXT NOT NULL DEFAULT '["documents", "images"]';

ALTER TABLE messages ADD COLUMN ref_label TEXT;
ALTER TABLE messages ADD COLUMN ref_path TEXT;
"#;

/// Version 8: what an invite with a PIN needs, and the reminder before a share ends.
///
/// - `pin`: the invite's PIN, which lives as long as the invite. `pin_tries`: its wrong tries.
/// - `reserved_by`, `reserved_until`, `reserved_card`: the device that knocked with the invite
///   and may run the PIN check for 10 minutes, with the card it sent.
/// - `failed_at`: the third wrong try ended the invite.
/// - `outdated_name`, `outdated_at`: a device without the feature `pin` knocked with it.
/// - `grants.reminder_dismissed`: the end date for which the person clicked "Let it end".
/// - `asks.error`: why an outgoing ask was rejected, as for messages, for example `discarded`.
const SCHEMA_V8: &str = r#"
ALTER TABLE invites ADD COLUMN pin TEXT;
ALTER TABLE invites ADD COLUMN pin_tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE invites ADD COLUMN reserved_by TEXT;
ALTER TABLE invites ADD COLUMN reserved_until TEXT;
ALTER TABLE invites ADD COLUMN reserved_card TEXT;
ALTER TABLE invites ADD COLUMN failed_at TEXT;
ALTER TABLE invites ADD COLUMN outdated_name TEXT;
ALTER TABLE invites ADD COLUMN outdated_at TEXT;
ALTER TABLE grants ADD COLUMN reminder_dismissed TEXT;
ALTER TABLE asks ADD COLUMN error TEXT;
"#;

const MIGRATIONS: &[&str] = &[SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4, SCHEMA_V5, SCHEMA_V6, SCHEMA_V7, SCHEMA_V8];

fn migrate(conn: &mut Connection) -> Result<()> {
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
    let current: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql).with_context(|| format!("schema version {}", i + 1))?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

/// Keys in the `settings` table.
pub mod keys {
    pub const NAME: &str = "name";
    pub const DEVICE_LABEL: &str = "device_label";
    pub const CARD_VERSION: &str = "card_version";
    pub const INVITE_ONLY: &str = "invite_only";
    /// Stage 2: where fetched files go, and how much of it one contact may fill.
    pub const INBOX_DIR: &str = "inbox_dir";
    pub const INBOX_QUOTA_MB: &str = "inbox_quota_mb";
    /// Stage 2: share folders only with contacts verified with a PIN.
    pub const VERIFIED_ONLY: &str = "verified_only";
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens the store at `path`, creating it with mode 0600 if it does not exist.
    pub fn open(path: &Path) -> Result<Self> {
        if !path.exists() {
            crate::daemon::files::create_private(path, b"")?;
        }
        let mut conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        migrate(&mut conn).context("updating the schema")?;
        messages::fill_threads(&conn).context("finding conversations")?;
        Ok(Store { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent, so keep going.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn().query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn flag(&self, key: &str) -> Result<bool> {
        Ok(self.setting(key)?.as_deref() == Some("1"))
    }

    pub fn set_flag(&self, key: &str, on: bool) -> Result<()> {
        self.set_setting(key, if on { "1" } else { "0" })
    }

    /// How many of our agents a contact can see.
    pub fn agents_visible_to(&self, device_id: &str) -> Result<u64> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(DISTINCT agent) FROM visibility WHERE contact = ?1 OR contact = '*'",
            [device_id],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    /// People knocking at us who have not been answered yet.
    pub fn pending_knocks(&self) -> Result<u64> {
        self.count_contacts(ContactState::PendingIn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        assert_eq!(store.setting(keys::NAME).unwrap(), None);
        store.set_setting(keys::NAME, "Ben").unwrap();
        store.set_setting(keys::NAME, "Anna").unwrap();
        assert_eq!(store.setting(keys::NAME).unwrap().as_deref(), Some("Anna"));
        assert_eq!(store.pending_knocks().unwrap(), 0);
    }

    #[test]
    fn migrates_a_version_1_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute(
                "INSERT INTO contacts (device_id, state, created_at, updated_at) VALUES ('x', 'accepted', 'a', 'a')",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.count_contacts(ContactState::Accepted).unwrap(), 1);
        let version: i64 = store.conn().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version as usize, MIGRATIONS.len());
        // Opening again changes nothing.
        drop(store);
        Store::open(&path).unwrap();
    }

    /// A store of Stage 1 (version 6) with a contact and a message gains the Stage 2 tables
    /// and columns, and keeps its data.
    #[test]
    fn migrates_a_stage_1_store_to_stage_2() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        {
            let mut conn = Connection::open(&path).unwrap();
            for (i, sql) in MIGRATIONS[..6].iter().enumerate() {
                conn.execute_batch(sql).unwrap();
                conn.pragma_update(None, "user_version", (i + 1) as i64).unwrap();
            }
            conn.execute(
                "INSERT INTO contacts (device_id, state, created_at, updated_at) VALUES ('x', 'accepted', 'a', 'a')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (id, direction, contact, from_agent, to_agent, text, state, deadline, created_at)
                 VALUES ('m1', 'out', 'x', 'tax', 'books', 'hi', 'done', 'd', 'c')",
                [],
            )
            .unwrap();
            let _ = &mut conn;
        }
        let store = Store::open(&path).unwrap();
        let conn = store.conn();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version as usize, MIGRATIONS.len());
        for table in ["grants", "approvals", "fetches", "receipts", "asks", "events", "pins"] {
            let n: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap();
            assert_eq!(n, 0, "{table} exists and is empty");
        }
        let (hold, verified, inbox, types): (i64, Option<String>, Option<String>, String) = conn
            .query_row(
                "SELECT hold_outgoing, verified_at, inbox_name, types FROM contacts WHERE device_id = 'x'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((hold, verified, inbox), (0, None, None));
        let types: Vec<String> = serde_json::from_str(&types).unwrap();
        assert_eq!(types, ["documents", "images"]);
        let (text, label, rpath): (String, Option<String>, Option<String>) = conn
            .query_row("SELECT text, ref_label, ref_path FROM messages WHERE id = 'm1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!((text.as_str(), label, rpath), ("hi", None, None));
    }

    /// The keys and unique pairs the spec names hold.
    #[test]
    fn stage_2_keys_hold() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.sqlite")).unwrap();
        let conn = store.conn();
        let grant = |direction: &str, contact: &str, id: &str, agent: &str, label: &str, state: &str| {
            conn.execute(
                "INSERT INTO grants (direction, contact, id, own_agent, peer_agent, label, version, state,
                                     body, sig, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'tax', ?5, 1, ?6, 'b', 's', 'c', 'c')",
                params![direction, contact, id, agent, label, state],
            )
        };
        grant("given", "anna", "g-1", "books", "receipts", "active").unwrap();
        // A received grant may carry the same id: it is chosen by another device.
        grant("received", "anna", "g-1", "tax", "receipts", "active").unwrap();
        grant("given", "ben", "g-1", "books", "receipts", "active").unwrap();
        assert!(grant("given", "anna", "g-1", "books", "other", "active").is_err(), "same key");
        // A label is unique among the active grants of one own agent to one contact.
        assert!(grant("given", "anna", "g-2", "books", "receipts", "active").is_err());
        grant("given", "anna", "g-3", "books", "receipts", "revoked").unwrap();
        grant("given", "anna", "g-4", "books2", "receipts", "active").unwrap();
        assert!(grant("given", "anna", "g-5", "books", "x", "paused").is_err(), "states are checked");

        let approval = |contact: &str, request: &str| {
            conn.execute(
                "INSERT INTO approvals (contact, request_id, grant_id, peer_agent, path, state, deadline, created_at)
                 VALUES (?1, ?2, 'g-1', 'tax', 'private/a.pdf', 'waiting', 'd', 'c')",
                params![contact, request],
            )
        };
        approval("anna", "r1").unwrap();
        approval("ben", "r1").unwrap();
        assert!(approval("anna", "r1").is_err(), "contact and request_id together are unique");
    }

    #[test]
    fn reopening_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        Store::open(&path).unwrap().set_setting(keys::NAME, "Ben").unwrap();
        assert_eq!(Store::open(&path).unwrap().setting(keys::NAME).unwrap().as_deref(), Some("Ben"));
    }
}
