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

/// The person's own mailbox (SPEC-UI, U6). Others address it as the bare contact name, `anna`,
/// never as `anna/…`. It is no valid agent name, so it never meets an agent of that name, and
/// it has no row in `agents`: the person needs no agent to write and read.
pub const PERSON: &str = "_person";

/// A name a message may come from or go to: an agent's, or the person's.
pub fn valid_mailbox(name: &str) -> bool {
    name == PERSON || valid_agent_name(name)
}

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
    /// What happens when a message for the agent arrives (SPEC-STAGE3). Never shown over MCP.
    #[serde(default)]
    pub on_message: OnMessage,
}

/// The level of "When a message arrives".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// The message waits in the inbox.
    #[default]
    Nothing,
    /// The person gets a notice.
    Notify,
    /// The daemon starts the agent's command, if the sender may start it.
    Command,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Nothing => "nothing",
            Level::Notify => "notify",
            Level::Command => "command",
        }
    }

    fn parse(s: &str) -> Level {
        match s {
            "notify" => Level::Notify,
            "command" => Level::Command,
            _ => Level::Nothing,
        }
    }
}

/// Who may start an agent's command: the person's own agents, and contacts by device ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Triggers {
    pub own: bool,
    pub contacts: Vec<String>,
}

impl Default for Triggers {
    /// "Own agents", as the spec's default.
    fn default() -> Self {
        Triggers { own: true, contacts: Vec::new() }
    }
}

/// The default time limit of a run, in minutes.
pub const DEFAULT_RUN_MINUTES: u32 = 15;

/// The setting "When a message arrives", as `GET /api/agents` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnMessage {
    pub level: Level,
    /// The program and its arguments. Empty until a command is set. Kept when the level
    /// changes, so the person can switch back.
    pub command: Vec<String>,
    /// The working directory of a run. `None` until a command is set.
    pub cwd: Option<String>,
    pub triggers: Triggers,
    pub run_minutes: u32,
    /// The brake stopped the command until the person resumes it.
    pub paused: bool,
    /// The newest run.
    pub last_run: Option<RunSummary>,
}

impl Default for OnMessage {
    fn default() -> Self {
        OnMessage {
            level: Level::Nothing,
            command: Vec::new(),
            cwd: None,
            triggers: Triggers::default(),
            run_minutes: DEFAULT_RUN_MINUTES,
            paused: false,
            last_run: None,
        }
    }
}

/// One run of an agent's command, short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub started_at: String,
    pub ended_at: Option<String>,
    /// `ok`, `failed`, `timeout` or `not_started`; `None` while it runs.
    pub result: Option<String>,
}

/// A checked command block, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandBlock {
    pub command: Vec<String>,
    pub cwd: String,
    pub triggers: Triggers,
    pub run_minutes: u32,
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
            .query_row(
                "SELECT name, description, created_at, on_message, command, cwd, triggers, run_minutes, paused_at
                 FROM agents WHERE name = ?1",
                [name],
                |r| {
                    let command: Option<String> = r.get(4)?;
                    let triggers: Option<String> = r.get(6)?;
                    let on_message = OnMessage {
                        level: Level::parse(&r.get::<_, String>(3)?),
                        command: command.and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default(),
                        cwd: r.get(5)?,
                        triggers: triggers.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
                        run_minutes: r.get::<_, i64>(7)?.clamp(1, i64::from(u32::MAX)) as u32,
                        paused: r.get::<_, Option<String>>(8)?.is_some(),
                        last_run: None,
                    };
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, on_message))
                },
            )
            .optional()?;
        match row {
            Some((name, description, created_at, mut on_message)) => {
                let visible_to = self.visibility_of(&name)?;
                on_message.last_run = self.last_run(&name)?;
                Ok(Some(Agent { name, description, created_at, visible_to, on_message }))
            }
            None => Ok(None),
        }
    }

    /// Sets the level of "When a message arrives", and the command block if one is given.
    /// Returns false if there is no such agent. A block without a folder is refused.
    pub fn set_on_message(&self, name: &str, level: Level, block: Option<&CommandBlock>) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(b) = block
            && b.cwd.is_empty()
        {
            anyhow::bail!("a command needs a folder");
        }
        let n = tx.execute("UPDATE agents SET on_message = ?2 WHERE name = ?1", params![name, level.as_str()])?;
        if let Some(b) = block {
            tx.execute(
                "UPDATE agents SET command = ?2, cwd = ?3, triggers = ?4, run_minutes = ?5 WHERE name = ?1",
                params![
                    name,
                    serde_json::to_string(&b.command)?,
                    b.cwd,
                    serde_json::to_string(&b.triggers)?,
                    b.run_minutes
                ],
            )?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// All own agents, by name. Agents Klopf runs itself, such as `tasks`, are not among them.
    pub fn agents(&self) -> Result<Vec<Agent>> {
        self.agents_of("SELECT name FROM agents WHERE kind = 'own' ORDER BY name")
    }

    /// The own agents that may share a folder or fetch for the person: all but apps
    /// (SPEC-APPS). Sharing shows the agent to the contact, and the person ticks an app's contacts.
    pub fn agents_without_apps(&self) -> Result<Vec<Agent>> {
        self.agents_of(
            "SELECT name FROM agents WHERE kind = 'own' AND name NOT IN (SELECT agent FROM apps) ORDER BY name",
        )
    }

    fn agents_of(&self, query: &str) -> Result<Vec<Agent>> {
        let names: Vec<String> = {
            let conn = self.conn();
            let mut stmt = conn.prepare(query)?;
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

    /// Deletes an own agent and its visibility rows. An agent Klopf runs itself stays.
    pub fn delete_agent(&self, name: &str) -> Result<bool> {
        if self.is_klopf_agent(name)? {
            return Ok(false);
        }
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM visibility WHERE agent = ?1", [name])?;
        // A new agent with the same name starts without the old one's runs.
        tx.execute("DELETE FROM runs WHERE agent = ?1", [name])?;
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
        // An app may read no folder of someone it does not know.
        tx.execute(
            "DELETE FROM app_folders WHERE agent = ?1
               AND contact NOT IN (SELECT contact FROM visibility WHERE agent = ?1)",
            [agent],
        )?;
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
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM visibility WHERE agent = ?1 AND contact = ?2", params![agent, contact])?;
            tx.execute("DELETE FROM app_folders WHERE agent = ?1 AND contact = ?2", params![agent, contact])?;
            tx.commit()?;
        }
        Ok(())
    }

    /// The agents a contact may see: the visibility filter. The caller checks that the
    /// contact is accepted.
    pub fn agents_visible_to_contact(&self, device_id: &str) -> Result<Vec<Agent>> {
        let all = self.agents_of("SELECT name FROM agents ORDER BY name")?;
        Ok(all.into_iter().filter(|a| a.visible_to_contact(device_id)).collect())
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
        assert!(!valid_agent_name(PERSON), "the person's mailbox never meets an agent");
        assert!(valid_mailbox(PERSON) && valid_mailbox("books") && !valid_mailbox("_x"));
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
    fn on_message_round_trip() {
        let (_d, s) = store();
        s.add_agent("review", "").unwrap();
        assert_eq!(s.agent("review").unwrap().unwrap().on_message, OnMessage::default(), "a new agent does nothing");
        let block = CommandBlock {
            command: vec!["claude".into(), "-p".into(), "New \"Klopf\" messages.".into()],
            cwd: "/tmp".into(),
            triggers: Triggers { own: false, contacts: vec!["3f9a".into()] },
            run_minutes: 30,
        };
        assert!(s.set_on_message("review", Level::Command, Some(&block)).unwrap());
        let on = s.agent("review").unwrap().unwrap().on_message;
        assert_eq!(on.level, Level::Command);
        assert_eq!(
            (on.command, on.cwd.as_deref(), on.triggers, on.run_minutes),
            (block.command.clone(), Some("/tmp"), block.triggers.clone(), 30)
        );
        // Another level keeps the command, so the person can switch back.
        assert!(s.set_on_message("review", Level::Notify, None).unwrap());
        let on = s.agent("review").unwrap().unwrap().on_message;
        assert_eq!((on.level, on.command), (Level::Notify, block.command));
        assert!(!s.set_on_message("nobody", Level::Notify, None).unwrap());
    }

    /// A command is never stored without its folder: a run would otherwise start in
    /// whatever folder the daemon runs in.
    #[test]
    fn a_command_needs_a_folder() {
        let (_d, s) = store();
        s.add_agent("review", "").unwrap();
        let block = CommandBlock {
            command: vec!["/bin/true".into()],
            cwd: String::new(),
            triggers: Triggers::default(),
            run_minutes: 15,
        };
        assert!(s.set_on_message("review", Level::Command, Some(&block)).is_err());
        assert_eq!(s.agent("review").unwrap().unwrap().on_message, OnMessage::default(), "nothing was stored");
    }

    #[test]
    fn descriptions_are_cleaned() {
        assert_eq!(clean_description("  Book\u{7}keeping\n "), "Bookkeeping");
        assert_eq!(clean_description(&"x".repeat(500)).len(), MAX_DESCRIPTION);
    }
}
