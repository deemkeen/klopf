//! Grants (SPEC-STAGE2, "Grants"): sharing a folder with a contact's agent, changing and
//! ending it, and telling the other side. Push for speed, pull for correctness.
//!
//! The grantor's database decides every request. The signed body is a copy for display and
//! proof, re-signed with every new version.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};

use super::{Shared, peer::PeerError};
use crate::{
    proto::{
        feature,
        grant::{ALL_AGENTS, DOCUMENTS_LIST, DOCUMENTS_READ, GrantBody, check_received, valid_label},
        link::parse_device_id,
        msg::{ErrorCode, ErrorMsg, GrantOffer, GrantRevoke, Grants, GrantsList, Msg, ResultMsg, new_id, now},
        path,
        signed::{Context, Signed},
    },
    store::{
        App, Contact, ContactState, Exception, ExceptionMode, Grant, GrantDirection, GrantState, Lookup, MAX_ACTIVE,
        MAX_EXCEPTIONS, NewGrant, PERSON, Received, ReceivedGrant, keys, valid_agent_name,
    },
    tasks::TASKS_AGENT,
};

/// A push is tried once, if a connection comes up within this time.
pub const PUSH_TIMEOUT: Duration = Duration::from_secs(10);
/// At most one pull per contact in this time.
pub const PULL_EVERY: Duration = Duration::from_secs(60);
/// How long a pull may take.
pub const PULL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often given grants are checked for their end.
const SWEEP_EVERY: Duration = Duration::from_secs(60);
/// An ended grant stays listed this long.
pub const ENDED_LISTED: Duration = Duration::from_secs(30 * 24 * 3600);
/// The default end: 30 days.
pub const DEFAULT_DAYS: u32 = 30;
/// The summary stops counting here.
pub const COUNT_LIMIT: u64 = 10_000;

// ---------- end dates ----------

/// When a grant ends, as the person chooses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// The end of the day `n` days from today, local time.
    Days(u32),
    /// The end of this local date.
    Date(NaiveDate),
    NoEnd,
}

/// The last second of `date` in the time zone `tz`, in UTC.
pub fn end_of_day<Tz: TimeZone>(date: NaiveDate, tz: &Tz) -> DateTime<Utc> {
    let last = date.and_hms_opt(23, 59, 59).expect("a valid time");
    match tz.from_local_datetime(&last).latest() {
        Some(t) => t.with_timezone(&Utc),
        // 23:59:59 does not exist that day: take the second before the next day begins.
        None => {
            let next = (date + chrono::Days::new(1)).and_hms_opt(0, 0, 0).expect("a valid time");
            tz.from_local_datetime(&next).earliest().map(|t| t.with_timezone(&Utc)).unwrap_or_else(|| last.and_utc())
                - chrono::Duration::seconds(1)
        }
    }
}

/// The end time for a choice made on `today` in `tz`, as the protocol writes it, or `None`
/// for no end. `Err` for a date that has passed.
pub fn expires_at<Tz: TimeZone>(until: Until, today: NaiveDate, tz: &Tz) -> Result<Option<String>, GrantError> {
    let date = match until {
        Until::NoEnd => return Ok(None),
        Until::Days(n) => today + chrono::Days::new(n as u64),
        Until::Date(d) if d < today => return Err(GrantError::DatePassed),
        Until::Date(d) => d,
    };
    Ok(Some(end_of_day(date, tz).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)))
}

pub(crate) fn expires_now(until: Until) -> Result<Option<String>, GrantError> {
    expires_at(until, Local::now().date_naive(), &Local)
}

/// Reads the `expires` of the API: a local date `2027-01-06`, or `null` for no end.
pub fn parse_until(expires: Option<&str>) -> Result<Until, GrantError> {
    match expires.map(str::trim) {
        None | Some("") => Ok(Until::NoEnd),
        Some(d) => NaiveDate::parse_from_str(d, "%Y-%m-%d").map(Until::Date).map_err(|_| GrantError::BadDate),
    }
}

// ---------- folders that cannot be shared ----------

/// Why a folder cannot be shared. Each has its own sentence in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forbidden {
    /// The root of the file system or of a drive.
    Disk,
    Home,
    /// Klopf's data directory, the inbox folder, or a folder inside or around one of them.
    Klopf,
    /// A path with a segment that starts with a dot.
    Hidden,
    /// Not an existing directory, or a symbolic link.
    NotAFolder,
}

/// The folders a share must keep away from.
#[derive(Debug, Clone, Default)]
pub struct Protected {
    pub home: Option<PathBuf>,
    /// Klopf's data directory and the inbox folder.
    pub own: Vec<PathBuf>,
}

impl Protected {
    pub fn of(shared: &Shared) -> Protected {
        Protected {
            home: super::settings::home_dir(),
            own: vec![shared.data_dir.clone(), super::settings::inbox_dir(&shared.store)],
        }
    }
}

fn canonical_or_same(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Whether `path` is the root of a mounted file system.
fn is_mount_point(path: &Path) -> bool {
    let Some(parent) = path.parent() else { return true };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::metadata(path), fs::metadata(parent)) {
            (Ok(a), Ok(b)) => a.dev() != b.dev(),
            _ => false,
        }
    }
}

/// Checks a folder before it is shared and returns its canonical form, made once and stored.
pub fn check_folder(path: &Path, protected: &Protected) -> Result<PathBuf, Forbidden> {
    if !path.is_absolute() {
        return Err(Forbidden::NotAFolder);
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
        _ => return Err(Forbidden::NotAFolder),
    }
    let canonical = fs::canonicalize(path).map_err(|_| Forbidden::NotAFolder)?;
    if canonical.to_str().is_none() {
        return Err(Forbidden::NotAFolder);
    }
    if canonical.parent().is_none() || is_mount_point(&canonical) {
        return Err(Forbidden::Disk);
    }
    if protected.home.as_deref().map(canonical_or_same).is_some_and(|h| h == canonical) {
        return Err(Forbidden::Home);
    }
    for own in &protected.own {
        let own = canonical_or_same(own);
        if canonical.starts_with(&own) || own.starts_with(&canonical) {
            return Err(Forbidden::Klopf);
        }
    }
    let hidden =
        canonical.components().any(|c| matches!(c, Component::Normal(s) if s.to_string_lossy().starts_with('.')));
    if hidden {
        return Err(Forbidden::Hidden);
    }
    Ok(canonical)
}

/// Why the folder at `path` cannot be shared, if so: what a chooser says in place of its
/// button, before anyone fills in a form for it.
pub fn refusal(path: &Path, protected: &Protected) -> Option<&'static str> {
    check_folder(path, protected).err().map(forbidden_sentence)
}

// ---------- errors ----------

/// Why a grant cannot be made or changed. The local codes of SPEC-STAGE2 are `code()`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GrantError {
    #[error("You have no agent with that name.")]
    NoSuchAgent,
    /// An app's agent (SPEC-APPS): sharing would show it to the contact.
    #[error("{0} is an app, and an app cannot share folders. Choose another agent, or share the folder yourself.")]
    IsApp(String),
    #[error("You have more than one agent. Choose the one that shares.")]
    ChooseAgent,
    #[error("There is no contact with that name or ID.")]
    NoSuchContact,
    #[error("More than one contact fits. Use more characters of the device ID.")]
    Ambiguous,
    #[error("You can only share folders with linked contacts.")]
    NotLinked,
    #[error("Name the other agent as contact/agent, or the contact alone for all agents.")]
    BadPeerAgent,
    #[error(
        "Use 1 to 32 characters for the name: lowercase letters, digits and dashes, starting with a letter or digit."
    )]
    BadLabel,
    #[error("This name is taken by another folder you share with this contact.")]
    LabelTaken,
    /// `written-here`, under which Klopf shares the programs written in the portal.
    #[error("Klopf uses the name written-here for the programs you write in Klopf. Choose another name.")]
    LabelOfKlopf,
    #[error("{}", forbidden_sentence(*.0))]
    Forbidden(Forbidden),
    #[error("An exception is not a valid path inside the folder.")]
    BadPath,
    #[error("A folder can have at most 20 exceptions.")]
    TooManyExceptions,
    #[error("You share 50 folders with this contact already. End one first.")]
    TooMany,
    #[error("Write the date as 2027-01-06.")]
    BadDate,
    #[error("That date has passed.")]
    DatePassed,
    #[error("There is no shared folder with that ID.")]
    NoSuchGrant,
    /// The setting `verified_only` is on and the contact is not verified.
    #[error("Verify {0} first.")]
    NotVerified(String),
    /// A folder the person shares directly, to a Klopf from before U6.
    #[error("{0} needs to update Klopf to get a folder you share yourself. Share it through one of your agents.")]
    PersonNeedsUpdate(String),
}

impl GrantError {
    /// The local error code, where the spec names one.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            GrantError::LabelTaken | GrantError::LabelOfKlopf => Some("label_taken"),
            GrantError::Forbidden(_) => Some("forbidden_folder"),
            GrantError::BadPath => Some("bad_path"),
            _ => None,
        }
    }
}

/// The five fixed sentences of the share page.
pub fn forbidden_sentence(f: Forbidden) -> &'static str {
    match f {
        Forbidden::Disk => "A whole disk cannot be shared. Pick a folder inside it.",
        Forbidden::Home => "Your home folder holds too much. Pick a folder inside it.",
        Forbidden::Klopf => "Klopf's own folders cannot be shared.",
        Forbidden::Hidden => "Hidden folders cannot be shared.",
        Forbidden::NotAFolder => "This is not a folder.",
    }
}

/// Checks exceptions: each passes the path rules, none is the folder itself, at most 20.
/// The same path twice keeps the last mode.
pub fn check_exceptions(list: &[Exception]) -> Result<Vec<Exception>, GrantError> {
    let mut out: Vec<Exception> = vec![];
    for e in list {
        let p = e.path.trim_end_matches('/');
        if p.is_empty() || !path::valid_path(p) {
            return Err(GrantError::BadPath);
        }
        out.retain(|x| x.path != p);
        out.push(Exception { path: p.to_owned(), mode: e.mode });
    }
    if out.len() > MAX_EXCEPTIONS {
        return Err(GrantError::TooManyExceptions);
    }
    Ok(out)
}

// ---------- creating, changing, ending ----------

#[derive(Debug, Clone)]
pub struct CreateGrant {
    /// The own agent. May be left out when the device has exactly one.
    pub agent: Option<String>,
    /// The contact, by nickname, name or device ID prefix.
    pub contact: String,
    /// The contact's agent, or `*` for all of them.
    pub to_agent: String,
    pub label: String,
    pub folder: String,
    pub exceptions: Vec<Exception>,
    pub until: Until,
    /// "Ask Anna for a folder in return": a `grant.ask` from the own agent to the contact's.
    pub ask_in_return: bool,
}

/// A grant as it was made, and whether the own agent had to be made visible for it.
#[derive(Debug, Clone)]
pub struct Created {
    pub grant: Grant,
    pub made_visible: bool,
}

/// The own agent that shares: the named one, or the only one.
pub fn own_agent(shared: &Shared, agent: Option<&str>) -> Result<Result<String, GrantError>> {
    let agents = shared.store.agents_without_apps()?;
    if let Some(name) = agent.map(str::trim)
        && shared.store.is_app(name)?
    {
        return Ok(Err(GrantError::IsApp(name.to_owned())));
    }
    Ok(match agent.map(str::trim).filter(|a| !a.is_empty()) {
        Some(name) if agents.iter().any(|a| a.name == name) => Ok(name.to_owned()),
        // The person shares in person (SPEC-UI, U6): only the portal and the API name the mailbox.
        Some(PERSON) => Ok(PERSON.to_owned()),
        Some(_) => Err(GrantError::NoSuchAgent),
        None if agents.len() == 1 => Ok(agents[0].name.clone()),
        // Without an agent, the person shares.
        None if agents.is_empty() => Ok(PERSON.to_owned()),
        None => Err(GrantError::ChooseAgent),
    })
}

fn sign_grant(shared: &Shared, g: &GrantFields<'_>, version: u64) -> Result<Signed> {
    let body = GrantBody {
        v: 1,
        kind: "grant".into(),
        id: g.id.to_owned(),
        version,
        grantor: shared.id().to_string(),
        grantee: g.contact.to_owned(),
        from: g.own_agent.to_owned(),
        to: g.peer_agent.to_owned(),
        actions: vec![DOCUMENTS_LIST.into(), DOCUMENTS_READ.into()],
        label: g.label.to_owned(),
        expires: g.expires_at.map(str::to_owned),
        asks_first: g.exceptions.iter().any(|e| e.mode == ExceptionMode::Ask),
        issued: now(),
    };
    Ok(Signed::new(shared.endpoint.secret_key(), Context::Grant, &serde_json::to_vec(&body)?))
}

struct GrantFields<'a> {
    id: &'a str,
    contact: &'a str,
    own_agent: &'a str,
    peer_agent: &'a str,
    label: &'a str,
    exceptions: &'a [Exception],
    expires_at: Option<&'a str>,
}

impl<'a> GrantFields<'a> {
    fn of(g: &'a Grant, exceptions: &'a [Exception], expires_at: Option<&'a str>) -> Self {
        GrantFields {
            id: &g.id,
            contact: &g.contact,
            own_agent: &g.own_agent,
            peer_agent: &g.peer_agent,
            label: &g.label,
            exceptions,
            expires_at,
        }
    }
}

/// A share whose parts passed their checks.
struct New<'a> {
    contact: &'a str,
    own_agent: &'a str,
    peer_agent: &'a str,
    label: &'a str,
    /// The canonical folder.
    folder: &'a str,
    exceptions: &'a [Exception],
    expires_at: Option<&'a str>,
}

/// Signs and stores a share. The own agent becomes visible to the contact if it was hidden,
/// except an app's: whom it knows is the person's to tick. Does not tell the contact.
fn store_new(shared: &Shared, n: &New<'_>) -> Result<Result<Created, GrantError>> {
    let store = &shared.store;
    if store.count_active_given(n.contact)? >= MAX_ACTIVE {
        return Ok(Err(GrantError::TooMany));
    }
    let app = store.is_app(n.own_agent)?;
    let id = format!("g-{}", new_id());
    let fields = GrantFields {
        id: &id,
        contact: n.contact,
        own_agent: n.own_agent,
        peer_agent: n.peer_agent,
        label: n.label,
        exceptions: n.exceptions,
        expires_at: n.expires_at,
    };
    let signed = sign_grant(shared, &fields, 1)?;
    let inserted = store.insert_given_grant(&NewGrant {
        contact: n.contact,
        id: &id,
        own_agent: n.own_agent,
        peer_agent: n.peer_agent,
        label: n.label,
        path: n.folder,
        exceptions: n.exceptions,
        expires_at: n.expires_at,
        signed: &signed,
    })?;
    if !inserted {
        return Ok(Err(GrantError::LabelTaken));
    }
    // The person needs no visibility: the mailbox is there for every linked contact.
    let made_visible = match store.agent(n.own_agent)? {
        Some(agent) if !app && !agent.visible_to_contact(n.contact) => {
            store.set_visible(n.own_agent, n.contact, true)?;
            true
        }
        _ => false,
    };
    tracing::info!(peer = %crate::http::html::short(n.contact), label = %n.label, "folder shared");
    // The share answers the contact's open asks from that agent to ours.
    store.answer_asks(n.contact, n.own_agent, n.peer_agent)?;
    shared.bump();
    let grant = store.given_grant(&id)?.expect("just stored");
    Ok(Ok(Created { grant, made_visible }))
}

/// Shares Klopf's folder of written programs (SPEC-WRITE) from the person with the
/// contact's `tasks`, without an end. It lies in the data directory, which no other share
/// may touch, so it does not pass [`check_folder`]: Klopf made the folder and knows what is
/// in it. Returns the share if it is new; the caller tells the contact with [`offer`].
pub fn share_written(
    shared: &Arc<Shared>,
    contact: &Contact,
    folder: &Path,
) -> Result<Result<Option<Grant>, GrantError>> {
    let store = &shared.store;
    let label = super::written::LABEL;
    let canonical = fs::canonicalize(folder).with_context(|| format!("resolving {}", folder.display()))?;
    let Some(folder) = canonical.to_str() else { return Ok(Err(GrantError::Forbidden(Forbidden::NotAFolder))) };
    let old =
        store.active_given_grants(&contact.device_id)?.into_iter().find(|g| g.own_agent == PERSON && g.label == label);
    if let Some(g) = old {
        if g.peer_agent == TASKS_AGENT && g.path.as_deref() == Some(folder) {
            return Ok(Ok(None));
        }
        // The data directory moved: the old share points nowhere.
        if let Err(e) = end(shared, &g.id)? {
            return Ok(Err(e));
        }
    }
    if contact.state != ContactState::Accepted {
        return Ok(Err(GrantError::NotLinked));
    }
    if store.flag(crate::store::keys::VERIFIED_ONLY)? && !contact.verified {
        return Ok(Err(GrantError::NotVerified(contact.display_name())));
    }
    if shared.lacks_person(&contact.device_id) {
        return Ok(Err(GrantError::PersonNeedsUpdate(contact.display_name())));
    }
    let new = New {
        contact: &contact.device_id,
        own_agent: PERSON,
        peer_agent: TASKS_AGENT,
        label,
        folder,
        exceptions: &[],
        expires_at: None,
    };
    Ok(store_new(shared, &new)?.map(|c| Some(c.grant)))
}

/// Shares Klopf's folder of the files an app gives a contact (SPEC-APPS, "Giving a contact a
/// text file") from the app's agent with all of the contact's agents, until the app's end.
/// Like [`share_written`], it is made by Klopf in the data directory. Returns the share if it
/// is new; the caller tells the contact with [`offer`].
pub fn share_from_app(
    shared: &Arc<Shared>,
    contact: &Contact,
    app: &App,
    folder: &Path,
) -> Result<Result<Option<Grant>, GrantError>> {
    let store = &shared.store;
    let label = super::app_files::label(&app.name);
    let canonical = fs::canonicalize(folder).with_context(|| format!("resolving {}", folder.display()))?;
    let Some(folder) = canonical.to_str() else { return Ok(Err(GrantError::Forbidden(Forbidden::NotAFolder))) };
    let ends = app.expires_at.as_deref();
    if let Some(g) = store.active_given_grants(&contact.device_id)?.into_iter().find(|g| g.own_agent == app.name) {
        if g.path.as_deref() == Some(folder) && g.label == label {
            if g.expires_at.as_deref() != ends {
                set_end(shared, &g, ends)?;
            }
            return Ok(Ok(None));
        }
        if let Err(e) = end(shared, &g.id)? {
            return Ok(Err(e));
        }
    }
    if contact.state != ContactState::Accepted {
        return Ok(Err(GrantError::NotLinked));
    }
    if store.flag(crate::store::keys::VERIFIED_ONLY)? && !contact.verified {
        return Ok(Err(GrantError::NotVerified(contact.display_name())));
    }
    let new = New {
        contact: &contact.device_id,
        own_agent: &app.name,
        peer_agent: ALL_AGENTS,
        label: &label,
        folder,
        exceptions: &[],
        expires_at: ends,
    };
    Ok(store_new(shared, &new)?.map(|c| Some(c.grant)))
}

/// Gives an active share another end and tells the contact.
fn set_end(shared: &Arc<Shared>, g: &Grant, expires_at: Option<&str>) -> Result<()> {
    let exceptions = g.exceptions.clone().unwrap_or_default();
    let version = g.version + 1;
    let signed = sign_grant(shared, &GrantFields::of(g, &exceptions, expires_at), version)?;
    shared.store.update_given_grant(&g.id, version, &exceptions, expires_at, GrantState::Active, &signed)?;
    shared.bump();
    push(shared, &shared.store.given_grant(&g.id)?.expect("just stored"));
    Ok(())
}

/// The files an app gave end when the app does: moves the end of their shares along.
pub fn end_with_app(shared: &Arc<Shared>, app: &App) -> Result<()> {
    for g in shared.store.grants(GrantDirection::Given, None)? {
        if g.own_agent == app.name && g.state == GrantState::Active && g.expires_at != app.expires_at {
            set_end(shared, &g, app.expires_at.as_deref())?;
        }
    }
    Ok(())
}

/// Shares a folder. The own agent becomes visible to the contact if it was hidden, because
/// requests are addressed to it. Tells the contact right away.
pub fn create(shared: &Arc<Shared>, req: CreateGrant) -> Result<Result<Created, GrantError>> {
    let store = &shared.store;
    let own = match own_agent(shared, req.agent.as_deref())? {
        Ok(a) => a,
        Err(e) => return Ok(Err(e)),
    };
    let contact = match store.find_contact(&req.contact)? {
        Lookup::Found(c) => *c,
        Lookup::NotFound => return Ok(Err(GrantError::NoSuchContact)),
        Lookup::Ambiguous => return Ok(Err(GrantError::Ambiguous)),
    };
    if contact.state != ContactState::Accepted {
        return Ok(Err(GrantError::NotLinked));
    }
    if store.flag(crate::store::keys::VERIFIED_ONLY)? && !contact.verified {
        return Ok(Err(GrantError::NotVerified(contact.display_name())));
    }
    if own == PERSON && shared.lacks_person(&contact.device_id) {
        return Ok(Err(GrantError::PersonNeedsUpdate(contact.display_name())));
    }
    let to = req.to_agent.trim();
    if to != ALL_AGENTS && !valid_agent_name(to) {
        return Ok(Err(GrantError::BadPeerAgent));
    }
    let label = req.label.trim();
    if !valid_label(label) {
        return Ok(Err(GrantError::BadLabel));
    }
    if label == super::written::LABEL {
        return Ok(Err(GrantError::LabelOfKlopf));
    }
    let exceptions = match check_exceptions(&req.exceptions) {
        Ok(e) => e,
        Err(e) => return Ok(Err(e)),
    };
    let folder = match check_folder(Path::new(req.folder.trim()), &Protected::of(shared)) {
        Ok(f) => f,
        Err(f) => return Ok(Err(GrantError::Forbidden(f))),
    };
    let expires = match expires_now(req.until) {
        Ok(e) => e,
        Err(e) => return Ok(Err(e)),
    };
    let new = New {
        contact: &contact.device_id,
        own_agent: &own,
        peer_agent: to,
        label,
        folder: folder.to_str().expect("checked to be UTF-8"),
        exceptions: &exceptions,
        expires_at: expires.as_deref(),
    };
    let Created { grant, made_visible } = match store_new(shared, &new)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    push(shared, &grant);
    // The contact's person asked for a folder: any one answers that, whoever shares it.
    if store.answer_asks(&contact.device_id, PERSON, PERSON)? > 0 {
        shared.bump();
    }
    if req.ask_in_return && to != ALL_AGENTS && own != PERSON {
        let contact = store.contact(&contact.device_id)?.expect("linked");
        if let Err(e) = super::asks::ask_contact(shared, &own, &contact, to, super::asks::IN_RETURN_NOTE)? {
            tracing::info!("ask in return not sent: {e}");
        }
    }
    Ok(Ok(Created { grant, made_visible }))
}

#[derive(Debug, Clone, Default)]
pub struct ChangeGrant {
    /// A new end. On an ended grant it makes the grant active again.
    pub until: Option<Until>,
    pub exceptions: Option<Vec<Exception>>,
}

/// Changes the end or the exceptions of a given grant, raises the version and tells the
/// contact.
pub fn change(shared: &Arc<Shared>, id: &str, req: ChangeGrant) -> Result<Result<Grant, GrantError>> {
    let store = &shared.store;
    let Some(g) = store.given_grant(id)? else { return Ok(Err(GrantError::NoSuchGrant)) };
    // A share that ended may belong to an earlier agent of an app's name: it stays ended.
    if store.is_app(&g.own_agent)? {
        return Ok(Err(GrantError::IsApp(g.own_agent)));
    }
    let exceptions = match req.exceptions.as_deref().map(check_exceptions) {
        Some(Ok(e)) => e,
        Some(Err(e)) => return Ok(Err(e)),
        None => g.exceptions.clone().unwrap_or_default(),
    };
    let (expires, state) = match req.until {
        Some(until) => match expires_now(until) {
            Ok(e) => (e, GrantState::Active),
            Err(e) => return Ok(Err(e)),
        },
        None => (g.expires_at.clone(), g.state),
    };
    if state == GrantState::Active && g.state != GrantState::Active {
        if store.contact(&g.contact)?.is_none_or(|c| c.state != ContactState::Accepted) {
            return Ok(Err(GrantError::NotLinked));
        }
        if store.count_active_given(&g.contact)? >= MAX_ACTIVE {
            return Ok(Err(GrantError::TooMany));
        }
    }
    let version = g.version + 1;
    let signed = sign_grant(shared, &GrantFields::of(&g, &exceptions, expires.as_deref()), version)?;
    if !store.update_given_grant(id, version, &exceptions, expires.as_deref(), state, &signed)? {
        return Ok(Err(GrantError::LabelTaken));
    }
    shared.bump();
    let grant = store.given_grant(id)?.expect("just stored");
    if grant.state == GrantState::Active {
        push(shared, &grant);
    }
    Ok(Ok(grant))
}

// ---------- the reminder before an end date ----------

/// A share that ends within three days, for the card on Home.
#[derive(Debug, Clone)]
pub struct Ending {
    pub grant: Grant,
    /// The contact's name, as this computer shows it.
    pub name: String,
    /// Days from today to the end date, in local time.
    pub days: i64,
}

/// The reminder shows this long before the end.
pub const REMIND_BEFORE: Duration = Duration::from_secs(3 * 24 * 3600);

/// Shares that end within three days and whose reminder was not dismissed, soonest first.
pub fn ending(shared: &Shared) -> Result<Vec<Ending>> {
    let by = super::linking::after(REMIND_BEFORE);
    let contacts = shared.store.contacts()?;
    let today = Local::now().date_naive();
    // The share of an app's files ends with the app's key.
    let apps = shared.store.apps()?;
    Ok(shared
        .store
        .ending_given_grants(&by)?
        .into_iter()
        .filter(|g| apps.iter().all(|a| a.name != g.own_agent))
        .filter_map(|g| {
            let end = DateTime::parse_from_rfc3339(g.expires_at.as_deref()?).ok()?.with_timezone(&Local).date_naive();
            let name = contacts.iter().find(|c| c.device_id == g.contact)?.display_name();
            Some(Ending { days: (end - today).num_days(), name, grant: g })
        })
        .collect())
}

/// "Extend by 30 days": the end becomes 30 days from today, the version rises and the
/// contact is told.
pub fn extend_30(shared: &Arc<Shared>, id: &str) -> Result<Result<Grant, GrantError>> {
    change(shared, id, ChangeGrant { until: Some(Until::Days(30)), exceptions: None })
}

/// "Let it end": the reminder goes away, the end date stays.
pub fn let_end(shared: &Shared, id: &str) -> Result<bool> {
    let done = shared.store.dismiss_reminder(id)?;
    if done {
        shared.bump();
    }
    Ok(done)
}

/// Ends a given grant now. A read that has passed its checks still finishes.
pub fn end(shared: &Arc<Shared>, id: &str) -> Result<Result<Grant, GrantError>> {
    end_as(shared, id, GrantState::Revoked)
}

fn end_as(shared: &Arc<Shared>, id: &str, state: GrantState) -> Result<Result<Grant, GrantError>> {
    let store = &shared.store;
    let Some(g) = store.given_grant(id)? else { return Ok(Err(GrantError::NoSuchGrant)) };
    if g.state != GrantState::Active {
        return Ok(Ok(g));
    }
    let exceptions = g.exceptions.clone().unwrap_or_default();
    let version = g.version + 1;
    let signed = sign_grant(shared, &GrantFields::of(&g, &exceptions, g.expires_at.as_deref()), version)?;
    store.update_given_grant(id, version, &exceptions, g.expires_at.as_deref(), state, &signed)?;
    tracing::info!(peer = %crate::http::html::short(&g.contact), label = %g.label, state = state.as_str(), "share ended");
    shared.bump();
    let grant = store.given_grant(id)?.expect("just stored");
    push(shared, &grant);
    Ok(Ok(grant))
}

/// Ends the given grants whose end has passed, by our clock, and tells the contacts.
pub fn expire_due(shared: &Arc<Shared>) -> Result<usize> {
    let due = shared.store.due_given_grants(&now())?;
    for g in &due {
        end_as(shared, &g.id, GrantState::Expired)?.ok();
    }
    Ok(due.len())
}

/// Ends every active grant through an own agent that is being deleted.
pub fn end_for_agent(shared: &Arc<Shared>, agent: &str) -> Result<()> {
    for g in shared.store.grants(GrantDirection::Given, None)? {
        if g.own_agent == agent && g.state == GrantState::Active {
            end(shared, &g.id)?.ok();
        }
    }
    Ok(())
}

pub fn spawn_sweeper(shared: Arc<Shared>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SWEEP_EVERY);
        loop {
            tick.tick().await;
            if shared.endpoint.is_closed() {
                break;
            }
            if let Err(e) = expire_due(&shared) {
                tracing::warn!("ending shares: {e:#}");
            }
            if let Err(e) = super::pin::expire(&shared) {
                tracing::error!("expiring PINs: {e:#}");
            }
            if let Err(e) = super::approvals::expire(&shared) {
                tracing::warn!("ending approvals: {e:#}");
            }
            if let Err(e) = super::summary::make_due(&shared) {
                tracing::warn!("the daily summary: {e:#}");
            }
        }
    });
}

// ---------- telling the other side ----------

/// What a grant says to the grantee now: an offer while it is active, else a revoke.
fn message_for(g: &Grant) -> Msg {
    if g.state == GrantState::Active {
        Msg::GrantOffer(GrantOffer { grant: g.signed.clone() })
    } else {
        Msg::GrantRevoke(GrantRevoke { id: g.id.clone(), version: g.version })
    }
}

/// Push for speed: one try, if a connection comes up within 10 seconds. No retry, because
/// the grantee pulls.
pub fn push(shared: &Arc<Shared>, g: &Grant) {
    let Some(device) = parse_device_id(&g.contact) else { return };
    let msg = message_for(g);
    let shared = shared.clone();
    tokio::spawn(async move {
        let peer = match tokio::time::timeout(PUSH_TIMEOUT, shared.connect(device)).await {
            Ok(Ok(peer)) => peer,
            _ => {
                tracing::debug!(peer = %device.fmt_short(), "push: not reachable, the contact pulls later");
                return;
            }
        };
        if !shared.peer_has(device, feature::GRANTS) {
            tracing::info!(peer = %device.fmt_short(), "push: the contact's Klopf does not know grants");
            peer.close();
            return;
        }
        match tokio::time::timeout(PUSH_TIMEOUT, peer.exchange(&msg)).await {
            Ok(Ok(Msg::Result(_))) => tracing::info!(peer = %device.fmt_short(), kind = msg.type_name(), "push: done"),
            other => tracing::info!(peer = %device.fmt_short(), kind = msg.type_name(), "push: no answer ({other:?})"),
        }
        peer.close();
    });
}

/// Tells the contact of a share and waits for its answer, for a share that what goes out
/// next needs: the contact's Klopf must know it before the proposal arrives. Whether the
/// contact took it. If not, the contact pulls it later, as after a [`push`].
pub async fn offer(shared: &Arc<Shared>, g: &Grant) -> bool {
    let Some(device) = parse_device_id(&g.contact) else { return false };
    let msg = message_for(g);
    let Ok(Ok(peer)) = tokio::time::timeout(PUSH_TIMEOUT, shared.connect(device)).await else {
        tracing::debug!(peer = %device.fmt_short(), "offer: not reachable, the contact pulls later");
        return false;
    };
    let took = shared.peer_has(device, feature::GRANTS)
        && matches!(tokio::time::timeout(PUSH_TIMEOUT, peer.exchange(&msg)).await, Ok(Ok(Msg::Result(_))));
    peer.close();
    took
}

/// The time of the last pull per contact, and the grants offered while a pull runs.
#[derive(Default)]
pub struct Pulls {
    last: Mutex<HashMap<EndpointId, Instant>>,
    /// Per device whose pull runs: the grants offered since it started. The full answer may
    /// have been made before them, so their absence from it says nothing.
    arrived: Mutex<HashMap<EndpointId, HashSet<String>>>,
}

impl Pulls {
    /// Whether a pull may start now, and if so, notes it.
    fn start(&self, device: EndpointId) -> bool {
        let mut map = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(&device).is_some_and(|t| t.elapsed() < PULL_EVERY) {
            return false;
        }
        map.insert(device, Instant::now());
        self.arrived.lock().unwrap_or_else(|e| e.into_inner()).insert(device, HashSet::new());
        true
    }

    /// Stores a grant `device` offered, with `store`, and notes it if a pull of the device
    /// runs. Under the same lock as [`Pulls::finish`], so a grant is either noted or already
    /// stored when the missing ones are revoked.
    fn offered<T>(&self, device: EndpointId, id: &str, store: impl FnOnce() -> T) -> T {
        let mut map = self.arrived.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ids) = map.get_mut(&device) {
            ids.insert(id.to_owned());
        }
        store()
    }

    /// Ends the pull of `device`, running `revoke` with the grants offered while it ran.
    fn finish<T>(&self, device: EndpointId, revoke: impl FnOnce(&HashSet<String>) -> T) -> T {
        let mut map = self.arrived.lock().unwrap_or_else(|e| e.into_inner());
        let ids = map.remove(&device).unwrap_or_default();
        revoke(&ids)
    }
}

/// What a pull found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pulled {
    /// The full set arrived and was applied.
    Done,
    /// The last pull was less than 60 seconds ago.
    TooSoon,
    /// The contact's Klopf does not list the feature `grants`.
    NeedsUpdate,
    Unreachable,
    NotAContact,
}

/// Pull for correctness: asks the contact for the full set of active grants it gives us, at
/// most once per 60 seconds.
pub async fn pull(shared: &Arc<Shared>, device: EndpointId) -> Result<Pulled> {
    let id = device.to_string();
    if shared.store.contact(&id)?.is_none_or(|c| c.state != ContactState::Accepted) {
        return Ok(Pulled::NotAContact);
    }
    if !shared.pulls.start(device) {
        let lacks = shared.peer_features(device).is_some_and(|f| !f.contains(&feature::GRANTS));
        return Ok(if lacks { Pulled::NeedsUpdate } else { Pulled::TooSoon });
    }
    let answer = tokio::time::timeout(PULL_TIMEOUT, async {
        let peer = shared.connect(device).await?;
        if !shared.peer_has(device, feature::GRANTS) {
            peer.close();
            return Ok(None);
        }
        let answer = peer.exchange(&Msg::GrantsList(GrantsList {})).await;
        peer.close();
        answer.map(Some)
    })
    .await;
    if !matches!(answer, Ok(Ok(Some(Msg::Grants(_))))) {
        shared.pulls.finish(device, |_| ());
    }
    match answer {
        Ok(Ok(Some(Msg::Grants(g)))) => {
            apply_full(shared, device, &g.grants)?;
            Ok(Pulled::Done)
        }
        Ok(Ok(None)) => Ok(Pulled::NeedsUpdate),
        Ok(Ok(Some(other))) => {
            tracing::debug!(peer = %device.fmt_short(), "grants.list answered with {}", other.type_name());
            Ok(Pulled::Unreachable)
        }
        Ok(Err(PeerError::Rejected(e))) => {
            tracing::debug!(peer = %device.fmt_short(), "grants.list: {}", e.code.as_str());
            Ok(Pulled::Unreachable)
        }
        _ => Ok(Pulled::Unreachable),
    }
}

/// Starts a pull in the background, if one is due. For a new connection and an opened page.
pub fn pull_soon(shared: &Arc<Shared>, device: EndpointId) {
    let shared = shared.clone();
    tokio::spawn(async move {
        if let Err(e) = pull(&shared, device).await {
            tracing::warn!("pulling shares: {e:#}");
        }
    });
}

/// Applies a full `grants` answer: every grant that passes its checks is stored, and every
/// stored active grant missing from it is marked revoked, unless it was offered while the pull
/// ran.
fn apply_full(shared: &Shared, device: EndpointId, list: &[Signed]) -> Result<()> {
    let contact = device.to_string();
    let mut ids: Vec<String> = vec![];
    let mut changed = false;
    for signed in list.iter().take(MAX_ACTIVE as usize) {
        let Some(body) = check_received(signed, &device, &shared.id()) else {
            tracing::info!(peer = %device.fmt_short(), "a received grant failed its checks");
            continue;
        };
        changed |= store_received(shared, &contact, &body, signed)? == Received::Stored;
        ids.push(body.id);
    }
    changed |= shared.pulls.finish(device, |arrived| {
        let ids: Vec<&str> = ids.iter().chain(arrived).map(String::as_str).collect();
        shared.store.revoke_received_missing(&contact, &ids)
    })? > 0;
    if changed {
        shared.bump();
        shared.tasks_wakeup.notify_one();
    }
    Ok(())
}

fn store_received(shared: &Shared, contact: &str, body: &GrantBody, signed: &Signed) -> Result<Received> {
    shared.store.store_received_grant(&ReceivedGrant {
        contact,
        id: &body.id,
        version: body.version,
        own_agent: &body.to,
        peer_agent: &body.from,
        label: &body.label,
        expires_at: body.expires.as_deref(),
        signed,
    })
}

// ---------- the responder ----------

/// Checks that `remote` is an accepted contact and within the rate limit.
pub(crate) fn admit(shared: &Shared, remote: EndpointId, id: Option<&str>) -> Option<Msg> {
    let err = |code| Msg::Error(ErrorMsg::new(code, id.map(str::to_owned)));
    match shared.store.contact(&remote.to_string()) {
        Ok(Some(c)) if c.state == ContactState::Accepted => {}
        Ok(_) => return Some(err(ErrorCode::UnknownContact)),
        Err(e) => {
            tracing::error!("grants: {e:#}");
            return Some(err(ErrorCode::Internal));
        }
    }
    if let Err(wait) = shared.rate.check(&remote.to_string()) {
        let mut e = ErrorMsg::new(ErrorCode::Busy, id.map(str::to_owned));
        e.retry_after = Some(wait);
        return Some(Msg::Error(e));
    }
    None
}

fn internal(e: anyhow::Error, id: Option<&str>) -> Msg {
    tracing::error!("grants: {e:#}");
    Msg::Error(ErrorMsg::new(ErrorCode::Internal, id.map(str::to_owned)))
}

/// `grants.list`: the full set of active grants we give to `remote`.
pub fn handle_list(shared: &Arc<Shared>, remote: EndpointId) -> Msg {
    if let Some(refusal) = admit(shared, remote, None) {
        return refusal;
    }
    if let Err(e) = expire_due(shared) {
        return internal(e, None);
    }
    match shared.store.active_given_grants(&remote.to_string()) {
        Ok(list) => Msg::Grants(Grants::new(list.into_iter().map(|g| g.signed).collect())),
        Err(e) => internal(e, None),
    }
}

/// `grant.offer`: a new or changed grant from `remote`. A grant gives the other side nothing,
/// it only records what own agents may ask for, so it needs no confirmation.
pub fn handle_offer(shared: &Shared, remote: EndpointId, offer: GrantOffer) -> Msg {
    if let Some(refusal) = admit(shared, remote, None) {
        return refusal;
    }
    let Some(body) = check_received(&offer.grant, &remote, &shared.id()) else {
        return Msg::Error(ErrorMsg::new(ErrorCode::BadRequest, None));
    };
    match shared.pulls.offered(remote, &body.id, || store_received(shared, &remote.to_string(), &body, &offer.grant)) {
        Ok(Received::Stored) => {
            tracing::info!(peer = %remote.fmt_short(), label = %body.label, version = body.version, "shared folder received");
            shared.bump();
            // A proposal may wait for the program this share brings.
            shared.tasks_wakeup.notify_one();
            Msg::Result(ResultMsg::done(&body.id))
        }
        Ok(Received::Stale) => Msg::Result(ResultMsg::done(&body.id)),
        Err(e) => internal(e, Some(&body.id)),
    }
}

/// `grant.revoke`: `remote` ended a grant.
pub fn handle_revoke(shared: &Shared, remote: EndpointId, revoke: GrantRevoke) -> Msg {
    let id = revoke.id.as_str();
    if let Some(refusal) = admit(shared, remote, Some(id)) {
        return refusal;
    }
    if !crate::proto::grant::valid_grant_id(id) {
        return Msg::Error(ErrorMsg::new(ErrorCode::BadRequest, Some(id.to_owned())));
    }
    match shared.store.revoke_received_grant(&remote.to_string(), id, revoke.version) {
        Ok(changed) => {
            if changed {
                tracing::info!(peer = %remote.fmt_short(), "shared folder ended by the contact");
                shared.bump();
            }
            Msg::Result(ResultMsg::done(id))
        }
        Err(e) => internal(e, Some(id)),
    }
}

// ---------- the folder picker and the summary ----------

/// One folder for the picker: its sub-folders, and its files when asked. Names only, hidden
/// entries and links left out.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderListing {
    pub path: String,
    pub parent: Option<String>,
    pub folders: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
}

/// Lists a local folder for the picker. `None` starts at the home directory.
pub fn list_folder(path: Option<&str>, files: bool) -> Option<FolderListing> {
    let path = match path.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => super::settings::home_dir()?,
    };
    if !path.is_absolute() {
        return None;
    }
    let path = fs::canonicalize(&path).ok()?;
    let (mut folders, mut names) = (vec![], vec![]);
    for e in fs::read_dir(&path).ok()?.flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_owned) else { continue };
        if name.starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => folders.push(name),
            Ok(t) if t.is_file() && files => names.push(name),
            _ => {}
        }
    }
    folders.sort();
    names.sort();
    Some(FolderListing {
        path: path.to_str()?.to_owned(),
        parent: path.parent().and_then(Path::to_str).map(str::to_owned),
        folders,
        files: files.then_some(names),
    })
}

/// What a share will hold: files and folders after exceptions and name rules, and how many
/// entries are left out because of their names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub files: u64,
    /// The shared folder itself included.
    pub folders: u64,
    /// Counting stopped at 10,000 files.
    pub more: bool,
    pub skipped: u64,
}

/// Counts what a share holds, as `documents.list` would show it: no links, no names that
/// break the rules, nothing at or below a `hide` exception, no path past the limits.
pub fn summarize(folder: &Path, exceptions: &[Exception]) -> Summary {
    let hidden: Vec<Vec<&str>> =
        exceptions.iter().filter(|e| e.mode == ExceptionMode::Hide).filter_map(|e| path::segments(&e.path)).collect();
    let mut s = Summary { folders: 1, ..Default::default() };
    // Depth first, with the relative path of each folder.
    let mut todo: Vec<(PathBuf, Vec<String>)> = vec![(folder.to_path_buf(), vec![])];
    while let Some((dir, rel)) = todo.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() || !(t.is_dir() || t.is_file()) {
                continue;
            }
            let Some(name) = e.file_name().to_str().map(str::to_owned).filter(|n| path::valid_segment(n)) else {
                s.skipped += 1;
                continue;
            };
            let mut child = rel.clone();
            child.push(name);
            let segs: Vec<&str> = child.iter().map(String::as_str).collect();
            if hidden.iter().any(|h| path::at_or_below(&segs, h)) || !path::valid_path(&child.join("/")) {
                continue;
            }
            if t.is_dir() {
                s.folders += 1;
                todo.push((e.path(), child));
            } else {
                s.files += 1;
                if s.files >= COUNT_LIMIT {
                    s.more = true;
                    return s;
                }
            }
        }
    }
    s
}

/// The inbox folder: the setting `inbox_dir`, or `Klopf` in the home directory.
pub fn inbox_dir_setting(shared: &Shared) -> PathBuf {
    super::settings::inbox_dir(&shared.store)
}

/// Whether a received or given grant shows on the contact page: active ones, and ended ones
/// for 30 days.
pub fn listed(g: &Grant) -> bool {
    if g.state == GrantState::Active {
        return true;
    }
    let ended = g.ended_at.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok());
    ended.is_some_and(|t| Utc::now().signed_duration_since(t).to_std().is_ok_and(|d| d < ENDED_LISTED))
}

/// The setting key for the inbox folder, for the settings module.
pub const INBOX_KEY: &str = keys::INBOX_DIR;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    // ---------- a push that overtakes a pull ----------

    fn device(n: u8) -> EndpointId {
        iroh::SecretKey::from_bytes(&[n; 32]).public()
    }

    /// A grant offered while a pull of its device runs is kept out of "missing": the full answer
    /// may have been made before the grant.
    #[test]
    fn a_grant_offered_during_a_pull_is_not_missing_from_it() {
        let pulls = Pulls::default();
        let (ben, carl) = (device(1), device(2));
        // No pull runs: nothing is noted.
        pulls.offered(ben, "g-0", || ());
        assert!(pulls.start(ben));
        pulls.offered(ben, "g-1", || ());
        pulls.offered(carl, "g-2", || ());
        let kept = pulls.finish(ben, |arrived| arrived.clone());
        assert_eq!(kept, ["g-1".to_owned()].into_iter().collect());
        // Finished: the next offer is not noted, and the next answer revokes what is missing.
        pulls.offered(ben, "g-3", || ());
        assert!(pulls.finish(ben, |arrived| arrived.is_empty()));
    }

    // ---------- end dates in local time ----------

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn thirty_days_end_at_the_end_of_the_day_in_local_time() {
        // The spec's example: shared on 7 December 2026 in Berlin (UTC+1).
        let berlin = FixedOffset::east_opt(3600).unwrap();
        assert_eq!(
            expires_at(Until::Days(30), d(2026, 12, 7), &berlin).unwrap().as_deref(),
            Some("2027-01-06T22:59:59Z")
        );
        let utc = FixedOffset::east_opt(0).unwrap();
        assert_eq!(expires_at(Until::Days(7), d(2026, 12, 7), &utc).unwrap().as_deref(), Some("2026-12-14T23:59:59Z"));
        let new_york = FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(
            expires_at(Until::Days(90), d(2026, 12, 7), &new_york).unwrap().as_deref(),
            Some("2027-03-08T04:59:59Z")
        );
    }

    #[test]
    fn a_date_ends_that_day_and_no_end_has_none() {
        let tokyo = FixedOffset::east_opt(9 * 3600).unwrap();
        assert_eq!(
            expires_at(Until::Date(d(2027, 1, 6)), d(2026, 12, 7), &tokyo).unwrap().as_deref(),
            Some("2027-01-06T14:59:59Z")
        );
        assert_eq!(
            expires_at(Until::Date(d(2026, 12, 7)), d(2026, 12, 7), &tokyo).unwrap().as_deref(),
            Some("2026-12-07T14:59:59Z"),
            "today works"
        );
        assert_eq!(expires_at(Until::Date(d(2026, 12, 6)), d(2026, 12, 7), &tokyo), Err(GrantError::DatePassed));
        assert_eq!(expires_at(Until::NoEnd, d(2026, 12, 7), &tokyo), Ok(None));
    }

    #[test]
    fn dates_from_the_api() {
        assert_eq!(parse_until(Some("2027-01-06")), Ok(Until::Date(d(2027, 1, 6))));
        assert_eq!(parse_until(None), Ok(Until::NoEnd));
        assert_eq!(parse_until(Some("06.01.2027")), Err(GrantError::BadDate));
        assert_eq!(parse_until(Some("2027-02-30")), Err(GrantError::BadDate));
    }

    // ---------- folders that cannot be shared ----------

    struct Tree {
        _dir: tempfile::TempDir,
        root: PathBuf,
        protected: Protected,
    }

    fn tree() -> Tree {
        // The default name of a temporary folder starts with a dot, which would make it hidden.
        let dir = tempfile::Builder::new().prefix("klopf-test").tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        for p in ["home/docs/receipts", "home/.secret/x", "data/klopf", "home/Klopf/Anna"] {
            fs::create_dir_all(root.join(p)).unwrap();
        }
        fs::write(root.join("home/docs/file.pdf"), b"x").unwrap();
        let protected =
            Protected { home: Some(root.join("home")), own: vec![root.join("data/klopf"), root.join("home/Klopf")] };
        Tree { _dir: dir, root, protected }
    }

    #[test]
    fn an_ordinary_folder_can_be_shared_in_canonical_form() {
        let t = tree();
        assert_eq!(
            check_folder(&t.root.join("home/docs/receipts"), &t.protected),
            Ok(t.root.join("home/docs/receipts"))
        );
        // A path with `..` that stays an ordinary folder is stored canonical.
        assert_eq!(
            check_folder(&t.root.join("home/docs/receipts/../receipts"), &t.protected),
            Ok(t.root.join("home/docs/receipts"))
        );
    }

    #[test]
    fn the_root_of_the_file_system() {
        assert_eq!(check_folder(Path::new("/"), &Protected::default()), Err(Forbidden::Disk));
    }

    #[test]
    fn the_home_directory_itself() {
        let t = tree();
        assert_eq!(check_folder(&t.root.join("home"), &t.protected), Err(Forbidden::Home));
        assert_eq!(check_folder(&t.root.join("home/docs/.."), &t.protected), Err(Forbidden::Home));
    }

    #[test]
    fn klopf_folders_inside_and_around() {
        let t = tree();
        for p in ["data/klopf", "home/Klopf", "home/Klopf/Anna", "data"] {
            assert_eq!(check_folder(&t.root.join(p), &t.protected), Err(Forbidden::Klopf), "{p}");
        }
    }

    #[test]
    fn hidden_folders() {
        let t = tree();
        assert_eq!(check_folder(&t.root.join("home/.secret"), &t.protected), Err(Forbidden::Hidden));
        assert_eq!(check_folder(&t.root.join("home/.secret/x"), &t.protected), Err(Forbidden::Hidden));
    }

    #[test]
    fn not_a_folder() {
        let t = tree();
        for p in ["home/docs/file.pdf", "home/missing"] {
            assert_eq!(check_folder(&t.root.join(p), &t.protected), Err(Forbidden::NotAFolder), "{p}");
        }
        assert_eq!(check_folder(Path::new("home/docs"), &t.protected), Err(Forbidden::NotAFolder), "relative");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.root.join("home/docs/receipts"), t.root.join("home/link")).unwrap();
            assert_eq!(check_folder(&t.root.join("home/link"), &t.protected), Err(Forbidden::NotAFolder));
        }
    }

    #[test]
    fn exceptions_are_checked() {
        let ask = |p: &str| Exception { path: p.into(), mode: ExceptionMode::Ask };
        assert_eq!(check_exceptions(&[ask("private/")]).unwrap(), [ask("private")]);
        for bad in ["", "/", "../x", "/etc", "a//b", ".git", "a\\b"] {
            assert_eq!(check_exceptions(&[ask(bad)]), Err(GrantError::BadPath), "{bad}");
        }
        let many: Vec<_> = (0..21).map(|i| ask(&format!("f{i}"))).collect();
        assert_eq!(check_exceptions(&many), Err(GrantError::TooManyExceptions));
        let hide = Exception { path: "private".into(), mode: ExceptionMode::Hide };
        assert_eq!(check_exceptions(&[ask("private"), hide.clone()]).unwrap(), [hide], "the last mode wins");
    }

    #[test]
    fn the_summary_counts_what_is_shared() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for p in ["2026/11", "private", "skip"] {
            fs::create_dir_all(root.join(p)).unwrap();
        }
        for f in
            ["a.pdf", "2026/b.pdf", "2026/11/c.pdf", "private/d.pdf", "skip/e.pdf", ".hidden", "CON.txt", "bad:name"]
        {
            fs::write(root.join(f), b"x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("a.pdf"), root.join("link.pdf")).unwrap();
        let ex = [
            Exception { path: "skip".into(), mode: ExceptionMode::Hide },
            Exception { path: "private".into(), mode: ExceptionMode::Ask },
        ];
        let s = summarize(root, &ex);
        // a, b, c and d; skip is hidden, the link is not shared, three names break the rules.
        assert_eq!(s, Summary { files: 4, folders: 4, more: false, skipped: 3 });
    }
}
