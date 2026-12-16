//! Files and apps (SPEC-APPS, "Files"): the folders an app may read, and the text files it
//! gives a contact.
//!
//! Reading needs two people: the contact shared the folder with the app's agent or with all
//! agents, and the person ticked it for the app. A file an app gives is written by Klopf into
//! `apps/<agent>/<contact>` in the data directory and shared from there. While its message is
//! held, the file is in the database only, where no share reaches it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use chrono::Utc;

use super::{
    Shared,
    apps::AppError,
    asks,
    fetches::{self, StartError},
    files, grants, messages,
    messages::{SendError, normalize_time, parse_target},
    typecheck::{self, Group},
    written::private_dir,
};
use crate::{
    http::text,
    proto::{msg::new_id, path::valid_segment},
    store::{Contact, Fetch, FetchState, Grant, Lookup, Message, valid_agent_name},
};

/// The largest file an app can give a contact, in bytes.
pub const MAX_GIVEN: usize = 100_000;
/// The longest name of one, so that a number still fits.
const MAX_NAME: usize = 200;
/// A file that arrived after the app stopped waiting is kept for it this long.
const KEPT_FOR_APP: Duration = Duration::from_secs(24 * 3600);
const DIR: &str = "apps";

// ---------- folders an app may read ----------

/// A folder a contact shares with an app's agent or with all agents.
#[derive(Debug, Clone)]
pub struct Folder {
    pub grant: Grant,
    /// Whether the person ticked it for the app.
    pub on: bool,
}

/// The folders the person can tick for an app: of contacts it knows, and shared now.
pub fn offered(shared: &Shared, app: &str) -> Result<Vec<Folder>> {
    let now = Utc::now();
    let mut found = shared.store.app_folders(app)?;
    found.retain(|(g, _)| g.expires_at.as_deref().is_none_or(|e| normalize_time(e).is_some_and(|e| e > now)));
    Ok(found.into_iter().map(|(grant, on)| Folder { grant, on }).collect())
}

/// The folders an app may read now.
pub fn ticked(shared: &Shared, app: &str) -> Result<Vec<Grant>> {
    Ok(offered(shared, app)?.into_iter().filter(|f| f.on).map(|f| f.grant).collect())
}

/// Ticks a folder for an app, or takes the tick away.
pub fn tick(shared: &Shared, app: &str, contact: &str, grant: &str, on: bool) -> Result<Result<(), AppError>> {
    if !shared.store.is_app(app)? {
        return Ok(Err(AppError::NoSuchApp));
    }
    if on && !offered(shared, app)?.iter().any(|f| f.grant.contact == contact && f.grant.id == grant) {
        return Ok(Err(AppError::NoSuchFolder));
    }
    shared.store.set_app_folder(app, contact, grant, on)?;
    tracing::info!(app, on, "a folder for an app");
    shared.bump();
    Ok(Ok(()))
}

/// As [`tick`], for a folder written `contact/agent/share`, or `contact/share` for one the
/// contact's person shares.
pub fn tick_named(shared: &Shared, app: &str, folder: &str, on: bool) -> Result<Result<(), AppError>> {
    if !shared.store.is_app(app)? {
        return Ok(Err(AppError::NoSuchApp));
    }
    let named = folder.trim().rsplit_once('/').and_then(|(from, share)| Some((parse_target(from)?, share)));
    let Some(((contact, agent), share)) = named else { return Ok(Err(AppError::BadFolder)) };
    let contact = match shared.store.find_contact(contact)? {
        Lookup::Found(c) => c.device_id,
        Lookup::NotFound => return Ok(Err(AppError::NoSuchContact)),
        Lookup::Ambiguous => return Ok(Err(AppError::Ambiguous)),
    };
    let found = offered(shared, app)?
        .into_iter()
        .find(|f| f.grant.contact == contact && f.grant.peer_agent == agent && f.grant.label == share);
    match found {
        Some(f) => tick(shared, app, &contact, &f.grant.id, on),
        None => Ok(Err(AppError::NoSuchFolder)),
    }
}

// ---------- reading ----------

/// Gets a file of a ticked folder for an app and waits up to `limit`. The same call goes on
/// where one before it stopped waiting. The caller says [`Store::app_read_given`] once the app
/// has the answer.
///
/// [`Store::app_read_given`]: crate::store::Store::app_read_given
pub async fn read(
    shared: &Shared,
    app: &str,
    grant: &Grant,
    path: &str,
    limit: Duration,
) -> Result<Result<Fetch, StartError>> {
    let since = super::linking::before(KEPT_FOR_APP);
    let f = match shared.store.app_read(app, grant, path, &since)? {
        Some(f) => f,
        None => match fetches::start_as(shared, app, grant, path)? {
            Ok(f) => {
                shared.store.note_app_read(app, f.seq)?;
                f
            }
            Err(e) => return Ok(Err(e)),
        },
    };
    Ok(Ok(fetches::wait_for(shared, f.seq, limit).await?.unwrap_or(f)))
}

/// The bytes of a fetched file, if it still is what was fetched: the person may have changed
/// it since, and that is theirs.
pub fn bytes_of(f: &Fetch) -> Option<Vec<u8>> {
    if f.state != FetchState::Done {
        return None;
    }
    let bytes = std::fs::read(f.local_path.as_deref()?).ok()?;
    (Some(crate::tasks::sha256_hex(&bytes)) == f.sha256).then_some(bytes)
}

// ---------- files an app gives a contact ----------

/// The name of the share. The name of an agent may be as long as that of a share.
pub fn label(app: &str) -> String {
    let mut l = format!("from-{app}");
    l.truncate(32);
    l
}

/// Whether an app may give a file with this name and text: what a contact with the default
/// settings would take as text.
pub fn check(name: &str, text: &str) -> Result<(), &'static str> {
    if !valid_segment(name) || name.len() > MAX_NAME {
        return Err(text::APP_FILE_BAD_NAME);
    }
    if !typecheck::is_text_name(name) {
        return Err(text::APP_FILE_BAD_TYPE);
    }
    if text.len() > MAX_GIVEN {
        return Err(text::APP_FILE_TOO_LARGE);
    }
    typecheck::check(name, text.as_bytes(), &[Group::Documents]).map_err(|_| text::APP_FILE_NO_TEXT)
}

/// The folder of one app. The names of agents hold letters, digits and dashes.
fn app_dir(shared: &Shared, app: &str) -> Option<PathBuf> {
    valid_agent_name(app).then(|| shared.data_dir.join(DIR).join(app))
}

/// The folder of an app for one contact. A device ID is letters and digits.
fn dir(shared: &Shared, app: &str, device_id: &str) -> Option<PathBuf> {
    let plain = !device_id.is_empty() && device_id.bytes().all(|b| b.is_ascii_alphanumeric());
    Some(app_dir(shared, app)?.join(plain.then_some(device_id)?))
}

/// `report.csv` as `report-2.csv`.
fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}-{n}.{ext}"),
        None => format!("{name}-{n}"),
    }
}

/// Writes a file beside the contact's folder and moves it in, so that nobody reads half of it.
/// A name that is taken gets a number. Returns the name it has.
fn write(app_dir: &Path, dir: &Path, name: &str, text: &str) -> Result<String> {
    let free = (1..=9999)
        .map(|n| if n == 1 { name.to_owned() } else { numbered(name, n) })
        .find(|n| dir.join(n).symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
        .context("too many files with this name")?;
    let tmp = app_dir.join(format!(".{}", new_id()));
    files::create_private(&tmp, text.as_bytes())?;
    if let Err(e) = std::fs::rename(&tmp, dir.join(&free)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("placing a file in {}", dir.display()));
    }
    Ok(free)
}

/// A file in the folder a contact reads.
struct Placed {
    name: String,
    /// The share, if it is new: the contact hears of it before the message goes out.
    new_share: Option<Grant>,
}

/// Puts a file into the contact's folder and shares that. The caller holds `apps.sending`, so
/// that "Disconnect" comes before or after it, and no name is given twice.
fn place(shared: &Arc<Shared>, app: &str, contact: &Contact, name: &str, text: &str) -> Result<Result<Placed, String>> {
    let Some(app) = shared.store.app(app)? else { return Ok(Err(text::APP_FILE_NO_APP.into())) };
    let (Some(above), Some(dir)) = (app_dir(shared, &app.name), dir(shared, &app.name, &contact.device_id)) else {
        return Ok(Err(text::NO_SUCH_CONTACT.into()));
    };
    private_dir(&shared.data_dir.join(DIR))?;
    private_dir(&above)?;
    private_dir(&dir)?;
    let name = write(&above, &dir, name, text)?;
    let shared_now = grants::share_from_app(shared, contact, &app, &dir);
    if !matches!(shared_now, Ok(Ok(_))) {
        take_back(shared, &app.name, &contact.device_id, &name);
    }
    Ok(match shared_now? {
        Ok(new_share) => Ok(Placed { name, new_share }),
        Err(e) => Err(e.to_string()),
    })
}

fn take_back(shared: &Shared, app: &str, device_id: &str, name: &str) {
    let Some(dir) = dir(shared, app, device_id).filter(|_| valid_segment(name)) else { return };
    remove(std::fs::remove_file(dir.join(name)), name);
}

fn remove(done: std::io::Result<()>, what: &str) {
    match done {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("removing {what} of an app: {e}"),
    }
}

/// "Disconnect": the folder of an app goes. Its shares have ended before.
pub fn forget_app(shared: &Shared, app: &str) {
    if let Some(dir) = app_dir(shared, app) {
        remove(std::fs::remove_dir_all(dir), "the folder");
    }
}

/// What apps gave a contact that is removed or blocked goes with it.
pub fn forget_contact(shared: &Shared, device_id: &str) {
    let Ok(apps) = std::fs::read_dir(shared.data_dir.join(DIR)) else { return };
    for app in apps.flatten() {
        if let Some(dir) = app.file_name().to_str().and_then(|a| dir(shared, a, device_id)) {
            remove(std::fs::remove_dir_all(dir), "the folder");
        }
    }
}

/// A message of an app to a contact it knows, with a file if there is one.
pub struct Outgoing<'a> {
    pub app: &'a str,
    pub contact: &'a Contact,
    /// `device ID/agent`.
    pub to: &'a str,
    pub text: &'a str,
    pub reply_to: Option<&'a str>,
    pub deadline: Option<Duration>,
    /// Its name and its text.
    pub file: Option<(&'a str, &'a str)>,
}

/// Why an app's message did not go out.
pub enum Refusal {
    Send(SendError),
    Said(String),
}

impl From<SendError> for Refusal {
    fn from(e: SendError) -> Refusal {
        Refusal::Send(e)
    }
}

fn over_limit(shared: &Shared, app: &str) -> Result<Option<Refusal>> {
    let hour_ago = super::linking::before(Duration::from_secs(3600));
    let limit = shared.store.limit()?;
    Ok((shared.store.written_since(app, &hour_ago)? >= limit).then(|| Refusal::Said(text::app_limit(limit))))
}

/// Sends a message of an app, or holds it. A file goes into the contact's folder first and the
/// contact hears of a new share before the message; with a held message it waits too.
pub async fn send(shared: &Arc<Shared>, m: &Outgoing<'_>) -> Result<Result<Message, Refusal>> {
    let Some((name, file)) = m.file else {
        let _one = shared.apps.sending();
        if let Some(no) = over_limit(shared, m.app)? {
            return Ok(Err(no));
        }
        let sent = messages::send_with_ref(shared, m.app, m.to, m.text, m.reply_to, None, m.deadline)?;
        return Ok(sent.map_err(Refusal::from));
    };
    if let Err(why) = check(name, file) {
        return Ok(Err(Refusal::Said(why.into())));
    }
    // Before anything is written.
    if m.text.trim().is_empty() {
        return Ok(Err(SendError::Empty.into()));
    }
    if let Some(no) = over_limit(shared, m.app)? {
        return Ok(Err(no));
    }
    let held = |shared: &Shared| asks::held_for(shared, m.contact, m.app);
    let mut placed = None;
    if !matches!(held(shared)?, Ok(true)) {
        let put = {
            let _one = shared.apps.sending();
            place(shared, m.app, m.contact, name, file)?
        };
        let p = match put {
            Ok(p) => p,
            Err(why) => return Ok(Err(Refusal::Said(why))),
        };
        if let Some(g) = &p.new_share {
            grants::offer(shared, g).await;
        }
        placed = Some(p.name);
    }
    let _one = shared.apps.sending();
    // Turned on meanwhile: then the file waits after all.
    if matches!(held(shared)?, Ok(true))
        && let Some(name) = placed.take()
    {
        take_back(shared, m.app, &m.contact.device_id, &name);
    }
    let label = label(m.app);
    let file_ref = placed.as_deref().map(|name| (label.as_str(), name));
    let sent = match over_limit(shared, m.app)? {
        Some(no) => Err(no),
        // Disconnected, or the contact unticked, while its computer heard of the share.
        None if !shared.store.agent(m.app)?.is_some_and(|a| a.visible_to_contact(&m.contact.device_id)) => {
            Err(SendError::AgentHidden.into())
        }
        None => messages::send_with_app_file(shared, m.app, m.to, m.text, m.reply_to, file_ref, m.deadline)?
            .map_err(Refusal::from),
    };
    match (&sent, &placed) {
        (Ok(sent), None) => shared.store.hold_file(sent.seq, name, file)?,
        (Err(_), Some(name)) => take_back(shared, m.app, &m.contact.device_id, name),
        _ => {}
    }
    Ok(sent)
}

/// "Send" for a held message: its file, if it has one, goes into the contact's folder, and the
/// message points to it. `Err` is a sentence for the person, and everything stays as it was.
pub(super) async fn release(shared: &Arc<Shared>, seq: i64) -> Result<Result<(), String>> {
    let new_share = {
        let _one = shared.apps.sending();
        let Some((name, file)) = shared.store.held_file(seq)? else { return Ok(Ok(())) };
        let Some(m) = shared.store.message(seq)? else { return Ok(Ok(())) };
        let Some(contact) = shared.store.contact(&m.contact)? else {
            return Ok(Err(text::NO_SUCH_CONTACT.into()));
        };
        let p = match place(shared, &m.from_agent, &contact, &name, &file)? {
            Ok(p) => p,
            Err(why) => return Ok(Err(why)),
        };
        if !shared.store.held_file_placed(seq, &label(&m.from_agent), &p.name)? {
            take_back(shared, &m.from_agent, &contact.device_id, &p.name);
        }
        p.new_share
    };
    if let Some(g) = &new_share {
        grants::offer(shared, g).await;
    }
    Ok(Ok(()))
}

/// Takes the file of a message out of the contact's folder if the person discarded the message
/// while it was about to go.
pub(super) fn clear(shared: &Shared, seq: i64) -> Result<()> {
    let Some(m) = shared.store.message(seq)? else { return Ok(()) };
    let stopped = m.state == "expired" || m.error.as_deref() == Some("discarded");
    if let (true, Some(l), Some(name)) = (stopped, &m.ref_label, &m.ref_path)
        && *l == label(&m.from_agent)
        && shared.store.is_app(&m.from_agent)?
    {
        take_back(shared, &m.from_agent, &m.contact, name);
    }
    Ok(())
}

/// Whether the share an incoming message points into is one the app may read.
pub fn folder_of_note<'a>(ticked: &'a [Grant], m: &Message) -> Option<&'a Grant> {
    let label = m.ref_label.as_deref()?;
    let with_label = || ticked.iter().filter(|g| g.contact == m.contact && g.label == label);
    with_label().find(|g| g.peer_agent == m.from_agent).or_else(|| with_label().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_text_file_with_a_plain_name_goes_out() {
        for ok in ["summary.csv", "Notes of Monday.md", "a.b.txt", "data.JSON"] {
            assert_eq!(check(ok, "a,b\n1,2\n"), Ok(()), "{ok}");
        }
        for bad in ["a/b.txt", "../a.txt", ".hidden.txt", "a\\b.txt", "", "a\u{202E}b.txt", "a\n.txt"] {
            assert_eq!(check(bad, "x"), Err(text::APP_FILE_BAD_NAME), "{bad:?}");
        }
        for bad in ["a.pdf", "a.sh", "a.html", "README", "a.txt.exe"] {
            assert_eq!(check(bad, "x"), Err(text::APP_FILE_BAD_TYPE), "{bad}");
        }
        assert_eq!(check("a.txt", "a\0b"), Err(text::APP_FILE_NO_TEXT));
        assert_eq!(check("a.txt", "%PDF-1.4"), Err(text::APP_FILE_NO_TEXT));
        assert_eq!(check("a.txt", &"x".repeat(MAX_GIVEN)), Ok(()));
        assert_eq!(check("a.txt", &"x".repeat(MAX_GIVEN + 1)), Err(text::APP_FILE_TOO_LARGE));
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let above = tempfile::tempdir().unwrap();
        let dir = above.path().join("ben");
        std::fs::create_dir(&dir).unwrap();
        for (text, want) in [("1", "a.csv"), ("2", "a-2.csv"), ("3", "a-3.csv")] {
            assert_eq!(write(above.path(), &dir, "a.csv", text).unwrap(), want);
            assert_eq!(std::fs::read_to_string(dir.join(want)).unwrap(), text);
        }
        assert_eq!(std::fs::read_dir(above.path()).unwrap().count(), 1, "nothing is left beside the folder");
    }

    #[test]
    fn the_share_has_a_name_however_long_the_apps_is() {
        assert_eq!(label("claude-app"), "from-claude-app");
        assert!(crate::proto::grant::valid_label(&label(&"a".repeat(32))));
    }
}
