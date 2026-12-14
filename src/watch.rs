//! `klopf watch` (SPEC-TASKS): the decisions of Home in a console, usually over SSH on a
//! computer without a screen. It shows what waits, one item at a time, oldest first:
//! proposals, amendments and calls under "ask me each time", with the sentences Home shows.
//! Only `y` or `n` decide; Enter alone decides nothing. It goes through the local API, so
//! what Home or `klopf allow` decides shows here as decided.
//!
//! The prompts read lines from a channel, so that `main` feeds it from a terminal and the
//! tests from a list.

use std::{io::Write, time::Duration};

use tokio::sync::mpsc::Receiver;

use crate::{
    client::{Client, ClientError},
    http::{receipts::ApprovalView, text},
    store::Contact,
    tasks::{call::CallAnswer, toolbox::DiffLine},
};

/// How `watch` runs.
pub struct Watch<'a> {
    pub client: &'a Client,
    /// Only this contact's items; `None`: everyone's.
    pub contact: Option<Contact>,
    /// Show programs and outputs through `$PAGER` (or `less`).
    pub pager: bool,
    /// How often it asks the daemon what waits.
    pub every: Duration,
}

/// What a prompt got.
enum Key {
    One(char),
    /// The input ended: watching ends.
    End,
}

type Out<'o> = &'o mut (dyn Write + Send);

/// The lines `watch` reads. From a terminal, a line is read only when a prompt asks for
/// one: a reader that waited all the time would take keys meant for the pager, which reads
/// the same terminal (the `q` that leaves `less` came back as `qy`, and `y` did nothing).
pub struct Input {
    lines: Receiver<String>,
    demand: Option<std::sync::mpsc::Sender<()>>,
}

impl Input {
    /// Lines fed as they come, as a test types them.
    pub fn new(lines: Receiver<String>) -> Input {
        Input { lines, demand: None }
    }

    /// Lines read one at a time: each prompt sends on `demand`, and the reader then reads
    /// one line and sends it.
    pub fn on_demand(lines: Receiver<String>, demand: std::sync::mpsc::Sender<()>) -> Input {
        Input { lines, demand: Some(demand) }
    }

    async fn next(&mut self) -> Option<String> {
        if let Some(d) = &self.demand
            && d.send(()).is_err()
        {
            return None;
        }
        self.lines.recv().await
    }
}

/// Watches until the input ends. Leaves everything undecided waiting.
pub async fn run(w: &Watch<'_>, input: &mut Input, out: Out<'_>) -> Result<(), ClientError> {
    let who = w.contact.as_ref().map(Contact::display_name);
    say(out, &text::watch_waiting(who.as_deref()))?;
    loop {
        let next = waiting(w).await?.into_iter().next();
        let Some(item) = next else {
            tokio::time::sleep(w.every).await;
            continue;
        };
        say(out, "")?;
        let go_on = match item.kind.as_str() {
            "call" => call(w, &item, input, out).await?,
            _ => proposal(w, &item, input, out).await?,
        };
        if !go_on {
            return Ok(());
        }
    }
}

/// The proposals and calls that wait, oldest first, of the contact watched.
async fn waiting(w: &Watch<'_>) -> Result<Vec<ApprovalView>, ClientError> {
    Ok(w.client
        .approvals()
        .await?
        .into_iter()
        .filter(|a| a.kind == "proposal" || a.kind == "call")
        .filter(|a| w.contact.as_ref().is_none_or(|c| c.device_id == a.contact_id))
        .collect())
}

/// Shows a proposal or amendment and decides it. False when the input ended.
async fn proposal(w: &Watch<'_>, item: &ApprovalView, input: &mut Input, out: Out<'_>) -> Result<bool, ClientError> {
    let changed = |t: &&crate::daemon::tasks::ProposedTool| t.program.as_ref().is_some_and(|p| p.state != "same");
    say(out, &proposal_lines(item).join("\n"))?;

    let programs: Vec<_> = item.tools.iter().filter(changed).collect();
    let diffs: Vec<_> = programs.iter().filter(|t| t.program.as_ref().is_some_and(|p| p.state == "changed")).collect();
    let mut choices = vec![text::WATCH_APPROVE, text::WATCH_DECLINE];
    if !programs.is_empty() {
        choices.push(text::WATCH_SHOW_PROGRAM);
    }
    if !diffs.is_empty() {
        choices.push(text::WATCH_SHOW_CHANGES);
    }
    let lock = text::watch_lock(&item.who);
    choices.push(&lock);
    let prompt = choices.join("  ");
    loop {
        match ask(input, out, &prompt).await? {
            Key::End => return Ok(false),
            Key::One('y') => {
                let changes = if item.needs_changes {
                    loop {
                        match ask(input, out, text::WATCH_CHANGES).await? {
                            Key::End => return Ok(false),
                            Key::One('r') => break Some("now"),
                            Key::One('e') => break Some("ask"),
                            Key::One('l') => return lock_contact(w, item, out).await,
                            Key::One(_) => {}
                        }
                    }
                } else {
                    None
                };
                let looks = !item.looks.is_empty()
                    && loop {
                        match ask(input, out, &text::watch_looks(&item.who, &item.looks)).await? {
                            Key::End => return Ok(false),
                            Key::One('a') => break true,
                            Key::One('t') => break false,
                            Key::One('l') => return lock_contact(w, item, out).await,
                            Key::One(_) => {}
                        }
                    };
                match w.client.decide_approval_with(item.seq, true, changes, looks).await {
                    Ok(_) => say(out, &approved(w, item).await)?,
                    Err(e) => say(out, &elsewhere(e)?)?,
                }
                return Ok(true);
            }
            Key::One('n') => {
                match w.client.decide_approval(item.seq, false).await {
                    Ok(_) => say(out, text::APPROVAL_DECLINED)?,
                    Err(e) => say(out, &elsewhere(e)?)?,
                }
                return Ok(true);
            }
            Key::One('s') if !programs.is_empty() => {
                let mut all = String::new();
                for t in &programs {
                    let p = t.program.as_ref().expect("filtered");
                    let d = w.client.tool(&item.contact_id, &t.name, Some(&p.sha256)).await?;
                    all.push_str(&format!("# {} · {}\n", p.source, t.name));
                    all.push_str(&d.program.unwrap_or_default());
                    if !all.ends_with('\n') {
                        all.push('\n');
                    }
                }
                page(w, out, &all)?;
            }
            Key::One('d') if !diffs.is_empty() => {
                let mut all = String::new();
                for t in &diffs {
                    let p = t.program.as_ref().expect("filtered");
                    let d = w.client.tool(&item.contact_id, &t.name, Some(&p.sha256)).await?;
                    all.push_str(&format!("# {} · {}\n", p.source, t.name));
                    for line in d.diff.unwrap_or_default() {
                        all.push_str(&match line {
                            DiffLine::Same(l) => format!("  {l}\n"),
                            DiffLine::Removed(l) => format!("- {l}\n"),
                            DiffLine::Added(l) => format!("+ {l}\n"),
                        });
                    }
                }
                page(w, out, &all)?;
            }
            Key::One('l') => return lock_contact(w, item, out).await,
            Key::One(_) => {}
        }
    }
}

/// A proposal or amendment as Home shows it: the heading, each operation (with its tool's
/// program, if new or changed), the other tools, the responsibility and the proposer's words.
pub fn proposal_lines(item: &ApprovalView) -> Vec<String> {
    let mut lines = vec![item.text.clone()];
    for o in &item.ops {
        lines.push(format!("  {}", o.sentence));
    }
    // Every tool, as Home lists it: its program, who uses it, how it runs, its parameters.
    for t in &item.tools {
        let mut line = t.sentence.clone();
        if let Some(p) = t.program.as_ref().filter(|p| p.state != "same") {
            line = format!("{line} · {}", p.summary);
            if !p.uses.is_empty() {
                line = format!("{line} · {}", text::uses_words(&p.uses));
            }
        }
        if let Some(u) = &t.used_by {
            line = format!("{line} · {u}");
        }
        lines.push(format!("  {line}"));
        if !t.run.is_empty() {
            lines.push(format!("      {} {}", text::RUNS, t.run.join(" ")));
        }
        for p in &t.params {
            lines.push(format!("      {p}"));
        }
    }
    if let Some(note) = &item.note {
        lines.push(note.clone());
    }
    if let Some(p) = &item.purpose {
        lines.push(text::their_words(&item.who, p));
    }
    lines
}

/// "Approved: ben-proj-123, until Fri 10:05." for a task, else "Approved."
async fn approved(w: &Watch<'_>, item: &ApprovalView) -> String {
    if item.task.is_some() && !item.needs_changes {
        return text::AMENDMENT_APPROVED.to_owned();
    }
    let Some(agent) = item.task.as_deref().filter(|_| item.needs_changes) else {
        return text::APPROVED.to_owned();
    };
    match w.client.task(agent, None).await {
        Ok(v) => match v.task {
            Some(t) => text::watch_approved(agent, &text::weekday_time(&t.ends_at)),
            None => text::APPROVED.to_owned(),
        },
        Err(_) => text::APPROVED.to_owned(),
    }
}

/// Shows a waiting call and runs or refuses it. False when the input ended.
async fn call(w: &Watch<'_>, item: &ApprovalView, input: &mut Input, out: Out<'_>) -> Result<bool, ClientError> {
    let sentence = item.ops.first().map(|o| o.sentence.as_str()).unwrap_or_default();
    let mut lines = vec![text::watch_call(&item.who, sentence)];
    for (k, v) in &item.values {
        lines.push(format!("  {k}: {}", terminal_safe(v)));
    }
    say(out, &lines.join("\n"))?;
    let lock = text::watch_lock(&item.who);
    let prompt = [text::WATCH_RUN, text::WATCH_REFUSE, &lock].join("  ");
    loop {
        match ask(input, out, &prompt).await? {
            Key::End => return Ok(false),
            Key::One('y') => {
                if let Err(e) = w.client.decide_approval(item.seq, true).await {
                    say(out, &elsewhere(e)?)?;
                    return Ok(true);
                }
                let Some(answer) = answer_of(w, item).await? else {
                    say(out, text::CALL_RUNS)?;
                    return Ok(true);
                };
                say(out, &text::watch_ran(&answer))?;
                let output = answer.output.unwrap_or_default();
                if output.is_empty() {
                    return Ok(true);
                }
                // Enter goes on: nothing is left to decide.
                return match ask_line(input, out, text::WATCH_SHOW_OUTPUT).await? {
                    None => Ok(false),
                    Some(l) if l.trim() == "o" => {
                        page(w, out, &output)?;
                        Ok(true)
                    }
                    // `l` locks at any prompt.
                    Some(l) if l.trim() == "l" => lock_contact(w, item, out).await,
                    Some(_) => Ok(true),
                };
            }
            Key::One('n') => {
                match w.client.decide_approval(item.seq, false).await {
                    Ok(_) => say(out, text::CALL_REFUSED)?,
                    Err(e) => say(out, &elsewhere(e)?)?,
                }
                return Ok(true);
            }
            Key::One('l') => return lock_contact(w, item, out).await,
            Key::One(_) => {}
        }
    }
}

/// The answer of a call that runs, from the task's timeline, once it is there. `None` if it
/// takes longer than its deadline.
async fn answer_of(w: &Watch<'_>, item: &ApprovalView) -> Result<Option<CallAnswer>, ClientError> {
    let (Some(agent), Some(request)) = (item.task.as_deref(), item.request.as_deref()) else { return Ok(None) };
    let until = chrono::DateTime::parse_from_rfc3339(&item.deadline)
        .map(|d| d.with_timezone(&chrono::Utc))
        .unwrap_or_else(|_| chrono::Utc::now());
    // A started program may run past the deadline, up to its own time limit.
    let until = until.max(chrono::Utc::now()) + chrono::Duration::hours(1);
    while chrono::Utc::now() < until {
        let view = w.client.task(agent, Some(&item.contact_id)).await?;
        let line = view.timeline.iter().find(|l| l.entry.request.as_deref() == Some(request));
        if let Some(a) =
            line.filter(|l| l.entry.state.as_deref() == Some("done")).and_then(|l| l.entry.answer.as_deref())
        {
            return Ok(CallAnswer::of(a));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    Ok(None)
}

/// `l`: locks everything from the item's contact at once.
async fn lock_contact(w: &Watch<'_>, item: &ApprovalView, out: Out<'_>) -> Result<bool, ClientError> {
    let c = w.client.set_locked(&item.contact_id, true).await?;
    say(out, &text::locked_sentence(&c.display_name(), true))?;
    // A lock refuses waiting calls; a proposal stays until it is declined.
    tokio::time::sleep(Duration::from_millis(200)).await;
    Ok(true)
}

/// An item someone decided on Home or with `klopf allow` meanwhile; any other error stops.
fn elsewhere(e: ClientError) -> Result<String, ClientError> {
    match e {
        ClientError::Api(m) if m == text::NO_SUCH_APPROVAL => Ok(text::WATCH_DECIDED_ELSEWHERE.to_owned()),
        // The person's own agent has the task's name: say so; the proposal keeps waiting.
        ClientError::Api(m) if m.starts_with(text::NAME_TAKEN_START) => Ok(m),
        ClientError::Api(m) if m.ends_with(text::NO_LONGER_FITS_END) => Ok(m),
        e => Err(e),
    }
}

/// Asks until one letter comes. Enter alone decides nothing and asks again.
async fn ask(input: &mut Input, out: Out<'_>, prompt: &str) -> Result<Key, ClientError> {
    loop {
        let Some(line) = ask_line(input, out, prompt).await? else { return Ok(Key::End) };
        let line = line.trim().to_lowercase();
        let mut chars = line.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return Ok(Key::One(c));
        }
    }
}

async fn ask_line(input: &mut Input, out: Out<'_>, prompt: &str) -> Result<Option<String>, ClientError> {
    write!(out, "{prompt}  > ").map_err(io)?;
    out.flush().map_err(io)?;
    let line = input.next().await;
    if line.is_none() {
        writeln!(out).map_err(io)?;
    }
    Ok(line)
}

fn say(out: Out<'_>, line: &str) -> Result<(), ClientError> {
    writeln!(out, "{}", safe_lines(line)).map_err(io)
}

/// A text from another person, made harmless for a terminal: control characters (escape
/// sequences, line breaks) are shown as `\u{..}`, tabs stay.
pub fn terminal_safe(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() && c != '\t' { c.escape_default().to_string() } else { c.to_string() })
        .collect()
}

/// As [`terminal_safe`], but line breaks stay: for a program or an output, shown whole.
pub fn safe_lines(s: &str) -> String {
    s.split('\n').map(terminal_safe).collect::<Vec<_>>().join("\n")
}

fn io(e: std::io::Error) -> ClientError {
    ClientError::Other(e.into())
}

/// Shows a long text through the pager, or plainly.
fn page(w: &Watch<'_>, out: Out<'_>, body: &str) -> Result<(), ClientError> {
    if w.pager {
        let pager = std::env::var("PAGER").ok().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| "less".into());
        let mut words = pager.split_whitespace();
        if let Some(program) = words.next() {
            let child = std::process::Command::new(program).args(words).stdin(std::process::Stdio::piped()).spawn();
            if let Ok(mut child) = child {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(safe_lines(body).as_bytes());
                }
                let _ = child.wait();
                return Ok(());
            }
        }
    }
    write!(out, "{}", safe_lines(body)).map_err(io)?;
    if !body.ends_with('\n') {
        writeln!(out).map_err(io)?;
    }
    Ok(())
}

#[cfg(test)]
mod input_tests {
    use super::Input;

    /// Nothing is read before a prompt wants a line, and one line per prompt.
    #[tokio::test]
    async fn a_line_is_read_only_when_a_prompt_wants_one() {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let (want, wanted) = std::sync::mpsc::channel::<()>();
        let mut input = Input::on_demand(rx, want);
        assert!(wanted.try_recv().is_err(), "no read before the first prompt");
        let reader = tokio::task::spawn_blocking(move || {
            for line in ["qy", "y"] {
                wanted.recv().unwrap();
                tx.blocking_send(line.to_owned()).unwrap();
            }
            wanted.try_recv().is_err()
        });
        assert_eq!(input.next().await.as_deref(), Some("qy"));
        assert_eq!(input.next().await.as_deref(), Some("y"));
        assert!(reader.await.unwrap(), "two prompts, two reads");
    }
}

#[cfg(test)]
mod safe_tests {
    #[test]
    fn escape_sequences_cannot_reach_the_terminal() {
        assert_eq!(super::terminal_safe("a\u{1b}[2Jb\nc\td"), "a\\u{1b}[2Jb\\nc\td");
        assert_eq!(super::safe_lines("x\u{1b}\ny"), "x\\u{1b}\ny");
    }
}
