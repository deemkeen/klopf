//! The run of an AI program that writes things to do (SPEC-WRITE, "The run").
//!
//! 1. Only a form of the portal starts a run, and only the person sends what it wrote: the
//!    things go into the draft and nowhere else.
//! 2. One run at a time on this computer.
//! 3. The program starts without a shell, by the full path it was found at, in a new empty
//!    folder under `write/`, with its tools turned off ([`Program::start`]). The folder is
//!    removed after the run.
//! 4. It gets Klopf's rules and the person's words, and nothing a contact wrote but short
//!    names that fit `[a-z][a-z0-9_]{0,31}`. The one exception is a check of a proposal
//!    ([`checks`]): there it reads what the contact wants to run, and writes nothing.
//!    A run that reads a sentence of "Ask Klopf" ([`understand`]) writes nothing either: it
//!    gets the person's sentence alone, names a model, has 30 seconds and is not recorded.
//! 5. After 180 seconds, on "Stop" and when the daemon stops, it is ended with everything
//!    it started.
//! 6. What it prints is data: read, checked like the form's fields, and never run here.
//!    An answer that fails a check keeps nothing.
//! 7. Standard error goes to `write/last.log`, cut at 1 MiB, the newest run only.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{
    Shared,
    chat::{self, understand},
    checks::{self, Checked, Subject},
    runner, scripts,
    work::{self, WrittenBy},
    writers::{self, Program, Said},
    written,
};
use crate::{
    http::text,
    store::{Contact, WriteResult},
    write,
};

/// How long a run may take.
pub const LIMIT: Duration = Duration::from_secs(180);
/// The file under `write/` in the data directory that holds what the newest run printed as
/// errors.
pub const LOG: &str = "last.log";
/// The setting that remembers the program chosen last.
pub const CHOICE: &str = "write_program";
/// The most characters of a program's own line that a page shows.
const LINE_SHOWN: usize = 200;

/// How the last run for a contact ended, for the page that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// `changed`: the short name of the thing of the draft it changed, instead of new ones.
    Wrote { program: Program, things: usize, changed: Option<String> },
    /// It answered that the request is nothing a thing can do, and why. `of` and `words` as
    /// for a run that failed.
    Refused { program: Program, words: String, of: Option<String>, why: String },
    /// Nothing was kept. `words` are the person's, so that the field can show them again.
    Failed {
        program: Program,
        words: String,
        /// The thing of the draft it should change; `None` when it should write new ones.
        of: Option<String>,
        why: String,
    },
}

#[derive(Debug)]
struct Running {
    /// The device ID of the contact, [`scripts::key`] of an own agent or [`checks::key`]
    /// of a proposal.
    contact: String,
    program: Program,
    of: Option<String>,
    since: std::time::Instant,
    stop: Arc<tokio::sync::Notify>,
}

/// The run in progress for one contact, as its page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Now {
    pub program: Program,
    /// The thing of the draft it changes.
    pub of: Option<String>,
    pub secs: u64,
}

/// The run in progress and how the last ones ended, kept while the daemon runs.
#[derive(Debug)]
pub struct Writing {
    now: Mutex<Option<Running>>,
    last: Mutex<HashMap<String, Ended>>,
    limit: Mutex<Duration>,
}

impl Default for Writing {
    fn default() -> Self {
        Writing { now: Mutex::default(), last: Mutex::default(), limit: Mutex::new(LIMIT) }
    }
}

impl Writing {
    /// The contact and the program of the run in progress.
    pub fn running(&self) -> Option<(String, Program)> {
        self.now.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|r| (r.contact.clone(), r.program))
    }

    /// The run in progress for `contact`.
    pub fn now(&self, contact: &str) -> Option<Now> {
        let now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        now.as_ref().filter(|r| r.contact == contact).map(|r| Now {
            program: r.program,
            of: r.of.clone(),
            secs: r.since.elapsed().as_secs(),
        })
    }

    /// How the last run for `contact` ended, until the person acts on the draft.
    pub fn last(&self, contact: &str) -> Option<Ended> {
        self.last.lock().unwrap_or_else(|e| e.into_inner()).get(contact).cloned()
    }

    /// The person acted on the draft: the sentence about the last run goes.
    pub fn forget(&self, contact: &str) {
        self.last.lock().unwrap_or_else(|e| e.into_inner()).remove(contact);
    }

    /// For tests: the time limit of a run.
    #[doc(hidden)]
    pub fn set_limit(&self, limit: Duration) {
        *self.limit.lock().unwrap_or_else(|e| e.into_inner()) = limit;
    }
}

/// The program the person chose last, if Klopf still offers it.
pub fn choice(shared: &Shared) -> Option<Program> {
    shared.store.setting(CHOICE).ok().flatten().and_then(|c| Program::parse(&c))
}

/// The short names a new thing cannot have: those of the draft and of what the contact
/// approved.
fn taken(shared: &Shared, contact: &str) -> Result<BTreeSet<String>> {
    let mut names: BTreeSet<String> = work::known_tools(shared, contact)?.into_keys().collect();
    let draft = work::draft(shared, contact)?;
    names.extend(draft.tools.into_iter().map(|t| t.name));
    names.extend(draft.remove);
    Ok(names)
}

/// Starts a run for the contact's computer. `program` is the command the form named. `of`:
/// the thing of the draft it shall change; without one it writes new things.
/// `Err` is a sentence for the person; then nothing was started.
pub fn start(
    shared: &Arc<Shared>,
    c: &Contact,
    program: &str,
    words: &str,
    of: Option<&str>,
) -> Result<Result<(), String>> {
    let words = words.trim();
    // A click on a program chooses it, also before there are words: it is the first choice then.
    let offered = Program::parse(program).and_then(|p| writers::offered(shared).into_iter().find(|(o, _)| *o == p));
    if let Some((p, _)) = offered.as_ref().filter(|_| of.is_none()) {
        shared.store.set_setting(CHOICE, p.command())?;
    }
    if words.is_empty() {
        return Ok(Err(if of.is_some() { text::IMPROVE_NEEDS_WORDS } else { text::WRITE_NEEDS_WORDS }.into()));
    }
    if words.chars().count() > write::MAX_WORDS {
        return Ok(Err(text::WRITE_TOO_LONG.into()));
    }
    let Some(program) = Program::parse(program) else {
        return Ok(Err(text::WRITE_NO_SUCH_PROGRAM.into()));
    };
    let Some((_, path)) = offered else {
        return Ok(Err(text::write_not_found(program.shown())));
    };
    let mut taken = taken(shared, &c.device_id)?;
    let mut prompt = words.to_owned();
    if let Some(name) = of {
        // Only a thing an AI program wrote for this draft: what the contact's computer told
        // about an approved thing is the contact's text, and no program gets that.
        let d = work::draft(shared, &c.device_id)?;
        let Some(tool) = d.tools.iter().find(|t| t.name == name && d.written_by.contains_key(name)) else {
            return Ok(Err(text::IMPROVE_NOT_THERE.into()));
        };
        prompt = write::change_words(tool, d.texts.get(name).map(String::as_str), words);
        if prompt.len() > write::MAX_ANSWER {
            return Ok(Err(text::IMPROVE_TOO_LONG.into()));
        }
        taken.remove(name);
    }
    launch(shared, Start { key: c.device_id.clone(), program, path, words, prompt, of, job: Job::Things { taken } })
}

/// Starts a run that writes the script of the own agent `agent`, or changes `from`, the one
/// that `of` names. `Err` is a sentence for the person; then nothing was started.
pub fn start_script(
    shared: &Arc<Shared>,
    agent: &str,
    program: &str,
    words: &str,
    of: Option<&str>,
    from: Option<&scripts::Script>,
) -> Result<Result<(), String>> {
    let words = words.trim();
    let offered = Program::parse(program).and_then(|p| writers::offered(shared).into_iter().find(|(o, _)| *o == p));
    if let Some((p, _)) = offered.as_ref().filter(|_| of.is_none()) {
        shared.store.set_setting(CHOICE, p.command())?;
    }
    if words.is_empty() {
        return Ok(Err(if of.is_some() { text::IMPROVE_NEEDS_WORDS } else { text::WRITE_NEEDS_WORDS }.into()));
    }
    if words.chars().count() > write::MAX_WORDS {
        return Ok(Err(text::WRITE_TOO_LONG.into()));
    }
    let Some(program) = Program::parse(program) else {
        return Ok(Err(text::WRITE_NO_SUCH_PROGRAM.into()));
    };
    let Some((_, path)) = offered else {
        return Ok(Err(text::write_not_found(program.shown())));
    };
    let prompt = match from {
        Some(script) => write::change_script_words(script, words),
        None => words.to_owned(),
    };
    if prompt.len() > write::MAX_ANSWER {
        return Ok(Err(text::IMPROVE_TOO_LONG.into()));
    }
    let before = from.and_then(|s| s.by.as_ref()).map(|b| b.words.clone()).unwrap_or_default();
    let job = Job::Script { agent: agent.to_owned(), before };
    launch(shared, Start { key: scripts::key(agent), program, path, words, prompt, of, job })
}

/// Starts a run in which `program` reads a contact's proposal ([`checks::start`]).
pub(super) fn start_check(
    shared: &Arc<Shared>,
    contact: &str,
    seq: i64,
    program: &str,
    subject: Subject,
) -> Result<Result<(), String>> {
    let Some(program) = Program::parse(program) else {
        return Ok(Err(text::WRITE_NO_SUCH_PROGRAM.into()));
    };
    let Some((_, path)) = writers::offered(shared).into_iter().find(|(o, _)| *o == program) else {
        return Ok(Err(text::write_not_found(program.shown())));
    };
    let prompt = subject.text.clone();
    let job = Job::Check { contact: contact.to_owned(), seq, subject };
    launch(shared, Start { key: checks::key(contact, seq), program, path, words: "", prompt, of: None, job })
}

/// Starts a run in which `program` reads one sentence of "Ask Klopf" that the rules did not
/// understand ([`understand`]). It gets Klopf's rules and the sentence, and nothing else.
/// `seq` is the number of the turn that waits ([`chat::Talk::ask`]).
/// `Err` is a sentence for the person; then nothing was started.
pub fn start_understand(shared: &Arc<Shared>, program: Program, words: &str, seq: u64) -> Result<Result<(), String>> {
    if !understand::reads(program) {
        return Ok(Err(text::WRITE_NO_SUCH_PROGRAM.into()));
    }
    let Some((_, path)) = writers::offered(shared).into_iter().find(|(o, _)| *o == program) else {
        return Ok(Err(text::write_not_found(program.shown())));
    };
    let key = understand::KEY.to_owned();
    launch(
        shared,
        Start { key, program, path, words, prompt: words.to_owned(), of: None, job: Job::Understand { seq } },
    )
}

/// Starts a run in which `program` reads a sentence of "Ask Klopf" because it leads
/// ([`understand::LEAD`]). `prompt` is what the page made for it: what is open, the
/// contacts' names, the person's last sentences, and the sentence. `seq` is the number of
/// the turn that waits ([`chat::Talk::lead`]). `Err` is a sentence for the person; then
/// nothing was started.
pub fn start_lead(
    shared: &Arc<Shared>,
    program: Program,
    words: &str,
    prompt: String,
    seq: u64,
) -> Result<Result<(), String>> {
    if !understand::reads(program) {
        return Ok(Err(text::WRITE_NO_SUCH_PROGRAM.into()));
    }
    let Some((_, path)) = writers::offered(shared).into_iter().find(|(o, _)| *o == program) else {
        return Ok(Err(text::write_not_found(program.shown())));
    };
    let key = understand::KEY.to_owned();
    launch(shared, Start { key, program, path, words, prompt, of: None, job: Job::Lead { seq } })
}

/// What a run needs besides its place in the list of runs.
struct Start<'a> {
    key: String,
    program: Program,
    path: PathBuf,
    words: &'a str,
    prompt: String,
    of: Option<&'a str>,
    job: Job,
}

/// Starts the run unless another one is in progress.
fn launch(shared: &Arc<Shared>, start: Start) -> Result<Result<(), String>> {
    let Start { key, program, path, words, prompt, of, job } = start;
    let stop = Arc::new(tokio::sync::Notify::new());
    {
        let mut now = shared.writing.now.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(running) = now.as_ref() {
            if running.contact == understand::KEY {
                return Ok(Err(text::still_understanding(running.program.shown())));
            }
            if let Some(agent) = scripts::agent_of(&running.contact) {
                return Ok(Err(text::still_writing_script(running.program.shown(), agent)));
            }
            let check = checks::of_key(&running.contact).map(|(_, contact)| contact);
            let contact = shared.store.contact(check.unwrap_or(&running.contact))?;
            let who = contact.map(|c| c.display_name()).unwrap_or_default();
            let says = if check.is_some() { text::still_checking } else { text::still_writing };
            return Ok(Err(says(running.program.shown(), &who)));
        }
        *now = Some(Running {
            contact: key.clone(),
            program,
            of: of.map(str::to_owned),
            since: std::time::Instant::now(),
            stop: stop.clone(),
        });
    }
    // A sentence of the chat is read like the chat is kept: in memory. No record of the run,
    // and the program chosen to write stays the one it was.
    let seq = if job.reads() {
        0
    } else {
        let seq = match shared.store.start_write(&key, program.command()) {
            Ok(seq) => seq,
            Err(e) => {
                *shared.writing.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
                return Err(e);
            }
        };
        shared.store.set_setting(CHOICE, program.command())?;
        seq
    };
    shared.writing.forget(&key);
    if job.reads() {
        tracing::info!(program = program.command(), "a program starts to read a sentence");
    } else {
        tracing::info!(program = program.command(), contact = %key, "a program starts to write");
    }
    shared.bump();
    let run =
        Run { contact: key, program, path, words: words.to_owned(), prompt, of: of.map(str::to_owned), job, seq, stop };
    let shared = shared.clone();
    tokio::spawn(async move { run.go(shared).await });
    Ok(Ok(()))
}

/// "Stop": ends the run for `contact`. Returns false if none runs for it.
pub fn stop(shared: &Shared, contact: &str) -> bool {
    match shared.writing.now.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(running) if running.contact == contact => {
            running.stop.notify_one();
            true
        }
        _ => false,
    }
}

/// At the start of the daemon: a run the daemon before left open ended with it.
pub fn startup(shared: &Shared) -> Result<()> {
    let closed = shared.store.close_open_writes()?;
    if closed > 0 {
        tracing::info!(closed, "runs of a program that writes ended with the daemon before");
    }
    Ok(())
}

/// Forgets runs as old as the runs of commands are kept.
pub fn prune(shared: &Shared) -> Result<usize> {
    let before = (chrono::Utc::now() - chrono::Duration::days(runner::RUNS_KEPT_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    checks::prune(shared)?;
    shared.store.prune_writes(&before)
}

/// Where the newest run's errors are.
pub fn log_path(shared: &Shared) -> PathBuf {
    shared.data_dir.join(writers::DIR).join(LOG)
}

/// What a run writes.
enum Job {
    /// Things to do on a contact's computer. `taken` are the short names it must not use.
    Things { taken: BTreeSet<String> },
    /// The script of an own agent. `before` are the words of the one it changes.
    Script { agent: String, before: String },
    /// Nothing: it reads the proposal `seq` of a contact and says what stands out.
    Check { contact: String, seq: i64, subject: Subject },
    /// Nothing: it reads one sentence of "Ask Klopf" and names the view it asks for.
    Understand { seq: u64 },
    /// As [`Job::Understand`], because the program leads: for the turn numbered `seq`.
    Lead { seq: u64 },
}

impl Job {
    /// Klopf's rules for the program.
    fn rules(&self) -> String {
        match self {
            Job::Things { taken } => write::rules(taken),
            Job::Script { .. } => write::script_rules(),
            Job::Check { .. } => write::check_rules(),
            Job::Understand { .. } => understand::RULES.to_owned(),
            Job::Lead { .. } => understand::LEAD_RULES.to_owned(),
        }
    }

    /// A run that reads a sentence of "Ask Klopf": it is not recorded, and it is short.
    fn reads(&self) -> bool {
        matches!(self, Job::Understand { .. } | Job::Lead { .. })
    }
}

struct Run {
    /// As in [`Running`].
    contact: String,
    program: Program,
    path: PathBuf,
    /// The person's words.
    words: String,
    /// What the program gets: the words, or for a change the thing with them.
    prompt: String,
    /// The thing of the draft it changes.
    of: Option<String>,
    job: Job,
    seq: i64,
    stop: Arc<tokio::sync::Notify>,
}

/// How the program itself ended.
enum How {
    Exited(Option<i32>),
    NotStarted,
    /// Klopf did not start it, with the sentence that says why.
    NotUsed(String),
    Timeout,
    Stopped,
    /// The daemon stops: nothing is stored.
    Closed,
}

impl Run {
    async fn go(self, shared: Arc<Shared>) {
        let dir = shared.data_dir.join(writers::DIR).join(format!("run-{}", self.seq));
        let config = shared.data_dir.join(writers::DIR).join(format!("config-{}", self.seq));
        let (how, out) = self.program_run(&shared, &dir, &config).await;
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&config);
        if let Job::Lead { seq } = self.job {
            return self.led(&shared, seq, how, &out);
        }
        if let Job::Understand { seq } = self.job {
            return self.understood(&shared, seq, how, &out);
        }
        let shown = self.program.shown();
        let failed =
            |why: String| Ended::Failed { program: self.program, words: self.words.clone(), of: self.of.clone(), why };
        let (result, code, things, ended) = match how {
            How::Closed => {
                *shared.writing.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
                return;
            }
            How::NotStarted => (WriteResult::NotStarted, None, 0, failed(text::write_not_started(shown))),
            How::NotUsed(why) => (WriteResult::NotStarted, None, 0, failed(text::write_not_used(shown, &why))),
            How::Timeout => {
                let secs = shared.writing.limit.lock().unwrap_or_else(|e| e.into_inner()).as_secs();
                (WriteResult::Timeout, None, 0, failed(text::write_timeout(shown, secs)))
            }
            How::Stopped => (WriteResult::Stopped, None, 0, failed(text::write_stopped(shown))),
            How::Exited(code) if out.len() > write::MAX_ANSWER => {
                (WriteResult::BadAnswer, code, 0, failed(text::write_bad_answer(shown, write::TOO_LONG)))
            }
            How::Exited(Some(0)) => match self.keep(&shared, &out) {
                // Nothing to write is an answer: the run went well and brought no thing.
                Ok(Ok(Kept::Nothing(why))) => {
                    let (program, words, of) = (self.program, self.words.clone(), self.of.clone());
                    (WriteResult::Ok, Some(0), 0, Ended::Refused { program, words, of, why })
                }
                Ok(Ok(Kept::Things { count, changed })) => {
                    let ended = Ended::Wrote { program: self.program, things: count, changed };
                    (WriteResult::Ok, Some(0), count, ended)
                }
                Ok(Err(why)) => (WriteResult::BadAnswer, Some(0), 0, failed(text::write_bad_answer(shown, &why))),
                Err(e) => {
                    tracing::error!("keeping what a program wrote: {e:#}");
                    (WriteResult::BadAnswer, Some(0), 0, failed(text::INTERNAL.to_owned()))
                }
            },
            How::Exited(code) => {
                let line = runner::tail_of(&log_path(&shared), 1).unwrap_or_else(|| first_line(&out));
                let line: String = line.chars().take(LINE_SHOWN).collect();
                (WriteResult::Failed, code, 0, failed(text::write_failed(shown, code, &line)))
            }
        };
        tracing::info!(program = self.program.command(), result = result.as_str(), things, "a program ended writing");
        if let Err(e) = shared.store.finish_write(self.seq, result, code, things as u32) {
            tracing::error!("recording a run of a program that writes: {e:#}");
        }
        shared.writing.last.lock().unwrap_or_else(|e| e.into_inner()).insert(self.contact.clone(), ended);
        *shared.writing.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
        shared.bump();
    }

    /// How long this run may take: a sentence is read in less time than a thing is written.
    fn limit(&self, shared: &Shared) -> Duration {
        let limit = *shared.writing.limit.lock().unwrap_or_else(|e| e.into_inner());
        if self.job.reads() { limit.min(understand::LIMIT) } else { limit }
    }

    /// Why a run that read a sentence gave no answer Klopf can use, as a sentence for the
    /// person. `None`: Klopf is closing, and nothing is said.
    fn no_answer(&self, shared: &Shared, how: &How, out: &[u8]) -> Option<String> {
        let shown = self.program.shown();
        Some(match how {
            How::Closed => return None,
            How::NotStarted => text::chat_not_started(shown),
            How::NotUsed(why) => text::chat_not_used(shown, why),
            How::Timeout => text::chat_timeout(shown, self.limit(shared).as_secs()),
            How::Stopped => text::chat_stopped(shown),
            How::Exited(code) => {
                let line = runner::tail_of(&log_path(shared), 1).unwrap_or_else(|| first_line(out));
                let line: String = line.chars().take(LINE_SHOWN).collect();
                text::chat_failed(shown, *code, &line)
            }
        })
    }

    /// The end of a run that read a sentence because the program leads: its answer, read
    /// strictly, becomes what Klopf shows for the turn that waits. Where it gave none,
    /// Klopf's own rules read the sentence, and the turn says why. Nothing is recorded.
    fn led(&self, shared: &Shared, seq: u64, how: How, out: &[u8]) {
        let shown = self.program.shown();
        let free = || *shared.writing.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let answer = match &how {
            How::Exited(Some(0)) => understand::read_lead(out, &self.words).map_err(|why| {
                let why = match why {
                    understand::Invalid::TooLong => text::CHAT_ANSWER_TOO_LONG_LEAD,
                    understand::Invalid::NotOneLine => text::CHAT_ANSWER_NOT_ONE_LINE,
                    understand::Invalid::NotTheForm => text::CHAT_ANSWER_NOT_THE_FORM,
                    understand::Invalid::UnknownField => text::CHAT_ANSWER_UNKNOWN_FIELD,
                    understand::Invalid::UnknownView => text::CHAT_ANSWER_UNKNOWN_VIEW,
                };
                text::chat_bad_answer(shown, why)
            }),
            how => match self.no_answer(shared, how, out) {
                Some(why) => Err(why),
                None => return free(),
            },
        };
        let known = match understand::known(shared) {
            Ok(known) => known,
            Err(e) => {
                tracing::error!("reading the contacts for a sentence a program read: {e:#}");
                vec![]
            }
        };
        let read = answer.is_ok();
        let (verdict, failed) = match answer {
            Ok(understand::Led::Wish(intent, hint)) => {
                let wish = understand::Proposal::Wish(intent, hint);
                (chat::Verdict::Step(understand::step(&wish, &self.words, &known)), None)
            }
            Ok(understand::Led::Page(page)) => {
                let page = understand::Proposal::Page(page);
                (chat::Verdict::Step(understand::step(&page, &self.words, &known)), None)
            }
            Ok(understand::Led::Help(said)) => (chat::Verdict::Said(chat::Step::Help, said), None),
            Ok(understand::Led::Nothing(said)) => {
                (chat::Verdict::Said(chat::Step::NotUnderstood(chat::Reason::Unknown), said), None)
            }
            Ok(understand::Led::Order) => (chat::Verdict::Step(chat::Step::NotUnderstood(chat::Reason::Decides)), None),
            Ok(understand::Led::Continue) => (chat::Verdict::Rules, None),
            Err(why) => (chat::Verdict::Rules, Some(why)),
        };
        // The person may have gone on meanwhile: then the answer belongs to nothing.
        let kept = shared.chat.led(seq, self.program, verdict, &known, failed);
        tracing::info!(program = self.program.command(), read, kept, "a program that leads ended reading a sentence");
        free();
        shared.bump();
    }

    /// The end of a run that read a sentence: its answer, read strictly, becomes the step of
    /// the turn that waits for it. An answer that is none, a failure and "Stop" lead back to
    /// the choices Klopf offers by itself. Nothing is recorded.
    fn understood(&self, shared: &Shared, seq: u64, how: How, out: &[u8]) {
        let shown = self.program.shown();
        let free = || *shared.writing.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let answer = match how {
            How::Closed => return free(),
            How::NotStarted => Err(text::chat_not_started(shown)),
            How::NotUsed(why) => Err(text::chat_not_used(shown, &why)),
            How::Timeout => Err(text::chat_timeout(shown, self.limit(shared).as_secs())),
            How::Stopped => Err(text::chat_stopped(shown)),
            How::Exited(Some(0)) => understand::read_answer(out, &self.words).map_err(|why| {
                let why = match why {
                    understand::Invalid::TooLong => text::CHAT_ANSWER_TOO_LONG,
                    understand::Invalid::NotOneLine => text::CHAT_ANSWER_NOT_ONE_LINE,
                    understand::Invalid::NotTheForm => text::CHAT_ANSWER_NOT_THE_FORM,
                    understand::Invalid::UnknownField => text::CHAT_ANSWER_UNKNOWN_FIELD,
                    understand::Invalid::UnknownView => text::CHAT_ANSWER_UNKNOWN_VIEW,
                };
                text::chat_bad_answer(shown, why)
            }),
            How::Exited(code) => {
                let line = runner::tail_of(&log_path(shared), 1).unwrap_or_else(|| first_line(out));
                let line: String = line.chars().take(LINE_SHOWN).collect();
                Err(text::chat_failed(shown, code, &line))
            }
        };
        let read = answer.is_ok();
        let (step, failed) = match answer.and_then(|proposal| match understand::known(shared) {
            Ok(known) => Ok(understand::step(&proposal, &self.words, &known)),
            Err(e) => {
                tracing::error!("reading the contacts for a sentence a program read: {e:#}");
                Err(text::INTERNAL.to_owned())
            }
        }) {
            Ok(step) => (step, None),
            Err(why) => (chat::Step::NotUnderstood(chat::Reason::Unknown), Some(why)),
        };
        // The person may have gone on meanwhile: then the answer belongs to nothing.
        let kept = shared.chat.asked(seq, self.program, step, failed);
        tracing::info!(program = self.program.command(), read, kept, "a program ended reading a sentence");
        free();
        shared.bump();
    }

    /// Starts the program and waits for it. Returns how it ended and what it printed, at
    /// most one byte more than an answer may have.
    async fn program_run(&self, shared: &Shared, dir: &Path, config: &Path) -> (How, Vec<u8>) {
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(config);
        let log = match written::private_dir(dir).and_then(|()| open_log(shared)) {
            Ok(file) => runner::Log::into_file(Some(file)),
            Err(e) => {
                tracing::warn!("cannot prepare a run of a program that writes: {e:#}");
                return (How::NotStarted, vec![]);
            }
        };
        // The short names of now, so that a thing added to the draft since the form was
        // sent is not named twice.
        let rules = self.job.rules();
        // An opencode that is too old would run with all its tools: asked before each run.
        match writers::unusable(shared, self.program, &self.path, dir).await {
            Some(Said::TooOld(version)) => {
                let why = text::writer_too_old(self.program.shown(), &version, writers::OPENCODE_FROM);
                return (How::NotUsed(why), vec![]);
            }
            Some(_) => return (How::NotUsed(text::WRITER_NO_VERSION.to_owned()), vec![]),
            None => {}
        }
        // Only a run that reads a sentence names a model, and only one the program offers:
        // an opencode without it uses its own.
        let mut model = if self.job.reads() { understand::model(self.program) } else { None };
        if let Some(named) = model
            && !writers::offers_model(shared, self.program, &self.path, dir, named).await
        {
            model = None;
        }
        let start = self.program.start_with(&rules, &self.prompt, model);
        let mut cmd = tokio::process::Command::new(&self.path);
        if let Some(c) = &start.config {
            let written = written::private_dir(config).and_then(|()| Ok(std::fs::write(config.join(c.file), &c.text)?));
            if let Err(e) = written {
                tracing::warn!("cannot write the configuration of a program that writes: {e:#}");
                return (How::NotStarted, vec![]);
            }
            cmd.env(c.var, config);
        }
        cmd.args(&start.args)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // The daemon's own environment stays, as for an agent's command: it holds the
        // person's `PATH` and `HOME`, which the program needs for its login.
        cmd.envs(start.env.iter().copied());
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                tracing::warn!(program = %self.path.display(), "could not be started: {e}");
                return (How::NotStarted, vec![]);
            }
        };
        if let Some(mut stdin) = child.stdin.take() {
            let input = start.stdin;
            tokio::spawn(async move {
                let _ = stdin.write_all(&input).await;
                let _ = stdin.shutdown().await;
            });
        }
        let printed = child.stdout.take().map(|stdout| {
            tokio::spawn(async move {
                let mut out = Vec::new();
                // Past the limit the pipe closes, so a program that prints more ends too.
                let _ = stdout.take(write::MAX_ANSWER as u64 + 1).read_to_end(&mut out).await;
                out
            })
        });
        let errors = child.stderr.take().map(|stderr| runner::copy_output(stderr, log));
        let limit = self.limit(shared);
        let endpoint = shared.endpoint.clone();
        let how = tokio::select! {
            ended = tokio::time::timeout(limit, child.wait()) => match ended {
                Ok(Ok(status)) => How::Exited(status.code()),
                Ok(Err(e)) => {
                    tracing::warn!("waiting for a program that writes: {e}");
                    How::Exited(None)
                }
                Err(_) => {
                    runner::end(&mut child).await;
                    How::Timeout
                }
            },
            _ = self.stop.notified() => {
                runner::end(&mut child).await;
                How::Stopped
            }
            _ = endpoint.closed() => {
                runner::end(&mut child).await;
                How::Closed
            }
        };
        let mut out = Vec::new();
        if let Some(printed) = printed {
            let abort = printed.abort_handle();
            match tokio::time::timeout(runner::OUTPUT_GRACE, printed).await {
                Ok(Ok(bytes)) => out = bytes,
                _ => abort.abort(),
            }
        }
        if let Some(errors) = errors {
            let abort = errors.abort_handle();
            if tokio::time::timeout(runner::OUTPUT_GRACE, errors).await.is_err() {
                abort.abort();
            }
        }
        (how, out)
    }

    /// Checks the answer and puts its things into the draft. `Err` is why it did not fit.
    fn keep(&self, shared: &Shared, out: &[u8]) -> Result<Result<Kept, String>> {
        if let Job::Script { agent, before } = &self.job {
            return self.keep_script(shared, agent, before, out);
        }
        if let Job::Check { contact, seq, subject } = &self.job {
            let (does, findings) = match write::read_check(out, subject) {
                Ok(said) => said,
                Err(why) => return Ok(Err(why)),
            };
            let count = findings.len();
            let program = self.program.command().to_owned();
            let checked = Checked { sha256: subject.sha256(), program, does, findings };
            if !checks::keep(shared, contact, *seq, &checked)? {
                return Ok(Err(text::CHECK_GONE.into()));
            }
            return Ok(Ok(Kept::Things { count, changed: None }));
        }
        // The contact may be gone since the run started.
        if shared.store.contact(&self.contact)?.is_none() {
            return Ok(Err("The contact is gone.".into()));
        }
        let mut draft = work::draft(shared, &self.contact)?;
        let mut taken = taken(shared, &self.contact)?;
        if let Some(of) = &self.of {
            // The person may have taken it out of the draft meanwhile.
            if !draft.tools.iter().any(|t| &t.name == of) {
                return Ok(Err(text::IMPROVE_NOT_THERE.into()));
            }
            taken.remove(of);
        }
        let mut things = match write::read_answer(out, &taken) {
            Ok(a) if a.things.is_empty() => return Ok(Ok(Kept::Nothing(a.why))),
            Ok(a) => a.things,
            Err(why) => return Ok(Err(why)),
        };
        if let Some(of) = &self.of {
            if things.len() > 1 {
                return Ok(Err(text::IMPROVE_ONE_THING.into()));
            }
            return Ok(Ok(self.replace(shared, &mut draft, of, things.remove(0))?));
        }
        let count = things.len();
        for thing in things {
            let name = thing.tool.name.clone();
            if let Some(program) = thing.program {
                draft.texts.insert(name.clone(), program);
            }
            draft.written_by.insert(
                name.clone(),
                WrittenBy {
                    program: self.program.command().to_owned(),
                    words: self.words.clone(),
                    note: thing.note,
                    changed: false,
                },
            );
            draft.tools.push(thing.tool);
            work::cover(shared, &self.contact, &mut draft, &name, &self.words)?;
        }
        work::save_draft(shared, &self.contact, &draft)?;
        Ok(Ok(Kept::Things { count, changed: None }))
    }

    /// Checks the answer and makes its script the agent's draft.
    fn keep_script(&self, shared: &Shared, agent: &str, before: &str, out: &[u8]) -> Result<Result<Kept, String>> {
        // The agent may be gone since the run started.
        if shared.store.agent(agent)?.is_none() {
            return Ok(Err(text::NO_SUCH_AGENT.into()));
        }
        let answer = match write::read_script(out) {
            Ok(a) => a,
            Err(why) => return Ok(Err(why)),
        };
        let Some((mut script, note)) = answer.script else { return Ok(Ok(Kept::Nothing(answer.why))) };
        script.by = Some(WrittenBy {
            program: self.program.command().to_owned(),
            words: text::words_then(before, &self.words),
            note,
            changed: false,
        });
        scripts::save_draft(shared, agent, &script)?;
        Ok(Ok(Kept::Things { count: 1, changed: self.of.clone() }))
    }

    /// Puts the changed thing where the old one `of` stands in the draft. It keeps its short
    /// name, whatever the program called it: the task of the draft names it.
    fn replace(&self, shared: &Shared, draft: &mut work::Draft, of: &str, thing: write::Thing) -> Result<Kept> {
        let mut tool = thing.tool;
        tool.name = of.to_owned();
        if tool.source.is_some() {
            tool.source = Some(written::source(of));
        }
        match thing.program {
            Some(program) => draft.texts.insert(of.to_owned(), program),
            None => draft.texts.remove(of),
        };
        let before = draft.written_by.get(of).map(|m| m.words.clone()).unwrap_or_default();
        draft.written_by.insert(
            of.to_owned(),
            WrittenBy {
                program: self.program.command().to_owned(),
                words: text::words_then(&before, &self.words),
                note: thing.note,
                changed: false,
            },
        );
        for part in [&mut draft.task, &mut draft.change].into_iter().flatten() {
            for op in part.ops.iter_mut().filter(|o| o.tool == of) {
                op.fix.retain(|k, _| tool.params.contains_key(k));
            }
        }
        if let Some(at) = draft.tools.iter_mut().find(|t| t.name == of) {
            *at = tool;
        }
        work::cover(shared, &self.contact, draft, of, &self.words)?;
        work::save_draft(shared, &self.contact, draft)?;
        Ok(Kept::Things { count: 1, changed: Some(of.to_owned()) })
    }
}

/// What came of an answer that fits the form.
enum Kept {
    Things {
        count: usize,
        changed: Option<String>,
    },
    /// It wrote nothing, and why.
    Nothing(String),
}

/// Opens `write/last.log` for a new run: it holds the errors of the newest run only.
fn open_log(shared: &Shared) -> Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    written::private_dir(&shared.data_dir.join(writers::DIR))?;
    Ok(std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(log_path(shared))?)
}

/// The first line of what a program printed that is not empty, with control characters
/// made visible.
fn first_line(out: &[u8]) -> String {
    String::from_utf8_lossy(out)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() })
        .collect()
}

/// For tests: whether no program writes right now.
#[doc(hidden)]
pub fn idle(shared: &Shared) -> bool {
    shared.writing.running().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_of_an_error_is_plain() {
        assert_eq!(
            first_line(b"\n  \nNot logged in \xc2\xb7 Please run /login\nmore\n"),
            "Not logged in · Please run /login"
        );
        assert_eq!(first_line(b"\x1b[31mred\x1b[0m\n"), "\\u{1b}[31mred\\u{1b}[0m");
        assert_eq!(first_line(b""), "");
    }

    #[test]
    fn a_start_names_every_switch() {
        let claude = Program::Claude.start("RULES", "show the uptime");
        assert_eq!(
            claude.args,
            [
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
                "RULES",
                "--no-session-persistence",
                "--output-format",
                "text"
            ]
        );
        assert_eq!(claude.stdin, b"The request:\n\nshow the uptime\n");
        assert_eq!(claude.env, [("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")]);
        assert_eq!(claude.config, None);

        let codex = Program::Codex.start("RULES", "show the uptime");
        assert_eq!(
            codex.args,
            [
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
                "-"
            ]
        );
        assert_eq!(codex.stdin, b"RULES\nThe request:\n\nshow the uptime\n");
        assert!(codex.env.is_empty() && codex.config.is_none());

        // opencode: one message, nothing on standard input, and a configuration of
        // Klopf's own in which its agent and everyone else may do nothing.
        let opencode = Program::Opencode.start("RULES", "show the uptime");
        assert_eq!(
            opencode.args,
            ["run", "--standalone", "--agent", "klopf-write", "--archived", "RULES\nThe request:\n\nshow the uptime\n"]
        );
        assert!(opencode.stdin.is_empty());
        assert_eq!(opencode.env, [("OPENCODE_DISABLE_PROJECT_CONFIG", "1"), ("OPENCODE_DISABLE_CLAUDE_CODE", "1")]);
        let config = opencode.config.unwrap();
        assert_eq!((config.var, config.file), ("OPENCODE_CONFIG_DIR", "opencode.json"));
        let json: serde_json::Value = serde_json::from_str(&config.text).unwrap();
        let deny = |action: &str| serde_json::json!({ "action": action, "resource": "*", "effect": "deny" });
        assert_eq!(
            json,
            serde_json::json!({
                "agents": { "klopf-write": { "mode": "primary", "steps": 1, "permissions": [deny("*")] } },
                "policies": [deny("tool.use"), deny("mcp.use"), deny("skill.use"), deny("plugin.use")],
            })
        );
        // Klopf's rules begin the message: no words of the person make it an option.
        let rules = write::rules(&BTreeSet::new());
        assert!(!rules.starts_with('-') && !rules.starts_with('/'));

        // The person's words never begin the input, whatever they start with.
        assert!(Program::Claude.start("R", "/login").stdin.starts_with(b"The request:"));
        assert!(Program::Claude.checked() && Program::Opencode.checked() && !Program::Codex.checked());
        assert_eq!(Program::parse("codex"), Some(Program::Codex));
        assert_eq!(Program::parse("vim"), None);
    }
}
