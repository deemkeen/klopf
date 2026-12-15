//! The programs that can write for the person (SPEC-WRITE, "The programs Klopf knows"):
//! Claude Code, opencode and Codex.
//!
//! This module finds them in the folders of the daemon's `PATH` and asks a found one
//! whether it is logged in, for the card under "This computer". It starts none of them to
//! write.
//!
//! 1. Klopf knows these three and no other. No setting names a program or a command.
//! 2. A program is started by the full path it was found at, without a shell, in an empty
//!    folder of Klopf's own, with empty standard input.
//! 3. What a program prints is read as a version or as a list and is never shown, stored
//!    or logged, but for the version.
//! 4. Klopf asks when the person opens the card, at most once in ten minutes, and when
//!    they click "Check again".

use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::io::AsyncReadExt;

use super::{Shared, runner, written};

/// A program Klopf knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Program {
    Claude,
    Opencode,
    Codex,
}

impl Program {
    /// In the order the person sees them.
    pub const ALL: [Program; 3] = [Program::Claude, Program::Opencode, Program::Codex];

    /// The name Klopf looks for in the folders of its `PATH`.
    pub fn command(self) -> &'static str {
        match self {
            Program::Claude => "claude",
            Program::Opencode => "opencode",
            Program::Codex => "codex",
        }
    }

    /// The name the person reads.
    pub fn shown(self) -> &'static str {
        match self {
            Program::Claude => "Claude Code",
            Program::Opencode => "opencode",
            Program::Codex => "Codex",
        }
    }

    /// The program with this name, as a form or a row of `writes` names it.
    pub fn parse(command: &str) -> Option<Program> {
        Program::ALL.into_iter().find(|p| p.command() == command)
    }

    /// Whether somebody has run it with Klopf's switches and seen that it gets no tools
    /// (SPEC-WRITE, "Verify first"). Codex and opencode are offered without that check,
    /// and the form says so.
    pub fn checked(self) -> bool {
        matches!(self, Program::Claude)
    }

    /// How Klopf starts it to write (SPEC-WRITE, "How Klopf starts each one"), with its
    /// tools turned off. `rules` is Klopf's text, `words` the person's.
    pub fn start(self, rules: &str, words: &str) -> Start {
        self.start_with(rules, words, None)
    }

    /// As [`Program::start`], with the model the program shall use where the run names one.
    /// Only a run that reads a sentence of the chat does; Codex is never started for that.
    pub fn start_with(self, rules: &str, words: &str, model: Option<&str>) -> Start {
        // A first line of Klopf's, so that the person's words never begin the input: a
        // program may read a line that starts with a slash as a command of its own.
        let request = format!("The request:\n\n{words}\n");
        let owned = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        match self {
            Program::Claude => {
                let mut args = owned(&[
                    "-p",
                    "--safe-mode",
                    "--tools",
                    "",
                    "--disallowedTools",
                    "mcp__*",
                    "--strict-mcp-config",
                    "--permission-mode",
                    "dontAsk",
                    "--settings",
                    r#"{"disableAllHooks": true}"#,
                    "--system-prompt",
                ]);
                args.push(rules.to_owned());
                args.extend(owned(&["--no-session-persistence", "--output-format", "text"]));
                if let Some(model) = model {
                    args.extend(owned(&["--model", model]));
                }
                // Without the variable the person's CLAUDE.md reaches the model.
                Start {
                    args,
                    stdin: request.into_bytes(),
                    env: vec![("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")],
                    config: None,
                }
            }
            Program::Codex => Start {
                args: owned(&[
                    "exec",
                    "--skip-git-repo-check",
                    "--ephemeral",
                    "--ignore-user-config",
                    "--ignore-rules",
                    "--sandbox",
                    "read-only",
                    "-c",
                    "features.shell_tool=false",
                    "-c",
                    r#"web_search="disabled""#,
                    "-c",
                    r#"approval_policy="never""#,
                    "--color",
                    "never",
                    "-",
                ]),
                stdin: format!("{rules}\n{request}").into_bytes(),
                env: vec![],
                config: None,
            },
            Program::Opencode => {
                // An agent of Klopf's own that may do nothing, and no tool, MCP server,
                // skill or plugin for anyone. `--standalone`: not a server that already
                // runs for the person, with the person's configuration.
                let config = serde_json::json!({
                    "agents": { OPENCODE_AGENT: {
                        "mode": "primary",
                        "steps": 1,
                        "permissions": [{ "action": "*", "resource": "*", "effect": "deny" }],
                    } },
                    "policies": [
                        { "action": "tool.use", "resource": "*", "effect": "deny" },
                        { "action": "mcp.use", "resource": "*", "effect": "deny" },
                        { "action": "skill.use", "resource": "*", "effect": "deny" },
                        { "action": "plugin.use", "resource": "*", "effect": "deny" },
                    ],
                });
                let mut args = owned(&["run", "--standalone", "--agent", OPENCODE_AGENT, "--archived"]);
                if let Some(model) = model {
                    args.extend(owned(&["--model", model]));
                }
                // Klopf's rules begin the one message, so it is never read as an option.
                args.push(format!("{rules}\n{request}"));
                Start {
                    args,
                    stdin: vec![],
                    env: vec![("OPENCODE_DISABLE_PROJECT_CONFIG", "1"), ("OPENCODE_DISABLE_CLAUDE_CODE", "1")],
                    config: Some(Config {
                        var: "OPENCODE_CONFIG_DIR",
                        file: "opencode.json",
                        text: format!("{config:#}\n"),
                    }),
                }
            }
        }
    }

    /// The arguments that make it say whether it is logged in.
    fn login_args(self) -> &'static [&'static str] {
        match self {
            Program::Claude => &["auth", "status"],
            Program::Opencode => &["auth", "list", "--format", "json"],
            Program::Codex => &["login", "status"],
        }
    }
}

/// What Klopf starts to let a program write: the arguments after the program, what goes
/// to its standard input, and what joins the daemon's environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
    pub env: Vec<(&'static str, &'static str)>,
    /// A configuration of Klopf's own for this run.
    pub config: Option<Config>,
}

/// A file Klopf writes into a folder of the run, and the variable that names the folder to
/// the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub var: &'static str,
    pub file: &'static str,
    pub text: String,
}

/// The first version of opencode Klopf uses. An older one falls back to its default agent,
/// with all tools, when the agent Klopf names is missing.
pub const OPENCODE_FROM: u32 = 2;
/// The agent Klopf gives opencode for a run: it may do nothing.
const OPENCODE_AGENT: &str = "klopf-write";
/// Klopf asks the programs at most this often by itself.
pub const ASK_EVERY: Duration = Duration::from_secs(600);
/// How long one program may take to answer.
const ASK_LIMIT: Duration = Duration::from_secs(10);
/// The most Klopf reads of one answer, in bytes.
const ANSWER_LIMIT: u64 = 64 * 1024;
/// The folder in the data directory the programs are started in.
pub const DIR: &str = "write";

/// What a found program said when Klopf asked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    LoggedIn,
    NotLoggedIn,
    /// It did not say whether it is logged in: it did not start, took too long, or
    /// answered something Klopf does not know.
    NoAnswer,
    /// opencode older than [`OPENCODE_FROM`], with the version it printed.
    TooOld(String),
    /// opencode printed no version Klopf can read.
    NoVersion,
}

/// One program, for the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    NotFound,
    /// Found, and Klopf has not heard from it yet.
    Asking(PathBuf),
    Said(PathBuf, Said),
}

/// The answers of one round, each with the path the program was found at then.
#[derive(Debug)]
struct Asked {
    at: Instant,
    said: HashMap<Program, (PathBuf, Said)>,
}

#[derive(Debug)]
struct Look {
    /// The folders to look in, in place of the daemon's `PATH`.
    path: Option<OsString>,
    limit: Duration,
}

/// What Klopf knows about the programs, kept while the daemon runs.
#[derive(Debug)]
pub struct Writers {
    look: Mutex<Look>,
    asked: Mutex<Option<Asked>>,
    /// One round at a time.
    gate: tokio::sync::Mutex<()>,
}

impl Default for Writers {
    fn default() -> Self {
        Writers {
            look: Mutex::new(Look { path: None, limit: ASK_LIMIT }),
            asked: Mutex::default(),
            gate: Default::default(),
        }
    }
}

impl Writers {
    /// For tests: looks in the folders of `path`, not in the daemon's `PATH`, gives a
    /// program `limit` to answer, and forgets what the programs said.
    #[doc(hidden)]
    pub fn look_in(&self, path: impl Into<OsString>, limit: Duration) {
        *self.look.lock().unwrap_or_else(|e| e.into_inner()) = Look { path: Some(path.into()), limit };
        *self.asked.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn limit(&self) -> Duration {
        self.look.lock().unwrap_or_else(|e| e.into_inner()).limit
    }

    /// Each program with the path it is found at now. A folder of the `PATH` that is not
    /// written from the root is left out: the program starts in another folder.
    fn found(&self) -> Vec<(Program, Option<PathBuf>)> {
        let path =
            self.look.lock().unwrap_or_else(|e| e.into_inner()).path.clone().or_else(|| std::env::var_os("PATH"));
        let absolute: Option<OsString> = path
            .and_then(|path| std::env::join_paths(std::env::split_paths(&path).filter(|dir| dir.is_absolute())).ok());
        Program::ALL
            .into_iter()
            .map(|p| (p, absolute.as_deref().and_then(|path| runner::find_in(path, p.command()))))
            .collect()
    }

    /// Whether Klopf should ask by itself: it never asked, the answers are older than
    /// [`ASK_EVERY`], or the programs found now are not the ones it asked.
    fn due(&self) -> bool {
        let found: Vec<(Program, PathBuf)> =
            self.found().into_iter().filter_map(|(p, path)| Some((p, path?))).collect();
        match &*self.asked.lock().unwrap_or_else(|e| e.into_inner()) {
            None => !found.is_empty(),
            Some(asked) => {
                asked.at.elapsed() >= ASK_EVERY
                    || found.len() != asked.said.len()
                    || found.iter().any(|(p, path)| asked.said.get(p).is_none_or(|(at, _)| at != path))
            }
        }
    }
}

/// The programs the form offers, each with the path Klopf starts: found, and not known to
/// be one Klopf does not use. Nothing is started to find this out, so an opencode Klopf
/// has not asked yet is offered too; [`unusable`] asks it before a run.
pub fn offered(shared: &Shared) -> Vec<(Program, PathBuf)> {
    states(shared)
        .into_iter()
        .filter_map(|(program, state)| match state {
            State::NotFound | State::Said(_, Said::TooOld(_) | Said::NoVersion) => None,
            State::Asking(path) | State::Said(path, _) => Some((program, path)),
        })
        .collect()
}

/// Asked right before a run: why Klopf does not start this program to write, if so. An
/// opencode before [`OPENCODE_FROM`] would run with all its tools.
pub(super) async fn unusable(shared: &Shared, program: Program, path: &Path, dir: &Path) -> Option<Said> {
    too_old(program, path, dir, shared.writers.limit()).await
}

/// Asked right before a run that names a model: whether this opencode lists `model`, one
/// line of what `opencode models` prints. Other programs are not asked: they know their own.
pub(super) async fn offers_model(shared: &Shared, program: Program, path: &Path, dir: &Path, model: &str) -> bool {
    if program != Program::Opencode {
        return true;
    }
    let printed = answer(path, &["models"], dir, shared.writers.limit()).await;
    printed.is_some_and(|(_, out)| String::from_utf8_lossy(&out).lines().any(|line| line.trim() == model))
}

async fn too_old(program: Program, path: &Path, dir: &Path, limit: Duration) -> Option<Said> {
    if program != Program::Opencode {
        return None;
    }
    let printed = answer(path, &["--version"], dir, limit).await;
    match printed.as_ref().and_then(|(_, out)| version(out)) {
        None => Some(Said::NoVersion),
        Some((major, version)) if major < OPENCODE_FROM => Some(Said::TooOld(version)),
        Some(_) => None,
    }
}

/// The three programs as the card shows them.
pub fn states(shared: &Shared) -> Vec<(Program, State)> {
    let found = shared.writers.found();
    let asked = shared.writers.asked.lock().unwrap_or_else(|e| e.into_inner());
    found
        .into_iter()
        .map(|(program, path)| {
            let state = match path {
                None => State::NotFound,
                Some(path) => match asked.as_ref().and_then(|a| a.said.get(&program)).filter(|(at, _)| *at == path) {
                    Some((_, said)) => State::Said(path, said.clone()),
                    None => State::Asking(path),
                },
            };
            (program, state)
        })
        .collect()
}

/// The card was opened: asks the programs in the background when that is due. The pages
/// reload when the answers differ from those before.
pub fn ask_if_due(shared: &Arc<Shared>) {
    if !shared.writers.due() {
        return;
    }
    let shared = shared.clone();
    tokio::spawn(async move {
        let Ok(_gate) = shared.writers.gate.try_lock() else { return };
        if shared.writers.due() {
            round(&shared).await;
        }
    });
}

/// "Check again": asks the programs now and waits for their answers.
pub async fn ask(shared: &Arc<Shared>) {
    let _gate = shared.writers.gate.lock().await;
    round(shared).await;
}

/// One round: every found program is asked, all at the same time.
async fn round(shared: &Shared) {
    let found: Vec<(Program, PathBuf)> =
        shared.writers.found().into_iter().filter_map(|(p, path)| Some((p, path?))).collect();
    let dir = shared.data_dir.join(DIR).join("ask");
    let limit = shared.writers.limit();
    let mut said = HashMap::new();
    match written::private_dir(&dir) {
        Ok(()) => {
            let asking: Vec<_> = found
                .into_iter()
                .map(|(program, path)| {
                    let dir = dir.clone();
                    tokio::spawn(async move {
                        let said = ask_one(program, &path, &dir, limit).await;
                        (program, path, said)
                    })
                })
                .collect();
            for one in asking {
                if let Ok((program, path, answer)) = one.await {
                    said.insert(program, (path, answer));
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
        Err(e) => {
            tracing::warn!("cannot ask the programs that write: {e:#}");
            said.extend(found.into_iter().map(|(program, path)| (program, (path, Said::NoAnswer))));
        }
    }
    tracing::info!(found = said.len(), "asked the programs that write");
    let changed = {
        let mut asked = shared.writers.asked.lock().unwrap_or_else(|e| e.into_inner());
        let changed = asked.as_ref().map(|a| &a.said) != Some(&said);
        *asked = Some(Asked { at: Instant::now(), said });
        changed
    };
    if changed {
        shared.bump();
    }
}

async fn ask_one(program: Program, path: &Path, dir: &Path, limit: Duration) -> Said {
    if let Some(said) = too_old(program, path, dir, limit).await {
        return said;
    }
    let logged_in = match (program, answer(path, program.login_args(), dir, limit).await) {
        (_, None) => None,
        // opencode exits with 0 either way and prints the logins it has.
        (Program::Opencode, Some((_, out))) => listed(&out).map(|logins| logins > 0),
        (_, Some((Some(0), _))) => Some(true),
        (_, Some((Some(1), _))) => Some(false),
        (_, Some(_)) => None,
    };
    match logged_in {
        Some(true) => Said::LoggedIn,
        Some(false) => Said::NotLoggedIn,
        None => Said::NoAnswer,
    }
}

/// Starts `program` with `args` in `dir` and returns its exit code and what it printed, or
/// `None` if it did not start or did not end within `limit`. Then it is ended with
/// everything it started.
async fn answer(program: &Path, args: &[&str], dir: &Path, limit: Duration) -> Option<(Option<i32>, Vec<u8>)> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            tracing::warn!(program = %program.display(), "could not be started: {e}");
            return None;
        }
    };
    let stdout = child.stdout.take();
    let mut out = Vec::new();
    let ended = tokio::time::timeout(limit, async {
        if let Some(stdout) = stdout {
            // Past the limit the pipe closes, so a program that prints more ends too.
            let _ = stdout.take(ANSWER_LIMIT).read_to_end(&mut out).await;
        }
        child.wait().await
    })
    .await;
    match ended {
        Ok(Ok(status)) => Some((status.code(), out)),
        _ => {
            tracing::warn!(program = %program.display(), "did not answer in time");
            runner::end(&mut child).await;
            None
        }
    }
}

/// The first number of the first line, such as `2.4.5`, `v2.4.5` or `opencode 2.4.5`: its
/// first part, and the version as the person reads it.
fn version(out: &[u8]) -> Option<(u32, String)> {
    let text = String::from_utf8_lossy(out);
    let word = text
        .lines()
        .next()?
        .split_whitespace()
        .map(|w| w.strip_prefix('v').unwrap_or(w))
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))?;
    let shown: String =
        word.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')).take(32).collect();
    let major = shown.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    Some((major, shown))
}

/// How many entries the JSON list or object in `out` has.
fn listed(out: &[u8]) -> Option<usize> {
    match serde_json::from_slice(out).ok()? {
        serde_json::Value::Array(list) => Some(list.len()),
        serde_json::Value::Object(map) => Some(map.len()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_read_from_the_first_line() {
        assert_eq!(version(b"2.4.5\n"), Some((2, "2.4.5".into())));
        assert_eq!(version(b"v1.14.0\n"), Some((1, "1.14.0".into())));
        assert_eq!(version(b"opencode 2.0.0-beta.3 (darwin)\nmore\n"), Some((2, "2.0.0-beta.3".into())));
        assert_eq!(version(b"12\n"), Some((12, "12".into())));
        assert_eq!(version(b""), None);
        assert_eq!(version(b"unknown command\n2.0.0\n"), None, "only the first line");
        assert_eq!(version(b"99999999999999999999.1\n"), None);
        assert_eq!(version("2.4.5<b>\u{1b}[0m\n".as_bytes()).unwrap().1, "2.4.5", "only plain characters are shown");
    }

    #[test]
    fn logins_are_counted_from_a_list() {
        assert_eq!(listed(b"[]"), Some(0));
        assert_eq!(listed(b"[{\"provider\":\"anthropic\"}]\n"), Some(1));
        assert_eq!(listed(b"{}"), Some(0));
        assert_eq!(listed(b"{\"anthropic\":{}}"), Some(1));
        assert_eq!(listed(b"no logins"), None);
        assert_eq!(listed(b"3"), None);
        assert_eq!(listed(b""), None);
    }

    #[test]
    fn the_three_programs_have_their_names() {
        let names: Vec<_> = Program::ALL.iter().map(|p| (p.command(), p.shown())).collect();
        assert_eq!(names, [("claude", "Claude Code"), ("opencode", "opencode"), ("codex", "Codex")]);
    }
}
