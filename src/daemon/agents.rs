//! `agents.list`: both sides.
//!
//! The responder answers only an accepted contact, and only with the agents visible to it.
//! A hidden agent never leaves this device.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use iroh::EndpointId;

use super::{Shared, peer::PeerError};
use crate::{
    http::text,
    proto::{
        frame::MAX_FRAME,
        msg::{AgentInfo, Agents, AgentsList, ErrorCode, ErrorMsg, Msg, encode},
    },
    store::{
        ALL, Agent, ChangedBy, CommandBlock, ContactState, Level, Lookup, OnMessage, Triggers, clean_description,
        valid_agent_name,
    },
};

/// How long fetching a contact's list may take, connection included.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a contact's list of agents counts as current. An older one is still shown, and
/// asked for again in the background.
pub const AGENTS_FRESH: Duration = Duration::from_secs(60);
/// How long a list is kept at all. Without one, a page waits for the answer.
pub const AGENTS_KEEP: Duration = Duration::from_secs(60 * 60);

/// The agents each contact showed us lately, so that a page does not wait for the network.
/// Only in memory: it fills a list to choose from and decides nothing.
#[derive(Default)]
pub struct KnownAgents {
    lists: Mutex<HashMap<EndpointId, (Instant, Vec<AgentInfo>)>>,
    asking: Mutex<HashSet<EndpointId>>,
    /// Wakes those who wait for an answer: a list arrived, or a question ended.
    changed: tokio::sync::Notify,
}

impl KnownAgents {
    fn remember(&self, device: EndpointId, list: &[AgentInfo]) {
        self.lists.lock().unwrap_or_else(|e| e.into_inner()).insert(device, (Instant::now(), list.to_vec()));
        self.changed.notify_waiters();
    }

    fn is_asking(&self, device: EndpointId) -> bool {
        self.asking.lock().unwrap_or_else(|e| e.into_inner()).contains(&device)
    }

    fn age(&self, device: EndpointId) -> Option<Duration> {
        self.lists.lock().unwrap_or_else(|e| e.into_inner()).get(&device).map(|(at, _)| at.elapsed())
    }
}

/// The agents `device` showed us within [`AGENTS_KEEP`], from the last answer.
pub fn known_agents(shared: &Shared, device: EndpointId) -> Option<Vec<AgentInfo>> {
    let lists = shared.known_agents.lists.lock().unwrap_or_else(|e| e.into_inner());
    lists.get(&device).filter(|(at, _)| at.elapsed() < AGENTS_KEEP).map(|(_, list)| list.clone())
}

/// Asks `device` for its agents in the background, unless the last answer is current or a
/// question to it runs. A page that may need the list calls this, so that the next page has it.
pub fn ask_soon(shared: &Shared, device: EndpointId) {
    let known = &shared.known_agents;
    if known.age(device).is_some_and(|age| age < AGENTS_FRESH) {
        return;
    }
    if !known.asking.lock().unwrap_or_else(|e| e.into_inner()).insert(device) {
        return;
    }
    let Some(shared) = shared.me.upgrade() else {
        known.asking.lock().unwrap_or_else(|e| e.into_inner()).remove(&device);
        return;
    };
    tokio::spawn(async move {
        if let Err(e) = fetch(&shared, device).await {
            tracing::debug!(peer = %device.fmt_short(), "agents.list in the background: {e:?}");
        }
        shared.known_agents.asking.lock().unwrap_or_else(|e| e.into_inner()).remove(&device);
        shared.known_agents.changed.notify_waiters();
    });
}

/// As [`ask_soon`], however new the known list is: the contact just decided something that can
/// change what it shows.
pub fn ask_again(shared: &Shared, device: EndpointId) {
    if let Some((at, _)) = shared.known_agents.lists.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&device)
        && let Some(old) = at.checked_sub(AGENTS_FRESH)
    {
        *at = old;
    }
    ask_soon(shared, device);
}

/// The agents of `device` for a page: a known list at once, asked for again in the background
/// when it is older than a minute; without one, the answer to a question started now, if it
/// comes within `wait`. `None` means not known yet: the page must not wait for the network.
pub async fn agents_within(shared: &Shared, device: EndpointId, wait: Duration) -> Option<Vec<AgentInfo>> {
    ask_soon(shared, device);
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let notified = shared.known_agents.changed.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if let Some(list) = known_agents(shared, device) {
            return Some(list);
        }
        if !shared.known_agents.is_asking(device) {
            return None;
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return None;
        }
    }
}

/// Answers `agents.list` from `remote`.
pub fn handle_agents_list(shared: &Shared, remote: EndpointId) -> Msg {
    let device = remote.to_string();
    match shared.store.contact(&device) {
        Ok(Some(c)) if c.state == ContactState::Accepted => {}
        Ok(_) => return Msg::Error(ErrorMsg::new(ErrorCode::UnknownContact, None)),
        Err(e) => {
            tracing::warn!("reading a contact: {e:#}");
            return Msg::Error(ErrorMsg::new(ErrorCode::Internal, None));
        }
    }
    let agents = match shared.store.agents_visible_to_contact(&device) {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!("reading agents: {e:#}");
            return Msg::Error(ErrorMsg::new(ErrorCode::Internal, None));
        }
    };
    let mut agents: Vec<AgentInfo> =
        agents.into_iter().map(|a| AgentInfo { name: a.name, description: a.description }).collect();
    // A list too long for one frame is cut, never split.
    loop {
        let msg = Msg::Agents(Agents::new(agents.clone()));
        if encode(&msg).len() <= MAX_FRAME || agents.is_empty() {
            tracing::info!(peer = %remote.fmt_short(), shown = agents.len(), "agents.list");
            return msg;
        }
        agents.pop();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("not an accepted contact")]
    NotAContact,
    #[error("the contact could not be reached")]
    Unreachable,
    #[error("the contact answered {}", .0.as_str())]
    Rejected(ErrorCode),
    #[error("{0}")]
    Internal(String),
}

/// Asks an accepted contact which of its agents we may see.
pub async fn fetch(shared: &Arc<Shared>, device: EndpointId) -> Result<Vec<AgentInfo>, FetchError> {
    match shared.store.contact(&device.to_string()) {
        Ok(Some(c)) if c.state == ContactState::Accepted => {}
        Ok(_) => return Err(FetchError::NotAContact),
        Err(e) => return Err(FetchError::Internal(format!("{e:#}"))),
    }
    let answer = tokio::time::timeout(FETCH_TIMEOUT, async {
        let peer = shared.connect(device).await?;
        let answer = peer.exchange(&Msg::AgentsList(AgentsList {})).await;
        peer.close();
        answer
    })
    .await;
    match answer {
        Err(_elapsed) => Err(FetchError::Unreachable),
        Ok(Ok(Msg::Agents(a))) => {
            let list = a.sanitized();
            let names = |l: &[AgentInfo]| l.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
            let changed = known_agents(shared, device).is_none_or(|old| names(&old) != names(&list));
            shared.known_agents.remember(device, &list);
            // An open page that offers what the contact shows draws itself again (SPEC-UI, U7).
            if changed {
                shared.bump();
            }
            Ok(list)
        }
        Ok(Ok(other)) => {
            tracing::debug!(peer = %device.fmt_short(), "agents.list answered with {}", other.type_name());
            Err(FetchError::Rejected(ErrorCode::BadRequest))
        }
        Ok(Err(PeerError::Unreachable(e))) => {
            tracing::debug!(peer = %device.fmt_short(), "agents.list: {e}");
            Err(FetchError::Unreachable)
        }
        Ok(Err(PeerError::Rejected(e))) => Err(FetchError::Rejected(e.code)),
        Ok(Err(PeerError::Protocol(e))) => {
            tracing::debug!(peer = %device.fmt_short(), "agents.list: {e}");
            Err(FetchError::Rejected(ErrorCode::BadRequest))
        }
    }
}

// ---------- own agents, shared by the API, the web UI and the MCP server ----------

/// Why an agent could not be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    #[error("Use 1 to 32 characters: lowercase letters, digits and dashes, starting with a letter or digit.")]
    BadName,
    #[error("You already have an agent with that name.")]
    Taken,
    #[error("Klopf uses this name itself (tasks, diagnose or a task's agent). Choose another name.")]
    Reserved,
}

/// Adds a hidden agent.
pub fn add(shared: &Shared, name: &str, description: &str) -> anyhow::Result<Result<Agent, AddError>> {
    let name = name.trim();
    if !valid_agent_name(name) {
        return Ok(Err(AddError::BadName));
    }
    if crate::tasks::RESERVED_AGENTS.contains(&name) || shared.store.is_klopf_agent(name)? {
        return Ok(Err(AddError::Reserved));
    }
    if !shared.store.add_agent(name, &clean_description(description))? {
        return Ok(Err(AddError::Taken));
    }
    tracing::info!(agent = name, "agent added, hidden");
    shared.bump();
    Ok(Ok(shared.store.agent(name)?.expect("just added")))
}

/// Adds a hidden agent with a setting for "When a message arrives". The setting is checked
/// first: nothing is added if it is wrong.
pub fn add_with(
    shared: &Shared,
    name: &str,
    description: &str,
    on_message: Option<&OnMessageUpdate>,
    by: ChangedBy,
) -> anyhow::Result<Result<Agent, AgentError>> {
    let Some(update) = on_message else { return Ok(add(shared, name, description)?.map_err(AgentError::Add)) };
    let block = match checked(shared, &OnMessage::default(), update)? {
        Ok(b) => b,
        Err(e) => return Ok(Err(AgentError::OnMessage(e))),
    };
    let agent = match add(shared, name, description)? {
        Ok(a) => a,
        Err(e) => return Ok(Err(AgentError::Add(e))),
    };
    shared.store.set_on_message(&agent.name, update.level, block.as_ref())?;
    let added = shared.store.agent(&agent.name)?.expect("just added");
    record_change(shared, &OnMessage::default(), &added, by)?;
    Ok(Ok(shared.store.agent(&agent.name)?.expect("just added")))
}

/// Whether a change touches the command: its text, folder, triggers or minutes, or the
/// level to or from "Run a command".
pub fn command_changed(before: &OnMessage, after: &OnMessage) -> bool {
    let level_moved = before.level != after.level && (before.level == Level::Command || after.level == Level::Command);
    level_moved
        || before.command != after.command
        || before.cwd != after.cwd
        || before.triggers != after.triggers
        || before.run_minutes != after.run_minutes
}

/// Records a change of the command and tells the person, always: a stolen API token could
/// store a command (SPEC-STAGE3, "Known limits").
fn record_change(shared: &Shared, before: &OnMessage, after: &Agent, by: ChangedBy) -> anyhow::Result<()> {
    if !command_changed(before, &after.on_message) {
        return Ok(());
    }
    shared.store.record_command_change(&after.name, by)?;
    tracing::info!(agent = %after.name, by = by.as_str(), "command changed");
    super::notices::notify(shared, super::notices::Cause::CommandChanged { agent: after.name.clone() });
    Ok(())
}

/// The script in use got another text, under the same path: recorded and told like every
/// change of the command.
pub fn script_changed(shared: &Shared, name: &str) -> anyhow::Result<()> {
    shared.store.record_command_change(name, ChangedBy::Page)?;
    super::notices::notify(shared, super::notices::Cause::CommandChanged { agent: name.to_owned() });
    Ok(())
}

/// Adds the agent if it does not exist yet. For `klopf mcp --agent <name>`.
pub fn ensure(shared: &Shared, name: &str) -> anyhow::Result<Result<Agent, AddError>> {
    match shared.store.agent(name)? {
        Some(_) if shared.store.is_klopf_agent(name)? => Ok(Err(AddError::Reserved)),
        Some(a) => Ok(Ok(a)),
        None => add(shared, name, ""),
    }
}

pub fn delete(shared: &Shared, name: &str) -> anyhow::Result<bool> {
    let _one = shared.apps.sending();
    let app = shared.store.is_app(name)?;
    // Requests are addressed to the agent: what it shares ends with it.
    if let Some(me) = shared.me.upgrade() {
        super::grants::end_for_agent(&me, name)?;
    }
    let gone = shared.store.delete_agent(name)?;
    if gone {
        super::scripts::forget(shared, name)?;
        if app {
            super::app_files::stop(shared, name)?;
        }
        super::app_files::forget_app(shared, name);
        tracing::info!(agent = name, "agent deleted");
        shared.bump();
    }
    Ok(gone)
}

/// An app knows the ticked contacts only, never all of them (SPEC-APPS). The callers refuse it
/// with a sentence; this is the last line.
fn not_everyone(shared: &Shared, name: &str, everyone: bool) -> anyhow::Result<()> {
    if everyone && shared.store.is_app(name)? {
        anyhow::bail!("an app cannot be shown to everyone");
    }
    Ok(())
}

/// Replaces who sees an agent. `contacts` holds device IDs of accepted contacts, or `*`.
pub fn set_visibility(shared: &Shared, name: &str, contacts: &[String]) -> anyhow::Result<()> {
    not_everyone(shared, name, contacts.iter().any(|c| c == ALL))?;
    let _one = shared.apps.sending();
    shared.store.set_visibility(name, contacts)?;
    stop_unticked(shared, name)
}

/// An app's message or call that still waits for a contact goes no more once the contact is
/// unticked. The caller holds `apps.sending`, so that none is queued in between.
fn stop_unticked(shared: &Shared, name: &str) -> anyhow::Result<()> {
    if shared.store.is_app(name)? {
        super::app_files::stop(shared, name)?;
    }
    shared.bump();
    Ok(())
}

/// Shows an agent to one contact (or `*`), or hides it from them.
pub fn set_visible(shared: &Shared, name: &str, contact: &str, visible: bool) -> anyhow::Result<()> {
    not_everyone(shared, name, visible && contact == ALL)?;
    let _one = shared.apps.sending();
    shared.store.set_visible(name, contact, visible)?;
    stop_unticked(shared, name)
}

// ---------- "When a message arrives" (SPEC-STAGE3) ----------

/// The most arguments of a command, the program included.
pub const MAX_ARGS: usize = 32;
/// The longest argument, in bytes.
pub const MAX_ARG_BYTES: usize = 4096;
/// The time limit of a run, in minutes.
pub const RUN_MINUTES: std::ops::RangeInclusive<i64> = 1..=120;

/// `PUT /api/agents/{name}/on-message`, and `onMessage` in `POST /api/agents`.
///
/// Each of command, folder, triggers and minutes that is given changes alone; what is left
/// out stays as it is. A new agent starts from the defaults: the home directory, own agents
/// and 15 minutes.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnMessageUpdate {
    pub level: Level,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triggers: Option<TriggersUpdate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_minutes: Option<i64>,
    /// "Tell the sender when this agent works on their message". Left out, it stays as it is,
    /// and is on with an agent's first command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tell_progress: Option<bool>,
}

impl OnMessageUpdate {
    pub fn level(level: Level) -> Self {
        OnMessageUpdate { level, command: None, cwd: None, triggers: None, run_minutes: None, tell_progress: None }
    }
}

/// Who may start the command. Contacts by device ID, nickname, name or ID prefix.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct TriggersUpdate {
    #[serde(default = "own_by_default")]
    pub own: bool,
    #[serde(default)]
    pub contacts: Vec<String>,
}

fn own_by_default() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OnMessageError {
    #[error("{}", text::NO_SUCH_AGENT)]
    NoSuchAgent,
    #[error("{}", text::BAD_COMMAND)]
    BadCommand,
    #[error("{}", text::BAD_CWD)]
    BadCwd,
    #[error("{}", text::BAD_RUN_MINUTES)]
    BadMinutes,
    #[error("{}", text::NO_SUCH_CONTACT)]
    NoSuchContact,
    #[error("{}", text::AMBIGUOUS_CONTACT)]
    Ambiguous,
    #[error("{}", text::TRIGGER_NOT_LINKED)]
    NotLinked,
    #[error("{}", text::TRIGGER_NOT_VERIFIED)]
    NotVerified,
    /// `tasks`, `diagnose` or a task agent: Klopf answers its messages itself.
    #[error("{}", text::KLOPF_AGENT_ON_MESSAGE)]
    KlopfAgent,
}

impl OnMessageError {
    /// The local error code of SPEC-STAGE3, where one applies.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            OnMessageError::BadCommand => Some("bad_command"),
            OnMessageError::BadCwd => Some("bad_cwd"),
            OnMessageError::NotVerified => Some("not_verified"),
            _ => None,
        }
    }
}

/// Why `POST /api/agents` with `onMessage` failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentError {
    #[error("{0}")]
    Add(AddError),
    #[error("{0}")]
    OnMessage(OnMessageError),
}

/// A command: 1 to 32 arguments of at most 4,096 bytes, the first one a program name. No
/// argument may hold a NUL byte, which no program can receive.
pub fn command_ok(args: &[String]) -> bool {
    (1..=MAX_ARGS).contains(&args.len())
        && !args[0].trim().is_empty()
        && args.iter().all(|a| a.len() <= MAX_ARG_BYTES && !a.contains('\0'))
}

/// The command with spaces around the program name removed: `claude ` pasted with a space
/// is still `claude`. Other arguments stay exactly as given.
fn program_trimmed(args: &[String]) -> Vec<String> {
    let mut args = args.to_vec();
    if let Some(program) = args.first_mut() {
        *program = program.trim().to_owned();
    }
    args
}

/// A folder: the absolute path of a directory that exists.
pub fn cwd_ok(path: &str) -> bool {
    let p = std::path::Path::new(path);
    !path.contains('\0') && p.is_absolute() && p.is_dir()
}

/// The default folder of a command: the home directory.
fn home() -> Option<String> {
    let home = directories::BaseDirs::new()?.home_dir().to_str()?.to_owned();
    cwd_ok(&home).then_some(home)
}

/// Resolves the contacts that may start a command. Only an accepted contact verified with a
/// PIN can be chosen.
pub fn check_triggers(shared: &Shared, update: &TriggersUpdate) -> anyhow::Result<Result<Triggers, OnMessageError>> {
    let mut contacts: Vec<String> = Vec::new();
    for reference in &update.contacts {
        let contact = match shared.store.find_contact(reference)? {
            Lookup::Found(c) => *c,
            Lookup::NotFound => return Ok(Err(OnMessageError::NoSuchContact)),
            Lookup::Ambiguous => return Ok(Err(OnMessageError::Ambiguous)),
        };
        if contact.state != ContactState::Accepted {
            return Ok(Err(OnMessageError::NotLinked));
        }
        if !contact.verified {
            return Ok(Err(OnMessageError::NotVerified));
        }
        if !contacts.contains(&contact.device_id) {
            contacts.push(contact.device_id);
        }
    }
    Ok(Ok(Triggers { own: update.own, contacts }))
}

/// Checks an update against the current setting. Returns the command block to store, or
/// `None` if the update changes only the level.
fn checked(
    shared: &Shared,
    current: &OnMessage,
    update: &OnMessageUpdate,
) -> anyhow::Result<Result<Option<CommandBlock>, OnMessageError>> {
    let touches_block = update.command.is_some()
        || update.cwd.is_some()
        || update.triggers.is_some()
        || update.run_minutes.is_some()
        || update.tell_progress.is_some();
    // What is left out stays as it is. For a new agent that is the default: the home
    // directory, own agents, 15 minutes.
    let mut block = CommandBlock {
        command: current.command.clone(),
        cwd: current.cwd.clone().unwrap_or_default(),
        triggers: current.triggers.clone(),
        run_minutes: current.run_minutes,
        // On for what is set up from now on, off for a command from before (SPEC-STATUS).
        tell_progress: update
            .tell_progress
            .unwrap_or(current.tell_progress || current.command.is_empty() && update.command.is_some()),
    };
    if let Some(command) = &update.command {
        let command = program_trimmed(command);
        if !command_ok(&command) {
            return Ok(Err(OnMessageError::BadCommand));
        }
        block.command = command;
    }
    if let Some(cwd) = &update.cwd {
        if !cwd_ok(cwd) {
            return Ok(Err(OnMessageError::BadCwd));
        }
        block.cwd = cwd.clone();
    }
    if block.cwd.is_empty() && (touches_block || update.level == Level::Command) {
        match home() {
            Some(h) => block.cwd = h,
            None => return Ok(Err(OnMessageError::BadCwd)),
        }
    }
    if let Some(t) = &update.triggers {
        match check_triggers(shared, t)? {
            Ok(t) => block.triggers = t,
            Err(e) => return Ok(Err(e)),
        }
    }
    if let Some(m) = update.run_minutes {
        if !RUN_MINUTES.contains(&m) {
            return Ok(Err(OnMessageError::BadMinutes));
        }
        block.run_minutes = m as u32;
    }
    if update.level == Level::Command && block.command.is_empty() {
        return Ok(Err(OnMessageError::BadCommand));
    }
    Ok(Ok(touches_block.then_some(block)))
}

/// Changes "When a message arrives" for an own agent. Never offered over MCP.
pub fn set_on_message(
    shared: &Shared,
    name: &str,
    update: &OnMessageUpdate,
    by: ChangedBy,
) -> anyhow::Result<Result<Agent, OnMessageError>> {
    let Some(agent) = shared.store.agent(name)? else { return Ok(Err(OnMessageError::NoSuchAgent)) };
    if shared.store.is_klopf_agent(name)? {
        return Ok(Err(OnMessageError::KlopfAgent));
    }
    let block = match checked(shared, &agent.on_message, update)? {
        Ok(b) => b,
        Err(e) => return Ok(Err(e)),
    };
    shared.store.set_on_message(name, update.level, block.as_ref())?;
    tracing::info!(agent = name, level = update.level.as_str(), "when a message arrives: changed");
    let after = shared.store.agent(name)?.expect("exists");
    record_change(shared, &agent.on_message, &after, by)?;
    shared.bump();
    Ok(Ok(shared.store.agent(name)?.expect("exists")))
}

#[cfg(test)]
mod on_message_tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn commands() {
        assert!(command_ok(&args(&["claude", "-p", "New Klopf messages."])));
        assert!(command_ok(&args(&["x"; MAX_ARGS])));
        assert!(command_ok(&["a".repeat(MAX_ARG_BYTES)]));
        assert!(!command_ok(&[]), "a program is required");
        assert!(!command_ok(&args(&["x"; MAX_ARGS + 1])), "33 arguments");
        assert!(!command_ok(&["a".repeat(MAX_ARG_BYTES + 1)]), "4,097 bytes");
        assert!(!command_ok(&args(&["claude", &"b".repeat(MAX_ARG_BYTES + 1)])));
        assert!(!command_ok(&args(&["", "-p"])), "an empty program");
        assert!(!command_ok(&args(&["  ", "-p"])));
        assert!(!command_ok(&args(&["claude", "a\0b"])), "a NUL byte");
    }

    #[test]
    fn folders() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"").unwrap();
        assert!(cwd_ok(dir.path().to_str().unwrap()));
        assert!(!cwd_ok("relative/path"));
        assert!(!cwd_ok(""));
        assert!(!cwd_ok(file.to_str().unwrap()), "a file is not a folder");
        assert!(!cwd_ok(dir.path().join("missing").to_str().unwrap()));
        assert!(!cwd_ok(&format!("{}\0x", dir.path().display())));
    }
}
