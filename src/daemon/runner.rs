//! The runner (SPEC-STAGE3, "Rules for a run"): starts an agent's command when a message
//! from someone who may start it arrives.
//!
//! 1. It only wakes: the command gets `KLOPF_AGENT` and `KLOPF_NEW`, never message text, a
//!    sender's name or a path. Standard input is empty. The one exception is the agent's
//!    script ([`super::scripts`]): it is started once for each message, with the text on
//!    standard input, and Klopf sends back what it prints.
//! 2. It waits 2 seconds after the message, so a burst gives one start.
//! 3. One run per agent at a time. Messages during a run cause exactly one more after it.
//! 4. After the set minutes the process is ended, with everything it started.
//! 5. Messages stay in the inbox: the started agent fetches them itself. When the daemon
//!    starts and such messages wait, the command starts once.
//! 6. Standard output and error go to `runs/<agent>.log`, cut at 1 MiB.
//! 7. Errors stay local: the sender learns nothing.
//!
//! The brake: the 21st start within an hour pauses the command and tells the person.

use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{
    Shared, messages,
    notices::{self, Cause},
    progress, scripts,
};
use crate::store::{Level, RunReason, RunResult};

/// Starts per agent within an hour before the command is paused.
/// The most output kept of a run, in bytes.
pub const LOG_LIMIT: u64 = 1 << 20;
/// Runs older than this are forgotten.
pub const RUNS_KEPT_DAYS: i64 = 90;
/// The folder in the data directory that holds the logs.
pub const RUNS_DIR: &str = "runs";
/// How long output may still come after the process ended, from programs it started.
pub(super) const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// The two environment variables a command gets from Klopf.
pub const ENV_AGENT: &str = "KLOPF_AGENT";
pub const ENV_NEW: &str = "KLOPF_NEW";

/// The times of the runner. Tests make them shorter.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// The wait after a message before the start.
    pub wait: Duration,
    /// The length of one of the "minutes" of the time limit.
    pub minute: Duration,
    /// How long a run lasts before the sender hears that it works (SPEC-STATUS).
    pub tell: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { wait: Duration::from_secs(2), minute: Duration::from_secs(60), tell: Duration::from_secs(3) }
    }
}

/// What the runner does for one agent now.
#[derive(Debug, Default)]
struct AgentState {
    /// A run is running. Otherwise the runner waits before the first one.
    running: bool,
    /// Who started the one more run after this one, if a message came during it.
    again: Option<String>,
}

/// The runner's state: one entry per agent that waits or runs.
#[derive(Debug, Default)]
pub struct Runner {
    agents: Mutex<HashMap<String, AgentState>>,
    pub timing: Timing,
}

impl Runner {
    pub fn new(timing: Timing) -> Self {
        Runner { agents: Default::default(), timing }
    }

    /// Whether a run of `agent` waits or runs.
    pub fn busy(&self, agent: &str) -> bool {
        self.agents.lock().unwrap_or_else(|e| e.into_inner()).contains_key(agent)
    }
}

/// A message from `started_by` may start the command of `agent`: starts it after the wait,
/// or once more after the run that runs now.
pub fn wake(shared: &Shared, agent: &str, started_by: &str, reason: RunReason) {
    let Some(me) = shared.me.upgrade() else { return };
    {
        let mut agents = shared.runner.agents.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = agents.get_mut(agent) {
            if state.running && state.again.is_none() {
                state.again = Some(started_by.to_owned());
            }
            // Waiting: this message joins the start to come.
            return;
        }
        agents.insert(agent.to_owned(), AgentState::default());
    }
    let (agent, started_by) = (agent.to_owned(), started_by.to_owned());
    tokio::spawn(async move { run_loop(me, agent, started_by, reason).await });
}

async fn run_loop(shared: Arc<Shared>, agent: String, mut started_by: String, mut reason: RunReason) {
    let endpoint = shared.endpoint.clone();
    tokio::select! {
        _ = tokio::time::sleep(shared.runner.timing.wait) => {}
        _ = endpoint.closed() => return,
    }
    loop {
        shared.runner.agents.lock().unwrap_or_else(|e| e.into_inner()).entry(agent.clone()).or_default().running = true;
        if let Err(e) = run_once(&shared, &agent, reason, &started_by).await {
            tracing::error!(agent = %agent, "runner: {e:#}");
        }
        let mut agents = shared.runner.agents.lock().unwrap_or_else(|e| e.into_inner());
        match agents.get_mut(&agent).and_then(|s| s.again.take()) {
            Some(next) if !endpoint.is_closed() => {
                started_by = next;
                reason = RunReason::Again;
            }
            _ => {
                agents.remove(&agent);
                return;
            }
        }
    }
}

/// One start: checks the setting and the brake, runs the command, records the run.
async fn run_once(shared: &Shared, name: &str, reason: RunReason, started_by: &str) -> Result<()> {
    let Some(agent) = shared.store.agent(name)? else { return Ok(()) };
    let on = &agent.on_message;
    if on.level != Level::Command || on.paused || on.command.is_empty() {
        return Ok(());
    }
    let hour_ago = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let limit = shared.store.limit()?;
    if shared.store.starts_since(name, &hour_ago)? >= limit {
        if shared.store.pause_command(name, limit)? {
            tracing::warn!(agent = name, "command paused after {limit} starts in an hour");
            notices::notify(shared, Cause::CommandPaused { agent: name.to_owned(), limit });
            shared.bump();
        }
        return Ok(());
    }
    let new = shared.store.unread_senders(name)?.len() as u32;
    let seq = shared.store.start_run(name, reason, started_by, new)?;
    shared.bump();
    // Never the daemon's own folder: a command without one does not start.
    let cwd = on.cwd.as_deref().filter(|c| !c.is_empty());
    let limit = shared.runner.timing.minute * on.run_minutes;
    // A script is started for each message, and tells of each.
    let told = match scripts::is_script(shared, name, &on.command) {
        true => None,
        false => progress::Told::of_command(shared, &agent, limit)?,
    };
    let (result, code) = execute(shared, name, &on.command, cwd, new, limit).await;
    if let Some(told) = told {
        told.end(result)?;
    }
    tracing::info!(agent = name, result = result.as_str(), "run ended");
    shared.store.finish_run(seq, result, code)?;
    shared.bump();
    Ok(())
}

/// The log line of a run that did not start because the command has no folder.
const NO_FOLDER: &str = "the command has no folder. Set one under Advanced, in Agents";

/// The log of an agent's runs.
pub fn log_path(shared: &Shared, agent: &str) -> PathBuf {
    shared.data_dir.join(RUNS_DIR).join(format!("{agent}.log"))
}

/// How much of the end of a run log the Agents page reads at most.
const TAIL_BYTES: u64 = 16 * 1024;

/// The last `lines` lines of an agent's run log, for the Agents page, or `None` if there is
/// no log or it is empty. Reads at most [`TAIL_BYTES`] from the end. Control characters
/// other than tab become visible escapes such as `\u{1b}`, so the output of a command never
/// acts on the page or the person's screen. The caller still escapes it as HTML.
pub fn log_tail(shared: &Shared, agent: &str, lines: usize) -> Option<String> {
    tail_of(&log_path(shared, agent), lines)
}

/// The last `lines` lines of the log at `path`, as [`log_tail`] gives them.
pub fn tail_of(path: &std::path::Path, lines: usize) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let from = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut all: Vec<&str> = text.split('\n').collect();
    if from > 0 && all.len() > 1 {
        all.remove(0); // a line cut in the middle
    }
    while all.last().is_some_and(|l| l.trim().is_empty()) {
        all.pop();
    }
    if all.is_empty() {
        return None;
    }
    let shown = &all[all.len().saturating_sub(lines)..];
    Some(
        shown
            .iter()
            .map(|line| {
                line.strip_suffix('\r')
                    .unwrap_or(line)
                    .chars()
                    .map(|c| if c.is_control() && c != '\t' { c.escape_default().to_string() } else { c.to_string() })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// Opens the log for a new run: it holds the output of the newest run.
fn open_log(shared: &Shared, agent: &str) -> std::io::Result<std::fs::File> {
    let dir = shared.data_dir.join(RUNS_DIR);
    std::fs::create_dir_all(&dir)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        options.mode(0o600);
    }
    options.open(log_path(shared, agent))
}

/// Writes output to the log until it holds [`LOG_LIMIT`] bytes; the rest is read and dropped.
pub(super) struct Log {
    file: Option<std::fs::File>,
    written: u64,
    cut: bool,
}

impl Log {
    /// A log that writes to `file`, or drops everything without one.
    pub(super) fn into_file(file: Option<std::fs::File>) -> Arc<Mutex<Log>> {
        Arc::new(Mutex::new(Log { file, written: 0, cut: false }))
    }

    fn write(&mut self, bytes: &[u8]) {
        let Some(file) = self.file.as_mut() else { return };
        let room = LOG_LIMIT.saturating_sub(self.written) as usize;
        let take = bytes.len().min(room);
        if take > 0 && file.write_all(&bytes[..take]).is_ok() {
            self.written += take as u64;
        }
        if take < bytes.len() && !self.cut {
            self.cut = true;
            let _ = file.write_all(b"\n[Klopf: the output was cut at 1 MiB]\n");
        }
    }

    fn note(&mut self, line: &str) {
        if let Some(file) = self.file.as_mut() {
            let _ = writeln!(file, "[Klopf: {line}]");
        }
    }
}

pub(super) fn copy_output(
    mut from: impl tokio::io::AsyncRead + Unpin + Send + 'static,
    log: Arc<Mutex<Log>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match from.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => log.lock().unwrap_or_else(|e| e.into_inner()).write(&buf[..n]),
            }
        }
    })
}

/// Whether the program of a command can be started: a path to an executable file, or a name
/// found in a folder of the daemon's `PATH`, as `Command::new` looks for it.
pub fn program_found(program: &str) -> bool {
    if program.contains('/') {
        return executable(std::path::Path::new(program));
    }
    std::env::var_os("PATH").is_some_and(|path| find_in(&path, program).is_some())
}

fn executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The first executable file named `program` in the folders of `path`, which is written as
/// a `PATH` is.
pub fn find_in(path: &std::ffi::OsStr, program: &str) -> Option<PathBuf> {
    std::env::split_paths(path).map(|dir| dir.join(program)).find(|p| executable(p))
}

/// The program's name as the person wrote it, for "claude was not found".
pub fn program_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// Runs the agent's command within the time limit: once, or for the agent's script once for
/// each message.
async fn execute(
    shared: &Shared,
    agent: &str,
    command: &[String],
    cwd: Option<&str>,
    new: u32,
    limit: Duration,
) -> (RunResult, Option<i32>) {
    let file = match open_log(shared, agent) {
        Ok(f) => Some(f),
        Err(e) => {
            tracing::warn!(agent, "cannot open the run log: {e}");
            None
        }
    };
    let log = Log::into_file(file);
    let Some(cwd) = cwd else {
        tracing::warn!(agent, "the command has no folder");
        log.lock().unwrap_or_else(|e| e.into_inner()).note(NO_FOLDER);
        return (RunResult::NotStarted, None);
    };
    if scripts::is_script(shared, agent, command) {
        return answer_messages(shared, agent, &command[0], cwd, new, limit, &log).await;
    }
    let (result, code, _) = start(shared, agent, command, cwd, new, limit, &log, None).await;
    (result, code)
}

/// Gives each new message of the agent to its script and sends back what it prints, within
/// one time limit for all. A message counts as read before the script starts. The run
/// failed if one answer did.
async fn answer_messages(
    shared: &Shared,
    agent: &str,
    script: &str,
    cwd: &str,
    new: u32,
    limit: Duration,
    log: &Arc<Mutex<Log>>,
) -> (RunResult, Option<i32>) {
    let until = tokio::time::Instant::now() + limit;
    let note = |line: &str| log.lock().unwrap_or_else(|e| e.into_inner()).note(line);
    let mut outcome = (RunResult::Ok, Some(0));
    let next = || -> Result<Option<(crate::store::Agent, crate::store::Message)>> {
        // The person may have changed the command meanwhile: the rest waits.
        let Some(a) = shared.store.agent(agent)?.filter(|a| scripts::in_use(shared, a) && !a.on_message.paused) else {
            return Ok(None);
        };
        let Some(m) = shared.store.inbox(agent, shared.store.inbox_cursor(agent)?, 1)?.pop() else { return Ok(None) };
        if shared.store.advance_inbox_cursor(agent, m.inbox_pos.unwrap_or_default())? {
            shared.bump();
        }
        Ok(Some((a, m)))
    };
    while tokio::time::Instant::now() < until {
        let (a, m) = match next() {
            Ok(Some(found)) => found,
            Ok(None) => break,
            Err(e) => {
                tracing::error!(agent, "reading the inbox for a script: {e:#}");
                return (RunResult::Failed, None);
            }
        };
        match scripts::left_alone(shared, &a, &m) {
            Ok(None) => {}
            Ok(Some(why)) => {
                note(&format!("message {}: {why}", m.id));
                continue;
            }
            Err(e) => {
                tracing::error!(agent, "a message for a script: {e:#}");
                return (RunResult::Failed, None);
            }
        }
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        let input = Some(m.text.clone().into_bytes());
        let command = [script.to_owned()];
        let told = progress::Told::of_script(shared, &a, &m, left).unwrap_or_else(|e| {
            tracing::error!(agent, "telling of a message: {e:#}");
            None
        });
        let (result, code, printed) = start(shared, agent, &command, cwd, new, left, log, input).await;
        if shared.endpoint.is_closed() {
            return (RunResult::Failed, None);
        }
        let answer = scripts::answer(result == RunResult::Ok, &printed);
        if answer.is_none() {
            outcome = if result == RunResult::Ok { (RunResult::Failed, code) } else { (result, code) };
        }
        match scripts::reply(shared, agent, &m, answer.as_deref()) {
            Ok(()) if answer.is_some() => note(&format!("message {}: answered", m.id)),
            Ok(()) => note(&format!("message {}: no answer, so Klopf said that it did not work", m.id)),
            Err(why) => {
                note(&format!("message {}: the answer was not sent. {why}", m.id));
                outcome = (RunResult::Failed, code);
            }
        }
        // It got an answer, unless that could not be sent.
        if let Some(Err(e)) = told.map(|t| t.end(RunResult::Failed)) {
            tracing::error!(agent, "telling of a message: {e:#}");
        }
        if result == RunResult::NotStarted {
            break;
        }
    }
    outcome
}

/// Reads what a script prints to its end and keeps as much as a message holds.
fn keep_output(
    mut from: impl tokio::io::AsyncRead + Unpin + Send + 'static,
    into: Arc<Mutex<Vec<u8>>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            let mut kept = into.lock().unwrap_or_else(|e| e.into_inner());
            let room = messages::MAX_TEXT.saturating_sub(kept.len()).min(n);
            kept.extend_from_slice(&buf[..room]);
        }
    })
}

/// Starts a command without a shell, with its two variables, and waits for it within the
/// time limit. With `input` it is a script: that goes to its standard input, and what it
/// prints is returned instead of going to the log.
#[allow(clippy::too_many_arguments)]
async fn start(
    shared: &Shared,
    agent: &str,
    command: &[String],
    cwd: &str,
    new: u32,
    limit: Duration,
    log: &Arc<Mutex<Log>>,
    input: Option<Vec<u8>>,
) -> (RunResult, Option<i32>, Vec<u8>) {
    let mut cmd = tokio::process::Command::new(&command[0]);
    cmd.args(&command[1..])
        .current_dir(cwd)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // The daemon's own environment stays: it comes from the person, such as `PATH`, `HOME`
    // or `KLOPF_DATA_DIR`. Klopf adds two variables and nothing from a message.
    cmd.env(ENV_AGENT, agent).env(ENV_NEW, new.to_string());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(agent, "the command could not be started: {e}");
            let note = if e.kind() == std::io::ErrorKind::NotFound {
                format!("{} was not found", program_name(&command[0]))
            } else {
                format!("the command could not be started: {e}")
            };
            log.lock().unwrap_or_else(|e| e.into_inner()).note(&note);
            return (RunResult::NotStarted, None, vec![]);
        }
    };
    let printed = Arc::new(Mutex::new(Vec::new()));
    let is_script = input.is_some();
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        tokio::spawn(async move {
            // A script that does not read its input ends the pipe; that is its business.
            let _ = stdin.write_all(&text).await;
            let _ = stdin.shutdown().await;
        });
    }
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|o| if is_script { keep_output(o, printed.clone()) } else { copy_output(o, log.clone()) }),
        child.stderr.take().map(|e| copy_output(e, log.clone())),
    ]
    .into_iter()
    .flatten()
    .collect();
    let endpoint = shared.endpoint.clone();
    let outcome = tokio::select! {
        r = tokio::time::timeout(limit, child.wait()) => match r {
            Ok(Ok(status)) if status.success() => (RunResult::Ok, status.code()),
            Ok(Ok(status)) => (RunResult::Failed, status.code()),
            Ok(Err(e)) => {
                tracing::warn!(agent, "waiting for the command: {e}");
                (RunResult::Failed, None)
            }
            Err(_) => {
                end(&mut child).await;
                log.lock().unwrap_or_else(|e| e.into_inner()).note("ended at the time limit");
                (RunResult::Timeout, None)
            }
        },
        _ = endpoint.closed() => {
            end(&mut child).await;
            (RunResult::Failed, None)
        }
    };
    for reader in readers {
        let abort = reader.abort_handle();
        if tokio::time::timeout(OUTPUT_GRACE, reader).await.is_err() {
            abort.abort();
        }
    }
    let printed = std::mem::take(&mut *printed.lock().unwrap_or_else(|e| e.into_inner()));
    (outcome.0, outcome.1, printed)
}

/// The programs that can send a signal to a process group, without a shell.
#[cfg(unix)]
const KILL_PROGRAMS: [&str; 2] = ["/bin/kill", "/usr/bin/kill"];

/// Ends a command and everything it started. The command leads its own process group, so
/// `kill -KILL -- -<pid>` reaches the programs it started too; `Child::kill` alone would end
/// only the command itself. Through the system's `kill` program, so Klopf needs no library
/// for signals.
pub(crate) async fn end(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id()
        && let Some(kill) = KILL_PROGRAMS.iter().find(|p| std::path::Path::new(p).is_file())
    {
        let ended = tokio::process::Command::new(kill)
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        if !ended.is_ok_and(|s| s.success()) {
            tracing::warn!(pid, "could not end the process group of a command");
        }
    }
    let _ = child.kill().await;
}

/// At the start of the daemon: runs a stopped daemon left open ended with it, and an agent
/// whose inbox holds messages from someone who may start its command starts it once.
pub fn startup(shared: &Shared) -> Result<()> {
    let closed = shared.store.close_open_runs()?;
    if closed > 0 {
        tracing::info!(closed, "runs ended with the daemon before");
    }
    for agent in shared.store.agents()? {
        if agent.on_message.level != Level::Command || agent.on_message.paused {
            continue;
        }
        // A message from someone who may start the command, in a conversation the brake does
        // not hold.
        for (sender, seq) in shared.store.unread_messages(&agent.name)? {
            if super::on_message::may_start(shared, &agent, &sender)?
                && !super::on_message::conversation_braked(shared, seq)?
            {
                wake(shared, &agent.name, &sender, RunReason::Startup);
                break;
            }
        }
    }
    Ok(())
}

/// Forgets runs older than 90 days.
pub fn prune_runs(shared: &Shared) -> Result<usize> {
    let before = (chrono::Utc::now() - chrono::Duration::days(RUNS_KEPT_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    shared.store.prune_runs(&before)
}

/// "Resume": ends a pause. Returns false if the command was not paused.
pub fn resume(shared: &Shared, agent: &str) -> Result<bool> {
    let resumed = shared.store.resume_command(agent)?;
    if resumed {
        tracing::info!(agent, "command resumed");
        shared.bump();
    }
    Ok(resumed)
}
