//! The Tasks page (SPEC-TASKS): the toolbox each contact keeps here, its tasks with their
//! timelines, and what it ran through the diagnosis.

use std::sync::Arc;

use axum::{
    Form,
    extract::{Path, State},
    response::Response,
};

use super::{
    html::{Nav, Page, button_form, esc},
    tasks_api::TimelineLine,
    text,
    ui::{Fields, render},
};
use crate::{daemon::Shared, store::TaskState};

/// The newest lines of a timeline the page shows; `klopf task show` has all.
const TIMELINE_LINES: usize = 50;

pub(super) async fn tasks(State(shared): State<Arc<Shared>>) -> Response {
    render(&shared, tasks_page(&shared))
}

/// What the page says about one contact's toolbox after a click.
#[derive(Default)]
struct View {
    contact: String,
    /// The tool to remove, asked once more.
    ask: Option<String>,
    /// The record to delete, asked once more: the task's agent.
    ask_record: Option<String>,
    note: Option<(String, bool)>,
}

/// `POST /toolbox/remove`: takes a tool out of a contact's toolbox, asked once more.
pub(super) async fn remove_tool(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !super::ui::token_ok(&shared, &f) {
        return super::ui::stale();
    }
    let page = (|| -> anyhow::Result<Page> {
        let get = |k: &str| f.get(k).cloned().unwrap_or_default();
        let (contact, tool) = (get("contact"), get("tool"));
        if get("step") != "do" {
            return tasks_page_with(&shared, View { contact, ask: Some(tool), ..Default::default() });
        }
        let who = shared.store.contact(&contact)?.map(|c| c.display_name());
        let who = who.unwrap_or_else(|| text::removed_contact(super::html::short(&contact)));
        let note = match crate::daemon::task_agents::remove_tool(&shared, &contact, &tool)? {
            Ok(()) => (text::tool_removed(&who, &tool), true),
            Err(e) => (e.to_string(), false),
        };
        tasks_page_with(&shared, View { contact, note: Some(note), ..Default::default() })
    })();
    render(&shared, page)
}

fn tasks_page(shared: &Shared) -> anyhow::Result<Page> {
    tasks_page_with(shared, View::default())
}

fn tasks_page_with(shared: &Shared, view: View) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let mut cards = String::new();
    let contacts = shared.store.contacts()?;
    // Every contact, and a removed one whose tasks or diagnosis calls stay until removed.
    let mut whose: Vec<(String, String, bool)> =
        contacts.iter().map(|c| (c.device_id.clone(), c.display_name(), c.may_propose)).collect();
    let mut gone: Vec<String> = shared.store.tasks(None)?.into_iter().map(|t| t.contact).collect();
    gone.extend(
        super::tasks_api::timeline(shared, crate::tasks::DIAGNOSE_AGENT, None)?.into_iter().map(|l| l.entry.contact),
    );
    for id in gone {
        if !whose.iter().any(|(d, ..)| *d == id) {
            whose.push((id.clone(), text::removed_contact(&id[..8.min(id.len())]), false));
        }
    }
    for (device_id, name, may_propose) in whose {
        let tools = shared.store.toolbox(&device_id)?;
        let timeline = super::tasks_api::timeline(shared, crate::tasks::DIAGNOSE_AGENT, Some(&device_id))?;
        if tools.is_empty() && !may_propose && timeline.is_empty() && shared.store.tasks(Some(&device_id))?.is_empty() {
            continue;
        }
        let rows: String = tools
            .iter()
            .map(|t| {
                let program = t
                    .tool
                    .sha256
                    .as_deref()
                    .map(|s| format!(r#" · <code title="{s}">{}</code>"#, esc(&s[..12.min(s.len())])))
                    .unwrap_or_default();
                let remove = |step: &'static str, class: &str| {
                    let fields = [("contact", device_id.as_str()), ("tool", t.tool.name.as_str()), ("step", step)];
                    button_form("/toolbox/remove", shared.token(), text::REMOVE, class, &fields)
                };
                let ask = if view.contact == device_id && view.ask.as_deref() == Some(&t.tool.name) {
                    format!(
                        r#"<div class="ask" role="alert"><p>{}</p><div class="actions">{} <a class="button secondary" data-swap href="/tasks#tool-{}-{}">{}</a></div></div>"#,
                        esc(&text::ask_remove_tool(&name, &t.tool.name)),
                        remove("do", "danger"),
                        esc(&device_id[..8.min(device_id.len())]),
                        esc(&t.tool.name),
                        esc(text::CANCEL)
                    )
                } else {
                    format!(r#"<div class="actions">{}</div>"#, remove("ask", "small secondary"))
                };
                format!(
                    r#"<li class="row" id="tool-{id}-{name}"><div class="grow">{sign} {label}<br><span class="muted small"><code>{tool}</code> · <code>{run}</code>{program} · {approved}</span></div>{ask}</li>"#,
                    id = esc(&device_id[..8.min(device_id.len())]),
                    name = esc(&t.tool.name),
                    sign = t.tool.kind.sign(),
                    label = esc(&t.tool.sentence(&Default::default())),
                    tool = esc(&t.tool.name),
                    run = esc(&t.tool.run.join(" ")),
                    approved = esc(&text::approved_on(&super::ui::date(&t.approved_at))),
                )
            })
            .collect();
        let list = if rows.is_empty() {
            format!(r#"<p class="empty">{}</p>"#, esc(text::EMPTY_TOOLBOX))
        } else {
            format!(r#"<ul class="rows">{rows}</ul>"#)
        };
        let diagnosis = shared.store.diagnosis(&device_id)?;
        let runs = if timeline.is_empty() && diagnosis.is_empty() {
            String::new()
        } else {
            let lines = timeline_list(&timeline, &device_id, false);
            format!(
                r#"<div id="diagnosis-{id}"><h3>{title}</h3><p class="hint">{now}</p>{lines}</div>"#,
                id = esc(&device_id),
                title = esc(&text::diagnosis_title(&name)),
                now = esc(&text::diagnosis_set(&name, &diagnosis)),
            )
        };
        let mut tasks = String::new();
        for t in shared.store.tasks(Some(&device_id))? {
            tasks.push_str(&task_card(shared, &t, view.ask_record.as_deref() == Some(t.agent.as_str()), false)?);
        }
        let note = match &view.note {
            Some((said, ok)) if view.contact == device_id => super::html::feedback(said, *ok),
            _ => String::new(),
        };
        cards.push_str(&format!(
            r#"<section class="card" id="contact-{id}"><h2><a href="/contacts/{id}">{title}</a>{apart}</h2>{note}{list}{tasks}{runs}</section>"#,
            id = esc(&device_id),
            title = esc(&text::toolbox_title(&name)),
            apart = match contacts.iter().find(|c| c.device_id == device_id).and_then(|c| c.apart(&contacts)) {
                Some(what) => format!(r#" <span class="muted small">{}</span>"#, esc(&what)),
                None => String::new(),
            },
        ));
    }
    if cards.is_empty() {
        cards = format!(r#"<section class="card"><p class="empty">{}</p></section>"#, esc(text::NO_TOOLBOX));
    }
    Ok(Page {
        nav: Nav::Tasks,
        kind: "tasks",
        url: "/tasks".into(),
        live: Some(rev),
        side: true,
        body: format!(r#"<h1>{}</h1>{cards}"#, esc(text::NAV_TASKS)),
    })
}

/// The newest lines of a timeline, newest first, with outputs behind Show.
fn timeline_list(timeline: &[TimelineLine], id: &str, open: bool) -> String {
    let lines: String = timeline
        .iter()
        .rev()
        .take(TIMELINE_LINES)
        .map(|l| {
            let output = l
                .entry
                .answer
                .as_deref()
                .and_then(crate::tasks::call::CallAnswer::of)
                .and_then(|a| a.output)
                .filter(|o| !o.is_empty())
                .map(|o| format!(r#"<details><summary>{}</summary><pre class="code output">{}</pre></details>"#, esc(text::SHOW), esc(&o)))
                .unwrap_or_default();
            let version = l
                .entry
                .sha256
                .as_deref()
                .map(|s| format!(r#" · <code title="{s}">{}</code>"#, esc(&s[..12.min(s.len())])))
                .unwrap_or_default();
            format!(
                r#"<li class="row"><div class="grow">{sentence}<br><span class="muted small">{when}{version}</span>{output}</div></li>"#,
                sentence = esc(&l.sentence),
                when = esc(&super::ui::when(&l.entry.at)),
            )
        })
        .collect();
    if lines.is_empty() {
        format!(r#"<p class="empty">{}</p>"#, esc(text::EMPTY_TIMELINE))
    } else {
        format!(
            r#"<details class="fold-in steps" id="steps-{id}"{open}><summary>{title}</summary><ul class="rows">{lines}</ul></details>"#,
            id = esc(id),
            open = if open { " open" } else { "" },
            title = esc(&text::every_step(timeline.len())),
        )
    }
}

/// One task: what it is, its buttons and its timeline, which stands open on its own page.
fn task_card(shared: &Shared, t: &crate::store::TaskRow, ask: bool, alone: bool) -> anyhow::Result<String> {
    let view = super::tasks_api::task_view(shared, t)?;
    let timeline = super::tasks_api::timeline(shared, &t.agent, Some(&t.contact))?;
    let token = shared.token();
    let path = |action: &str| format!("/tasks/{}/{action}", t.agent);
    let mut buttons = match t.state {
        TaskState::Active => button_form(&path("lock"), token, &text::lock_task_label(&t.name), "secondary", &[]),
        TaskState::Locked => button_form(&path("unlock"), token, &text::unlock_task_label(&t.name), "", &[]),
        TaskState::Ended => String::new(),
    };
    if t.state == TaskState::Ended {
        buttons.push_str(&button_form(&path("delete"), token, text::REMOVE_TASK, "secondary", &[]));
    } else {
        buttons.push_str(&button_form(&path("end"), token, text::END_TASK, "danger", &[]));
    }
    buttons.push_str(&format!(
        r#"<a class="button secondary" href="/tasks/{}/export" download="{}.json">{}</a>"#,
        esc(&t.agent),
        esc(&t.agent),
        esc(text::EXPORT_TASK)
    ));
    let ask = if ask && t.state == TaskState::Ended {
        format!(
            r#"<div class="ask" role="alert"><p>{}</p><div class="actions">{} <a class="button secondary" data-swap href="/tasks#task-{}">{}</a></div></div>"#,
            esc(&text::ask_delete_record(&t.name, &view.who, view.folder.is_some())),
            button_form(&path("delete"), token, text::YES_DELETE_RECORD, "danger", &[("step", "do")]),
            esc(&t.agent),
            esc(text::CANCEL),
        )
    } else {
        String::new()
    };
    let folder = view.folder.as_deref().map_or(String::new(), |f| {
        let fields: &[(&str, &str)] = if alone { &[("page", "record")] } else { &[] };
        buttons.push_str(&button_form(&path("folder"), token, text::OPEN_TASK_FOLDER, "secondary", fields));
        format!(r#"<p class="hint task-folder">{} <code>{}</code></p>"#, esc(text::TASK_FOLDER), esc(f))
    });
    let ops: String = view.ops.iter().map(|o| format!("<li>{}</li>", esc(o))).collect();
    let purpose = if view.purpose.is_empty() {
        String::new()
    } else {
        format!(r#"<p class="small"><em>{}</em></p>"#, esc(&text::their_words(&view.who, &view.purpose)))
    };
    let changes = if t.ask_each_time { text::CHANGES_ASK } else { text::CHANGES_NOW };
    Ok(format!(
        r#"<div class="task task-{state}" id="task-{agent}"><h3>{sentence}</h3><ul class="proposal">{ops}</ul>{purpose}<p class="hint">{changes_label} {changes} · <code>{agent}</code></p>{folder}<div class="actions">{buttons}</div>{ask}{lines}</div>"#,
        state = esc(view.state.as_str()),
        agent = esc(&t.agent),
        sentence = esc(&view.sentence),
        changes_label = esc(text::CHANGES),
        changes = esc(changes),
        lines = timeline_list(&timeline, &t.agent, alone),
    ))
}

/// `POST /tasks/{agent}/{action}` from the page: lock, unlock, end, or delete an ended task.
pub(super) async fn task_action(
    State(shared): State<Arc<Shared>>,
    Path((agent, action)): Path<(String, String)>,
    Form(f): Fields,
) -> Response {
    if !super::ui::token_ok(&shared, &f) {
        return super::ui::stale();
    }
    let page = (|| -> anyhow::Result<Page> {
        let Some(task) = shared.store.task(&agent)? else { return tasks_page(&shared) };
        let open = task.state != TaskState::Ended;
        match action.as_str() {
            "lock" if open => _ = crate::daemon::task_agents::set_locked(&shared, &agent, true)?,
            "unlock" if open => _ = crate::daemon::task_agents::set_locked(&shared, &agent, false)?,
            "end" if open => _ = crate::daemon::task_agents::end(&shared, &agent, "you")?,
            "delete" if !open && f.get("step").map(String::as_str) != Some("do") => {
                let view = View { contact: task.contact, ask_record: Some(agent), ..Default::default() };
                return tasks_page_with(&shared, view);
            }
            "delete" if !open => {
                if let Err(e) = crate::daemon::task_agents::remove(&shared, &agent)? {
                    let note = Some((e.to_string(), false));
                    return tasks_page_with(&shared, View { contact: task.contact, note, ..Default::default() });
                }
            }
            "folder" => {
                // The folder of a task that is here, never one that the page names.
                let note = match crate::daemon::calls::work_dir_here(&shared, &agent) {
                    Some(dir) => {
                        super::notes::open_folder(&dir);
                        (text::TASK_FOLDER_OPENED.to_owned(), true)
                    }
                    None => (text::TASK_FOLDER_GONE.to_owned(), false),
                };
                if f.get("page").map(String::as_str) == Some("record") {
                    return record_page(&shared, &agent, Some(note));
                }
                return tasks_page_with(
                    &shared,
                    View { contact: task.contact, note: Some(note), ..Default::default() },
                );
            }
            _ => {}
        }
        if f.get("page").map(String::as_str) == Some("home") {
            let sentence = shared.store.task(&agent)?.map(|t| super::tasks_api::task_view(&shared, &t)).transpose()?;
            return super::ui::home_with_notice(&shared, (sentence.map(|v| v.sentence).unwrap_or_default(), true));
        }
        tasks_page(&shared)
    })();
    render(&shared, page)
}

/// `GET /tasks/{agent}/export` from the page: the evidence as a JSON download.
/// The record of one task: what it may do, every step, and the export.
pub(super) async fn record(State(shared): State<Arc<Shared>>, Path(agent): Path<String>) -> Response {
    render(&shared, record_page(&shared, &agent, None))
}

fn record_page(shared: &Shared, agent: &str, note: Option<(String, bool)>) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let Some(t) = shared.store.task(agent)? else { return tasks_page(shared) };
    let who = shared.store.contact(&t.contact)?.map(|c| c.display_name()).unwrap_or_default();
    Ok(Page {
        nav: Nav::Tasks,
        kind: "record",
        url: format!("/tasks/{}", t.agent),
        live: Some(rev),
        side: true,
        body: format!(
            r#"<p class="back"><a href="/contacts/{id}">{back}</a></p><section class="card">{note}{card}</section>"#,
            id = esc(&t.contact),
            back = esc(&text::back_to_conversation(&who)),
            card = task_card(shared, &t, false, true)?,
            note = note.map(|(said, ok)| super::html::feedback(&said, ok)).unwrap_or_default(),
        ),
    })
}

pub(super) async fn export(State(shared): State<Arc<Shared>>, Path(agent): Path<String>) -> Response {
    use axum::{
        http::{StatusCode, header},
        response::IntoResponse,
    };
    let found =
        shared.store.task(&agent).and_then(|t| t.map(|t| crate::daemon::task_agents::export(&shared, &t)).transpose());
    match found {
        Ok(Some(x)) => {
            let body = serde_json::to_string_pretty(&x).unwrap_or_default() + "\n";
            let disposition = format!("attachment; filename=\"{agent}.json\"");
            ([(header::CONTENT_TYPE, "application/json".to_owned()), (header::CONTENT_DISPOSITION, disposition)], body)
                .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, text::NO_SUCH_TASK).into_response(),
        Err(e) => {
            tracing::error!("export: {e:#}");
            (StatusCode::INTERNAL_SERVER_ERROR, text::INTERNAL).into_response()
        }
    }
}
