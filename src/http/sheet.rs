//! The sheet of one contact (SPEC-UI 09): what the contact may do, files from them, the
//! record, and "If something feels wrong". Everything else the contact page could do is
//! under Advanced (`/contacts/{id}/advanced`).
//!
//! Every control is a plain form with `page=sheet`; the answer is the sheet again, with
//! Klopf's one sentence under the card it changed.

use std::{collections::HashMap, sync::Arc};

use chrono::Local;

use super::{
    conversation::local,
    html::{Nav, Page, esc, form},
    side::{Mark, initial},
    text,
    ui::home_with_notice,
    waiting_ui::run_verify,
};
use crate::{
    daemon::{Shared, diagnosis, grants, pin, settings, typecheck::Group},
    store::{Contact, ContactState, GrantDirection, GrantState, TaskState},
};

/// What the sheet shows besides the contact's state.
#[derive(Default)]
pub(super) struct View {
    /// Klopf's answer, the card it belongs to (`may`, `files`, `wrong`, `pin`), and whether
    /// it is good news.
    pub note: Option<(&'static str, String, bool)>,
    /// "Stop sharing" asked for this share.
    pub ask_stop: Option<String>,
    /// "Take away" asked for this thing.
    pub ask_away: Option<String>,
    /// "End the link" asked.
    pub ask_end: bool,
    /// The PIN just made, shown once.
    pub pin: Option<String>,
}

fn note_for(view: &View, card: &str) -> String {
    match &view.note {
        Some((c, m, ok)) if *c == card => {
            format!(r#"<p class="feedback {}" role="status">{}</p>"#, if *ok { "ok" } else { "bad" }, esc(m))
        }
        _ => String::new(),
    }
}

fn hidden(fields: &[(&str, &str)]) -> String {
    let mut out = String::from(r#"<input type="hidden" name="page" value="sheet">"#);
    for (k, v) in fields {
        out.push_str(&format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(k), esc(v)));
    }
    out
}

/// A button in a form of its own that posts `page=sheet` to a contact action.
fn button(c: &Contact, token: &str, action: &str, label: &str, class: &str, fields: &[(&str, &str)]) -> String {
    form(
        &format!("/contacts/{}/{action}", c.device_id),
        token,
        &format!(r#"{}<button class="pill {class}">{}</button>"#, hidden(fields), esc(label)),
    )
}

/// A tick box that saves itself; without the script, the Save button next to it.
fn tick(name: &str, value: &str, label: &str, on: bool, disabled: bool) -> String {
    format!(
        r#"<label class="tick"><input type="checkbox" name="{name}" value="{value}"{checked}{dis} data-autosubmit> {label}</label>"#,
        name = esc(name),
        value = esc(value),
        checked = if on { " checked" } else { "" },
        dis = if disabled { " disabled" } else { "" },
        label = esc(label),
    )
}

/// The eye of a look and the pencil of a change, as in a conversation.
pub(super) const EYE: &str =
    r#"<path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#;
pub(super) const PENCIL: &str = r#"<path d="M4 20h4L19 9l-4-4L4 16z"/>"#;

/// A drawn mark of a row, in the text colour.
pub(super) fn icon(path: &str) -> String {
    format!(r#"<svg class="icon" viewBox="0 0 24 24">{path}</svg>"#)
}

/// A card of the sheet whose answer is needed now and then: its title and one line, and the
/// controls behind them. It stands open while it has something to say.
fn fold(id: &str, title: &str, line: &str, body: &str, note: &str) -> String {
    format!(
        r#"<details class="sheet-card sheet-fold" id="{id}"{open}><summary><span class="sheet-fold__title">{title}</span><span class="quiet">{line}</span></summary><div class="sheet-fold__body">{body}{note}</div></details>"#,
        open = if note.is_empty() { "" } else { " open" },
        title = esc(title),
        line = esc(line),
    )
}

fn save_button() -> String {
    format!(r#"<button class="pill small nojs">{}</button>"#, esc(text::SAVE))
}

pub(super) fn day(t: &str) -> String {
    local(t).map(|t| t.format("%-d %B %Y").to_string()).unwrap_or_default()
}

pub(super) fn page(shared: &Shared, id: &str, view: View) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let Some(c) = shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted) else {
        return super::ui::contact_page(shared, id, Default::default());
    };
    let token = shared.token();
    let name = c.display_name();
    let back = format!("/contacts/{}", c.device_id);

    // The head.
    let reach = shared.store.reach()?.remove(&c.device_id).unwrap_or_default();
    let mut facts: Vec<String> = vec![];
    if let Some(l) = c.device_label.as_deref().filter(|l| !l.trim().is_empty()) {
        facts.push(format!("<bdi>{}</bdi>", esc(l)));
    }
    facts.push(esc(&text::linked_on(&day(c.verified_at.as_deref().unwrap_or(&c.created_at)), c.verified)));
    if let Some(words) = Mark::of(&c, &reach).words(Local::now().date_naive()) {
        facts.push(esc(&words));
    }
    let head = format!(
        r#"<header class="head head--sheet"><div class="head__top"><div class="head__who"><span class="avatar avatar--l" aria-hidden="true">{initial}</span><div><h1 class="head__name"><bdi>{name}</bdi></h1><span class="head__sub">{facts}</span></div></div></div></header>"#,
        initial = esc(&initial(&name)),
        name = esc(&name),
        facts = facts.join(" · "),
    );

    // Not checked yet: the PIN, before anything else.
    let check = if c.verified {
        note_for(&view, "pin")
    } else {
        let shown = view
            .pin
            .as_deref()
            .map(|p| {
                format!(
                    r#"<p class="pin-digits">{}</p><p class="quiet">{} {}</p>"#,
                    esc(&crate::proto::pin::spaced(p)),
                    esc(&text::tell_pin(&name)),
                    esc(text::PIN_WORKS_10)
                )
            })
            .unwrap_or_default();
        format!(
            r#"<section class="sheet-card" id="verify"><div class="sheet-row"><div class="grow"><h3>{title}</h3><p class="quiet">{why}</p></div>{show}</div>{shown}{typed}{note}</section>"#,
            title = esc(&text::check_really_sheet(&name)),
            why = esc(&text::check_really_sheet_why(&name)),
            show = button(&c, token, "pin", text::SHOW_A_PIN, "", &[]),
            typed = form(
                &format!("/contacts/{}/verify", c.device_id),
                token,
                &format!(
                    r#"{}<label for="sheet-pin">{}</label><div class="inline"><input class="field field--pin" id="sheet-pin" name="pin" inputmode="numeric" autocomplete="one-time-code" pattern="[0-9 ]{{6,7}}" maxlength="7" placeholder="000 000" required><button class="pill pill--primary">{}</button></div>"#,
                    hidden(&[]),
                    esc(&text::name_told_pin(&name)),
                    esc(text::CHECK_PIN)
                )
            ),
            note = note_for(&view, "pin"),
        )
    };

    // 1. What they may do.
    let toolbox = shared.store.toolbox(&c.device_id)?;
    let tasks = shared.store.tasks(Some(&c.device_id))?;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let approved = approved_rows(shared, &c, &toolbox, &tasks, &view)?;
    let running = tasks.iter().filter(|t| t.state == TaskState::Active && t.ends_at > now).count();
    let propose = form(
        &format!("/contacts/{}/tasks", c.device_id),
        token,
        &format!(
            "{}{}{}",
            hidden(&[]),
            tick("visible", "1", &text::may_propose_up_to(&name), c.may_propose, !c.verified && !c.may_propose),
            save_button()
        ),
    );
    let tried = crate::daemon::tasks::tried_to_propose(shared, &c)?
        .map(|at| format!(r#"<p>{}</p>"#, esc(&text::tried_to_propose(&name, &day(&at)))))
        .unwrap_or_default();
    let days = if c.may_propose {
        form(
            &format!("/contacts/{}/max-days", c.device_id),
            token,
            &format!(
                r#"{}<div class="inline"><label for="max-days">{}</label><input class="field field--days" type="number" id="max-days" name="days" min="1" max="{max}" value="{now}" required><button class="pill small">{}</button></div>"#,
                hidden(&[]),
                esc(text::UP_TO_DAYS),
                esc(text::SAVE),
                max = crate::tasks::proposal::MAX_DAYS,
                now = c.max_days,
            ),
        )
    } else if !c.verified {
        format!(r#"<p class="quiet">{}</p>"#, esc(text::MAY_PROPOSE_NEEDS_PIN))
    } else {
        String::new()
    };
    let mut folders = String::new();
    for g in shared.store.grants(GrantDirection::Given, Some(&c.device_id))? {
        if g.state != GrantState::Active {
            continue;
        }
        let until = match &g.expires_at {
            Some(t) => text::folder_until(&day(t), &name),
            None => text::folder_no_end(&name),
        };
        let actions = if view.ask_stop.as_deref() == Some(g.id.as_str()) {
            format!(
                r##"<p class="ask-line">{}</p><div class="replies">{}<a class="pill" data-swap href="/contacts/{}/sheet#may">{}</a></div>"##,
                esc(&text::stop_sharing_ask(&g.label, &name)),
                button(&c, token, "end-share", text::YES_STOP, "pill--primary", &[("grant", &g.id), ("step", "do")]),
                esc(&c.device_id),
                esc(text::NO_KEEP),
            )
        } else {
            format!(
                r#"<div class="replies">{}{}</div>"#,
                if g.expires_at.is_some() {
                    button(&c, token, "extend-share", text::MORE_30_DAYS, "", &[("grant", &g.id)])
                } else {
                    String::new()
                },
                button(&c, token, "end-share", text::STOP_SHARING, "", &[("grant", &g.id), ("step", "ask")]),
            )
        };
        folders.push_str(&format!(
            r#"<div class="sheet-row"><span class="sheet-icon sheet-icon--folder" aria-hidden="true">{folder}</span><div class="grow"><h3><a href="/contacts/{id}/folders?f=mine:{gid}">{title}</a></h3><p class="quiet">{until}</p></div>{actions}</div>"#,
            id = esc(&c.device_id),
            gid = esc(&g.id),
            folder = icon(r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#),
            title = esc(&text::read_your_folder(&g.label)),
            until = esc(&until),
        ));
    }
    let may = format!(
        r#"<section class="sheet-card" id="may"><h2 class="sheet-title">{title}</h2>
{approved}<div class="sheet-row"><span class="sheet-icon sheet-icon--change" aria-hidden="true">{pencil}</span><div class="grow"><h3>{change_t}</h3><p class="quiet">{change_why}</p>{tried}<div class="ticks-row">{propose}{days}</div></div></div>
{folders}<p class="sheet-more"><a href="/contacts/{id}/folders?mode=share">{share}</a> · <a href="/contacts/{id}/folders">{all}</a></p>{note}</section>"#,
        title = esc(&text::sheet_may_do(&name)),
        pencil = icon(PENCIL),
        change_t = esc(text::CHANGE_THINGS),
        change_why = esc(&text::change_things_why(running)),
        id = esc(&c.device_id),
        share = esc(text::SHARE_A_FOLDER),
        all = esc(&text::all_folders_with(&name)),
        note = note_for(&view, "may"),
    );

    // The other way around: what the person may do there, or why not.
    let there = match super::work_ui::why_not(shared, &c)? {
        Some(why) => format!(r#"<p class="quiet">{}</p>"#, esc(&why)),
        None => {
            format!(r#"<a class="pill" href="/contacts/{}/work">{}</a>"#, esc(&c.device_id), esc(&text::work_on(&name)))
        }
    };
    let work = format!(
        r#"<section class="sheet-card" id="work"><h2 class="sheet-title">{}</h2>{there}</section>"#,
        esc(&text::your_work_there(&name)),
    );

    // 2. Files from them.
    let inbox_dir = settings::inbox_dir(&shared.store);
    let folder_name = super::files_ui::contact_folder(shared, &c)?;
    let shown = format!(
        "{} / {}",
        inbox_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        folder_name
    );
    let full = inbox_dir.join(&folder_name).to_string_lossy().into_owned();
    let used = crate::daemon::inbox::usage(&inbox_dir, &folder_name).div_ceil(1024 * 1024);
    let quota = crate::daemon::fetches::quota_bytes(shared) / (1024 * 1024);
    let types = shared.store.contact_types(&c.device_id)?;
    let type_forms: String = Group::ALL
        .into_iter()
        .map(|g| {
            form(
                &format!("/contacts/{}/types", c.device_id),
                token,
                &format!(
                    "{}{}{}",
                    hidden(&[("group", g.as_str())]),
                    tick("visible", "1", group_label(g), types.iter().any(|t| t == g.as_str()), false),
                    save_button()
                ),
            )
        })
        .collect();
    let by_itself = form(
        &format!("/contacts/{}/get-files", c.device_id),
        token,
        &format!(
            "{}{}{}",
            hidden(&[]),
            tick("visible", "1", &text::get_files_switch(&name), c.get_files, false),
            save_button()
        ),
    );
    let files = fold(
        "files",
        &text::files_from_title(&name),
        &if c.get_files { text::gets_files_itself(&shown) } else { text::they_land_in(&shown) },
        &format!(
            r#"<div class="ticks-col">{by_itself}<p class="quiet">{by_itself_line}</p></div><div class="sheet-row"><p class="quiet grow">{used}</p><button type="button" class="pill" data-copy="{full}" data-copied="{copied}">{copy}</button></div><div class="ticks-row"><span class="quiet">{accept}</span>{type_forms}</div>"#,
            by_itself_line = esc(text::GET_FILES_LINE),
            used = esc(&text::used_checks(used, quota)),
            full = esc(&full),
            copied = esc(text::COPIED),
            copy = esc(text::COPY_THE_PATH),
            accept = esc(text::ACCEPT),
        ),
        &note_for(&view, "files"),
    );

    // 3. The record.
    let record = format!(
        r#"<section class="sheet-card" id="record"><h2 class="sheet-title">{title}</h2><div class="sheet-row"><div class="grow"><h3>{count}</h3><p class="quiet">{why}</p></div><a class="pill" href="/tasks#contact-{id}">{open}</a></div></section>"#,
        title = esc(text::THE_RECORD),
        count = esc(&text::tasks_count(tasks.len(), running)),
        why = esc(text::EACH_TASK_RECORD),
        id = esc(&c.device_id),
        open = esc(text::OPEN_THE_RECORDS),
    );

    // 4. If something feels wrong.
    let lock_row = if c.locked {
        format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3></div><a class="pill pill--lock" href="/contacts/{}?unlock=ask#unlock">{}</a></div>"#,
            esc(&text::unlock_on_conversation(&name)),
            esc(&c.device_id),
            esc(&text::unlock_label(&name)),
        )
    } else {
        format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3><p class="quiet">{}</p></div>{}</div>"#,
            esc(&text::lock_label(&name)),
            esc(text::LOCK_WHY),
            button(&c, token, "lock", text::LOCK, "pill--lock", &[]),
        )
    };
    let end_row = if view.ask_end {
        format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3></div><div class="replies">{}<a class="pill" data-swap href="/contacts/{}/sheet#wrong">{}</a></div></div>"#,
            esc(&text::end_link_ask(&name)),
            button(&c, token, "remove", text::YES_END_IT, "pill--lock", &[("step", "do")]),
            esc(&c.device_id),
            esc(text::NO_KEEP),
        )
    } else {
        format!(
            r#"<div class="sheet-row"><div class="grow"><h3>{}</h3><p class="quiet">{}</p></div>{}</div>"#,
            esc(&text::end_link_title(&name)),
            esc(&text::end_link_why(&name)),
            button(&c, token, "remove", text::END_THE_LINK, "", &[("step", "ask")]),
        )
    };
    let wrong = format!(
        r#"<section class="sheet-card sheet-card--ink" id="wrong"><h2 class="sheet-title">{title}</h2>{lock_row}{end_row}{note}</section>"#,
        title = esc(text::IF_WRONG),
        note = note_for(&view, "wrong"),
    );

    // The two hold switches, only with an agent of one's own.
    let holds = if shared.store.agents()?.is_empty() {
        String::new()
    } else {
        let one = |action: &str, label: &str, on: bool| {
            form(
                &format!("/contacts/{}/{action}", c.device_id),
                token,
                &format!("{}{}{}", hidden(&[]), tick("visible", "1", label, on, false), save_button()),
            )
        };
        let on = [c.hold_outgoing, c.hold_incoming].into_iter().filter(|on| *on).count();
        fold(
            "holds",
            text::HOLDS_TITLE,
            text::holds_line(on),
            &format!(
                r#"<div class="ticks-col">{}<p class="quiet">{}</p>{}<p class="quiet">{}</p></div>"#,
                one("hold", &text::hold_switch(&name), c.hold_outgoing),
                esc(text::HOLD_LINE),
                one("hold-incoming", &text::hold_incoming_switch(&name), c.hold_incoming),
                esc(text::HOLD_INCOMING_LINE),
            ),
            &note_for(&view, "holds"),
        )
    };

    Ok(Page {
        nav: Nav::None,
        kind: "sheet",
        url: format!("/contacts/{}/sheet", c.device_id),
        live: (view.note.is_none()
            && view.pin.is_none()
            && view.ask_stop.is_none()
            && view.ask_away.is_none()
            && !view.ask_end)
            .then_some(rev),
        side: true,
        body: format!(
            r#"<div class="sheet"><p class="back"><a href="{back}">{back_label}</a></p>{came}{head}{check}{may}{work}{record}{files}{holds}{wrong}<p class="foot-link"><a href="/contacts/{id}/advanced">{advanced}</a></p></div>"#,
            back_label = esc(text::BACK_TO_CONVERSATION),
            came = super::chat_about::way_back(shared, &c, false),
            id = esc(&c.device_id),
            advanced = esc(text::ADVANCED_FOR_CONTACT),
        ),
    })
}

/// Everything the contact may have run here: at any time where it only looks and is ticked,
/// and else in a task. "Take away" for each; one that a running task uses goes with the task.
/// The ticks belong to one form by its id, since each "Take away" is a form of its own.
fn approved_rows(
    shared: &Shared,
    c: &Contact,
    toolbox: &[crate::store::ToolRow],
    tasks: &[crate::store::TaskRow],
    view: &View,
) -> anyhow::Result<String> {
    use super::conversation::Kind;
    use crate::tasks::toolbox::Kind as Does;
    let token = shared.token();
    let who = c.display_name();
    let chosen = shared.store.diagnosis(&c.device_id)?;
    let mut rows = String::new();
    for t in toolbox {
        let name = t.tool.name.as_str();
        let label = t.tool.sentence(&Default::default());
        let users: Vec<&str> = tasks
            .iter()
            .filter(|k| k.state != TaskState::Ended && k.ops.iter().any(|o| o.tool == name))
            .map(|k| k.name.as_str())
            .collect();
        let (uses, action) = if !users.is_empty() {
            (format!(r#"<br><span class="quiet">{}</span>"#, esc(&text::in_use_by(&users))), String::new())
        } else if view.ask_away.as_deref() == Some(name) {
            let ask = format!(
                r##"<div class="ask" role="alert"><p>{}</p><div class="replies replies--left">{}<a class="pill small" data-swap href="/contacts/{}/sheet#approved">{}</a></div></div>"##,
                esc(&text::take_away_ask(&who, label.trim_end_matches('.'))),
                button(
                    c,
                    token,
                    "take-away",
                    text::YES_TAKE_AWAY,
                    "pill--lock small",
                    &[("tool", name), ("step", "do")]
                ),
                esc(&c.device_id),
                esc(text::NO_KEEP),
            );
            (String::new(), ask)
        } else {
            (String::new(), button(c, token, "take-away", text::TAKE_AWAY, "small", &[("tool", name)]))
        };
        let any_time = if t.tool.kind == Does::Read {
            format!(
                r#"<label class="tick"><input type="checkbox" name="tool-{name}" value="1" form="any-time" aria-label="{what}"{checked} data-autosubmit> {says}</label>"#,
                name = esc(name),
                what = esc(&format!("{}: {label}", text::AT_ANY_TIME)),
                checked = if chosen.contains(&t.tool.name) { " checked" } else { "" },
                says = esc(text::AT_ANY_TIME),
            )
        } else {
            String::new()
        };
        rows.push_str(&format!(
            r#"<li class="approved-row">{kind}<span class="grow">{label}{uses}</span>{any_time}{action}</li>"#,
            kind = match t.tool.kind {
                Does::Read => Kind::Look,
                Does::Change => Kind::Change,
                Does::Delete => Kind::Delete,
            }
            .html(),
            label = esc(&label),
        ));
    }
    let (why, list) = if toolbox.is_empty() {
        (text::approved_nothing(&who), String::new())
    } else {
        let form = if toolbox.iter().any(|t| t.tool.kind == Does::Read) {
            form(&format!("/contacts/{}/diagnose", c.device_id), token, &format!("{}{}", hidden(&[]), save_button()))
                .replacen("<form ", r#"<form id="any-time" "#, 1)
        } else {
            String::new()
        };
        (text::approved_here_why(&who), format!(r#"<ul class="approved-list">{rows}</ul>{form}"#))
    };
    Ok(format!(
        r#"<div class="sheet-row" id="approved"><span class="sheet-icon sheet-icon--done" aria-hidden="true">{check}</span><div class="grow"><h3>{title}</h3><p class="quiet">{why}</p>{list}</div></div>
"#,
        check = icon(r#"<path d="M5 12l5 5 9-10"/>"#),
        title = esc(text::APPROVED_HERE),
        why = esc(&why),
    ))
}

fn group_label(g: Group) -> &'static str {
    match g {
        Group::Documents => text::TYPES_DOCUMENTS,
        Group::Images => text::TYPES_IMAGES,
        Group::Code => text::TYPES_CODE,
    }
}

/// A control of the sheet. `None`: not one of the sheet's, the caller handles it.
pub(super) async fn action(
    shared: &Arc<Shared>,
    c: &Contact,
    action: &str,
    f: &HashMap<String, String>,
) -> anyhow::Result<Option<anyhow::Result<Page>>> {
    let id = c.device_id.as_str();
    let name = c.display_name();
    let step_do = f.get("step").map(String::as_str) == Some("do");
    let saved = |card: &'static str| View { note: Some((card, text::SAVED.to_owned(), true)), ..Default::default() };
    let refused = |card: &'static str, m: String| View { note: Some((card, m, false)), ..Default::default() };
    let view = match action {
        "diagnose" => {
            let tools: Vec<String> = f.keys().filter_map(|k| k.strip_prefix("tool-")).map(str::to_owned).collect();
            match diagnosis::set(shared, c, &tools)? {
                Ok(_) => saved("may"),
                Err(e) => refused("may", e.to_string()),
            }
        }
        "take-away" => {
            let tool = f.get("tool").cloned().unwrap_or_default();
            if !step_do {
                View { ask_away: Some(tool), ..Default::default() }
            } else {
                match crate::daemon::task_agents::remove_tool(shared, id, &tool)? {
                    Ok(()) => View { note: Some(("may", text::taken_away(&name), true)), ..Default::default() },
                    Err(e) => refused("may", e.to_string()),
                }
            }
        }
        "tasks" => match crate::daemon::tasks::set_may_propose(shared, c, f.contains_key("visible"))? {
            Ok(_) => saved("may"),
            Err(e) => refused("may", e.to_string()),
        },
        "max-days" => match f.get("days").and_then(|d| d.trim().parse::<u32>().ok()) {
            Some(days) if (1..=crate::tasks::proposal::MAX_DAYS).contains(&days) => {
                shared.store.set_max_days(id, days)?;
                shared.bump();
                saved("may")
            }
            _ => refused("may", text::BAD_MAX_DAYS.into()),
        },
        "extend-share" | "end-share" => {
            let grant = f.get("grant").map(String::as_str).unwrap_or_default();
            let Some(g) = shared.store.given_grant(grant)?.filter(|g| g.contact == c.device_id) else {
                return Ok(Some(page(shared, id, refused("may", grants::GrantError::NoSuchGrant.to_string()))));
            };
            match (action, step_do) {
                ("end-share", false) => View { ask_stop: Some(g.id.clone()), ..Default::default() },
                ("end-share", true) => match grants::end(shared, &g.id)? {
                    Ok(g) => View { note: Some(("may", text::share_ended(&g.label), true)), ..Default::default() },
                    Err(e) => refused("may", e.to_string()),
                },
                _ => match grants::extend_30(shared, &g.id)? {
                    Ok(g) => {
                        let until = g.expires_at.as_deref().map(day).unwrap_or_default();
                        View { note: Some(("may", text::share_extended(&name, &until), true)), ..Default::default() }
                    }
                    Err(e) => refused("may", e.to_string()),
                },
            }
        }
        "types" => {
            let group = f.get("group").map(String::as_str).unwrap_or_default();
            super::files_ui::set_type(shared, c, group, f.contains_key("visible"))?;
            saved("files")
        }
        "get-files" => {
            shared.store.set_get_files(id, f.contains_key("visible"))?;
            shared.bump();
            saved("files")
        }
        "hold" | "hold-incoming" => {
            let on = f.contains_key("visible");
            if action == "hold" {
                shared.store.set_hold_outgoing(id, on)?;
            } else {
                shared.store.set_hold_incoming(id, on)?;
            }
            shared.bump();
            saved("holds")
        }
        "lock" => {
            diagnosis::set_locked(shared, c, true)?;
            View { note: Some(("wrong", text::locked_sentence(&name, true), true)), ..Default::default() }
        }
        "remove" if !step_do => View { ask_end: true, ..Default::default() },
        "remove" => {
            crate::daemon::linking::remove_contact(shared, id)?;
            return Ok(Some(home_with_notice(shared, (text::link_ended(&name), true))));
        }
        "pin" => {
            let (digits, _) = pin::create_contact_pin(shared, id)?;
            View { pin: Some(digits), ..Default::default() }
        }
        "verify" => {
            let typed = f.get("pin").map(String::as_str).unwrap_or_default();
            let (message, ok, _, _) = run_verify(shared, c, typed).await?;
            View { note: Some(("pin", message, ok)), ..Default::default() }
        }
        _ => return Ok(None),
    };
    Ok(Some(page(shared, id, view)))
}
