//! Two cards of "Ask Klopf" about agents that exist (CHAT-SPEC, section 12), for
//! [`super::chat_ui`] and [`super::chat_about`]: the ones a contact shows the person, and
//! the person's own. Making one is [`super::chat_agent`]'s.

use super::{
    chat_agent::own_rows,
    chat_ui::{At, Kind, also, card, items, row, who_html},
    html::esc,
    text,
};
use crate::{
    daemon::{Shared, agents, chat::Intent, work},
    store::Contact,
    tasks::{DIAGNOSE_AGENT, TASKS_AGENT},
};

/// "Agents of Ben": what Ben's Klopf shows the person, as it last told. Klopf asks for that
/// list by itself in the background, as every page that needs it does; the card follows.
pub(super) fn theirs(shared: &Shared, c: &Contact, all: &[Contact]) -> anyhow::Result<String> {
    let name = c.display_name();
    let title = format!("{} {}", esc(text::CHAT_AGENTS_OF), who_html(c, all));
    let known = match c.device_id.parse::<iroh::EndpointId>() {
        Ok(id) => {
            agents::ask_soon(shared, id);
            agents::known_agents(shared, id)
        }
        Err(_) => None,
    };
    let more = format!(
        r#"<div class="replies replies--left"><a class="pill" href="/contacts/{}/advanced#what-they-show">{}</a></div>"#,
        esc(&c.device_id),
        esc(&text::chat_open_page(&text::what_they_show(&name)))
    );
    let Some(list) = known else {
        return Ok(card(Kind::Shows, &title, &[&text::chat_agents_wait(&name)], &more));
    };
    // Klopf's own: the mailbox for tasks, the looks at any time, and one for each task.
    let tasks: Vec<String> = work::tasks(shared, &c.device_id)?.into_iter().filter_map(|t| t.agent).collect();
    let klopfs = |n: &str| n == TASKS_AGENT || n == DIAGNOSE_AGENT || tasks.iter().any(|t| t == n);
    let (own, real): (Vec<_>, Vec<_>) = list.into_iter().partition(|a| klopfs(&a.name));
    let rows: String = real
        .iter()
        .map(|a| {
            let what = if a.description.trim().is_empty() { text::CHAT_AGENT_NO_WORDS } else { a.description.trim() };
            format!(
                r#"<li><span class="choices__who"><code><bdi>{}</bdi></code></span><span class="quiet"><bdi>{}</bdi></span></li>"#,
                esc(&a.name),
                esc(what)
            )
        })
        .collect();
    let mut rest = if rows.is_empty() {
        format!("<p>{}</p>", esc(&text::shows_nothing(&name)))
    } else {
        format!(r#"<ul class="choices">{rows}</ul><p class="quiet">{}</p>"#, esc(&text::chat_agents_what(&name)))
    };
    if !own.is_empty() {
        let names: Vec<String> = own.into_iter().map(|a| a.name).collect();
        rest.push_str(&format!(
            r#"<p class="quiet">{}</p>{}"#,
            esc(&text::chat_agents_klopfs(&name)),
            items(&names, "")
        ));
    }
    Ok(card(Kind::Shows, &title, &[&text::chat_agents_known(&name)], &format!("{rest}{more}")))
}

/// "Your agents": each with who sees it and what it does with a message.
pub(super) fn mine(shared: &Shared, at: &At, all: &[Contact]) -> anyhow::Result<String> {
    // Beside a conversation the buttons of an agent are none: it is made and changed in
    // "Ask Klopf" and under Agents.
    let here = at.from == "chat";
    let rows = own_rows(shared, all, here)?;
    let list = if rows.is_empty() {
        format!("<p>{}</p>", esc(text::CHAT_NO_AGENTS))
    } else {
        format!(r#"<ul class="choices">{rows}</ul>"#)
    };
    let new = if here { also(&at.action, shared.token(), &[Intent::Agent], None) } else { String::new() };
    Ok(card(
        Kind::Shows,
        &esc(text::CHAT_MY_AGENTS),
        &[],
        &format!(
            "{list}{}",
            row(&format!(r#"{new}<a class="pill" href="/agents">{}</a>"#, esc(text::CHAT_MANAGE_AGENTS)))
        ),
    ))
}
