//! The SQLite store: one file, `klopf.sqlite`, in the data directory.

mod agents;
mod approvals;
mod apps;
mod asks;
mod contacts;
mod documents;
mod fetches;
mod grants;
mod invites;
mod klopf;
mod messages;
mod pins;
mod runs;
mod task_rows;
mod writes;

/// The time now to the millisecond, for the timeline of a task, where several things can
/// happen in one second.
pub(crate) fn now_precise() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
mod tasks;

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

pub use agents::{
    ALL, Agent, CommandBlock, DEFAULT_RUN_MINUTES, Level, MAX_DESCRIPTION, OnMessage, PERSON, RunSummary, Triggers,
    clean_description, valid_agent_name, valid_mailbox,
};
pub use approvals::{APPROVAL_PREFIX, Approval, ApprovalState, MAX_WAITING, NewApproval, Opened};
pub use apps::{APP_STOPPED, App, NewApp};
pub use asks::{Ask, MAX_OPEN_FROM_CONTACT, Received as AskReceived};
pub use contacts::{Contact, ContactState, LinkedVia, Lookup, Reach, find_in};
pub use documents::{
    ERROR_PREFIX, Event, EventKind, NewEvent, NewReceipt, RECEIPT_PREFIX, Receipt, ReceiptDirection, StoredRead,
};
pub use fetches::{CHANGED_PREFIX, Fetch, FetchEnd, FetchState};
pub use grants::{
    Exception, ExceptionMode, Grant, GrantDirection, GrantState, MAX_ACTIVE, MAX_EXCEPTIONS, NewGrant, Received,
    ReceivedGrant,
};
pub use invites::{InviteState, invite_key};
pub use klopf::{KlopfMessage, kind as klopf_kind};
pub use messages::{ActivityFilter, ActivityRow, Direction, Message, OutState, Progressed, Stored, Unread};
pub use pins::{InviteNotice, MAX_TRIES as PIN_MAX_TRIES, OpenPin, Reserve};
pub use runs::{ChangedBy, CommandEvent, OWN, Run, RunReason, RunResult};
pub use task_rows::{TaskRow, TaskState, WaitingCall};
pub use tasks::{
    CallRow, CallSlot, Decided, OperatorCall, ProposalRow, ProposalState, TimelineEntry, ToolRow, ToolVersion,
};
pub use writes::{WriteResult, WriteRun};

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

/// Version 9: Stage 3 (SPEC-STAGE3, "Data model").
///
/// - `agents`: what happens when a message arrives, and the agent's command.
/// - `runs`: one row per start of a command.
/// - `messages.inbox_pos`: the inbox cursor moves over it instead of `seq`, so a message that
///   enters an inbox later, such as a held one that is passed on, is not skipped. Existing
///   incoming rows keep `seq`. The counter `inbox_pos` in `settings` starts above every `seq`.
/// - `contacts.hold_incoming`: the switch "Show me messages from Ben before my agents get them".
/// - `events`: SQLite cannot widen a CHECK, so the table is copied with the new kinds.
/// - `settings.notify_waiting`: on by default.
const SCHEMA_V9: &str = r#"
ALTER TABLE agents ADD COLUMN on_message TEXT NOT NULL DEFAULT 'nothing'
    CHECK (on_message IN ('nothing', 'notify', 'command'));
ALTER TABLE agents ADD COLUMN command TEXT;
ALTER TABLE agents ADD COLUMN cwd TEXT;
ALTER TABLE agents ADD COLUMN triggers TEXT;
ALTER TABLE agents ADD COLUMN run_minutes INTEGER NOT NULL DEFAULT 15;
ALTER TABLE agents ADD COLUMN paused_at TEXT;
ALTER TABLE agents ADD COLUMN command_changed_at TEXT;

CREATE TABLE IF NOT EXISTS runs (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    agent      TEXT NOT NULL,
    reason     TEXT NOT NULL CHECK (reason IN ('message', 'again', 'startup')),
    started_by TEXT NOT NULL,
    new_count  INTEGER NOT NULL DEFAULT 0,
    started_at TEXT NOT NULL,
    ended_at   TEXT,
    exit_code  INTEGER,
    result     TEXT CHECK (result IN ('ok', 'failed', 'timeout', 'not_started'))
);
CREATE INDEX IF NOT EXISTS runs_agent ON runs (agent, started_at);

ALTER TABLE messages ADD COLUMN inbox_pos INTEGER;
UPDATE messages SET inbox_pos = seq WHERE direction = 'in';
CREATE UNIQUE INDEX IF NOT EXISTS messages_inbox_pos ON messages (inbox_pos);
CREATE INDEX IF NOT EXISTS messages_inbox_by_pos ON messages (direction, to_agent, inbox_pos);
INSERT INTO settings (key, value) SELECT 'inbox_pos', COALESCE(MAX(seq), 0) FROM messages
    WHERE true ON CONFLICT (key) DO NOTHING;

ALTER TABLE contacts ADD COLUMN hold_incoming INTEGER NOT NULL DEFAULT 0;

CREATE TABLE events_new (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    at         TEXT NOT NULL,
    direction  TEXT NOT NULL,
    contact    TEXT NOT NULL,
    own_agent  TEXT NOT NULL,
    peer_agent TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('list', 'refused', 'command_changed', 'command_paused')),
    grant_id   TEXT,
    path       TEXT,
    code       TEXT,
    count      INTEGER NOT NULL DEFAULT 1
);
INSERT INTO events_new (seq, at, direction, contact, own_agent, peer_agent, kind, grant_id, path, code, count)
    SELECT seq, at, direction, contact, own_agent, peer_agent, kind, grant_id, path, code, count FROM events;
DROP TABLE events;
ALTER TABLE events_new RENAME TO events;
CREATE INDEX IF NOT EXISTS events_contact ON events (contact, at);
CREATE INDEX IF NOT EXISTS events_age ON events (at);

INSERT INTO settings (key, value) VALUES ('notify_waiting', '1') ON CONFLICT (key) DO NOTHING;
"#;

/// Version 10: the limit (SPEC-TASKS, "The limit"). `events` takes `limit_changed`; a pause
/// keeps the limit it came after in `code`.
const SCHEMA_V10: &str = r#"
CREATE TABLE events_new (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    at         TEXT NOT NULL,
    direction  TEXT NOT NULL,
    contact    TEXT NOT NULL,
    own_agent  TEXT NOT NULL,
    peer_agent TEXT NOT NULL,
    kind       TEXT NOT NULL
        CHECK (kind IN ('list', 'refused', 'command_changed', 'command_paused', 'limit_changed')),
    grant_id   TEXT,
    path       TEXT,
    code       TEXT,
    count      INTEGER NOT NULL DEFAULT 1
);
INSERT INTO events_new (seq, at, direction, contact, own_agent, peer_agent, kind, grant_id, path, code, count)
    SELECT seq, at, direction, contact, own_agent, peer_agent, kind, grant_id, path, code, count FROM events;
DROP TABLE events;
ALTER TABLE events_new RENAME TO events;
CREATE INDEX IF NOT EXISTS events_contact ON events (contact, at);
CREATE INDEX IF NOT EXISTS events_age ON events (at);
"#;

/// Version 11: the toolbox (SPEC-TASKS, "Data model").
///
/// - `agents.kind`: `own`, or `klopf` for an agent Klopf runs itself, such as `tasks`.
/// - `contacts.may_propose`: the switch "Ben may propose tasks".
/// - `tool_versions`: every program a contact delivered, with who approved it and when.
/// - `toolbox`: the approved tools of each contact.
/// - `proposals`: what contacts proposed, and the answer.
/// - `approvals.kind` and `approvals.proposal`: a proposal waits beside the reads, under the
///   same numbers.
const SCHEMA_V11: &str = r#"
ALTER TABLE agents ADD COLUMN kind TEXT NOT NULL DEFAULT 'own' CHECK (kind IN ('own', 'klopf'));
ALTER TABLE contacts ADD COLUMN may_propose INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS tool_versions (
    contact      TEXT NOT NULL,
    sha256       TEXT NOT NULL,
    program      TEXT NOT NULL,
    delivered_by TEXT NOT NULL,
    delivered_at TEXT NOT NULL,
    approved_at  TEXT,
    approval     INTEGER,
    PRIMARY KEY (contact, sha256)
);

CREATE TABLE IF NOT EXISTS toolbox (
    contact     TEXT NOT NULL,
    name        TEXT NOT NULL,
    tool        TEXT NOT NULL,
    sha256      TEXT,
    approved_at TEXT NOT NULL,
    approval    INTEGER NOT NULL,
    PRIMARY KEY (contact, name)
);

CREATE TABLE IF NOT EXISTS proposals (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    contact     TEXT NOT NULL,
    request_id  TEXT NOT NULL,
    from_agent  TEXT NOT NULL,
    body        TEXT NOT NULL,
    state       TEXT NOT NULL
        CHECK (state IN ('fetching', 'waiting', 'approved', 'declined', 'refused', 'expired')),
    error       TEXT,
    reason      TEXT,
    created_at  TEXT NOT NULL,
    expires_at  TEXT NOT NULL,
    decided_at  TEXT,
    UNIQUE (contact, request_id)
);

ALTER TABLE approvals ADD COLUMN kind TEXT NOT NULL DEFAULT 'read' CHECK (kind IN ('read', 'proposal'));
ALTER TABLE approvals ADD COLUMN proposal INTEGER;
"#;

/// Version 12: calls of operations (SPEC-TASKS, "A call and its answer"). One row per
/// request, so that a repeated request gets the stored answer and the program never runs
/// twice. `started_at` is set when the program starts: those count toward the limit.
const SCHEMA_V12: &str = r#"
CREATE TABLE IF NOT EXISTS task_calls (
    contact     TEXT NOT NULL,
    agent       TEXT NOT NULL,
    request_id  TEXT NOT NULL,
    from_agent  TEXT NOT NULL,
    op          TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('running', 'done')),
    answer      TEXT,
    created_at  TEXT NOT NULL,
    started_at  TEXT,
    finished_at TEXT,
    PRIMARY KEY (contact, agent, request_id)
);
CREATE INDEX IF NOT EXISTS task_calls_started ON task_calls (agent, contact, started_at);
"#;

/// Version 13: the diagnosis and the timeline (SPEC-TASKS).
///
/// - `diagnosis`: the read tools of a contact's toolbox it may run at any time.
/// - `contacts.locked_at`: "Lock everything from Ben".
/// - `task_calls.params` and `.sha256`: the checked values and the program version that ran.
/// - `task_events`: the rest of the timeline, such as a lock or a change of the diagnosis.
/// - `operator_calls`: the calls this computer sent, so that their answers stay out of the
///   inbox.
const SCHEMA_V13: &str = r#"
CREATE TABLE IF NOT EXISTS diagnosis (
    contact TEXT NOT NULL,
    tool    TEXT NOT NULL,
    PRIMARY KEY (contact, tool)
);
ALTER TABLE contacts ADD COLUMN locked_at TEXT;
ALTER TABLE task_calls ADD COLUMN params TEXT;
ALTER TABLE task_calls ADD COLUMN sha256 TEXT;
CREATE TABLE IF NOT EXISTS task_events (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    contact TEXT NOT NULL,
    agent   TEXT NOT NULL,
    kind    TEXT NOT NULL,
    detail  TEXT NOT NULL DEFAULT '',
    at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS task_events_agent ON task_events (agent, contact, at);
CREATE TABLE IF NOT EXISTS operator_calls (
    id         TEXT PRIMARY KEY,
    contact    TEXT NOT NULL,
    agent      TEXT NOT NULL,
    from_agent TEXT NOT NULL,
    op         TEXT NOT NULL,
    params     TEXT NOT NULL,
    sent_at    TEXT NOT NULL
);
"#;

/// Version 14: tasks (SPEC-TASKS, "A task").
///
/// - `tasks`: one row per approved task, the agent `<contact>-<name>`; proposed, declined and
///   expired ones stay in `proposals`.
/// - `proposals.kind`: `propose` or `amend`.
/// - `contacts.max_days`: the longest task the person allows this contact, default 7.
/// - `approvals` takes `call` as a kind, for a call under "ask me each time", and names its
///   `task`; `task_calls` takes `waiting` as a state and names its `approval`. Both tables
///   are rebuilt for their new checks.
const SCHEMA_V14: &str = r#"
CREATE TABLE IF NOT EXISTS tasks (
    agent         TEXT PRIMARY KEY,
    contact       TEXT NOT NULL,
    name          TEXT NOT NULL,
    purpose       TEXT NOT NULL DEFAULT '',
    ops           TEXT NOT NULL,
    state         TEXT NOT NULL CHECK (state IN ('active', 'locked', 'ended')),
    ask_each_time INTEGER NOT NULL,
    created_at    TEXT NOT NULL,
    ends_at       TEXT NOT NULL,
    ended_at      TEXT,
    ended_by      TEXT,
    proposal      INTEGER NOT NULL,
    UNIQUE (contact, name)
);
ALTER TABLE proposals ADD COLUMN kind TEXT NOT NULL DEFAULT 'propose' CHECK (kind IN ('propose', 'amend'));
ALTER TABLE contacts ADD COLUMN max_days INTEGER NOT NULL DEFAULT 7;

CREATE TABLE approvals_v14 (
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
    kind        TEXT NOT NULL DEFAULT 'read' CHECK (kind IN ('read', 'proposal', 'call')),
    proposal    INTEGER,
    task        TEXT,
    UNIQUE (contact, request_id)
);
INSERT INTO approvals_v14 (seq, contact, request_id, grant_id, peer_agent, path, state, deadline, created_at,
                           decided_at, kind, proposal)
    SELECT seq, contact, request_id, grant_id, peer_agent, path, state, deadline, created_at, decided_at, kind, proposal
    FROM approvals;
DROP TABLE approvals;
ALTER TABLE approvals_v14 RENAME TO approvals;
CREATE INDEX IF NOT EXISTS approvals_state ON approvals (state, deadline);

CREATE TABLE task_calls_v14 (
    contact     TEXT NOT NULL,
    agent       TEXT NOT NULL,
    request_id  TEXT NOT NULL,
    from_agent  TEXT NOT NULL,
    op          TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('waiting', 'running', 'done')),
    answer      TEXT,
    created_at  TEXT NOT NULL,
    started_at  TEXT,
    finished_at TEXT,
    params      TEXT,
    sha256      TEXT,
    approval    INTEGER,
    PRIMARY KEY (contact, agent, request_id)
);
INSERT INTO task_calls_v14 (contact, agent, request_id, from_agent, op, state, answer, created_at, started_at,
                            finished_at, params, sha256)
    SELECT contact, agent, request_id, from_agent, op, state, answer, created_at, started_at, finished_at, params, sha256
    FROM task_calls;
DROP TABLE task_calls;
ALTER TABLE task_calls_v14 RENAME TO task_calls;
CREATE INDEX IF NOT EXISTS task_calls_started ON task_calls (agent, contact, started_at);
"#;

/// Version 15: `task_calls.tool`, the tool as approved when the call ran, so that the
/// timeline names what ran even after a new version or a removal.
const SCHEMA_V15: &str = r#"
ALTER TABLE task_calls ADD COLUMN tool TEXT;
"#;

/// Version 16: the reachability of a contact, for the mark in the side list (SPEC-UI, N1).
///
/// - `contacts.reached_at`: the last time a connection with that computer succeeded, either way.
/// - `contacts.unreachable_since`: when a connection to it first failed after the last success.
const SCHEMA_V16: &str = r#"
ALTER TABLE contacts ADD COLUMN reached_at TEXT;
ALTER TABLE contacts ADD COLUMN unreachable_since TEXT;
"#;

/// Version 17, SPEC-UI U2: Klopf's own conversation. What Klopf answered to a button
/// (knocks, the PIN check after opening, shares that end) and the daily summary, at most
/// one per local date.
const SCHEMA_V17: &str = r#"
CREATE TABLE klopf_messages (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    kind TEXT NOT NULL,
    contact TEXT,
    label TEXT,
    about TEXT,
    body TEXT NOT NULL DEFAULT '',
    day TEXT
);
CREATE UNIQUE INDEX klopf_messages_day ON klopf_messages(day) WHERE day IS NOT NULL;
CREATE INDEX klopf_messages_contact ON klopf_messages(contact, at);
"#;

/// Version 18: the person's notes by contact, without reading every message of the contact
/// (SPEC-UI, U6). The side list and `/status` ask for them often.
const SCHEMA_V18: &str = r#"
CREATE INDEX IF NOT EXISTS messages_from_contact ON messages (direction, from_agent, contact, seq);
CREATE INDEX IF NOT EXISTS messages_to_contact ON messages (direction, to_agent, contact, seq);
"#;

/// Version 19: the runs of an AI program that wrote things to do (SPEC-WRITE).
const SCHEMA_V19: &str = r#"
CREATE TABLE writes (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    contact    TEXT NOT NULL,
    program    TEXT NOT NULL CHECK (program IN ('claude', 'opencode', 'codex')),
    started_at TEXT NOT NULL,
    ended_at   TEXT,
    exit_code  INTEGER,
    things     INTEGER NOT NULL DEFAULT 0,
    result     TEXT CHECK (result IN ('ok', 'bad_answer', 'failed', 'timeout', 'stopped', 'not_started'))
);
"#;

/// Version 20: apps that reach this Klopf from outside (SPEC-APPS). `key_hash` is the SHA-256
/// of the key; the key itself is nowhere. `expires_at` is NULL for "until Disconnect".
const SCHEMA_V20: &str = r#"
CREATE TABLE apps (
    agent        TEXT PRIMARY KEY REFERENCES agents (name) ON DELETE CASCADE,
    provider     TEXT NOT NULL CHECK (provider IN ('claude', 'chatgpt')),
    key_hash     TEXT UNIQUE,
    ask_first    INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    expires_at   TEXT,
    last_used_at TEXT
);

-- Files an app asked for and has not been given yet: the same call later gets this one.
CREATE TABLE app_reads (
    agent TEXT NOT NULL REFERENCES apps (agent) ON DELETE CASCADE,
    fetch INTEGER NOT NULL REFERENCES fetches (seq) ON DELETE CASCADE,
    PRIMARY KEY (agent, fetch)
);

-- The file of an app's message that is held: in no folder before the person sends it.
CREATE TABLE held_files (
    message INTEGER PRIMARY KEY REFERENCES messages (seq) ON DELETE CASCADE,
    name    TEXT NOT NULL,
    bytes   BLOB NOT NULL
);
"#;

/// Version 21: `contacts.get_files`, the switch "Get files from Ben without asking me".
const SCHEMA_V21: &str = r#"
ALTER TABLE contacts ADD COLUMN get_files INTEGER NOT NULL DEFAULT 0;
"#;

/// Version 22: `contacts.card_sent`, the version of our own card the contact is known to have.
const SCHEMA_V22: &str = r#"
ALTER TABLE contacts ADD COLUMN card_sent INTEGER;
"#;

/// Version 23: the contact's profile picture, with its media type.
const SCHEMA_V23: &str = r#"
ALTER TABLE contacts ADD COLUMN picture BLOB;
ALTER TABLE contacts ADD COLUMN picture_type TEXT;
"#;

/// Version 24: the mark of an answer whose sender could not do what was asked (SPEC-STATUS).
const SCHEMA_V24: &str = r#"
ALTER TABLE messages ADD COLUMN failed INTEGER NOT NULL DEFAULT 0;
"#;

/// Version 25: what became of an outgoing message, as the contact's Klopf says, and the agent's
/// switch to say so to others (SPEC-STATUS). Off for agents that exist.
const SCHEMA_V25: &str = r#"
ALTER TABLE messages ADD COLUMN progress TEXT;
ALTER TABLE messages ADD COLUMN progress_until TEXT;
ALTER TABLE agents ADD COLUMN tell_progress INTEGER NOT NULL DEFAULT 0;
"#;

const MIGRATIONS: &[&str] = &[
    SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4, SCHEMA_V5, SCHEMA_V6, SCHEMA_V7, SCHEMA_V8, SCHEMA_V9, SCHEMA_V10,
    SCHEMA_V11, SCHEMA_V12, SCHEMA_V13, SCHEMA_V14, SCHEMA_V15, SCHEMA_V16, SCHEMA_V17, SCHEMA_V18, SCHEMA_V19,
    SCHEMA_V20, SCHEMA_V21, SCHEMA_V22, SCHEMA_V23, SCHEMA_V24, SCHEMA_V25,
];

/// Refuses a database of a newer Klopf, before anything is changed in it.
fn refuse_newer(conn: &Connection) -> Result<()> {
    let current: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    if current > MIGRATIONS.len() {
        anyhow::bail!(
            "This data was written by a newer Klopf (database version {current}, this Klopf knows {}). Install that \
             version again.",
            MIGRATIONS.len()
        );
    }
    Ok(())
}

/// How many copies from before an update stay beside the database.
const COPIES_KEPT: usize = 2;

/// The copy of the database `path` in schema `version`: `klopf.sqlite.v23.bak`.
fn copy_path(path: &Path, version: usize) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".v{version}.bak"));
    name.into()
}

/// Before the schema changes: a copy of the database as it is, with mode 0600, beside it. A
/// migration cannot be undone, and an older Klopf refuses the new database. Nothing is copied
/// for a new database or one that is up to date. Without the copy the update does not begin.
fn copy_before_update(conn: &Connection, path: &Path) -> Result<()> {
    let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    if version == 0 || version >= MIGRATIONS.len() {
        return Ok(());
    }
    let copy = copy_path(path, version);
    let mut part = copy.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    // Left by an update that was cut off.
    if part.exists() {
        std::fs::remove_file(&part)?;
    }
    // SQLite writes into an empty file, so the mode is right from the first byte.
    crate::daemon::files::create_private(&part, b"")?;
    let name = part.to_str().context("the path of the data folder is not UTF-8")?;
    let written = conn.execute("VACUUM INTO ?1", [name]).map_err(anyhow::Error::from);
    if let Err(e) = written.and_then(|_| Ok(std::fs::rename(&part, &copy)?)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    tracing::info!(version, copy = %copy.display(), "copied the database before the update");
    Ok(())
}

/// Removes all but the newest [`COPIES_KEPT`] copies. One that stays costs only space.
fn forget_old_copies(path: &Path) {
    let mut copies: Vec<_> = (1..MIGRATIONS.len())
        .map(|v| copy_path(path, v))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    copies.sort();
    copies.reverse();
    for (_, copy) in copies.into_iter().skip(COPIES_KEPT) {
        if let Err(e) = std::fs::remove_file(&copy) {
            tracing::warn!("removing {}: {e}", copy.display());
        }
    }
}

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
    /// The own profile picture, in base64, and its media type.
    pub const PICTURE: &str = "picture";
    pub const PICTURE_TYPE: &str = "picture_type";
    /// A picture an agent of `klopf mcp` proposes, in base64, empty to remove the picture, and
    /// that agent's name. It waits for the person's OK in Klopf's conversation.
    pub const PICTURE_PROPOSED: &str = "picture_proposed";
    pub const PICTURE_PROPOSED_BY: &str = "picture_proposed_by";
    pub const INVITE_ONLY: &str = "invite_only";
    /// Stage 2: where fetched files go, and how much of it one contact may fill.
    pub const INBOX_DIR: &str = "inbox_dir";
    pub const INBOX_QUOTA_MB: &str = "inbox_quota_mb";
    /// Stage 2: share folders only with contacts verified with a PIN.
    pub const VERIFIED_ONLY: &str = "verified_only";
    /// Stage 3: "Tell me when something waits for me". On unless set to 0.
    pub const NOTIFY_WAITING: &str = "notify_waiting";
    /// Stage 3: the counter that `messages.inbox_pos` takes its numbers from.
    pub const INBOX_POS: &str = "inbox_pos";
    /// The limit: starts or calls an hour, and messages per conversation.
    pub const LIMIT: &str = "limit";
    /// SPEC-APPS: whether apps can reach this Klopf, the address they use on the internet, and
    /// the address and port here, and which way the person takes.
    pub const APPS_ON: &str = "apps_on";
    pub const APPS_ADDRESS: &str = "apps_address";
    pub const APPS_LISTEN: &str = "apps_listen";
    pub const APPS_WAY: &str = "apps_way";
}

/// The limit unless the person set another (SPEC-TASKS, "The limit").
pub const DEFAULT_LIMIT: u32 = 60;
/// The highest limit the person can set.
pub const MAX_LIMIT: u32 = 1000;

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
        refuse_newer(&conn)?;
        copy_before_update(&conn, path)
            .context("Klopf could not copy its data before the update, so it changed nothing. Is the disk full?")?;
        migrate(&mut conn).context("updating the schema")?;
        forget_old_copies(path);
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

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.conn().execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    /// The keys that begin with `prefix`.
    pub fn setting_keys(&self, prefix: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key FROM settings WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key")?;
        let keys = stmt.query_map([prefix], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(keys)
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

    /// A database of a newer Klopf is not opened: an older Klopf could damage what it does
    /// not know. One sentence says what to do.
    #[test]
    fn a_newer_database_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        drop(Store::open(&path).unwrap());
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", (MIGRATIONS.len() + 1) as i64).unwrap();
        }
        let e = Store::open(&path).err().expect("refused").to_string();
        assert_eq!(
            e,
            format!(
                "This data was written by a newer Klopf (database version {}, this Klopf knows {}). Install that \
                 version again.",
                MIGRATIONS.len() + 1,
                MIGRATIONS.len()
            )
        );
        let conn = Connection::open(&path).unwrap();
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v as usize, MIGRATIONS.len() + 1, "left as it was");
    }

    /// A database in schema `version`, with a contact named by `version`.
    fn old_store(path: &Path, version: usize) {
        let conn = Connection::open(path).unwrap();
        for (i, sql) in MIGRATIONS[..version].iter().enumerate() {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", (i + 1) as i64).unwrap();
        }
        conn.execute(
            "INSERT INTO contacts (device_id, state, created_at, updated_at) VALUES (?1, 'accepted', 'a', 'a')",
            [version.to_string()],
        )
        .unwrap();
    }

    fn copies(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.contains(".bak"))
            .collect();
        names.sort();
        names
    }

    /// Before an update the database is copied as it was, for its owner alone. A new one and
    /// one that is up to date are not.
    #[test]
    fn an_update_copies_the_database_first() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        old_store(&path, 6);
        // Left by an update that was cut off.
        std::fs::write(dir.path().join("klopf.sqlite.v6.bak.part"), b"half").unwrap();
        drop(Store::open(&path).unwrap());
        assert_eq!(copies(dir.path()), ["klopf.sqlite.v6.bak"]);

        let copy = dir.path().join("klopf.sqlite.v6.bak");
        assert_eq!(std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600);
        let conn = Connection::open(&copy).unwrap();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        let contact: String = conn.query_row("SELECT device_id FROM contacts", [], |r| r.get(0)).unwrap();
        assert_eq!((version, contact.as_str()), (6, "6"));
        drop(conn);

        // Up to date: no other copy. Put back, the copy opens and is updated again.
        drop(Store::open(&path).unwrap());
        assert_eq!(copies(dir.path()), ["klopf.sqlite.v6.bak"]);
        std::fs::copy(&copy, &path).unwrap();
        assert_eq!(Store::open(&path).unwrap().count_contacts(ContactState::Accepted).unwrap(), 1);

        let fresh = tempfile::tempdir().unwrap();
        drop(Store::open(&fresh.path().join("klopf.sqlite")).unwrap());
        assert!(copies(fresh.path()).is_empty());
    }

    #[test]
    fn only_the_newest_copies_stay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        for (v, minutes) in [(3, 1), (9, 2), (12, 3)] {
            let f = std::fs::File::create(copy_path(&path, v)).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(minutes * 60)).unwrap();
        }
        old_store(&path, 6);
        drop(Store::open(&path).unwrap());
        assert_eq!(copies(dir.path()), ["klopf.sqlite.v3.bak", "klopf.sqlite.v6.bak"]);
    }

    /// Without a copy nothing is changed.
    #[test]
    fn no_update_without_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        old_store(&path, 6);
        // A folder in the copy's place: it cannot be written.
        std::fs::create_dir(copy_path(&path, 6)).unwrap();
        let e = format!("{:#}", Store::open(&path).err().expect("refused"));
        assert!(e.starts_with("Klopf could not copy its data before the update"), "{e}");
        let conn = Connection::open(&path).unwrap();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, 6);
        assert_eq!(copies(dir.path()), ["klopf.sqlite.v6.bak"], "no part is left");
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

    /// A store of Stage 2 (version 8) gains the Stage 3 columns and tables. Incoming messages
    /// keep their place in the inbox: `inbox_pos` equals `seq`, so the stored cursors stay
    /// right, and new positions start above every `seq`. Events survive the copy.
    #[test]
    fn migrates_a_stage_2_store_to_stage_3() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            for (i, sql) in MIGRATIONS[..8].iter().enumerate() {
                conn.execute_batch(sql).unwrap();
                conn.pragma_update(None, "user_version", (i + 1) as i64).unwrap();
            }
            conn.execute("INSERT INTO agents (name, created_at) VALUES ('books', 'c')", []).unwrap();
            for (id, direction) in [("m1", "in"), ("m2", "out"), ("m3", "in")] {
                conn.execute(
                    "INSERT INTO messages (id, direction, contact, from_agent, to_agent, text, state, deadline, created_at)
                     VALUES (?1, ?2, 'x', 'tax', 'books', 'hi', 'received', 'd', 'c')",
                    params![id, direction],
                )
                .unwrap();
            }
            conn.execute("INSERT INTO settings (key, value) VALUES ('inbox_cursor:books', '1')", []).unwrap();
            conn.execute(
                "INSERT INTO events (at, direction, contact, own_agent, peer_agent, kind, path)
                 VALUES ('a', 'in', 'x', 'books', 'tax', 'list', '2026')",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        {
            let conn = store.conn();
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(version as usize, MIGRATIONS.len());
            let positions: Vec<(String, Option<i64>, i64)> = conn
                .prepare("SELECT id, inbox_pos, seq FROM messages ORDER BY seq")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert_eq!(positions, [("m1".into(), Some(1), 1), ("m2".into(), None, 2), ("m3".into(), Some(3), 3)]);
            let (level, minutes, command): (String, i64, Option<String>) = conn
                .query_row("SELECT on_message, run_minutes, command FROM agents WHERE name = 'books'", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .unwrap();
            assert_eq!((level.as_str(), minutes, command), ("nothing", 15, None));
            let hold: i64 =
                conn.query_row("SELECT COUNT(*) FROM contacts WHERE hold_incoming <> 0", [], |r| r.get(0)).unwrap();
            assert_eq!(hold, 0);
            let runs: i64 = conn.query_row("SELECT COUNT(*) FROM runs", [], |r| r.get(0)).unwrap();
            assert_eq!(runs, 0);
            let path: String = conn.query_row("SELECT path FROM events WHERE kind = 'list'", [], |r| r.get(0)).unwrap();
            assert_eq!(path, "2026");
            conn.execute(
                "INSERT INTO events (at, direction, contact, own_agent, peer_agent, kind)
                 VALUES ('b', '', '', 'books', '', 'command_changed')",
                [],
            )
            .unwrap();
        }
        assert!(store.flag(keys::NOTIFY_WAITING).unwrap(), "on by default");
        assert_eq!(store.setting(keys::INBOX_POS).unwrap().as_deref(), Some("3"));
        // The cursor of books stood at 1: m3 is still new, m1 is not.
        let new: Vec<String> =
            store.inbox("books", store.inbox_cursor("books").unwrap(), 10).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(new, ["m3"]);
        // A message stored now gets a position above every seq.
        store.store_incoming("x", "m4", "tax", "books", "hi", None, "2099-01-01T00:00:00Z").unwrap();
        let m4 = store.inbox("books", 3, 10).unwrap();
        assert_eq!(m4.len(), 1);
        assert_eq!(m4[0].inbox_pos, Some(4));
    }

    #[test]
    fn reopening_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("klopf.sqlite");
        Store::open(&path).unwrap().set_setting(keys::NAME, "Ben").unwrap();
        assert_eq!(Store::open(&path).unwrap().setting(keys::NAME).unwrap().as_deref(), Some("Ben"));
    }
}
