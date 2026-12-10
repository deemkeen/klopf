//! The Tasks page (SPEC-TASKS), T1: the toolbox each contact keeps here.

use std::sync::Arc;

use axum::{extract::State, response::Response};

use super::{
    html::{Nav, Page, esc},
    text,
    ui::render,
};
use crate::daemon::Shared;

pub(super) async fn tasks(State(shared): State<Arc<Shared>>) -> Response {
    render(&shared, tasks_page(&shared))
}

fn tasks_page(shared: &Shared) -> anyhow::Result<Page> {
    let mut cards = String::new();
    for c in shared.store.contacts()? {
        let tools = shared.store.toolbox(&c.device_id)?;
        if tools.is_empty() && !c.may_propose {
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
        cards.push_str(&format!(
            r#"<section class="card"><h2><a href="/contacts/{id}">{title}</a></h2>{list}</section>"#,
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
