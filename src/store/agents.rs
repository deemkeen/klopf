//! Agents: names under this device, and who may see each one.
//!
//! An agent is a row, not a process. No visibility row means hidden. A row with contact `*`
//! makes the agent visible to every contact.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::Store;
use crate::proto::msg::now;

/// Visible to every contact.
pub const ALL: &str = "*";
/// The longest description, in characters.
pub const MAX_DESCRIPTION: usize = 200;

/// `[a-z0-9][a-z0-9-]{0,31}`
pub fn valid_agent_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=32).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Drops control characters, trims, and cuts to [`MAX_DESCRIPTION`] characters.
pub fn clean_description(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(MAX_DESCRIPTION).collect::<String>().trim().to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub name: String,
    pub description: String,
    pub created_at: String,
    /// Device IDs, or `*` for all contacts. Empty means hidden.
    pub visible_to: Vec<String>,
}

impl Agent {
    pub fn visible_to_all(&self) -> bool {
        self.visible_to.iter().any(|c| c == ALL)
    }

    pub fn visible_to_contact(&self, device_id: &str) -> bool {
        self.visible_to.iter().any(|c| c == ALL || c == device_id)
    }
}

impl Store {
    /// Adds a hidden agent. Returns false if the name is taken.
    pub fn add_agent(&self, name: &str, description: &str) -> Result<bool> {
        let n = self.conn().execute(
            "INSERT INTO agents (name, description, created_at) VALUES (?1, ?2, ?3) ON CONFLICT (name) DO NOTHING",
            params![name, description, now()],
        )?;
        Ok(n == 1)
    }

    pub fn agent(&self, name: &str) -> Result<Option<Agent>> {
        let row = self
            .conn()
            .query_row("SELECT name, description, created_at FROM agents WHERE name = ?1", [name], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            })
            .optional()?;
        match row {
            Some((name, description, created_at)) => {
                let visible_to = self.visibility_of(&name)?;
                Ok(Some(Agent { name, description, created_at, visible_to }))
            }
            None => Ok(None),
        }
    }

    /// All own agents, by name.
    pub fn agents(&self) -> Result<Vec<Agent>> {
        let names: Vec<String> = {
            let conn = self.conn();
            let mut stmt = conn.prepare("SELECT name FROM agents ORDER BY name")?;
            stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::with_capacity(names.len());
        for name in names {
            if let Some(a) = self.agent(&name)? {
                out.push(a);
            }
        }
        Ok(out)
    }

    /// Deletes an agent and its visibility rows.
    pub fn delete_agent(&self, name: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM visibility WHERE agent = ?1", [name])?;
        let n = tx.execute("DELETE FROM agents WHERE name = ?1", [name])?;
        tx.commit()?;
        Ok(n == 1)
    }

    fn visibility_of(&self, agent: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT contact FROM visibility WHERE agent = ?1 ORDER BY contact")?;
        let rows = stmt.query_map([agent], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    }

    /// Replaces the list of contacts that see an agent.
    pub fn set_visibility(&self, agent: &str, contacts: &[String]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM visibility WHERE agent = ?1", [agent])?;
        for c in contacts {
            tx.execute(
                "INSERT INTO visibility (agent, contact) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                params![agent, c],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Shows an agent to one contact (or `*`), or hides it again.
    pub fn set_visible(&self, agent: &str, contact: &str, visible: bool) -> Result<()> {
        if visible {
            self.conn().execute(
                "INSERT INTO visibility (agent, contact) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                params![agent, contact],
            )?;
        } else {
            self.conn().execute("DELETE FROM visibility WHERE agent = ?1 AND contact = ?2", params![agent, contact])?;
        }
        Ok(())
    }

    /// The agents a contact may see: the visibility filter. The caller checks that the
    /// contact is accepted.
    pub fn agents_visible_to_contact(&self, device_id: &str) -> Result<Vec<Agent>> {
        Ok(self.agents()?.into_iter().filter(|a| a.visible_to_contact(device_id)).collect())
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
    fn names() {
        for ok in ["a", "tax", "books-2", "0", &"a".repeat(32)] {
            assert!(valid_agent_name(ok), "{ok}");
        }
        for bad in ["", "-a", "Tax", "a_b", "a b", "ä", &"a".repeat(33), "a/b"] {
            assert!(!valid_agent_name(bad), "{bad}");
        }
    }

    #[test]
    fn new_agents_are_hidden() {
        let (_d, s) = store();
        assert!(s.add_agent("books", "Bookkeeping").unwrap());
        assert!(!s.add_agent("books", "again").unwrap(), "names are unique");
        let a = s.agent("books").unwrap().unwrap();
        assert!(a.visible_to.is_empty());
        assert!(s.agents_visible_to_contact("anna").unwrap().is_empty());
    }

    #[test]
    fn visibility_filter() {
        let (_d, s) = store();
        s.add_agent("books", "").unwrap();
        s.add_agent("tax", "").unwrap();
        s.add_agent("secret", "").unwrap();
        s.set_visible("books", "anna", true).unwrap();
        s.set_visible("tax", ALL, true).unwrap();

        let names = |c: &str| s.agents_visible_to_contact(c).unwrap().into_iter().map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names("anna"), ["books", "tax"]);
        assert_eq!(names("ben"), ["tax"]);

        s.set_visible("books", "anna", false).unwrap();
        assert_eq!(names("anna"), ["tax"]);

        s.set_visibility("tax", &["ben".into()]).unwrap();
        assert_eq!(names("anna"), Vec::<String>::new());
        assert_eq!(names("ben"), ["tax"]);
        assert_eq!(s.agents_visible_to("ben").unwrap(), 1);
    }

    #[test]
    fn deleting_cleans_up() {
        let (_d, s) = store();
        s.add_agent("books", "").unwrap();
        s.set_visible("books", ALL, true).unwrap();
        assert!(s.delete_agent("books").unwrap());
        assert!(!s.delete_agent("books").unwrap());
        s.add_agent("books", "").unwrap();
        assert!(s.agent("books").unwrap().unwrap().visible_to.is_empty(), "a new agent with an old name is hidden");
    }

    #[test]
    fn descriptions_are_cleaned() {
        assert_eq!(clean_description("  Book\u{7}keeping\n "), "Bookkeeping");
        assert_eq!(clean_description(&"x".repeat(500)).len(), MAX_DESCRIPTION);
    }
}
