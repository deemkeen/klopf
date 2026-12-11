//! Notices (SPEC-STAGE3): a system notification with the title "Klopf" and one fixed
//! sentence. No text from a message, ever. The sentence is the last argument of a program
//! started without a shell, so no name in it can become part of a script.
//!
//! At most one notice per agent in a minute and one in 5 seconds overall. What comes in
//! between waits and is merged: messages for one agent into a count, the same sentence into
//! one notice.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use super::Shared;
use crate::{http::text, store::keys};

/// Time between two notices for one agent.
pub const PER_AGENT: Duration = Duration::from_secs(60);
/// Time between any two notices.
pub const OVERALL: Duration = Duration::from_secs(5);
/// How long a notice program may run before it is ended.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest contact name in a notice, in characters.
pub const MAX_NAME: usize = 32;

/// What a notice is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// A message for an agent. `from` is the contact's name as the person sees it.
    /// `why` is set when the agent has a command that this message did not start.
    Message { agent: String, from: String, why: Option<super::on_message::Why> },
    /// Someone knocks.
    Knock,
    /// A read waits for an OK.
    ReadWaits,
    /// A held message or ask, outgoing or incoming.
    HeldWaits,
    /// An ask for a folder arrived. `from` is the contact's name.
    AskForFolder { from: String },
    /// The brake paused an agent's command. Always sent.
    CommandPaused { agent: String, limit: u32 },
    /// An agent's command was changed. Always sent.
    CommandChanged { agent: String },
    /// The limit was changed. Always sent.
    LimitChanged { from: u32, to: u32 },
    /// The answer to what the person asked to do on a contact's computer (SPEC-UI, U7).
    /// `from` is the contact's name.
    WorkAnswer { from: String },
    /// A proposal of tools or a task waits. `from` is the contact's name.
    /// `task`: the task a proposal starts; `amends`: the task an amendment changes.
    ProposalWaits { from: String, task: Option<String>, amends: bool },
    /// A call under "ask me each time" waits. `from` is the contact's name.
    CallWaits { from: String },
    /// A note to the person arrived (SPEC-UI, U6), with a file or without. `from` is the
    /// contact's name. Never the note's words.
    Note { from: String, file: bool },
}

impl Cause {
    /// Whether the switch "Tell me when something waits for me" controls it.
    fn waits_for_person(&self) -> bool {
        !matches!(
            self,
            Cause::Message { .. }
                | Cause::CommandPaused { .. }
                | Cause::CommandChanged { .. }
                | Cause::LimitChanged { .. }
        )
    }

    fn sentence(&self) -> String {
        match self {
            Cause::Message { agent, from, why: None } => text::notice_message(agent, &contact_name(from)),
            Cause::Message { agent, from, why: Some(why) } => {
                let from = contact_name(from);
                format!("{} {}", text::notice_message(agent, &from), text::command_not_started(*why, &from))
            }
            Cause::Knock => text::NOTICE_KNOCK.into(),
            Cause::ReadWaits => text::NOTICE_READ_WAITS.into(),
            Cause::HeldWaits => text::NOTICE_HELD_WAITS.into(),
            Cause::AskForFolder { from } => text::notice_ask(&contact_name(from)),
            Cause::ProposalWaits { from, task, amends } => {
                text::notice_proposal(&contact_name(from), task.as_deref(), *amends)
            }
            Cause::CallWaits { from } => text::notice_call(&contact_name(from)),
            Cause::Note { from, file } => text::notice_note(&contact_name(from), *file),
            Cause::WorkAnswer { from } => text::notice_work_answer(&contact_name(from)),
            Cause::CommandPaused { agent, limit } => text::command_paused(agent, *limit),
            Cause::LimitChanged { from, to } => text::limit_changed(*from, *to),
            Cause::CommandChanged { agent } => text::command_changed(agent),
        }
    }
}

/// A contact's name for a notice: letters, digits, spaces, `-` and `_`, at most 32
/// characters. If nothing is left, "a contact".
pub fn contact_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect();
    let cut: String = kept.trim().chars().take(MAX_NAME).collect();
    let cut = cut.trim();
    if cut.is_empty() { text::NOTICE_A_CONTACT.to_owned() } else { cut.to_owned() }
}

// ---------- the call ----------

/// The systems with notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Linux,
}

impl Os {
    /// The system this daemon runs on, if it has notices. On Linux only with `notify-send`.
    pub fn current() -> Option<Os> {
        if cfg!(target_os = "macos") {
            Some(Os::MacOs)
        } else if cfg!(target_os = "linux") && on_path("notify-send") {
            Some(Os::Linux)
        } else {
            None
        }
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// The program and its arguments for one notice. The sentence is always the last argument,
/// after `--`; everything before it is the same for every sentence.
pub fn call(os: Os, sentence: &str) -> Vec<String> {
    let fixed: &[&str] = match os {
        Os::MacOs => &[
            "osascript",
            "-e",
            "on run argv",
            "-e",
            "display notification (item 1 of argv) with title \"Klopf\"",
            "-e",
            "end run",
            "--",
        ],
        // `--` before the title, so that a sentence starting with `-` is no option.
        Os::Linux => &["notify-send", "--", "Klopf"],
    };
    fixed.iter().map(|s| (*s).to_owned()).chain([sentence.to_owned()]).collect()
}

/// Where notices go.
#[derive(Debug, Clone, Default)]
pub enum Notifier {
    /// The system's notifications. The normal case.
    System,
    /// None.
    #[default]
    Off,
    /// For tests: the calls are recorded, not made. Each is the program and its arguments.
    Record(Arc<Mutex<Vec<Vec<String>>>>),
}

impl Notifier {
    pub fn record() -> Notifier {
        Notifier::Record(Default::default())
    }

    /// Whether this daemon can show notices.
    pub fn available(&self) -> bool {
        match self {
            Notifier::System => Os::current().is_some(),
            Notifier::Off => false,
            Notifier::Record(_) => true,
        }
    }

    async fn show(&self, sentence: &str) {
        match self {
            Notifier::Off => {}
            Notifier::Record(calls) => {
                let os = Os::current().unwrap_or(Os::MacOs);
                calls.lock().unwrap_or_else(|e| e.into_inner()).push(call(os, sentence));
            }
            Notifier::System => {
                let Some(os) = Os::current() else { return };
                let argv = call(os, sentence);
                let child = tokio::process::Command::new(&argv[0])
                    .args(&argv[1..])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .spawn();
                // The sentence holds a contact's name: it is not logged.
                match child {
                    Ok(mut child) => match tokio::time::timeout(CALL_TIMEOUT, child.wait()).await {
                        Ok(Ok(status)) if status.success() => {}
                        Ok(Ok(status)) => tracing::warn!(%status, "a notice could not be shown"),
                        Ok(Err(e)) => tracing::warn!("a notice could not be shown: {e}"),
                        Err(_) => tracing::warn!("a notice took too long and was ended"),
                    },
                    Err(e) => tracing::warn!("a notice could not be shown: {e}"),
                }
            }
        }
    }
}

// ---------- the queue ----------

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Agent(String),
    Sentence(String),
}

#[derive(Debug)]
struct Pending {
    key: Key,
    /// The sentence for a single one.
    first: String,
    count: u32,
}

/// What the queue wants next.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Show(String),
    WaitUntil(Instant),
    Idle,
}

/// The notices that wait, in their order, and when the last ones were shown.
#[derive(Debug, Default)]
pub struct Queue {
    pending: Vec<Pending>,
    last: Option<Instant>,
    last_per_agent: HashMap<String, Instant>,
}

impl Queue {
    pub fn push(&mut self, cause: &Cause) {
        let sentence = cause.sentence();
        let key = match cause {
            Cause::Message { agent, .. } => Key::Agent(agent.clone()),
            _ => Key::Sentence(sentence.clone()),
        };
        match self.pending.iter_mut().find(|p| p.key == key) {
            Some(p) => p.count += 1,
            None => self.pending.push(Pending { key, first: sentence, count: 1 }),
        }
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// When the notice for `key` may be shown, leaving out the overall limit.
    fn ready_at(&self, key: &Key) -> Option<Instant> {
        match key {
            Key::Agent(agent) => self.last_per_agent.get(agent).map(|t| *t + PER_AGENT),
            Key::Sentence(_) => None,
        }
    }

    /// The next notice to show at `now`, or when to look again.
    pub fn next(&mut self, now: Instant) -> Next {
        if self.pending.is_empty() {
            return Next::Idle;
        }
        if let Some(gate) = self.last.map(|t| t + OVERALL)
            && gate > now
        {
            return Next::WaitUntil(gate);
        }
        let ready = self.pending.iter().position(|p| self.ready_at(&p.key).is_none_or(|t| t <= now));
        let Some(i) = ready else {
            let soonest = self.pending.iter().filter_map(|p| self.ready_at(&p.key)).min();
            return soonest.map(Next::WaitUntil).unwrap_or(Next::Idle);
        };
        let p = self.pending.remove(i);
        self.last = Some(now);
        let sentence = match &p.key {
            Key::Agent(agent) => {
                self.last_per_agent.insert(agent.clone(), now);
                if p.count == 1 { p.first } else { text::notice_messages(agent, p.count) }
            }
            Key::Sentence(_) => p.first,
        };
        Next::Show(sentence)
    }
}

// ---------- in the daemon ----------

/// The notices of one daemon: the queue and where they go.
#[derive(Debug, Default)]
pub struct Notices {
    queue: Mutex<Queue>,
    wakeup: tokio::sync::Notify,
    notifier: Notifier,
}

impl Notices {
    pub fn new(notifier: Notifier) -> Notices {
        Notices { notifier, ..Default::default() }
    }

    pub fn available(&self) -> bool {
        self.notifier.available()
    }

    /// For tests: the recorded calls, oldest first. Empty unless the notifier records.
    pub fn recorded(&self) -> Vec<Vec<String>> {
        match &self.notifier {
            Notifier::Record(calls) => calls.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            _ => Vec::new(),
        }
    }

    /// The notices that wait, merged ones counted once.
    pub fn pending(&self) -> usize {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    fn push(&self, cause: &Cause) {
        if !self.available() {
            return;
        }
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).push(cause);
        self.wakeup.notify_one();
    }
}

/// A notice. One about something that waits for the person only with the switch
/// "Tell me when something waits for me" on. The caller decides by the agent's level for a
/// message.
pub fn notify(shared: &Shared, cause: Cause) {
    if cause.waits_for_person() {
        match shared.store.flag(keys::NOTIFY_WAITING) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                tracing::error!("notices: {e:#}");
                return;
            }
        }
    }
    shared.notices.push(&cause);
}

/// Shows the notices of the queue as their time comes, until the endpoint closes.
pub fn spawn_notifier(shared: Arc<Shared>) {
    let endpoint = shared.endpoint.clone();
    tokio::spawn(async move {
        loop {
            let next = shared.notices.queue.lock().unwrap_or_else(|e| e.into_inner()).next(Instant::now());
            let notified = shared.notices.wakeup.notified();
            match next {
                Next::Show(sentence) => {
                    shared.notices.notifier.show(&sentence).await;
                    continue;
                }
                Next::WaitUntil(t) => tokio::select! {
                    _ = tokio::time::sleep_until(t.into()) => {}
                    _ = notified => {}
                    _ = endpoint.closed() => break,
                },
                Next::Idle => tokio::select! {
                    _ = notified => {}
                    _ = endpoint.closed() => break,
                },
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(agent: &str, from: &str) -> Cause {
        Cause::Message { agent: agent.into(), from: from.into(), why: None }
    }

    #[test]
    fn names_are_reduced() {
        assert_eq!(contact_name("Ben"), "Ben");
        assert_eq!(contact_name("Be\"n\\\n"), "Ben");
        assert_eq!(contact_name("\"; do shell script \"rm\""), "do shell script rm");
        assert_eq!(contact_name("Jürgen Groß-Weber_2"), "Jürgen Groß-Weber_2");
        assert_eq!(contact_name("\"\\\n!?"), "a contact");
        assert_eq!(contact_name("   "), "a contact");
        assert_eq!(contact_name(&"x".repeat(40)).chars().count(), 32);
        // Invisible direction marks are no letters.
        assert_eq!(contact_name("Ben\u{202e}moc.evil"), "Benmocevil");
    }

    #[test]
    fn the_sentence_is_one_argument_after_the_fixed_script() {
        let hostile = "x\" & do shell script \"touch /tmp/p\" & \"";
        for os in [Os::MacOs, Os::Linux] {
            let a = call(os, "review has a new message from Ben.");
            let b = call(os, hostile);
            assert_eq!(a[..a.len() - 1], b[..b.len() - 1], "the same script for every sentence");
            assert_eq!(b.last().unwrap(), hostile);
            assert_eq!(b[b.len() - 2], if os == Os::MacOs { "--" } else { "Klopf" });
            assert!(b.contains(&"--".to_owned()));
        }
        let mac = call(Os::MacOs, "s");
        assert_eq!(mac[0], "osascript");
        assert_eq!(mac[4], "display notification (item 1 of argv) with title \"Klopf\"");
    }

    #[test]
    fn one_per_agent_in_a_minute_merged_into_a_count() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        q.push(&message("review", "Ben"));
        assert_eq!(q.next(t0), Next::Show("review has a new message from Ben.".into()));
        q.push(&message("review", "Ben"));
        q.push(&message("review", "Carl"));
        q.push(&message("review", "Ben"));
        assert_eq!(q.len(), 1, "merged");
        assert_eq!(q.next(t0 + Duration::from_secs(6)), Next::WaitUntil(t0 + PER_AGENT));
        assert_eq!(q.next(t0 + PER_AGENT), Next::Show("review has 3 new messages.".into()));
        assert_eq!(q.next(t0 + PER_AGENT), Next::Idle);
        // A single one after the minute names its sender again.
        q.push(&message("review", "Ben"));
        assert_eq!(q.next(t0 + 2 * PER_AGENT), Next::Show("review has a new message from Ben.".into()));
    }

    #[test]
    fn one_in_five_seconds_overall() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        q.push(&message("review", "Ben"));
        q.push(&message("dev", "Ben"));
        q.push(&Cause::Knock);
        q.push(&Cause::Knock);
        assert_eq!(q.len(), 3, "the same sentence once");
        assert_eq!(q.next(t0), Next::Show("review has a new message from Ben.".into()));
        assert_eq!(q.next(t0 + Duration::from_secs(1)), Next::WaitUntil(t0 + OVERALL));
        assert_eq!(q.next(t0 + OVERALL), Next::Show("dev has a new message from Ben.".into()));
        assert_eq!(q.next(t0 + 2 * OVERALL), Next::Show("Someone is knocking.".into()));
        assert_eq!(q.next(t0 + 3 * OVERALL), Next::Idle);
    }

    #[test]
    fn an_agent_in_its_minute_does_not_hold_up_the_others() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        q.push(&message("review", "Ben"));
        assert!(matches!(q.next(t0), Next::Show(_)));
        q.push(&message("review", "Ben"));
        q.push(&Cause::AskForFolder { from: "Ben".into() });
        assert_eq!(q.next(t0 + OVERALL), Next::Show("Ben asks for a folder.".into()));
        assert_eq!(q.next(t0 + 2 * OVERALL), Next::WaitUntil(t0 + PER_AGENT));
    }
}
