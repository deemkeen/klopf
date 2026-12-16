//! Shared folders in the web UI: the page "Share a folder" with its folder picker, and the two
//! folder sections of the contact page.
//!
//! The share page is one form. Every button posts it with all its fields, and the answer is the
//! page again, so the picker works without the script: Choose, a sub-folder, Up and "Use this
//! folder" are buttons named `op`.

use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{
    Form,
    extract::{Path, Query, State},
    response::Response,
};
use serde::Deserialize;

use super::{
    html::{Nav, Page, button_form, esc, feedback, form as html_form},
    text,
    ui::{ContactView, Fields, contact_page, date, render, stale, token_ok},
};
use crate::{
    daemon::{
        Shared, agents,
        grants::{self, ChangeGrant, CreateGrant, GrantError, Protected, Pulled, Summary, Until},
    },
    proto::{feature, grant::ALL_AGENTS, link::parse_device_id},
    store::{
        Contact, ContactState, Exception, ExceptionMode, Grant, GrantDirection, GrantState, MAX_EXCEPTIONS,
        valid_agent_name,
    },
};

/// How long the page waits for the list of the contact's agents when Klopf knows none. Over
/// the network the answer often takes longer; then the script fills it in.
const PEER_AGENTS_WAIT: Duration = Duration::from_millis(300);

// ---------- the contact page ----------

/// "Folders you share with Anna": active grants, and ended ones for 30 days.
pub(super) fn given_section(
    shared: &Shared,
    c: &Contact,
    answer: Option<&(String, bool)>,
    ask_end: Option<&str>,
) -> anyhow::Result<String> {
    let token = shared.token();
    let name = c.display_name();
    let list: Vec<Grant> =
        shared.store.grants(GrantDirection::Given, Some(&c.device_id))?.into_iter().filter(grants::listed).collect();
    let mut rows = String::new();
    for g in &list {
        let folder = g.path.as_deref().unwrap_or_default();
        let change_href = format!("/contacts/{}/share?grant={}", c.device_id, g.id);
        let (details, buttons) = if g.state == GrantState::Active {
            let mut details = vec![
                text::through_for(&g.own_agent, &g.peer_agent, &name),
                text::until(g.expires_at.as_deref().map(date).as_deref()),
            ];
            let n = g.exceptions.as_ref().map_or(0, Vec::len);
            if n > 0 {
                details.push(text::exceptions_count(n));
            }
            let buttons = format!(
                r#"<a class="button secondary small" href="{href}">{change}</a>{end}"#,
                href = esc(&change_href),
                change = esc(text::CHANGE),
                end = button_form(
                    &format!("/contacts/{}/end-share", c.device_id),
                    token,
                    text::END_NOW,
                    "secondary small",
                    &[("grant", &g.id), ("step", "ask")]
                ),
            );
            (details.join(", "), buttons)
        } else {
            let ended = text::ended_on(&g.ended_at.as_deref().map(date).unwrap_or_default());
            let buttons = format!(
                r#"<a class="button secondary small" href="{}">{}</a>"#,
                esc(&change_href),
                esc(text::SHARE_AGAIN)
            );
            (ended, buttons)
        };
        let ask = if ask_end == Some(g.id.as_str()) && g.state == GrantState::Active {
            format!(
                r#"<div class="ask" role="alert"><p>{q}</p><div class="actions">{yes} <a class="button secondary" href="/contacts/{id}">{cancel}</a></div></div>"#,
                q = esc(&text::ask_end_share(&g.label, &name)),
                yes = button_form(
                    &format!("/contacts/{}/end-share", c.device_id),
                    token,
                    text::END_NOW,
                    "danger",
                    &[("grant", &g.id), ("step", "do")]
                ),
                id = esc(&c.device_id),
                cancel = esc(text::CANCEL),
            )
        } else {
            String::new()
        };
        rows.push_str(&format!(
            r#"<li class="row share-row{ended}"><div class="grow"><strong>{label}</strong><br><span class="muted path">{folder}</span><br><span>{details}</span></div><div class="actions">{buttons}</div>{ask}</li>"#,
            ended = if g.state == GrantState::Active { "" } else { " ended" },
            label = esc(&g.label),
            folder = esc(folder),
            details = esc(&details),
        ));
    }
    let list_html = if list.is_empty() {
        format!(r#"<p class="hint">{}</p>"#, esc(&text::shares_none(&name)))
    } else {
        format!(r#"<ul class="rows">{rows}</ul>"#)
    };
    Ok(format!(
        r#"<section class="card" id="shares-given"><h2>{title}</h2>
{answer}{list_html}
<p class="actions"><a class="button" href="/contacts/{id}/folders?mode=share">{share}</a></p>
</section>"#,
        title = esc(&text::shares_title(&name)),
        answer = answer.map(|(m, ok)| feedback(m, *ok)).unwrap_or_default(),
        id = esc(&c.device_id),
        share = esc(text::SHARE_A_FOLDER),
    ))
}

/// "Folders Anna shares with you": the active received grants.
pub(super) fn received_section(shared: &Shared, c: &Contact, pulled: Option<Pulled>) -> anyhow::Result<String> {
    let token = shared.token();
    let name = c.display_name();
    let list: Vec<Grant> = shared
        .store
        .grants(GrantDirection::Received, Some(&c.device_id))?
        .into_iter()
        .filter(|g| g.state == GrantState::Active)
        .collect();
    let needs_update = pulled == Some(Pulled::NeedsUpdate)
        || parse_device_id(&c.device_id)
            .and_then(|d| shared.peer_features(d))
            .is_some_and(|f| !f.contains(&feature::GRANTS));
    let note = if needs_update {
        format!(r#"<p class="hint">{}</p>"#, esc(&text::needs_update(&name)))
    } else if pulled == Some(Pulled::Unreachable) {
        feedback(&text::not_reachable(&name), false)
    } else {
        String::new()
    };
    let rows: String = list
        .iter()
        .map(|g| {
            let until = text::until(g.expires_at.as_deref().map(date).as_deref());
            let from = if g.peer_agent == crate::store::PERSON { name.clone() } else { g.peer_agent.clone() };
            let line = text::received_share(&g.label, &from, &g.own_agent, &until);
            let asks = if g.asks_first {
                format!(r#"<br><span class="muted">{}</span>"#, esc(&text::needs_ok(&name)))
            } else {
                String::new()
            };
            format!(r#"<li class="row"><div class="grow">{}{asks}</div></li>"#, esc(&line))
        })
        .collect();
    let list_html = if list.is_empty() {
        format!(
            r#"<p class="hint">{}</p><p><a class="button secondary" href="/contacts/{}/ask">{}</a></p>"#,
            esc(&text::shared_by_none(&name)),
            esc(&c.device_id),
            esc(text::ASK_FOR_FOLDER),
        )
    } else {
        format!(r#"<ul class="rows">{rows}</ul>"#)
    };
    Ok(format!(
        r#"<section class="card" id="shares-received"><h2>{title}</h2>
{list_html}{note}
{refresh}
</section>"#,
        title = esc(&text::shared_by_title(&name)),
        refresh = button_form(
            &format!("/contacts/{}/refresh-shares", c.device_id),
            token,
            text::REFRESH,
            "secondary small",
            &[]
        ),
    ))
}

// ---------- the share page: its state ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picking {
    Folder,
    Exception,
}

/// Everything the share page holds. It travels in the form, so the server keeps no state.
#[derive(Debug, Clone)]
struct ShareForm {
    /// Change mode: the grant being changed.
    grant: Option<Grant>,
    folder: String,
    label: String,
    /// The label was filled in from the folder's name, so a new folder fills it in again.
    label_auto: bool,
    agent: String,
    to: String,
    /// `30`, `7`, `90`, `date` or `none`.
    until: String,
    date: String,
    exceptions: Vec<Exception>,
    /// The picker, open at this folder.
    browse: Option<String>,
    picking: Picking,
    /// The contact's agents, once known. `None` while Klopf is asking: the script fills in
    /// the list.
    peer_agents: Option<Vec<String>>,
    /// When the script fills in the list, it chooses the first agent, as the page would have.
    pick_first: bool,
    /// "Ask Anna for a folder in return".
    ask_in_return: bool,
}

/// What a render shows besides the fields.
#[derive(Debug, Default)]
struct Notes {
    folder: Option<String>,
    label: Option<String>,
    through: Option<String>,
    to: Option<String>,
    until: Option<String>,
    exceptions: Option<String>,
    general: Option<String>,
    picker: Option<String>,
}

impl Notes {
    fn put(&mut self, e: &GrantError) {
        let m = Some(e.to_string());
        match e {
            GrantError::Forbidden(_) => self.folder = m,
            GrantError::BadLabel | GrantError::LabelTaken | GrantError::LabelOfKlopf => self.label = m,
            GrantError::NoSuchAgent | GrantError::ChooseAgent | GrantError::IsApp(_) => self.through = m,
            GrantError::BadPeerAgent => self.to = m,
            GrantError::BadDate | GrantError::DatePassed => self.until = m,
            GrantError::BadPath | GrantError::TooManyExceptions => self.exceptions = m,
            _ => self.general = m,
        }
    }
}

/// A label from a folder's name: lowercase, other characters as dashes, at most 32.
pub fn label_from(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.chars().take(32).collect();
    let out = out.trim_end_matches('-').to_owned();
    if out.is_empty() { "folder".into() } else { out }
}

/// A folder name as typed, or made to fit: "My folder" becomes `my-folder`.
pub fn fitting_label(typed: String) -> String {
    let typed = typed.trim().to_owned();
    let fits = typed.is_empty() || crate::proto::grant::valid_label(&typed);
    if fits || !typed.chars().any(|c| c.is_ascii_alphanumeric()) { typed } else { label_from(&typed) }
}

fn folder_name(path: &str) -> String {
    FsPath::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The path of `inside` relative to `folder`, with `/` between segments.
fn relative(folder: &str, inside: &str) -> Option<String> {
    let rel = PathBuf::from(inside).strip_prefix(folder).ok()?.to_path_buf();
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

impl ShareForm {
    /// A new form, or one for changing `grant`.
    fn fresh(_shared: &Shared, grant: Option<Grant>) -> anyhow::Result<ShareForm> {
        let mut f = ShareForm {
            grant: None,
            folder: String::new(),
            label: String::new(),
            label_auto: true,
            // The person shares, unless one of the own agents is picked.
            agent: crate::store::PERSON.to_owned(),
            to: ALL_AGENTS.into(),
            until: "30".into(),
            date: String::new(),
            exceptions: vec![],
            browse: None,
            picking: Picking::Folder,
            peer_agents: None,
            pick_first: false,
            ask_in_return: false,
        };
        if let Some(g) = grant {
            f.exceptions = g.exceptions.clone().unwrap_or_default();
            match (&g.expires_at, g.state) {
                (Some(t), GrantState::Active) => {
                    f.until = "date".into();
                    f.date = chrono::DateTime::parse_from_rfc3339(t)
                        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
                        .unwrap_or_default();
                }
                (None, GrantState::Active) => f.until = "none".into(),
                _ => {}
            }
            f.fill_from(&g);
            f.grant = Some(g);
        }
        Ok(f)
    }

    fn fill_from(&mut self, g: &Grant) {
        self.folder = g.path.clone().unwrap_or_default();
        self.label = g.label.clone();
        self.label_auto = false;
        self.agent = g.own_agent.clone();
        self.to = g.peer_agent.clone();
    }

    fn parse(shared: &Shared, f: &HashMap<String, String>) -> anyhow::Result<ShareForm> {
        let get = |k: &str| f.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
        let grant = match f.get("grant").filter(|g| !g.is_empty()) {
            Some(id) => shared.store.given_grant(id)?,
            None => None,
        };
        let mut exceptions = vec![];
        for i in 0..MAX_EXCEPTIONS + 1 {
            let Some(path) = f.get(&format!("ex_path_{i}")) else { break };
            let mode = if f.get(&format!("ex_mode_{i}")).map(String::as_str) == Some("hide") {
                ExceptionMode::Hide
            } else {
                ExceptionMode::Ask
            };
            exceptions.push(Exception { path: path.clone(), mode });
        }
        let peer_agents = match f.get("peer_agents") {
            Some(list) if f.get("peer_reach").map(String::as_str) != Some("0") => {
                Some(list.split(',').filter(|a| valid_agent_name(a)).map(str::to_owned).collect::<Vec<_>>())
            }
            _ => None,
        };
        let mut form = ShareForm {
            grant: None,
            folder: get("folder"),
            label: fitting_label(get("label")),
            label_auto: get("label_auto") == "1",
            agent: get("agent"),
            to: get("to"),
            until: get("until"),
            date: get("date"),
            exceptions,
            browse: Some(get("browse")).filter(|b| !b.is_empty()),
            picking: if get("picking") == "exception" { Picking::Exception } else { Picking::Folder },
            peer_agents,
            pick_first: false,
            ask_in_return: f.contains_key("ask_in_return"),
        };
        if let Some(g) = grant {
            form.fill_from(&g);
            form.grant = Some(g);
        }
        Ok(form)
    }

    fn until(&self) -> Result<Until, GrantError> {
        match self.until.as_str() {
            "7" => Ok(Until::Days(7)),
            "90" => Ok(Until::Days(90)),
            "date" => grants::parse_until(Some(&self.date)).and_then(|u| match u {
                Until::NoEnd => Err(GrantError::BadDate),
                u => Ok(u),
            }),
            "none" => Ok(Until::NoEnd),
            _ => Ok(Until::Days(grants::DEFAULT_DAYS)),
        }
    }

    /// The folder the exception picker stays inside: the canonical shared folder.
    fn root(&self) -> Option<String> {
        std::fs::canonicalize(&self.folder).ok().and_then(|p| p.to_str().map(str::to_owned))
    }

    fn add_exception(&mut self, path: String) {
        self.exceptions.retain(|e| e.path != path);
        self.exceptions.push(Exception { path, mode: ExceptionMode::Ask });
    }
}

// ---------- the share page: handlers ----------

#[derive(Debug, Deserialize)]
pub(super) struct ShareQuery {
    grant: Option<String>,
    /// The full form instead of the three questions: no end date, hidden files.
    advanced: Option<String>,
    /// From an incoming ask: the own agent asked, and the contact's agent that asked.
    agent: Option<String>,
    to: Option<String>,
    /// The folder already chosen in the folders window.
    folder: Option<String>,
    /// `folders`: back to the folders window after "Share".
    back: Option<String>,
}

/// The contact for the share page, if it is linked.
fn linked(shared: &Shared, id: &str) -> anyhow::Result<Option<Contact>> {
    Ok(shared.store.contact(id)?.filter(|c| c.state == ContactState::Accepted))
}

pub(super) async fn share_get(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    Query(q): Query<ShareQuery>,
) -> Response {
    let page = async {
        let Some(c) = linked(&shared, &id)? else {
            return contact_page(&shared, &id, ContactView::default());
        };
        let grant = match q.grant.as_deref() {
            Some(g) => shared.store.given_grant(g)?.filter(|g| g.contact == c.device_id),
            None => None,
        };
        // A new share is three questions; changing one, or "More choices", is the full form.
        if grant.is_none() && q.advanced.is_none() {
            let agent =
                q.agent.filter(|a| shared.store.agents_without_apps().is_ok_and(|l| l.iter().any(|x| &x.name == a)));
            let mut guide = super::share_guide::Guide::fresh(agent, q.to);
            guide.back_to_folders = q.back.as_deref() == Some("folders");
            return super::share_guide::page(&shared, &c, &guide);
        }
        let mut form = ShareForm::fresh(&shared, grant)?;
        ask_peer_agents(&shared, &c, &mut form).await;
        // The narrowest choice first: the first agent the contact shows, else all of them.
        if form.grant.is_none() {
            match form.peer_agents.as_ref().map(|l| l.first()) {
                Some(Some(first)) => form.to = first.clone(),
                Some(None) => {}
                None => form.pick_first = true,
            }
        }
        if let (None, Some(folder)) = (&form.grant, q.folder.filter(|f| FsPath::new(f).is_dir())) {
            form.label = label_from(FsPath::new(&folder).file_name().and_then(|n| n.to_str()).unwrap_or_default());
            form.folder = folder;
        }
        // "Share a folder" on an incoming ask: through the agent asked, for the one that asked.
        if form.grant.is_none() {
            if let Some(a) =
                q.agent.filter(|a| shared.store.agents_without_apps().is_ok_and(|l| l.iter().any(|x| &x.name == a)))
            {
                form.agent = a;
            }
            if let Some(t) = q.to.filter(|t| valid_agent_name(t)) {
                form.to = t;
                form.pick_first = false;
            }
        }
        share_page(&shared, &c, &form, Notes::default()).await
    }
    .await;
    render(&shared, page)
}

pub(super) async fn share_post(State(shared): State<Arc<Shared>>, Path(id): Path<String>, Form(f): Fields) -> Response {
    if !token_ok(&shared, &f) {
        return stale();
    }
    let page = async {
        let Some(c) = linked(&shared, &id)? else {
            return contact_page(&shared, &id, ContactView::default());
        };
        if f.contains_key("guide") {
            return match super::share_guide::step(&shared, &c, &f)? {
                Ok(page) => Ok(page),
                Err(done) if f.get("back").map(String::as_str) == Some("folders") => {
                    // The window again, open at the folder just shared.
                    let newest = shared
                        .store
                        .grants(GrantDirection::Given, Some(&c.device_id))?
                        .into_iter()
                        .filter(|g| g.state == GrantState::Active)
                        .max_by(|a, b| a.created_at.cmp(&b.created_at));
                    let q = super::folders_ui::FoldersQuery::open(newest.map(|g| format!("mine:{}", g.id)));
                    super::folders_ui::page(&shared, &c.device_id, &q, super::folders_ui::Shown::said(done.1, true))
                        .await
                }
                Err(done) => super::conversation::page(
                    &shared,
                    &c.device_id,
                    super::conversation::View { done: Some(done), ..Default::default() },
                ),
            };
        }
        let mut form = ShareForm::parse(&shared, &f)?;
        if form.peer_agents.is_none() {
            ask_peer_agents(&shared, &c, &mut form).await;
        }
        let op = f.get("op").map(String::as_str).unwrap_or("update");
        let (verb, arg) = op.split_once(':').unwrap_or((op, ""));
        let mut notes = Notes::default();
        match verb {
            "choose" => {
                let start = Some(form.folder.clone()).filter(|p| FsPath::new(p).is_dir());
                form.browse = start.or_else(|| grants::list_folder(None, false).map(|l| l.path));
                form.picking = Picking::Folder;
            }
            "add-exception" => match form.root() {
                Some(root) => {
                    form.browse = Some(root);
                    form.picking = Picking::Exception;
                }
                None => notes.exceptions = Some(text::PICK_FOLDER_FIRST.into()),
            },
            "open" => form.browse = Some(arg.to_owned()),
            "close" => form.browse = None,
            "use" => use_folder(&shared, &mut form, &mut notes),
            "pick" if form.picking == Picking::Exception => {
                if let Some(rel) = form.root().and_then(|root| relative(&root, arg)) {
                    form.add_exception(rel);
                }
                form.browse = None;
            }
            "remove" => {
                if let Ok(i) = arg.parse::<usize>()
                    && i < form.exceptions.len()
                {
                    form.exceptions.remove(i);
                }
            }
            "share" => {
                if let Some(page) = submit(&shared, &c, &form, &mut notes)? {
                    return Ok(page);
                }
            }
            _ => {}
        }
        share_page(&shared, &c, &form, notes).await
    }
    .await;
    render(&shared, page)
}

/// "Use this folder": takes the folder the picker shows, as the folder or as an exception.
fn use_folder(shared: &Shared, form: &mut ShareForm, notes: &mut Notes) {
    let Some(browse) = form.browse.take() else { return };
    match form.picking {
        Picking::Folder => {
            form.folder = browse;
            if form.grant.is_none() && (form.label.is_empty() || form.label_auto) {
                form.label = label_from(&folder_name(&form.folder));
                form.label_auto = true;
            }
            if let Err(f) = grants::check_folder(FsPath::new(&form.folder), &Protected::of(shared)) {
                notes.folder = Some(grants::forbidden_sentence(f).into());
            }
        }
        Picking::Exception => match form.root().and_then(|root| relative(&root, &browse)) {
            Some(rel) => form.add_exception(rel),
            // The shared folder itself is no exception.
            None => notes.exceptions = Some(GrantError::BadPath.to_string()),
        },
    }
}

/// Share or Save. `Some` is the contact page to show after success.
fn submit(shared: &Arc<Shared>, c: &Contact, form: &ShareForm, notes: &mut Notes) -> anyhow::Result<Option<Page>> {
    let until = match form.until() {
        Ok(u) => u,
        Err(e) => {
            notes.put(&e);
            return Ok(None);
        }
    };
    let name = c.display_name();
    let result = match &form.grant {
        Some(g) => grants::change(
            shared,
            &g.id,
            ChangeGrant { until: Some(until), exceptions: Some(form.exceptions.clone()) },
        )?
        .map(|_| (text::SAVED.to_owned(), true)),
        None => grants::create(
            shared,
            CreateGrant {
                agent: Some(form.agent.clone()).filter(|a| !a.is_empty()),
                contact: c.device_id.clone(),
                to_agent: form.to.clone(),
                label: form.label.clone(),
                folder: form.folder.clone(),
                exceptions: form.exceptions.clone(),
                until,
                ask_in_return: form.ask_in_return,
            },
        )?
        .map(|_| (text::shared_folder(&name), true)),
    };
    match result {
        Ok(answer) => Ok(Some(contact_page(shared, &c.device_id, ContactView::shares(answer))?)),
        Err(e) => {
            notes.put(&e);
            Ok(None)
        }
    }
}

/// The agents the contact shows us, for the list "For": a list Klopf knows, or one that
/// arrives within [`PEER_AGENTS_WAIT`]. Otherwise the page says Klopf is asking, and the
/// script fills in the list.
async fn ask_peer_agents(shared: &Arc<Shared>, c: &Contact, form: &mut ShareForm) {
    form.peer_agents = match parse_device_id(&c.device_id) {
        Some(device) => agents::agents_within(shared, device, PEER_AGENTS_WAIT)
            .await
            .map(|list| list.into_iter().map(|a| a.name).collect()),
        None => None,
    };
}

// ---------- the share page: rendering ----------

fn radio(name: &str, value: &str, label: &str, checked: bool) -> String {
    format!(
        r#"<label class="radio"><input type="radio" name="{name}" value="{value}"{checked}> {label}</label>"#,
        name = esc(name),
        value = esc(value),
        checked = if checked { " checked" } else { "" },
        label = esc(label),
    )
}

fn hidden(name: &str, value: &str) -> String {
    format!(r#"<input type="hidden" name="{}" value="{}">"#, esc(name), esc(value))
}

fn note(m: &Option<String>) -> String {
    m.as_deref().map(|m| feedback(m, false)).unwrap_or_default()
}

fn option(value: &str, label: &str, selected: bool) -> String {
    format!(r#"<option value="{}"{}>{}</option>"#, esc(value), if selected { " selected" } else { "" }, esc(label))
}

/// The picker: the folder it shows, Up, its sub-folders, and its files when an exception is
/// chosen. Every entry is a button of the form.
fn picker(shared: &Shared, form: &ShareForm, browse: &str, notes: &Notes) -> String {
    let files = form.picking == Picking::Exception;
    let root = if files { form.root() } else { None };
    let listing = grants::list_folder(Some(browse), files)
        .filter(|l| root.as_deref().is_none_or(|r| FsPath::new(&l.path).starts_with(r)));
    let Some(l) = listing else {
        return format!(r#"<div class="picker">{}</div>"#, feedback(text::FOLDER_NOT_FOUND, false));
    };
    // Below a folder already chosen, hiding a part of it, nothing is shared anew.
    let why = if files { None } else { grants::refusal(FsPath::new(&l.path), &Protected::of(shared)) };
    let up = match (&l.parent, &root) {
        (Some(_), Some(r)) if l.path == *r => String::new(),
        (Some(p), _) => format!(
            r#"<button type="submit" class="secondary small" name="op" value="open:{}">{}</button>"#,
            esc(p),
            esc(text::UP)
        ),
        (None, _) => String::new(),
    };
    let join = |name: &str| FsPath::new(&l.path).join(name).to_string_lossy().into_owned();
    let mut items: String = l
        .folders
        .iter()
        .map(|n| {
            format!(
                r#"<li><button type="submit" class="linklike" name="op" value="open:{}">{}/</button></li>"#,
                esc(&join(n)),
                esc(n)
            )
        })
        .collect();
    for n in l.files.iter().flatten() {
        items.push_str(&format!(
            r#"<li><button type="submit" class="linklike file" name="op" value="pick:{}">{}</button></li>"#,
            esc(&join(n)),
            esc(n)
        ));
    }
    let list = if items.is_empty() {
        format!(r#"<p class="hint">{}</p>"#, esc(text::EMPTY_FOLDER))
    } else {
        format!(r#"<ul class="picker-list">{items}</ul>"#)
    };
    format!(
        r#"<div class="picker" role="group" aria-label="{label}">
<p class="picker-path"><code>{path}</code></p>
<div class="actions">{up}{use_it}<button type="submit" class="secondary small" name="op" value="close">{close}</button></div>
{why_not}{list}{picker_note}
</div>"#,
        why_not = why.map(|w| format!(r#"<p class="hint">{}</p>"#, esc(w))).unwrap_or_default(),
        label = esc(text::CHOOSE),
        path = esc(&l.path),
        use_it = match why {
            Some(_) => String::new(),
            None => format!(
                r#"<button type="submit" class="small" name="op" value="use">{}</button>"#,
                esc(text::USE_THIS_FOLDER)
            ),
        },
        close = esc(text::CLOSE_PICKER),
        picker_note = note(&notes.picker),
    )
}

async fn share_page(shared: &Shared, c: &Contact, form: &ShareForm, notes: Notes) -> anyhow::Result<Page> {
    let token = shared.token();
    let name = c.display_name();
    let change = form.grant.as_ref();
    let url = match change {
        Some(g) => format!("/contacts/{}/share?grant={}", c.device_id, g.id),
        None => format!("/contacts/{}/share?advanced=1", c.device_id),
    };
    let title = match change {
        Some(g) => text::change_share_title(&g.label, &name),
        None => text::share_title(&name),
    };
    let agents = shared.store.agents_without_apps()?;
    let browse = form.browse.as_deref();

    // Folder.
    let folder_part = if change.is_some() {
        format!(
            r#"<p class="field"><span class="field-label">{label}</span> <code>{folder}</code></p>"#,
            label = esc(text::FOLDER),
            folder = esc(&form.folder)
        )
    } else {
        format!(
            r#"<label for="share-folder">{label}</label>
<div class="inline"><input id="share-folder" name="folder" value="{folder}" autocomplete="off" spellcheck="false"> <button type="submit" class="secondary" name="op" value="choose">{choose}</button></div>
{note}{picker}"#,
            label = esc(text::FOLDER),
            folder = esc(&form.folder),
            choose = esc(text::CHOOSE),
            note = note(&notes.folder),
            picker = match browse {
                Some(b) if form.picking == Picking::Folder => picker(shared, form, b, &notes),
                _ => String::new(),
            },
        )
    };

    // Name, Through, For.
    let peer_list: Vec<String> = form.peer_agents.clone().unwrap_or_default();
    let who_part = if let Some(g) = change {
        format!(
            r#"<p class="field"><span class="field-label">{name_label}</span> <strong>{label}</strong></p>
<p class="field">{through}</p>"#,
            name_label = esc(text::NAME),
            label = esc(&g.label),
            through = esc(&text::through_for(&g.own_agent, &g.peer_agent, &name)),
        )
    } else {
        let through = if agents.is_empty() {
            hidden("agent", crate::store::PERSON)
        } else {
            let you = option(crate::store::PERSON, text::SHARER_YOU, form.agent == crate::store::PERSON);
            let options: String =
                you + &agents.iter().map(|a| option(&a.name, &a.name, a.name == form.agent)).collect::<String>();
            format!(
                r#"<div><label for="share-agent">{label}</label><select id="share-agent" name="agent">{options}</select>{note}</div>"#,
                label = esc(text::THROUGH),
                note = note(&notes.through),
            )
        };
        let mut options = option(ALL_AGENTS, &text::all_agents_of(&name), form.to == ALL_AGENTS);
        let mut names = peer_list.clone();
        if form.to != ALL_AGENTS && valid_agent_name(&form.to) && !names.contains(&form.to) {
            names.push(form.to.clone());
        }
        for n in &names {
            options.push_str(&option(n, n, *n == form.to));
        }
        // While Klopf asks, the script fills in the list, or says the contact is not reachable.
        let (ask_attrs, unreachable) = if form.peer_agents.is_none() {
            (
                format!(
                    r#" data-ask-agents="{id}"{pick}"#,
                    id = esc(&c.device_id),
                    pick = if form.pick_first { " data-pick-first" } else { "" }
                ),
                format!(
                    r#"<p class="hint" id="share-to-hint" data-unreachable="{gone}">{asking}</p>"#,
                    gone = esc(&text::not_reachable(&name)),
                    asking = esc(&text::asking_agents(&name)),
                ),
            )
        } else {
            (String::new(), String::new())
        };
        let hidden_agent = agents
            .iter()
            .find(|a| a.name == form.agent)
            .filter(|a| !a.visible_to_contact(&c.device_id))
            .map(|a| format!(r#"<p class="hint warn">{}</p>"#, esc(&text::agent_hidden_from(&a.name, &name))))
            .unwrap_or_default();
        format!(
            r#"<label for="share-label">{name_label}</label>
<input id="share-label" name="label" value="{label}" maxlength="32" autocomplete="off" autocapitalize="none" spellcheck="false" aria-describedby="share-label-rule">
<p class="hint rule" id="share-label-rule">{rule}</p>
{label_note}
<div class="pair">{through}<div><label for="share-to">{for_label}</label><select id="share-to" name="to"{ask_attrs}>{options}</select>{to_note}</div></div>
{unreachable}{hidden_agent}"#,
            name_label = esc(text::NAME),
            label = esc(&form.label),
            rule = esc(text::AGENT_NAME_RULE),
            label_note = note(&notes.label),
            for_label = esc(text::FOR),
            to_note = note(&notes.to),
        )
    };

    // Until.
    let until = format!(
        r#"<fieldset><legend>{legend}</legend>
<div class="radios">{d30}{d7}{d90}</div>
<div class="radios">{date}<input type="date" name="date" value="{date_value}" aria-label="{a_date}">{none}</div>
{note}</fieldset>"#,
        legend = esc(text::UNTIL),
        d30 = radio("until", "30", text::DAYS_30, !["7", "90", "date", "none"].contains(&form.until.as_str())),
        d7 = radio("until", "7", text::DAYS_7, form.until == "7"),
        d90 = radio("until", "90", text::DAYS_90, form.until == "90"),
        date = radio("until", "date", text::A_DATE, form.until == "date"),
        date_value = esc(&form.date),
        a_date = esc(text::A_DATE),
        none = radio("until", "none", text::NO_END, form.until == "none"),
        note = note(&notes.until),
    );

    // Exceptions.
    let mut rows = String::new();
    for (i, e) in form.exceptions.iter().enumerate() {
        rows.push_str(&format!(
            r#"<li class="row">{hidden}<code class="grow">{path}/</code><select name="ex_mode_{i}" aria-label="{path}">{ask}{hide}</select><button type="submit" class="secondary small" name="op" value="remove:{i}">{remove}</button></li>"#,
            hidden = hidden(&format!("ex_path_{i}"), &e.path),
            path = esc(&e.path),
            ask = option("ask", text::ASK_ME_FIRST, e.mode == ExceptionMode::Ask),
            hide = option("hide", text::NOT_SHARED, e.mode == ExceptionMode::Hide),
            remove = esc(text::REMOVE_EXCEPTION),
        ));
    }
    let exceptions = format!(
        r#"<fieldset><legend>{legend}</legend>
{rows}
<p><button type="submit" class="secondary small" name="op" value="add-exception">{add}</button></p>
{picker}{note}</fieldset>"#,
        legend = esc(text::EXCEPTIONS),
        rows = if rows.is_empty() { String::new() } else { format!(r#"<ul class="rows">{rows}</ul>"#) },
        add = esc(text::ADD_EXCEPTION),
        picker = match browse {
            Some(b) if form.picking == Picking::Exception => picker(shared, form, b, &notes),
            _ => String::new(),
        },
        note = note(&notes.exceptions),
    );

    // The summary, for a folder that can be shared.
    let summary = if notes.folder.is_none()
        && let Ok(folder) = grants::check_folder(FsPath::new(&form.folder), &Protected::of(shared))
            .or_else(|e| if change.is_some() { Ok(PathBuf::from(&form.folder)) } else { Err(e) })
    {
        let exceptions = form.exceptions.clone();
        let s: Summary =
            tokio::task::spawn_blocking(move || grants::summarize(&folder, &exceptions)).await.unwrap_or_default();
        let who = if form.to == ALL_AGENTS { format!("{name}'s agents") } else { form.to.clone() };
        let left_out = if s.skipped > 0 { format!("<br>{}", esc(&text::left_out(s.skipped))) } else { String::new() };
        format!(
            r#"<p class="summary">{}<br>{}{left_out}</p>"#,
            esc(&text::share_summary(&who, s.files, s.folders, s.more)),
            esc(text::SHARE_CANT_CHANGE)
        )
    } else if form.folder.is_empty() || notes.folder.is_some() {
        String::new()
    } else {
        // A typed folder: say now whether it can be shared.
        match grants::check_folder(FsPath::new(&form.folder), &Protected::of(shared)) {
            Err(f) => feedback(grants::forbidden_sentence(f), false),
            Ok(_) => String::new(),
        }
    };

    // Verification, and the ask in return. Not when changing a share.
    let verified_line = if c.verified || change.is_some() {
        String::new()
    } else if shared.store.flag(crate::store::keys::VERIFIED_ONLY)? {
        format!(
            r##"<p class="hint warn">{} <a href="/contacts/{}/sheet#verify">{}</a></p>"##,
            esc(&text::verify_first(&name)),
            esc(&c.device_id),
            esc(text::VERIFY_WITH_PIN),
        )
    } else {
        format!(
            r##"<p class="hint">{} <a href="/contacts/{}/sheet#verify">{}</a></p>"##,
            esc(&text::not_verified_yet(&name)),
            esc(&c.device_id),
            esc(text::VERIFY_WITH_PIN),
        )
    };
    let in_return = if change.is_some() {
        String::new()
    } else {
        format!(
            r#"<label class="check"><input type="checkbox" name="ask_in_return" value="1"{checked}> {label}</label>"#,
            checked = if form.ask_in_return { " checked" } else { "" },
            label = esc(&text::ask_in_return(&name)),
        )
    };

    let state = [
        hidden("grant", change.map(|g| g.id.as_str()).unwrap_or_default()),
        hidden("label_auto", if form.label_auto { "1" } else { "0" }),
        hidden("browse", browse.unwrap_or_default()),
        hidden("picking", if form.picking == Picking::Exception { "exception" } else { "folder" }),
        hidden("peer_agents", &peer_list.join(",")),
        hidden("peer_reach", if form.peer_agents.is_some() { "1" } else { "0" }),
    ]
    .concat();
    let submit = if change.is_some() { text::SAVE } else { text::SHARE };
    let inner = format!(
        r#"<button type="submit" class="default-submit" name="op" value="update" tabindex="-1" aria-hidden="true">{update}</button>
{state}
{folder_part}
{who_part}
{until}
{exceptions}
{in_return}
{summary}
{verified_line}
{general}
<div class="actions"><button type="submit" name="op" value="share">{submit}</button> <a class="button secondary" href="/contacts/{id}">{cancel}</a></div>"#,
        update = esc(text::SAVE),
        general = note(&notes.general),
        submit = esc(submit),
        id = esc(&c.device_id),
        cancel = esc(text::CANCEL),
    );
    Ok(Page {
        nav: Nav::None,
        kind: "share",
        url,
        live: None,
        side: true,
        body: format!(
            r#"<section class="card share"><h1>{title}</h1>{form}</section>"#,
            title = esc(&title),
            form = html_form(&format!("/contacts/{}/share", c.device_id), token, &inner),
        ),
    })
}

/// Whether a forbidden-folder sentence is one of the five fixed ones. For tests.
#[cfg(test)]
fn is_fixed_sentence(s: &str) -> bool {
    use crate::daemon::grants::Forbidden;
    [Forbidden::Disk, Forbidden::Home, Forbidden::Klopf, Forbidden::Hidden, Forbidden::NotAFolder]
        .iter()
        .any(|f| grants::forbidden_sentence(*f) == s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_comes_from_the_folder_name() {
        assert_eq!(label_from("Receipts 2026"), "receipts-2026");
        assert_eq!(label_from("  Über__Steuern!! "), "ber-steuern");
        assert_eq!(label_from("---"), "folder");
        assert_eq!(label_from(&"a".repeat(40)), "a".repeat(32));
        assert!(crate::proto::grant::valid_label(&label_from("Ärger & Co. 2026 (alt)")));
    }

    #[test]
    fn a_relative_path_inside_the_folder() {
        assert_eq!(relative("/a/b", "/a/b/c/d").as_deref(), Some("c/d"));
        assert_eq!(relative("/a/b", "/a/b"), None);
        assert_eq!(relative("/a/b", "/a/bc"), None);
    }

    #[test]
    fn the_five_sentences_are_fixed() {
        assert!(is_fixed_sentence("Hidden folders cannot be shared."));
        assert!(!is_fixed_sentence("Something else."));
    }
}
