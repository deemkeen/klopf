//! The web UI for fetched and served files (SPEC-STAGE2, "Contact page" and "Activity"):
//! the section "Files from Anna" with its type switches, and the file rows of Activity.
//!
//! Names, labels and paths in these rows come from another device or name its files: every
//! one is escaped.

use super::{
    html::{direction, esc, switch},
    text,
};
use crate::{
    daemon::{Shared, fetches, inbox, messages::contact_handle, settings, typecheck::Group},
    proto::{msg::ReceiptBody, signed::Context},
    store::{Contact, Event, Fetch, FetchState, Receipt, ReceiptDirection},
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
        format!("{}/{agent}", contact_handle(&self.contacts, device_id))
    }

    /// The row as HTML: the sentence, the label and its class, and a reason or a counter.
    pub fn row(&self, shared: &Shared, item: &FileItem, ago: &str) -> anyhow::Result<String> {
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
                let sentence = text::served_sentence(&self.handle(&r.contact, &body.from), file, &body.label);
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
        Ok(format!(
            r#"<li class="row file">{dir}<span class="rowtext"><span class="line"><strong>{sentence}</strong></span><span class="line muted small">{ago}</span></span>{label}{below}</li>"#,
            dir = direction(incoming),
            sentence = esc(&sentence),
            ago = esc(ago),
        ))
    }
}
