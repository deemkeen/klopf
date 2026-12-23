//! The web UI of M16: "When a message arrives" on the Agents page, with the command, its
//! last runs, the pause and Resume; the brake of a conversation with Continue; and the rows
//! of runs and changed or paused commands in Activity.
//!
//! A command and a folder are the person's own text. They are escaped like everything else.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, State},
    response::Response,
};

use super::{
    html::{button_form, esc, feedback},
    text,
    ui::{AgentsView, agents_page, ago, date, home_with_notice, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared,
        agents::{self, OnMessageUpdate, TriggersUpdate},
        checks, runner, scripts,
        writers::Program,
    },
    store::{Agent, ChangedBy, CommandEvent, Contact, Level, Message, Run, WriteRun},
};

type Fields = Form<HashMap<String, String>>;

/// The runs shown under an agent.
const LAST_RUNS: u32 = 5;
/// The lines of the run log shown under an agent.
const LOG_LINES: usize = 20;

/// What the form "When a message arrives" holds, as typed.
#[derive(Debug, Clone, Default)]
pub(super) struct OnMessageForm {
    pub level: Level,
    /// One argument per line.
    pub command: String,
    pub cwd: String,
    /// Device IDs of the contacts ticked under "Started by".
    pub triggers: Vec<String>,
    /// "Tell the sender when this agent works on their message".
    pub tell_progress: bool,
    pub minutes: String,
}

impl OnMessageForm {
    pub fn from_agent(a: &Agent) -> Self {
        let on = &a.on_message;
        OnMessageForm {
            level: on.level,
            command: on.command.join("\n"),
            cwd: on.cwd.clone().unwrap_or_default(),
            triggers: on.triggers.contacts.clone(),
            // Without a command yet it is on, as it will be with the first one.
            tell_progress: on.tell_progress || on.command.is_empty(),
            minutes: on.run_minutes.to_string(),
        }
    }

    pub fn from_fields(f: &HashMap<String, String>) -> Self {
        let get = |k: &str| f.get(k).cloned().unwrap_or_default();
        let level = match f.get("level").map(String::as_str) {
            Some("notify") => Level::Notify,
            Some("command") => Level::Command,
            _ => Level::Nothing,
        };
        let mut triggers: Vec<String> =
            f.keys().filter_map(|k| k.strip_prefix("trigger-")).map(str::to_owned).collect();
        triggers.sort();
        // Browsers send the lines of a text area with CRLF.
        let command = get("command").replace("\r\n", "\n");
        OnMessageForm {
            level,
            command,
            cwd: get("cwd"),
            triggers,
            tell_progress: f.contains_key("tell-progress"),
            minutes: get("minutes"),
        }
    }

    /// The update to store. Only "Run a command" changes the command block: the other levels
    /// keep it, so the person can switch back.
    pub fn update(&self, own: bool) -> Result<OnMessageUpdate, String> {
        if self.level != Level::Command {
            return Ok(OnMessageUpdate::level(self.level));
        }
        let command: Vec<String> = self
            .command
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
            .filter(|l| !l.trim().is_empty())
            .collect();
        let minutes = match self.minutes.trim() {
            "" => i64::from(crate::store::DEFAULT_RUN_MINUTES),
            m => m.parse::<i64>().map_err(|_| text::BAD_RUN_MINUTES.to_owned())?,
        };
        let cwd = self.cwd.trim();
        Ok(OnMessageUpdate {
            level: Level::Command,
            command: Some(command),
            cwd: (!cwd.is_empty()).then(|| cwd.to_owned()),
            triggers: Some(TriggersUpdate { own, contacts: self.triggers.clone() }),
            run_minutes: Some(minutes),
            tell_progress: Some(self.tell_progress),
        })
    }
}

/// "Started by": a switch for each contact verified with a PIN. `ticked` are device IDs.
pub(super) fn started_by(ticked: &[String], linked: &[Contact]) -> String {
    let mut started_by = String::new();
    if linked.is_empty() {
        started_by.push_str(&format!(r#"<p class="hint">{}</p>"#, esc(text::NO_CONTACT_CAN_START)));
    } else {
        started_by.push_str(r#"<ul class="switches">"#);
        for c in linked {
            let name = c.display_name();
            if c.verified {
                started_by.push_str(&format!(
                    r#"<li><label class="check"><input type="checkbox" name="trigger-{id}" value="1"{checked}> {name}</label></li>"#,
                    id = esc(&c.device_id),
                    checked = if ticked.contains(&c.device_id) { " checked" } else { "" },
                    name = esc(&name),
                ));
            } else {
                started_by.push_str(&format!(
                    r#"<li class="unverified">{name} <a href="/contacts/{id}">{verify}</a></li>"#,
                    name = esc(&name),
                    id = esc(&c.device_id),
                    verify = esc(text::VERIFY_FIRST),
                ));
            }
        }
        started_by.push_str("</ul>");
    }
    started_by
}

/// The three choices and the fields of a command. `key` makes the IDs unique on the page;
/// `script` is the way to the agent's script, for an agent that exists, and `hint` says what
/// the command gets.
pub(super) fn fields(key: &str, typed: &OnMessageForm, linked: &[Contact], script: &str, hint: &str) -> String {
    let radio = |value: &str, label: &str, level: Level| {
        format!(
            r#"<label class="check level"><input type="radio" name="level" value="{value}"{checked}> {label}</label>"#,
            checked = if typed.level == level { " checked" } else { "" },
            label = esc(label),
        )
    };
    let started_by = started_by(&typed.triggers, linked);
    let home = directories::BaseDirs::new().map(|b| b.home_dir().display().to_string()).unwrap_or_default();
    format!(
        r#"<fieldset class="levels"><legend>{title}</legend>{nothing}{notify}{command}</fieldset>{script}
<div class="command-fields">
<label for="command-{key}">{command_label}</label>
<textarea id="command-{key}" name="command" rows="{rows}" spellcheck="false" autocapitalize="none" autocomplete="off" aria-describedby="command-hint-{key}">{command_text}</textarea>
<p class="hint" id="command-hint-{key}">{command_hint}</p>
<label for="cwd-{key}">{cwd_label}</label>
<input id="cwd-{key}" name="cwd" value="{cwd}" placeholder="{home}" spellcheck="false" autocapitalize="none" autocomplete="off" aria-describedby="cwd-hint-{key}">
<p class="hint" id="cwd-hint-{key}">{cwd_hint}</p>
<fieldset class="started-by"><legend>{started_title}</legend>{started_by}</fieldset>
<label class="check"><input type="checkbox" name="tell-progress" value="1"{tell} aria-describedby="tell-hint-{key}"> {tell_label}</label>
<p class="hint" id="tell-hint-{key}">{tell_hint}</p>
<label for="minutes-{key}">{minutes_label}</label>
<input id="minutes-{key}" name="minutes" type="number" min="1" max="120" value="{minutes}" class="minutes">
</div>"#,
        title = esc(text::WHEN_MESSAGE_ARRIVES),
        nothing = radio("nothing", text::LEVEL_NOTHING, Level::Nothing),
        notify = radio("notify", text::LEVEL_NOTIFY, Level::Notify),
        command = radio("command", text::LEVEL_COMMAND, Level::Command),
        command_label = esc(text::COMMAND_FIELD),
        command_text = esc(&typed.command),
        rows = (typed.command.lines().count() + 1).clamp(3, 12),
        command_hint = esc(hint),
        cwd_label = esc(text::CWD_FIELD),
        cwd = esc(&typed.cwd),
        home = esc(&home),
        cwd_hint = esc(text::CWD_HINT),
        started_title = esc(text::STARTED_BY),
        tell = if typed.tell_progress { " checked" } else { "" },
        tell_label = esc(text::TELL_PROGRESS),
        tell_hint = esc(text::TELL_PROGRESS_HINT),
        minutes_label = esc(text::RUN_MINUTES_FIELD),
        minutes = esc(&typed.minutes),
    )
}

/// The section "When a message arrives" of one agent on the Agents page.
pub(super) fn section(
    shared: &Shared,
    a: &Agent,
    linked: &[Contact],
    answer: Option<&(String, bool)>,
    typed: Option<&OnMessageForm>,
) -> anyhow::Result<String> {
    let token = shared.token();
    let typed = typed.cloned().unwrap_or_else(|| OnMessageForm::from_agent(a));
    let answer = answer.map(|(m, ok)| feedback(m, *ok)).unwrap_or_default();
    let form = super::html::form(
        &format!("/agents/{}/on-message", a.name),
        token,
        &format!(
            r#"{fields}<p><button>{save}</button></p>{answer}"#,
            fields = fields(
                &a.name,
                &typed,
                linked,
                &script_line(shared, a)?,
                if scripts::in_use(shared, a) { text::SCRIPT_COMMAND_HINT } else { text::COMMAND_HINT }
            ),
            save = esc(text::SAVE),
        ),
    );
    let paused = if a.on_message.paused {
        format!(
            r#"<div class="paused" role="status"><p><strong>{}</strong></p>{}</div>"#,
            esc(&text::paused_after(shared.store.pause_limit(&a.name)?)),
            button_form(&format!("/agents/{}/resume", a.name), token, text::RESUME, "", &[])
        )
    } else {
        String::new()
    };
    // A program the daemon cannot find: said before the first message, not after it.
    let missing = match a.on_message.command.first() {
        Some(program) if a.on_message.level == Level::Command && !runner::program_found(program) => {
            feedback(&text::program_not_found(runner::program_name(program)), false)
        }
        _ => String::new(),
    };
    // A command that no contact may start yet: said here, where the switches are.
    let nobody = if a.on_message.level == Level::Command && a.on_message.triggers.contacts.is_empty() {
        feedback(&format!("{} {}", text::nobody_may_start(&a.name), text::NOBODY_MAY_START_UI), false)
    } else {
        String::new()
    };
    let last = last_runs(shared, a, linked)?;
    let changed = shared
        .store
        .command_changed_at(&a.name)?
        .map(|at| format!(r#"<p class="muted small">{}</p>"#, esc(&text::changed_on(&date(&at)))))
        .unwrap_or_default();
    Ok(format!(
        r#"<div class="on-message" id="on-message-{name}">{form}{missing}{nobody}{paused}{last}{changed}</div>"#,
        name = esc(&a.name),
    ))
}

/// The way to the agent's script, with what it does when there is one.
fn script_line(shared: &Shared, a: &Agent) -> anyhow::Result<String> {
    let (says, label) = if let Some(s) = scripts::used(shared, a)? {
        (text::script_does(&s.label), text::SCRIPT_OPEN)
    } else if scripts::draft(shared, a)?.is_some() {
        (text::SCRIPT_WAITS.to_owned(), text::SCRIPT_OPEN)
    } else {
        (String::new(), text::SCRIPT_LET_AI)
    };
    let says = if says.is_empty() { says } else { format!("<span>{}</span> ", esc(&says)) };
    Ok(format!(
        r#"<p class="to-script">{says}<a class="pill small" href="/agents/{}/script">{}</a></p>"#,
        esc(&a.name),
        esc(label)
    ))
}

/// The last runs of the agent's command and the end of its log.
pub(super) fn last_runs(shared: &Shared, a: &Agent, linked: &[Contact]) -> anyhow::Result<String> {
    let runs = shared.store.runs(&a.name, LAST_RUNS)?;
    let runs_html = if !runs.is_empty() {
        let items: String = runs
            .iter()
            .map(|r| {
                format!(
                    r#"<li class="run {class}">{sentence} <span class="muted small">{ago}</span></li>"#,
                    class = run_class(r.result.as_deref()),
                    sentence = esc(&text::run_sentence(r, &name_of(linked, &r.started_by))),
                    ago = esc(&ago(&r.started_at)),
                )
            })
            .collect();
        format!(r#"<h4>{}</h4><ul class="runs">{items}</ul>"#, esc(text::LAST_RUNS))
    } else if a.on_message.level == Level::Command {
        format!(r#"<p class="hint">{}</p>"#, esc(text::NO_RUNS))
    } else {
        String::new()
    };
    // Read-only: the command's own output, escaped, with no control on it.
    let log_html = runner::log_tail(shared, &a.name, LOG_LINES)
        .map(|tail| {
            format!(
                r#"<details class="run-log"><summary>{title}</summary><p class="hint">{hint}</p><pre>{tail}</pre></details>"#,
                title = esc(text::RUN_LOG),
                hint = esc(&text::run_log_hint(LOG_LINES)),
                tail = esc(&tail),
            )
        })
        .unwrap_or_default();
    Ok(format!("{runs_html}{log_html}"))
}

fn run_class(result: Option<&str>) -> &'static str {
    match result {
        None => "waiting",
        Some("ok") => "done",
        _ => "bad",
    }
}

fn name_of(contacts: &[Contact], device_id: &str) -> String {
    contacts.iter().find(|c| c.device_id == device_id).map(Contact::display_name).unwrap_or_default()
}

/// `POST /agents/{name}/on-message`: the form "When a message arrives".
pub(super) async fn save(State(shared): State<Arc<Shared>>, Path(name): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let typed = OnMessageForm::from_fields(&f);
    let page = (|| {
        let Some(agent) = shared.store.agent(&name)? else { return agents_page(&shared, AgentsView::default()) };
        let answer = match typed.update(agent.on_message.triggers.own) {
            Err(e) => Err(e),
            Ok(update) => agents::set_on_message(&shared, &name, &update, ChangedBy::Page)?.map_err(|e| e.to_string()),
        };
        let view = match answer {
            Ok(_) => {
                AgentsView { on_message: Some((name.clone(), (text::SAVED.into(), true), None)), ..Default::default() }
            }
            Err(e) => AgentsView { on_message: Some((name.clone(), (e, false), Some(typed))), ..Default::default() },
        };
        agents_page(&shared, view)
    })();
    render(&shared, page)
}

/// `POST /agents/{name}/resume`: ends a pause, from the Agents page or from Home.
pub(super) async fn resume(State(shared): State<Arc<Shared>>, Path(name): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = (|| {
        let answer = if runner::resume(&shared, &name)? {
            (text::command_resumed(&name), true)
        } else {
            (text::command_not_paused(&name), false)
        };
        if f.get("back").map(String::as_str) == Some("home") {
            home_with_notice(&shared, answer)
        } else {
            agents_page(&shared, AgentsView { on_message: Some((name.clone(), answer, None)), ..Default::default() })
        }
    })();
    render(&shared, page)
}

/// The lines on "This computer", under Advanced, for agents that run a command when a message arrives.
pub(super) fn home_lines(shared: &Shared) -> anyhow::Result<String> {
    let lines: String = shared
        .store
        .agents()?
        .iter()
        .filter(|a| a.on_message.level == Level::Command)
        .map(|a| {
            format!(
                r#"<p class="runs-line"><a href="/agents#agent-{name}">{sentence}</a></p>"#,
                name = esc(&a.name),
                sentence = esc(&text::on_message_state(a)),
            )
        })
        .collect();
    Ok(if lines.is_empty() {
        String::new()
    } else {
        format!(r#"<section class="card" id="runs-card">{lines}</section>"#)
    })
}

// ---------- the brake of a conversation ----------

/// On a message's page: the conversation reached its limit, with Continue.
pub(super) fn conversation_section(
    shared: &Shared,
    m: &Message,
    notice: Option<&(String, bool)>,
) -> anyhow::Result<String> {
    let notice = notice.map(|(t, ok)| feedback(t, *ok)).unwrap_or_default();
    let Some((thread, size)) = shared.store.conversation_size(m.seq)? else { return Ok(notice) };
    let own = if m.direction.is_in() { &m.to_agent } else { &m.from_agent };
    let runs_a_command = shared.store.agent(own)?.is_some_and(|a| a.on_message.level == Level::Command);
    if size < shared.store.conversation_limit(thread)? || !runs_a_command {
        return Ok(if notice.is_empty() { notice } else { format!(r#"<section class="card">{notice}</section>"#) });
    }
    Ok(format!(
        r#"<section class="card" id="conversation-brake"><p>{sentence}</p>{button}{notice}</section>"#,
        sentence = esc(&text::conversation_braked(size)),
        button = button_form(&format!("/activity/{}/continue", m.seq), shared.token(), text::CONTINUE, "", &[]),
    ))
}

/// `POST /activity/{seq}/continue`: 20 more messages of the conversation may start a
/// command.
pub(super) async fn continue_conversation(
    State(shared): State<Arc<Shared>>,
    Path(seq): Path<i64>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = (|| {
        let notice = match shared.store.conversation_size(seq)? {
            Some((thread, _)) => {
                shared.store.continue_conversation(thread)?;
                tracing::info!(thread, "conversation continued");
                shared.bump();
                (text::conversation_continued(shared.store.limit()?), true)
            }
            None => (text::MESSAGE_GONE.to_owned(), false),
        };
        super::ui::activity_item_page(&shared, seq, Some(notice))
    })();
    render(&shared, page)
}

// ---------- Activity ----------

/// A row of Activity for a run.
pub(super) fn run_row(r: &Run, contacts: &[Contact]) -> String {
    format!(
        r#"<li class="row run"><span class="rowtext"><span class="line"><strong>{title}</strong></span><span class="line muted">{sentence}</span><span class="line muted small">{ago}</span></span><span class="state {class}">{label}</span></li>"#,
        title = esc(&text::ran_command(&r.agent)),
        sentence = esc(&text::run_sentence(r, &name_of(contacts, &r.started_by))),
        ago = esc(&ago(&r.started_at)),
        class = run_class(r.result.as_deref()),
        label = esc(text::run_label(r.result.as_deref())),
    )
}

/// A row of Activity for a run of the person's AI program that wrote or checked: when,
/// which program, for whom and how it ended. Never the person's words or what it wrote.
pub(super) fn write_row(w: &WriteRun, contacts: &[Contact]) -> String {
    let program = Program::parse(&w.program).map(Program::shown).unwrap_or(&w.program);
    let check = checks::of_key(&w.contact);
    let secs = match (
        chrono::DateTime::parse_from_rfc3339(&w.started_at),
        w.ended_at.as_deref().map(chrono::DateTime::parse_from_rfc3339),
    ) {
        (Ok(start), Some(Ok(end))) => Some((end - start).num_seconds()),
        _ => None,
    };
    format!(
        r#"<li class="row run write"><span class="rowtext"><span class="line"><strong>{title}</strong></span><span class="line muted">{sentence}</span><span class="line muted small">{ago}</span></span><span class="state {class}">{label}</span></li>"#,
        title = esc(&match (scripts::agent_of(&w.contact), check) {
            (Some(agent), _) => text::wrote_script_for(program, agent),
            (None, Some((_, contact))) => text::checked_for(program, &name_of(contacts, contact)),
            (None, None) => text::wrote_for(program, &name_of(contacts, &w.contact)),
        }),
        sentence = esc(&match (check, w.result.as_deref(), secs) {
            (Some(_), Some("ok"), Some(secs)) => text::check_sentence(w.things, secs),
            (Some(_), None, _) => text::CHECK_RUNS.to_owned(),
            (_, result, secs) => text::write_sentence(result, w.things, w.exit_code, secs),
        }),
        ago = esc(&ago(&w.started_at)),
        class = run_class(w.result.as_deref()),
        label = esc(if check.is_some() && w.result.is_none() {
            text::CHECK_LABEL
        } else {
            text::write_label(w.result.as_deref())
        }),
    )
}

/// A row of Activity for a changed or paused command, or a changed limit.
pub(super) fn command_row(e: &CommandEvent) -> String {
    let number = |s: Option<&str>| s.and_then(|v| v.parse().ok());
    let sentence = match e.kind.as_str() {
        // A pause recorded before the limit was a setting came after 20 starts.
        "command_paused" => text::command_paused(&e.agent, number(e.source.as_deref()).unwrap_or(20)),
        "limit_changed" => {
            let mut parts = e.source.as_deref().unwrap_or_default().split(' ');
            match (number(parts.next()), number(parts.next())) {
                (Some(from), Some(to)) => text::limit_changed(from, to),
                _ => text::LIMIT_TITLE.to_owned(),
            }
        }
        _ => text::command_changed(&e.agent),
    };
    format!(
        r#"<li class="row command"><span class="rowtext"><span class="line"><strong>{sentence}</strong></span><span class="line muted small">{ago}</span></span></li>"#,
        sentence = esc(&sentence),
        ago = esc(&ago(&e.at)),
    )
}
