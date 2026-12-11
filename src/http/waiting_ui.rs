//! The web UI of M12: the card "Waiting for you" with every kind of item, the PIN and the hold
//! switches on the contact page, and the page that asks a contact for a folder.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, State},
    response::Response,
};

use super::{
    asks::{held_items, verify_answer, verify_error_sentence},
    html::{Nav, Page, button_form, esc, feedback, form, switch},
    text,
    ui::{ContactView, contact_page, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared, approvals,
        asks::{self, AskError},
        grants,
        messages::{self, contact_handle},
        pin::{self, Verify},
    },
    proto::{link::parse_device_id, msg::GrantAsk, pin::spaced},
    store::{Contact, ContactState},
};

type Fields = Form<HashMap<String, String>>;

fn ago(timestamp: &str) -> String {
    super::ui::ago(timestamp)
}

/// The card "Waiting for you": approvals, held messages and asks, incoming asks and shares
/// that end soon, oldest first within each kind. Shown when something waits, or to answer a
/// decision.
pub(super) fn waiting_card(shared: &Shared, notice: Option<&(String, bool)>) -> anyhow::Result<String> {
    let token = shared.token();
    let contacts = shared.store.contacts()?;
    let name_of = |device: &str| {
        contacts
            .iter()
            .find(|c| c.device_id == device)
            .map(Contact::display_name)
            .unwrap_or_else(|| super::html::short(device).to_owned())
    };
    let mut rows = String::new();
    let row = |id: &str, sentence: &str, extra: &str, when: &str, buttons: String| {
        format!(
            r#"<li class="row" id="{id}"><div class="grow">{sentence}{extra}<br><span class="muted small">{when}</span></div><div class="actions">{buttons}</div></li>"#,
            id = esc(id),
            sentence = esc(sentence),
            when = esc(when),
        )
    };
    let quote = |t: &str| format!(r#"<blockquote class="held-text">{}</blockquote>"#, esc(t));

    for w in approvals::waiting(shared)? {
        let seq = w.approval.seq;
        rows.push_str(&row(
            &format!("approval-{seq}"),
            &w.sentence(),
            "",
            &ago(&w.approval.created_at),
            button_form(&format!("/approvals/{seq}/allow"), token, text::ALLOW_ONCE, "", &[])
                + &button_form(&format!("/approvals/{seq}/decline"), token, text::DECLINE, "secondary", &[]),
        ));
    }
    for w in crate::daemon::tasks::waiting(shared)? {
        let seq = w.approval.seq;
        let mut lines = String::new();
        for o in &w.ops {
            lines.push_str(&format!(r#"<li class="op-{}">{}</li>"#, esc(&o.change), esc(&o.sentence)));
        }
        for t in &w.tools {
            let mut line = esc(&t.sentence);
            if let Some(p) = t.program.as_ref().filter(|p| p.state != "same") {
                line.push_str(&format!(" · {}", esc(&p.summary)));
                line.push_str(&program_details(shared, &w.proposal.contact, &t.name, &p.sha256)?);
                if !p.uses.is_empty() {
                    let words: Vec<String> = p.uses.iter().map(|u| format!("<code>{}</code>", esc(u))).collect();
                    line.push_str(&format!(" · uses: {}", words.join(", ")));
                }
            }
            if let Some(u) = &t.used_by {
                line.push_str(&format!(" · {}", esc(u)));
            }
            if !t.run.is_empty() {
                line.push_str(&format!(
                    r#"<br><span class="muted small">{} <code>{}</code></span>"#,
                    esc(text::RUNS),
                    esc(&t.run.join(" "))
                ));
            }
            for p in &t.params {
                line.push_str(&format!(r#"<br><span class="muted small">{}</span>"#, esc(p)));
            }
            lines.push_str(&format!("<li>{line}</li>"));
        }
        let mut note = w.responsibility().map(|n| format!(r#"<p class="small">{}</p>"#, esc(&n))).unwrap_or_default();
        if let Some(p) = w.purpose() {
            note.push_str(&format!(r#"<p class="small"><em>{}</em></p>"#, esc(&text::their_words(&w.name, &p))));
        }
        let approve = if w.asks_changes() {
            super::html::form(
                &format!("/approvals/{seq}/allow"),
                token,
                &format!(
                    r#"<fieldset class="changes"><legend>{legend}</legend><label><input type="radio" name="changes" value="now"> {now}</label> <label><input type="radio" name="changes" value="ask" checked> {ask}</label></fieldset><button>{approve}</button>"#,
                    legend = esc(text::CHANGES),
                    now = esc(text::CHANGES_NOW),
                    ask = esc(text::CHANGES_ASK),
                    approve = esc(text::APPROVE),
                ),
            )
        } else {
            button_form(&format!("/approvals/{seq}/allow"), token, text::APPROVE, "", &[])
        };
        rows.push_str(&format!(
            r#"<li class="row" id="approval-{seq}"><div class="grow"><strong>{heading}</strong><ul class="proposal">{lines}</ul>{note}<span class="muted small">{when}</span></div><div class="actions">{buttons}</div></li>"#,
            heading = esc(&w.heading()),
            when = esc(&ago(&w.approval.created_at)),
            buttons = approve
                + &button_form(&format!("/approvals/{seq}/decline"), token, text::DECLINE, "secondary", &[])
                + &button_form(
                    &format!("/contacts/{}/lock", w.proposal.contact),
                    token,
                    &text::lock_label(&name_of(&w.proposal.contact)),
                    "danger",
                    &[("page", "home")]
                ),
        ));
    }
    for c in crate::daemon::task_agents::waiting_call_views(shared)? {
        let seq = c.call.approval;
        let values: String = c
            .values
            .iter()
            .map(|(k, v)| format!(r#"<li><code>{}</code>: <pre class="value">{}</pre></li>"#, esc(k), esc(v)))
            .collect();
        rows.push_str(&format!(
            r#"<li class="row" id="approval-{seq}"><div class="grow"><strong>{heading}</strong><ul class="proposal"><li>{sentence}</li>{values}</ul><span class="muted small">{when}</span></div><div class="actions">{buttons}</div></li>"#,
            heading = esc(&text::call_heading(&c.name, &c.task_name)),
            sentence = esc(&c.op.sentence),
            when = esc(&ago(&c.call.created_at)),
            buttons = button_form(&format!("/approvals/{seq}/allow"), token, text::RUN, "", &[])
                + &button_form(&format!("/approvals/{seq}/decline"), token, text::REFUSE, "secondary", &[])
                + &button_form(
                    &format!("/tasks/{}/lock", c.call.agent),
                    token,
                    &text::lock_task_label(&c.task_name),
                    "danger",
                    &[("page", "home")]
                ),
        ));
    }
    for h in held_items(shared)? {
        let base = format!("/waiting/{}/{}", h.kind, h.seq);
        // An incoming message is passed on to the own agent, an outgoing one is sent.
        let (go, go_label) = if h.kind == "message_in" { ("pass", text::PASS_ON) } else { ("send", text::SEND) };
        rows.push_str(&row(
            &format!("held-{}-{}", h.kind, h.seq),
            &h.sentence,
            &quote(&h.text),
            &ago(&h.created_at),
            button_form(&format!("{base}/{go}"), token, go_label, "", &[])
                + &button_form(&format!("{base}/discard"), token, text::DISCARD, "secondary", &[]),
        ));
    }
    for a in shared.store.open_asks()? {
        // "Share a folder" opens the share page: have the contact's agents ready for it.
        if let Some(device) = crate::proto::link::parse_device_id(&a.contact) {
            crate::daemon::agents::ask_soon(shared, device);
        }
        let share = format!(
            "/contacts/{}/share?agent={}&to={}",
            a.contact,
            super::ui::url_encode(&a.own_agent),
            super::ui::url_encode(&a.peer_agent)
        );
        rows.push_str(&row(
            &format!("ask-{}", a.seq),
            &text::incoming_ask(&name_of(&a.contact), &a.peer_agent, &a.own_agent),
            &if a.note.is_empty() { String::new() } else { quote(&a.note) },
            &ago(&a.created_at),
            format!(r#"<a class="button" href="{}">{}</a>"#, esc(&share), esc(text::SHARE_A_FOLDER))
                + &button_form(&format!("/waiting/incoming/{}/dismiss", a.seq), token, text::DISMISS, "secondary", &[]),
        ));
    }
    for e in grants::ending(shared)? {
        let id = &e.grant.id;
        rows.push_str(&row(
            &format!("ending-{id}"),
            &text::share_ends_in(&e.grant.label, &e.name, e.days),
            "",
            &super::ui::date(e.grant.expires_at.as_deref().unwrap_or_default()),
            button_form(&format!("/waiting/ending/{id}/extend"), token, text::EXTEND_30, "", &[])
                + &button_form(&format!("/waiting/ending/{id}/let-end"), token, text::LET_IT_END, "secondary", &[]),
        ));
    }

    rows.push_str(&super::run_ui::paused_rows(shared)?);

    if rows.is_empty() && notice.is_none() {
        return Ok(String::new());
    }
    let list = if rows.is_empty() {
        format!(r#"<p class="empty">{}</p>"#, esc(text::NO_APPROVALS))
    } else {
        format!(r#"<ul class="rows">{rows}</ul>"#)
    };
    let notice = notice.map(|(m, ok)| feedback(m, *ok)).unwrap_or_default();
    Ok(format!(
        r#"<section class="card" id="waiting-card"><h2>{title}</h2>{notice}{list}</section>
"#,
        title = esc(text::WAITING_FOR_YOU),
    ))
}

/// [Show] for a delivered program: its text, or the difference to the approved version.
pub(super) fn program_details(shared: &Shared, contact: &str, tool: &str, sha256: &str) -> anyhow::Result<String> {
    let Some(body) = program_html(shared, contact, tool, sha256)? else {
        return Ok(String::new());
    };
    Ok(format!(
        r#" <details class="program"><summary>{}</summary><pre class="held-text">{body}</pre></details>"#,
        esc(text::SHOW)
    ))
}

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
    let answer = decide(&shared, &kind, &key, &decision);
    let page = answer.and_then(|notice| super::ui::home_with_notice(&shared, notice));
    render(&shared, page)
}

fn decide(shared: &Arc<Shared>, kind: &str, key: &str, decision: &str) -> anyhow::Result<(String, bool)> {
    let seq = key.parse::<i64>().ok();
    let held = |done: bool, send: bool| match (done, send) {
        (true, true) => (text::RELEASED.to_owned(), true),
        (true, false) => (text::DISCARDED.to_owned(), true),
        (false, _) => (text::NO_SUCH_HELD.to_owned(), false),
    };
    Ok(match (kind, decision, seq) {
        ("message", "send" | "discard", Some(seq)) => {
            let send = decision == "send";
            held(messages::decide_held(shared, seq, send)?, send)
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

/// What the PIN section answers.
#[derive(Debug, Clone, Default)]
pub(super) struct PinView {
    /// "Verify with a PIN" was clicked: the PIN to tell.
    pub created: Option<String>,
    /// The answer to a typed PIN, and whether the field shows again.
    pub answer: Option<(String, bool, bool)>,
    /// "Enter a PIN" was clicked: the field shows.
    pub entering: bool,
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

/// "Verified with a PIN on 7 December 2026", or "Not verified" with the two buttons. For a
/// knock whose invite needs a PIN: the sentence and the field.
pub(super) fn verify_section(shared: &Shared, c: &Contact, view: &PinView) -> anyhow::Result<String> {
    let token = shared.token();
    let answer = view.answer.as_ref().map(|(m, ok, _)| feedback(m, *ok)).unwrap_or_default();
    let again = view.answer.as_ref().is_some_and(|(_, _, again)| *again);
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
    if c.state != ContactState::Accepted {
        return Ok(String::new());
    }
    let action = |a: &str| format!("/contacts/{}/{a}", c.device_id);
    let body = match &c.verified_at {
        Some(at) if view.created.is_none() && !view.entering && !again => {
            format!(
                r#"<p><span class="check-mark" aria-hidden="true">✓</span> {}</p>"#,
                esc(&text::verified_on(&super::ui::date(at)))
            )
        }
        _ => {
            let status = match &c.verified_at {
                Some(at) => text::verified_on(&super::ui::date(at)),
                None => text::NOT_VERIFIED.to_owned(),
            };
            let created = view
                .created
                .as_ref()
                .map(|p| format!(r#"<p class="pin" role="status">{}</p>"#, esc(&text::contact_pin(&spaced(p)))))
                .unwrap_or_default();
            let field = if view.entering || again { pin_form(token, &c.device_id, "contact") } else { String::new() };
            format!(
                r#"<p>{status}</p>{created}{field}<div class="actions">{create}{enter}</div>"#,
                status = esc(&status),
                create = button_form(&action("pin"), token, text::VERIFY_WITH_PIN, "secondary", &[]),
                enter = button_form(&action("enter-pin"), token, text::ENTER_PIN, "secondary", &[]),
            )
        }
    };
    Ok(format!(r#"<section class="card" id="verify"><h2>{}</h2>{body}{answer}</section>"#, esc(text::VERIFIED_MARK)))
}

/// Which hold switch was just saved on the contact page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HoldSaved {
    Outgoing,
    Incoming,
    Tasks,
}

/// The switches "Ask me before anything is sent to Anna" and "Show me messages from Anna
/// before my agents get them", and the open asks from this contact.
pub(super) fn hold_section(shared: &Shared, c: &Contact, saved: Option<HoldSaved>) -> anyhow::Result<String> {
    if c.state != ContactState::Accepted {
        return Ok(String::new());
    }
    let token = shared.token();
    let name = c.display_name();
    let asks: String = shared
        .store
        .open_asks()?
        .into_iter()
        .filter(|a| a.contact == c.device_id)
        .map(|a| {
            let share = format!(
                "/contacts/{}/share?agent={}&to={}",
                a.contact,
                super::ui::url_encode(&a.own_agent),
                super::ui::url_encode(&a.peer_agent)
            );
            format!(
                r#"<li class="row" id="ask-{seq}"><div class="grow">{sentence}{note}</div><div class="actions"><a class="button" href="{share}">{share_label}</a>{dismiss}</div></li>"#,
                seq = a.seq,
                sentence = esc(&text::incoming_ask(&name, &a.peer_agent, &a.own_agent)),
                note = if a.note.is_empty() {
                    String::new()
                } else {
                    format!(r#"<blockquote class="held-text">{}</blockquote>"#, esc(&a.note))
                },
                share = esc(&share),
                share_label = esc(text::SHARE_A_FOLDER),
                dismiss = button_form(&format!("/waiting/incoming/{}/dismiss", a.seq), token, text::DISMISS, "secondary", &[]),
            )
        })
        .collect();
    let asks = if asks.is_empty() { String::new() } else { format!(r#"<ul class="rows">{asks}</ul>"#) };
    Ok(format!(
        r#"{asks_card}<section class="card" id="hold"><ul class="switches"><li>{switch}<p class="hint">{line}</p></li><li id="hold-incoming">{switch_in}<p class="hint">{line_in}</p></li><li id="may-propose">{switch_tasks}<p class="hint">{line_tasks}</p></li></ul></section>"#,
        asks_card = if asks.is_empty() {
            String::new()
        } else {
            format!(r#"<section class="card" id="asks-in">{asks}</section>"#)
        },
        switch = switch(
            &format!("/contacts/{}/hold", c.device_id),
            token,
            &[],
            &text::hold_switch(&name),
            c.hold_outgoing,
            false,
            saved == Some(HoldSaved::Outgoing)
        ),
        line = esc(text::HOLD_LINE),
        switch_in = switch(
            &format!("/contacts/{}/hold-incoming", c.device_id),
            token,
            &[],
            &text::hold_incoming_switch(&name),
            c.hold_incoming,
            false,
            saved == Some(HoldSaved::Incoming)
        ),
        line_in = esc(text::HOLD_INCOMING_LINE),
        switch_tasks = switch(
            &format!("/contacts/{}/tasks", c.device_id),
            token,
            &[],
            &text::may_propose_label(&name),
            c.may_propose,
            !c.verified && !c.may_propose,
            saved == Some(HoldSaved::Tasks)
        ),
        line_tasks = esc(&if c.verified { text::may_propose_hint(&name) } else { text::MAY_PROPOSE_NEEDS_PIN.into() }),
    ))
}

/// The diagnosis of a contact and "Lock everything from Ben", on the contact page.
pub(super) fn diagnosis_section(shared: &Shared, c: &Contact, saved: bool) -> anyhow::Result<String> {
    if c.state != ContactState::Accepted {
        return Ok(String::new());
    }
    let reads: Vec<_> = shared
        .store
        .toolbox(&c.device_id)?
        .into_iter()
        .filter(|t| t.tool.kind == crate::tasks::toolbox::Kind::Read)
        .collect();
    if reads.is_empty() && !c.may_propose && !c.locked {
        return Ok(String::new());
    }
    let token = shared.token();
    let name = c.display_name();
    let chosen = shared.store.diagnosis(&c.device_id)?;
    let boxes = if reads.is_empty() {
        format!(r#"<p class="hint">{}</p>"#, esc(&text::no_reads(&name)))
    } else {
        let rows: String = reads
            .iter()
            .map(|t| {
                format!(
                    r#"<li><label><input type="checkbox" name="tool-{tool}"{checked}> {sign} {label} <code>{tool}</code></label></li>"#,
                    tool = esc(&t.tool.name),
                    checked = if chosen.contains(&t.tool.name) { " checked" } else { "" },
                    sign = t.tool.kind.sign(),
                    label = esc(&t.tool.sentence(&Default::default())),
                )
            })
            .collect();
        let saved = if saved { format!(r#" <span class="saved">{}</span>"#, esc(text::SAVED)) } else { String::new() };
        super::html::form(
            &format!("/contacts/{}/diagnose", c.device_id),
            token,
            &format!(
                r#"<p>{}</p><ul class="plain">{rows}</ul><button>{}</button>{saved}"#,
                esc(&text::diagnosis_question(&name)),
                esc(text::SAVE)
            ),
        )
    };
    let lock = if c.locked {
        format!(
            r#"<p class="locked">{}</p>{}"#,
            esc(&text::locked_sentence(&name, true)),
            button_form(&format!("/contacts/{}/unlock", c.device_id), token, &text::unlock_label(&name), "", &[])
        )
    } else {
        button_form(&format!("/contacts/{}/lock", c.device_id), token, &text::lock_label(&name), "danger", &[])
    };
    let days = if c.may_propose {
        super::html::form(
            &format!("/contacts/{}/max-days", c.device_id),
            token,
            &format!(
                r#"<p><label>{} <input type="number" name="days" min="1" max="{max}" value="{now}" required></label> <button class="secondary">{}</button></p>"#,
                esc(&text::max_days_label(&name)),
                esc(text::SAVE),
                max = crate::tasks::proposal::MAX_DAYS,
                now = c.max_days,
            ),
        )
    } else {
        String::new()
    };
    Ok(format!(
        r#"<section class="card" id="diagnosis"><h2>{}</h2>{boxes}{days}<div class="actions">{lock}</div><p class="hint"><a href="/tasks#diagnosis-{id}">{}</a></p></section>"#,
        esc(text::DIAGNOSIS),
        esc(text::SEE_TIMELINE),
        id = esc(&c.device_id),
    ))
}

/// "Verify with a PIN", "Enter a PIN", a typed PIN, and the two hold switches.
pub(super) async fn contact_pin_action(
    shared: &Arc<Shared>,
    c: &Contact,
    action: &str,
    f: &HashMap<String, String>,
) -> anyhow::Result<Option<anyhow::Result<Page>>> {
    let id = c.device_id.as_str();
    let view = ContactView::pin;
    Ok(Some(match action {
        "pin" if c.state == ContactState::Accepted => {
            let (pin, _) = pin::create_contact_pin(shared, id)?;
            contact_page(shared, id, view(PinView { created: Some(pin), ..Default::default() }))
        }
        "enter-pin" if c.state == ContactState::Accepted => {
            contact_page(shared, id, view(PinView { entering: true, ..Default::default() }))
        }
        "verify" => {
            let typed = f.get("pin").map(String::as_str).unwrap_or_default();
            let (message, ok, again, linked) = run_verify(shared, c, typed).await?;
            if f.get("page").map(String::as_str) == Some("home") {
                let feedback = (message, ok, linked.then(|| (id.to_owned(), contact_name(shared, id))));
                return Ok(Some(super::ui::home_with_link(shared, feedback, again.then(|| id.to_owned()))));
            }
            contact_page(shared, id, view(PinView { answer: Some((message, ok, again)), ..Default::default() }))
        }
        "hold" if c.state == ContactState::Accepted => {
            shared.store.set_hold_outgoing(id, f.contains_key("visible"))?;
            shared.bump();
            contact_page(shared, id, ContactView::hold_saved(HoldSaved::Outgoing))
        }
        "tasks" if c.state == ContactState::Accepted => {
            let on = f.contains_key("visible");
            match crate::daemon::tasks::set_may_propose(shared, c, on)? {
                Ok(_) => contact_page(shared, id, ContactView::hold_saved(HoldSaved::Tasks)),
                Err(e) => contact_page(shared, id, ContactView::refused(e.to_string())),
            }
        }
        "diagnose" if c.state == ContactState::Accepted => {
            let tools: Vec<String> = f.keys().filter_map(|k| k.strip_prefix("tool-")).map(str::to_owned).collect();
            match crate::daemon::diagnosis::set(shared, c, &tools)? {
                Ok(_) => contact_page(shared, id, ContactView::diagnosis_saved()),
                Err(e) => contact_page(shared, id, ContactView::refused(e.to_string())),
            }
        }
        "max-days" if c.state == ContactState::Accepted => {
            match f.get("days").and_then(|d| d.trim().parse::<u32>().ok()) {
                Some(days) if (1..=crate::tasks::proposal::MAX_DAYS).contains(&days) => {
                    shared.store.set_max_days(id, days)?;
                    shared.bump();
                    contact_page(shared, id, Default::default())
                }
                _ => contact_page(shared, id, ContactView::refused(text::BAD_MAX_DAYS.into())),
            }
        }
        "lock" | "unlock" => {
            crate::daemon::diagnosis::set_locked(shared, c, action == "lock")?;
            if f.get("page").map(String::as_str) == Some("conversation") {
                let name = c.display_name();
                let label = f.get("label").cloned().unwrap_or_default();
                return Ok(Some(super::conversation::page(
                    shared,
                    id,
                    super::conversation::View {
                        done: Some((label, text::locked_sentence(&name, action == "lock"))),
                        ..Default::default()
                    },
                )));
            }
            if f.get("page").map(String::as_str) == Some("home") {
                let name = c.display_name();
                return Ok(Some(super::ui::home_with_notice(
                    shared,
                    (text::locked_sentence(&name, action == "lock"), true),
                )));
            }
            contact_page(shared, id, Default::default())
        }
        "hold-incoming" if c.state == ContactState::Accepted => {
            shared.store.set_hold_incoming(id, f.contains_key("visible"))?;
            shared.bump();
            contact_page(shared, id, ContactView::hold_saved(HoldSaved::Incoming))
        }
        _ => return Ok(None),
    }))
}

fn contact_name(shared: &Shared, id: &str) -> String {
    shared.store.contact(id).ok().flatten().map(|c| c.display_name()).unwrap_or_default()
}

/// Runs the check. Returns the sentence, whether it is good news, whether the field shows
/// again, and whether the two are linked now.
async fn run_verify(shared: &Arc<Shared>, c: &Contact, typed: &str) -> anyhow::Result<(String, bool, bool, bool)> {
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
    let agents = shared.store.agents()?;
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
        nav: Nav::Contacts,
        kind: "ask",
        url: format!("/contacts/{}/ask", c.device_id),
        live: false,
        top_bar: true,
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
    let page = (|| {
        let Some(c) = linked(&shared, &id)? else { return contact_page(&shared, &id, ContactView::default()) };
        let agent = shared.store.agents()?.first().map(|a| a.name.clone()).unwrap_or_default();
        // The contact's agent: the one with a share to us, if there is exactly one.
        let received = shared.store.grants(crate::store::GrantDirection::Received, Some(&c.device_id))?;
        let to = match received.iter().map(|g| g.peer_agent.as_str()).collect::<std::collections::BTreeSet<_>>() {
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
