//! Cards of "Ask Klopf" for what has no card of its own (CHAT-SPEC, section 12), for
//! [`super::chat_ui`] and [`super::chat_about`].
//!
//! "Not read yet" shows the messages the person's agents have not fetched, with the button
//! of Activity, "Mark as read", and the notes the person has not seen. Typed words mark
//! nothing; the button marks what the card showed, and what arrived since stays new.
//!
//! The way to a page that exists ([`Goto`]): what the page holds, and a link. Nothing is
//! opened or done here.

use std::collections::HashMap;

use super::{
    chat_ui::{At, Kind, card, row, who_html, who_link},
    html::{esc, feedback},
    notes, text,
};
use crate::{
    daemon::{
        Shared,
        chat::{Goto, Reason, Said, Step, Talk, Turn, place_of_order, understand},
    },
    store::Contact,
};

/// "Not read yet": the agents' messages, each agent with its button, and the notes.
pub(super) fn unread(shared: &Shared, at: &At, all: &[Contact]) -> anyhow::Result<String> {
    let token = esc(shared.token());
    let mut rest = at.talk.done().map(|what| feedback(&what, true)).unwrap_or_default();
    let agents = shared.store.unread_by_agent()?;
    let form = |marks: &str, says: &str, size: &str| {
        format!(
            r#"<form method="post" action="{}"><input type="hidden" name="token" value="{token}"><input type="hidden" name="read" value="1">{marks}<button class="pill{}">{}</button></form>"#,
            esc(&at.action),
            size,
            esc(says)
        )
    };
    let mark = |agent: &str, upto: i64| format!(r#"<input type="hidden" name="m-{}" value="{upto}">"#, esc(agent));
    if !agents.is_empty() {
        let rows: String = agents
            .iter()
            .map(|u| {
                format!(
                    r#"<li class="choices__row"><span class="choices__text">{}</span>{}</li>"#,
                    esc(&text::not_read_yet(&u.agent, u.count)),
                    form(&mark(&u.agent, u.upto), text::MARK_AS_READ, " small")
                )
            })
            .collect();
        rest.push_str(&format!(r#"<ul class="choices">{rows}</ul>"#));
        rest.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(text::CHAT_MARK_WHAT)));
    }
    let new: Vec<(&Contact, u64)> = notes::open_notes(shared)?
        .into_iter()
        .filter(|o| o.new > 0)
        .filter_map(|o| Some((all.iter().find(|c| c.device_id == o.contact)?, o.new)))
        .collect();
    if !new.is_empty() {
        let rows: String = new
            .iter()
            .map(|(c, n)| {
                format!(
                    r#"<li class="choices__row"><span class="choices__text">{}</span>{}</li>"#,
                    esc(&text::chat_notes_new(*n)),
                    who_link(c, all, &format!("/contacts/{}", c.device_id))
                )
            })
            .collect();
        rest.push_str(&format!(
            r#"<h4>{}</h4><ul class="choices">{rows}</ul><p class="quiet">{}</p>"#,
            esc(text::CHAT_NOTES_TITLE),
            esc(text::CHAT_NOTES_WHAT)
        ));
    }
    if agents.is_empty() && new.is_empty() {
        rest.push_str(&format!("<p>{}</p>", esc(text::CHAT_ALL_READ)));
    }
    let marks: String = agents.iter().map(|u| mark(&u.agent, u.upto)).collect();
    let every = if agents.len() > 1 { form(&marks, text::CHAT_MARK_ALL, "") } else { String::new() };
    rest.push_str(&row(&format!(r#"{every}<a class="pill" href="/activity">{}</a>"#, esc(text::CHAT_OPEN_ACTIVITY))));
    Ok(card(Kind::Shows, &esc(text::CHAT_UNREAD_TITLE), &[], &rest))
}

/// "Mark as read", as its form names it.
pub(super) fn said(f: &HashMap<String, String>) -> Option<Said> {
    let mut marks: Vec<(String, i64)> =
        f.iter().filter_map(|(k, v)| Some((k.strip_prefix("m-")?.to_owned(), v.parse().ok()?))).collect();
    marks.sort();
    (f.contains_key("read") && !marks.is_empty()).then_some(Said::MarkRead(marks))
}

/// Marks what the card showed as read, as Activity does.
pub(super) fn mark(shared: &Shared, talk: &Talk, marks: &[(String, i64)]) -> anyhow::Result<()> {
    let mut done = vec![];
    for (agent, upto) in marks {
        if super::ui::mark_up_to(shared, agent, *upto)? {
            done.push(text::marked_as_read(agent));
        }
    }
    if !done.is_empty() {
        talk.tell_done(done.join(" "));
    }
    Ok(())
}

/// The links to a page: one, or one for each contact where the page is a contact's and the
/// words named none.
fn links(at: &At, page: Goto, who: Option<&str>, all: &[Contact]) -> String {
    let url = |c: &Contact| {
        let id = &c.device_id;
        match page {
            Goto::Contact => at.larger(&format!("/contacts/{id}/sheet")),
            Goto::Share => format!("/contacts/{id}/share"),
            _ => format!("/contacts/{id}"),
        }
    };
    let one = |href: &str, says: &str| {
        format!(
            r#"<div class="replies replies--left"><a class="pill pill--primary" href="{}">{}</a></div>"#,
            esc(href),
            esc(says)
        )
    };
    if !page.of_a_contact() {
        let href = match page {
            Goto::Link => "/link",
            Goto::Agents => "/agents",
            Goto::Records => "/tasks",
            Goto::Activity => "/activity",
            Goto::Apps => "/apps",
            _ => "/advanced",
        };
        return one(href, &text::chat_open_page(&name(page, None)));
    }
    match who.and_then(|id| all.iter().find(|c| c.device_id == id)) {
        Some(c) => {
            let first = one(&url(c), &text::chat_open_page(&name(page, Some(c))));
            let more = if page == Goto::Contact {
                format!(
                    r#"<p class="quiet">{} <a href="/contacts/{}/advanced">{}</a></p>"#,
                    esc(text::CHAT_PAGE_CONTACT_MORE),
                    esc(&c.device_id),
                    esc(text::CHAT_PAGE_CONTACT_ADVANCED)
                )
            } else {
                String::new()
            };
            format!("{first}{more}")
        }
        None if all.is_empty() => one("/link", text::LINK_NEW),
        None => {
            let each: String = all.iter().map(|c| who_link(c, all, &url(c))).collect();
            format!(
                r#"<p class="quiet">{}</p><div class="replies replies--left">{each}</div>"#,
                esc(text::CHAT_PAGE_WHOSE)
            )
        }
    }
}

/// What a page is called, as its own heading or tab says it.
pub(super) fn name(page: Goto, who: Option<&Contact>) -> String {
    let who = who.map(|c| c.display_name());
    match page {
        Goto::Computer => text::NAV_COMPUTER.to_owned(),
        Goto::Link => text::LINK_NEW.to_owned(),
        Goto::Contact => who.map(|w| text::what_may_do(&w)).unwrap_or_else(|| text::CHAT_PAGE_CONTACT.to_owned()),
        Goto::Share => text::SHARE_A_FOLDER.to_owned(),
        Goto::Note => who.map(|w| text::chat_page_note_with(&w)).unwrap_or_else(|| text::CHAT_PAGE_NOTE.to_owned()),
        Goto::Agents => text::NAV_AGENTS.to_owned(),
        Goto::Records => text::NAV_TASKS.to_owned(),
        Goto::Activity => text::NAV_ACTIVITY.to_owned(),
        Goto::Apps => text::NAV_APPS.to_owned(),
    }
}

fn holds(page: Goto) -> &'static str {
    match page {
        Goto::Computer => text::CHAT_PAGE_COMPUTER_HOLDS,
        Goto::Link => text::CHAT_PAGE_LINK_HOLDS,
        Goto::Contact => text::CHAT_PAGE_CONTACT_HOLDS,
        Goto::Share => text::CHAT_PAGE_SHARE_HOLDS,
        Goto::Note => text::CHAT_PAGE_NOTE_HOLDS,
        Goto::Agents => text::CHAT_PAGE_AGENTS_HOLDS,
        Goto::Records => text::CHAT_PAGE_RECORDS_HOLDS,
        Goto::Activity => text::CHAT_PAGE_ACTIVITY_HOLDS,
        Goto::Apps => text::CHAT_PAGE_APPS_HOLDS,
    }
}

/// The card that leads to a page that exists.
pub(super) fn way(at: &At, page: Goto, who: Option<&str>, all: &[Contact]) -> String {
    let c = who.and_then(|id| all.iter().find(|c| c.device_id == id));
    let title = match c {
        Some(c) if page == Goto::Share => format!("{} · {}", esc(&name(page, None)), who_html(c, all)),
        _ => esc(&name(page, c)),
    };
    card(Kind::Shows, &title, &[holds(page), text::CHAT_PAGE_ONLY_LEADS], &links(at, page, who, all))
}

/// Under "Klopf takes no order": where what the words order is done, if a page is the place
/// for it. `who` is the contact a conversation is about (C7).
pub(super) fn way_of_order(
    shared: &Shared,
    at: &At,
    turn: &Turn,
    who: Option<&str>,
    all: &[Contact],
) -> anyhow::Result<String> {
    let (Said::Words(typed), Step::NotUnderstood(Reason::Decides)) = (&turn.said, &turn.step) else {
        return Ok(String::new());
    };
    let Some((page, named)) = place_of_order(typed, &understand::known(shared)?) else { return Ok(String::new()) };
    let who = who.filter(|_| page.of_a_contact()).or(named.as_deref());
    Ok(format!(
        r#"<div class="understand"><p>{}</p><p class="quiet">{}</p>{}</div>"#,
        esc(text::CHAT_ORDER_DONE_THERE),
        esc(holds(page)),
        links(at, page, who, all)
    ))
}
