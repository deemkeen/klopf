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

/// The same folder, once a program of the task has run and while it is there.
pub fn work_dir_here(shared: &Shared, agent: &str) -> Option<PathBuf> {
    // A link in its place leads elsewhere.
    Some(work_dir(shared, agent)).filter(|d| d.symlink_metadata().is_ok_and(|m| m.is_dir()))
}

/// What an agent offers a contact: its operations, or a refusal of every call, such as
/// `locked`.
#[derive(Debug, Clone)]
pub enum Offer {
    Ops(Vec<Op>),
    /// A task under "ask me each time": a `change` or `delete` call waits for the person.
    Ask(Vec<Op>),
    Refused(&'static str),
}

/// Answers a call: the stored answer for a known request, a refusal, or the answer of a
/// run. `None` if its program runs now: the answer follows from that run.
pub async fn call(shared: &Shared, r: &Request<'_>, offer: &Offer) -> Result<Option<CallAnswer>> {
    match shared.store.call_slot(r.contact, r.agent, r.request_id)? {
        CallSlot::Answered(a) => {
            return Ok(Some(CallAnswer::of(&a).unwrap_or_else(|| CallAnswer::refused(code::FAILED))));
        }
        CallSlot::Running => return Ok(None),
        CallSlot::New => {}
    }
    let refuse = |op: &str, a: CallAnswer| -> Result<Option<CallAnswer>> {
        if shared.store.answer_call(r.contact, r.agent, r.request_id, r.from_agent, op, &a.text())? {
            // The timeline names it with the tool and fixed values of then.
            let ops = match offer {
                Offer::Ops(ops) | Offer::Ask(ops) => ops.as_slice(),
                Offer::Refused(_) => &[],
            };
            if let Some(o) = ops.iter().find(|o| o.name() == op) {
                let fixed = serde_json::to_string(&o.fixed)?;
                shared.store.set_call_tool(r.contact, r.agent, r.request_id, &fixed, &o.tool)?;
            }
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
    let (ops, ask) = match offer {
        Offer::Ops(ops) => (ops.as_slice(), false),
        Offer::Ask(ops) => (ops.as_slice(), true),
        Offer::Refused(code) => return refuse(&parsed.op, CallAnswer::of_op(&parsed.op, code)),
    };
    if parsed.op == HELP {
        return refuse(HELP, call::help(ops));
    }
    let (op, values) = match call::check(ops, &parsed) {
        Ok(found) => found,
        Err(a) => return refuse(&parsed.op, *a),
    };
    let name = op.name().to_owned();
    // Only the approved version of a program runs: refused here at once if the stored copy
    // changed, and checked again right before it starts.
    if let Some(sha) = &op.tool.sha256
        && let Err(why) = super::tasks::program_path(shared, r.contact, sha)?
    {
        tracing::warn!(agent = r.agent, op = %name, "{why}");
        return refuse(&name, CallAnswer::of_op(&name, code::TOOL_CHANGED));
    }
    let params_json = serde_json::to_string(&values)?;
    if ask && op.tool.kind != crate::tasks::toolbox::Kind::Read {
        let deadline = r.deadline.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let sha = op.tool.sha256.as_deref();
        let waits = shared.store.wait_call(
            r.contact,
            r.agent,
            r.request_id,
            r.from_agent,
            &name,
            &params_json,
            sha,
            &deadline,
        )?;
        if let Some(approval) = waits {
            tracing::info!(agent = r.agent, op = %name, approval, "call waits for the person");
            shared.bump();
            let from = shared.store.contact(r.contact)?.map(|c| c.display_name()).unwrap_or_default();
            super::notices::notify(shared, super::notices::Cause::CallWaits { from });
        }
        return Ok(None);
    }
    execute(shared, r, op, &values, false).await
}

/// Starts a checked call: one at a time per agent, within its deadline and the limit. Runs
/// it and stores the answer. `waited`: the call waited for the person, and its row exists.
async fn execute(
    shared: &Shared,
    r: &Request<'_>,
    op: &Op,
    values: &BTreeMap<String, String>,
    waited: bool,
) -> Result<Option<CallAnswer>> {
    let name = op.name().to_owned();
    let refuse = |a: CallAnswer| -> Result<Option<CallAnswer>> {
        if waited {
            shared.store.finish_call(r.contact, r.agent, r.request_id, &a.text())?;
            return Ok(Some(a));
        }
        if !shared.store.answer_call(r.contact, r.agent, r.request_id, r.from_agent, &name, &a.text())? {
            return Ok(None);
        }
        shared.store.set_call_tool(r.contact, r.agent, r.request_id, &serde_json::to_string(values)?, &op.tool)?;
        Ok(Some(a))
    };
    // One call at a time per agent; the deadline counts until it starts.
    let lock = shared.call_locks.get(r.agent);
    let _one_at_a_time = lock.lock().await;
    if r.deadline <= Utc::now() {
        return refuse(CallAnswer::of_op(&name, code::EXPIRED));
    }
    // The wait for the call before it may have been long: what the person decided meanwhile
    // (a lock, an end, a smaller diagnosis, a new version) holds for this one too.
    match operations(shared, r.contact, r.agent)? {
        Some(Offer::Refused(code)) => return refuse(CallAnswer::of_op(&name, code)),
        Some(Offer::Ops(now) | Offer::Ask(now)) => match now.iter().find(|o| o.name() == name) {
            None => return refuse(CallAnswer::of_op(&name, code::UNKNOWN_OP)),
            Some(o) if o.changed || o.tool != op.tool || o.fixed != op.fixed => {
                return refuse(CallAnswer::of_op(&name, code::TOOL_CHANGED));
            }
            Some(_) => {}
        },
        None => {}
    }
    // The stored copy is checked against its SHA-256 right before every run.
    let program = match &op.tool.sha256 {
        Some(sha) => match super::tasks::program_path(shared, r.contact, sha)? {
            Ok(p) => Some(p),
            Err(why) => {
                tracing::warn!(agent = r.agent, op = %name, "{why}");
                return refuse(CallAnswer::of_op(&name, code::TOOL_CHANGED));
            }
        },
        None => None,
    };
    match shared.store.start_call(r.contact, r.agent, r.request_id, r.from_agent, &name, shared.store.limit()?)? {
        None => return Ok(None),
        Some(false) => return refuse(CallAnswer::of_op(&name, code::RATE_LIMITED)),
        Some(true) => {}
    }
    let params_json = serde_json::to_string(values)?;
    shared.store.set_call_details(r.contact, r.agent, r.request_id, &params_json, &op.tool)?;
    tracing::info!(agent = r.agent, op = %name, "call runs");
    let answer = run(shared, r.contact, r.agent, op, values, program).await;
    tracing::info!(agent = r.agent, op = %name, ok = answer.ok, error = answer.error.as_deref().unwrap_or("-"), "call answered");
    shared.store.finish_call(r.contact, r.agent, r.request_id, &answer.text())?;
    Ok(Some(answer))
}

/// Runs one checked operation and makes its answer.
async fn run(
    shared: &Shared,
    contact: &str,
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
    let mut locks = shared.lock_seq.subscribe();
    let locked = async {
        loop {
            if locks.changed().await.is_err() {
                return std::future::pending::<()>().await;
            }
            // Locked, no longer verified, blocked or removed: nothing of theirs runs on.
            let contact_locked = shared
                .store
                .contact(contact)
                .ok()
                .flatten()
                .is_none_or(|c| c.locked || !c.verified || c.state != crate::store::ContactState::Accepted);
            let task_stopped =
                shared.store.task(agent).ok().flatten().is_some_and(|t| t.state != crate::store::TaskState::Active);
            if contact_locked || task_stopped {
                return;
            }
        }
    };
    let ended = tokio::select! {
        r = tokio::time::timeout(limit, child.wait()) => match r {
            // Killed by a signal: 128 + the signal, as a shell says it. It ran.
            Ok(Ok(status)) => Ok(status.code().or_else(|| signal_of(&status).map(|s| 128 + s))),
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
        () = locked => {
            super::runner::end(&mut child).await;
            let ended = shared.store.task(agent).ok().flatten().is_some_and(|t| t.state == crate::store::TaskState::Ended);
            Err(if ended { code::ENDED } else { code::LOCKED })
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
        // It started: what it wrote so far goes along, and says that it ran.
        Err(e) => CallAnswer {
            output: Some(String::from_utf8_lossy(&out).into_owned()),
            truncated: Some(truncated),
            ..CallAnswer::of_op(name, e)
        },
    }
}

#[cfg(unix)]
fn signal_of(status: &std::process::ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(status)
}

#[cfg(not(unix))]
fn signal_of(_: &std::process::ExitStatus) -> Option<i32> {
    None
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
    // One message carries at most MAX_TEXT bytes; the timeline here keeps the whole output.
    let text = a.fitted(super::messages::MAX_TEXT).text();
    shared.store.queue_message(&new_id(), contact, agent, to, &text, Some(reply_to), &deadline)?;
    shared.bump();
    shared.wake_outbox();
    Ok(())
}

/// At the start of the daemon: a call whose program was running when it stopped is answered
/// `interrupted`. It does not run again by itself.
pub fn startup(shared: &Shared) -> Result<()> {
    // A program that was running started: its answer says so, though its output is lost.
    let interrupted = |op: &str, started: bool| CallAnswer {
        output: started.then(String::new),
        ..CallAnswer::of_op(op, code::INTERRUPTED)
    };
    for (c, started) in shared.store.interrupt_calls(|op, started| interrupted(op, started).text())? {
        tracing::info!(agent = %c.agent, op = %c.op, started, "call interrupted by the stop of the daemon");
        reply(shared, &c.contact, &c.agent, &c.from_agent, &c.request_id, &interrupted(&c.op, started))?;
    }
    Ok(())
}

/// What an agent Klopf runs offers to a contact: the diagnosis, later tasks. `None`: this
/// agent takes no calls from this contact.
pub fn operations(shared: &Shared, contact: &str, agent: &str) -> Result<Option<Offer>> {
    if agent != crate::tasks::DIAGNOSE_AGENT {
        let Some(task) = shared.store.task(agent)?.filter(|t| t.contact == contact) else { return Ok(None) };
        if let Some(code) = super::task_agents::refusal(shared, &task)? {
            return Ok(Some(Offer::Refused(code)));
        }
        let ops = super::task_agents::ops_of(shared, &task)?;
        return Ok(Some(if task.ask_each_time { Offer::Ask(ops) } else { Offer::Ops(ops) }));
    }
    // As for tasks: a contact no longer verified is locked until it is verified again; one
    // blocked or no longer linked gets nothing.
    if shared
        .store
        .contact(contact)?
        .is_none_or(|c| c.locked || !c.verified || c.state != crate::store::ContactState::Accepted)
    {
        return Ok(Some(Offer::Refused(code::LOCKED)));
    }
    Ok(Some(Offer::Ops(super::diagnosis::operations(shared, contact)?)))
}

/// The person decides a call that waits. Allowed, it runs in the background with what the
/// task offers now, and the answer goes back as a reply; refused, it answers
/// `refused_by_customer`. Returns false if it does not wait (anymore).
pub fn decide(shared: &Shared, approval: i64, allow: bool) -> Result<bool> {
    let Some(w) = shared.store.waiting_call(approval)? else { return Ok(false) };
    if !shared.store.decide_call(approval, allow)? {
        return Ok(false);
    }
    if !allow {
        let a = CallAnswer::of_op(&w.op, code::REFUSED_BY_CUSTOMER);
        shared.store.finish_call(&w.contact, &w.agent, &w.request_id, &a.text())?;
        return reply(shared, &w.contact, &w.agent, &w.from_agent, &w.request_id, &a).map(|()| true);
    }
    let Some(me) = shared.me.upgrade() else { return Ok(true) };
    tokio::spawn(async move {
        if let Err(e) = run_allowed(&me, &w).await {
            tracing::error!(agent = %w.agent, "a call allowed: {e:#}");
        }
    });
    Ok(true)
}

async fn run_allowed(shared: &Shared, w: &crate::store::WaitingCall) -> Result<()> {
    let deadline = chrono::DateTime::parse_from_rfc3339(&w.deadline)?.with_timezone(&Utc);
    let r = Request {
        contact: &w.contact,
        agent: &w.agent,
        request_id: &w.request_id,
        from_agent: &w.from_agent,
        deadline,
        text: "",
    };
    let finish = |a: CallAnswer| -> Result<()> {
        shared.store.finish_call(&w.contact, &w.agent, &w.request_id, &a.text())?;
        reply(shared, &w.contact, &w.agent, &w.from_agent, &w.request_id, &a)
    };
    let ops = match operations(shared, &w.contact, &w.agent)? {
        Some(Offer::Ops(ops) | Offer::Ask(ops)) => ops,
        Some(Offer::Refused(code)) => return finish(CallAnswer::of_op(&w.op, code)),
        None => return finish(CallAnswer::of_op(&w.op, code::ENDED)),
    };
    // The values were checked when the call arrived; the tool may have a new version since.
    let Some(op) = ops.iter().find(|o| o.name() == w.op) else {
        return finish(CallAnswer::of_op(&w.op, code::UNKNOWN_OP));
    };
    let values: BTreeMap<String, String> = serde_json::from_str(&w.params)?;
    // The person allowed what they were shown: a value the task now fixes otherwise (an
    // amendment approved while the call waited) does not run.
    if op.changed || values.iter().any(|(k, v)| op.fixed.get(k).is_some_and(|f| f != v)) {
        return finish(CallAnswer::of_op(&w.op, code::TOOL_CHANGED));
    }
    // Checked again against the version approved now: a new version may take other values.
    let open = values
        .iter()
        .filter(|(k, _)| !op.fixed.contains_key(*k))
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
        .collect();
    let again = call::Call { op: w.op.clone(), args: open };
    let values = match call::check(std::slice::from_ref(op), &again) {
        Ok((_, v)) => v,
        Err(_) => return finish(CallAnswer::of_op(&w.op, code::TOOL_CHANGED)),
    };
    if let Some(sha) = &op.tool.sha256
        && super::tasks::program_path(shared, &w.contact, sha)?.is_err()
    {
        return finish(CallAnswer::of_op(&w.op, code::TOOL_CHANGED));
    }
    if let Some(a) = execute(shared, &r, op, &values, true).await? {
        reply(shared, &w.contact, &w.agent, &w.from_agent, &w.request_id, &a)?;
    }
    Ok(())
}

/// A call request that arrives again: its stored answer goes out once more, for an answer
/// that was lost on the way.
pub fn receive_again(shared: &Shared, contact: &str, req: &crate::proto::msg::Request) -> Result<()> {
    if let CallSlot::Answered(a) = shared.store.call_slot(contact, &req.to, &req.id)?
        && let Some(answer) = CallAnswer::of(&a)
    {
        reply(shared, contact, &req.to, &req.from, &req.id, &answer)?;
    }
    Ok(())
}

/// A message to an agent Klopf runs, other than `tasks`: a call. It runs in the background
/// and the answer goes back as a reply.
pub fn receive(shared: &Shared, contact: &str, req: &crate::proto::msg::Request, text: &str, deadline: DateTime<Utc>) {
    let Some(me) = shared.me.upgrade() else { return };
    let (contact, agent, id, from, text) =
        (contact.to_owned(), req.to.clone(), req.id.clone(), req.from.clone(), text.to_owned());
    tokio::spawn(async move {
        let outcome = async {
            let Some(offer) = operations(&me, &contact, &agent)? else { return Ok(()) };
            let r =
                Request { contact: &contact, agent: &agent, request_id: &id, from_agent: &from, deadline, text: &text };
            if let Some(a) = call(&me, &r, &offer).await? {
                reply(&me, &contact, &agent, &from, &id, &a)?;
            }
            anyhow::Ok(())
        };
        if let Err(e) = outcome.await {
            tracing::error!(agent = %agent, "a call: {e:#}");
        }
    });
}

/// For tests: sends a delivered call again with the same request ID, as a dispatcher does
/// whose answer was lost. Returns false if no such message was sent.
#[doc(hidden)]
pub fn resend(shared: &Shared, id: &str) -> Result<bool> {
    let again = shared.store.queue_again(id)?;
    if again {
        shared.outbox_wakeup.notify_one();
    }
    Ok(again)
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
    call(shared, &r, &Offer::Ops(ops.to_vec())).await
}

// ---------- the operator's side ----------

/// What a call was sent as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSent {
    /// The request ID: the answer replies to it.
    pub id: String,
    /// The contact's device ID.
    pub contact: String,
    /// `<contact>/<name>`, as the person calls the contact.
    pub to: String,
    /// Held for the person's OK before it goes out.
    pub held: bool,
}

/// Sends the call `{"op": op, ...params}` from `from` to `<contact>/<name>`: a task, or the
/// diagnosis `diagnose`. The contact's Klopf checks it; the answer arrives as a reply.
pub fn send_call(
    shared: &Shared,
    from: &str,
    to: &str,
    op: &str,
    params: &serde_json::Map<String, serde_json::Value>,
    deadline_minutes: Option<i64>,
) -> Result<Result<CallSent, super::tasks::OperatorError>> {
    send_call_by(shared, super::messages::By::Agent(from), to, op, params, deadline_minutes)
}

/// As [`send_call`], from an own agent or from the person in the portal (SPEC-UI, U7).
pub fn send_call_by(
    shared: &Shared,
    by: super::messages::By,
    to: &str,
    op: &str,
    params: &serde_json::Map<String, serde_json::Value>,
    deadline_minutes: Option<i64>,
) -> Result<Result<CallSent, super::tasks::OperatorError>> {
    use super::tasks::OperatorError;
    let from = by.mailbox();
    let address_error = || {
        Ok(Err(OperatorError::Call(format!(
            "{to}: give <contact>/<agent>, such as anna/ben-proj-123 or anna/diagnose."
        ))))
    };
    let Some((contact, name)) = to.trim().rsplit_once('/') else { return address_error() };
    if contact.trim().is_empty() || !crate::store::valid_agent_name(name) {
        return address_error();
    }
    if name == crate::tasks::TASKS_AGENT {
        return Ok(Err(OperatorError::Call(crate::http::text::CALL_TO_TASKS.into())));
    }
    if !crate::tasks::toolbox::valid_name(op) {
        return Ok(Err(OperatorError::Call(format!("{op} is no operation name."))));
    }
    if params.contains_key("op") {
        return Ok(Err(OperatorError::Call("A parameter cannot be called op.".into())));
    }
    let deadline = match deadline_minutes {
        None => DEFAULT_DEADLINE,
        Some(m) => match super::messages::deadline_of_minutes(m) {
            Some(d) => d,
            None => return Ok(Err(OperatorError::Call(crate::http::text::BAD_DEADLINE_MINUTES.into()))),
        },
    };
    let target = match super::tasks::resolve_contact(shared, contact)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    if let Some(e) = super::tasks::hidden_from(shared, from, &target)? {
        return Ok(Err(e));
    }
    let mut body = serde_json::Map::new();
    body.insert("op".into(), op.into());
    body.extend(params.clone());
    let text = serde_json::Value::Object(body).to_string();
    let address = format!("{}/{name}", target.device_id);
    // Recorded before it is queued, so that it goes out marked as a call.
    let id = crate::proto::msg::new_id();
    let record = crate::store::OperatorCall {
        id: id.clone(),
        contact: target.device_id.clone(),
        agent: name.to_owned(),
        from_agent: from.to_owned(),
        op: op.to_owned(),
    };
    shared.store.insert_operator_call(&record, &serde_json::Value::Object(params.clone()).to_string())?;
    let m = match super::messages::send_by(shared, by, &address, &text, Some(&id), Some(deadline), true)? {
        Ok(m) => m,
        Err(super::messages::SendError::TooLong) => {
            return Ok(Err(OperatorError::Call(crate::http::text::CALL_TOO_LONG.into())));
        }
        Err(e) => return Ok(Err(OperatorError::Send(e.to_string()))),
    };
    tracing::info!(to = name, op, "call sent");
    let to = format!("{}/{name}", super::tasks::handle(&target));
    Ok(Ok(CallSent { held: m.state == "held", id: m.id, contact: target.device_id, to }))
}

/// What came of a call sent.
#[derive(Debug, Clone, PartialEq)]
pub enum CallOutcome {
    Answered(CallAnswer),
    /// The contact's Klopf took no call: the message was rejected (with its error code) or
    /// expired on the way.
    NotDelivered {
        state: String,
        error: Option<String>,
    },
    /// No answer yet; it arrives in the inbox later.
    Waiting,
    /// The answer arrived and is held for the person until they pass it on.
    AnswerHeld,
}

/// Waits up to `limit` for the answer to a call, and stops early if the message cannot
/// arrive. A reply that is no call answer is ignored.
pub async fn wait_call(shared: &Shared, sent: &CallSent, limit: Duration) -> Result<CallOutcome> {
    let end = tokio::time::Instant::now() + limit;
    loop {
        let step = end.saturating_duration_since(tokio::time::Instant::now()).min(Duration::from_millis(500));
        if let Some(a) =
            super::tasks::wait_reply(shared, &sent.contact, &sent.id, step).await?.and_then(|t| CallAnswer::of(&t))
        {
            return Ok(CallOutcome::Answered(a));
        }
        if let Some(m) = shared.store.outgoing(&sent.id)?
            && (m.state == "rejected" || m.state == "expired")
        {
            return Ok(CallOutcome::NotDelivered { state: m.state, error: m.error });
        }
        if shared.store.answer_held(&sent.contact, &sent.id)? {
            return Ok(CallOutcome::AnswerHeld);
        }
        if tokio::time::Instant::now() >= end {
            return Ok(CallOutcome::Waiting);
        }
    }
}
