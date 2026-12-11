//! Notes and files in a conversation (SPEC-UI, U6): the person writes to the contact's
//! person, and a note may point to a file in a folder one side shares with the other.
//!
//! The person's mailbox is no agent: others write to it as the bare contact name, `anna`, and
//! only a contact checked with a PIN may. A note's file is never fetched by itself. Under a
//! note with a file Klopf asks, and fetches it on "Get the file".

use std::{collections::HashMap, sync::Arc};

use axum::{
    Form,
    extract::{Path, Query, State},
    response::Response,
};
use chrono::{DateTime, Local};

use super::{
    conversation::{self, View, klopf_bubble, local, reply, their_bubble, you_bubble},
    html::{Nav, Page, esc, form},
    text,
    ui::{Fields, render, stale, token_ok},
};
use crate::{
    daemon::{Shared, fetches, grants, messages, serve, settings},
    store::{Contact, ContactState, Fetch, FetchState, GrantDirection, GrantState, Message, PERSON},
};

/// The fetch started by "Get the file" under a note: `note_fetch:{message seq}` → fetch seq.
const FETCH_KEY: &str = "note_fetch:";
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

fn incoming(m: &Message) -> bool {
    m.direction.is_in() && m.to_agent == PERSON
}

fn fetch_of(shared: &Shared, m: &Message) -> anyhow::Result<Option<Fetch>> {
    let Some(seq) = shared.store.setting(&format!("{FETCH_KEY}{}", m.seq))?.and_then(|s| s.parse::<i64>().ok()) else {
        return Ok(None);
    };
    shared.store.fetch_by_seq(seq)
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
pub(super) fn history(shared: &Shared, c: &Contact, since: &str) -> anyhow::Result<Vec<NoteItem>> {
    let who = c.display_name();
    let initial = super::side::initial(&who);
    let token = shared.token();
    let back = format!("/contacts/{}", c.device_id);
    let mut out = vec![];
    for m in shared.store.person_notes(&c.device_id, since)? {
        let Some(at) = local(&m.created_at) else { continue };
        let file = m.ref_label.as_deref().zip(m.ref_path.as_deref());
        let mut html = String::new();
        if incoming(&m) {
            let card = file.map(|(label, path)| file_card(file_name(path), &text::in_their_folder(&who, label)));
            let body = format!(r#"<p class="note-text">{}</p>{}"#, esc(&m.text), card.unwrap_or_default());
            html.push_str(&their_bubble(&text::they_wrote(&writer(c, &m)), &body, &initial));
            if file.is_some() {
                if let Some(f) = fetch_of(shared, &m)? {
                    html.push_str(&you_bubble(text::GET_THE_FILE));
                    html.push_str(&fetch_bubble(&f, &who, token, &back));
                } else if later(shared, &m)? {
                    html.push_str(&you_bubble(text::NOT_NOW));
                    html.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&text::file_later(&who))), ""));
                    html.push_str(&format!(
                        r#"<div class="replies">{}</div>"#,
                        reply(&action_url(c, &m, "get"), token, text::GET_THE_FILE, "", &back, &[])
                    ));
                }
            }
        } else {
            let card = file.map(|(label, path)| file_card(file_name(path), &text::in_your_folder(label)));
            let state = match m.state.as_str() {
                "queued" => Some(text::NOTE_ON_THE_WAY.to_owned()),
                "expired" => Some(text::note_expired(&who)),
                "rejected" => Some(text::note_refused(&who, m.error.as_deref().unwrap_or_default())),
                _ => None,
            };
            html.push_str(&format!(
                r#"<div class="bubble bubble--you bubble--note"><p class="note-text">{}</p>{}</div>{}"#,
                esc(&m.text),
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
fn fetch_bubble(f: &Fetch, who: &str, token: &str, back: &str) -> String {
    let name = file_name(&f.path);
    match f.state {
        FetchState::Done => {
            let size = text::bytes(f.size.unwrap_or_default());
            let path = f.local_path.as_deref().unwrap_or_default();
            let inner = format!(
                r#"<h3 class="with-mark">{CHECK_ICON}{here}</h3><p>{checked}</p><p class="code-line"><code>{path}</code></p><div class="replies replies--left">{show}</div>"#,
                here = esc(text::FILE_HERE),
                checked = esc(&text::file_checked(&size)),
                path = esc(&home_short(path)),
                show = reply(&format!("/fetches/{}/reveal", f.seq), token, text::SHOW_IN_FOLDER, "", back, &[]),
            );
            klopf_bubble(&inner, "")
        }
        FetchState::Working if f.tries == 0 => klopf_bubble(&format!("<p>{}</p>", esc(&text::fetching_file(name))), ""),
        _ => klopf_bubble(&format!("<p>{}</p>", esc(&fetches::reason(f, who).unwrap_or_default())), ""),
    }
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
        out.push_str(&klopf_bubble(&format!("<p>{}</p>", esc(&text::file_offer(&writer(c, &m), file_name(path)))), ""));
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
pub(super) fn field(shared: &Shared, c: &Contact, view: &View) -> String {
    let who = c.display_name();
    if !c.verified {
        return format!(
            r#"<p class="note-foot quiet">{} <a href="/contacts/{}/sheet#verify">{}</a></p>"#,
            esc(&text::note_needs_pin(&who)),
            esc(&c.device_id),
            esc(text::CHECK_WITH_PIN)
        );
    }
    if shared.lacks_person(&c.device_id) {
        return format!(r#"<p class="note-foot quiet">{}</p>"#, esc(&text::notes_need_update(&who)));
    }
    let id = esc(&c.device_id);
    let attached = view.attach.as_deref().and_then(|a| a.split_once('/')).map(|(label, path)| {
        format!(
            r#"<input type="hidden" name="file" value="{value}"><span class="note__file">{icon}<span>{name}</span><a class="note__remove" href="/contacts/{id}#note" aria-label="{remove}">×</a></span>"#,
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
        r#"<a class="note__clip" href="/contacts/{id}/attach" aria-label="{clip}" title="{clip}">{CLIP_ICON}</a>{attached}<label class="visually-hidden" for="note-text">{write}</label><textarea class="note__text" id="note-text" name="text" rows="1" maxlength="{max}" placeholder="{write}">{draft}</textarea><button class="pill pill--primary">{send}</button>"#,
        clip = esc(&text::clip_label(&who)),
        attached = attached.unwrap_or_default(),
        write = esc(&text::write_note(&who)),
        max = messages::MAX_TEXT,
        draft = esc(view.draft.as_deref().unwrap_or_default()),
        send = esc(text::NOTE_SEND),
    );
    format!(
        r#"<div class="note" id="note">{notice}{form}<p class="note__hint">{hint}</p></div>"#,
        form =
            form(&format!("/contacts/{id}/note"), shared.token(), &format!(r#"<div class="note__row">{inner}</div>"#)),
        hint = esc(&text::note_hint(&who)),
    )
}

fn contact_for_notes(shared: &Shared, id: &str) -> anyhow::Result<Option<Contact>> {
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
    let again = |notice: String| View {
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
    match messages::send_as_person(shared, &c, &words_or_name, file)? {
        Ok(_) => conversation::page(shared, id, View::default()),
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
    if fetch_of(shared, &m)?.is_some() {
        return conversation::page(shared, id, View::default());
    }
    match action {
        "get" => match fetches::start_for_note(shared, &m)? {
            Ok(f) => shared.store.set_setting(&format!("{FETCH_KEY}{seq}"), &f.seq.to_string())?,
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

/// Opens the file manager at a file. A thread waits for the program, so nothing is left
/// behind once it ends.
pub(super) fn reveal(file: &std::path::Path) {
    let os = if cfg!(target_os = "macos") {
        Desktop::MacOs
    } else if cfg!(windows) {
        Desktop::Windows
    } else {
        Desktop::Other
    };
    let (program, args) = reveal_command(os, file);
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
        let w = Path::new(r"C:\Users\Ben\Klopf\Erik\for ben\a b.pdf");
        assert_eq!(
            reveal_command(Desktop::Windows, w),
            ("explorer", vec![r#"/select,"C:\Users\Ben\Klopf\Erik\for ben\a b.pdf""#.into()])
        );
    }
}

#[derive(serde::Deserialize, Default)]
pub(super) struct AttachQuery {
    share: Option<String>,
    dir: Option<String>,
}

/// The paper clip: the folders this computer shares with the contact, and their files.
pub(super) async fn attach_get(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Query(q): Query<AttachQuery>,
) -> Response {
    render(&shared, attach_page(&shared, &id, &q))
}

fn attach_page(shared: &Shared, id: &str, q: &AttachQuery) -> anyhow::Result<Page> {
    let Some(c) = contact_for_notes(shared, id)?.filter(|c| c.verified) else {
        return conversation::page(shared, id, View::default());
    };
    let who = c.display_name();
    let back = format!("/contacts/{}", c.device_id);
    let shares: Vec<_> = shared
        .store
        .grants(GrantDirection::Given, Some(&c.device_id))?
        .into_iter()
        .filter(|g| g.state == GrantState::Active && grants::listed(g))
        .collect();
    // A name two own agents share under cannot be pointed to: the other side could fetch from
    // the wrong folder. It is named once, with the way out.
    let mut same: Vec<String> = shares
        .iter()
        .filter(|g| shares.iter().filter(|o| o.label == g.label).count() > 1)
        .map(|g| g.label.clone())
        .collect();
    same.sort();
    same.dedup();
    let shares: Vec<_> = shares.into_iter().filter(|g| !same.contains(&g.label)).collect();
    let mut list = String::new();
    for label in &same {
        list.push_str(&format!(r#"<p class="quiet">{}</p>"#, esc(&text::point_same_name(label))));
    }
    match q.share.as_deref().and_then(|s| shares.iter().find(|g| g.id == s)) {
        None if shares.is_empty() && !same.is_empty() => {}
        None if shares.is_empty() => list.push_str(&format!(
            r#"<p>{}</p><p><a class="pill" href="/contacts/{}/share">{}</a></p>"#,
            esc(&text::point_nothing(&who)),
            esc(&c.device_id),
            esc(text::SHARE_A_FOLDER)
        )),
        None => {
            list.push_str(r#"<ul class="pick">"#);
            for g in &shares {
                list.push_str(&format!(
                    r#"<li><a class="pick__row" href="/contacts/{}/attach?share={}"><span class="pick__icon" aria-hidden="true">📁</span><span>{}</span></a></li>"#,
                    esc(&c.device_id),
                    esc(&g.id),
                    esc(&g.label)
                ));
            }
            list.push_str("</ul>");
        }
        Some(g) => {
            let dir = q.dir.as_deref().unwrap_or_default().trim_matches('/').to_owned();
            let rules = serve::Rules::new(g.exceptions.as_deref().unwrap_or_default());
            let found = g
                .path
                .as_deref()
                .and_then(|root| serve::resolve(std::path::Path::new(root), &dir, &rules, serve::Want::Dir));
            let segs: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
            let here = format!("/contacts/{}/attach?share={}", c.device_id, g.id);
            list.push_str(&format!(
                r#"<h2 class="pick__where">{}</h2><ul class="pick">"#,
                esc(&if dir.is_empty() { g.label.clone() } else { format!("{} / {}", g.label, segs.join(" / ")) })
            ));
            if !segs.is_empty() {
                let up = segs[..segs.len() - 1].join("/");
                list.push_str(&format!(
                    r#"<li><a class="pick__row" href="{}&amp;dir={}">{}</a></li>"#,
                    esc(&here),
                    esc(&up),
                    esc(text::POINT_UP)
                ));
            }
            let entries = match found {
                Some(serve::Found::Dir(d)) => serve::page(&d, &segs, &rules, None, usize::MAX).0,
                _ => vec![],
            };
            if entries.is_empty() {
                list.push_str(&format!(r#"<li class="quiet">{}</li>"#, esc(text::POINT_EMPTY)));
            }
            for e in entries {
                let path = if dir.is_empty() { e.name.clone() } else { format!("{dir}/{}", e.name) };
                if e.kind == crate::proto::msg::EntryKind::Dir {
                    list.push_str(&format!(
                        r#"<li><a class="pick__row" href="{}&amp;dir={}"><span class="pick__icon" aria-hidden="true">📁</span><span>{}</span></a></li>"#,
                        esc(&here),
                        esc(&path),
                        esc(&e.name)
                    ));
                } else {
                    let asks = if e.ask {
                        format!(r#" <span class="quiet">· {}</span>"#, esc(text::POINT_ASKS))
                    } else {
                        String::new()
                    };
                    list.push_str(&format!(
                        r##"<li><a class="pick__row" href="{back}?attach={value}#note">{FILE_ICON}<span>{name}{asks}<br><span class="quiet">{size}</span></span><span class="pick__go">{point}</span></a></li>"##,
                        back = esc(&back),
                        value = esc(&urlencode(&format!("{}/{path}", g.label))),
                        name = esc(&e.name),
                        size = esc(&text::bytes(e.size.unwrap_or_default())),
                        point = esc(text::POINT_TO),
                    ));
                }
            }
            list.push_str("</ul>");
        }
    }
    let body = format!(
        r#"<p class="back"><a href="{back}">{back_label}</a></p><h1>{title}</h1><p class="quiet">{intro}</p>{list}"#,
        back = esc(&back),
        back_label = esc(&text::back_to_conversation(&who)),
        title = esc(&text::point_title(&who)),
        intro = esc(&text::point_intro(&who)),
    );
    Ok(Page { nav: Nav::None, kind: "attach", url: format!("{back}/attach"), live: false, side: true, body })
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
