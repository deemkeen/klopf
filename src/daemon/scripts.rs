//! The script of an agent (SPEC-WRITE, "An agent's script"): what answers the messages for
//! one of the person's own agents, written by their AI program or by hand.
//!
//! 1. A script answers one message: the text comes on standard input, what it prints is the
//!    answer. Klopf reads the inbox and sends ([`super::runner`]), so a script knows neither.
//! 2. What an AI program wrote is a draft. It runs only after the person read it and chose
//!    "Use this script" in the portal. No CLI command, MCP tool or API call does that.
//! 3. The script in use is the file `scripts/<agent>` in the data directory, and the agent's
//!    command is that file alone. Who may start it stays the person's choice, as for every
//!    command.
//! 4. A message is read before the script starts, so no message runs it twice.

use std::{path::PathBuf, sync::Arc};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{
    Shared,
    agents::{self, OnMessageUpdate, TriggersUpdate},
    files,
    messages::MAX_TEXT,
    work::WrittenBy,
    writing, written,
};
use crate::{
    http::text,
    proto::msg::new_id,
    store::{Agent, ChangedBy, Level, Message, PERSON},
    tasks::{sha256_hex, toolbox::Kind},
};

/// The folder in the data directory that holds the scripts in use.
pub const DIR: &str = "scripts";
/// The most characters of the sentence that says what a script does.
pub const MAX_LABEL: usize = 120;

/// A script with what the person reads about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    /// What it does on this computer, as its writer says.
    pub kind: Kind,
    /// What it does, in one sentence.
    pub label: String,
    /// The text of the program.
    pub program: String,
    /// The AI program that wrote it; `None` for one the person wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<WrittenBy>,
}

impl Script {
    /// The fingerprint a page carries, so that the person uses what they read.
    pub fn sha256(&self) -> String {
        sha256_hex(self.program.as_bytes())
    }
}

/// Whether the text can be a script: text a person can read that names its interpreter by a
/// full path in the first line, because it is started directly.
pub fn check(program: &str) -> Result<(), String> {
    written::check(program)?;
    let first = program.lines().next().unwrap_or_default();
    if !first.strip_prefix("#!").is_some_and(|rest| rest.trim_start().starts_with('/')) {
        return Err(text::SCRIPT_NEEDS_INTERPRETER.into());
    }
    Ok(())
}

/// The name under which the runs of an AI program for this agent are kept, beside the
/// device IDs of contacts. A device ID has no colon.
pub fn key(agent: &str) -> String {
    format!("agent:{agent}")
}

/// The agent of such a name.
pub fn agent_of(key: &str) -> Option<&str> {
    key.strip_prefix("agent:")
}

fn draft_key(agent: &str) -> String {
    format!("script_draft:{agent}")
}

fn stored_key(agent: &str) -> String {
    format!("script:{agent}")
}

/// The file of the script in use.
pub fn path(shared: &Shared, agent: &str) -> PathBuf {
    shared.data_dir.join(DIR).join(agent)
}

/// Whether `command` is the script of `agent`.
pub fn is_script(shared: &Shared, agent: &str, command: &[String]) -> bool {
    matches!(command, [one] if std::path::Path::new(one) == path(shared, agent))
}

/// Whether the agent's script answers its messages now.
pub fn in_use(shared: &Shared, a: &Agent) -> bool {
    a.on_message.level == Level::Command && is_script(shared, &a.name, &a.on_message.command)
}

fn load(shared: &Shared, key: &str) -> Result<Option<Script>> {
    Ok(shared.store.setting(key)?.and_then(|s| serde_json::from_str(&s).ok()))
}

/// The script placed last, with the text of its file: that is what runs, also when someone
/// changed the file.
fn stored(shared: &Shared, agent: &str) -> Result<Option<Script>> {
    let Some(mut script) = load(shared, &stored_key(agent))? else { return Ok(None) };
    let Ok(bytes) = std::fs::read(path(shared, agent)) else { return Ok(None) };
    let now = String::from_utf8_lossy(&bytes).into_owned();
    if now != script.program {
        script.program = now;
        if let Some(by) = &mut script.by {
            by.changed = true;
        }
    }
    Ok(Some(script))
}

/// The script that answers the agent's messages now.
pub fn used(shared: &Shared, a: &Agent) -> Result<Option<Script>> {
    if in_use(shared, a) { stored(shared, &a.name) } else { Ok(None) }
}

/// The script that waits for the person. One that was in use and is not any more waits too.
pub fn draft(shared: &Shared, a: &Agent) -> Result<Option<Script>> {
    match load(shared, &draft_key(&a.name))? {
        Some(d) => Ok(Some(d)),
        None if in_use(shared, a) => Ok(None),
        None => stored(shared, &a.name),
    }
}

pub fn save_draft(shared: &Shared, agent: &str, script: &Script) -> Result<()> {
    shared.store.set_setting(&draft_key(agent), &serde_json::to_string(script)?)
}

/// "Throw it away": the draft goes, and with it a script that is not in use any more.
pub fn discard(shared: &Shared, a: &Agent) -> Result<()> {
    shared.store.delete_setting(&draft_key(&a.name))?;
    if !in_use(shared, a) {
        remove_stored(shared, &a.name)?;
    }
    shared.writing.forget(&key(&a.name));
    shared.bump();
    Ok(())
}

fn remove_stored(shared: &Shared, agent: &str) -> Result<()> {
    shared.store.delete_setting(&stored_key(agent))?;
    match std::fs::remove_file(path(shared, agent)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(agent, "removing a script: {e}"),
    }
    Ok(())
}

/// The agent is deleted: its scripts go, and a program that writes for it stops.
pub fn forget(shared: &Shared, agent: &str) -> Result<()> {
    writing::stop(shared, &key(agent));
    shared.store.delete_setting(&draft_key(agent))?;
    remove_stored(shared, agent)?;
    shared.writing.forget(&key(agent));
    Ok(())
}

/// "Use this script": places the draft and makes it what the agent runs when a message
/// arrives, started by `contacts`. `sha256` is the fingerprint of the text the person read.
/// The folder and the minutes of the agent stay. `Err` is a sentence for the person.
pub fn put_in_use(
    shared: &Shared,
    a: &Agent,
    sha256: &str,
    contacts: Vec<String>,
) -> Result<std::result::Result<(), String>> {
    let Some(script) = draft(shared, a)? else { return Ok(Err(text::SCRIPT_GONE.into())) };
    if script.sha256() != sha256 || shared.writing.now(&key(&a.name)).is_some() {
        return Ok(Err(text::SCRIPT_NOT_WHAT_YOU_READ.into()));
    }
    if let Err(why) = check(&script.program) {
        return Ok(Err(why));
    }
    let file = path(shared, &a.name);
    let Some(command) = file.to_str().map(str::to_owned) else {
        return Ok(Err(text::SCRIPT_BAD_FOLDER.into()));
    };
    // Who may start it is checked before anything is placed.
    let triggers = TriggersUpdate { own: a.on_message.triggers.own, contacts };
    if let Err(e) = agents::check_triggers(shared, &triggers)? {
        return Ok(Err(e.to_string()));
    }
    let was_in_use = in_use(shared, a);
    let before = used(shared, a)?;
    place(shared, &a.name, &script)?;
    let update = OnMessageUpdate {
        level: Level::Command,
        command: Some(vec![command]),
        cwd: None,
        triggers: Some(triggers.clone()),
        run_minutes: None,
        tell_progress: None,
    };
    if let Err(e) = agents::set_on_message(shared, &a.name, &update, ChangedBy::Page)? {
        return Ok(Err(e.to_string()));
    }
    // The command is the same file: a new text in it is a change of the command too.
    let same_setting = shared.store.agent(&a.name)?.is_some_and(|now| now.on_message.triggers == a.on_message.triggers);
    if was_in_use && same_setting && before.is_none_or(|b| b.program != script.program) {
        agents::script_changed(shared, &a.name)?;
    }
    shared.store.delete_setting(&draft_key(&a.name))?;
    shared.writing.forget(&key(&a.name));
    tracing::info!(agent = %a.name, "script in use");
    shared.bump();
    Ok(Ok(()))
}

/// Writes the script beside its place and moves it there: a run that has started keeps the
/// text it started with, and none reads half a script.
fn place(shared: &Shared, agent: &str, script: &Script) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = shared.data_dir.join(DIR);
    written::private_dir(&dir)?;
    let tmp = dir.join(format!(".{agent}.{}", new_id()));
    files::create_private(&tmp, script.program.as_bytes())?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o700))?;
    std::fs::rename(&tmp, path(shared, agent)).with_context(|| format!("placing the script of {agent}"))?;
    shared.store.set_setting(&stored_key(agent), &serde_json::to_string(script)?)
}

/// "Stop using it": messages wait in the inbox again, and the script waits as the draft.
pub fn stop_using(shared: &Shared, a: &Agent) -> Result<()> {
    if in_use(shared, a) {
        let update = OnMessageUpdate::level(Level::Nothing);
        if let Err(e) = agents::set_on_message(shared, &a.name, &update, ChangedBy::Page)? {
            tracing::warn!(agent = %a.name, "stopping a script: {e}");
        }
    }
    Ok(())
}

// ---------- answering ----------

/// Why a message of the inbox is left without an answer, for the log, or `None`.
pub(super) fn left_alone(shared: &Shared, agent: &Agent, m: &Message) -> Result<Option<&'static str>> {
    Ok(if m.from_agent != PERSON && m.reply_to.is_some() {
        // Two programs would write to each other without end.
        Some("an agent's answer, left alone")
    } else if !super::on_message::may_start(shared, agent, &m.contact)? {
        Some("from someone who may not start the script, left alone")
    } else if super::on_message::conversation_braked(shared, m.seq)? {
        Some("its conversation reached the limit, left alone")
    } else {
        None
    })
}

/// What goes back: what the script printed, cut to what a message holds, or `None` when it
/// failed or printed nothing.
pub(super) fn answer(ok: bool, printed: &[u8]) -> Option<String> {
    if !ok {
        return None;
    }
    let text = String::from_utf8_lossy(printed);
    // A message holds no zero byte, and a character cut in half is none.
    let text = text.replace('\0', "");
    let mut end = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let text = text[..end].trim_end_matches(['\n', '\r', '\u{fffd}']);
    (!text.trim().is_empty()).then(|| text.to_owned())
}

/// Sends the answer to `m`, or the sentence that there is none.
pub(super) fn reply(shared: &Shared, agent: &str, m: &Message, text: Option<&str>) -> Result<(), String> {
    let to = super::messages::address(&m.contact, &m.from_agent);
    let failed = text.is_none();
    let text = text.unwrap_or(text::SCRIPT_SORRY);
    match super::messages::send_with_ref(shared, agent, &to, text, Some(&m.id), failed, None, None) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(e) => Err(format!("{e:#}")),
    }
}

/// Starts a run of an AI program that writes the agent's script from the person's words.
/// `of`: "draft" or "used", the script it shall change. `Err` is a sentence for the person.
pub fn write(
    shared: &Arc<Shared>,
    a: &Agent,
    program: &str,
    words: &str,
    of: Option<&str>,
) -> Result<std::result::Result<(), String>> {
    let from = match of {
        None => None,
        Some("used") => used(shared, a)?,
        Some(_) => draft(shared, a)?,
    };
    if of.is_some() && from.is_none() {
        return Ok(Err(text::SCRIPT_GONE.into()));
    }
    writing::start_script(shared, &a.name, program, words, of, from.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_names_its_interpreter() {
        assert_eq!(check("#!/bin/sh\necho hi\n"), Ok(()));
        assert_eq!(check("#! /usr/bin/env python3\nprint('hi')\n"), Ok(()));
        for bad in ["", "echo hi\n", "#!sh\necho hi\n", "\n#!/bin/sh\n", "# a comment\n#!/bin/sh\n"] {
            assert_eq!(check(bad), Err(text::SCRIPT_NEEDS_INTERPRETER.to_owned()), "{bad:?}");
        }
        assert!(check("#!/bin/sh\n\0").is_err(), "a person can read it");
    }

    #[test]
    fn an_answer_fits_a_message() {
        assert_eq!(answer(true, b"42% full\n").as_deref(), Some("42% full"));
        assert_eq!(answer(false, b"42% full\n"), None, "a script that failed has no answer");
        assert_eq!(answer(true, b" \n\n"), None);
        let long = "ä".repeat(MAX_TEXT);
        let cut = answer(true, &long.as_bytes()[..MAX_TEXT + 1]).unwrap();
        assert!(cut.len() <= MAX_TEXT && cut.chars().all(|c| c == 'ä'), "{}", cut.len());
        assert_eq!(answer(true, b"a\0b").as_deref(), Some("ab"));
    }

    #[test]
    fn a_key_is_no_device_id() {
        assert_eq!(agent_of(&key("books")), Some("books"));
        assert_eq!(agent_of("3f9a"), None);
    }
}
