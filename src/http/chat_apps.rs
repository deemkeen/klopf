//! The card of "Ask Klopf" about apps from outside, such as the Claude app (SPEC-APPS), for
//! [`super::chat_ui`] and [`super::chat_about`].
//!
//! While none is connected, the card is the guide: an address first, then the app, each step
//! with what does it. After that it lists the apps, each with a switch for each contact.
//! A key never stands here: "Connect" leads to the page Apps, which shows it once. The way
//! in, a new key and "Disconnect" are there too.

use std::collections::HashMap;

use super::{
    apps_ui,
    chat_ui::{At, Kind, card, row},
    html::{esc, feedback, switch},
    text,
    ui::{ago, date, save_switch},
};
use crate::{
    daemon::{
        Shared,
        apps::{self, Reach, Way},
        chat::{Said, Talk},
    },
    store::{App, Contact},
};

/// The card. `only`: the contact a conversation is about; the switches are for them alone.
pub(super) fn apps(shared: &Shared, at: &At, all: &[Contact], only: Option<&Contact>) -> anyhow::Result<String> {
    let reach = apps::reach(shared)?;
    let have = shared.store.apps()?;
    if have.is_empty() {
        return first(shared, &reach, all);
    }
    let mut rest = at.talk.done().map(|what| feedback(&what, true)).unwrap_or_default();
    if !reach.on {
        rest.push_str(&format!(r#"<p class="hint warn">{}</p>"#, esc(text::APPS_WAY_CLOSED)));
    } else if reach.state != "listening" {
        rest.push_str(&format!(r#"<p class="hint warn">{}</p>"#, esc(&text::apps_not_yet(reach.reason.as_deref()))));
    }
    for a in &have {
        rest.push_str(&one(shared, at, a, all, only)?);
    }
    rest.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(text::APPS_CONTACTS_HINT)));
    rest.push_str(&row(&format!(r#"<a class="pill" href="/apps">{}</a>"#, esc(text::CHAT_APPS_OPEN))));
    Ok(card(Kind::Shows, &esc(text::CHAT_APPS_TITLE), &[], &rest))
}

fn one(shared: &Shared, at: &At, a: &App, all: &[Contact], only: Option<&Contact>) -> anyhow::Result<String> {
    let known = apps::contacts_of(shared, &a.name)?;
    let ended = a.ended(&crate::proto::msg::now());
    let mut says = text::apps_called(&a.provider, a.last_used_at.as_deref().map(ago).as_deref());
    if ended {
        says = text::apps_key_ends(a.expires_at.as_deref().map(date).as_deref(), true);
    }
    let switches: String = all
        .iter()
        .filter(|c| only.is_none_or(|o| o.device_id == c.device_id))
        .map(|c| {
            let on = known.iter().any(|k| k.device_id == c.device_id);
            let fields = [("app", a.name.as_str()), ("contact", c.device_id.as_str())];
            format!("<li>{}</li>", switch(&at.action, shared.token(), &fields, &c.told_apart(all), on, false, false))
        })
        .collect();
    let switches = if switches.is_empty() {
        format!(r#"<p class="quiet">{}</p>"#, esc(text::NO_CONTACTS_TO_SHOW))
    } else {
        format!(r#"<p class="quiet">{}</p><ul class="switches">{switches}</ul>"#, esc(text::APPS_CONTACTS))
    };
    Ok(format!(
        r#"<h4><a href="/apps#app-{name}">{name}</a></h4><p>{says}</p>{switches}"#,
        name = esc(&a.name),
        says = esc(&says),
    ))
}

/// No app yet: the two steps, the one that is next with its buttons.
fn first(shared: &Shared, reach: &Reach, all: &[Contact]) -> anyhow::Result<String> {
    let address = match &reach.address {
        Some(address) if reach.on => format!("<p>{}</p>", esc(&text::chat_apps_address_there(address))),
        Some(_) => format!(
            r#"<p>{}</p>{}"#,
            esc(text::CHAT_APPS_ADDRESS_OFF),
            row(&format!(r#"<a class="pill" href="/apps">{}</a>"#, esc(text::CHAT_APPS_OPEN)))
        ),
        None => {
            let ways: String = Way::ALL
                .into_iter()
                .map(|w| {
                    format!(r#"<a class="pill" href="/apps?way={}#ways">{}</a>"#, w.as_str(), esc(text::apps_way(w)))
                })
                .collect();
            format!("<p>{}</p>{}", esc(text::CHAT_APPS_ADDRESS), row(&ways))
        }
    };
    let connect = if reach.on {
        apps_ui::short_form(shared, all)?
    } else {
        format!(r#"<p class="quiet">{}</p>"#, esc(text::CHAT_APPS_THEN))
    };
    Ok(card(
        Kind::Shows,
        &esc(text::CHAT_APPS_FIRST),
        &[text::CHAT_APPS_WHAT],
        &format!(
            r#"<ol class="steps"><li><strong>{}</strong>{address}</li><li><strong>{}</strong>{connect}</li></ol><p class="quiet">{}</p>"#,
            esc(text::CHAT_APPS_STEP_ADDRESS),
            esc(text::CHAT_APPS_STEP_APP),
            esc(text::CHAT_APPS_READS),
        ),
    ))
}

/// The switch of a contact, as its form names it.
pub(super) fn said(f: &HashMap<String, String>) -> Option<Said> {
    Some(Said::AppFor { app: f.get("app")?.clone(), who: f.get("contact")?.clone(), on: f.contains_key("visible") })
}

/// Saves the switch, as the page Apps does. Only for an app, and only for a contact.
pub(super) fn save(shared: &Shared, talk: &Talk, said: &Said) -> anyhow::Result<()> {
    let Said::AppFor { app, who, on } = said else { return Ok(()) };
    if shared.store.is_app(app)? && save_switch(shared, app, who, *on)? {
        talk.tell_done(text::SAVED.to_owned());
    }
    Ok(())
}

/// What the person pressed, for the line of the conversation.
pub(super) fn said_words(shared: &Shared, said: &Said) -> String {
    let Said::AppFor { app, who, on } = said else { return String::new() };
    let who = shared.store.contact(who).ok().flatten().map(|c| c.display_name()).unwrap_or_default();
    text::chat_did_app(app, &who, *on)
}
