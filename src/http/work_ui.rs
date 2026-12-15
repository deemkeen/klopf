//! The person's work on a contact's computer (SPEC-UI, U7): the page "On Ben's computer"
//! (`/contacts/{id}/work`) and the forms behind it (`/contacts/{id}/work/new`).
//!
//! One page: "What should Ben's computer do?", what goes to Ben next, and the one list of
//! what the person may do there. `/contacts/{id}/work/new` is only the form of one thing or
//! one task. Every form posts to `/contacts/{id}/work/{action}` or
//! `/contacts/{id}/work/new/{action}`, and the answer is the page again at the place where
//! something happened. Only these forms send as the person.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use axum::{
    Form,
    extract::{Path, Query, State},
    http::HeaderMap,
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
    pub(super) note: Option<(&'static str, String, bool)>,
    /// "End the task" asked for this task.
    pub(super) ask_end: Option<String>,
    /// "Throw away the whole draft" asked.
    pub(super) ask_discard: bool,
    /// The place on the page where something happened: the id the page goes to.
    pub(super) at: Option<String>,
    /// The fields of a form that is shown again: the card and what was typed.
    pub(super) typed: Option<(&'static str, HashMap<String, String>)>,
}

impl View {
    pub(super) fn said(card: &'static str, m: impl Into<String>, ok: bool) -> View {
        View { note: Some((card, m.into(), ok)), at: Some(card.into()), ..Default::default() }
    }

    pub(super) fn at(place: impl Into<String>) -> View {
        View { at: Some(place.into()), ..Default::default() }
    }

    pub(super) fn again(card: &'static str, m: impl Into<String>, f: &HashMap<String, String>) -> View {
        View { note: Some((card, m.into(), false)), typed: Some((card, f.clone())), ..Default::default() }
    }

    pub(super) fn typed(&self, card: &str) -> Option<&HashMap<String, String>> {
        self.typed.as_ref().filter(|(c, _)| *c == card).map(|(_, f)| f)
    }
}

pub(super) fn note_for(view: &View, card: &str) -> String {
    match &view.note {
        Some((c, m, ok)) if *c == card => {
            format!(r#"<p class="feedback {}" role="status">{}</p>"#, if *ok { "ok" } else { "bad" }, esc(m))
        }
        _ => String::new(),
    }
}

pub(super) fn hidden(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(k), esc(v))).collect()
}

/// A button in a form of its own.
pub(super) fn button(action: &str, token: &str, label: &str, class: &str, fields: &[(&str, &str)]) -> String {
    form(action, token, &format!(r#"{}<button class="pill {class}">{}</button>"#, hidden(fields), esc(label)))
}

fn day(t: &str) -> String {
    local(t).map(|t| t.format("%-d %B").to_string()).unwrap_or_default()
}

pub(super) fn time(t: &str) -> String {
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
pub(super) fn sign(kind: Kind) -> &'static str {
    if kind == Kind::Delete { "⚠️ " } else { "" }
}

pub(super) fn icon(kind: Kind) -> String {
    let (class, path) = match kind {
        Kind::Read => ("look", super::sheet::EYE),
        _ => ("change", super::sheet::PENCIL),
    };
    format!(r#"<span class="sheet-icon sheet-icon--{class}" aria-hidden="true">{}</span>"#, super::sheet::icon(path))
}

pub(super) fn kind_of(s: &str) -> Kind {
    match s {
        "change" => Kind::Change,
        "delete" => Kind::Delete,
        _ => Kind::Read,
    }
}

/// A fixed value as the sentence shows it.
pub(super) fn shown(v: &Value) -> String {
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

fn shell(shared: &Shared, c: &Contact, url: String, live: Option<u64>, back: (&str, &str), body: String) -> Page {
    // A tool for this contact is in the making in "Ask Klopf": the way back there.
    let chat = if shared.chat.making().is_some_and(|m| m.who.as_deref() == Some(c.device_id.as_str())) {
        format!(
            r##"<p class="back back--chat"><a href="/chat#last">{}</a> <span class="quiet">{}</span></p>"##,
            esc(text::BACK_TO_ASK_KLOPF),
            esc(&text::chat_making_here(&c.display_name()))
        )
    } else {
        String::new()
    };
    // A card led here: the way back to it.
    let chat = format!("{chat}{}", super::chat_about::way_back(shared, c, !chat.is_empty()));
    Page {
        nav: Nav::None,
        kind: "sheet",
        url,
        live,
        side: true,
        body: format!(
            r#"<div class="sheet work"><p class="back"><a href="{}">{}</a></p>{chat}{}{body}</div>"#,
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
    Ok(why(shared, c)?.map(|w| w.words(&c.display_name())))
}

/// Why the person cannot work on a contact's computer now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhyNot {
    /// No PIN check yet.
    NotChecked,
    /// The contact's Klopf is too old.
    OldKlopf,
    /// Klopf has not heard yet what the person may do there.
    NotKnown,
    /// The contact has not let the person propose.
    NotAllowed,
}

impl WhyNot {
    /// As the page "Work on Anna's computer" says it. That page asks the contact's computer
    /// when it opens, so "not known" reads there as "Klopf asks".
    pub(super) fn words(self, who: &str) -> String {
        match self {
            WhyNot::NotChecked => text::work_not_checked(who),
            WhyNot::OldKlopf => text::work_old_klopf(who),
            WhyNot::NotKnown => text::work_asking(who),
            WhyNot::NotAllowed => text::work_not_allowed(who),
        }
    }
}

/// Reads only what this computer knows: it asks nobody.
pub(super) fn why(shared: &Shared, c: &Contact) -> anyhow::Result<Option<WhyNot>> {
    Ok(if !c.verified {
        Some(WhyNot::NotChecked)
    } else if shared.lacks_person(&c.device_id) {
        Some(WhyNot::OldKlopf)
    } else if work::may_work(shared, c)? {
        None
    } else if let Some(id) = crate::proto::link::parse_device_id(&c.device_id)
        && crate::daemon::agents::known_agents(shared, id).is_none()
    {
        Some(WhyNot::NotKnown)
    } else {
        Some(WhyNot::NotAllowed)
    })
}

// ---------- the page ----------

/// The page: what goes to the contact next, the one list of what the person may do there, and
/// "What should Anna's computer do?". As long as there is nothing to do yet, the question
/// comes before the list.
pub(super) fn page(shared: &Shared, id: &str, view: View) -> anyhow::Result<Page> {
    show(shared, id, view, false)
}

/// `opened`: the person opened the page, so an old answer to what they may do is asked again.
fn show(shared: &Shared, id: &str, view: View, opened: bool) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let Some(c) = contact_of(shared, id)? else {
        return super::ui::contact_page(shared, id, Default::default());
    };
    let back = (format!("/contacts/{}", c.device_id), text::BACK_TO_CONVERSATION);
    if let Some(why) = why_not(shared, &c)? {
        let body = format!(r#"<section class="sheet-card"><p>{}</p></section>"#, esc(&why));
        return Ok(shell(shared, &c, base(&c), Some(rev), (&back.0, back.1), body));
    }
    work::ask_what_i_may(shared, &c, opened)?;
    let draft = draft_card(shared, &c, &view)?;
    let write = write_card(shared, &c, &view)?;
    let drafted = !work::draft(shared, &c.device_id)?.is_empty();
    let list_first = !drafted && can_do(shared, &c)? && !write_has_news(shared, &c, &view);
    let may = may_card(shared, &c, &view, list_first)?;
    // Nothing is pulled from under a question or a form that is shown again.
    let asks = view.ask_end.is_some() || view.ask_discard || view.typed.is_some();
    let url = match &view.at {
        Some(at) => format!("{}#{at}", base(&c)),
        None => base(&c),
    };
    let body = if list_first { format!("{draft}{may}{write}") } else { format!("{draft}{write}{may}") };
    Ok(shell(shared, &c, url, (!asks).then_some(rev), (&back.0, back.1), body))
}

/// Whether the list holds a thing the person may do or got approved.
fn can_do(shared: &Shared, c: &Contact) -> anyhow::Result<bool> {
    let given = work::given_back(&work::requests(shared, &c.device_id)?);
    let looks = if work::may_look(shared, c) { work::looks(shared, &c.device_id)? } else { None };
    Ok(looks.unwrap_or_default().iter().any(|l| !given.contains(&l.op))
        || work::tasks(shared, &c.device_id)?.iter().any(Task::open)
        || work::known_tools(shared, &c.device_id)?.keys().any(|name| !given.contains(name)))
}

/// Whether the card with the question shows more than its empty field: a program that writes,
/// what one answered, or what the person typed. Then it keeps the place at the top, where the
/// draft appears next.
fn write_has_news(shared: &Shared, c: &Contact, view: &View) -> bool {
    shared.writing.now(&c.device_id).is_some()
        || view.typed("write").is_some()
        || !note_for(view, "write").is_empty()
        || (view.note.is_none()
            && matches!(
                shared.writing.last(&c.device_id),
                Some(Ended::Failed { of: None, .. } | Ended::Refused { of: None, .. })
            ))
}

/// The id of a row: what "Do it" leads back to.
fn row_id(agent: &str, op: &str) -> String {
    format!("do-{agent}-{op}")
}

/// What the rows of the list are made from.
struct Known<'a> {
    c: &'a Contact,
    who: String,
    token: &'a str,
    tools: BTreeMap<String, Tool>,
    calls: Vec<work::Call>,
    tasks: Vec<Task>,
    /// The call answered last: only its output is open.
    newest: Option<String>,
    view: &'a View,
    /// The rows stand in a card of "Ask Klopf": "Do it" posts to this address, with the
    /// contact, and the rows have no other button.
    chat: Option<&'a str>,
}

/// "What you may do on Anna's computer": what one may look at any time, each task with its
/// things, what is approved and still lacks something, and what waits at the contact.
///
/// `first`: the card stands above the question, and leads down to it.
fn may_card(shared: &Shared, c: &Contact, view: &View, first: bool) -> anyhow::Result<String> {
    let requests = work::requests(shared, &c.device_id)?;
    let given = work::given_back(&requests);
    let ending: BTreeSet<&str> = requests
        .iter()
        .filter(|r| r.outcome.is_none())
        .filter_map(|r| if let work::Asked::End(name) = &r.asked { Some(name.as_str()) } else { None })
        .collect();
    let calls = work::calls(shared, &c.device_id)?;
    let newest = calls
        .iter()
        .filter(|k| k.op != toolbox::HELP && k.answered_at.is_some())
        .max_by_key(|k| k.answered_at.clone())
        .map(|k| k.id.clone());
    let k = Known {
        c,
        who: c.display_name(),
        token: shared.token(),
        tools: work::known_tools(shared, &c.device_id)?,
        calls,
        tasks: work::tasks(shared, &c.device_id)?,
        newest,
        view,
        chat: None,
    };
    let who = &k.who;
    let mut rows = String::new();

    // At any time.
    let looks = if work::may_look(shared, c) { work::looks(shared, &c.device_id)? } else { None };
    let looks: Vec<OpHelp> = looks.unwrap_or_default().into_iter().filter(|l| !given.contains(&l.op)).collect();
    if !looks.is_empty() {
        rows.push_str(&group(text::AT_ANY_TIME, &text::look_why(who), None));
        for l in &looks {
            rows.push_str(&look_row(&k, l));
        }
    }

    // In a task.
    for t in k.tasks.iter().filter(|t| t.open()) {
        rows.push_str(&task_rows(shared, &k, t, ending.contains(t.name.as_str()))?);
    }

    // Approved, and something is missing before it works.
    let in_task = |name: &str| {
        k.tasks.iter().any(|t| (t.open() || t.state == TaskState::Asked) && t.ops.iter().any(|o| o.tool == name))
    };
    let idle: Vec<&Tool> = k
        .tools
        .values()
        .filter(|t| !given.contains(&t.name) && !in_task(&t.name) && !looks.iter().any(|l| l.op == t.name))
        .collect();
    if !idle.is_empty() {
        rows.push_str(&group(text::APPROVED_IDLE, &text::approved_idle_why(who), None));
        for t in idle {
            let ended = k
                .tasks
                .iter()
                .rev()
                .find(|x| x.state == TaskState::Ended && x.ops.iter().any(|o| o.tool == t.name))
                .map(|x| format!(r#"<p class="quiet">{}</p>"#, esc(&text::work_task_ended(&x.name))))
                .unwrap_or_default();
            let ask = button(
                &format!("{}/new/with-task", base(c)),
                k.token,
                text::ASK_FOR_A_TASK,
                "small",
                &[("tool", &t.name)],
            );
            rows.push_str(&format!(
                r#"<div class="sheet-row work-op" id="thing-{}">{}<div class="grow"><span>{}{}</span>{ended}</div><div class="replies">{ask}{}{}</div></div>"#,
                esc(&t.name),
                icon(t.kind),
                sign(t.kind),
                esc(&t.sentence(&Default::default())),
                change_link(c, &t.name),
                give_back_button(&k, &t.name),
            ));
        }
    }

    // What waits at the contact, and what it did not approve last.
    let waits: String = requests.iter().filter(|r| r.outcome.is_none()).map(|r| waiting_row(&k, r)).collect();
    if !waits.is_empty() {
        rows.push_str(&group(&text::waits_at(who), "", None));
        rows.push_str(&waits);
    }
    if let Some(r) = requests.iter().rev().find(|r| !matches!(r.asked, work::Asked::Toolbox | work::Asked::End(_)))
        && r.outcome.is_some()
        && r.approved().is_none()
    {
        rows.push_str(&refused_row(&k, r));
    }

    let told = work::toolbox(shared, &c.device_id)?;
    if rows.is_empty() {
        let says = if told.is_none() { text::approved_not_yet(who) } else { text::may_do_nothing(who) };
        rows = format!(r#"<p class="quiet">{}</p>"#, esc(&says));
    }
    // The newer of the two answers the list is made from.
    let help = k.calls.iter().filter(|x| x.op == toolbox::HELP).filter_map(|x| x.answered_at.clone()).max();
    let at = told.map(|(at, _)| at).max(help);
    let as_of = at.map(|at| text::approved_as_of(who, &time(&at))).unwrap_or_default();
    Ok(format!(
        r#"<section class="sheet-card" id="may"><h2 class="sheet-title">{title}</h2>{new}{note}{rows}<div class="sheet-row work-again"><p class="quiet grow">{as_of}</p>{ask}</div></section>"#,
        title = esc(&text::your_work_there(who)),
        new = if first {
            format!(r##"<p class="to-write"><a href="#write">{}</a></p>"##, esc(text::SOMETHING_NEW))
        } else {
            String::new()
        },
        note = note_for(view, "may"),
        as_of = esc(&as_of),
        ask = button(&format!("{}/toolbox", base(c)), k.token, text::ASK_AGAIN, "small", &[]),
    ))
}

/// The head of a group of rows.
fn group(title: &str, why: &str, id: Option<&str>) -> String {
    let id = id.map(|i| format!(r#" id="{}""#, esc(i))).unwrap_or_default();
    let why = if why.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(why)) };
    format!(r#"<div class="sheet-row work-task"{id}><div class="grow"><h3>{}</h3>{why}</div></div>"#, esc(title))
}

/// "Change": the form with this thing, as it is in the draft or approved.
fn change_link(c: &Contact, tool: &str) -> String {
    format!(
        r#"<a class="pill small" href="{}/new?edit={}">{}</a>"#,
        base(c),
        esc(&super::ui::url_encode(tool)),
        esc(text::CHANGE_IT)
    )
}

fn give_back_button(k: &Known, tool: &str) -> String {
    button(&format!("{}/give-back", base(k.c)), k.token, text::GIVE_BACK, "small", &[("tool", tool)])
}

/// One task: its head, a row for each thing it may do, and its two buttons.
fn task_rows(shared: &Shared, k: &Known, t: &Task, ending: bool) -> anyhow::Result<String> {
    let who = &k.who;
    let state = match t.state {
        _ if ending => text::end_task_sent(&t.name, who),
        TaskState::Locked => text::task_locked(who),
        _ => t.ends_at.as_deref().map(|e| text::task_until(&day(e))).unwrap_or_default(),
    };
    let purpose =
        if t.purpose.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(&t.purpose)) };
    let mut out = format!(
        r#"<div class="sheet-row work-task" id="task-{name}"><div class="grow"><h3>{name}</h3>{purpose}<p class="quiet">{state}</p></div></div>"#,
        name = esc(&t.name),
        state = esc(&state)
    );
    let running = t.state == TaskState::Running && !ending;
    for op in &t.ops {
        out.push_str(&op_row(k, t.agent.as_deref().unwrap_or_default(), op, running));
    }
    if ending {
        return Ok(out);
    }
    let base = base(k.c);
    if k.view.ask_end.as_deref() != Some(t.name.as_str()) {
        out.push_str(&format!(
            r#"<div class="sheet-row work-task__end"><div class="replies replies--left"><a class="pill small" href="{base}/new?change={}">{}</a>{}</div></div>"#,
            esc(&super::ui::url_encode(&t.name)),
            esc(text::CHANGE_THE_TASK),
            button(&format!("{base}/end"), k.token, text::END_THE_TASK, "small", &[("task", &t.name)]),
        ));
        return Ok(out);
    }
    // Asked once more, with the things only this task uses: they can go with it.
    let things: Vec<String> = work::only_used_by(shared, &k.c.device_id, &t.name)?
        .iter()
        .map(|t| t.sentence(&Default::default()).trim_end_matches('.').to_owned())
        .collect();
    let tick = if things.is_empty() {
        String::new()
    } else {
        format!(
            r#"<label class="tick"><input type="checkbox" name="things" value="1" checked> <span>{}</span></label>"#,
            esc(&text::give_back_with_it(&things.join("; ")))
        )
    };
    out.push_str(&format!(
        r#"<div class="ask" role="alert"><p>{}</p>{}</div>"#,
        esc(&text::end_task_ask(&t.name, who)),
        form(
            &format!("{base}/end"),
            k.token,
            &format!(
                r#"{}{tick}<div class="replies replies--left"><button class="pill pill--lock small">{}</button><a class="pill small" data-swap href="{base}#task-{}">{}</a></div>"#,
                hidden(&[("task", &t.name), ("step", "do")]),
                esc(text::YES_END_TASK),
                esc(&t.name),
                esc(text::NO_KEEP),
            )
        ),
    ));
    Ok(out)
}

/// A thing a task may do: its sentence, its open values, "Do it", and what came of it last.
fn op_row(k: &Known, agent: &str, op: &OpSpec, running: bool) -> String {
    let tool = k.tools.get(&op.tool);
    let fixed: BTreeMap<String, String> = op.fix.iter().map(|(k, v)| (k.clone(), shown(v))).collect();
    let (kind, sentence) = match tool {
        Some(t) => (t.kind, t.sentence(&fixed)),
        None => (Kind::Read, op.tool.clone()),
    };
    let hint = if tool.is_none() {
        format!(r#"<p class="quiet">{}</p>"#, esc(&text::unknown_thing(&k.who)))
    } else {
        String::new()
    };
    let doing = if running {
        let inputs: Vec<Input> = tool
            .map(|t| {
                t.params.iter().filter(|(k, _)| !op.fix.contains_key(*k)).map(|(k, p)| Input::of_param(k, p)).collect()
            })
            .unwrap_or_default();
        do_form(k, agent, &op.tool, &inputs)
    } else {
        String::new()
    };
    let change = if tool.is_some() && k.chat.is_none() { change_link(k.c, &op.tool) } else { String::new() };
    format!(
        r#"<div class="sheet-row work-op" id="{id}">{icon}<div class="grow"><span>{sign}{sentence}</span>{hint}</div>{doing}{change}{last}</div>"#,
        id = esc(&row_id(agent, &op.tool)),
        icon = icon(kind),
        sign = sign(kind),
        sentence = esc(&sentence),
        last = last_call(&k.who, &k.calls, agent, &op.tool, k.newest.as_deref()),
    )
}

/// A look at any time. The thing can be given back when no task uses it.
fn look_row(k: &Known, l: &OpHelp) -> String {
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
    let users: Vec<&str> =
        k.tasks.iter().filter(|t| t.open() && t.ops.iter().any(|o| o.tool == l.op)).map(|t| t.name.as_str()).collect();
    let (give, used) = if !k.tools.contains_key(&l.op) || k.chat.is_some() {
        (String::new(), String::new())
    } else if users.is_empty() {
        (format!("{}{}", change_link(k.c, &l.op), give_back_button(k, &l.op)), String::new())
    } else {
        let links: Vec<String> =
            users.iter().map(|u| format!(r##"<a href="#task-{u}">{u}</a>"##, u = esc(u))).collect();
        let says = text::thing_used_by(&links);
        (change_link(k.c, &l.op), format!(r#"<p class="quiet">{says}</p>"#))
    };
    format!(
        r#"<div class="sheet-row work-op" id="{id}">{icon}<div class="grow"><span>{sign}{label}</span>{used}</div>{form}{give}{last}</div>"#,
        id = esc(&row_id(DIAGNOSE_AGENT, &l.op)),
        icon = icon(kind),
        sign = sign(kind),
        label = esc(&label),
        form = do_form(k, DIAGNOSE_AGENT, &l.op, &inputs),
        last = last_call(&k.who, &k.calls, DIAGNOSE_AGENT, &l.op, k.newest.as_deref()),
    )
}

/// The things and the task a request is about, each on a line.
fn request_lines(k: &Known, r: &work::Request) -> Vec<String> {
    let plain = |t: &Tool| t.sentence(&Default::default()).trim_end_matches('.').to_owned();
    match &r.asked {
        work::Asked::Propose(p) => {
            let mut out: Vec<String> = p.tools.iter().map(|t| format!("{}{}", sign(t.kind), plain(t))).collect();
            let gone: Vec<String> =
                p.remove.iter().map(|n| k.tools.get(n).map(&plain).unwrap_or_else(|| n.clone())).collect();
            if !gone.is_empty() {
                out.push(text::given_back(&gone.join("; ")));
            }
            out.extend(p.task.as_ref().map(|t| text::draft_task(&t.name, t.days.unwrap_or(1))));
            out
        }
        work::Asked::Change(t) => vec![text::draft_change(&t.name, t.days)],
        _ => vec![],
    }
}

/// A request the contact has not decided. The end of a task says so at the task.
fn waiting_row(k: &Known, r: &work::Request) -> String {
    let lines = request_lines(k, r);
    if lines.is_empty() {
        return String::new();
    }
    let at = time(&r.message.created_at);
    let state = if r.message.state == "queued" && r.message.tries > 0 {
        text::waits_for_computer(&k.who)
    } else if r.gives_back() {
        text::sent_at(&at, &k.who)
    } else {
        text::task_waits(&k.who, &at)
    };
    request_row(&lines, &state)
}

fn request_row(lines: &[String], state: &str) -> String {
    let items: String = lines.iter().map(|l| format!("<li>{}</li>", esc(l))).collect();
    format!(
        r#"<div class="sheet-row work-waits"><div class="grow"><ul class="work-ops">{items}</ul><p class="quiet">{}</p></div></div>"#,
        esc(state)
    )
}

/// What the contact did not approve, while it is the last thing the person asked for.
fn refused_row(k: &Known, r: &work::Request) -> String {
    use crate::tasks::proposal::state;
    let says = match &r.outcome {
        Some(work::Outcome::NotDelivered { .. }) => text::not_delivered(&k.who),
        Some(work::Outcome::Answered { answer, .. }) => match answer.state.as_str() {
            state::DECLINED => text::they_declined(&k.who),
            state::EXPIRED => text::work_refusal(crate::tasks::proposal::code::EXPIRED, None, &k.who),
            _ => text::klopf_refused_it(
                &k.who,
                &text::work_refusal(answer.error.as_deref().unwrap_or_default(), answer.reason.as_deref(), &k.who),
            ),
        },
        None => return String::new(),
    };
    format!("{}{}", group(text::NOT_APPROVED, "", None), request_row(&request_lines(k, r), &says))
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
fn do_form(k: &Known, agent: &str, op: &str, inputs: &[Input]) -> String {
    let typed = k
        .view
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
    let note = if mine { note_for(k.view, "do") } else { String::new() };
    // In a card of "Ask Klopf" the button says where: the card may stand far from the name.
    let (action, says, more) = match k.chat {
        Some(action) => {
            (action.to_owned(), text::chat_do_it_on(&k.who), hidden(&[("run", "1"), ("who", k.c.device_id.as_str())]))
        }
        None => (format!("{}/do", base(k.c)), text::DO_IT.to_owned(), String::new()),
    };
    form(
        &action,
        k.token,
        &format!(
            r#"{}{more}<div class="work-do">{fields}<button class="pill pill--primary small">{}</button></div>{note}"#,
            hidden(&[("agent", agent), ("op", op)]),
            esc(&says)
        ),
    )
}

/// What the person can do on a contact's computer now, for a card of "Ask Klopf": the rows
/// of the looks at any time and of each running task, as the work page has them, with "Do
/// it" posting to the card's own address. From what this computer holds: nobody is asked.
pub(super) struct Usable {
    /// The rows, or empty where nothing can be done now.
    pub rows: String,
    /// What is approved and in no running task: it lacks a task before it works.
    pub idle: Vec<String>,
    /// Tasks the contact has not decided on yet.
    pub asked: Vec<String>,
    /// Looks at any time are known from before, and the contact's computer has not said yet
    /// since Klopf started whether they still stand.
    pub looks_wait: bool,
    /// When the contact's computer last told what is approved.
    pub as_of: Option<String>,
}

pub(super) fn usable(shared: &Shared, c: &Contact, action: &str) -> anyhow::Result<Usable> {
    let requests = work::requests(shared, &c.device_id)?;
    let given = work::given_back(&requests);
    let ending: BTreeSet<&str> = requests
        .iter()
        .filter(|r| r.outcome.is_none())
        .filter_map(|r| if let work::Asked::End(name) = &r.asked { Some(name.as_str()) } else { None })
        .collect();
    let calls = work::calls(shared, &c.device_id)?;
    let newest = calls
        .iter()
        .filter(|k| k.op != toolbox::HELP && k.answered_at.is_some())
        .max_by_key(|k| k.answered_at.clone())
        .map(|k| k.id.clone());
    let view = View::default();
    let k = Known {
        c,
        who: c.display_name(),
        token: shared.token(),
        tools: work::known_tools(shared, &c.device_id)?,
        calls,
        tasks: work::tasks(shared, &c.device_id)?,
        newest,
        view: &view,
        chat: Some(action),
    };
    let mut rows = String::new();
    // Whether the contact still shows the looks is known only once its computer was heard
    // since Klopf started. Until then they are not offered, and not called task-only either.
    let stored: Vec<OpHelp> =
        work::looks(shared, &c.device_id)?.unwrap_or_default().into_iter().filter(|l| !given.contains(&l.op)).collect();
    let looks: Vec<OpHelp> = if work::may_look(shared, c) { stored.clone() } else { vec![] };
    let looks_wait = looks.is_empty() && !stored.is_empty();
    if !looks.is_empty() {
        rows.push_str(&group(text::AT_ANY_TIME, &text::look_why(&k.who), None));
        for l in &looks {
            rows.push_str(&look_row(&k, l));
        }
    }
    for t in k.tasks.iter().filter(|t| t.state == TaskState::Running && !ending.contains(t.name.as_str())) {
        let until = t.ends_at.as_deref().map(|e| text::task_until(&day(e))).unwrap_or_default();
        rows.push_str(&group(&text::chat_in_task(&t.name), &until, None));
        for op in &t.ops {
            rows.push_str(&op_row(&k, t.agent.as_deref().unwrap_or_default(), op, true));
        }
    }
    let in_task = |name: &str| {
        k.tasks.iter().any(|t| (t.open() || t.state == TaskState::Asked) && t.ops.iter().any(|o| o.tool == name))
    };
    let idle = k
        .tools
        .values()
        .filter(|t| !given.contains(&t.name) && !in_task(&t.name) && !stored.iter().any(|l| l.op == t.name))
        .map(|t| format!("{}{}", sign(t.kind), t.sentence(&Default::default())))
        .collect();
    let asked = k.tasks.iter().filter(|t| t.state == TaskState::Asked).map(|t| t.name.clone()).collect();
    let help = k.calls.iter().filter(|x| x.op == toolbox::HELP).filter_map(|x| x.answered_at.clone()).max();
    let as_of = work::toolbox(shared, &c.device_id)?.map(|(at, _)| at).max(help).map(|at| time(&at));
    Ok(Usable { rows, idle, asked, looks_wait, as_of })
}

/// "Do it" from a card of "Ask Klopf": the call of the work page, with its checks. `Err` is
/// a sentence for the person; then nothing was sent.
pub(super) fn do_call(shared: &Shared, c: &Contact, f: &HashMap<String, String>) -> anyhow::Result<Result<(), String>> {
    if let Some(why) = why_not(shared, c)? {
        return Ok(Err(why));
    }
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
    Ok(match values_of(shared, c, get("agent"), get("op"), f)? {
        Err(why) => Err(why),
        Ok(values) => match work::call(shared, c, get("agent"), get("op"), &values)? {
            Ok(_) => Ok(()),
            Err(e) => Err(text::draft_not_sent(&e.to_string())),
        },
    })
}

/// What a thing the person may do there is called, for the line that says what they pressed:
/// the look's label, or the tool's sentence with the values typed (`typed`, by the names of
/// the form's fields) and those the task fixes, as far as this computer knows it.
pub(super) fn thing_words(
    shared: &Shared,
    c: &Contact,
    agent: &str,
    op: &str,
    typed: &BTreeMap<String, String>,
) -> anyhow::Result<Option<String>> {
    if agent == DIAGNOSE_AGENT
        && let Some(l) = work::looks(shared, &c.device_id)?.unwrap_or_default().into_iter().find(|l| l.op == op)
    {
        return Ok(Some(l.label));
    }
    let mut values: BTreeMap<String, String> = typed
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix("v-")?.to_owned(), v.trim().to_owned())))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    let task = work::tasks(shared, &c.device_id)?.into_iter().find(|t| t.agent.as_deref() == Some(agent));
    if let Some(o) = task.as_ref().and_then(|t| t.ops.iter().find(|o| o.tool == op)) {
        values.extend(o.fix.iter().map(|(k, v)| (k.clone(), shown(v))));
    }
    Ok(work::known_tools(shared, &c.device_id)?.get(op).map(|t| t.sentence(&values)))
}

/// What came of the last time the person did this. Only the newest answer of the page is
/// open, so that the list stays short.
fn last_call(who: &str, calls: &[work::Call], agent: &str, op: &str, newest: Option<&str>) -> String {
    let Some(call) = calls.iter().rev().find(|c| c.agent == agent && c.op == op) else { return String::new() };
    let (line, output) = match &call.outcome {
        // In a task the contact may have chosen to be asked each time.
        None if agent != DIAGNOSE_AGENT => (text::sent_in_task(&time(&call.sent_at), who), None),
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
                r#"<details class="more" id="out-{}-{}"{}><summary>{}</summary><pre class="code output">{}</pre></details>"#,
                esc(agent),
                esc(op),
                if newest == Some(call.id.as_str()) { " open" } else { "" },
                esc(&text::computer_said(who)),
                esc(o.trim_end())
            )
        })
        .unwrap_or_default();
    format!(r#"<div class="work-last"><p class="quiet">{}</p>{output}</div>"#, esc(&line))
}

// ---------- the page's actions ----------

pub(super) async fn work_get(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Query(came): Query<super::chat_about::Came>,
    headers: HeaderMap,
) -> Response {
    came.keep(&shared, &id);
    if let Some(d) = crate::proto::link::parse_device_id(&id) {
        crate::daemon::agents::ask_soon(&shared, d);
    }
    let opened = !headers.contains_key("x-klopf-live");
    render(&shared, show(&shared, &id, View::default(), opened))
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
    let failed = |e: &str| View::said("may", text::draft_not_sent(e), false);
    let view = match action {
        "do" => {
            // The row says what came of it: no sentence elsewhere.
            let row = row_id(get("agent"), get("op"));
            let again = |why: String| View { at: Some(row.clone()), ..View::again("do", why, f) };
            match values_of(shared, &c, get("agent"), get("op"), f)? {
                Err(why) => again(why),
                Ok(values) => match work::call(shared, &c, get("agent"), get("op"), &values)? {
                    Ok(_) => View::at(row),
                    Err(e) => again(text::draft_not_sent(&e.to_string())),
                },
            }
        }
        "end" if get("step") != "do" => View {
            ask_end: Some(get("task").to_owned()),
            at: Some(format!("task-{}", get("task"))),
            ..Default::default()
        },
        "end" => {
            let things: Vec<String> = if f.contains_key("things") {
                work::only_used_by(shared, &c.device_id, get("task"))?.into_iter().map(|t| t.name).collect()
            } else {
                vec![]
            };
            match work::end(shared, &c, get("task"))? {
                Err(e) => failed(&e.to_string()),
                // The end goes first: a thing that a running task uses cannot be given back.
                Ok(_) if !things.is_empty() => match work::give_back(shared, &c, &things)? {
                    Err(e) => failed(&e.to_string()),
                    Ok(()) => View::said("may", text::end_task_sent(get("task"), &who), true),
                },
                Ok(_) => View::said("may", text::end_task_sent(get("task"), &who), true),
            }
        }
        "give-back" => {
            let name = get("tool");
            let Some(tool) = work::known_tools(shared, &c.device_id)?.remove(name) else {
                return page(shared, id, View::default());
            };
            let label = tool.sentence(&Default::default());
            // A version of it that waits in the draft would bring it back.
            let mut d = work::draft(shared, &c.device_id)?;
            if d.tools.iter().any(|t| t.name == name) {
                return page(shared, id, View::said("may", text::GIVE_BACK_IN_DRAFT, false));
            }
            match work::give_back(shared, &c, &[name.to_owned()])? {
                Ok(()) => {
                    d.remove.retain(|n| n != name);
                    work::drop_from_task(&mut d, name);
                    work::save_draft(shared, &c.device_id, &d)?;
                    View::said("may", text::given_back(label.trim_end_matches('.')) + ".", true)
                }
                Err(e) => failed(&e.to_string()),
            }
        }
        "toolbox" => {
            let looks = work::may_look(shared, &c).then(|| work::ask_looks(shared, &c)).transpose()?;
            match (work::ask_toolbox(shared, &c)?, looks) {
                (Err(e), _) | (_, Some(Err(e))) => failed(&e.to_string()),
                _ => View::said("may", text::asked_again(&who), true),
            }
        }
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

/// Which form `/work/new` shows.
enum Shown {
    /// A thing: a new one, or with `edit` the one of that short name.
    Thing { edit: Option<String> },
    /// The task of the draft, or a new one.
    Task,
    /// The change of a running task.
    Change(String),
}

pub(super) async fn draft_get(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let which = if let Some(name) = q.get("change") {
        Shown::Change(name.clone())
    } else if q.get("form").map(String::as_str) == Some("task") {
        Shown::Task
    } else {
        Shown::Thing { edit: q.get("edit").cloned() }
    };
    render(&shared, form_page(&shared, &id, which, View::default()))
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
                return render(&shared, page(&shared, &id, view));
            }
            Err(e) => return render(&shared, Err(e)),
        }
    }
    if ["write", "improve", "stop"].contains(&action.as_str()) {
        return render(&shared, write_act(&shared, &id, &action, &f));
    }
    render(&shared, draft_act(&shared, &id, &action, &f))
}

/// "Write it with Claude Code", "Let Claude Code change it" and "Stop": the run of the
/// person's AI program for this draft (SPEC-WRITE). Only these forms start and end one.
fn write_act(shared: &Arc<Shared>, id: &str, action: &str, f: &HashMap<String, String>) -> anyhow::Result<Page> {
    let Some(c) = contact_of(shared, id)? else { return page(shared, id, View::default()) };
    if why_not(shared, &c)?.is_some() {
        return page(shared, id, View::default());
    }
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
    let view = match action {
        "write" => match writing::start(shared, &c, get("program"), get("words"), None)? {
            Ok(()) => View::at("write"),
            Err(why) => View::again("write", why, f),
        },
        "improve" => {
            let place = thing_id(get("tool"));
            match writing::start(shared, &c, get("program"), get("words"), Some(get("tool")))? {
                Ok(()) => View::at(place),
                Err(why) => View { at: Some(place), ..View::again("improve", why, f) },
            }
        }
        _ => {
            let of = shared.writing.now(&c.device_id).and_then(|n| n.of);
            writing::stop(shared, &c.device_id);
            View::at(of.map(|n| thing_id(&n)).unwrap_or_else(|| "write".into()))
        }
    };
    page(shared, id, view)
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
pub(super) fn text_of(f: &HashMap<String, String>) -> String {
    written::clean(f.get("text").map(String::as_str).unwrap_or_default())
}

/// The row of a thing in the draft.
fn thing_id(name: &str) -> String {
    format!("draft-{name}")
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
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
    let view = match action {
        "thing" => {
            let tool = match thing_of(shared, &c, f)? {
                Ok(tool) => tool,
                Err(why) => {
                    let edit = f.get("edit").filter(|e| !e.is_empty()).cloned();
                    return form_page(shared, id, Shown::Thing { edit }, View::again("thing", why, f));
                }
            };
            let before = (d.tools.iter().find(|t| t.name == tool.name).cloned(), d.texts.get(&tool.name).cloned());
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
            let name = tool.name.clone();
            match d.tools.iter_mut().find(|t| t.name == name) {
                Some(old) => *old = tool,
                None => d.tools.push(tool),
            }
            work::cover(shared, &c.device_id, &mut d, &name, "")?;
            work::save_draft(shared, &c.device_id, &d)?;
            View::said("draft", text::ADDED_TO_DRAFT, true)
        }
        "task" | "change" => {
            let change = action == "change";
            let tools = available(shared, &c, &d)?;
            let name = if change { get("task").to_owned() } else { String::new() };
            match task_of(f, &tools, change, &name) {
                Err(why) => {
                    let (which, card) = if change { (Shown::Change(name), "change") } else { (Shown::Task, "task") };
                    return form_page(shared, id, which, View::again(card, why, f));
                }
                Ok(t) if change => d.change = Some(t),
                Ok(t) => (d.task, d.task_auto) = (Some(t), false),
            }
            work::save_draft(shared, &c.device_id, &d)?;
            View::said("draft", text::ADDED_TO_DRAFT, true)
        }
        "with-task" => {
            let tool = available(shared, &c, &d)?.remove(get("tool"));
            let Some(t) = tool else { return page(shared, id, View::default()) };
            work::add_to_task(shared, &c.device_id, &mut d, &t, "")?;
            work::save_draft(shared, &c.device_id, &d)?;
            View::said("draft", text::ADDED_TO_DRAFT, true)
        }
        "remove" => {
            match get("part") {
                "task" => (d.task, d.task_auto) = (None, false),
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
                    // An approved thing of that name stays in the task: only its new version goes.
                    if !work::known_tools(shared, &c.device_id)?.contains_key(name) {
                        work::drop_from_task(&mut d, name);
                    }
                }
            }
            work::save_draft(shared, &c.device_id, &d)?;
            View::at(if d.is_empty() { "write" } else { "draft" })
        }
        "discard" if get("step") != "do" => {
            View { ask_discard: !d.is_empty(), at: Some("draft".into()), ..Default::default() }
        }
        "discard" => {
            work::save_draft(shared, &c.device_id, &Draft::default())?;
            View::said("draft", text::DRAFT_THROWN_AWAY, true)
        }
        "send" => match work::send_draft(shared, &c)? {
            Ok(()) => View::said("may", text::draft_sent(&who), true),
            Err(e) => View::said("draft", text::draft_not_sent(&e.to_string()), false),
        },
        _ => View::default(),
    };
    page(shared, id, view)
}

/// The things a task may do: what the contact approved, and the new ones in the draft.
fn available(shared: &Shared, c: &Contact, d: &Draft) -> anyhow::Result<BTreeMap<String, Tool>> {
    let mut tools = work::known_tools(shared, &c.device_id)?;
    for name in d.remove.iter().chain(&work::given_back(&work::requests(shared, &c.device_id)?)) {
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

/// `/work/new`: one form, for a thing, a task or the change of a task. Nothing is kept before
/// the person saves it, and "Cancel" leads back to the page.
fn form_page(shared: &Shared, id: &str, which: Shown, mut view: View) -> anyhow::Result<Page> {
    let Some(c) = contact_of(shared, id)? else { return page(shared, id, View::default()) };
    if why_not(shared, &c)?.is_some() {
        return page(shared, id, View::default());
    }
    let d = work::draft(shared, &c.device_id)?;
    let base = base(&c);
    let new = format!("{base}/new");
    let (url, card) = match which {
        Shown::Thing { edit } => {
            let url = match &edit {
                Some(name) => format!("{new}?edit={}", super::ui::url_encode(name)),
                None => new.clone(),
            };
            if let Some(name) = edit
                && view.typed.is_none()
            {
                let tool = match d.tools.iter().find(|t| t.name == name) {
                    Some(t) => Some(t.clone()),
                    None => work::known_tools(shared, &c.device_id)?.remove(&name),
                };
                let Some(t) = tool else { return page(shared, id, View::default()) };
                let mut fields = fields_of(&t, &task_folders(shared, &c)?);
                if t.source.as_deref().and_then(written::name_of).is_some() {
                    let text = d.texts.get(&name).cloned().or_else(|| written::sent(shared, &c.device_id, &name));
                    fields.insert("folder".into(), written::LABEL.into());
                    fields.insert("text".into(), text.unwrap_or_default());
                }
                view.typed = Some(("thing", fields));
            }
            (url, thing_form(shared, &c, &new, &view)?)
        }
        Shown::Task => {
            let tools = available(shared, &c, &d)?;
            (format!("{new}?form=task"), task_form(&c, shared.token(), &new, &tools, &view, d.task.as_ref(), false))
        }
        Shown::Change(name) => {
            let running = work::tasks(shared, &c.device_id)?.into_iter().rev().find(|t| t.name == name && t.open());
            let Some(t) = running else { return page(shared, id, View::default()) };
            let now = TaskPart { name: t.name, ops: t.ops, ..Default::default() };
            let now = d.change.clone().filter(|x| x.name == name).unwrap_or(now);
            let tools = available(shared, &c, &d)?;
            let url = format!("{new}?change={}", super::ui::url_encode(&name));
            (url, task_form(&c, shared.token(), &new, &tools, &view, Some(&now), true))
        }
    };
    Ok(shell(shared, &c, url, None, (&base, text::BACK_TO_WORK), card))
}

/// "Cancel" beside the button of a form.
fn cancel(new: &str) -> String {
    format!(r#"<a class="pill" href="{}">{}</a>"#, new.trim_end_matches("/new"), esc(text::CANCEL))
}

/// "What goes to Anna": each part of the draft with what can be done with it, and "Send to
/// Anna". Without a draft there is no card, only a sentence about it when there is one.
fn draft_card(shared: &Shared, c: &Contact, view: &View) -> anyhow::Result<String> {
    let who = c.display_name();
    let token = shared.token();
    let d = work::draft(shared, &c.device_id)?;
    let now = shared.writing.now(&c.device_id);
    let last = if view.note.is_none() && now.is_none() { shared.writing.last(&c.device_id) } else { None };
    let wrote = match &last {
        Some(Ended::Wrote { program, things, changed: None }) => {
            super::html::feedback(&text::wrote(program.shown(), *things), true)
        }
        _ => String::new(),
    };
    let note = note_for(view, "draft");
    if d.is_empty() {
        return Ok(if note.is_empty() {
            String::new()
        } else {
            format!(r#"<section class="sheet-card" id="draft">{note}</section>"#)
        });
    }
    let tools = available(shared, c, &d)?;
    let known = work::known_tools(shared, &c.device_id)?;
    let new = format!("{}/new", base(c));
    let take_out = |part: &str| button(&format!("{new}/remove"), token, text::TAKE_OUT, "small", &[("part", part)]);

    let mut rows = String::new();
    for t in &d.tools {
        let source = t.source.as_deref();
        let is_written = source.and_then(written::name_of).is_some();
        let mark = d.written_by.get(&t.name);
        // One program is read here; several are folded, each with its length.
        let program = match d.texts.get(&t.name) {
            Some(text) if is_written => format!(
                r#"<details class="program" id="program-{}"{}><summary>{}</summary><pre class="code">{}</pre></details>"#,
                esc(&t.name),
                if mark.is_some() && d.texts.len() == 1 { " open" } else { "" },
                esc(&text::show_program_lines(text.lines().count())),
                esc(text)
            ),
            _ => String::new(),
        };
        let more = match mark {
            Some(m) => {
                let changed = match &last {
                    Some(Ended::Wrote { program, changed: Some(of), .. }) if *of == t.name => {
                        super::html::feedback(&text::wrote_change(program.shown()), true)
                    }
                    _ => String::new(),
                };
                let several = d.written_by.len() > 1;
                let improve = improve_form(shared, &new, &t.name, m, view, now.as_ref(), last.as_ref(), several);
                format!(
                    "{changed}{}{program}{improve}",
                    written_by(m, t.kind, d.texts.get(&t.name).map(String::as_str))
                )
            }
            None => program,
        };
        rows.push_str(&format!(
            r#"<div class="sheet-row" id="{id}">{icon}<div class="grow"><h3>{sign}{sentence}</h3><p class="quiet">{what}</p></div><div class="replies">{change}{out}</div>{more}</div>"#,
            id = esc(&thing_id(&t.name)),
            icon = icon(t.kind),
            sign = sign(t.kind),
            sentence = esc(&t.sentence(&Default::default())),
            what = esc(&text::draft_thing(source, is_written && mark.is_none(), known.contains_key(&t.name))),
            change = change_link(c, &t.name),
            out = take_out(&format!("tool:{}", t.name)),
            more = if more.is_empty() { String::new() } else { format!(r#"<div class="draft-more">{more}</div>"#) },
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
    let part = |title: String, below: String, ops: &[OpSpec], href: String, out: &str| {
        format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3>{below}{}</div><div class="replies"><a class="pill small" href="{}">{}</a>{}</div></div>"#,
            esc(&title),
            ops_list(ops),
            esc(&href),
            esc(text::CHANGE_IT),
            take_out(out),
        )
    };
    let quiet = |s: &str| if s.is_empty() { String::new() } else { format!(r#"<p class="quiet">{}</p>"#, esc(s)) };
    if let Some(t) = &d.task {
        // A task Klopf added says why it is there.
        let why = if d.task_auto && d.tools.iter().any(|t| t.kind != Kind::Read) { text::TASK_ADDED } else { "" };
        let reads = if t.purpose.is_empty() { String::new() } else { text::they_read(&who, &t.purpose) };
        let below = format!("{}{}", quiet(&reads), quiet(why));
        let title = text::draft_task(&t.name, t.days.unwrap_or(1));
        rows.push_str(&part(title, below, &t.ops, format!("{new}?form=task"), "task"));
    }
    if let Some(t) = &d.change {
        let href = format!("{new}?change={}", super::ui::url_encode(&t.name));
        rows.push_str(&part(text::draft_change(&t.name, t.days), String::new(), &t.ops, href, "change"));
    }
    let end = if view.ask_discard {
        format!(
            r#"<div class="ask" role="alert"><p>{}</p><div class="replies replies--left">{}<a class="pill small" data-swap href="{}#draft">{}</a></div></div>"#,
            esc(text::THROW_AWAY_ASK),
            button(&format!("{new}/discard"), token, text::YES_THROW_AWAY, "pill--lock small", &[("step", "do")]),
            base(c),
            esc(text::NO_KEEP),
        )
    } else if now.is_some() {
        // It is sent when the program that writes has ended.
        String::new()
    } else {
        format!(
            r#"<div class="sheet-row"><div class="replies replies--left">{}{}</div></div>"#,
            button(&format!("{new}/send"), token, &text::send_to(&who), "pill--primary", &[]),
            button(&format!("{new}/discard"), token, text::THROW_DRAFT_AWAY, "", &[]),
        )
    };
    Ok(format!(
        r#"<section class="sheet-card" id="draft"><h2 class="sheet-title">{}</h2>{note}{wrote}{rows}{end}</section>"#,
        esc(&text::what_goes_to(&who)),
    ))
}

/// What an AI program wrote: who, from which words, what it is and what it assumed, with the
/// hint words the other person will see.
pub(super) fn written_by(m: &work::WrittenBy, kind: Kind, program: Option<&str>) -> String {
    let by = Program::parse(&m.program).map(Program::shown).unwrap_or(&m.program);
    let line = |class: &str, text: String| {
        if text.is_empty() { String::new() } else { format!(r#"<p class="{class}">{}</p>"#, esc(&text)) }
    };
    let uses = toolbox::hint_words(program.unwrap_or_default());
    format!(
        r#"<div class="written-by" data-written-by="{program}">{by}{words}{kind}{note}{uses}</div>"#,
        program = esc(&m.program),
        by = line("written-by__who", text::written_by(by, m.changed)),
        words = line("quiet", text::written_from(&m.words)),
        kind = line("written-by__kind", text::written_kind(kind.sign(), kind.as_str())),
        note = line("quiet", if m.note.is_empty() { String::new() } else { text::written_note(&m.note) }),
        uses = line("quiet", if uses.is_empty() { String::new() } else { text::written_uses(&uses) }),
    )
}

/// "What should be different?" under a thing an AI program wrote for this draft. The program
/// that wrote it changes it. With several such things the field is folded (`fold`).
#[allow(clippy::too_many_arguments)]
pub(super) fn improve_form(
    shared: &Shared,
    new: &str,
    name: &str,
    mark: &work::WrittenBy,
    view: &View,
    now: Option<&writing::Now>,
    last: Option<&Ended>,
    fold: bool,
) -> String {
    let token = shared.token();
    if let Some(n) = now {
        let mine = n.of.as_deref() == Some(name);
        return if mine {
            writing_line(new, token, n, &text::changing_now(n.program.shown()), text::WRITING_NOW_HINT, &[])
        } else {
            String::new()
        };
    }
    let offered = writers::offered(shared);
    let program = Program::parse(&mark.program)
        .filter(|p| offered.iter().any(|(o, _)| o == p))
        .or_else(|| offered.first().map(|(p, _)| *p));
    let Some(program) = program else { return String::new() };
    let typed = view.typed("improve").filter(|f| f.get("tool").map(String::as_str) == Some(name));
    let (words, note) = match (typed, last) {
        (Some(f), _) => (f.get("words").cloned().unwrap_or_default(), note_for(view, "improve")),
        (None, Some(Ended::Failed { words, of: Some(of), why, .. })) if of == name => {
            (words.clone(), super::html::feedback(why, false))
        }
        (None, Some(Ended::Refused { program, words, of: Some(of), why })) if of == name => {
            (words.clone(), answer(&text::write_refused(program.shown(), why)))
        }
        _ => (String::new(), String::new()),
    };
    let id = format!("improve-{name}");
    let body = format!(
        r#"{hidden}<label for="{id}"{hide}>{label}</label><textarea id="{id}" name="words" rows="2" maxlength="{max}" placeholder="{example}">{words}</textarea>{note}<div class="replies replies--left"><button class="pill small" name="program" value="{command}">{button}</button></div>"#,
        hidden = hidden(&[("tool", name)]),
        id = esc(&id),
        hide = if fold { r#" class="visually-hidden""# } else { "" },
        label = esc(text::IMPROVE_WORDS),
        max = crate::write::MAX_WORDS,
        example = esc(text::IMPROVE_EXAMPLE),
        words = esc(&words),
        command = program.command(),
        button = esc(&text::improve_with(program.shown())),
    );
    let form = form(&format!("{new}/improve"), token, &body);
    if !fold {
        return format!(r#"<div class="improve">{form}</div>"#);
    }
    format!(
        r#"<details class="improve" id="more-{}"{}><summary>{}</summary>{form}</details>"#,
        esc(name),
        if note.is_empty() { "" } else { " open" },
        esc(text::IMPROVE_WORDS)
    )
}

/// An answer that is neither good nor bad news: the program's own words.
pub(super) fn answer(says: &str) -> String {
    format!(r#"<p class="feedback said" role="status">{}</p>"#, esc(says))
}

// ---------- let your AI write it ----------

/// "Claude Code is writing… 12 s" with "Stop".
pub(super) fn writing_line(
    new: &str,
    token: &str,
    n: &writing::Now,
    says: &str,
    hint: &str,
    fields: &[(&str, &str)],
) -> String {
    format!(
        r#"<p class="writing" role="status" data-program="{}"><span class="writing__dot" aria-hidden="true"></span>{} <span class="quiet" aria-hidden="true" data-secs="{secs}" data-unit="{}">{}</span></p><p class="hint">{}</p>{}"#,
        n.program.command(),
        esc(says),
        esc(&text::seconds(0)),
        esc(&text::seconds(n.secs)),
        esc(hint),
        button(&format!("{new}/stop"), token, text::WRITE_STOP, "small", fields),
        secs = n.secs,
    )
}

/// "What should Anna's computer do?": the field, one button for the AI program chosen last,
/// and the other ways folded. With a draft the whole card is folded. Rendering it starts no
/// program: what is found is read from the `PATH`.
fn write_card(shared: &Shared, c: &Contact, view: &View) -> anyhow::Result<String> {
    let who = c.display_name();
    let token = shared.token();
    let new = format!("{}/new", base(c));
    let card = |body: String| format!(r#"<section class="sheet-card work-form" id="write">{body}</section>"#);
    let title = format!(r#"<h2 class="work-title">{}</h2>"#, esc(&text::what_should_do(&who)));
    if let Some(n) = shared.writing.now(&c.device_id) {
        // A change shows at the thing it changes; a second start says here why it did not.
        let note = note_for(view, "write");
        let line = writing_line(&new, token, &n, &text::writing_now(n.program.shown()), text::WRITING_NOW_HINT, &[]);
        return Ok(match (&n.of, note.is_empty()) {
            (Some(_), true) => String::new(),
            (Some(_), false) => card(note),
            (None, _) => card(format!("{title}{line}{note}")),
        });
    }
    let by_hand = |class: &str| format!(r#"<a class="pill {class}" href="{new}">{}</a>"#, esc(text::WRITE_IT_YOURSELF));
    let new_task = format!(r#"<a class="pill small" href="{new}?form=task">{}</a>"#, esc(text::A_NEW_TASK));
    let folded = !work::draft(shared, &c.device_id)?.is_empty();
    let fold = |open: bool, body: String| {
        if !folded {
            return card(format!("{title}{body}"));
        }
        card(format!(
            r#"<details id="write-more"{}><summary>{}</summary>{body}</details>"#,
            if open { " open" } else { "" },
            esc(text::ONE_MORE_THING)
        ))
    };
    let last = if view.note.is_none() { shared.writing.last(&c.device_id) } else { None };
    let (words, note, again) = last_words(view, last.as_ref());
    let ask = Ask {
        action: format!("{new}/write"),
        label: text::what_should_do(&who),
        example: text::WRITE_WORDS_EXAMPLE,
        draft_hint: text::WRITE_HINT_DRAFT,
        words,
        note,
        again,
        other: format!("{}{new_task}", by_hand("small")),
    };
    Ok(match ask_form(shared, &ask) {
        Some(form) => fold(!ask.note.is_empty(), form),
        None => {
            let note = note_for(view, "write");
            let open = !note.is_empty();
            fold(open, none_found(&note, &format!("{}{new_task}", by_hand("pill--primary small"))))
        }
    })
}

/// Klopf found no AI program it can start: where it looks, and the ways that need none.
pub(super) fn none_found(note: &str, other: &str) -> String {
    format!(
        r##"<p class="quiet">{} <a href="/advanced#writers-card">{}</a></p>{note}<div class="replies replies--left">{other}</div>"##,
        esc(text::WRITE_NONE_FOUND),
        esc(text::WRITE_WHERE_KLOPF_LOOKS),
    )
}

/// What the field shows: the words the person typed, or those of a run that kept nothing,
/// with the answer to them and whether the buttons offer to try again.
pub(super) fn last_words(view: &View, last: Option<&Ended>) -> (String, String, bool) {
    match (view.typed("write"), last) {
        (Some(f), _) => (f.get("words").cloned().unwrap_or_default(), note_for(view, "write"), false),
        (None, Some(Ended::Failed { words, of: None, why, .. })) => {
            (words.clone(), super::html::feedback(why, false), true)
        }
        (None, Some(Ended::Refused { program, words, of: None, why })) => {
            (words.clone(), answer(&text::write_refused(program.shown(), why)), true)
        }
        _ => (String::new(), String::new(), false),
    }
}

/// The question to the person's AI program, for things to do and for an agent's script.
pub(super) struct Ask {
    /// Where the form goes.
    pub action: String,
    pub label: String,
    pub example: &'static str,
    /// What becomes of what it writes, after the sentence about the program.
    pub draft_hint: &'static str,
    pub words: String,
    pub note: String,
    pub again: bool,
    /// The links under "Other ways".
    pub other: String,
}

/// The field with a button for each AI program Klopf found, or `None` when it found none.
/// Every program is in sight and always in the same place; the last choice stands out.
pub(super) fn ask_form(shared: &Shared, ask: &Ask) -> Option<String> {
    let programs: Vec<Program> = writers::offered(shared).into_iter().map(|(p, _)| p).collect();
    let first = writing::choice(shared).filter(|p| programs.contains(p)).or(programs.first().copied())?;
    let buttons: String = programs
        .iter()
        .map(|p| {
            let label = if ask.again { text::write_again_with(p.shown()) } else { text::write_with(p.shown()) };
            let class = if *p == first { "pill pill--primary" } else { "pill" };
            format!(r#"<button class="{class}" name="program" value="{}">{}</button>"#, p.command(), esc(&label))
        })
        .collect();
    let names: Vec<&str> = programs.iter().map(|p| p.shown()).collect();
    let unchecked: Vec<&str> = programs.iter().filter(|p| !p.checked()).map(|p| p.shown()).collect();
    let untested = if unchecked.is_empty() {
        String::new()
    } else {
        format!(r#"<p class="hint">{}</p>"#, esc(&text::write_untested(&unchecked)))
    };
    let missing = !ask.note.is_empty() && ask.words.trim().is_empty();
    let body = format!(
        r#"<label for="write-words" class="visually-hidden">{label}</label><textarea id="write-words" name="words" rows="3" maxlength="{max}" placeholder="{example}"{focus}>{words}</textarea>
{note}<div class="replies replies--left">{buttons}</div>
<p class="hint">{hint} {draft}</p>{untested}
<details class="more" id="write-other"><summary>{other_title}</summary><div class="replies replies--left">{other}</div></details>"#,
        label = esc(&ask.label),
        max = crate::write::MAX_WORDS,
        example = esc(ask.example),
        focus = if missing { " data-focus" } else { "" },
        words = esc(&ask.words),
        note = ask.note,
        hint = esc(&text::write_hint(&names)),
        draft = esc(ask.draft_hint),
        other_title = esc(text::OTHER_WAYS),
        other = ask.other,
    );
    Some(form(&ask.action, shared.token(), &body))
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

/// A name as the rules want it: "UX Test" becomes `ux-test`. One that fits stays as typed.
fn named(typed: String, dash: char, valid: fn(&str) -> bool) -> String {
    if valid(&typed) {
        return typed;
    }
    let mut out = String::new();
    for ch in typed.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.is_empty() && !out.ends_with(dash) {
            out.push(dash);
        }
    }
    out.trim_end_matches(dash).to_owned()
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
    let name = named(get("name"), '_', valid_name);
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

fn thing_form(shared: &Shared, c: &Contact, new: &str, view: &View) -> anyhow::Result<String> {
    let token = shared.token();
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
{program}{values}<div class="replies replies--left"><button class="pill pill--primary">{submit}</button>{cancel}</div>{note}"#,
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
        cancel = cancel(new),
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
    let name = if change { name.to_owned() } else { named(get("name"), '-', valid_task_name) };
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

/// "A new task", filled in from the one in the draft, or with `is_change` the change of a
/// running task.
fn task_form(
    c: &Contact,
    token: &str,
    new: &str,
    tools: &BTreeMap<String, Tool>,
    view: &View,
    part: Option<&TaskPart>,
    is_change: bool,
) -> String {
    let card = if is_change { "change" } else { "task" };
    let change = part.filter(|_| is_change);
    let typed = view.typed(card);
    let get = |k: &str| typed.and_then(|f| f.get(k)).cloned();
    let things: String = tools
        .values()
        .map(|t| {
            let op = part.and_then(|c| c.ops.iter().find(|o| o.tool == t.name));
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
            hidden(&[("task", &t.name)]),
            text::TASK_DAYS_MORE,
            get("days").unwrap_or_else(|| t.days.map(|d| d.to_string()).unwrap_or_else(|| "0".into())),
            text::SAVE_THE_CHANGE,
        ),
        None => (
            text::A_NEW_TASK.to_owned(),
            format!(
                r#"<div class="pair"><div><label for="task-name">{name_label}</label><input id="task-name" name="name" value="{name}" maxlength="32" placeholder="proj-123" autocomplete="off" autocapitalize="none" spellcheck="false"><p class="hint">{hint}</p></div></div><label for="task-purpose">{purpose_label}</label><input id="task-purpose" name="purpose" value="{purpose}" maxlength="{max}" autocomplete="off">"#,
                name_label = esc(text::TASK_NAME),
                name = esc(&get("name").or_else(|| part.map(|t| t.name.clone())).unwrap_or_default()),
                hint = esc(text::TASK_NAME_HINT),
                purpose_label = esc(text::TASK_PURPOSE),
                purpose = esc(&get("purpose").or_else(|| part.map(|t| t.purpose.clone())).unwrap_or_default()),
                max = MAX_PURPOSE,
            ),
            text::TASK_DAYS,
            get("days").unwrap_or_else(|| part.and_then(|t| t.days).unwrap_or(3).to_string()),
            text::ADD_TO_DRAFT,
        ),
    };
    let min = if is_change { 0 } else { 1 };
    let body = format!(
        r#"{head}<label for="{card}-days">{days_label}</label><input class="field field--days" type="number" id="{card}-days" name="days" min="{min}" max="{MAX_DAYS}" value="{days}">{things}<div class="replies replies--left"><button class="pill pill--primary"{dis}>{submit}</button>{cancel}</div>{note}"#,
        days_label = esc(days_label),
        days = esc(&days),
        dis = if tools.is_empty() { " disabled" } else { "" },
        submit = esc(submit),
        cancel = cancel(new),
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

    #[test]
    fn a_name_is_made_to_fit() {
        for (typed, task, thing) in [
            ("UX Test", "ux-test", "ux_test"),
            ("proj-9", "proj-9", "proj_9"),
            ("  Über  Nacht! ", "ber-nacht", "ber_nacht"),
            ("§§", "", ""),
        ] {
            assert_eq!(named(typed.into(), '-', valid_task_name), task);
            assert_eq!(named(typed.into(), '_', valid_name), thing);
        }
    }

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
        let html = last_call("Ben", &[call], "ben-proj-1", "list_files", None);
        assert!(!html.contains("<script>") && !html.contains("<img"), "{html}");
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{html}");
    }
}
