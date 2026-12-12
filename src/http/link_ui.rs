//! Linking with someone new, guided (SPEC-UI 06): "Who has the invite?", then either the
//! invite with its PIN and a waiting line, or one form for an invite and its PIN.
//!
//! The portal always creates an invite with a PIN; one without stays in the CLI. The invite
//! and the PIN show once, in the answer to "I invite someone". The live refresh keeps them
//! (`data-keep`) and adds "You are linked with …" once the other side has typed the PIN.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Query, State},
    response::Response,
};
use serde::Deserialize;

use super::{
    conversation::{klopf_bubble, you_bubble},
    html::{Nav, Page, esc, form},
    text,
    ui::{Fields, render, stale, token_ok},
    waiting_ui::run_verify,
};
use crate::{
    daemon::{
        Shared,
        linking::{self, Invite, LinkError, LinkOutcome},
    },
    proto::link::parse_target,
    store::{Contact, ContactState, InviteState},
};

#[derive(Debug, Deserialize, Default)]
pub(super) struct LinkQuery {
    /// The invite this page showed, by its key.
    invite: Option<String>,
    /// "I have an invite".
    have: Option<String>,
}

/// What the page shows below the question.
enum Path {
    Ask,
    /// The invite just made: its link and PIN show this once.
    Invite(Invite),
    /// An invite shown earlier, by its key.
    Waiting(String),
    /// The form for an invite and its PIN, with what was typed and Klopf's answer.
    Have {
        typed: String,
        answer: Option<String>,
    },
    /// Linked from this side.
    Linked {
        contact: Contact,
        verified: bool,
    },
}

pub(super) async fn start(State(shared): State<Arc<Shared>>, Query(q): Query<LinkQuery>) -> Response {
    let path = match (q.invite, q.have) {
        (Some(key), _) => Path::Waiting(key),
        (None, Some(_)) => Path::Have { typed: String::new(), answer: None },
        _ => Path::Ask,
    };
    render(&shared, page(&shared, path))
}

/// "I invite someone": an invite with a PIN.
pub(super) async fn invite(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = linking::create_invite(&shared, true).and_then(|i| page(&shared, Path::Invite(i)));
    render(&shared, page)
}

/// "Link": the invite and the PIN typed together.
pub(super) async fn have(State(shared): State<Arc<Shared>>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let path = match link_with_pin(&shared, &f).await {
        Ok(p) => p,
        Err(e) => return render(&shared, Err(e)),
    };
    render(&shared, page(&shared, path))
}

async fn link_with_pin(shared: &Arc<Shared>, f: &HashMap<String, String>) -> anyhow::Result<Path> {
    let typed = f.get("target").map(|t| t.trim().to_owned()).unwrap_or_default();
    let pin = f.get("pin").map(String::as_str).unwrap_or("");
    let again = |answer: String| Path::Have { typed: typed.clone(), answer: Some(answer) };
    let Some(target) = parse_target(&typed) else {
        return Ok(again(text::NOT_A_LINK.into()));
    };
    let device = target.device.to_string();
    let r = match linking::link(shared, target).await {
        Ok(r) => r,
        Err(LinkError::Internal(e)) => return Err(e),
        Err(LinkError::NotSetUp) => return Ok(again(text::SETUP_FIRST.into())),
        Err(e) => return Ok(again(e.to_string())),
    };
    let contact = |id: &str| shared.store.contact(id);
    Ok(match r.outcome {
        // An invite without a PIN: linked, not checked.
        LinkOutcome::Linked => match contact(&device)? {
            Some(c) => Path::Linked { verified: c.verified, contact: c },
            None => again(text::INTERNAL.into()),
        },
        LinkOutcome::PinNeeded => {
            let Some(c) = contact(&device)? else { return Ok(again(text::INTERNAL.into())) };
            let (message, _, _, linked) = run_verify(shared, &c, pin).await?;
            match contact(&device)?.filter(|c| linked && c.state == ContactState::Accepted) {
                Some(c) => Path::Linked { verified: true, contact: c },
                None => again(message),
            }
        }
        LinkOutcome::Knocked => again(text::KNOCKED.into()),
        LinkOutcome::InviteRefused => again(text::INVITE_REFUSED.into()),
        LinkOutcome::Declined => again(text::DECLINED.into()),
    })
}

fn who(c: &Contact) -> String {
    match c.device_label.as_deref().filter(|l| !l.trim().is_empty()) {
        Some(l) => format!("{} · {l}", c.display_name()),
        None => c.display_name(),
    }
}

/// "You are linked with Dana · Studio laptop." and the two ways on.
fn linked(c: &Contact, verified: bool) -> String {
    let name = c.display_name();
    let why = if verified { text::sees_nothing_yet(&name) } else { text::LINK_NO_PIN_ASKED.to_owned() };
    format!(
        r#"{bubble}<div class="replies"><a class="pill pill--primary" href="/contacts/{id}/folders?mode=share">{share}</a><a class="pill" href="/contacts/{id}">{done}</a></div>"#,
        bubble = klopf_bubble(
            &format!(
                r#"<h3 class="done-mark">{}</h3><p class="quiet">{}</p>"#,
                esc(&text::you_are_linked_with(&who(c))),
                esc(&why)
            ),
            ""
        ),
        id = esc(&c.device_id),
        share = esc(text::SHARE_A_FOLDER),
        done = esc(text::DONE_FOR_NOW),
    )
}

fn page(shared: &Shared, path: Path) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let token = shared.token();
    let mut s = klopf_bubble(&format!("<p>{}</p>", esc(text::LINK_WHO_HAS)), "");
    let mut url = "/link".to_owned();
    let mut live = None;
    match path {
        Path::Ask => {
            s.push_str(&format!(
                r#"<div class="replies">{}<a class="pill" href="/link?have=1">{}</a></div>"#,
                form(
                    "/link/invite",
                    token,
                    &format!(r#"<button class="pill pill--primary">{}</button>"#, esc(text::I_INVITE_SOMEONE))
                ),
                esc(text::I_HAVE_AN_INVITE),
            ));
        }
        Path::Invite(i) => {
            s.push_str(&you_bubble(text::I_INVITE_SOMEONE));
            let pin = i.pin.as_deref().map(crate::proto::pin::spaced).unwrap_or_default();
            s.push_str(&format!(
                r#"<div id="invite-shown" data-keep data-invite="{key}">{one}{two}</div>"#,
                key = esc(&i.key),
                one = klopf_bubble(
                    &format!(
                        r#"<h3>{}</h3><p class="quiet">{}</p><div class="replies replies--left"><button type="button" class="pill pill--accent" data-copy="{}" data-copied="{}">{}</button></div>{}"#,
                        esc(text::LINK_STEP_1),
                        esc(text::LINK_STEP_1_HOW),
                        esc(&i.url),
                        esc(text::COPIED),
                        esc(text::COPY_THE_INVITE),
                        super::html::by_hand(text::COPY_THE_INVITE, &i.url),
                    ),
                    ""
                ),
                two = klopf_bubble(
                    &format!(
                        r#"<h3>{}</h3><p class="pin-digits">{}</p><p class="quiet">{}</p>"#,
                        esc(text::LINK_STEP_2),
                        esc(&pin),
                        esc(text::LINK_STEP_2_WHY)
                    ),
                    ""
                ),
            ));
            s.push_str(&waiting_line());
            url = format!("/link?invite={}", i.key);
            live = Some(rev);
        }
        Path::Waiting(key) => {
            s.push_str(&you_bubble(text::I_INVITE_SOMEONE));
            // Empty: a live refresh keeps the invite and the PIN shown before.
            s.push_str(r#"<div id="invite-shown" data-keep></div>"#);
            let now = crate::daemon::linking::after(std::time::Duration::ZERO);
            match shared.store.invite_state(&key, &now)? {
                Some(InviteState::Used(device)) => {
                    match shared.store.contact(&device)?.filter(|c| c.state == ContactState::Accepted) {
                        Some(c) => s.push_str(&linked(&c, c.verified)),
                        None => s.push_str(&waiting_line()),
                    }
                }
                Some(InviteState::Open) => {
                    s.push_str(&waiting_line());
                    live = Some(rev);
                }
                Some(InviteState::Failed) => s.push_str(&ended(text::PIN_FAILED_THREE_TIMES)),
                Some(InviteState::Outdated(name)) => s.push_str(&ended(&text::needs_update(&name))),
                Some(InviteState::Expired) | None => s.push_str(&ended(text::LINK_EXPIRED)),
            }
            url = format!("/link?invite={}", esc(&key));
        }
        Path::Have { typed, answer } => {
            s.push_str(&you_bubble(text::I_HAVE_AN_INVITE));
            if let Some(a) = answer {
                s.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&a)), " bubble--warn"));
            }
            let inner = format!(
                r#"<h3>{title}</h3><label for="target">{invite}</label><input class="field" id="target" name="target" value="{typed}" placeholder="{paste}" autocomplete="off" spellcheck="false" required><label for="pin">{pin}</label><input class="field field--pin" id="pin" name="pin" inputmode="numeric" autocomplete="one-time-code" pattern="[0-9 ]{{6,7}}" maxlength="7" placeholder="000 000" required><p class="quiet">{tries}</p><div class="replies replies--left"><button class="pill pill--primary">{link}</button></div>"#,
                title = esc(text::LINK_PASTE),
                invite = esc(text::LINK_THE_INVITE),
                typed = esc(&typed),
                paste = esc(text::LINK_PASTE_HERE),
                pin = esc(text::LINK_THE_PIN),
                tries = esc(text::LINK_THREE_TRIES),
                link = esc(text::LINK_BUTTON_SHORT),
            );
            s.push_str(&klopf_bubble(&form("/link/have", token, &inner), " bubble--wide"));
            url = "/link?have=1".into();
        }
        Path::Linked { contact, verified } => {
            s.push_str(&you_bubble(text::I_HAVE_AN_INVITE));
            s.push_str(&linked(&contact, verified));
        }
    }
    let again = if matches!(url.as_str(), "/link") {
        String::new()
    } else {
        format!(
            r#"<p class="foot-note">{} <a href="/link">{}</a></p>"#,
            if live.is_some() { esc(text::LINK_GONE) } else { String::new() },
            esc(text::START_AGAIN)
        )
    };
    Ok(Page {
        nav: Nav::None,
        kind: "link",
        url,
        live,
        side: true,
        body: format!(
            r#"<header class="head"><div class="head__top"><div><h1 class="head__name">{title}</h1><span class="head__sub">{sub}</span></div></div></header><div class="stream" id="link-new">{s}{again}</div>"#,
            title = esc(text::LINK_NEW_TITLE),
            sub = esc(text::LINK_NEW_SUB),
        ),
    })
}

fn waiting_line() -> String {
    format!(
        r#"<p class="waiting-line" role="status"><span class="dots" aria-hidden="true"><span></span><span></span><span></span></span>{}</p>"#,
        esc(text::LINK_WAITING)
    )
}

fn ended(sentence: &str) -> String {
    format!(
        r#"{}<div class="replies"><a class="pill pill--primary" href="/link">{}</a></div>"#,
        klopf_bubble(&format!("<p>{}</p>", esc(sentence)), " bubble--warn"),
        esc(text::START_AGAIN)
    )
}
