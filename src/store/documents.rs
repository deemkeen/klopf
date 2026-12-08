//! What serving and fetching documents leaves in the store: receipts, events, and the
//! outcomes of reads under `seen_requests` (SPEC-STAGE2, "A repeated request" and "What the
//! serving side records").

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};

use super::Store;
use crate::proto::{msg::now, signed::Signed};

/// The outcome stored for a read that ended with an error: `error:<code>`.
pub const ERROR_PREFIX: &str = "error:";
/// The outcome stored for a read that was served: `receipt:<id>`.
pub const RECEIPT_PREFIX: &str = "receipt:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptDirection {
    /// We served the file and signed the receipt.
    Issued,
    /// We fetched the file and signed the acknowledgement.
    Received,
}

impl ReceiptDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            ReceiptDirection::Issued => "issued",
            ReceiptDirection::Received => "received",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Receipt {
    pub direction: ReceiptDirection,
    /// The SHA-256 of the body bytes, as hex.
    pub id: String,
    pub contact: String,
    pub request_id: String,
    pub grant_id: String,
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub signed: Signed,
    pub ack: Option<String>,
    pub acked_at: Option<String>,
    pub created_at: String,
}

const RECEIPT_COLUMNS: &str =
    "direction, id, contact, request_id, grant_id, path, size, sha256, body, sig, ack, acked_at, created_at";

fn receipt_row(r: &Row<'_>) -> rusqlite::Result<Receipt> {
    Ok(Receipt {
        direction: if r.get::<_, String>(0)? == "issued" {
            ReceiptDirection::Issued
        } else {
            ReceiptDirection::Received
        },
        id: r.get(1)?,
        contact: r.get(2)?,
        request_id: r.get(3)?,
        grant_id: r.get(4)?,
        path: r.get(5)?,
        size: r.get::<_, i64>(6)? as u64,
        sha256: r.get(7)?,
        signed: Signed { body: r.get(8)?, sig: r.get(9)? },
        ack: r.get(10)?,
        acked_at: r.get(11)?,
        created_at: r.get(12)?,
    })
}

/// What a served read stores.
#[derive(Debug, Clone)]
pub struct NewReceipt<'a> {
    pub id: &'a str,
    pub contact: &'a str,
    pub request_id: &'a str,
    pub grant_id: &'a str,
    pub path: &'a str,
    pub size: u64,
    pub sha256: &'a str,
    pub signed: &'a Signed,
}

/// One row of the serving side's record of lists and refusals.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub seq: i64,
    pub at: String,
    pub direction: String,
    pub contact: String,
    pub own_agent: String,
    pub peer_agent: String,
    pub kind: String,
    pub grant_id: Option<String>,
    pub path: Option<String>,
    pub code: Option<String>,
    pub count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    List,
    Refused,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::List => "list",
            EventKind::Refused => "refused",
        }
    }
}

/// An event to record. The same one from the same contact within [`EVENT_MERGE_SECS`] raises
/// the counter of the row instead of adding one.
#[derive(Debug, Clone)]
pub struct NewEvent<'a> {
    pub contact: &'a str,
    pub own_agent: &'a str,
    pub peer_agent: &'a str,
    pub kind: EventKind,
    pub grant_id: Option<&'a str>,
    pub path: Option<&'a str>,
    pub code: Option<&'a str>,
}

/// Events within this many seconds of a row are counted on it.
pub const EVENT_MERGE_SECS: i64 = 600;

fn ago(secs: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// How a served read was stored.
#[derive(Debug, Clone, PartialEq)]
pub enum StoredRead {
    New,
    /// The pair of contact and `id` was known already: its stored outcome.
    Known(String),
}

impl Store {
    /// Records a read that ended with an error, once per pair of contact and `id`. Returns the
    /// outcome that was stored before, if there was one.
    ///
    /// `replacing` names the outcome a read after an approval replaces, `approval:<seq>`.
    pub fn store_read_error(
        &self,
        contact: &str,
        id: &str,
        code: &str,
        replacing: Option<&str>,
    ) -> Result<Option<String>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let known = seen(&tx, contact, id)?;
        if let Some(k) = known.filter(|k| Some(k.as_str()) != replacing) {
            return Ok(Some(k));
        }
        set_outcome(&tx, contact, id, &format!("{ERROR_PREFIX}{code}"))?;
        tx.commit()?;
        Ok(None)
    }

    /// Stores the receipt of a served read and its outcome, in one transaction.
    /// `replacing` names the outcome a read after an approval replaces, `approval:<seq>`.
    pub fn store_served_read(&self, r: &NewReceipt<'_>, replacing: Option<&str>) -> Result<StoredRead> {
        let now = now();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(known) = seen(&tx, r.contact, r.request_id)?.filter(|k| Some(k.as_str()) != replacing) {
            return Ok(StoredRead::Known(known));
        }
        tx.execute(
            &format!("INSERT INTO receipts ({RECEIPT_COLUMNS}) VALUES ('issued', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, NULL, ?10)"),
            params![
                r.id,
                r.contact,
                r.request_id,
                r.grant_id,
                r.path,
                r.size as i64,
                r.sha256,
                r.signed.body,
                r.signed.sig,
                now
            ],
        )?;
        set_outcome(&tx, r.contact, r.request_id, &format!("{RECEIPT_PREFIX}{}", r.id))?;
        tx.commit()?;
        Ok(StoredRead::New)
    }

    /// Stores a receipt we received with the acknowledgement we signed. Once per ID.
    /// `acked_at` stays empty until the acknowledgement is known to have arrived.
    pub fn store_received_receipt(&self, r: &NewReceipt<'_>, ack: &str) -> Result<bool> {
        let now = now();
        let n = self.conn().execute(
            &format!(
                "INSERT OR IGNORE INTO receipts ({RECEIPT_COLUMNS}) VALUES ('received', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, ?11)"
            ),
            params![
                r.id,
                r.contact,
                r.request_id,
                r.grant_id,
                r.path,
                r.size as i64,
                r.sha256,
                r.signed.body,
                r.signed.sig,
                ack,
                now
            ],
        )?;
        Ok(n == 1)
    }

    pub fn receipt(&self, direction: ReceiptDirection, id: &str) -> Result<Option<Receipt>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {RECEIPT_COLUMNS} FROM receipts WHERE direction = ?1 AND id = ?2"),
                params![direction.as_str(), id],
                receipt_row,
            )
            .optional()?)
    }

    /// Receipts in one direction, of one contact or of all, newest first.
    pub fn receipts(&self, direction: ReceiptDirection, contact: Option<&str>, limit: u32) -> Result<Vec<Receipt>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {RECEIPT_COLUMNS} FROM receipts WHERE direction = ?1 AND (?2 IS NULL OR contact = ?2)
             ORDER BY created_at DESC, rowid DESC LIMIT ?3"
        ))?;
        Ok(stmt
            .query_map(params![direction.as_str(), contact, limit], receipt_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The receipt issued to a contact for one request.
    pub fn issued_receipt_for(&self, contact: &str, request_id: &str) -> Result<Option<Receipt>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {RECEIPT_COLUMNS} FROM receipts WHERE direction = 'issued' AND contact = ?1 AND request_id = ?2"
                ),
                params![contact, request_id],
                receipt_row,
            )
            .optional()?)
    }

    /// The receipt received from a contact for one request.
    pub fn received_receipt_for(&self, contact: &str, request_id: &str) -> Result<Option<Receipt>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {RECEIPT_COLUMNS} FROM receipts WHERE direction = 'received' AND contact = ?1 AND request_id = ?2"
                ),
                params![contact, request_id],
                receipt_row,
            )
            .optional()?)
    }

    /// Received receipts whose acknowledgement has not been seen to arrive, stored since `since`.
    pub fn unconfirmed_acks(&self, since: &str) -> Result<Vec<Receipt>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {RECEIPT_COLUMNS} FROM receipts
             WHERE direction = 'received' AND acked_at IS NULL AND ack IS NOT NULL AND created_at >= ?1
             ORDER BY created_at"
        ))?;
        Ok(stmt.query_map([since], receipt_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes that our acknowledgement of a received receipt arrived.
    pub fn ack_delivered(&self, id: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE receipts SET acked_at = ?2 WHERE direction = 'received' AND id = ?1 AND acked_at IS NULL",
            params![id, now()],
        )?;
        Ok(n == 1)
    }

    /// Receipts of either direction whose ID starts with `prefix`, at most `limit`.
    pub fn receipts_by_prefix(&self, prefix: &str, limit: u32) -> Result<Vec<Receipt>> {
        if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(vec![]);
        }
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {RECEIPT_COLUMNS} FROM receipts WHERE substr(id, 1, ?2) = ?1 ORDER BY created_at DESC LIMIT ?3"
        ))?;
        let prefix = prefix.to_ascii_lowercase();
        Ok(stmt
            .query_map(params![prefix, prefix.len() as i64, limit], receipt_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Stores the acknowledgement of an issued receipt. The first one counts.
    pub fn set_receipt_ack(&self, id: &str, ack: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE receipts SET ack = ?2, acked_at = ?3 WHERE direction = 'issued' AND id = ?1 AND ack IS NULL",
            params![id, ack, now()],
        )?;
        Ok(n == 1)
    }

    /// Records an event, or counts it on the same event of the last 10 minutes.
    pub fn record_event(&self, e: &NewEvent<'_>) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let since = ago(EVENT_MERGE_SECS);
        let n = tx.execute(
            "UPDATE events SET count = count + 1
             WHERE seq = (SELECT seq FROM events
                          WHERE direction = 'in' AND contact = ?1 AND own_agent = ?2 AND peer_agent = ?3
                            AND kind = ?4 AND grant_id IS ?5 AND path IS ?6 AND code IS ?7 AND at >= ?8
                          ORDER BY seq DESC LIMIT 1)",
            params![e.contact, e.own_agent, e.peer_agent, e.kind.as_str(), e.grant_id, e.path, e.code, since],
        )?;
        if n == 0 {
            tx.execute(
                "INSERT INTO events (at, direction, contact, own_agent, peer_agent, kind, grant_id, path, code)
                 VALUES (?1, 'in', ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![now(), e.contact, e.own_agent, e.peer_agent, e.kind.as_str(), e.grant_id, e.path, e.code],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The file events (lists and refusals) of one contact, or of all, newest first. Changed
    /// and paused commands share the table; [`Store::command_events`] reads those.
    pub fn events(&self, contact: Option<&str>, limit: u32) -> Result<Vec<Event>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT seq, at, direction, contact, own_agent, peer_agent, kind, grant_id, path, code, count
             FROM events WHERE kind IN ('list', 'refused') AND (?1 IS NULL OR contact = ?1)
             ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![contact, limit], |r| {
            Ok(Event {
                seq: r.get(0)?,
                at: r.get(1)?,
                direction: r.get(2)?,
                contact: r.get(3)?,
                own_agent: r.get(4)?,
                peer_agent: r.get(5)?,
                kind: r.get(6)?,
                grant_id: r.get(7)?,
                path: r.get(8)?,
                code: r.get(9)?,
                count: r.get::<_, i64>(10)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Forgets events older than `before`.
    pub fn prune_events(&self, before: &str) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM events WHERE at < ?1", [before])?)
    }
}

/// Records or replaces the outcome of a request.
fn set_outcome(tx: &rusqlite::Transaction<'_>, contact: &str, id: &str, outcome: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO seen_requests (contact, request_id, outcome, created_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (contact, request_id) DO UPDATE SET outcome = excluded.outcome",
        params![contact, id, outcome, now()],
    )?;
    Ok(())
}

fn seen(tx: &rusqlite::Transaction<'_>, contact: &str, id: &str) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT outcome FROM seen_requests WHERE contact = ?1 AND request_id = ?2",
            params![contact, id],
            |r| r.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.db")).unwrap();
        (dir, store)
    }

    fn event<'a>(path: Option<&'a str>, code: Option<&'a str>) -> NewEvent<'a> {
        NewEvent {
            contact: "anna",
            own_agent: "books",
            peer_agent: "tax",
            kind: if code.is_some() { EventKind::Refused } else { EventKind::List },
            grant_id: Some("g-1"),
            path,
            code,
        }
    }

    #[test]
    fn the_same_event_raises_a_counter() {
        let (_d, s) = store();
        s.record_event(&event(Some("2026"), None)).unwrap();
        s.record_event(&event(Some("2026"), None)).unwrap();
        s.record_event(&event(Some("2027"), None)).unwrap();
        s.record_event(&event(None, Some("no_grant"))).unwrap();
        s.record_event(&event(None, Some("no_grant"))).unwrap();
        let rows = s.events(Some("anna"), 10).unwrap();
        let counts: Vec<_> = rows.iter().map(|e| (e.path.as_deref(), e.code.as_deref(), e.count)).collect();
        assert_eq!(counts, [(None, Some("no_grant"), 2), (Some("2027"), None, 1), (Some("2026"), None, 2)]);
        // An old row is not counted on.
        s.conn().execute("UPDATE events SET at = '2020-01-01T00:00:00Z'", []).unwrap();
        s.record_event(&event(Some("2026"), None)).unwrap();
        assert_eq!(s.events(None, 10).unwrap().len(), 4);
        assert_eq!(s.prune_events("2021-01-01T00:00:00Z").unwrap(), 3);
    }

    #[test]
    fn a_read_is_stored_once() {
        let (_d, s) = store();
        let signed = Signed { body: "Ym9keQ==".into(), sig: "ed25519:00".into() };
        let r = NewReceipt {
            id: "abc",
            contact: "anna",
            request_id: "r1",
            grant_id: "g-1",
            path: "a.pdf",
            size: 3,
            sha256: "00",
            signed: &signed,
        };
        assert_eq!(s.store_served_read(&r, None).unwrap(), StoredRead::New);
        assert_eq!(s.store_served_read(&r, None).unwrap(), StoredRead::Known("receipt:abc".into()));
        assert_eq!(s.seen_outcome("anna", "r1").unwrap().as_deref(), Some("receipt:abc"));
        let got = s.issued_receipt_for("anna", "r1").unwrap().unwrap();
        assert_eq!((got.id.as_str(), got.size, got.ack.as_deref()), ("abc", 3, None));
        assert!(s.set_receipt_ack("abc", "ed25519:11").unwrap());
        assert!(!s.set_receipt_ack("abc", "ed25519:22").unwrap(), "the first acknowledgement counts");
        assert_eq!(s.receipt(ReceiptDirection::Issued, "abc").unwrap().unwrap().ack.as_deref(), Some("ed25519:11"));
        // An error for a known id changes nothing.
        assert_eq!(s.store_read_error("anna", "r1", "not_found", None).unwrap().as_deref(), Some("receipt:abc"));
        assert_eq!(s.store_read_error("anna", "r2", "not_found", None).unwrap(), None);
        assert_eq!(s.seen_outcome("anna", "r2").unwrap().as_deref(), Some("error:not_found"));
        // An outcome is replaced only when it is the one named.
        assert_eq!(
            s.store_read_error("anna", "r2", "denied", Some("approval:1")).unwrap().as_deref(),
            Some("error:not_found")
        );
        s.conn().execute("UPDATE seen_requests SET outcome = 'approval:1' WHERE request_id = 'r2'", []).unwrap();
        assert_eq!(s.store_read_error("anna", "r2", "not_found", Some("approval:1")).unwrap(), None);
        assert_eq!(s.seen_outcome("anna", "r2").unwrap().as_deref(), Some("error:not_found"));
        s.conn().execute("UPDATE seen_requests SET outcome = 'approval:1' WHERE request_id = 'r2'", []).unwrap();
        let r2 = NewReceipt { id: "def", request_id: "r2", ..r };
        assert_eq!(s.store_served_read(&r2, Some("approval:1")).unwrap(), StoredRead::New);
        assert_eq!(s.seen_outcome("anna", "r2").unwrap().as_deref(), Some("receipt:def"));
    }
}
