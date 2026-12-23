//! Notes and files in a conversation (SPEC-UI, U6): the person writes to the contact's
//! person, and a note may point to a file in a folder one side shares with the other.
//!
//! The person's mailbox is no agent: others write to it as the bare contact name, `anna`, and
//! only a contact checked with a PIN may. Under a note with a file Klopf asks, and fetches it on
//! "Get the file", unless the person chose "Get files from Ben without asking me".

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, State},
    response::Response,
};
use chrono::{DateTime, Local};

use super::{
    conversation::{self, View, failed_mark, klopf_bubble, local, reply, their_bubble, you_bubble},
    html::{Page, esc, form, linked},
    text,
    ui::{Fields, render, stale, token_ok},
};
use crate::{
    daemon::{Shared, fetches, messages, settings, work},
    store::{Contact, ContactState, Fetch, FetchState, Message, PERSON},
};

/// "Not now" under a note with a file: `note_later:{message seq}`.
const LATER_KEY: &str = "note_later:";

const FILE_ICON: &str = r#"<span class="filecard__icon" aria-hidden="true"><svg class="icon" viewBox="0 0 24 24"><path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4"/></svg></span>"#;
const CLIP_ICON: &str = r#"<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M20 11.5 12.5 19a5 5 0 0 1-7-7l8-8a3.5 3.5 0 0 1 5 5l-8 8a2 2 0 0 1-3-3l7.5-7.5"/></svg>"#;
const CHECK_ICON: &str = r#"<span class="done-mark" aria-hidden="true"><svg class="icon" viewBox="0 0 24 24"><path d="M5 12l5 5 9-10"/></svg></span>"#;

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn file_card(name: &str, meta: &str) -> String {
    format!(
        r#"<div class="filecard">{FILE_ICON}<span><span class="filecard__name">{}</span><br><span class="filecard__meta">{}</span></span></div>"#,
        esc(name),
        esc(meta)
    )
}

/// Who wrote an incoming note: the contact's person, or one of their agents by name.
fn writer(c: &Contact, m: &Message) -> String {
    if m.from_agent == PERSON { c.display_name() } else { m.from_agent.clone() }
}

/// The contact's agent a note is from or to, if it is not the person.
fn other_agent(m: &Message) -> Option<&str> {
    let agent = if m.direction.is_in() { &m.from_agent } else { &m.to_agent };
    (agent != PERSON).then_some(agent.as_str())
}

/// The conversation with a file pointed to and a receiver chosen, as the note field has them.
pub(super) fn field_url(back: &str, attach: Option<&str>, to: Option<&str>) -> String {
    let mut q = vec![];
    if let Some(a) = attach {
        q.push(format!("attach={}", urlencode(a)));
    }
    if let Some(a) = to {
        q.push(format!("to={}", urlencode(a)));
    }
    if q.is_empty() { back.to_owned() } else { format!("{back}?{}", q.join("&")) }
}

fn incoming(m: &Message) -> bool {
    m.direction.is_in() && m.to_agent == PERSON
}

fn fetch_of(shared: &Shared, m: &Message) -> anyhow::Result<Option<Fetch>> {
    fetches::of_message(shared, m)
}

fn later(shared: &Shared, m: &Message) -> anyhow::Result<bool> {
    Ok(shared.store.setting(&format!("{LATER_KEY}{}", m.seq))?.is_some())
}

/// One note in the stream: when, the plain line for the side list, and its markup.
pub(super) struct NoteItem {
    pub at: DateTime<Local>,
    pub line: String,
    pub html: String,
}

/// The notes with a contact since a time, oldest first, each with what followed its file.
pub(super) fn history(shared: &Shared, c: &Contact, since: &str, to: Option<&str>) -> anyhow::Result<Vec<NoteItem>> {
    let who = c.display_name();
    let initial = super::side::face(c);
    let token = shared.token();
    let back = format!("/contacts/{}", c.device_id);
    let mut out = vec![];
    let notes = shared.store.person_notes(&c.device_id, since)?;
    // Under the last words of each agent: the way to answer it, unless the field writes to it
    // already.
    let last_of = |agent: &str| notes.iter().rfind(|m| other_agent(m) == Some(agent)).map(|m| m.seq);
    for m in &notes {
        let Some(at) = local(&m.created_at) else { continue };
        let file = m.ref_label.as_deref().zip(m.ref_path.as_deref());
        let mut html = String::new();
        if incoming(m) {
            let card = file.map(|(label, path)| file_card(file_name(path), &text::in_their_folder(&who, label)));
            let body = format!(
                r#"{}<p class="note-text">{}</p>{}"#,
                failed_mark(m.failed),
                linked(&m.text),
                card.unwrap_or_default()
            );
            html.push_str(&their_bubble(&text::they_wrote(&writer(c, m)), &body, &initial));
            if file.is_some() {
                if let Some(f) = fetch_of(shared, m)? {
                    let by_itself = fetches::was_by_itself(shared, m)?;
                    if !by_itself {
                        html.push_str(&you_bubble(text::GET_THE_FILE));
                    }
                    html.push_str(&fetch_bubble(&f, &who, token, &back, &action_url(c, m, "get"), by_itself));
                } else if later(shared, m)? {
                    html.push_str(&you_bubble(text::NOT_NOW));
                    html.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&text::file_later(&who))), ""));
                    html.push_str(&format!(
                        r#"<div class="replies">{}</div>"#,
                        reply(&action_url(c, m, "get"), token, text::GET_THE_FILE, "", &back, &[])
                    ));
                }
            }
            if let Some(agent) =
                other_agent(m).filter(|a| c.verified && !c.locked && last_of(a) == Some(m.seq) && to != Some(*a))
            {
                html.push_str(&format!(
                    r#"<div class="replies replies--left note-answer"><a class="pill small" href="{}#note" data-answer="{}">{}</a></div>"#,
                    esc(&field_url(&back, None, Some(agent))),
                    esc(agent),
                    esc(&text::answer_agent(agent)),
                ));
            }
        } else {
            let card = file.map(|(label, path)| file_card(file_name(path), &text::in_your_folder(label)));
            let state = match m.state.as_str() {
                "queued" => Some(text::NOTE_ON_THE_WAY.to_owned()),
                "done" => m.progress().map(|p| text::progressed(&m.to_agent, p)),
                "expired" => Some(text::note_expired(&who)),
                "rejected" => {
                    let code = m.error.as_deref().unwrap_or_default();
                    Some(match other_agent(m) {
                        Some(agent) => text::note_to_agent_refused(&who, agent, code),
                        None => text::note_refused(&who, code),
                    })
                }
                _ => None,
            };
            html.push_str(&format!(
                r#"<div class="bubble bubble--you bubble--note">{}<p class="note-text">{}</p>{}</div>{}"#,
                other_agent(m)
                    .map(|a| format!(r#"<p class="note-to">{}</p>"#, esc(&text::to_agent_of(a, &who))))
                    .unwrap_or_default(),
                linked(&m.text),
                card.unwrap_or_default(),
                state.map(|s| format!(r#"<p class="note-state">{}</p>"#, esc(&s))).unwrap_or_default(),
            ));
        }
        out.push(NoteItem { at, line: m.text.clone(), html });
    }
    Ok(out)
}

fn action_url(c: &Contact, m: &Message, action: &str) -> String {
    format!("/contacts/{}/notes/{}/{action}", c.device_id, m.seq)
}

/// What Klopf knows of a fetch it started for a note.
/// `again` is where "Try again" goes after a fetch that ended without the file. One that began
/// `by_itself` names the switch.
fn fetch_bubble(f: &Fetch, who: &str, token: &str, back: &str, again: &str, by_itself: bool) -> String {
    let name = file_name(&f.path);
    match f.state {
        FetchState::Done => {
            let size = text::bytes(f.size.unwrap_or_default());
            let path = f.local_path.as_deref().unwrap_or_default();
            let inner = format!(
                r#"<h3 class="with-mark">{CHECK_ICON}{here}</h3><p>{checked}</p><p class="code-line"><code>{path}</code></p><div class="replies replies--left">{show}</div>{why}"#,
                why =
                    if by_itself { switch_line(back, &text::got_by_itself(who), text::CHANGE) } else { String::new() },
                here = esc(text::FILE_HERE),
                checked = esc(&text::file_checked(&size)),
                path = esc(&home_short(path)),
                show = reply(&format!("/fetches/{}/reveal", f.seq), token, text::SHOW_IN_FOLDER, "", back, &[]),
            );
            klopf_bubble(&inner, "")
        }
        FetchState::Working if f.tries == 0 => klopf_bubble(&format!("<p>{}</p>", esc(&text::fetching_file(name))), ""),
        _ => {
            let why = klopf_bubble(&format!("<p>{}</p>", esc(&fetches::reason(f, who).unwrap_or_default())), "");
            if !f.state.is_final() {
                return why;
            }
            let types = if fetches::type_is_off(f) {
                format!(r#"<a class="pill" href="{}/sheet#files">{}</a>"#, esc(back), esc(text::CHANGE_TYPES))
            } else {
                String::new()
            };
            format!(r#"{why}<div class="replies">{types}{}</div>"#, reply(again, token, text::TRY_AGAIN, "", back, &[]))
        }
    }
}

/// A quiet line with the way to the switch "Get files from Ben without asking me".
fn switch_line(back: &str, says: &str, link: &str) -> String {
    format!(r#"<p class="quiet file-switch">{} <a href="{}/sheet#files">{}</a></p>"#, esc(says), esc(back), esc(link))
}

/// A path under the home folder as `~/…`.
fn home_short(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => format!("~{}", &path[home.len()..]),
        _ => path.to_owned(),
    }
}

/// The notes with a file that wait for "Get the file" or "Not now".
pub(super) fn decisions(shared: &Shared, c: &Contact) -> anyhow::Result<(u64, String)> {
    let token = shared.token();
    let back = format!("/contacts/{}", c.device_id);
    let mut n = 0;
    let mut out = String::new();
    for m in shared.store.person_notes(&c.device_id, &c.created_at)? {
        let Some(path) = m.ref_path.as_deref().filter(|_| incoming(&m) && m.ref_label.is_some()) else { continue };
        if fetch_of(shared, &m)?.is_some() || later(shared, &m)? {
            continue;
        }
        n += 1;
        let (who, file) = (writer(c, &m), file_name(path));
        let offer = if c.get_files {
            format!("<p>{}</p>", esc(&text::file_still_waits(&who, file)))
        } else {
            let always = switch_line(&back, "", &text::always_get_files(&c.display_name()));
            format!("<p>{}</p>{always}", esc(&text::file_offer(&who, file)))
        };
        out.push_str(&klopf_bubble(&offer, ""));
        out.push_str(&format!(
            r#"<div class="replies">{}{}</div>"#,
            reply(&action_url(c, &m, "get"), token, text::GET_THE_FILE, "pill--primary", &back, &[]),
            reply(&action_url(c, &m, "later"), token, text::NOT_NOW, "", &back, &[]),
        ));
    }
    Ok((n, out))
}

/// The last note to the person from a contact that the person has seen in the conversation:
/// `notes_seen:{device}` → message seq.
const SEEN_KEY: &str = "notes_seen:";

/// What still asks for the person in one contact's notes. A note counts once: as a file
/// that waits for "Get the file" or "Not now", or else as new, not seen yet.
pub(super) struct Open {
    pub contact: String,
    pub new: u64,
    pub files: u64,
}

impl Open {
    pub fn total(&self) -> u64 {
        self.new + self.files
    }
}

fn seen_of(shared: &Shared, c: &Contact) -> anyhow::Result<i64> {
    Ok(shared.store.setting(&format!("{SEEN_KEY}{}", c.device_id))?.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0))
}

/// The notes that still ask for the person, per contact with any. Counted in the store; only
/// notes with a file are looked at one by one.
pub(super) fn open_notes(shared: &Shared) -> anyhow::Result<Vec<Open>> {
    let mut out = vec![];
    for c in shared.store.contacts()?.into_iter().filter(|c| c.state == ContactState::Accepted && !c.locked) {
        let seen = seen_of(shared, &c)?;
        let (unseen, _) = shared.store.person_notes_after(&c.device_id, &c.created_at, seen)?;
        let (mut files, mut unseen_files) = (0, 0);
        for m in shared.store.person_file_notes(&c.device_id, &c.created_at)? {
            if fetch_of(shared, &m)?.is_none() && !later(shared, &m)? {
                files += 1;
                if m.seq > seen {
                    unseen_files += 1;
                }
            }
        }
        let open = Open { contact: c.device_id.clone(), new: unseen - unseen_files, files };
        if open.total() > 0 {
            out.push(open);
        }
    }
    Ok(out)
}

/// The conversation with `c` was shown: its notes so far are seen.
pub(super) fn mark_seen(shared: &Shared, c: &Contact) -> anyhow::Result<()> {
    let key = format!("{SEEN_KEY}{}", c.device_id);
    let seen = seen_of(shared, c)?;
    let (_, last) = shared.store.person_notes_after(&c.device_id, &c.created_at, seen)?;
    if let Some(last) = last {
        shared.store.set_setting(&key, &last.to_string())?;
        shared.bump();
    }
    Ok(())
}

/// The note field at the foot of a conversation, or why there is none yet.
pub(super) fn field(shared: &Shared, c: &Contact, view: &View) -> anyhow::Result<String> {
    let who = c.display_name();
    if !c.verified {
        return Ok(format!(
            r#"<p class="note-foot quiet">{} <a href="/contacts/{}/sheet#verify">{}</a></p>"#,
            esc(&text::note_needs_pin(&who)),
            esc(&c.device_id),
            esc(text::CHECK_WITH_PIN)
        ));
    }
    if shared.lacks_person(&c.device_id) {
        return Ok(format!(r#"<p class="note-foot quiet">{}</p>"#, esc(&text::notes_need_update(&who))));
    }
    // Who it goes to: the person, or one of the agents the contact shows this computer. One
    // that wrote or was written to stays, also when the contact's Klopf has not told yet.
    let mut agents = work::agents_to_write_to(shared, c)?;
    if let Some(a) = view.to.as_ref().filter(|a| !agents.contains(a))
        && !work::klopfs_agents(shared, &c.device_id)?.contains(a)
    {
        agents.push(a.clone());
    }
    let to = if agents.is_empty() {
        String::new()
    } else {
        let option = |value: &str, label: &str, chosen: bool| {
            format!(
                r#"<option value="{}"{}>{}</option>"#,
                esc(value),
                if chosen { " selected" } else { "" },
                esc(label)
            )
        };
        let chosen = view.to.as_deref().filter(|t| agents.iter().any(|a| a == t));
        let options: String = std::iter::once(option("", &text::to_person(&who), chosen.is_none()))
            .chain(agents.iter().map(|a| option(a, &text::to_agent_of(a, &who), chosen == Some(a.as_str()))))
            .collect();
        format!(
            r#"<select class="note__to" id="note-to" name="to" aria-label="{}">{options}</select>"#,
            esc(text::NOTE_RECEIVER)
        )
    };
    let write = if agents.is_empty() { text::write_note(&who) } else { text::WRITE_A_NOTE.to_owned() };
    let id = esc(&c.device_id);
    let attached = view.attach.as_deref().and_then(|a| a.split_once('/')).map(|(label, path)| {
        format!(
            r#"<input type="hidden" name="file" value="{value}"><span class="note__file">{icon}<span>{name}</span><a class="note__remove" href="{without}#note" aria-label="{remove}">×</a></span>"#,
            without = esc(&field_url(&format!("/contacts/{}", c.device_id), None, view.to.as_deref())),
            value = esc(&format!("{label}/{path}")),
            icon = FILE_ICON,
            name = esc(file_name(path)),
            remove = esc(text::REMOVE_FILE),
        )
    });
    let notice = view
        .notice
        .as_deref()
        .map(|n| format!(r#"<p class="notice-line" role="alert">{}</p>"#, esc(n)))
        .unwrap_or_default();
    let inner = format!(
        r#"<a class="note__clip" href="/contacts/{id}/folders?mode=point" aria-label="{clip}" title="{clip}">{CLIP_ICON}</a>{attached}<label class="visually-hidden" for="note-text">{write}</label><textarea class="note__text" id="note-text" name="text" rows="1" maxlength="{max}" placeholder="{write}">{draft}</textarea><button class="pill pill--primary">{send}</button>"#,
        clip = esc(&text::clip_label(&who)),
        attached = attached.unwrap_or_default(),
        write = esc(&write),
        max = messages::MAX_TEXT,
        draft = esc(view.draft.as_deref().unwrap_or_default()),
        send = esc(text::NOTE_SEND),
    );
    Ok(format!(
        r#"<div class="note" id="note">{notice}{form}<p class="note__hint">{hint}</p></div>"#,
        form = form(
            &format!("/contacts/{id}/note"),
            shared.token(),
            &format!(r#"{to}<div class="note__row">{inner}</div>"#)
        ),
        hint = esc(&text::note_hint(&who)),
    ))
}

pub(super) fn contact_for_notes(shared: &Shared, id: &str) -> anyhow::Result<Option<Contact>> {
    Ok(shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted && !c.locked))
}

/// "Send" under the note field.
pub(super) async fn note_post(State(shared): State<Arc<Shared>>, Path(id): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    render(&shared, send_note(&shared, &id, &f))
}

fn send_note(shared: &Shared, id: &str, f: &HashMap<String, String>) -> anyhow::Result<Page> {
    let Some(c) = contact_for_notes(shared, id)?.filter(|c| c.verified) else {
        return conversation::page(shared, id, View::default());
    };
    let words = f.get("text").map(|t| t.trim().to_owned()).unwrap_or_default();
    let file = f.get("file").and_then(|v| v.split_once('/')).filter(|(l, p)| !l.is_empty() && !p.is_empty());
    let to = f.get("to").map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let again = |notice: String| View {
        to: to.clone(),
        attach: f.get("file").cloned().filter(|_| file.is_some()),
        draft: Some(words.clone()),
        notice: Some(notice),
        ..Default::default()
    };
    // A file alone goes with its name as the words.
    let words_or_name = match (words.is_empty(), file) {
        (false, _) => words.clone(),
        (true, Some((_, path))) => file_name(path).to_owned(),
        (true, None) => return conversation::page(shared, id, again(text::NOTE_EMPTY.to_owned())),
    };
    let sent = match &to {
        None => messages::send_as_person(shared, &c, &words_or_name, file)?,
        // No one reads a note to an agent Klopf runs there for a task.
        Some(agent) if work::klopfs_agents(shared, &c.device_id)?.contains(agent) => {
            Err(messages::SendError::BadTarget)
        }
        Some(agent) => {
            // An answer if the agent wrote last, so that it knows to what.
            let notes = shared.store.person_notes(&c.device_id, &c.created_at)?;
            let last = notes.iter().rfind(|m| other_agent(m) == Some(agent)).filter(|m| incoming(m));
            let reply_to = last.map(|m| m.id.as_str());
            messages::send_as_person_to_agent(shared, &c, agent, &words_or_name, file, reply_to)?
        }
    };
    match sent {
        // The next note goes to the same one.
        Ok(_) => conversation::page(shared, id, View { to, ..Default::default() }),
        Err(e) => conversation::page(shared, id, again(format!("{} {e}", text::NOTE_NOT_SENT))),
    }
}

/// "Get the file" and "Not now" under a note with a file.
pub(super) async fn note_action(
    State(shared): State<Arc<Shared>>,
    Path((id, seq, action)): Path<(String, i64, String)>,
    Form(f): Fields,
) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    render(&shared, decide(&shared, &id, seq, &action))
}

fn decide(shared: &Shared, id: &str, seq: i64, action: &str) -> anyhow::Result<Page> {
    let found = shared.store.message(seq)?.filter(|m| incoming(m) && m.contact == id && m.ref_path.is_some());
    let (Some(c), Some(m)) = (contact_for_notes(shared, id)?, found) else {
        return conversation::page(shared, id, View::default());
    };
    // Once it is on its way or here, there is nothing to decide. After a fetch that ended
    // without the file, "Try again" starts a new one.
    if fetch_of(shared, &m)?.is_some_and(|f| !f.state.is_final() || f.state == FetchState::Done) {
        return conversation::page(shared, id, View::default());
    }
    match action {
        "get" => match fetches::start_for_note(shared, &m)? {
            Ok(f) => fetches::set_of_message(shared, &m, &f, false)?,
            Err(_) => {
                let done = (text::GET_THE_FILE.to_owned(), text::file_gone(&c.display_name()));
                return conversation::page(shared, id, View { done: Some(done), ..Default::default() });
            }
        },
        "later" => shared.store.set_setting(&format!("{LATER_KEY}{seq}"), "1")?,
        _ => {}
    }
    conversation::page(shared, id, View::default())
}

/// "Show in folder" under a fetched file: opens the folder with the file on this computer.
pub(super) async fn reveal_post(State(shared): State<Arc<Shared>>, Path(seq): Path<i64>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = (|| {
        let fetch = shared.store.fetch_by_seq(seq)?.filter(|f| f.state == FetchState::Done);
        let path = fetch.as_ref().and_then(|f| f.local_path.clone());
        // Only a file Klopf placed in its own folder for fetched files.
        let inbox = settings::inbox_dir(&shared.store);
        if let Some(p) = path.filter(|p| may_reveal(std::path::Path::new(p), &inbox)) {
            reveal(std::path::Path::new(&p));
        }
        let back = f.get("back").and_then(|b| b.strip_prefix("/contacts/")).unwrap_or_default().to_owned();
        let label = f.get("label").cloned().unwrap_or_default();
        conversation::page(
            &shared,
            &back,
            View { done: Some((label, text::SHOWN_IN_FOLDER.to_owned())), ..Default::default() },
        )
    })();
    render(&shared, page)
}

/// Only a file Klopf placed in its own folder for fetched files, named without `..`.
pub(super) fn may_reveal(file: &std::path::Path, inbox: &std::path::Path) -> bool {
    file.is_absolute()
        && file.starts_with(inbox)
        && !file.components().any(|c| matches!(c, std::path::Component::ParentDir))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Desktop {
    MacOs,
    Windows,
    Other,
}

/// The program and its one argument that show `file` in the file manager. Explorer reads
/// `/select,` itself and wants the path quoted after the comma, so on Windows the argument is
/// passed as it is written here.
fn reveal_command(os: Desktop, file: &std::path::Path) -> (&'static str, Vec<String>) {
    match os {
        Desktop::MacOs => ("open", vec!["-R".into(), file.display().to_string()]),
        Desktop::Windows => ("explorer", vec![format!("/select,\"{}\"", file.display())]),
        Desktop::Other => ("xdg-open", vec![file.parent().unwrap_or(file).display().to_string()]),
    }
}

/// The same for a folder: what is in it is shown.
fn open_command(os: Desktop, folder: &std::path::Path) -> (&'static str, Vec<String>) {
    let path = folder.display().to_string();
    match os {
        Desktop::MacOs => ("open", vec![path]),
        Desktop::Windows => ("explorer", vec![format!("\"{path}\"")]),
        Desktop::Other => ("xdg-open", vec![path]),
    }
}

const HERE: Desktop = if cfg!(target_os = "macos") {
    Desktop::MacOs
} else if cfg!(windows) {
    Desktop::Windows
} else {
    Desktop::Other
};

/// Opens the file manager at a file.
pub(super) fn reveal(file: &std::path::Path) {
    start(reveal_command(HERE, file));
}

/// Opens a folder in the file manager.
pub(super) fn open_folder(folder: &std::path::Path) {
    start(open_command(HERE, folder));
}

/// A thread waits for the program, so nothing is left behind once it ends.
fn start((program, args): (&'static str, Vec<String>)) {
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        for a in &args {
            cmd.raw_arg(a);
        }
    }
    #[cfg(not(windows))]
    cmd.args(&args);
    match cmd.stdin(std::process::Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => tracing::warn!("showing a fetched file: {e}"),
    }
}

/// A value for a query string.
pub(super) fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod reveal_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_files_in_the_folder_for_fetched_files() {
        let inbox = Path::new("/Users/ben/Klopf");
        assert!(may_reveal(Path::new("/Users/ben/Klopf/Erik-9c3cd977/for-ben/a.pdf"), inbox));
        assert!(!may_reveal(Path::new("/Users/ben/Klopf/../.ssh/id_ed25519"), inbox));
        assert!(!may_reveal(Path::new("/Users/ben/Klopfer/a.pdf"), inbox));
        assert!(!may_reveal(Path::new("Klopf/a.pdf"), Path::new("Klopf")));
        assert!(!may_reveal(Path::new("/etc/hosts"), inbox));
    }

    #[test]
    fn the_command_on_each_system() {
        let f = Path::new("/Users/ben/Klopf/Erik/for ben/a b.pdf");
        assert_eq!(reveal_command(Desktop::MacOs, f), ("open", vec!["-R".into(), f.display().to_string()]));
        assert_eq!(reveal_command(Desktop::Other, f), ("xdg-open", vec!["/Users/ben/Klopf/Erik/for ben".into()]));
        let d = std::path::Path::new("/Users/ben/Library/klopf/tasks/anna-certs");
        assert_eq!(open_command(Desktop::MacOs, d), ("open", vec![d.display().to_string()]));
        assert_eq!(open_command(Desktop::Other, d), ("xdg-open", vec![d.display().to_string()]));
        let w = Path::new(r"C:\Users\Ben\Klopf\Erik\for ben\a b.pdf");
        assert_eq!(
            reveal_command(Desktop::Windows, w),
            ("explorer", vec![r#"/select,"C:\Users\Ben\Klopf\Erik\for ben\a b.pdf""#.into()])
        );
    }
}
