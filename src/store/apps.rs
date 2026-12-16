//! The apps that may reach this Klopf from outside (SPEC-APPS): the Claude app as one more
//! agent, with a key and two settings. The contacts it knows are the agent's visibility.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::{Fetch, Grant, Message, Store, fetches, grants, messages};
use crate::proto::msg::now;

/// One app. Its key is never among this: only the key's hash is stored, and nobody asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    /// Its agent.
    pub name: String,
    /// `claude`; `chatgpt` once Klopf has a sign-in for it.
    pub provider: String,
    /// "Ask me before it sends": every message of the app is held.
    pub ask_first: bool,
    pub created_at: String,
    /// When its key ends. `None`: not before "Disconnect".
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
}

impl App {
    /// Whether its key has ended at `at`, a time as [`now`] writes it.
    pub fn ended(&self, at: &str) -> bool {
        self.expires_at.as_deref().is_some_and(|e| e <= at)
    }
}

/// What a new app starts with.
pub struct NewApp<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub provider: &'a str,
    /// The SHA-256 of its key, in hex.
    pub key_hash: &'a str,
    pub ask_first: bool,
    pub expires_at: Option<&'a str>,
    /// The device IDs of the contacts it knows.
    pub contacts: &'a [String],
}

const COLUMNS: &str = "agent, provider, ask_first, created_at, expires_at, last_used_at";

fn from_row(r: &Row<'_>) -> rusqlite::Result<App> {
    Ok(App {
        name: r.get(0)?,
        provider: r.get(1)?,
        ask_first: r.get(2)?,
        created_at: r.get(3)?,
        expires_at: r.get(4)?,
        last_used_at: r.get(5)?,
    })
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The local reason of what ended because the app was disconnected, or the contact unticked.
pub const APP_STOPPED: &str = "app_stopped";

impl Store {
    /// Adds an app with a new agent of its own. Returns false if there is an agent with
    /// that name. Messages an earlier agent of the same name left behind count as read.
    pub fn add_app(&self, new: &NewApp<'_>) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let at = now();
        let added = tx.execute(
            "INSERT INTO agents (name, description, created_at) VALUES (?1, ?2, ?3) ON CONFLICT (name) DO NOTHING",
            params![new.name, new.description, at],
        )?;
        if added == 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO apps (agent, provider, key_hash, ask_first, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![new.name, new.provider, new.key_hash, new.ask_first, at, new.expires_at],
        )?;
        for c in new.contacts {
            tx.execute(
                "INSERT INTO visibility (agent, contact) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                params![new.name, c],
            )?;
        }
        tx.execute(
            "INSERT INTO settings (key, value)
             SELECT ?2, CAST(MAX(inbox_pos) AS TEXT) FROM messages WHERE to_agent = ?1 HAVING MAX(inbox_pos) IS NOT NULL
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![new.name, messages::cursor_key(new.name)],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn app(&self, name: &str) -> Result<Option<App>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM apps WHERE agent = ?1"), [name], from_row)
            .optional()?)
    }

    pub fn is_app(&self, name: &str) -> Result<bool> {
        Ok(self.app(name)?.is_some())
    }

    pub fn apps(&self) -> Result<Vec<App>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM apps ORDER BY agent"))?;
        Ok(stmt.query_map([], from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The app whose key has this hash, unless the key has ended.
    pub fn app_by_key(&self, key_hash: &str) -> Result<Option<App>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS}, key_hash FROM apps WHERE key_hash IS NOT NULL"))?;
        let all = stmt
            .query_map([], |r| Ok((from_row(r)?, r.get::<_, String>(6)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let at = now();
        // Every one is compared, so the time says nothing about which fits.
        let found = all.into_iter().fold(
            None,
            |found, (app, h)| {
                if same(h.as_bytes(), key_hash.as_bytes()) { Some(app) } else { found }
            },
        );
        Ok(found.filter(|a| !a.ended(&at)))
    }

    /// Gives an app another key. The old one ends with this.
    pub fn set_app_key(&self, name: &str, key_hash: &str, expires_at: Option<&str>) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE apps SET key_hash = ?2, expires_at = ?3 WHERE agent = ?1",
            params![name, key_hash, expires_at],
        )?;
        Ok(n == 1)
    }

    pub fn set_app_ask_first(&self, name: &str, on: bool) -> Result<bool> {
        Ok(self.conn().execute("UPDATE apps SET ask_first = ?2 WHERE agent = ?1", params![name, on])? == 1)
    }

    /// A new end for the key it has.
    pub fn set_app_end(&self, name: &str, expires_at: Option<&str>) -> Result<bool> {
        Ok(self.conn().execute("UPDATE apps SET expires_at = ?2 WHERE agent = ?1", params![name, expires_at])? == 1)
    }

    /// Notes a call, to the minute: a waiting app calls often, and nobody needs the second.
    /// Returns whether it noted one.
    pub fn note_app_used(&self, name: &str) -> Result<bool> {
        let minute_ago = crate::daemon::linking::before(std::time::Duration::from_secs(60));
        let n = self.conn().execute(
            "UPDATE apps SET last_used_at = ?2 WHERE agent = ?1 AND (last_used_at IS NULL OR last_used_at <= ?3)",
            params![name, now(), minute_ago],
        )?;
        Ok(n == 1)
    }

    /// Ends an app: its key is gone and its agent hidden. The agent and its messages stay.
    pub fn remove_app(&self, name: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute("DELETE FROM apps WHERE agent = ?1", [name])?;
        if n == 1 {
            tx.execute("DELETE FROM visibility WHERE agent = ?1", [name])?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// Ends what is still on its way from an app to contacts that do not see it now: its queued
    /// messages and calls, and its open fetches. Returns the messages.
    pub fn stop_app(&self, name: &str) -> Result<Vec<i64>> {
        let unseen = "contact NOT IN (SELECT contact FROM visibility WHERE agent = ?1)";
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let stopped = tx
            .prepare(&format!(
                "UPDATE messages SET state = 'rejected', error = '{APP_STOPPED}', done_at = ?2, next_try_at = NULL
                 WHERE direction = 'out' AND state = 'queued' AND from_agent = ?1 AND {unseen} RETURNING seq"
            ))?
            .query_map(params![name, now()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute(
            &format!(
                "UPDATE fetches SET state = 'rejected', error = '{APP_STOPPED}', done_at = ?2, next_try_at = NULL
                 WHERE state IN ('working', 'needs_approval') AND own_agent = ?1 AND {unseen}"
            ),
            params![name, now()],
        )?;
        tx.commit()?;
        Ok(stopped)
    }

    /// The bytes of the files that wait with an app's held messages.
    pub fn held_bytes(&self, name: &str) -> Result<u64> {
        Ok(self.conn().query_row(
            "SELECT coalesce(sum(length(f.bytes)), 0) FROM held_files f JOIN messages m ON m.seq = f.message
             WHERE m.from_agent = ?1",
            [name],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }

    /// As [`Store::inbox`], with the messages of contacts only that are linked and see the
    /// agent now: an app knows nothing of the others.
    pub fn app_inbox(&self, name: &str, after: i64, limit: u32) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM messages WHERE direction = 'in' AND to_agent = ?1 AND inbox_pos > ?2
               AND contact IN (SELECT v.contact FROM visibility v JOIN contacts c ON c.device_id = v.contact
                               WHERE v.agent = ?1 AND c.state = 'accepted')
             ORDER BY inbox_pos LIMIT ?3",
            messages::COLUMNS
        ))?;
        Ok(stmt.query_map(params![name, after, limit], messages::from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// What an app and one contact wrote to each other since the app was connected, newest first.
    /// What waits for the person's OK before it reaches the inbox is not there, nor are calls of tools.
    pub fn app_conversation(&self, name: &str, contact: &str, since: &str, limit: u32) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM messages WHERE contact = ?2 AND created_at >= ?3
               AND id NOT IN (SELECT id FROM operator_calls WHERE from_agent = ?1)
               AND ((direction = 'out' AND from_agent = ?1) OR (direction = 'in' AND to_agent = ?1 AND inbox_pos > 0))
             ORDER BY seq DESC LIMIT ?4",
            messages::COLUMNS
        ))?;
        Ok(stmt
            .query_map(params![name, contact, since, limit], messages::from_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The place of a message in an app's inbox, by its ID. Two contacts can use the same ID:
    /// then the oldest after `after` counts, so that no more is marked as read than was meant.
    pub fn app_inbox_pos(&self, name: &str, id: &str, after: i64) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT inbox_pos FROM messages WHERE direction = 'in' AND to_agent = ?1 AND id = ?2 AND inbox_pos > 0
                   AND contact IN (SELECT v.contact FROM visibility v JOIN contacts c ON c.device_id = v.contact
                                   WHERE v.agent = ?1 AND c.state = 'accepted')
                 ORDER BY inbox_pos > ?3 DESC, inbox_pos LIMIT 1",
                params![name, id, after],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The folders an app may read: of the contacts it knows, and shared with its agent or with
    /// all agents. One a contact shares with another agent only stays that agent's.
    pub fn app_folders(&self, name: &str) -> Result<Vec<Grant>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM grants WHERE direction = 'received' AND state = 'active' AND own_agent IN (?1, '*')
               AND contact IN (SELECT v.contact FROM visibility v JOIN contacts c ON c.device_id = v.contact
                               WHERE v.agent = ?1 AND c.state = 'accepted')
             ORDER BY label, peer_agent, id",
            grants::COLUMNS
        ))?;
        Ok(stmt.query_map([name], grants::row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes that an app asked for a file, until [`Store::app_read_given`].
    pub fn note_app_read(&self, name: &str, fetch: i64) -> Result<()> {
        self.conn().execute("INSERT INTO app_reads (agent, fetch) VALUES (?1, ?2)", params![name, fetch])?;
        Ok(())
    }

    /// The newest fetch of this file the app asked for and was not given, unless it ended
    /// before `since`.
    pub fn app_read(&self, name: &str, g: &Grant, path: &str, since: &str) -> Result<Option<Fetch>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {} FROM fetches WHERE seq IN (SELECT fetch FROM app_reads WHERE agent = ?1)
                       AND contact = ?2 AND grant_id = ?3 AND path = ?4 AND (done_at IS NULL OR done_at >= ?5)
                     ORDER BY seq DESC LIMIT 1",
                    fetches::COLUMNS
                ),
                params![name, g.contact, g.id, path, since],
                fetches::row,
            )
            .optional()?)
    }

    /// The app has the file, or the reason why not.
    pub fn app_read_given(&self, name: &str, fetch: i64) -> Result<()> {
        self.conn().execute("DELETE FROM app_reads WHERE agent = ?1 AND fetch = ?2", params![name, fetch])?;
        Ok(())
    }

    /// How many messages an agent wrote at `since` or later, held ones included.
    pub fn written_since(&self, agent: &str, since: &str) -> Result<u32> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM messages WHERE direction = 'out' AND from_agent = ?1 AND created_at >= ?2",
            params![agent, since],
            |r| r.get(0),
        )?)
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

    fn new<'a>(name: &'a str, key_hash: &'a str, expires_at: Option<&'a str>) -> NewApp<'a> {
        NewApp {
            name,
            description: "Claude app.",
            provider: "claude",
            key_hash,
            ask_first: true,
            expires_at,
            contacts: &[],
        }
    }

    #[test]
    fn an_app_is_found_by_its_key_until_it_ends() {
        let (_d, s) = store();
        assert!(s.add_app(&new("claude-app", "aa", None)).unwrap());
        assert!(!s.add_app(&new("claude-app", "bb", None)).unwrap(), "an agent that exists cannot become an app");
        s.add_agent("books", "").unwrap();
        assert!(!s.add_app(&new("books", "bb", None)).unwrap());
        assert_eq!(s.app_by_key("aa").unwrap().unwrap().name, "claude-app");
        assert!(s.app_by_key("bb").unwrap().is_none());
        assert!(s.app_by_key("").unwrap().is_none());

        assert!(s.set_app_key("claude-app", "cc", None).unwrap());
        assert!(s.app_by_key("aa").unwrap().is_none(), "the old key ended");
        assert!(s.app_by_key("cc").unwrap().is_some());
        s.set_app_key("claude-app", "cc", Some("2020-01-01T00:00:00Z")).unwrap();
        assert!(s.app_by_key("cc").unwrap().is_none(), "its date has passed");
    }

    #[test]
    fn ending_an_app_hides_its_agent_and_deleting_the_agent_ends_the_app() {
        let (_d, s) = store();
        s.add_app(&new("claude-app", "aa", None)).unwrap();
        s.set_visible("claude-app", "ben", true).unwrap();
        assert!(s.remove_app("claude-app").unwrap());
        assert!(!s.remove_app("claude-app").unwrap());
        assert!(s.app_by_key("aa").unwrap().is_none());
        assert!(s.agent("claude-app").unwrap().unwrap().visible_to.is_empty());

        s.add_app(&new("other-app", "bb", None)).unwrap();
        s.delete_agent("other-app").unwrap();
        assert!(s.app_by_key("bb").unwrap().is_none());
    }
}
