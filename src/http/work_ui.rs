//! The person's work on a contact's computer (SPEC-UI, U7): the page "On Ben's computer"
//! (`/contacts/{id}/work`) and the draft of what goes to Ben next (`/contacts/{id}/work/new`).
//!
//! Drawn like the sheet: cards, rows, plain forms. Every form posts to
//! `/contacts/{id}/work/{action}` or `/contacts/{id}/work/new/{action}`, and the answer is
//! the page again with Klopf's one sentence under the card it changed. Only these forms
//! send as the person.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use axum::{
    Form,
    extract::{Path, State},
    response::Response,
};
use chrono::Local;
use serde_json::Value;

use super::{
    conversation::local,
    html::{Nav, Page, esc, form},
    side::initial,
    text,
    ui::{Fields, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared,
        work::{self, CallOutcome, Draft, Task, TaskState},
        writers::{self, Program},
        writing::{self, Ended},
        written,
    },
    store::{ALL, Contact, ContactState, PERSON},
    tasks::{
        DIAGNOSE_AGENT, TASKS_AGENT,
        call::OpHelp,
        proposal::{MAX_DAYS, MAX_PURPOSE, OpSpec, TaskPart, valid_task_name},
        toolbox::{self, Kind, Param, ParamType, Piece, Tool, pieces, valid_name},
    },
};

/// What a page shows besides the state.
#[derive(Default)]
pub(super) struct View {
    /// Klopf's answer: the card it belongs to, and whether it is good news.
    note: Option<(&'static str, String, bool)>,
    /// "End the task" asked for this task.
    ask_end: Option<String>,
    /// The fields of a form that is shown again: the card and what was typed.
    typed: Option<(&'static str, HashMap<String, String>)>,
}

impl View {
    fn said(card: &'static str, m: impl Into<String>, ok: bool) -> View {
        View { note: Some((card, m.into(), ok)), ..Default::default() }
    }

    fn again(card: &'static str, m: impl Into<String>, f: &HashMap<String, String>) -> View {
        View { note: Some((card, m.into(), false)), typed: Some((card, f.clone())), ..Default::default() }
    }

    fn typed(&self, card: &str) -> Option<&HashMap<String, String>> {
        self.typed.as_ref().filter(|(c, _)| *c == card).map(|(_, f)| f)
    }
}

fn note_for(view: &View, card: &str) -> String {
    match &view.note {
        Some((c, m, ok)) if *c == card => {
            format!(r#"<p class="feedback {}" role="status">{}</p>"#, if *ok { "ok" } else { "bad" }, esc(m))
        }
        _ => String::new(),
    }
}

fn hidden(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(k), esc(v))).collect()
}

/// A button in a form of its own.
fn button(action: &str, token: &str, label: &str, class: &str, fields: &[(&str, &str)]) -> String {
    form(action, token, &format!(r#"{}<button class="pill {class}">{}</button>"#, hidden(fields), esc(label)))
}

fn day(t: &str) -> String {
    local(t).map(|t| t.format("%-d %B").to_string()).unwrap_or_default()
}

fn time(t: &str) -> String {
    local(t)
        .map(|t| {
            if t.date_naive() == Local::now().date_naive() {
                t.format("%H:%M").to_string()
            } else {
                t.format("%-d %B, %H:%M").to_string()
            }
        })
        .unwrap_or_default()
}

/// The sign before a sentence next to its icon: only deleting has one, the icon tells the rest.
fn sign(kind: Kind) -> &'static str {
    if kind == Kind::Delete { "⚠️ " } else { "" }
}

fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Read => r#"<span class="sheet-icon sheet-icon--look" aria-hidden="true"></span>"#,
        _ => r#"<span class="sheet-icon sheet-icon--change" aria-hidden="true"></span>"#,
    }
}

fn kind_of(s: &str) -> Kind {
    match s {
        "change" => Kind::Change,
        "delete" => Kind::Delete,
        _ => Kind::Read,
    }
}

/// A fixed value as the sentence shows it.
fn shown(v: &Value) -> String {
    v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())
}

fn base(c: &Contact) -> String {
    format!("/contacts/{}/work", c.device_id)
}

fn head(c: &Contact, sub: &str) -> String {
    let who = c.display_name();
    format!(
        r#"<header class="head head--sheet"><div class="head__top"><div class="head__who"><span class="avatar avatar--l" aria-hidden="true">{initial}</span><div><h1 class="head__name">{title}</h1><span class="head__sub">{sub}</span></div></div></div></header>"#,
        initial = esc(&initial(&who)),
        title = esc(&text::on_computer(&who)),
        sub = esc(sub),
    )
}

fn shell(c: &Contact, url: String, live: Option<u64>, back: (&str, &str), body: String) -> Page {
    Page {
        nav: Nav::None,
        kind: "sheet",
        url,
        live,
        side: true,
        body: format!(
            r#"<div class="sheet work"><p class="back"><a href="{}">{}</a></p>{}{body}</div>"#,
            esc(back.0),
            esc(back.1),
            head(c, &text::work_sub(&c.display_name())),
        ),
    }
}

fn contact_of(shared: &Shared, id: &str) -> anyhow::Result<Option<Contact>> {
    Ok(shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted))
}

/// Why the person cannot work on the contact's computer, or `None` if they can.
pub(super) fn why_not(shared: &Shared, c: &Contact) -> anyhow::Result<Option<String>> {
    let who = c.display_name();
    Ok(if !c.verified {
        Some(text::work_not_checked(&who))
    } else if shared.lacks_person(&c.device_id) {
        Some(text::work_old_klopf(&who))
    } else if work::may_work(shared, c)? {
        None
    } else if let Some(id) = crate::proto::link::parse_device_id(&c.device_id)
        && crate::daemon::agents::known_agents(shared, id).is_none()
    {
        Some(text::work_asking(&who))
    } else {
        Some(text::work_not_allowed(&who))
    })
}

// ---------- the page ----------

pub(super) fn page(shared: &Shared, id: &str, view: View) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let Some(c) = contact_of(shared, id)? else {
        return super::ui::contact_page(shared, id, Default::default());
    };
    let who = c.display_name();
    let back = (format!("/contacts/{}", c.device_id), text::BACK_TO_CONVERSATION);
    if let Some(why) = why_not(shared, &c)? {
        let body = format!(r#"<section class="sheet-card"><p>{}</p></section>"#, esc(&why));
        return Ok(shell(&c, base(&c), Some(rev), (&back.0, back.1), body));
    }
    let token = shared.token();
    // The first visit asks what the person may do there, once.
    let requests = work::requests(shared, &c.device_id)?;
    if !requests.iter().any(|r| r.asked == work::Asked::Toolbox) {
        let _ = work::ask_toolbox(shared, &c)?;
    }
    let tools = work::known_tools(shared, &c.device_id)?;
    let calls = work::calls(shared, &c.device_id)?;
    let tasks = work::tasks(shared, &c.device_id)?;

    // 1. Your tasks there.
    let mut rows = String::new();
    for t in tasks.iter().filter(|t| t.state != TaskState::Ended) {
        rows.push_str(&task_rows(&c, token, t, &tools, &calls, &view));
    }
    let ended: Vec<&Task> = tasks.iter().filter(|t| t.state == TaskState::Ended).collect();
    for t in ended.iter().rev().take(3) {
        rows.push_str(&format!(
            r#"<div class="sheet-row"><p class="quiet">{}</p></div>"#,
            esc(&text::work_task_ended(&t.name))
        ));
    }
    if tasks.is_empty() {
        rows = format!(r#"<p class="quiet">{}</p>"#, esc(&text::no_task_yet(&who)));
    }
    let tasks_card = format!(
        r#"<section class="sheet-card" id="tasks"><h2 class="sheet-title">{}</h2>{rows}{}</section>"#,
        esc(text::YOUR_TASKS_THERE),
        note_for(&view, "tasks"),
    );

    // 2. Look at any time.
    let looks_card = if work::may_look(shared, &c) {
        let ask = button(&format!("{}/looks", base(&c)), token, text::SEE_WHAT_YOU_MAY_LOOK, "small", &[]);
        let rows = match work::looks(shared, &c.device_id)? {
            None => String::new(),
            Some(looks) if looks.is_empty() => format!(r#"<p class="quiet">{}</p>"#, esc(&text::looks_none(&who))),
            Some(looks) => looks.iter().map(|l| look_row(&c, token, l, &calls, &view)).collect(),
        };
        format!(
            r#"<section class="sheet-card" id="looks"><h2 class="sheet-title">{title}</h2><div class="sheet-row"><div class="grow"><p class="quiet">{why}</p></div>{ask}</div>{rows}{note}</section>"#,
            title = esc(text::LOOK_ANY_TIME),
            why = esc(&text::look_why(&who)),
            note = note_for(&view, "looks"),
        )
    } else {
        String::new()
    };

    // 3. What Ben approved for you.
    // As the contact's computer last told it, with what the contact approved since.
    let told = work::toolbox(shared, &c.device_id)?;
    let approved = match (told, tools.is_empty()) {
        (None, true) => format!(r#"<p class="quiet">{}</p>"#, esc(&text::approved_not_yet(&who))),
        (Some(_), true) => format!(r#"<p class="quiet">{}</p>"#, esc(&text::approved_none(&who))),
        (told, false) => {
            let at = told.map(|(at, _)| at).unwrap_or_default();
            let new = format!("{}/new", base(&c));
            let rows: String = tools
                .values()
                .map(|t| {
                    let users: Vec<&str> = tasks
                        .iter()
                        .filter(|k| k.open() && k.ops.iter().any(|o| o.tool == t.name))
                        .map(|k| k.name.as_str())
                        .collect();
                    let change = button(&format!("{new}/edit"), token, text::CHANGE_IT, "small", &[("tool", &t.name)]);
                    let (away, used) = if users.is_empty() {
                        (button(&format!("{new}/away"), token, text::TAKE_AWAY, "small", &[("tool", &t.name)]), String::new())
                    } else {
                        (String::new(), format!(r#"<p class="quiet">{}</p>"#, esc(&text::thing_used_by(&users))))
                    };
                    format!(
                        r#"<div class="sheet-row">{}<div class="grow"><span>{}{}</span>{used}</div><div class="replies">{change}{away}</div></div>"#,
                        icon(t.kind),
                        sign(t.kind),
                        esc(&t.sentence(&Default::default()))
                    )
                })
                .collect();
            let as_of = if at.is_empty() {
                String::new()
            } else {
                format!(r#"<p class="quiet">{}</p>"#, esc(&text::approved_as_of(&who, &day(&at))))
            };
            format!("{as_of}{rows}")
        }
    };
    let approved_card = format!(
        r#"<section class="sheet-card" id="approved"><div class="sheet-row"><div class="grow"><h2 class="sheet-title">{title}</h2></div>{ask}</div>{approved}{note}</section>"#,
        title = esc(&text::approved_for_you(&who)),
        ask = button(&format!("{}/toolbox", base(&c)), token, text::ASK_AGAIN, "small", &[]),
        note = note_for(&view, "approved"),
    );

    // 4. Ask for more.
    let draft = work::draft(shared, &c.device_id)?;
    let parts = draft.tools.len()
        + draft.remove.len()
        + usize::from(draft.task.is_some())
        + usize::from(draft.change.is_some());
    let waiting = if parts > 0 {
        format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3></div><a class="pill pill--primary small" href="{}/new#draft">{}</a></div>"#,
            esc(&text::draft_waits(parts)),
            base(&c),
            esc(text::OPEN_THE_DRAFT)
        )
    } else {
        String::new()
    };
    let more = format!(
        r#"<section class="sheet-card" id="more"><h2 class="sheet-title">{title}</h2>{waiting}<div class="sheet-row"><div class="grow"><h3>{things}</h3><p class="quiet">{things_why}</p></div><a class="pill small" href="{base}/new#thing">{things}</a></div><div class="sheet-row"><div class="grow"><h3>{task}</h3><p class="quiet">{task_why}</p></div><a class="pill small" href="{base}/new#task">{task}</a></div></section>"#,
        title = esc(text::ASK_FOR_MORE),
        things = esc(text::NEW_THINGS_TO_DO),
        things_why = esc(&text::new_things_why(&who)),
        task = esc(text::A_NEW_TASK),
        task_why = esc(text::A_NEW_TASK_WHY),
        base = base(&c),
    );

    let live = (view.note.is_none() && view.ask_end.is_none() && view.typed.is_none()).then_some(rev);
    Ok(shell(&c, base(&c), live, (&back.0, back.1), format!("{tasks_card}{looks_card}{approved_card}{more}")))
}

/// One task: its head, a row for each thing it may do, and its two buttons.
fn task_rows(
    c: &Contact,
    token: &str,
    t: &Task,
    tools: &BTreeMap<String, Tool>,
    calls: &[work::Call],
    view: &View,
) -> String {
    let who = c.display_name();
    let state = match t.state {
        TaskState::Asked => text::task_waits(&who),
        TaskState::Locked => text::task_locked(&who),
        _ => t.ends_at.as_deref().map(|e| text::task_until(&day(e))).unwrap_or_default(),
    };
    let purpose =
        if t.purpose.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(&t.purpose)) };
    let mut out = format!(
        r#"<div class="sheet-row work-task"><div class="grow"><h3>{}</h3>{purpose}<p class="quiet">{}</p></div></div>"#,
        esc(&t.name),
        esc(&state)
    );
    let running = t.state == TaskState::Running;
    for op in &t.ops {
        let agent = t.agent.as_deref().unwrap_or_default();
        out.push_str(&op_row(c, token, agent, op, tools.get(&op.tool), running, calls, view));
    }
    if t.state != TaskState::Asked {
        let base = base(c);
        let buttons = if view.ask_end.as_deref() == Some(t.name.as_str()) {
            format!(
                r#"<p class="ask-line">{}</p><div class="replies replies--left">{}<a class="pill small" href="{base}#tasks">{}</a></div>"#,
                esc(&text::end_task_ask(&t.name, &who)),
                button(
                    &format!("{base}/end"),
                    token,
                    text::YES_END_TASK,
                    "pill--lock small",
                    &[("task", &t.name), ("step", "do")]
                ),
                esc(text::NO_KEEP),
            )
        } else {
            format!(
                r#"<div class="replies replies--left">{}{}</div>"#,
                button(&format!("{base}/change"), token, text::CHANGE_THE_TASK, "small", &[("task", &t.name)]),
                button(&format!("{base}/end"), token, text::END_THE_TASK, "small", &[("task", &t.name)]),
            )
        };
        out.push_str(&format!(r#"<div class="sheet-row work-task__end">{buttons}</div>"#));
    }
    out
}

/// A thing a task may do: its sentence, its open values, "Do it", and what came of it last.
#[allow(clippy::too_many_arguments)]
fn op_row(
    c: &Contact,
    token: &str,
    agent: &str,
    op: &OpSpec,
    tool: Option<&Tool>,
    running: bool,
    calls: &[work::Call],
    view: &View,
) -> String {
    let who = c.display_name();
    let fixed: BTreeMap<String, String> = op.fix.iter().map(|(k, v)| (k.clone(), shown(v))).collect();
    let (kind, sentence) = match tool {
        Some(t) => (t.kind, t.sentence(&fixed)),
        None => (Kind::Read, op.tool.clone()),
    };
    let hint = if tool.is_none() {
        format!(r#"<p class="quiet">{}</p>"#, esc(&text::unknown_thing(&who)))
    } else {
        String::new()
    };
    let doing = if running {
        let inputs: Vec<Input> = tool
            .map(|t| {
                t.params.iter().filter(|(k, _)| !op.fix.contains_key(*k)).map(|(k, p)| Input::of_param(k, p)).collect()
            })
            .unwrap_or_default();
        do_form(c, token, agent, &op.tool, &inputs, view)
    } else {
        String::new()
    };
    let last = last_call(&who, calls, agent, &op.tool);
    format!(
        r#"<div class="sheet-row work-op">{icon}<div class="grow"><span>{sign}{sentence}</span>{hint}</div>{doing}{last}</div>"#,
        icon = icon(kind),
        sign = sign(kind),
        sentence = esc(&sentence),
    )
}

fn look_row(c: &Contact, token: &str, l: &OpHelp, calls: &[work::Call], view: &View) -> String {
    let kind = kind_of(&l.kind);
    let inputs: Vec<Input> = l.params.iter().map(|(k, p)| Input::of_help(k, p)).collect();
    let label = pieces(&l.label)
        .map(|parts| {
            parts
                .iter()
                .map(|p| match p {
                    Piece::Text(t) => (*t).to_owned(),
                    Piece::Slot(s) => format!("‹{s}›"),
                })
                .collect::<String>()
        })
        .unwrap_or_else(|| l.label.clone());
    format!(
        r#"<div class="sheet-row work-op">{icon}<div class="grow"><span>{sign}{label}</span></div>{form}{last}</div>"#,
        icon = icon(kind),
        sign = sign(kind),
        label = esc(&label),
        form = do_form(c, token, DIAGNOSE_AGENT, &l.op, &inputs, view),
        last = last_call(&c.display_name(), calls, DIAGNOSE_AGENT, &l.op),
    )
}

/// One value to fill in before "Do it".
struct Input {
    name: String,
    /// `number`, `date`, `select`, `textarea` or `text`.
    control: &'static str,
    min: Option<i64>,
    max: Option<i64>,
    choices: Vec<String>,
    default: Option<String>,
    hint: Option<String>,
}

impl Input {
    fn of_param(name: &str, p: &Param) -> Input {
        let mut i = Input {
            name: name.to_owned(),
            control: "text",
            min: None,
            max: None,
            choices: vec![],
            default: p.default.as_ref().map(shown),
            hint: None,
        };
        match &p.ty {
            ParamType::Int { min, max } => {
                (i.control, i.min, i.max) = ("number", Some(*min), Some(*max));
            }
            ParamType::Enum { values } => (i.control, i.choices) = ("select", values.clone()),
            ParamType::Date => i.control = "date",
            ParamType::Text { max_len } => (i.control, i.max) = ("textarea", Some(*max_len)),
            ParamType::Ip | ParamType::Cidr | ParamType::Word { .. } => i.hint = Some(p.ty.expected()),
        }
        i
    }

    fn of_help(name: &str, p: &crate::tasks::call::ParamHelp) -> Input {
        let control = match p.ty.as_str() {
            "int" => "number",
            "date" => "date",
            "text" => "textarea",
            _ => "text",
        };
        Input {
            name: name.to_owned(),
            control,
            min: None,
            max: None,
            choices: vec![],
            default: p.default.as_ref().map(shown),
            hint: Some(p.expected.clone()),
        }
    }

    fn html(&self, id: &str, typed: Option<&str>) -> String {
        let name = format!("v-{}", self.name);
        let value = typed.map(str::to_owned).or_else(|| self.default.clone()).unwrap_or_default();
        let hint = self.hint.as_deref().map(|h| format!(r#" title="{}""#, esc(h))).unwrap_or_default();
        let control = match self.control {
            "select" => {
                let options: String = self
                    .choices
                    .iter()
                    .map(|o| {
                        format!(
                            r#"<option value="{v}"{sel}>{v}</option>"#,
                            v = esc(o),
                            sel = if *o == value { " selected" } else { "" }
                        )
                    })
                    .collect();
                format!(r#"<select id="{id}" name="{name}">{options}</select>"#)
            }
            "textarea" => format!(
                r#"<textarea id="{id}" name="{name}" rows="2"{max}>{v}</textarea>"#,
                max = self.max.map(|m| format!(r#" maxlength="{m}""#)).unwrap_or_default(),
                v = esc(&value)
            ),
            control => format!(
                r#"<input id="{id}" type="{control}" name="{name}" value="{v}"{min}{max}{hint} autocomplete="off" autocapitalize="none" spellcheck="false">"#,
                v = esc(&value),
                min = self.min.map(|m| format!(r#" min="{m}""#)).unwrap_or_default(),
                max = self.max.map(|m| format!(r#" max="{m}""#)).unwrap_or_default(),
            ),
        };
        format!(r#"<label class="work-value" for="{id}"><span>{}</span>{control}</label>"#, esc(&self.name))
    }
}

/// "Do it", with a field for each open value.
fn do_form(c: &Contact, token: &str, agent: &str, op: &str, inputs: &[Input], view: &View) -> String {
    let typed = view
        .typed("do")
        .filter(|f| f.get("agent").map(String::as_str) == Some(agent))
        .filter(|f| f.get("op").map(String::as_str) == Some(op));
    let fields: String = inputs
        .iter()
        .map(|i| {
            let id = format!("v-{agent}-{op}-{}", i.name);
            i.html(&id, typed.and_then(|f| f.get(&format!("v-{}", i.name))).map(String::as_str))
        })
        .collect();
    let mine = typed.is_some();
    let note = if mine { note_for(view, "do") } else { String::new() };
    form(
        &format!("{}/do", base(c)),
        token,
        &format!(
            r#"{}<div class="work-do">{fields}<button class="pill pill--primary small">{}</button></div>{note}"#,
            hidden(&[("agent", agent), ("op", op)]),
            esc(text::DO_IT)
        ),
    )
}

/// What came of the last time the person did this.
fn last_call(who: &str, calls: &[work::Call], agent: &str, op: &str) -> String {
    let Some(call) = calls.iter().rev().find(|c| c.agent == agent && c.op == op) else { return String::new() };
    let (line, output) = match &call.outcome {
        None => (text::sent_at(&time(&call.sent_at), who), None),
        Some(CallOutcome::NotDelivered { .. }) => (text::not_delivered(who), None),
        Some(CallOutcome::Answered(a)) => {
            let at = time(call.answered_at.as_deref().unwrap_or(&call.sent_at));
            let said = text::work_call_result(a, who);
            let line = if a.ok { text::done_at(&at, &said) } else { text::not_done_at(&at, &said) };
            (line, a.output.as_deref().filter(|o| !o.trim().is_empty()))
        }
    };
    let output = output
        .map(|o| {
            format!(
                r#"<details class="more" open><summary>{}</summary><pre class="code">{}</pre></details>"#,
                esc(&text::computer_said(who)),
                esc(o.trim_end())
            )
        })
        .unwrap_or_default();
    format!(r#"<div class="work-last"><p class="quiet">{}</p>{output}</div>"#, esc(&line))
}

// ---------- the page's actions ----------

pub(super) async fn work_get(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    if let Some(d) = crate::proto::link::parse_device_id(&id) {
        crate::daemon::agents::ask_soon(&shared, d);
    }
    render(&shared, page(&shared, &id, View::default()))
}

pub(super) async fn work_post(
    State(shared): State<Arc<Shared>>,
    Path((id, action)): Path<(String, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    render(&shared, act(&shared, &id, &action, &f))
}

fn act(shared: &Shared, id: &str, action: &str, f: &HashMap<String, String>) -> anyhow::Result<Page> {
    let Some(c) = contact_of(shared, id)? else { return page(shared, id, View::default()) };
    if why_not(shared, &c)?.is_some() {
        return page(shared, id, View::default());
    }
    let who = c.display_name();
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
    let view = match action {
        "do" => match values_of(shared, &c, get("agent"), get("op"), f)? {
            Err(why) => View::again("do", why, f),
            Ok(values) => match work::call(shared, &c, get("agent"), get("op"), &values)? {
                Ok(_) => View::said(
                    if get("agent") == DIAGNOSE_AGENT { "looks" } else { "tasks" },
                    text::did_sent(&who),
                    true,
                ),
                Err(e) => View::again("do", text::draft_not_sent(&e.to_string()), f),
            },
        },
        "end" if get("step") != "do" => View { ask_end: Some(get("task").to_owned()), ..Default::default() },
        "end" => match work::end(shared, &c, get("task"))? {
            Ok(_) => View::said("tasks", text::end_task_sent(get("task"), &who), true),
            Err(e) => View::said("tasks", text::draft_not_sent(&e.to_string()), false),
        },
        "change" => {
            let Some(t) =
                work::tasks(shared, &c.device_id)?.into_iter().rev().find(|t| t.name == get("task") && t.open())
            else {
                return page(shared, id, View::default());
            };
            let mut d = work::draft(shared, &c.device_id)?;
            d.change = Some(TaskPart { name: t.name, ops: t.ops, ..Default::default() });
            work::save_draft(shared, &c.device_id, &d)?;
            return draft_page(shared, id, View::default(), "#change");
        }
        "toolbox" => match work::ask_toolbox(shared, &c)? {
            Ok(_) => View::said("approved", text::asked_again(&who), true),
            Err(e) => View::said("approved", text::draft_not_sent(&e.to_string()), false),
        },
        "looks" => match work::ask_looks(shared, &c)? {
            Ok(_) => View::said("looks", text::asked_again(&who), true),
            Err(e) => View::said("looks", text::draft_not_sent(&e.to_string()), false),
        },
        _ => View::default(),
    };
    page(shared, id, view)
}

/// The values typed for a call, checked as far as the person's side knows the thing.
fn values_of(
    shared: &Shared,
    c: &Contact,
    agent: &str,
    op: &str,
    f: &HashMap<String, String>,
) -> anyhow::Result<Result<BTreeMap<String, Value>, String>> {
    let typed = |k: &str| f.get(&format!("v-{k}")).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    let mut out = BTreeMap::new();
    if agent == DIAGNOSE_AGENT {
        let looks = work::looks(shared, &c.device_id)?.unwrap_or_default();
        let Some(look) = looks.into_iter().find(|l| l.op == op) else { return Ok(Ok(out)) };
        for (k, p) in look.params {
            match typed(&k) {
                Some(v) if p.ty == "int" => {
                    out.insert(k, v.parse::<i64>().map(Value::from).unwrap_or(Value::String(v)));
                }
                Some(v) => {
                    out.insert(k, Value::String(v));
                }
                None if p.default.is_some() => {}
                None => return Ok(Err(text::fill_in(&k))),
            }
        }
        return Ok(Ok(out));
    }
    let task = work::tasks(shared, &c.device_id)?.into_iter().find(|t| t.agent.as_deref() == Some(agent));
    let tools = work::known_tools(shared, &c.device_id)?;
    let (Some(task), Some(tool)) = (task, tools.get(op)) else { return Ok(Ok(out)) };
    let fixed = task.ops.iter().find(|o| o.tool == op).map(|o| o.fix.clone()).unwrap_or_default();
    for (k, p) in tool.params.iter().filter(|(k, _)| !fixed.contains_key(*k)) {
        match typed(k) {
            Some(v) => match p.ty.accept(&Value::String(v)) {
                Ok(v) => {
                    let v = match p.ty {
                        ParamType::Int { .. } => v.parse::<i64>().map(Value::from).unwrap_or(Value::String(v)),
                        _ => Value::String(v),
                    };
                    out.insert(k.clone(), v);
                }
                Err(expected) => return Ok(Err(text::value_must_be(k, &expected))),
            },
            None if p.default.is_some() => {}
            None => return Ok(Err(text::fill_in(k))),
        }
    }
    Ok(Ok(out))
}

// ---------- the draft ----------

pub(super) async fn draft_get(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    render(&shared, draft_page(&shared, &id, View::default(), ""))
}

pub(super) async fn draft_post(
    State(shared): State<Arc<Shared>>,
    Path((id, action)): Path<(String, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    if action == "send" {
        match place_written(&shared, &id).await {
            Ok(None) => {}
            Ok(Some(why)) => {
                let view = View::said("draft", text::draft_not_sent(&why), false);
                return render(&shared, draft_page(&shared, &id, view, "#draft"));
            }
            Err(e) => return render(&shared, Err(e)),
        }
    }
    if action == "write" || action == "stop" {
        return render(&shared, write_act(&shared, &id, &action, &f));
    }
    render(&shared, draft_act(&shared, &id, &action, &f))
}

/// "Write it with Claude Code" and "Stop": the run of the person's AI program for this
/// draft (SPEC-WRITE). Only these two forms start and end one.
fn write_act(shared: &Arc<Shared>, id: &str, action: &str, f: &HashMap<String, String>) -> anyhow::Result<Page> {
    let Some(c) = contact_of(shared, id)? else { return page(shared, id, View::default()) };
    if why_not(shared, &c)?.is_some() {
        return page(shared, id, View::default());
    }
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
    let view = match action {
        "write" => match writing::start(shared, &c, get("program"), get("words"))? {
            Ok(()) => View::default(),
            Err(why) => View::again("write", why, f),
        },
        _ => {
            writing::stop(shared, &c.device_id);
            View::default()
        }
    };
    draft_page(shared, id, view, "#write")
}

/// Before "Send to Ben": the programs written in the form go into Klopf's folder, and Ben's
/// Klopf learns of the share. `Some` is why that failed, for the person.
async fn place_written(shared: &Arc<Shared>, id: &str) -> anyhow::Result<Option<String>> {
    let Some(c) = contact_of(shared, id)? else { return Ok(None) };
    if why_not(shared, &c)?.is_some() {
        return Ok(None);
    }
    Ok(work::place_written(shared, &c).await?.err())
}

/// The program text of the form, as it is kept.
fn text_of(f: &HashMap<String, String>) -> String {
    written::clean(f.get("text").map(String::as_str).unwrap_or_default())
}

fn draft_act(shared: &Shared, id: &str, action: &str, f: &HashMap<String, String>) -> anyhow::Result<Page> {
    let Some(c) = contact_of(shared, id)? else { return page(shared, id, View::default()) };
    if why_not(shared, &c)?.is_some() {
        return page(shared, id, View::default());
    }
    let who = c.display_name();
    // The person acts on the draft: the sentence about the last run of their AI program goes.
    shared.writing.forget(&c.device_id);
    let mut d = work::draft(shared, &c.device_id)?;
    let (view, anchor) = match action {
        "thing" => match thing_of(shared, &c, f)? {
            Err(why) => (View::again("thing", why, f), "#thing"),
            Ok(tool) => {
                let before = (d.tools.iter().find(|t| t.name == tool.name).cloned(), d.texts.get(&tool.name).cloned());
                d.tools.retain(|t| t.name != tool.name);
                d.remove.retain(|n| *n != tool.name);
                d.texts.remove(&tool.name);
                if tool.source.as_deref().and_then(written::name_of).is_some() {
                    d.texts.insert(tool.name.clone(), text_of(f));
                }
                // What an AI program wrote and the person changed says so.
                if let Some(mark) = d.written_by.get_mut(&tool.name)
                    && before != (Some(tool.clone()), d.texts.get(&tool.name).cloned())
                {
                    mark.changed = true;
                }
                d.tools.push(tool);
                work::save_draft(shared, &c.device_id, &d)?;
                (View::said("draft", text::ADDED_TO_DRAFT, true), "#draft")
            }
        },
        "task" | "change" => {
            let change = action == "change";
            let tools = available(shared, &c, &d)?;
            let name =
                if change { d.change.as_ref().map(|t| t.name.clone()).unwrap_or_default() } else { String::new() };
            match task_of(f, &tools, change, &name) {
                Err(why) => (
                    View::again(if change { "change" } else { "task" }, why, f),
                    if change { "#change" } else { "#task" },
                ),
                Ok(t) => {
                    if change {
                        d.change = Some(t);
                    } else {
                        d.task = Some(t);
                    }
                    work::save_draft(shared, &c.device_id, &d)?;
                    (View::said("draft", text::ADDED_TO_DRAFT, true), "#draft")
                }
            }
        }
        "edit" => {
            let name = f.get("tool").map(String::as_str).unwrap_or_default();
            let tool = match d.tools.iter().find(|t| t.name == name) {
                Some(t) => Some(t.clone()),
                None => work::known_tools(shared, &c.device_id)?.remove(name),
            };
            match tool {
                Some(t) => {
                    let mut fields = fields_of(&t, &task_folders(shared, &c)?);
                    if t.source.as_deref().and_then(written::name_of).is_some() {
                        let text = d.texts.get(name).cloned().or_else(|| written::sent(shared, &c.device_id, name));
                        fields.insert("folder".into(), written::LABEL.into());
                        fields.insert("text".into(), text.unwrap_or_default());
                    }
                    (View { typed: Some(("thing", fields)), ..Default::default() }, "#thing")
                }
                None => (View::default(), ""),
            }
        }
        "away" => {
            let name = f.get("tool").cloned().unwrap_or_default();
            if work::known_tools(shared, &c.device_id)?.contains_key(&name) {
                d.tools.retain(|t| t.name != name);
                d.texts.remove(&name);
                d.written_by.remove(&name);
                if !d.remove.contains(&name) {
                    d.remove.push(name);
                }
                work::save_draft(shared, &c.device_id, &d)?;
                (View::said("draft", text::ADDED_TO_DRAFT, true), "#draft")
            } else {
                (View::default(), "#draft")
            }
        }
        "remove" => {
            match f.get("part").map(String::as_str).unwrap_or_default() {
                "task" => d.task = None,
                "change" => d.change = None,
                part if part.starts_with("away:") => {
                    let name = part.trim_start_matches("away:");
                    d.remove.retain(|n| n != name);
                }
                part => {
                    let name = part.strip_prefix("tool:").unwrap_or_default();
                    d.tools.retain(|t| t.name != name);
                    d.texts.remove(name);
                    d.written_by.remove(name);
                }
            }
            work::save_draft(shared, &c.device_id, &d)?;
            (View::default(), "#draft")
        }
        "discard" => {
            work::save_draft(shared, &c.device_id, &Draft::default())?;
            return page(shared, id, View::said("tasks", text::DRAFT_THROWN_AWAY, true));
        }
        "send" => match work::send_draft(shared, &c)? {
            Ok(()) => return page(shared, id, View::said("tasks", text::draft_sent(&who), true)),
            Err(e) => (View::said("draft", text::draft_not_sent(&e.to_string()), false), "#draft"),
        },
        _ => (View::default(), ""),
    };
    draft_page(shared, id, view, anchor)
}

/// The things a task may do: what the contact approved, and the new ones in the draft.
fn available(shared: &Shared, c: &Contact, d: &Draft) -> anyhow::Result<BTreeMap<String, Tool>> {
    let mut tools = work::known_tools(shared, &c.device_id)?;
    for name in &d.remove {
        tools.remove(name);
    }
    for t in &d.tools {
        tools.insert(t.name.clone(), t.clone());
    }
    Ok(tools)
}

/// The folders the person shares with the contact's computer for tasks.
fn task_folders(shared: &Shared, c: &Contact) -> anyhow::Result<Vec<String>> {
    Ok(shared
        .store
        .active_given_grants(&c.device_id)?
        .into_iter()
        .filter(|g| g.own_agent == PERSON && (g.peer_agent == TASKS_AGENT || g.peer_agent == ALL))
        .map(|g| g.label)
        // Klopf's own folder is "Written here" in the form, not a folder to pick a file from.
        .filter(|l| l != written::LABEL)
        .collect())
}

fn draft_page(shared: &Shared, id: &str, view: View, anchor: &str) -> anyhow::Result<Page> {
    let Some(c) = contact_of(shared, id)? else { return page(shared, id, View::default()) };
    if why_not(shared, &c)?.is_some() {
        return page(shared, id, View::default());
    }
    let who = c.display_name();
    let token = shared.token();
    let d = work::draft(shared, &c.device_id)?;
    let tools = available(shared, &c, &d)?;
    let base = base(&c);
    let new = format!("{base}/new");

    // What goes to Ben.
    let take_out = |part: &str| button(&format!("{new}/remove"), token, text::TAKE_OUT, "small", &[("part", part)]);
    let known = work::known_tools(shared, &c.device_id)?;
    let mut rows = String::new();
    for t in &d.tools {
        let program = t.source.as_deref();
        let is_written = program.and_then(written::name_of).is_some();
        let mark = d.written_by.get(&t.name);
        let shown = match d.texts.get(&t.name) {
            Some(text) if is_written => format!(
                r#"<details class="program"{}><summary>{}</summary><pre class="code">{}</pre></details>"#,
                if mark.is_some() { " open" } else { "" },
                esc(text::SHOW_PROGRAM),
                esc(text)
            ),
            _ => String::new(),
        };
        // What an AI program wrote: who, from which words, what it is and what it assumed,
        // with the hint words the other person will see.
        let shown = match mark {
            Some(m) => {
                let by = Program::parse(&m.program).map(Program::shown).unwrap_or(&m.program);
                let line = |class: &str, text: String| {
                    if text.is_empty() { String::new() } else { format!(r#"<p class="{class}">{}</p>"#, esc(&text)) }
                };
                let uses = toolbox::hint_words(d.texts.get(&t.name).map(String::as_str).unwrap_or_default());
                format!(
                    r#"<div class="written-by" data-written-by="{program}">{by}{words}{kind}{note}{uses}</div>{shown}"#,
                    program = esc(&m.program),
                    by = line("written-by__who", text::written_by(by, m.changed)),
                    words = line("quiet", text::written_from(&m.words)),
                    kind = line("written-by__kind", text::written_kind(t.kind.sign(), t.kind.as_str())),
                    note = line("quiet", if m.note.is_empty() { String::new() } else { text::written_note(&m.note) }),
                    uses = line("quiet", if uses.is_empty() { String::new() } else { text::written_uses(&uses) }),
                )
            }
            None => shown,
        };
        rows.push_str(&format!(
            r#"<div class="sheet-row">{icon}<div class="grow"><h3>{sign}{sentence}</h3><p class="quiet">{what}</p>{shown}</div>{change}{out}</div>"#,
            icon = icon(t.kind),
            sign = sign(t.kind),
            sentence = esc(&t.sentence(&Default::default())),
            what = esc(&text::draft_thing(program, is_written, known.contains_key(&t.name))),
            change = button(&format!("{new}/edit"), token, text::CHANGE_IT, "small", &[("tool", &t.name)]),
            out = take_out(&format!("tool:{}", t.name)),
        ));
    }
    for name in &d.remove {
        let (kind, sentence) = match known.get(name) {
            Some(t) => (t.kind, t.sentence(&Default::default())),
            None => (Kind::Read, name.clone()),
        };
        rows.push_str(&format!(
            r#"<div class="sheet-row">{icon}<div class="grow"><h3>{sign}{sentence}</h3><p class="quiet">{what}</p></div>{out}</div>"#,
            icon = icon(kind),
            sign = sign(kind),
            sentence = esc(&sentence),
            what = esc(&text::draft_take_away(&who)),
            out = take_out(&format!("away:{name}")),
        ));
    }
    let ops_list = |ops: &[OpSpec]| -> String {
        let items: String = ops
            .iter()
            .map(|o| {
                let fixed: BTreeMap<String, String> = o.fix.iter().map(|(k, v)| (k.clone(), shown(v))).collect();
                let (sign, s) = match tools.get(&o.tool) {
                    Some(t) => (t.kind.sign(), t.sentence(&fixed)),
                    None => ("", o.tool.clone()),
                };
                format!("<li>{sign} {}</li>", esc(&s))
            })
            .collect();
        format!(r#"<ul class="work-ops">{items}</ul>"#)
    };
    if let Some(t) = &d.task {
        let purpose =
            if t.purpose.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(&t.purpose)) };
        rows.push_str(&format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3>{purpose}{}</div>{}</div>"#,
            esc(&text::draft_task(&t.name, t.days.unwrap_or(1))),
            ops_list(&t.ops),
            take_out("task"),
        ));
    }
    if let Some(t) = &d.change {
        rows.push_str(&format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3>{}</div>{}</div>"#,
            esc(&text::draft_change(&t.name, t.days)),
            ops_list(&t.ops),
            take_out("change"),
        ));
    }
    let send = if d.is_empty() {
        format!(r#"<p class="quiet">{}</p>"#, esc(text::DRAFT_EMPTY))
    } else {
        format!(
            r#"<div class="sheet-row"><div class="replies replies--left">{}{}</div></div>"#,
            button(&format!("{new}/send"), token, &text::send_to(&who), "pill--primary", &[]),
            button(&format!("{new}/discard"), token, text::THROW_DRAFT_AWAY, "", &[]),
        )
    };
    let draft_card = format!(
        r#"<section class="sheet-card" id="draft"><h2 class="sheet-title">{}</h2>{rows}{send}{}</section>"#,
        esc(&text::what_goes_to(&who)),
        note_for(&view, "draft"),
    );

    let (write_card, writing_now) = write_form(shared, &c, token, &new, &view);
    let thing_card = thing_form(shared, &c, token, &new, &view)?;
    let task_card = task_form(&c, token, &new, &tools, &view, None);
    let change_card = match &d.change {
        Some(t) => task_form(&c, token, &new, &tools, &view, Some(t)),
        None => String::new(),
    };
    // While the person's AI program writes, the page shows by itself what it wrote.
    let mut p = shell(
        &c,
        format!("{new}{anchor}"),
        writing_now.then(|| shared.rev()),
        (&base, text::BACK_TO_WORK),
        format!("{draft_card}{change_card}{write_card}{thing_card}{task_card}"),
    );
    p.url = format!("{new}{anchor}");
    Ok(p)
}

// ---------- let your AI write it ----------

/// The card "Let your AI write it" above the form, and whether a run for this contact is
/// in progress. Rendering it starts no program: what is found is read from the `PATH`.
fn write_form(shared: &Shared, c: &Contact, token: &str, new: &str, view: &View) -> (String, bool) {
    let card = |body: String| {
        format!(
            r#"<section class="sheet-card work-form" id="write"><h2 class="sheet-title">{}</h2>{body}</section>"#,
            esc(text::WRITE_TITLE)
        )
    };
    if let Some((contact, program)) = shared.writing.running()
        && contact == c.device_id
    {
        let body = format!(
            r#"<p class="writing" role="status" data-program="{}"><span class="writing__dot" aria-hidden="true"></span>{}</p><p class="hint">{}</p>{}{}"#,
            program.command(),
            esc(&text::writing_now(program.shown())),
            esc(text::WRITING_NOW_HINT),
            button(&format!("{new}/stop"), token, text::WRITE_STOP, "", &[]),
            note_for(view, "write"),
        );
        return (card(body), true);
    }
    let mut programs: Vec<Program> = writers::offered(shared).into_iter().map(|(p, _)| p).collect();
    if programs.is_empty() {
        let body = format!(
            r##"<p class="quiet">{} <a href="/advanced#writers-card">{}</a></p>{}"##,
            esc(text::WRITE_NONE_FOUND),
            esc(text::WRITE_WHERE_KLOPF_LOOKS),
            note_for(view, "write"),
        );
        return (card(body), false);
    }
    // The program chosen last comes first.
    if let Some(choice) = writing::choice(shared) {
        programs.sort_by_key(|p| *p != choice);
    }
    // What the person typed, or the words of a run that kept nothing.
    let last = if view.note.is_none() { shared.writing.last(&c.device_id) } else { None };
    let (words, note, again) = match (view.typed("write"), &last) {
        (Some(f), _) => (f.get("words").cloned().unwrap_or_default(), note_for(view, "write"), false),
        (None, Some(Ended::Failed { words, why, .. })) => {
            (words.clone(), format!(r#"<p class="feedback bad" role="status">{}</p>"#, esc(why)), true)
        }
        (None, Some(Ended::Wrote { program, things })) => (
            String::new(),
            format!(r#"<p class="feedback ok" role="status">{}</p>"#, esc(&text::wrote(program.shown(), *things))),
            false,
        ),
        (None, None) => (String::new(), String::new(), false),
    };
    let buttons: String = programs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            format!(
                r#"<button class="pill{}" name="program" value="{}">{}</button>"#,
                if i == 0 { " pill--primary" } else { "" },
                p.command(),
                esc(&if again { text::write_again_with(p.shown()) } else { text::write_with(p.shown()) })
            )
        })
        .collect();
    let shown: Vec<&str> = programs.iter().map(|p| p.shown()).collect();
    let unchecked: Vec<&str> = programs.iter().filter(|p| !p.checked()).map(|p| p.shown()).collect();
    let untested = if unchecked.is_empty() {
        String::new()
    } else {
        format!(r#"<p class="hint">{}</p>"#, esc(&text::write_untested(&unchecked)))
    };
    let body = format!(
        r#"<label for="write-words">{label}</label><textarea id="write-words" name="words" rows="3" maxlength="{max}" placeholder="{example}">{words}</textarea>
<div class="replies replies--left">{buttons}</div>{note}
<p class="hint">{hint}</p><p class="hint">{draft}</p>{untested}"#,
        label = esc(text::WRITE_WORDS),
        max = crate::write::MAX_WORDS,
        example = esc(text::WRITE_WORDS_EXAMPLE),
        words = esc(&words),
        hint = esc(&text::write_hint(&shown)),
        draft = esc(text::WRITE_HINT_DRAFT),
    );
    (card(form(&format!("{new}/write"), token, &body)), false)
}

// ---------- a new thing to do ----------

const VALUE_KINDS: &[(&str, &str)] = &[
    ("word", text::VALUE_WORD),
    ("int", text::VALUE_INT),
    ("enum", text::VALUE_ENUM),
    ("date", text::VALUE_DATE),
    ("ip", text::VALUE_IP),
    ("cidr", text::VALUE_CIDR),
    ("text", text::VALUE_TEXT),
];

/// The values in braces of the sentence and the command, in order, without `{program}`.
fn slots(label: &str, run: &[String]) -> Result<Vec<String>, &'static str> {
    let mut out: Vec<String> = vec![];
    for s in std::iter::once(label).chain(run.iter().map(String::as_str)) {
        let Some(parts) = pieces(s) else {
            return Err(if s.contains(['{', '}']) && valid_braces(s) {
                text::THING_BAD_VALUE_NAME
            } else {
                text::THING_BAD_BRACES
            });
        };
        for p in parts {
            if let Piece::Slot(n) = p
                && n != toolbox::PROGRAM
                && !out.iter().any(|o| o == n)
            {
                out.push(n.to_owned());
            }
        }
    }
    Ok(out)
}

/// Whether each brace opens and closes in pairs, whatever the name in them.
fn valid_braces(s: &str) -> bool {
    let mut open = false;
    for ch in s.chars() {
        match ch {
            '{' if open => return false,
            '{' => open = true,
            '}' if !open => return false,
            '}' => open = false,
            _ => {}
        }
    }
    !open
}

fn run_of(f: &HashMap<String, String>) -> Vec<String> {
    f.get("run")
        .map(|r| r.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

fn thing_of(shared: &Shared, c: &Contact, f: &HashMap<String, String>) -> anyhow::Result<Result<Tool, String>> {
    let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
    let label = get("label");
    if label.is_empty() {
        return Ok(Err(text::THING_NEEDS_SENTENCE.into()));
    }
    let run = run_of(f);
    let slots = match slots(&label, &run) {
        Ok(s) => s,
        Err(why) => return Ok(Err(why.into())),
    };
    let name = get("name");
    if !valid_name(&name) || name == toolbox::HELP {
        return Ok(Err(text::THING_BAD_NAME.into()));
    }
    if run.is_empty() {
        return Ok(Err(text::THING_NEEDS_COMMAND.into()));
    }
    let program = format!("{{{}}}", toolbox::PROGRAM);
    if run[0] != program && (!run[0].starts_with('/') || run[0].contains(['{', '}'])) {
        return Ok(Err(text::THING_FIRST_PART.into()));
    }
    // "/bin/ls ../" on one line would be one program of that name, which does not exist.
    if let Some((program, rest)) = run[0].split_once(char::is_whitespace)
        && run[0] != program
    {
        let parts: Vec<&str> = std::iter::once(program).chain(rest.split_whitespace()).collect();
        return Ok(Err(text::thing_one_part_per_line(&parts)));
    }
    let (folder, file) = (get("folder"), get("file"));
    let uses_program = run.contains(&program);
    let source = if folder == written::LABEL {
        if !uses_program {
            return Ok(Err(text::THING_NEEDS_PROGRAM_LINE.into()));
        }
        let text = text_of(f);
        if text.is_empty() {
            return Ok(Err(text::THING_NEEDS_TEXT.into()));
        }
        if let Err(why) = written::check(&text) {
            return Ok(Err(why));
        }
        Some(written::source(&name))
    } else if folder.is_empty() {
        if uses_program {
            return Ok(Err(text::THING_PROGRAM_NOT_CHOSEN.into()));
        }
        None
    } else {
        if !uses_program {
            return Ok(Err(text::THING_NEEDS_PROGRAM_LINE.into()));
        }
        let source = format!("{folder}/{}", file.trim_start_matches('/'));
        match crate::daemon::tasks::shared_file(shared, PERSON, c, &source)? {
            Err(why) => return Ok(Err(why)),
            Ok(bytes) => {
                if let Err(why) = toolbox::check_program(&bytes, &crate::tasks::sha256_hex(&bytes)) {
                    return Ok(Err(format!("{source}: {why}")));
                }
            }
        }
        Some(source)
    };
    // Each value needs its kind; the first time, the form asks for them.
    if slots.iter().any(|s| !f.contains_key(&format!("kind-{s}"))) {
        return Ok(Err(text::SAY_EACH_VALUE.into()));
    }
    let mut params = BTreeMap::new();
    let mut stdin = None;
    for s in &slots {
        let at = |k: &str| get(&format!("{k}-{s}"));
        let num = |k: &str| at(k).parse::<i64>().ok();
        let ty = match at("kind").as_str() {
            "int" => {
                let (min, max) = (num("min").unwrap_or(0), num("max").unwrap_or(i64::from(u32::MAX)));
                if min > max {
                    return Ok(Err(text::thing_value_error(s, text::THING_BAD_RANGE)));
                }
                ParamType::Int { min, max }
            }
            "enum" => {
                let values: Vec<String> =
                    at("values").split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned).collect();
                let ty = ParamType::Enum { values };
                if ty.check().is_err() {
                    return Ok(Err(text::thing_value_error(s, text::THING_BAD_CHOICES)));
                }
                ty
            }
            "date" => ParamType::Date,
            "ip" => ParamType::Ip,
            "cidr" => ParamType::Cidr,
            "text" => {
                if run.iter().any(|a| a.contains(&format!("{{{s}}}"))) {
                    return Ok(Err(text::THING_TEXT_IN_COMMAND.into()));
                }
                if stdin.is_some() {
                    return Ok(Err(text::THING_ONE_TEXT.into()));
                }
                stdin = Some(s.clone());
                ParamType::Text { max_len: num("len").unwrap_or(4_096).clamp(1, toolbox::MAX_TEXT_LEN) }
            }
            _ => ParamType::Word { max_len: num("len").map(|n| n.clamp(1, toolbox::MAX_WORD_LEN)) },
        };
        let default = match at("default") {
            d if d.is_empty() => None,
            d => match ty.accept(&Value::String(d)) {
                Ok(v) => Some(match ty {
                    ParamType::Int { .. } => v.parse::<i64>().map(Value::from).unwrap_or(Value::String(v)),
                    _ => Value::String(v),
                }),
                Err(expected) => {
                    return Ok(Err(text::thing_value_error(s, &format!("{} {expected}.", text::VALUE_DEFAULT))));
                }
            },
        };
        params.insert(s.clone(), Param { ty, default });
    }
    let tool = Tool {
        name,
        kind: match get("kind").as_str() {
            "change" => Kind::Change,
            "delete" => Kind::Delete,
            _ => Kind::Read,
        },
        label,
        run,
        source,
        sha256: None,
        params,
        stdin,
        // The form has no field for these: a thing that came with them keeps them.
        timeout: get("timeout").parse().ok(),
        max_output: get("max_output").parse().ok(),
    };
    // The remaining rules, with a stand-in for the program's sha256, which is taken when sent.
    let mut checked = tool.clone();
    if checked.source.is_some() {
        checked.sha256 = Some("0".repeat(64));
    }
    if let Err(why) = checked.check() {
        return Ok(Err(why));
    }
    Ok(Ok(tool))
}

/// The form's fields for an approved thing, so that it can be changed.
fn fields_of(t: &Tool, folders: &[String]) -> HashMap<String, String> {
    let mut f = HashMap::new();
    let mut put = |k: String, v: String| {
        f.insert(k, v);
    };
    put("edit".into(), t.name.clone());
    put("name".into(), t.name.clone());
    put("label".into(), t.label.clone());
    put("kind".into(), t.kind.as_str().into());
    put("run".into(), t.run.join("\n"));
    if let Some(timeout) = t.timeout {
        put("timeout".into(), timeout.to_string());
    }
    if let Some(max_output) = t.max_output {
        put("max_output".into(), max_output.to_string());
    }
    if let Some(source) = &t.source
        && let Some(folder) = folders.iter().find(|l| source.starts_with(&format!("{l}/")))
    {
        put("folder".into(), folder.clone());
        put("file".into(), source[folder.len() + 1..].to_owned());
    }
    for (s, p) in &t.params {
        let (kind, extra): (&str, Vec<(&str, String)>) = match &p.ty {
            ParamType::Int { min, max } => ("int", vec![("min", min.to_string()), ("max", max.to_string())]),
            ParamType::Enum { values } => ("enum", vec![("values", values.join(", "))]),
            ParamType::Date => ("date", vec![]),
            ParamType::Ip => ("ip", vec![]),
            ParamType::Cidr => ("cidr", vec![]),
            ParamType::Text { max_len } => ("text", vec![("len", max_len.to_string())]),
            ParamType::Word { max_len } => ("word", max_len.map(|n| vec![("len", n.to_string())]).unwrap_or_default()),
        };
        put(format!("kind-{s}"), kind.into());
        for (k, v) in extra {
            put(format!("{k}-{s}"), v);
        }
        if let Some(d) = &p.default {
            put(format!("default-{s}"), shown(d));
        }
    }
    f
}

fn thing_form(shared: &Shared, c: &Contact, token: &str, new: &str, view: &View) -> anyhow::Result<String> {
    let who = c.display_name();
    let empty = HashMap::new();
    let f = view.typed("thing").unwrap_or(&empty);
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    let kind = get("kind");
    let edit = get("edit");
    let radio = |value: &str, label: &str, on: bool| {
        format!(
            r#"<label class="radio"><input type="radio" name="kind" value="{value}"{}> {}</label>"#,
            if on { " checked" } else { "" },
            esc(label)
        )
    };
    let folders = task_folders(shared, c)?;
    let program = {
        let chosen = get("folder");
        let options: String = [("", text::NO_PROGRAM_OF_MINE), (written::LABEL, text::WRITTEN_HERE)]
            .into_iter()
            .chain(folders.iter().map(|l| (l.as_str(), l.as_str())))
            .map(|(v, l)| {
                format!(
                    r#"<option value="{}"{}>{}</option>"#,
                    esc(v),
                    if chosen == v { " selected" } else { "" },
                    esc(l)
                )
            })
            .collect();
        // Without a folder shared for tasks, a file of the person's own needs one first.
        let share = if folders.is_empty() {
            format!(
                r#"<p class="hint work-share">{} <a href="/contacts/{}/share?advanced=1&amp;to=tasks">{}</a></p>"#,
                esc(&text::share_for_tasks(&who)),
                esc(&c.device_id),
                esc(text::SHARE_A_FOLDER_SHORT)
            )
        } else {
            String::new()
        };
        format!(
            r##"<div class="work-program"><div class="pair"><div><label for="thing-folder">{}</label><select id="thing-folder" name="folder">{options}</select></div><div class="work-file"><label for="thing-file">{}</label><input id="thing-file" name="file" value="{}" placeholder="cert-expiry.sh" autocomplete="off" autocapitalize="none" spellcheck="false"></div></div><div class="work-text"><label for="thing-text">{}</label><textarea id="thing-text" name="text" rows="10" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="#!/bin/sh&#10;">{}</textarea><p class="hint">{}</p></div>{share}</div>"##,
            esc(text::THING_PROGRAM),
            esc(text::THING_FILE),
            esc(&get("file")),
            esc(text::THING_TEXT),
            esc(&get("text")),
            esc(text::THING_TEXT_HINT),
        )
    };
    // The values in braces, once the sentence or the command has some.
    let slots = slots(&get("label"), &run_of(f)).unwrap_or_default();
    let values = if slots.is_empty() {
        String::new()
    } else {
        let one = |s: &String| {
            let at = |k: &str| get(&format!("{k}-{s}"));
            let chosen = at("kind");
            let options: String = VALUE_KINDS
                .iter()
                .map(|(v, l)| {
                    format!(r#"<option value="{v}"{}>{}</option>"#, if chosen == *v { " selected" } else { "" }, esc(l))
                })
                .collect();
            let input = |k: &str, label: &str, ty: &str, class: &str| {
                format!(
                    r#"<label class="work-value {class}"><span>{}</span><input type="{ty}" name="{k}-{s}" value="{}" autocomplete="off" autocapitalize="none" spellcheck="false"></label>"#,
                    esc(label),
                    esc(&at(k)),
                    s = esc(s)
                )
            };
            format!(
                r#"<fieldset class="work-slot"><legend>{{{name}}}</legend><div class="work-do"><label class="work-value"><span>{is}</span><select name="kind-{name}">{options}</select></label>{min}{max}{choices}{len}{default}</div></fieldset>"#,
                name = esc(s),
                is = esc(text::THING_KIND),
                min = input("min", text::VALUE_FROM, "number", "work-value--int"),
                max = input("max", text::VALUE_TO, "number", "work-value--int"),
                choices = input("values", text::VALUE_CHOICES, "text", "work-value--enum"),
                len = input("len", text::VALUE_MAX_LEN, "number", "work-value--len"),
                default = input("default", text::VALUE_DEFAULT, "text", ""),
            )
        };
        format!(
            r#"<h3>{}</h3><p class="hint">{}</p>{}"#,
            esc(text::THING_VALUES),
            esc(text::THING_VALUES_HINT),
            slots.iter().map(one).collect::<String>()
        )
    };
    let submit = text::ADD_TO_DRAFT;
    let body = format!(
        r#"<label for="thing-label">{sentence}</label><input id="thing-label" name="label" value="{label}" maxlength="120" autocomplete="off" placeholder="Read when the certificate of {{domain}} expires">
<p class="hint">{sentence_hint}</p>
<fieldset><legend>{it}</legend><div class="radios">{read}{change}{delete}</div></fieldset>
<label for="thing-name">{name_label}</label><input id="thing-name" name="name" value="{name}" maxlength="32" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="cert_expiry"{readonly}>{edit_field}
<p class="hint">{name_hint}</p>
<label for="thing-run">{command}</label><textarea id="thing-run" name="run" rows="3" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="/bin/sh&#10;{{program}}&#10;{{domain}}">{run}</textarea>
<p class="hint">{command_hint}</p>
{program}{values}<div class="replies replies--left"><button class="pill pill--primary">{submit}</button></div>{note}"#,
        sentence = esc(text::THING_SENTENCE),
        label = esc(&get("label")),
        sentence_hint = esc(text::THING_SENTENCE_HINT),
        it = esc(text::THING_KIND),
        read = radio("read", text::KIND_LOOKS, kind != "change" && kind != "delete"),
        change = radio("change", text::KIND_CHANGES, kind == "change"),
        delete = radio("delete", text::KIND_DELETES, kind == "delete"),
        name_label = esc(text::THING_NAME),
        name = esc(&get("name")),
        name_hint = esc(&if edit.is_empty() { text::THING_NAME_HINT.to_owned() } else { text::thing_edit_hint(&who) }),
        readonly = if edit.is_empty() { "" } else { " readonly" },
        edit_field = {
            let kept: Vec<(&str, String)> = ["edit", "timeout", "max_output"]
                .into_iter()
                .map(|k| (k, get(k)))
                .filter(|(_, v)| !v.is_empty())
                .collect();
            hidden(&kept.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>())
        },
        command = esc(text::THING_COMMAND),
        run = esc(&get("run")),
        command_hint = esc(text::THING_COMMAND_HINT),
        submit = esc(submit),
        note = note_for(view, "thing"),
    );
    Ok(format!(
        r#"<section class="sheet-card work-form" id="thing"><h2 class="sheet-title">{}</h2>{}</section>"#,
        esc(if edit.is_empty() { text::A_NEW_THING } else { text::CHANGE_A_THING }),
        form(&format!("{new}/thing"), token, &body)
    ))
}

// ---------- a new task, a change ----------

fn task_of(
    f: &HashMap<String, String>,
    tools: &BTreeMap<String, Tool>,
    change: bool,
    name: &str,
) -> Result<TaskPart, String> {
    let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
    let name = if change { name.to_owned() } else { get("name") };
    if !valid_task_name(&name) {
        return Err(text::TASK_BAD_NAME.into());
    }
    let purpose = get("purpose");
    if !change && (purpose.chars().count() > MAX_PURPOSE || purpose.chars().any(char::is_control)) {
        return Err(text::TASK_BAD_PURPOSE.into());
    }
    let days = match get("days").parse::<u32>() {
        Ok(0) if change => None,
        Ok(d) if (1..=MAX_DAYS).contains(&d) => Some(d),
        Err(_) if change && get("days").is_empty() => None,
        _ => return Err(text::task_bad_days(MAX_DAYS)),
    };
    let mut ops = vec![];
    for (tool_name, tool) in tools {
        if !f.contains_key(&format!("op-{tool_name}")) {
            continue;
        }
        let mut fix = BTreeMap::new();
        for (p, param) in &tool.params {
            let v = get(&format!("fix-{tool_name}-{p}"));
            if v.is_empty() {
                continue;
            }
            match param.ty.accept(&Value::String(v)) {
                Ok(v) => {
                    let v = match param.ty {
                        ParamType::Int { .. } => v.parse::<i64>().map(Value::from).unwrap_or(Value::String(v)),
                        _ => Value::String(v),
                    };
                    fix.insert(p.clone(), v);
                }
                Err(expected) => return Err(text::value_must_be(p, &expected)),
            }
        }
        ops.push(OpSpec { tool: tool_name.clone(), fix, open: None });
    }
    if ops.is_empty() {
        return Err(text::TASK_NEEDS_THINGS.into());
    }
    Ok(TaskPart { name, agent: None, purpose: if change { String::new() } else { purpose }, days, ops })
}

/// "A new task", or with `change` the change of that task, filled in.
fn task_form(
    c: &Contact,
    token: &str,
    new: &str,
    tools: &BTreeMap<String, Tool>,
    view: &View,
    change: Option<&TaskPart>,
) -> String {
    let card = if change.is_some() { "change" } else { "task" };
    let typed = view.typed(card);
    let get = |k: &str| typed.and_then(|f| f.get(k)).cloned();
    let things: String = tools
        .values()
        .map(|t| {
            let op = change.and_then(|c| c.ops.iter().find(|o| o.tool == t.name));
            let on = match typed {
                Some(f) => f.contains_key(&format!("op-{}", t.name)),
                None => op.is_some(),
            };
            let values: String = t
                .params
                .keys()
                .map(|p| {
                    let key = format!("fix-{}-{p}", t.name);
                    let value = get(&key)
                        .or_else(|| op.and_then(|o| o.fix.get(p)).map(shown))
                        .unwrap_or_default();
                    format!(
                        r#"<label class="work-value"><span>{p}</span><input name="{key}" value="{v}" placeholder="{open}" autocomplete="off" autocapitalize="none" spellcheck="false"></label>"#,
                        p = esc(p),
                        key = esc(&key),
                        v = esc(&value),
                        open = esc(&text::left_open(p)),
                    )
                })
                .collect();
            let values = if values.is_empty() { String::new() } else { format!(r#"<div class="work-do">{values}</div>"#) };
            format!(
                r#"<div class="sheet-row work-op"><label class="tick"><input type="checkbox" name="op-{name}" value="1"{checked}> {sign} {sentence}</label>{values}</div>"#,
                name = esc(&t.name),
                checked = if on { " checked" } else { "" },
                sign = t.kind.sign(),
                sentence = esc(&t.sentence(&Default::default())),
            )
        })
        .collect();
    let things = if tools.is_empty() {
        format!(r#"<p class="quiet">{}</p>"#, esc(&text::task_no_things(&c.display_name())))
    } else {
        format!(r#"<h3>{}</h3><p class="hint">{}</p>{things}"#, esc(text::TASK_THINGS), esc(text::TASK_THINGS_HINT))
    };
    let (title, head, days_label, days, submit) = match change {
        Some(t) => (
            text::draft_change(&t.name, None),
            String::new(),
            text::TASK_DAYS_MORE,
            get("days").unwrap_or_else(|| t.days.map(|d| d.to_string()).unwrap_or_else(|| "0".into())),
            text::SAVE_THE_CHANGE,
        ),
        None => (
            text::A_NEW_TASK.to_owned(),
            format!(
                r#"<div class="pair"><div><label for="task-name">{name_label}</label><input id="task-name" name="name" value="{name}" maxlength="32" placeholder="proj-123" autocomplete="off" autocapitalize="none" spellcheck="false"><p class="hint">{hint}</p></div></div><label for="task-purpose">{purpose_label}</label><input id="task-purpose" name="purpose" value="{purpose}" maxlength="{max}" autocomplete="off">"#,
                name_label = esc(text::TASK_NAME),
                name = esc(&get("name").unwrap_or_default()),
                hint = esc(text::TASK_NAME_HINT),
                purpose_label = esc(text::TASK_PURPOSE),
                purpose = esc(&get("purpose").unwrap_or_default()),
                max = MAX_PURPOSE,
            ),
            text::TASK_DAYS,
            get("days").unwrap_or_else(|| "3".into()),
            text::ADD_TO_DRAFT,
        ),
    };
    let min = if change.is_some() { 0 } else { 1 };
    let body = format!(
        r#"{head}<label for="{card}-days">{days_label}</label><input class="field field--days" type="number" id="{card}-days" name="days" min="{min}" max="{MAX_DAYS}" value="{days}">{things}<div class="replies replies--left"><button class="pill pill--primary"{dis}>{submit}</button></div>{note}"#,
        days_label = esc(days_label),
        days = esc(&days),
        dis = if tools.is_empty() { " disabled" } else { "" },
        submit = esc(submit),
        note = note_for(view, card),
    );
    format!(
        r#"<section class="sheet-card work-form" id="{card}"><h2 class="sheet-title">{}</h2>{}</section>"#,
        esc(&title),
        form(&format!("{new}/{card}"), token, &body)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::call::CallAnswer;

    /// What a program on the contact's computer printed is text, never markup.
    #[test]
    fn output_from_the_other_computer_is_escaped() {
        let call = work::Call {
            id: "01X".into(),
            agent: "ben-proj-1".into(),
            op: "list_files".into(),
            values: Default::default(),
            sent_at: "2026-12-11T21:00:00Z".into(),
            outcome: Some(CallOutcome::Answered(CallAnswer {
                ok: true,
                output: Some("<script>alert(1)</script><img src=x onerror=alert(2)>".into()),
                ..Default::default()
            })),
            answered_at: Some("2026-12-11T21:00:01Z".into()),
        };
        let html = last_call("Ben", &[call], "ben-proj-1", "list_files");
        assert!(!html.contains("<script>") && !html.contains("<img"), "{html}");
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{html}");
    }
}
