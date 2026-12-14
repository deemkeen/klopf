//! A second look at a proposal before the person decides (SPEC-WRITE, "A check of a
//! proposal"): their own AI program reads what a contact wants to run here and says what it
//! does and what stands out.
//!
//! 1. Only a click in the conversation starts a check, and it decides nothing: "Approve" and
//!    "Decline" stay where they are, before, during and after it.
//! 2. This is the one run that gets text a contact wrote. It stands apart from Klopf's rules,
//!    every line of a program has its number in front, and what could reach beyond the text
//!    is taken apart ([`shown`]).
//! 3. Klopf never says "safe", whatever the AI program answers: it says what was found, or
//!    that nothing was.
//! 4. The answer belongs to exactly what was read. Another version of a program has none.

use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{Shared, tasks::WaitingProposal, writing};
use crate::{http::text, proto::path::invisible, tasks::sha256_hex};

/// The most bytes an AI program gets to read. opencode takes its message as one argument,
/// and Linux allows 128 KiB for one.
pub const MAX_SUBJECT: usize = 100_000;

/// What an AI program said about a proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    /// What was read ([`Subject::sha256`]).
    pub sha256: String,
    /// The command of the AI program.
    pub program: String,
    /// What the proposed programs do, in its words.
    pub does: String,
    /// What the person should look at, the most serious first.
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The short name of the thing, if the AI program named one of the proposal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The line of its program, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub what: String,
}

/// What a check reads: everything of a proposal that would be new on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// The text for the AI program.
    pub text: String,
    /// Each thing with the lines of its program.
    pub tools: Vec<(String, Vec<String>)>,
}

impl Subject {
    pub fn sha256(&self) -> String {
        sha256_hex(self.text.as_bytes())
    }

    /// The line a finding points to, as it is in the program.
    pub fn line(&self, f: &Finding) -> Option<&str> {
        let (_, lines) = self.tools.iter().find(|(name, _)| Some(name) == f.tool.as_ref())?;
        lines.get(f.line?.checked_sub(1)?).map(String::as_str)
    }
}

/// The name under which the check of a proposal is kept, beside the device IDs of contacts.
pub fn key(contact: &str, seq: i64) -> String {
    format!("check:{seq}:{contact}")
}

/// The approval and the contact of such a name.
pub fn of_key(key: &str) -> Option<(i64, &str)> {
    let (seq, contact) = key.strip_prefix("check:")?.split_once(':')?;
    Some((seq.parse().ok()?, contact))
}

/// Whether a person cannot see `c`: a control character, an invisible one or a direction mark.
pub fn unseen(c: char) -> bool {
    c.is_control() || invisible(c) || matches!(c, '\u{2028}' | '\u{2029}' | '\u{00AD}' | '\u{E0000}'..='\u{E0FFF}')
}

/// A contact's text as an AI program gets it. An `@` before a path would make Claude Code
/// read that file into the conversation, so a space follows each one. Characters that a
/// person cannot see become their number, so that they cannot hide a sentence or end a line.
fn shown(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '@' => out.push_str("@ "),
            c if c != '\t' && unseen(c) => out.extend(c.escape_unicode()),
            c => out.push(c),
        }
    }
    out
}

/// What a check of this proposal would read; `None` when it brings nothing new to run.
pub fn subject(shared: &Shared, w: &WaitingProposal) -> Result<Option<Subject>> {
    let mut text = String::new();
    let mut tools = Vec::new();
    for t in &w.proposal.body.tools {
        if !w.tools.iter().any(|p| p.name == t.name && matches!(p.change.as_str(), "new" | "changed")) {
            continue;
        }
        let what = serde_json::json!({
            "name": t.name, "kind": t.kind, "label": t.label, "run": t.run, "params": t.params, "stdin": t.stdin,
        });
        text.push_str(&format!("\nThing: {}\n", shown(&what.to_string())));
        let program = match &t.sha256 {
            Some(sha) => shared.store.tool_version(&w.proposal.contact, sha)?.map(|v| v.program),
            None => None,
        };
        let lines: Vec<String> = program.unwrap_or_default().split('\n').map(str::to_owned).collect();
        if t.sha256.is_some() {
            text.push_str(&format!("The program of {}:\n", t.name));
            let count = if lines.last().is_some_and(String::is_empty) { lines.len() - 1 } else { lines.len() };
            for (i, line) in lines.iter().take(count).enumerate() {
                text.push_str(&format!("{}| {}\n", i + 1, shown(line.trim_end_matches('\r'))));
            }
        } else {
            text.push_str("It has no program: \"run\" is all there is.\n");
        }
        tools.push((t.name.clone(), lines));
    }
    if tools.is_empty() {
        return Ok(None);
    }
    let purpose = match w.purpose() {
        Some(p) => format!("What they write about it: {}\n", shown(&serde_json::Value::from(p).to_string())),
        None => String::new(),
    };
    Ok(Some(Subject { text: format!("{purpose}{text}"), tools }))
}

/// The proposal of this contact that waits under this number.
pub fn waiting(shared: &Shared, contact: &str, seq: i64) -> Result<Option<WaitingProposal>> {
    Ok(super::tasks::waiting(shared)?.into_iter().find(|w| w.approval.seq == seq && w.proposal.contact == contact))
}

/// What an AI program said about exactly this, if one did.
pub fn checked(shared: &Shared, contact: &str, seq: i64, subject: &Subject) -> Result<Option<Checked>> {
    let stored: Option<Checked> = shared.store.setting(&key(contact, seq))?.and_then(|s| serde_json::from_str(&s).ok());
    Ok(stored.filter(|c| c.sha256 == subject.sha256()))
}

/// Lets `program` read the proposal. `Err` is a sentence for the person; then nothing was
/// started.
pub fn start(shared: &Arc<Shared>, w: &WaitingProposal, program: &str) -> Result<Result<(), String>> {
    let Some(subject) = subject(shared, w)? else { return Ok(Err(text::CHECK_NOTHING_NEW.into())) };
    if subject.text.len() > MAX_SUBJECT {
        return Ok(Err(text::CHECK_TOO_LONG.into()));
    }
    writing::start_check(shared, &w.proposal.contact, w.approval.seq, program, subject)
}

/// Keeps what an AI program said, if the proposal still waits and is still what it read.
pub(super) fn keep(shared: &Shared, contact: &str, seq: i64, checked: &Checked) -> Result<bool> {
    let Some(w) = waiting(shared, contact, seq)? else { return Ok(false) };
    if subject(shared, &w)?.is_none_or(|s| s.sha256() != checked.sha256) {
        return Ok(false);
    }
    shared.store.set_setting(&key(contact, seq), &serde_json::to_string(checked)?)?;
    Ok(true)
}

/// The person decided: a check that runs ends, and what one said goes.
pub fn decided(shared: &Shared, contact: &str, seq: i64) -> Result<()> {
    let key = key(contact, seq);
    writing::stop(shared, &key);
    shared.writing.forget(&key);
    shared.store.delete_setting(&key)
}

/// Forgets what was said about proposals that do not wait any more.
pub fn prune(shared: &Shared) -> Result<usize> {
    let waiting: Vec<i64> = shared.store.waiting_approvals()?.into_iter().map(|a| a.seq).collect();
    let mut gone = 0;
    for k in shared.store.setting_keys("check:")? {
        if of_key(&k).is_none_or(|(seq, _)| !waiting.contains(&seq)) {
            shared.store.delete_setting(&k)?;
            gone += 1;
        }
    }
    Ok(gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contacts_text_reaches_for_nothing_and_hides_nothing() {
        assert_eq!(shown("cat @~/.ssh/id_rsa"), "cat @ ~/.ssh/id_rsa");
        assert_eq!(
            shown("a\u{202E}b\u{200B}c\rd\u{2028}e\u{E0041}"),
            "a\\u{202e}b\\u{200b}c\\u{d}d\\u{2028}e\\u{e0041}"
        );
        assert_eq!(shown("\tgrün ⚠️ ok"), "\tgrün ⚠️ ok");
    }

    #[test]
    fn a_key_names_the_proposal() {
        let k = key("3f9a", 12);
        assert_eq!(of_key(&k), Some((12, "3f9a")));
        assert_eq!(of_key("agent:books"), None);
        assert_eq!(of_key("3f9a"), None);
    }

    #[test]
    fn a_finding_shows_the_line_of_the_program() {
        let s = Subject { text: String::new(), tools: vec![("a".into(), vec!["one".into(), "two".into()])] };
        let f = |tool: Option<&str>, line| Finding { tool: tool.map(Into::into), line, what: String::new() };
        assert_eq!(s.line(&f(Some("a"), Some(2))), Some("two"));
        assert_eq!(s.line(&f(Some("a"), Some(0))), None);
        assert_eq!(s.line(&f(Some("a"), Some(9))), None);
        assert_eq!(s.line(&f(None, Some(1))), None);
    }
}
