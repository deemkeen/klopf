//! The web UI for fetched and served files (SPEC-STAGE2, "Contact page" and "Activity"):
//! the section "Files from Anna" with its type switches, and the file rows of Activity.
//!
//! Names, labels and paths in these rows come from another device or name its files: every
//! one is escaped.

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

use super::{
    html::{Nav, Page, direction, esc, switch},
    receipts::{Found, find_receipt},
    text,
    ui::render,
};
use crate::{
    daemon::{Shared, fetches, inbox, messages::contact_handle, settings, typecheck::Group},
    proto::{
        msg::ReceiptBody,
        receipt::{self, Export},
        signed::Context,
    },
    store::{Contact, Event, Fetch, FetchState, Receipt, ReceiptDirection, keys},
};

// ---------- contact page ----------

/// The switch labels of the three groups. Documents and Text are one switch.
fn group_label(g: Group) -> &'static str {
    match g {
        Group::Documents => text::TYPES_DOCUMENTS,
        Group::Images => text::TYPES_IMAGES,
        Group::Code => text::TYPES_CODE,
    }
}

/// The folder of a contact in the inbox: the stored name, or the one the first fetch will fix.
pub fn contact_folder(shared: &Shared, c: &Contact) -> anyhow::Result<String> {
    Ok(match shared.store.inbox_name(&c.device_id)? {
        Some(n) => n,
        None => inbox::contact_folder_name(&c.display_name(), &c.device_id),
    })
}

fn mb(bytes: u64) -> u64 {
    bytes.div_ceil(1024 * 1024)
}

/// "Files from Anna": where they are, how much of the quota they use, and the type switches.
pub fn files_section(shared: &Shared, c: &Contact, saved: Option<&str>) -> anyhow::Result<String> {
    let token = shared.token();
    let name = c.display_name();
    let inbox_dir = settings::inbox_dir(&shared.store);
    let folder_name = contact_folder(shared, c)?;
    let folder = inbox_dir.join(&folder_name).to_string_lossy().into_owned();
    let used = mb(inbox::usage(&inbox_dir, &folder_name));
    let quota = fetches::quota_bytes(shared) / (1024 * 1024);
    let types = shared.store.contact_types(&c.device_id)?;
    let mut switches = String::from(r#"<ul class="switches">"#);
    for g in Group::ALL {
        switches.push_str(&format!(
            "<li>{}</li>",
            switch(
                &format!("/contacts/{}/types", c.device_id),
                token,
                &[("group", g.as_str())],
                group_label(g),
                types.iter().any(|t| t == g.as_str()),
                false,
                saved == Some(g.as_str()),
            )
        ));
    }
    switches.push_str("</ul>");
    Ok(format!(
        r#"<section class="card" id="files-from"><h2>{title}</h2>
<p>{lead} <code>{folder}</code>. {used} <button type="button" class="small secondary" data-copy="{folder}" data-copied="{copied}" aria-label="{copy}: {folder}">{copy}</button></p>
{switches}</section>"#,
        title = esc(&text::files_from_title(&name)),
        lead = esc(&text::files_are_in(&name)),
        folder = esc(&folder),
        used = esc(&text::used_of(used, quota)),
        copy = esc(text::COPY),
        copied = esc(text::COPIED),
    ))
}

/// Turns one group on or off for a contact. Returns false for an unknown group.
pub fn set_type(shared: &Shared, c: &Contact, group: &str, on: bool) -> anyhow::Result<bool> {
    let Some(g) = Group::parse(group) else { return Ok(false) };
    let now: Vec<String> = shared.store.contact_types(&c.device_id)?;
    let kept: Vec<&str> = Group::ALL
        .into_iter()
        .filter(|x| if *x == g { on } else { now.iter().any(|t| t == x.as_str()) })
        .map(Group::as_str)
        .collect();
    shared.store.set_contact_types(&c.device_id, &kept)?;
    shared.bump();
    Ok(true)
}

// ---------- activity ----------

/// What Activity shows: `messages`, `files` or `all`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    All,
    Messages,
    Files,
}

impl Show {
    pub fn parse(s: Option<&str>) -> Show {
        match s {
            Some("messages") => Show::Messages,
            Some("files") => Show::Files,
            _ => Show::All,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Show::All => "all",
            Show::Messages => "messages",
            Show::Files => "files",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Show::All => text::SHOW_EVERYTHING,
            Show::Messages => text::SHOW_MESSAGES,
            Show::Files => text::SHOW_FILES,
        }
    }

    pub fn messages(self) -> bool {
        self != Show::Files
    }

    pub fn files(self) -> bool {
        self != Show::Messages
    }
}

/// One file row: an own fetch, a read served to a contact, or a list or a refusal.
pub enum FileItem {
    Fetch(Fetch),
    Served(Box<(Receipt, ReceiptBody)>),
    Event(Event),
}

impl FileItem {
    pub fn at(&self) -> &str {
        match self {
            FileItem::Fetch(f) => &f.created_at,
            FileItem::Served(s) => &s.0.created_at,
            FileItem::Event(e) => &e.at,
        }
    }
}

/// The newest file rows, at most `limit` of each kind, for an own agent and a contact if given.
pub fn file_items(
    shared: &Shared,
    agent: Option<&str>,
    contact: Option<&str>,
    limit: u32,
) -> anyhow::Result<Vec<FileItem>> {
    let own = shared.id();
    let fits = |a: &str| agent.is_none_or(|x| x == a);
    let mut items: Vec<FileItem> =
        shared.store.fetches(contact, limit)?.into_iter().filter(|f| fits(&f.own_agent)).map(FileItem::Fetch).collect();
    for r in shared.store.receipts(ReceiptDirection::Issued, contact, limit)? {
        if let Some(body) = r.signed.open_as::<ReceiptBody>(&own, Context::Receipt)
            && fits(&body.to)
        {
            items.push(FileItem::Served(Box::new((r, body))));
        }
    }
    items.extend(shared.store.events(contact, limit)?.into_iter().filter(|e| fits(&e.own_agent)).map(FileItem::Event));
    Ok(items)
}

/// The words of a file row, from one read of the contacts.
pub struct FileWords {
    pub contacts: Vec<Contact>,
}

impl FileWords {
    fn name(&self, device_id: &str) -> String {
        self.contacts
            .iter()
            .find(|c| c.device_id == device_id)
            .map(Contact::display_name)
            .unwrap_or_else(|| super::html::short(device_id).to_owned())
    }

    fn handle(&self, device_id: &str, agent: &str) -> String {
        crate::daemon::messages::address(&contact_handle(&self.contacts, device_id), agent)
    }

    /// The row as HTML: the sentence, the label and its class, and a reason or a counter. A
    /// fetched or served file links to its receipt.
    pub fn row(&self, shared: &Shared, item: &FileItem, ago: &str) -> anyhow::Result<String> {
        let receipt = match item {
            FileItem::Fetch(f) if f.state == FetchState::Done => {
                shared.store.received_receipt_for(&f.contact, f.wire_id())?.map(|r| r.id)
            }
            FileItem::Served(served) => Some(served.0.id.clone()),
            _ => None,
        };
        let (incoming, sentence, label, class, below) = match item {
            FileItem::Fetch(f) => {
                let grant = shared.store.received_grant(&f.contact, &f.grant_id)?;
                let (peer, share) = grant.map(|g| (g.peer_agent, g.label)).unwrap_or_default();
                let file = f.path.rsplit('/').next().unwrap_or(&f.path);
                let sentence = text::fetched_sentence(&f.own_agent, file, &self.handle(&f.contact, &peer), &share);
                let name = self.name(&f.contact);
                let (label, class, below) = match f.state {
                    FetchState::Done => (text::FETCHED.to_owned(), "done", None),
                    FetchState::Working => (text::waiting_offline(&name), "waiting", None),
                    FetchState::NeedsApproval => (text::waiting_for_ok(&name), "waiting", None),
                    FetchState::Expired => (text::GAVE_UP.to_owned(), "bad", None),
                    FetchState::Rejected => (text::NOT_FETCHED.to_owned(), "bad", fetches::reason(f, &name)),
                };
                (true, sentence, label, class, below)
            }
            FileItem::Served(served) => {
                let (r, body) = &**served;
                let file = body.path.rsplit('/').next().unwrap_or(&body.path);
                let place = text::folder_or_gone(&body.label);
                let sentence = text::served_sentence(&self.handle(&r.contact, &body.from), file, place);
                let (label, class) = if r.ack.is_some() {
                    (text::CONFIRMED.to_owned(), "done")
                } else {
                    (text::DELIVERED_NOT_CONFIRMED.to_owned(), "waiting")
                };
                (false, sentence, label, class, None)
            }
            FileItem::Event(e) => {
                let label = e
                    .grant_id
                    .as_deref()
                    .and_then(|g| shared.store.given_grant(g).ok().flatten())
                    .map(|g| g.label)
                    .unwrap_or_default();
                let label = text::folder_or_gone(&label).to_owned();
                let who = self.handle(&e.contact, &e.peer_agent);
                let counter = (e.count > 1).then(|| text::times(e.count));
                if e.kind == "list" {
                    let place = match e.path.as_deref().filter(|p| !p.is_empty()) {
                        Some(p) => format!("{label}/{p}"),
                        None => label,
                    };
                    (true, text::listed_sentence(&who, &place), counter.unwrap_or_default(), "waiting", None)
                } else {
                    let reason = text::refusal_reason(e.code.as_deref().unwrap_or_default());
                    (true, text::refused_sentence(&who, &label), reason, "bad", counter)
                }
            }
        };
        let label = if label.is_empty() {
            String::new()
        } else {
            format!(r#"<span class="state {class}">{}</span>"#, esc(&label))
        };
        let below = below.map(|r| format!(r#"<p class="reason">{}</p>"#, esc(&r))).unwrap_or_default();
        let inner = format!(
            r#"{dir}<span class="rowtext"><span class="line"><strong>{sentence}</strong></span><span class="line muted small">{ago}</span></span>"#,
            dir = direction(incoming),
            sentence = esc(&sentence),
            ago = esc(ago),
        );
        let inner = match receipt {
            Some(id) => format!(r#"<a class="rowlink" href="/receipts/{}">{inner}</a>"#, esc(&id)),
            None => inner,
        };
        Ok(format!(r#"<li class="row file">{inner}{label}{below}</li>"#))
    }
}

// ---------- receipts ----------

/// The name of the person whose computer has this device ID: our own, or a contact's.
fn computer_of(shared: &Shared, contacts: &[Contact], device_id: &str) -> anyhow::Result<String> {
    if device_id == shared.id().to_string() {
        return Ok(shared.store.setting(keys::NAME)?.unwrap_or_default());
    }
    Ok(contacts
        .iter()
        .find(|c| c.device_id == device_id)
        .map(Contact::display_name)
        .unwrap_or_else(|| super::html::short(device_id).to_owned()))
}

/// The detail page of a file row: the receipt, with Export.
pub async fn receipt_page(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    render(&shared, receipt_page_for(&shared, &id))
}

fn receipt_page_for(shared: &Shared, id: &str) -> anyhow::Result<Page> {
    let rev = shared.rev();
    let back = format!(r#"<p class="back"><a href="/activity?show=files">{}</a></p>"#, esc(text::BACK_TO_ACTIVITY));
    let page = |body: String| Page {
        nav: Nav::Activity,
        kind: "receipt",
        url: format!("/receipts/{id}"),
        live: Some(rev),
        side: true,
        body,
    };
    let found = match find_receipt(shared, id)? {
        Found::One(r) => *r,
        Found::None | Found::Several => {
            return Ok(page(format!(r#"<section class="card"><p>{}</p>{back}</section>"#, esc(text::RECEIPT_GONE))));
        }
    };
    let Ok(checked) = receipt::check(&Export::new(&found.signed, found.ack.as_deref())) else {
        return Ok(page(format!(r#"<section class="card"><p>{}</p>{back}</section>"#, esc(text::RECEIPT_GONE))));
    };
    let b = &checked.body;
    let contacts = shared.store.contacts()?;
    let server = computer_of(shared, &contacts, &b.server)?;
    let client = computer_of(shared, &contacts, &b.client)?;
    let file = b.path.rsplit('/').next().unwrap_or(&b.path);
    let sentence = match found.direction {
        ReceiptDirection::Issued => {
            text::served_sentence(&format!("{}/{}", contact_handle(&contacts, &found.contact), b.from), file, &b.label)
        }
        ReceiptDirection::Received => text::fetched_sentence(
            &b.from,
            file,
            &format!("{}/{}", contact_handle(&contacts, &found.contact), b.to),
            &b.label,
        ),
    };
    let fields = [
        (text::FIELD_FILE, format!("<code>{}/{}</code>", esc(&b.label), esc(&b.path))),
        (text::FIELD_SIZE, esc(&text::bytes(b.size))),
        (text::FIELD_CHECKSUM, format!("<code>{}</code>", esc(&b.sha256))),
        (text::FIELD_TIME, esc(&super::ui::when(&b.at))),
        (text::FIELD_RECEIPT_ID, format!("<code>{}</code>", esc(&found.id))),
    ];
    let fields: String = fields.iter().map(|(k, v)| format!("<dt>{}</dt><dd>{v}</dd>", esc(k))).collect();
    let confirmed = if checked.acknowledged {
        format!(r#"<p><span class="state done">{}</span></p>"#, esc(&text::confirmed_by(&client)))
    } else {
        format!(r#"<p><span class="state waiting">{}</span></p>"#, esc(text::DELIVERED_NOT_CONFIRMED))
    };
    Ok(page(format!(
        r#"<section class="card" id="receipt"><h2>{title}</h2>
<p><strong>{sentence}</strong></p>
<dl class="fields">{fields}</dl>
<p><span class="state done">{signed}</span></p>
{confirmed}
<p><a class="button" href="/receipts/{id}/export" download>{export}</a></p>
{back}</section>"#,
        title = esc(text::RECEIPT_TITLE),
        sentence = esc(&sentence),
        signed = esc(&text::signed_by(&server)),
        id = esc(&found.id),
        export = esc(text::EXPORT),
    )))
}

/// The file name of an exported receipt.
pub fn export_name(id: &str) -> String {
    format!("klopf-receipt-{}.json", &id[..16.min(id.len())])
}

/// Export: `{ "body", "sig", "ack" }` as a file to download.
pub async fn receipt_export(State(shared): State<Arc<Shared>>, Path(id): Path<String>) -> Response {
    match find_receipt(&shared, &id) {
        Ok(Found::One(r)) => {
            let export = Export::new(&r.signed, r.ack.as_deref());
            let body = serde_json::to_string_pretty(&export).unwrap_or_default() + "\n";
            let disposition = format!("attachment; filename=\"{}\"", export_name(&r.id));
            ([(header::CONTENT_TYPE, "application/json".to_owned()), (header::CONTENT_DISPOSITION, disposition)], body)
                .into_response()
        }
        Ok(_) => (StatusCode::NOT_FOUND, text::RECEIPT_GONE).into_response(),
        Err(e) => {
            tracing::error!("export: {e:#}");
            (StatusCode::INTERNAL_SERVER_ERROR, text::INTERNAL).into_response()
        }
    }
}
