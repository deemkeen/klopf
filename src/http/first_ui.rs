//! "What do you want to do first?" (CHAT-SPEC, C9): one card, in Klopf's conversation at `/`
//! and in "Ask Klopf" while nothing is asked there yet. Where the question stands is
//! [`crate::daemon::first`]'s. Every button is a way to a page or card that exists; none
//! links, shares or starts anything.

use std::sync::Arc;

use axum::{extract::State, response::Response};

use super::{
    chat_ui::{self, Kind, card, row, who_html},
    html::esc,
    text,
    ui::{self, Fields, render, stale, token_ok},
};
use crate::daemon::{
    Shared,
    chat::{Intent, Said},
    first::{self, First},
    linking,
};

/// Where the card stands, and where a button of it leads back to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum From {
    Home,
    Chat,
}

impl From {
    fn key(self) -> &'static str {
        match self {
            From::Home => "home",
            From::Chat => "chat",
        }
    }
}

fn button(shared: &Shared, from: From, goal: &str, class: &str, says: &str, what: Option<&str>) -> String {
    let named = what.map(|w| format!(r#" aria-label="{}""#, esc(w))).unwrap_or_default();
    format!(
        r#"<form method="post" action="/first"><input type="hidden" name="token" value="{}"><input type="hidden" name="from" value="{}"><button class="pill{class}" name="goal" value="{goal}"{named}>{}</button></form>"#,
        esc(shared.token()),
        from.key(),
        esc(says)
    )
}

fn choice(title: &str, what: &str, way: &str) -> String {
    format!(
        r#"<li class="choices__row"><span class="choices__text"><span class="choices__who">{}</span><span class="quiet">{}</span></span>{way}</li>"#,
        esc(title),
        esc(what)
    )
}

/// The card, where there is one to show.
pub(super) fn question(shared: &Shared, from: From) -> anyhow::Result<Option<String>> {
    let Some(now) = first::now(shared)? else { return Ok(None) };
    let press = |goal: &str, class: &str, says: &str, what: Option<&str>| button(shared, from, goal, class, says, what);
    let not_now = press("not-now", "", text::FIRST_NOT_NOW, None);
    Ok(Some(match now {
        First::Ask => {
            let link = format!(
                r#"<a class="pill small" href="/link" aria-label="{}">{}</a>"#,
                esc(text::FIRST_LINK),
                esc(text::FIRST_LINK_GO)
            );
            let rows = [
                choice(text::FIRST_LINK, text::FIRST_LINK_WHAT, &link),
                choice(
                    text::FIRST_SHARE,
                    text::FIRST_SHARE_WHAT,
                    &press("share", " small", text::FIRST_SHARE_GO, Some(text::FIRST_SHARE)),
                ),
                choice(
                    text::FIRST_AGENT,
                    text::FIRST_AGENT_WHAT,
                    &press("agent", " small", text::FIRST_AGENT_GO, Some(text::FIRST_AGENT)),
                ),
                choice(
                    text::FIRST_LOOK,
                    text::FIRST_LOOK_WHAT,
                    &press("look", " small", text::FIRST_LOOK_GO, Some(text::FIRST_LOOK)),
                ),
            ]
            .concat();
            card(
                Kind::Asks,
                &esc(text::FIRST_QUESTION),
                &[text::FIRST_ONE_WAY_IN],
                &format!(
                    r#"<ul class="choices">{rows}</ul><p class="quiet">{}</p>{}"#,
                    esc(text::FIRST_LATER),
                    row(&not_now)
                ),
            )
        }
        First::ShareAfterLink => {
            let link = format!(r#"<a class="pill pill--primary" href="/link">{}</a>"#, esc(text::LINK_WITH_SOMEONE));
            let other = press("ask", "", text::FIRST_OTHER, None);
            card(
                Kind::Asks,
                &esc(text::FIRST_SHARE_LINK),
                &[text::FIRST_SHARE_LINK_WHAT],
                &row(&format!("{link}{other}{not_now}")),
            )
        }
        First::ShareWith(contacts) => {
            let ways: String = contacts
                .iter()
                .map(|c| {
                    format!(
                        r#"<a class="pill pill--primary" href="/contacts/{}/folders?mode=share"><span>{} {}</span></a>"#,
                        esc(&c.device_id),
                        esc(text::FIRST_SHARE_WITH),
                        who_html(c, &contacts)
                    )
                })
                .collect();
            card(
                Kind::Asks,
                &esc(text::FIRST_SHARE_NOW),
                &[text::FIRST_SHARE_NOW_WHAT],
                &row(&format!("{ways}{not_now}")),
            )
        }
    }))
}

/// A button of the card.
pub(super) async fn choose(State(shared): State<Arc<Shared>>, axum::Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let home = f.get("from").is_some_and(|w| w == From::Home.key());
    let done = match f.get("goal").map(String::as_str) {
        _ if !linking::is_set_up(&shared).unwrap_or(false) => Ok(()),
        Some("share") => first::share(&shared),
        Some("ask") => first::ask_again(&shared),
        // Both are cards of "Ask Klopf", and need no one else.
        Some(goal @ ("agent" | "look")) => {
            let said = if goal == "agent" { Said::Button(Intent::Agent, None) } else { Said::Help };
            let shown = match first::end(&shared) {
                Ok(()) => chat_ui::take(&shared, said).await,
                Err(e) => Err(e),
            };
            return render(&shared, shown.and_then(|()| chat_ui::page(&shared)));
        }
        Some("not-now") => match first::end(&shared) {
            Ok(()) if home => {
                return render(&shared, ui::home_with_notice(&shared, (text::FIRST_LEFT.to_owned(), true)));
            }
            done => done,
        },
        _ => Ok(()),
    };
    let page = match done {
        Err(e) => Err(e),
        Ok(()) if home => ui::home_with_klopf(&shared, Default::default()),
        Ok(()) => chat_ui::page(&shared),
    };
    render(&shared, page)
}
