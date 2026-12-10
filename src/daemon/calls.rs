//! Calls of operations on the customer's side (SPEC-TASKS, "A call and its answer"): the
//! check, the run without a shell and the answer.
//!
//! A program is started directly, as an absolute path with its arguments, in the agent's own
//! folder `tasks/<agent>/` of the data directory, with an environment that holds only
//! `PATH`, `LANG`, `HOME` and `KLOPF_AGENT`. A value from a call reaches it only after its type
//! check: as one whole argument, or, for `text`, on standard input. It leads its own process
//! group, so the time limit ends it with everything it started.

use std::{collections::BTreeMap, path::PathBuf, process::Stdio, sync::Arc, time::Duration};

use anyhow::Result;
use chrono::{DateTime, Utc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::Shared;
use crate::{
    proto::msg::new_id,
    store::CallSlot,
    tasks::{
        call::{self, CallAnswer, Op, code},
        toolbox::HELP,
    },
};

/// The environment of every program.
pub const ENV_PATH: &str = "/usr/bin:/bin";
pub const ENV_LANG: &str = "C.UTF-8";
pub const ENV_AGENT: &str = "KLOPF_AGENT";
/// A call's deadline unless the dispatcher sets another, and the longest it may set.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(15 * 60);
pub const MAX_DEADLINE: Duration = Duration::from_secs(24 * 3600);
/// How much of standard error goes into the log.
const MAX_STDERR: usize = 16_384;
/// How long the output may still arrive after the program ended.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// A call request as it arrived.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub contact: &'a str,
    /// Our agent it is addressed to: a task, or `diagnose`.
    pub agent: &'a str,
    pub request_id: &'a str,
    /// The caller's agent, which gets the answer.
    pub from_agent: &'a str,
    pub deadline: DateTime<Utc>,
    pub text: &'a str,
}

/// The folder a task's programs run in.
pub fn work_dir(shared: &Shared, agent: &str) -> PathBuf {
    shared.data_dir.join("tasks").join(agent)
}

/// Answers a call: the stored answer for a known request, a refusal, or the answer of a
/// run. `None` if its program runs now: the answer follows from that run.
pub async fn call(shared: &Shared, r: &Request<'_>, ops: &[Op]) -> Result<Option<CallAnswer>> {
    match shared.store.call_slot(r.contact, r.agent, r.request_id)? {
        CallSlot::Answered(a) => {
            return Ok(Some(CallAnswer::of(&a).unwrap_or_else(|| CallAnswer::refused(code::FAILED))));
        }
        CallSlot::Running => return Ok(None),
        CallSlot::New => {}
    }
    let refuse = |op: &str, a: CallAnswer| -> Result<Option<CallAnswer>> {
        if shared.store.answer_call(r.contact, r.agent, r.request_id, r.from_agent, op, &a.text())? {
            tracing::info!(
                agent = r.agent,
                op,
                error = a.error.as_deref().unwrap_or("-"),
                "call answered without a run"
            );
            Ok(Some(a))
        } else {
            // Two copies at once: the other one answers.
            Ok(None)
        }
    };
    let parsed = match call::parse(r.text) {
        Ok(c) => c,
        Err(a) => return refuse("", *a),
    };
    if r.deadline <= Utc::now() {
        return refuse(&parsed.op, CallAnswer::of_op(&parsed.op, code::EXPIRED));
    }
    if parsed.op == HELP {
        return refuse(HELP, call::help(ops));
    }
    let (op, values) = match call::check(ops, &parsed) {
        Ok(found) => found,
        Err(a) => return refuse(&parsed.op, *a),
    };
    let name = op.name().to_owned();
    // Only the approved version of a program runs.
    let program = match &op.tool.sha256 {
        Some(sha) => match super::tasks::program_path(shared, r.contact, sha)? {
            Ok(p) => Some(p),
            Err(why) => {
                tracing::warn!(agent = r.agent, op = %name, "{why}");
                return refuse(&name, CallAnswer::of_op(&name, code::TOOL_CHANGED));
            }
        },
        None => None,
    };
    // One call at a time per agent; the deadline counts until it starts.
    let lock = shared.call_locks.get(r.agent);
    let _one_at_a_time = lock.lock().await;
    if r.deadline <= Utc::now() {
        return refuse(&name, CallAnswer::of_op(&name, code::EXPIRED));
    }
    match shared.store.start_call(r.contact, r.agent, r.request_id, r.from_agent, &name, shared.store.limit()?)? {
        None => return Ok(None),
        Some(false) => return refuse(&name, CallAnswer::of_op(&name, code::RATE_LIMITED)),
        Some(true) => {}
    }
    tracing::info!(agent = r.agent, op = %name, "call runs");
    let answer = run(shared, r.agent, op, &values, program).await;
    tracing::info!(agent = r.agent, op = %name, ok = answer.ok, error = answer.error.as_deref().unwrap_or("-"), "call answered");
    shared.store.finish_call(r.contact, r.agent, r.request_id, &answer.text())?;
    Ok(Some(answer))
}

/// Runs one checked operation and makes its answer.
async fn run(
    shared: &Shared,
    agent: &str,
    op: &Op,
    values: &BTreeMap<String, String>,
    program: Option<PathBuf>,
) -> CallAnswer {
    let name = op.name();
    let failed = || CallAnswer::ran(name, None, String::new(), false);
    let program = program.map(|p| p.to_string_lossy().into_owned());
    let Some(argv) = op.tool.argv(program.as_deref(), values) else {
        tracing::warn!(agent, op = name, "a value of the call is missing");
        return failed();
    };
    let dir = work_dir(shared, agent);
    if let Err(e) = make_dir(&dir) {
        tracing::warn!(agent, "cannot create {}: {e}", dir.display());
        return failed();
    }
    let input = call::stdin_of(&op.tool, values).map(str::to_owned);
    let mut cmd = tokio::process::Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .current_dir(&dir)
        .env_clear()
        .env("PATH", ENV_PATH)
        .env("LANG", ENV_LANG)
        .env("HOME", &dir)
        .env(ENV_AGENT, agent)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(agent, op = name, "{} could not be started: {e}", argv[0]);
            return failed();
        }
    };
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        tokio::spawn(async move {
            // A program that does not read its input ends the pipe; that is its business.
            let _ = stdin.write_all(text.as_bytes()).await;
        });
    }
    let max = op.tool.max_output() as usize;
    let stdout = child.stdout.take().map(|out| tokio::spawn(read_capped(out, max)));
    let stderr = child.stderr.take().map(|err| tokio::spawn(read_capped(err, MAX_STDERR)));
    let limit = Duration::from_secs(op.tool.timeout() as u64);
    let endpoint = shared.endpoint.clone();
    let ended = tokio::select! {
        r = tokio::time::timeout(limit, child.wait()) => match r {
            Ok(Ok(status)) => Ok(status.code()),
            Ok(Err(e)) => {
                tracing::warn!(agent, op = name, "waiting for the program: {e}");
                Ok(None)
            }
            Err(_) => {
                super::runner::end(&mut child).await;
                Err(code::TIMEOUT)
            }
        },
        _ = endpoint.closed() => {
            super::runner::end(&mut child).await;
            Err(code::INTERRUPTED)
        }
    };
    let collect = |h: Option<tokio::task::JoinHandle<(Vec<u8>, bool)>>| async move {
        let h = h?;
        let abort = h.abort_handle();
        match tokio::time::timeout(OUTPUT_GRACE, h).await {
            Ok(Ok(out)) => Some(out),
            _ => {
                abort.abort();
                None
            }
        }
    };
    let (out, truncated) = collect(stdout).await.unwrap_or_default();
    if let Some((err, cut)) = collect(stderr).await.filter(|(e, _)| !e.is_empty()) {
        let cut = if cut { " (cut)" } else { "" };
        tracing::info!(agent, op = name, "standard error{cut}: {}", String::from_utf8_lossy(&err).trim_end());
    }
    match ended {
        Ok(exit) => CallAnswer::ran(name, exit, String::from_utf8_lossy(&out).into_owned(), truncated),
        Err(e) => CallAnswer::of_op(name, e),
    }
}

/// Reads all of a pipe and keeps the first `max` bytes. Returns them and whether there was
/// more.
async fn read_capped(mut pipe: impl tokio::io::AsyncRead + Unpin, max: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut more = false;
    let mut buf = [0u8; 8192];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = max.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
                more |= n > room;
            }
        }
    }
    (kept, more)
}

fn make_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Queues the answer to a call as a reply from `agent`.
pub fn reply(shared: &Shared, contact: &str, agent: &str, to: &str, reply_to: &str, a: &CallAnswer) -> Result<()> {
    let deadline = (Utc::now() + chrono::Duration::hours(24)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    shared.store.queue_message(&new_id(), contact, agent, to, &a.text(), Some(reply_to), &deadline)?;
    shared.bump();
    shared.wake_outbox();
    Ok(())
}

/// At the start of the daemon: a call whose program was running when it stopped is answered
/// `interrupted`. It does not run again by itself.
pub fn startup(shared: &Shared) -> Result<()> {
    for c in shared.store.interrupt_calls(|op| CallAnswer::of_op(op, code::INTERRUPTED).text())? {
        tracing::info!(agent = %c.agent, op = %c.op, "call interrupted by the stop of the daemon");
        let answer = CallAnswer::of_op(&c.op, code::INTERRUPTED);
        reply(shared, &c.contact, &c.agent, &c.from_agent, &c.request_id, &answer)?;
    }
    Ok(())
}

/// The operations an agent Klopf runs offers to a contact: the diagnosis (T3) and tasks
/// (T4). `None`: this agent takes no calls from this contact.
pub fn operations(_shared: &Shared, _contact: &str, _agent: &str) -> Result<Option<Vec<Op>>> {
    Ok(None)
}

/// A message to an agent Klopf runs, other than `tasks`: a call. It runs in the background
/// and the answer goes back as a reply.
pub fn receive(shared: &Shared, contact: &str, req: &crate::proto::msg::Request, text: &str, deadline: DateTime<Utc>) {
    let Some(me) = shared.me.upgrade() else { return };
    let (contact, agent, id, from, text) =
        (contact.to_owned(), req.to.clone(), req.id.clone(), req.from.clone(), text.to_owned());
    tokio::spawn(async move {
        let outcome = async {
            let Some(ops) = operations(&me, &contact, &agent)? else { return Ok(()) };
            let r =
                Request { contact: &contact, agent: &agent, request_id: &id, from_agent: &from, deadline, text: &text };
            if let Some(a) = call(&me, &r, &ops).await? {
                reply(&me, &contact, &agent, &from, &id, &a)?;
            }
            anyhow::Ok(())
        };
        if let Err(e) = outcome.await {
            tracing::error!(agent = %agent, "a call: {e:#}");
        }
    });
}

/// For tests: the call of `ops` as if it arrived now from `from` at `agent`.
#[doc(hidden)]
pub async fn call_now(
    shared: &Arc<Shared>,
    contact: &str,
    agent: &str,
    request_id: &str,
    text: &str,
    ops: &[Op],
    deadline: DateTime<Utc>,
) -> Result<Option<CallAnswer>> {
    let r = Request { contact, agent, request_id, from_agent: "dev", deadline, text };
    call(shared, &r, ops).await
}
