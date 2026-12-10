//! The Tasks page (SPEC-TASKS): the toolbox each contact keeps here, and what it ran through
//! the diagnosis.

use std::sync::Arc;

use axum::{extract::State, response::Response};

use super::{
    html::{Nav, Page, esc},
    text,
    ui::render,
};
use crate::daemon::Shared;

/// The newest lines of a timeline the page shows; `klopf task show` has all.
const TIMELINE_LINES: usize = 50;

pub(super) async fn tasks(State(shared): State<Arc<Shared>>) -> Response {
    render(&shared, tasks_page(&shared))
}

fn tasks_page(shared: &Shared) -> anyhow::Result<Page> {
    let mut cards = String::new();
    for c in shared.store.contacts()? {
        let tools = shared.store.toolbox(&c.device_id)?;
        let timeline = super::tasks_api::timeline(shared, crate::tasks::DIAGNOSE_AGENT, Some(&c.device_id))?;
        if tools.is_empty() && !c.may_propose && timeline.is_empty() {
            continue;
        }
        let name = c.display_name();
        let rows: String = tools
            .iter()
            .map(|t| {
                let program = t
                    .tool
                    .sha256
                    .as_deref()
                    .map(|s| format!(r#" · <code title="{s}">{}</code>"#, esc(&s[..12.min(s.len())])))
                    .unwrap_or_default();
                format!(
                    r#"<li class="row" id="tool-{id}-{name}"><div class="grow">{sign} {label}<br><span class="muted small"><code>{tool}</code> · <code>{run}</code>{program} · {approved}</span></div></li>"#,
                    id = esc(&c.device_id[..8.min(c.device_id.len())]),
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
        let diagnosis = shared.store.diagnosis(&c.device_id)?;
        let runs = if timeline.is_empty() && diagnosis.is_empty() {
            String::new()
        } else {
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
                        .map(|o| format!(r#"<details><summary>{}</summary><pre>{}</pre></details>"#, esc(text::SHOW), esc(&o)))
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
                        when = esc(&super::ui::date(&l.entry.at)),
                    )
                })
                .collect();
            let lines = if lines.is_empty() {
                format!(r#"<p class="empty">{}</p>"#, esc(text::EMPTY_TIMELINE))
            } else {
                format!(r#"<ul class="rows">{lines}</ul>"#)
            };
            format!(
                r#"<div id="diagnosis-{id}"><h3>{title}</h3><p class="hint">{now}</p>{lines}</div>"#,
                id = esc(&c.device_id),
                title = esc(&text::diagnosis_title(&name)),
                now = esc(&text::diagnosis_set(&name, &diagnosis)),
            )
        };
        cards.push_str(&format!(
            r#"<section class="card"><h2><a href="/contacts/{id}">{title}</a></h2>{list}{runs}</section>"#,
            id = esc(&c.device_id),
            title = esc(&text::toolbox_title(&name)),
        ));
    }
    if cards.is_empty() {
        cards = format!(r#"<section class="card"><p class="empty">{}</p></section>"#, esc(text::NO_TOOLBOX));
    }
    Ok(Page {
        nav: Nav::Tasks,
        kind: "tasks",
        url: "/tasks".into(),
        live: true,
        top_bar: true,
        body: format!(r#"<h1>{}</h1>{cards}"#, esc(text::NAV_TASKS)),
    })
}
