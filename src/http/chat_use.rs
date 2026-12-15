//! Two cards of "Ask Klopf" about what the person may do on a contact's computer (CHAT-SPEC,
//! section 11, ways F and G), for [`super::chat_ui`].
//!
//! "Use a tool" shows what the person can do there now, as far as this computer knows: the
//! looks at any time and the things of each running task. Making the card asks nobody. Each
//! thing has the button of the work page, "Do it", which sends that one call
//! ([`super::work_ui::do_call`]); what the contact's computer answers stands under the
//! thing. Typed words do none of this.
//!
//! "Tasks" shows the person's tasks there. Asking for a task, changing one and ending one
//! stay on the work page.

use std::collections::HashMap;

use super::{
    chat_ui::{At, Kind, card, items, there_leads, who_html, wishes_at},
    html::{esc, feedback},
    sheet::day,
    text, work_ui,
};
use crate::{
    daemon::{
        Shared,
        chat::{Intent, Said},
        work::{self, TaskState},
    },
    store::Contact,
};

/// "What you can do on Ben's computer now".
pub(super) fn uses(shared: &Shared, at: &At, c: &Contact, all: &[Contact]) -> anyhow::Result<String> {
    let name = c.display_name();
    let token = shared.token();
    let u = work_ui::usable(shared, c, &at.action)?;
    let mut rest = String::new();
    // "Do it" sent nothing: why, before the list.
    if let Some(why) = at.talk.not_done() {
        rest.push_str(&feedback(&why, false));
    }
    if u.looks_wait {
        rest.push_str(&format!("<p>{}</p>", esc(&text::chat_use_looks_wait(&name))));
    } else if u.rows.is_empty() {
        rest.push_str(&format!("<p>{}</p>", esc(&text::chat_use_nothing(&name))));
    }
    if !u.rows.is_empty() {
        rest.push_str(&format!(r#"<div class="chat-use">{}</div>"#, u.rows));
    }
    if !u.idle.is_empty() {
        rest.push_str(&format!(
            r#"<h4>{}</h4>{}<p class="quiet">{}</p>"#,
            esc(text::CHAT_USE_IDLE),
            items(&u.idle, ""),
            esc(&text::chat_use_idle_why(&name))
        ));
    }
    if !u.asked.is_empty() {
        rest.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(&text::chat_use_asked(&name, &u.asked.join(", ")))));
    }
    if let Some(at) = &u.as_of {
        rest.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(&text::approved_as_of(&name, at))));
    }
    // The page that asks the contact's computer, and the two ways on.
    rest.push_str(&there_leads(shared, at, c, "pill")?);
    rest.push_str(&format!(
        r#"<p class="quiet">{}</p>{}"#,
        esc(&text::chat_use_new(&name)),
        wishes_at(&at.action, token, &[Intent::Tasks, Intent::Tool], Some(&c.device_id))
    ));
    Ok(card(
        Kind::Shows,
        &format!("{} {}", esc(text::CHAT_USE_OF), who_html(c, all)),
        &[&text::chat_use_known(&name)],
        &rest,
    ))
}

/// "Your tasks on Ben's computer".
pub(super) fn tasks(shared: &Shared, at: &At, c: &Contact, all: &[Contact]) -> anyhow::Result<String> {
    let name = c.display_name();
    let token = shared.token();
    let tools = work::known_tools(shared, &c.device_id)?;
    let rows: String = work::tasks(shared, &c.device_id)?
        .into_iter()
        .filter(|t| t.state != TaskState::Ended)
        .map(|t| {
            let state = match t.state {
                TaskState::Asked => text::CHAT_TASK_ASKED,
                TaskState::Running => text::CHAT_TASK_RUNNING,
                TaskState::Locked => text::CHAT_TASK_LOCKED,
                TaskState::Ended => "",
            };
            let state = match t.ends_at.as_deref().filter(|_| t.state == TaskState::Running) {
                Some(end) => text::chat_until(state, &day(end)),
                None => state.to_owned(),
            };
            let purpose = if t.purpose.trim().is_empty() {
                String::new()
            } else {
                format!(r#"<p><bdi>{}</bdi></p>"#, esc(t.purpose.trim()))
            };
            let things: Vec<String> = t
                .ops
                .iter()
                .map(|o| match tools.get(&o.tool) {
                    Some(tool) => {
                        let fixed = o.fix.iter().map(|(k, v)| (k.clone(), work_ui::shown(v))).collect();
                        format!("{}{}", work_ui::sign(tool.kind), tool.sentence(&fixed))
                    }
                    None => o.tool.clone(),
                })
                .collect();
            format!(
                r#"<li class="chat-task"><strong><bdi>{}</bdi></strong> <span class="quiet">{}</span>{purpose}{}</li>"#,
                esc(&t.name),
                esc(&state),
                items(&things, text::CHAT_NONE)
            )
        })
        .collect();
    let list = if rows.is_empty() {
        format!("<p>{}</p>", esc(&text::chat_tasks_none(&name)))
    } else {
        format!(r#"<ul class="chat-tasks">{rows}</ul>"#)
    };
    Ok(card(
        Kind::Shows,
        &format!("{} {}", esc(text::CHAT_TASKS_OF), who_html(c, all)),
        &[text::CHAT_KNOWN_EARLIER],
        &format!(
            r#"{list}<p class="quiet">{}</p>{}{}"#,
            esc(&text::chat_tasks_what(&name)),
            there_leads(shared, at, c, "pill")?,
            wishes_at(&at.action, token, &[Intent::Use], Some(&c.device_id))
        ),
    ))
}

/// "Do it on …'s computer", as the form of a row names it.
pub(super) fn said(f: &HashMap<String, String>) -> Option<Said> {
    if !f.contains_key("run") {
        return None;
    }
    let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    let values = f.iter().filter(|(k, _)| k.starts_with("v-")).map(|(k, v)| (k.clone(), v.clone())).collect();
    Some(Said::Run { who: get("who")?, agent: get("agent")?, op: get("op")?, values })
}

/// Sends the one call a "Do it" names. Where nothing was sent, the conversation keeps why,
/// for the card.
pub(super) fn run(shared: &Shared, talk: &crate::daemon::chat::Talk, said: &Said) -> anyhow::Result<()> {
    let Said::Run { who, agent, op, values } = said else { return Ok(()) };
    let Some(c) = shared.store.contact(who)?.filter(|c| c.state == crate::store::ContactState::Accepted) else {
        return Ok(());
    };
    let mut f: HashMap<String, String> = values.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    f.insert("agent".into(), agent.clone());
    f.insert("op".into(), op.clone());
    if let Err(why) = work_ui::do_call(shared, &c, &f)? {
        talk.tell_not_done(why);
    }
    Ok(())
}

/// What the person pressed, for the line of the conversation.
pub(super) fn run_words(shared: &Shared, said: &Said) -> String {
    let Said::Run { who, agent, op, values } = said else { return String::new() };
    let Some(c) = shared.store.contact(who).ok().flatten() else { return text::DO_IT.to_owned() };
    let what = work_ui::thing_words(shared, &c, agent, op, values).ok().flatten().unwrap_or_else(|| op.clone());
    text::chat_did_run(&c.display_name(), &what)
}
