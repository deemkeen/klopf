//! The page of an agent's script (SPEC-WRITE, "An agent's script"), `/agents/{name}/script`:
//! what answers the messages for an own agent. It looks and works like "On Ben's computer":
//! the person says what it should do, their AI program writes it, they read it, change it
//! and use it. Every form posts to `/agents/{name}/script/{action}`, and the answer is the
//! page again at the place where something happened. Only these forms write or use a script.

use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Path, Query, State},
    response::Response,
};

use super::{
    html::{Nav, Page, esc, feedback, form},
    run_ui,
    side::initial,
    text,
    ui::{Fields, agents_page, linked_contacts, render, save_switch, stale, token_ok},
    work_ui::{self, Ask, View, button, hidden, note_for},
};
use crate::{
    daemon::{
        Shared,
        agents::{self, OnMessageUpdate, TriggersUpdate},
        runner,
        scripts::{self, Script},
        work::WrittenBy,
        writing::{self, Ended},
    },
    store::{Agent, ChangedBy, Contact, Level},
    tasks::toolbox::Kind,
};

/// What the form starts with when the person writes the script and there is none yet.
const FIRST_SCRIPT: &str = "#!/bin/sh
# The message comes on standard input. What you print is the answer.
message=$(cat)
printf 'You wrote: %s\\n' \"$message\"
";

fn base(agent: &str) -> String {
    format!("/agents/{agent}/script")
}

/// The own agent the page is about. Klopf's own agents have no script.
fn agent_of(shared: &Shared, name: &str) -> anyhow::Result<Option<Agent>> {
    if shared.store.is_klopf_agent(name)? {
        return Ok(None);
    }
    shared.store.agent(name)
}

pub(super) async fn script_get(
    State(shared): State<Arc<Shared>>,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let page = if q.contains_key("edit") {
        edit_page(&shared, &name, &View::default())
    } else {
        page(&shared, &name, &View::default())
    };
    render(&shared, page)
}

pub(super) async fn script_post(
    State(shared): State<Arc<Shared>>,
    Path((name, action)): Path<(String, String)>,
    axum::Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    render(&shared, act(&shared, &name, &action, &f))
}

/// The contacts ticked in a form.
pub(super) fn ticked(f: &HashMap<String, String>) -> Vec<String> {
    let mut ids: Vec<String> = f.keys().filter_map(|k| k.strip_prefix("trigger-")).map(str::to_owned).collect();
    ids.sort();
    ids
}

fn act(shared: &Arc<Shared>, name: &str, action: &str, f: &HashMap<String, String>) -> anyhow::Result<Page> {
    let Some(a) = agent_of(shared, name)? else { return agents_page(shared, Default::default()) };
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
    let view = match action {
        "write" => match scripts::write(shared, &a, get("program"), get("words"), None)? {
            Ok(()) => View::at("write"),
            Err(why) => View::again("write", why, f),
        },
        "improve" => {
            let card = if get("tool") == "used" { "used" } else { "draft" };
            match scripts::write(shared, &a, get("program"), get("words"), Some(card))? {
                Ok(()) => View::at(card),
                Err(why) => View { at: Some(card.into()), ..View::again("improve", why, f) },
            }
        }
        "stop" => {
            let of = shared.writing.now(&scripts::key(name)).and_then(|n| n.of);
            writing::stop(shared, &scripts::key(name));
            View::at(of.unwrap_or_else(|| "write".into()))
        }
        "save" => match script_of(shared, &a, f)? {
            Ok(script) => {
                scripts::save_draft(shared, name, &script)?;
                shared.writing.forget(&scripts::key(name));
                shared.bump();
                View::said("draft", text::SCRIPT_SAVED, true)
            }
            Err(why) => return edit_page(shared, name, &View::again("edit", why, f)),
        },
        "use" => match scripts::put_in_use(shared, &a, get("sha256"), ticked(f))? {
            Ok(()) => View::said("used", text::script_in_use(name), true),
            Err(why) => View::said("draft", why, false),
        },
        // Only for the script in use: another command's setting is changed under Agents.
        "who" if !scripts::in_use(shared, &a) => View::default(),
        "who" => {
            let triggers = TriggersUpdate { own: a.on_message.triggers.own, contacts: ticked(f) };
            let update = OnMessageUpdate { triggers: Some(triggers), ..OnMessageUpdate::level(Level::Command) };
            match agents::set_on_message(shared, name, &update, ChangedBy::Page)? {
                Ok(_) => View::said("used", text::SAVED, true),
                Err(e) => View::said("used", e.to_string(), false),
            }
        }
        "show" => {
            let who = shared.store.contact(get("contact"))?.map(|c| c.display_name()).unwrap_or_default();
            if save_switch(shared, name, get("contact"), true)? {
                View::said("used", text::script_shown_to(name, &who), true)
            } else {
                View::at("used")
            }
        }
        "resume" => {
            runner::resume(shared, name)?;
            View::said("used", text::command_resumed(name), true)
        }
        "unuse" => {
            scripts::stop_using(shared, &a)?;
            View::said("draft", text::SCRIPT_STOPPED, true)
        }
        "discard" if get("step") == "do" => {
            scripts::discard(shared, &a)?;
            View::said("write", text::SCRIPT_THROWN_AWAY, true)
        }
        "discard" => View { ask_discard: true, ..View::at("draft") },
        _ => View::default(),
    };
    page(shared, name, &view)
}

/// The script of the form. `Err` is a sentence for the person.
fn script_of(shared: &Shared, a: &Agent, f: &HashMap<String, String>) -> anyhow::Result<Result<Script, String>> {
    let label = f.get("label").map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    if !(1..=scripts::MAX_LABEL).contains(&label.chars().count()) || label.chars().any(char::is_control) {
        return Ok(Err(text::script_bad_sentence(scripts::MAX_LABEL)));
    }
    let program = work_ui::text_of(f);
    if let Err(why) = scripts::check(&program) {
        return Ok(Err(why));
    }
    let kind = work_ui::kind_of(f.get("kind").map(String::as_str).unwrap_or_default());
    // Who wrote it stays with the script, with the mark that the person changed it.
    let by = scripts::draft(shared, a)?.or(scripts::used(shared, a)?).and_then(|before| {
        let same = before.program == program && before.label == label && before.kind == kind;
        before.by.map(|by| WrittenBy { changed: by.changed || !same, ..by })
    });
    Ok(Ok(Script { kind, label, program, by }))
}

// ---------- the page ----------

fn shell(shared: &Shared, a: &Agent, url: String, live: Option<u64>, back: (&str, &str), body: String) -> Page {
    // This agent is in the making in "Ask Klopf": the way back there.
    let chat = if shared.chat.agent_on().is_some_and(|name| name == a.name) {
        format!(
            r##"<p class="back back--chat"><a href="/chat#last">{}</a> <span class="quiet">{}</span></p>"##,
            esc(text::BACK_TO_ASK_KLOPF),
            esc(text::CHAT_AGENT_MAKING_HERE)
        )
    } else {
        String::new()
    };
    let head = format!(
        r#"<header class="head head--sheet"><div class="head__top"><div class="head__who"><span class="avatar avatar--l" aria-hidden="true">{initial}</span><div><h1 class="head__name">{title}</h1><span class="head__sub">{sub}</span></div></div></div></header>"#,
        initial = esc(&initial(&a.name)),
        title = esc(&text::script_title(&a.name)),
        sub = esc(text::SCRIPT_SUB),
    );
    Page {
        nav: Nav::None,
        kind: "sheet",
        url,
        live,
        side: true,
        body: format!(
            r#"<div class="sheet work script"><p class="back"><a href="{}">{}</a></p>{chat}{head}{body}</div>"#,
            esc(back.0),
            esc(back.1)
        ),
    }
}

/// The draft, the script in use, and the question. What waits for the person comes first.
fn page(shared: &Shared, name: &str, view: &View) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let Some(a) = agent_of(shared, name)? else { return agents_page(shared, Default::default()) };
    let linked = linked_contacts(shared)?;
    let draft = scripts::draft(shared, &a)?;
    let used = scripts::used(shared, &a)?;
    let mut body = String::new();
    body.push_str(&draft_card(shared, &a, draft.as_ref(), used.is_some(), &linked, view));
    if let Some(used) = &used {
        body.push_str(&used_card(shared, &a, used, draft.is_some(), &linked, view)?);
    }
    body.push_str(&write_card(shared, &a, draft.is_some() || used.is_some(), view));
    let asks = view.ask_discard || view.typed.is_some();
    let url = match &view.at {
        Some(at) => format!("{}#{at}", base(name)),
        None => base(name),
    };
    let back = format!("/agents#agent-{name}");
    Ok(shell(shared, &a, url, (!asks).then_some(rev), (&back, text::BACK_TO_AGENTS), body))
}

/// What a script does, who wrote it, its text and "What should be different?".
fn script_row(shared: &Shared, a: &Agent, card: &'static str, s: &Script, improve: bool, view: &View) -> String {
    let key = scripts::key(&a.name);
    let now = shared.writing.now(&key);
    let last = if view.note.is_none() && now.is_none() { shared.writing.last(&key) } else { None };
    let by = match &s.by {
        Some(by) => work_ui::written_by(by, s.kind, Some(&s.program)),
        None => format!(
            r#"<div class="written-by"><p class="written-by__who">{}</p><p class="written-by__kind">{}</p></div>"#,
            esc(text::SCRIPT_WRITTEN_BY_YOU),
            esc(&text::written_kind(s.kind.sign(), s.kind.as_str()))
        ),
    };
    let program = format!(
        r#"<details class="program" id="program-{card}"{}><summary>{}</summary><pre class="code">{}</pre></details>"#,
        if card == "draft" { " open" } else { "" },
        esc(&text::show_program_lines(s.program.lines().count())),
        esc(&s.program)
    );
    let improve = if improve {
        let mark = s.by.clone().unwrap_or_default();
        let fold = card == "used";
        work_ui::improve_form(shared, &base(&a.name), card, &mark, view, now.as_ref(), last.as_ref(), fold)
    } else {
        String::new()
    };
    let change = if now.is_none() && improve_allowed(card, shared, a) {
        format!(r#"<a class="pill small" href="{}?edit=1">{}</a>"#, esc(&base(&a.name)), esc(text::CHANGE_IT))
    } else {
        String::new()
    };
    format!(
        r#"<div class="sheet-row">{icon}<div class="grow"><h3>{sign}{label}</h3></div><div class="replies">{change}</div><div class="draft-more">{by}{program}{improve}</div></div>"#,
        icon = work_ui::icon(s.kind),
        sign = work_ui::sign(s.kind),
        label = esc(&s.label),
    )
}

/// "Change" opens the draft if there is one, so beside the script in use it shows only
/// without a draft.
fn improve_allowed(card: &str, shared: &Shared, a: &Agent) -> bool {
    card == "draft" || scripts::draft(shared, a).is_ok_and(|d| d.is_none())
}

fn draft_card(
    shared: &Shared,
    a: &Agent,
    draft: Option<&Script>,
    replaces: bool,
    linked: &[Contact],
    view: &View,
) -> String {
    let note = note_for(view, "draft");
    let Some(s) = draft else {
        return if note.is_empty() {
            String::new()
        } else {
            format!(r#"<section class="sheet-card" id="draft">{note}</section>"#)
        };
    };
    let new = base(&a.name);
    let token = shared.token();
    let key = scripts::key(&a.name);
    let now = shared.writing.now(&key);
    let wrote = match shared.writing.last(&key).filter(|_| view.note.is_none() && now.is_none()) {
        Some(Ended::Wrote { program, changed: None, .. }) => feedback(&text::script_wrote(program.shown()), true),
        Some(Ended::Wrote { program, .. }) => feedback(&text::script_wrote_change(program.shown()), true),
        _ => String::new(),
    };
    let end = if view.ask_discard {
        format!(
            r#"<div class="ask" role="alert"><p>{}</p><div class="replies replies--left">{}<a class="pill small" data-swap href="{new}#draft">{}</a></div></div>"#,
            esc(text::SCRIPT_THROW_AWAY_ASK),
            button(&format!("{new}/discard"), token, text::YES_THROW_AWAY, "pill--lock small", &[("step", "do")]),
            esc(text::NO_KEEP),
        )
    } else if now.is_some() {
        // It is used when the program that writes has ended.
        String::new()
    } else {
        let label = if replaces { text::SCRIPT_USE_INSTEAD } else { text::SCRIPT_USE };
        let fields = format!(
            r#"{}<fieldset class="started-by"><legend>{}</legend>{}</fieldset><button class="pill pill--primary">{}</button>"#,
            hidden(&[("sha256", &s.sha256())]),
            esc(text::SCRIPT_WHO_TITLE),
            run_ui::started_by(&a.on_message.triggers.contacts, linked),
            esc(label),
        );
        format!(
            r#"<div class="script-use">{}{}</div>"#,
            form(&format!("{new}/use"), token, &fields),
            button(&format!("{new}/discard"), token, text::SCRIPT_THROW_AWAY, "", &[]),
        )
    };
    format!(
        r#"<section class="sheet-card" id="draft"><h2 class="sheet-title">{}</h2>{note}{wrote}{}{end}</section>"#,
        esc(text::SCRIPT_DRAFT_TITLE),
        script_row(shared, a, "draft", s, true, view),
    )
}

fn used_card(
    shared: &Shared,
    a: &Agent,
    s: &Script,
    drafted: bool,
    linked: &[Contact],
    view: &View,
) -> anyhow::Result<String> {
    let new = base(&a.name);
    let token = shared.token();
    let may: Vec<&Contact> =
        linked.iter().filter(|c| c.verified && a.on_message.triggers.contacts.contains(&c.device_id)).collect();
    let names: Vec<String> = may.iter().map(|c| c.display_name()).collect();
    let hidden_from: String = may
        .iter()
        .filter(|c| !a.visible_to_contact(&c.device_id))
        .map(|c| {
            let who = c.display_name();
            format!(
                r#"<p class="quiet">{}</p>{}"#,
                esc(&text::script_hidden_from(&a.name, &who)),
                button(
                    &format!("{new}/show"),
                    token,
                    &text::script_show_to(&who),
                    "pill--primary small",
                    &[("contact", &c.device_id)]
                )
            )
        })
        .collect();
    let paused = if a.on_message.paused {
        format!(
            r#"<p><strong>{}</strong></p>{}"#,
            esc(&text::paused_after(shared.store.pause_limit(&a.name)?)),
            button(&format!("{new}/resume"), token, text::RESUME, "pill--primary small", &[])
        )
    } else {
        String::new()
    };
    let who = format!(
        r#"<details class="more" id="script-who"{}><summary>{}</summary>{}</details>"#,
        if may.is_empty() { " open" } else { "" },
        esc(text::SCRIPT_WHO_CHANGE),
        form(
            &format!("{new}/who"),
            token,
            &format!(
                r#"<fieldset class="started-by"><legend class="visually-hidden">{}</legend>{}</fieldset><button class="pill small">{}</button>"#,
                esc(text::SCRIPT_WHO_TITLE),
                run_ui::started_by(&a.on_message.triggers.contacts, linked),
                esc(text::SAVE),
            )
        )
    );
    Ok(format!(
        r#"<section class="sheet-card" id="used"><h2 class="sheet-title">{title}</h2>{note}{paused}{row}<div class="script-state"><p>{may}</p>{hidden_from}{who}<div class="runs-of-script">{runs}</div>{stop}</div></section>"#,
        title = esc(text::SCRIPT_USED_TITLE),
        note = note_for(view, "used"),
        row = script_row(shared, a, "used", s, !drafted, view),
        may = esc(&text::script_who(&names)),
        runs = run_ui::last_runs(shared, a, linked)?,
        stop = button(&format!("{new}/unuse"), token, text::SCRIPT_STOP_USING, "small", &[]),
    ))
}

/// "What should books do with a message?". With a script the card is folded.
fn write_card(shared: &Shared, a: &Agent, folded: bool, view: &View) -> String {
    let new = base(&a.name);
    let key = scripts::key(&a.name);
    let card = |body: String| format!(r#"<section class="sheet-card work-form" id="write">{body}</section>"#);
    let title = format!(r#"<h2 class="work-title">{}</h2>"#, esc(&text::script_what(&a.name)));
    if let Some(n) = shared.writing.now(&key) {
        // A change shows at the script it changes; a second start says here why it did not.
        let note = note_for(view, "write");
        let line = work_ui::writing_line(
            &new,
            shared.token(),
            &n,
            &text::writing_now(n.program.shown()),
            text::WRITING_NOW_HINT,
            &[],
        );
        return match (&n.of, note.is_empty()) {
            (Some(_), true) => String::new(),
            (Some(_), false) => card(note),
            (None, _) => card(format!("{title}{line}{note}")),
        };
    }
    let fold = |open: bool, body: String| {
        if !folded {
            return card(format!("{title}{body}"));
        }
        card(format!(
            r#"<details id="write-more"{}><summary>{}</summary>{body}</details>"#,
            if open { " open" } else { "" },
            esc(text::SCRIPT_START_OVER)
        ))
    };
    let other = |class: &str| {
        // With a script the form opens that one: it is changed there, not written anew.
        let by_hand = if folded {
            String::new()
        } else {
            format!(r#"<a class="pill {class}" href="{new}?edit=1">{}</a>"#, esc(text::WRITE_IT_YOURSELF))
        };
        format!(
            r#"{by_hand}<a class="pill small" href="/agents#agent-{}">{}</a>"#,
            esc(&a.name),
            esc(text::SCRIPT_OTHER_COMMAND)
        )
    };
    let last = if view.note.is_none() { shared.writing.last(&key) } else { None };
    let (words, mut note, again) = work_ui::last_words(view, last.as_ref());
    if note.is_empty() {
        note = note_for(view, "write");
    }
    let said = view.typed("write").is_none() && !again;
    let ask = Ask {
        action: format!("{new}/write"),
        label: text::script_what(&a.name),
        example: text::SCRIPT_EXAMPLE,
        draft_hint: text::SCRIPT_HINT_DRAFT,
        words,
        note: if said { String::new() } else { note.clone() },
        again,
        other: other("small"),
    };
    // What was said about a script that is gone stands above the field, not under it.
    let above = if said { note.clone() } else { String::new() };
    match work_ui::ask_form(shared, &ask) {
        Some(form) => fold(!note.is_empty(), format!("{above}{form}")),
        None => fold(!note.is_empty(), work_ui::none_found(&note, &other("pill--primary small"))),
    }
}

// ---------- by hand ----------

/// The form of the script: the draft, else the one in use, else a first one to change.
fn edit_page(shared: &Shared, name: &str, view: &View) -> anyhow::Result<Page> {
    let Some(a) = agent_of(shared, name)? else { return agents_page(shared, Default::default()) };
    let now = match scripts::draft(shared, &a)? {
        Some(d) => Some(d),
        None => scripts::used(shared, &a)?,
    };
    let typed = view.typed("edit");
    let field = |k: &str, or: &str| typed.and_then(|f| f.get(k)).cloned().unwrap_or_else(|| or.to_owned());
    let label = field("label", now.as_ref().map(|s| s.label.as_str()).unwrap_or_default());
    let program = field("text", now.as_ref().map(|s| s.program.as_str()).unwrap_or(FIRST_SCRIPT));
    let kind = work_ui::kind_of(&field("kind", now.as_ref().map(|s| s.kind.as_str()).unwrap_or("read")));
    let option = |k: Kind, says: &str| {
        format!(r#"<option value="{}"{}>{}</option>"#, k.as_str(), if k == kind { " selected" } else { "" }, esc(says))
    };
    let url = base(name);
    let fields = format!(
        r#"<label for="script-label">{sentence}</label><input id="script-label" name="label" value="{label}" maxlength="{max}" required autocomplete="off">
<label for="script-kind">{kind_label}</label><select id="script-kind" name="kind">{read}{change}{delete}</select>
<label for="script-text">{text_label}</label><textarea id="script-text" class="script-text" name="text" rows="{rows}" spellcheck="false" autocapitalize="none" autocomplete="off" aria-describedby="script-text-hint">{program}</textarea>
<p class="hint" id="script-text-hint">{hint}</p>{note}
<div class="replies replies--left"><button class="pill pill--primary">{save}</button><a class="pill" href="{url}">{cancel}</a></div>"#,
        sentence = esc(text::SCRIPT_SENTENCE),
        label = esc(&label),
        max = scripts::MAX_LABEL,
        kind_label = esc(text::THING_KIND),
        read = option(Kind::Read, text::KIND_LOOKS),
        change = option(Kind::Change, text::KIND_CHANGES),
        delete = option(Kind::Delete, text::KIND_DELETES),
        text_label = esc(text::SCRIPT_TEXT),
        rows = (program.lines().count() + 2).clamp(10, 30),
        program = esc(&program),
        hint = esc(text::SCRIPT_TEXT_HINT),
        note = note_for(view, "edit"),
        save = esc(text::SCRIPT_SAVE),
        cancel = esc(text::CANCEL),
    );
    let body = format!(
        r#"<section class="sheet-card work-form" id="edit">{}</section>"#,
        form(&format!("{url}/save"), shared.token(), &fields)
    );
    Ok(shell(shared, &a, format!("{url}?edit=1"), None, (&url, text::SCRIPT_BACK), body))
}
