//! The check of a proposal in the conversation (SPEC-WRITE, "A check of a proposal"): the
//! offer above the decision, the line while the AI program reads, and what it said. It is a
//! part of the stream and stands between the proposal and "Approve"; it never takes their
//! place.

use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Path, State},
    response::Response,
};

use super::{
    conversation::{self, Kind, View, klopf_bubble, you_bubble},
    html::{esc, feedback, form},
    text,
    ui::{Fields, render, stale, token_ok},
    work_ui::{hidden, writing_line},
};
use crate::{
    daemon::{
        Shared,
        approvals::Changes,
        checks::{self, Checked, Subject},
        tasks::WaitingProposal,
        writers::{self, Program},
        writing::{self, Ended},
    },
    store::Contact,
};

/// What every form of a check carries: the step of the guided approval it was clicked at.
fn place(view: &View, seq: i64) -> Vec<(&'static str, String)> {
    match view.step.filter(|(a, ..)| *a == seq) {
        Some((_, step, changes)) => {
            let mut fields = vec![("step", step.to_string())];
            if let Some(c) = changes {
                fields.push(("changes", if c == Changes::Ask { "ask" } else { "now" }.to_owned()));
            }
            fields
        }
        None => vec![],
    }
}

/// The check of one waiting proposal, or nothing: without an AI program, or when the
/// proposal brings nothing new to run. Rendering it starts no program.
pub(super) fn part(shared: &Shared, c: &Contact, w: &WaitingProposal, view: &View) -> anyhow::Result<String> {
    let seq = w.approval.seq;
    let Some(subject) = checks::subject(shared, w)? else { return Ok(String::new()) };
    let key = checks::key(&c.device_id, seq);
    let mut fields = place(view, seq);
    fields.push(("contact", c.device_id.clone()));
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let action = format!("/approvals/{seq}/check");
    let token = shared.token();

    let inner = if let Some(n) = shared.writing.now(&key) {
        let line =
            writing_line(&action, token, &n, &text::checking_now(n.program.shown()), text::CHECKING_HINT, &fields);
        format!("{}{}", you_bubble(&text::check_with(n.program.shown())), klopf_bubble(&line, ""))
    } else {
        let refused = view.check.as_ref().filter(|(a, _)| *a == seq).and_then(|(_, why)| why.clone());
        let note = match (refused, shared.writing.last(&key)) {
            (Some(why), _) | (None, Some(Ended::Failed { why, .. })) => feedback(&why, false),
            _ => String::new(),
        };
        let buttons = buttons(shared, c, &action, &fields);
        match checks::checked(shared, &c.device_id, seq, &subject)? {
            Some(said) => outcome(c, &said, &subject, &note, &buttons),
            None if buttons.is_empty() => return Ok(String::new()),
            None => klopf_bubble(&format!(r#"<p>{}</p>{note}{buttons}"#, esc(text::CHECK_ASK)), " bubble--check"),
        }
    };
    Ok(format!(r#"<div class="check-part" id="check-{seq}">{inner}</div>"#))
}

/// One button for each AI program Klopf found, the last choice first in weight and all in
/// their fixed places; empty when it found none.
fn buttons(shared: &Shared, c: &Contact, action: &str, fields: &[(&str, &str)]) -> String {
    let programs: Vec<Program> = writers::offered(shared).into_iter().map(|(p, _)| p).collect();
    if programs.is_empty() {
        return String::new();
    }
    let buttons: String = programs
        .iter()
        .map(|p| {
            format!(
                r#"<button class="pill small" name="program" value="{}">{}</button>"#,
                p.command(),
                esc(&text::check_with(p.shown()))
            )
        })
        .collect();
    let names: Vec<&str> = programs.iter().map(|p| p.shown()).collect();
    let unchecked: Vec<&str> = programs.iter().filter(|p| !p.checked()).map(|p| p.shown()).collect();
    let mut hint = text::check_hint(&c.display_name(), &names);
    if !unchecked.is_empty() {
        hint.push(' ');
        hint.push_str(&text::write_untested(&unchecked));
    }
    form(
        action,
        shared.token(),
        &format!(
            r#"{}<div class="replies replies--left">{buttons}</div><p class="hint">{}</p>"#,
            hidden(fields),
            esc(&hint)
        ),
    )
}

/// What the AI program said: Klopf's words for the outcome, then its own.
fn outcome(c: &Contact, said: &Checked, subject: &Subject, note: &str, buttons: &str) -> String {
    let shown = Program::parse(&said.program).map(Program::shown).unwrap_or(&said.program);
    let one = subject.tools.len() == 1;
    let findings: String = said
        .findings
        .iter()
        .map(|f| {
            let place = match (&f.tool, f.line) {
                (Some(t), Some(n)) if !one => format!("{t}, {}", text::check_line(n).to_lowercase()),
                (_, Some(n)) => text::check_line(n),
                (Some(t), None) if !one => t.clone(),
                _ => String::new(),
            };
            let place = if place.is_empty() { place } else { format!("<strong>{}:</strong> ", esc(&place)) };
            let line = subject.line(f).map(str::trim).filter(|l| !l.is_empty());
            let line = line.map(|l| format!(r#"<pre class="code">{}</pre>"#, esc(l))).unwrap_or_default();
            format!(r#"<li class="line">{}<span>{place}{}{line}</span></li>"#, Kind::Delete.html(), esc(&f.what))
        })
        .collect();
    let findings = if findings.is_empty() { findings } else { format!(r#"<ul class="lines">{findings}</ul>"#) };
    let again = if buttons.is_empty() {
        String::new()
    } else {
        format!(
            r#"<details class="more" id="check-again-{}"{}><summary>{}</summary>{buttons}</details>"#,
            esc(&said.sha256[..8]),
            if note.is_empty() { "" } else { " open" },
            esc(text::CHECK_AGAIN)
        )
    };
    let bubble = format!(
        r#"<h3>{}</h3><p>{}</p>{findings}<p class="quiet">{}</p>{note}{again}"#,
        esc(&text::check_found(shown, said.findings.len())),
        esc(&said.does),
        esc(&text::check_caution(&c.display_name())),
    );
    format!("{}{}", you_bubble(&text::check_with(shown)), klopf_bubble(&bubble, " bubble--check"))
}

/// "Check with Claude Code". The answer is the conversation at the place of the check.
pub(super) async fn check(State(shared): State<Arc<Shared>>, Path(seq): Path<i64>, axum::Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = (|| {
        let contact = f.get("contact").map(String::as_str).unwrap_or_default();
        let Some(w) = checks::waiting(&shared, contact, seq)? else {
            return back(&shared, contact, None);
        };
        let why = checks::start(&shared, &w, f.get("program").map(String::as_str).unwrap_or_default())?.err();
        back(&shared, contact, Some((seq, step(seq, &f), why)))
    })();
    render(&shared, page)
}

pub(super) async fn stop(State(shared): State<Arc<Shared>>, Path(seq): Path<i64>, axum::Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let contact = f.get("contact").map(String::as_str).unwrap_or_default();
    writing::stop(&shared, &checks::key(contact, seq));
    render(&shared, back(&shared, contact, Some((seq, step(seq, &f), None))))
}

type Step = Option<(i64, u8, Option<Changes>)>;

fn step(seq: i64, f: &HashMap<String, String>) -> Step {
    let step: u8 = f.get("step")?.parse().ok().filter(|s| (1..=3).contains(s))?;
    Some((seq, step, f.get("changes").and_then(|c| Changes::parse(c))))
}

fn back(
    shared: &Arc<Shared>,
    contact: &str,
    at: Option<(i64, Step, Option<String>)>,
) -> anyhow::Result<super::html::Page> {
    let view = match at {
        Some((seq, step, why)) => View { step, check: Some((seq, why)), ..Default::default() },
        // The proposal does not wait any more: the conversation shows what became of it.
        None => View::default(),
    };
    conversation::page(shared, contact, view)
}
