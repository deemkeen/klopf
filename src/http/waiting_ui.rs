//! The web UI of M12: the card "Waiting for you" with every kind of item, the PIN and the hold
//! switches on the contact page, and the page that asks a contact for a folder.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, State},
    response::Response,
};

use super::{
    asks::{verify_answer, verify_error_sentence},
    html::{Nav, Page, esc, feedback, form},
    text,
    ui::{ContactView, contact_page, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared,
        asks::{self, AskError},
        grants,
        messages::{self, contact_handle},
        pin::{self, Verify},
    },
    proto::{link::parse_device_id, msg::GrantAsk},
    store::{Contact, ContactState},
};

type Fields = Form<HashMap<String, String>>;

/// A proposed program as escaped HTML: the whole text, or its changed lines marked.
pub(super) fn program_html(shared: &Shared, contact: &str, tool: &str, sha256: &str) -> anyhow::Result<Option<String>> {
    let Some((program, diff)) = crate::daemon::tasks::program_and_diff(shared, contact, tool, sha256)? else {
        return Ok(None);
    };
    Ok(Some(match diff {
        Some(diff) => diff
            .iter()
            .map(|d| match d {
                crate::tasks::toolbox::DiffLine::Same(l) => format!("  {}", esc(l)),
                crate::tasks::toolbox::DiffLine::Removed(l) => format!(r#"<del>- {}</del>"#, esc(l)),
                crate::tasks::toolbox::DiffLine::Added(l) => format!(r#"<ins>+ {}</ins>"#, esc(l)),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        None => esc(&program),
    }))
}

/// Send, Discard, Dismiss, Extend by 30 days and Let it end, from the card on Home.
pub(super) async fn waiting_action(
    State(shared): State<Arc<Shared>>,
    Path((kind, key, decision)): Path<(String, String, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let answer = decide(&shared, &kind, &key, &decision).await;
    if let Some(contact) = f.get("back").and_then(|b| b.strip_prefix("/contacts/")) {
        let label = f.get("label").cloned().unwrap_or_default();
        let page = answer.and_then(|(sentence, _)| {
            super::conversation::page(
                &shared,
                contact,
                super::conversation::View { done: Some((label, sentence)), ..Default::default() },
            )
        });
        return render(&shared, page);
    }
    let page = answer.and_then(|notice| super::ui::home_with_notice(&shared, notice));
    render(&shared, page)
}

async fn decide(shared: &Arc<Shared>, kind: &str, key: &str, decision: &str) -> anyhow::Result<(String, bool)> {
    let seq = key.parse::<i64>().ok();
    let held = |done: bool, send: bool| match (done, send) {
        (true, true) => (text::RELEASED.to_owned(), true),
        (true, false) => (text::DISCARDED.to_owned(), true),
        (false, _) => (text::NO_SUCH_HELD.to_owned(), false),
    };
    Ok(match (kind, decision, seq) {
        ("message", "send" | "discard", Some(seq)) => {
            let send = decision == "send";
            match messages::decide_held(shared, seq, send).await? {
                Ok(done) => held(done, send),
                Err(why) => (why, false),
            }
        }
        ("message_in", "pass", Some(seq)) => {
            if messages::pass_held_incoming(shared, seq)? {
                (text::PASSED_ON.to_owned(), true)
            } else {
                (text::NO_SUCH_HELD.to_owned(), false)
            }
        }
        ("message_in", "discard", Some(seq)) => held(messages::discard_held_incoming(shared, seq)?, false),
        ("ask", "send" | "discard", Some(seq)) => {
            let send = decision == "send";
            held(asks::decide_held(shared, seq, send)?, send)
        }
        ("incoming", "dismiss", Some(seq)) => {
            if asks::dismiss(shared, seq)? {
                (text::ASK_DISMISSED.to_owned(), true)
            } else {
                (text::NO_SUCH_ASK.to_owned(), false)
            }
        }
        ("ending", "extend", _) => match grants::extend_30(shared, key)? {
            Ok(g) => (text::extended_until(&super::ui::date(g.expires_at.as_deref().unwrap_or_default())), true),
            Err(e) => (e.to_string(), false),
        },
        ("ending", "let-end", _) => {
            if grants::let_end(shared, key)? {
                (text::LETTING_IT_END.to_owned(), true)
            } else {
                (grants::GrantError::NoSuchGrant.to_string(), false)
            }
        }
        _ => (text::NO_SUCH_HELD.to_owned(), false),
    })
}

// ---------- the contact page ----------

/// What the field for the PIN of a knock answers.
#[derive(Debug, Clone, Default)]
pub(super) struct PinView {
    /// The answer to a typed PIN, and whether the field shows again.
    pub answer: Option<(String, bool, bool)>,
}

/// The form with the field for six digits. `page` says where the answer shows.
pub(super) fn pin_form(token: &str, device_id: &str, page: &str) -> String {
    form(
        &format!("/contacts/{device_id}/verify"),
        token,
        &format!(
            r#"<input type="hidden" name="page" value="{page}"><label for="pin-{id}">{label}</label><div class="inline"><input id="pin-{id}" name="pin" inputmode="numeric" autocomplete="one-time-code" pattern="[0-9 ]{{6,7}}" maxlength="7" required> <button>{check}</button></div>"#,
            page = esc(page),
            id = esc(&device_id[..8.min(device_id.len())]),
            label = esc(text::PIN_LABEL),
            check = esc(text::CHECK_PIN),
        ),
    )
}

/// For a knock whose invite needs a PIN: the sentence and the field. A linked contact is
/// checked on its sheet.
pub(super) fn verify_section(shared: &Shared, c: &Contact, view: &PinView) -> anyhow::Result<String> {
    let token = shared.token();
    let answer = view.answer.as_ref().map(|(m, ok, _)| feedback(m, *ok)).unwrap_or_default();
    if c.state == ContactState::PendingOut {
        if !shared.pins.needed(&c.device_id) && view.answer.is_none() {
            return Ok(String::new());
        }
        let field =
            if shared.pins.needed(&c.device_id) { pin_form(token, &c.device_id, "contact") } else { String::new() };
        return Ok(format!(
            r#"<section class="card" id="verify"><p>{}</p>{answer}{field}</section>"#,
            esc(text::PIN_NEEDED)
        ));
    }
    Ok(String::new())
}

/// A typed PIN, and the lock of a contact.
pub(super) async fn contact_pin_action(
    shared: &Arc<Shared>,
    c: &Contact,
    action: &str,
    f: &HashMap<String, String>,
) -> anyhow::Result<Option<anyhow::Result<Page>>> {
    let id = c.device_id.as_str();
    let view = ContactView::pin;
    Ok(Some(match action {
        "verify" => {
            let typed = f.get("pin").map(String::as_str).unwrap_or_default();
            let (message, ok, again, linked) = run_verify(shared, c, typed).await?;
            if f.get("page").map(String::as_str) == Some("home") {
                let feedback = (message, ok, linked.then(|| (id.to_owned(), contact_name(shared, id))));
                return Ok(Some(super::ui::computer_with_link(shared, feedback, again.then(|| id.to_owned()))));
            }
            contact_page(shared, id, view(PinView { answer: Some((message, ok, again)) }))
        }
        "lock" | "unlock" => {
            // What may run again, named before it can.
            let tasks = super::conversation::open_tasks(shared, c)?;
            crate::daemon::diagnosis::set_locked(shared, c, action == "lock")?;
            if f.get("page").map(String::as_str) == Some("conversation") {
                let name = c.display_name();
                let label = f.get("label").cloned().unwrap_or_default();
                let sentence = if action == "lock" {
                    text::locked_sentence(&name, true)
                } else {
                    text::you_unlocked(&name, &tasks)
                };
                return Ok(Some(super::conversation::page(
                    shared,
                    id,
                    super::conversation::View { done: Some((label, sentence)), ..Default::default() },
                )));
            }
            if f.get("page").map(String::as_str) == Some("home") {
                let name = c.display_name();
                return Ok(Some(super::ui::home_with_notice(
                    shared,
                    (text::locked_sentence(&name, action == "lock"), true),
                )));
            }
            super::sheet::page(shared, id, Default::default())
        }
        _ => return Ok(None),
    }))
}

fn contact_name(shared: &Shared, id: &str) -> String {
    shared.store.contact(id).ok().flatten().map(|c| c.display_name()).unwrap_or_default()
}

/// Runs the check. Returns the sentence, whether it is good news, whether the field shows
/// again, and whether the two are linked now.
pub(super) async fn run_verify(
    shared: &Arc<Shared>,
    c: &Contact,
    typed: &str,
) -> anyhow::Result<(String, bool, bool, bool)> {
    let name = c.display_name();
    let Some(device) = parse_device_id(&c.device_id) else {
        return Ok((text::NOT_LINKED.into(), false, false, false));
    };
    Ok(match pin::verify(shared, device, typed).await {
        Ok(v) => {
            let name = contact_name(shared, &c.device_id);
            let answer = verify_answer(&v, &name);
            match v {
                Verify::Verified if c.state == ContactState::PendingOut => {
                    (text::linked_with(&name), true, false, true)
                }
                Verify::Verified => (answer.message, true, false, false),
                Verify::PinWrong { tries_left } => (answer.message, false, tries_left > 0, false),
                Verify::InviteEnded | Verify::NoPin => (answer.message, false, false, false),
            }
        }
        Err(pin::VerifyError::Internal(e)) => return Err(e),
        Err(e) => (verify_error_sentence(&e, &name), false, true, false),
    })
}

// ---------- asking for a folder ----------

fn ask_page(
    shared: &Shared,
    c: &Contact,
    answer: Option<(String, bool)>,
    typed: (&str, &str, &str),
) -> anyhow::Result<Page> {
    let token = shared.token();
    let name = c.display_name();
    let agents = shared.store.agents_without_apps()?;
    let (agent, to, note) = typed;
    let through = if agents.len() == 1 {
        format!(r#"<input type="hidden" name="agent" value="{}">"#, esc(&agents[0].name))
    } else {
        let options: String = agents
            .iter()
            .map(|a| {
                format!(
                    r#"<option value="{v}"{sel}>{v}</option>"#,
                    v = esc(&a.name),
                    sel = if a.name == agent { " selected" } else { "" }
                )
            })
            .collect();
        format!(
            r#"<label for="ask-agent">{}</label><select id="ask-agent" name="agent">{options}</select>"#,
            esc(text::THROUGH)
        )
    };
    let answer = answer.map(|(m, ok)| feedback(&m, ok)).unwrap_or_default();
    let inner = format!(
        r#"{through}
<label for="ask-to">{for_label}</label><input id="ask-to" name="to" value="{to}" maxlength="32" autocomplete="off" autocapitalize="none" spellcheck="false" required>
<label for="ask-note">{note_label}</label><textarea id="ask-note" name="note" maxlength="{max}" rows="3">{note}</textarea>
{answer}
<div class="actions"><button>{ask}</button> <a class="button secondary" href="/contacts/{id}">{cancel}</a></div>"#,
        for_label = esc(text::FOR),
        to = esc(to),
        note_label = esc(text::NOTE),
        max = GrantAsk::MAX_NOTE,
        note = esc(note),
        ask = esc(text::ASK),
        id = esc(&c.device_id),
        cancel = esc(text::CANCEL),
    );
    Ok(Page {
        nav: Nav::None,
        kind: "ask",
        url: format!("/contacts/{}/ask", c.device_id),
        live: None,
        side: true,
        body: format!(
            r#"<section class="card"><h1>{}</h1>{}</section>"#,
            esc(&text::ask_title(&name)),
            form(&format!("/contacts/{}/ask", c.device_id), token, &inner)
        ),
    })
}

fn linked(shared: &Shared, id: &str) -> anyhow::Result<Option<Contact>> {
    Ok(shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted))
}

pub(super) async fn ask_get(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    // Without agents of one's own, the person asks with words, in the folders window.
    if shared.store.agents_without_apps().is_ok_and(|a| a.is_empty()) {
        let q = super::folders_ui::FoldersQuery::mode("ask");
        return render(&shared, super::folders_ui::page(&shared, &id, &q, Default::default()).await);
    }
    let page = (|| {
        let Some(c) = linked(&shared, &id)? else { return contact_page(&shared, &id, ContactView::default()) };
        let agent = shared.store.agents_without_apps()?.first().map(|a| a.name.clone()).unwrap_or_default();
        // The contact's agent: the one with a share to us, if there is exactly one.
        let received = shared.store.grants(crate::store::GrantDirection::Received, Some(&c.device_id))?;
        // The person is no agent to ask.
        let to = match received
            .iter()
            .map(|g| g.peer_agent.as_str())
            .filter(|a| *a != crate::store::PERSON)
            .collect::<std::collections::BTreeSet<_>>()
        {
            s if s.len() == 1 => s.into_iter().next().unwrap_or_default().to_owned(),
            _ => String::new(),
        };
        ask_page(&shared, &c, None, (&agent, &to, ""))
    })();
    render(&shared, page)
}

pub(super) async fn ask_post(State(shared): State<Arc<Shared>>, Path(id): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = (|| {
        let Some(c) = linked(&shared, &id)? else { return contact_page(&shared, &id, ContactView::default()) };
        let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
        let (agent, to, note) = (get("agent"), get("to"), f.get("note").cloned().unwrap_or_default());
        let target = format!("{}/{to}", contact_handle(&shared.store.contacts()?, &c.device_id));
        match asks::ask(&shared, &agent, &target, &note)? {
            Ok(a) => {
                let sentence = if a.state == "held" { text::AGENT_HELD } else { text::ASK_SENT };
                contact_page(&shared, &id, ContactView::shares((sentence.to_owned(), true)))
            }
            Err(e) => {
                let m = match e {
                    AskError::TooLong => text::NOTE_TOO_LONG.to_owned(),
                    other => other.to_string(),
                };
                ask_page(&shared, &c, Some((m, false)), (&agent, &to, &note))
            }
        }
    })();
    render(&shared, page)
}
