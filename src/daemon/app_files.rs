//! Files and apps (SPEC-APPS, "Files"): the folders an app may read, and the files it
//! gives a contact.
//!
//! An app reads what contacts ticked for it share with its agent or with all agents. A file an app gives is written by Klopf into
//! `apps/<agent>/<contact>` in the data directory and shared from there. While its message is
//! held, the file is in the database only, where no share reaches it. The app itself writes text
//! files; any other comes from the person, who attaches it to a card, and arrives in pieces.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use chrono::Utc;

use super::{
    Shared, asks,
    fetches::{self, StartError},
    files, grants, messages,
    messages::{SendError, normalize_time},
    typecheck::{self, DEFAULT_GROUPS, Group},
    written::private_dir,
};
use crate::{
    http::text,
    proto::{msg::new_id, path::valid_segment},
    store::{Contact, Fetch, FetchState, Grant, Message, valid_agent_name},
};

/// The largest file an app can give a contact, in bytes.
pub const MAX_GIVEN: usize = 100_000;
/// The largest file a person can attach to a card: the most a contact's Klopf fetches.
pub const MAX_ATTACHED: usize = super::serve::MAX_READ as usize;
/// The size of a piece of one. Base64 makes 131,072 characters of it.
pub const PIECE: usize = 96 * 1024;
/// How many files of one app may be on their way at the same time. The oldest gives way.
const MAX_UPLOADS: usize = 2;
/// A file whose message never came is dropped after this time.
const UPLOAD_KEPT: Duration = Duration::from_secs(600);
/// How much the files one app gave may take here, with those that wait for "Send".
pub const MAX_KEPT: u64 = 500 * 1024 * 1024;
/// The longest name of one, so that a number still fits.
const MAX_NAME: usize = 200;
/// A file that arrived after the app stopped waiting is kept for it this long.
const KEPT_FOR_APP: Duration = Duration::from_secs(24 * 3600);
const DIR: &str = "apps";

// ---------- folders an app may read ----------

/// The folders an app may read now: those that contacts it knows share with it or with all agents.
pub fn folders(shared: &Shared, app: &str) -> Result<Vec<Grant>> {
    let now = Utc::now();
    let mut found = shared.store.app_folders(app)?;
    found.retain(|g| g.expires_at.as_deref().is_none_or(|e| normalize_time(e).is_some_and(|e| e > now)));
    Ok(found)
}

// ---------- reading ----------

/// Gets a file of a folder the app may read, for an app and waits up to `limit`. The same call goes on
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

/// Whether a file the person attached may go out: what a contact with the default settings takes.
pub fn check_attached(name: &str, bytes: &[u8]) -> Result<(), &'static str> {
    check_announced(name, bytes.len())?;
    typecheck::check(name, bytes, &DEFAULT_GROUPS).map_err(|_| text::CARD_FILE_BAD_CONTENT)
}

/// The same before the content is there.
fn check_announced(name: &str, size: usize) -> Result<(), &'static str> {
    if !valid_segment(name) || name.len() > MAX_NAME {
        return Err(text::CARD_FILE_BAD_NAME);
    }
    if typecheck::group_of(name).is_none_or(|g| !DEFAULT_GROUPS.contains(&g)) {
        return Err(text::CARD_FILE_BAD_TYPE);
    }
    match size {
        0 => Err(text::CARD_FILE_EMPTY),
        n if n > MAX_ATTACHED => Err(text::CARD_FILE_TOO_LARGE),
        _ => Ok(()),
    }
}

/// A file on its way from a card, in memory only.
pub(super) struct Upload {
    id: String,
    app: String,
    name: String,
    bytes: Vec<u8>,
    /// Which pieces are there.
    there: Vec<bool>,
    touched: Instant,
}

impl Upload {
    fn fresh(&self) -> bool {
        self.touched.elapsed() < UPLOAD_KEPT
    }
}

/// Drops the files whose message never came. The outbox calls it at least every 30 seconds.
pub fn drop_old_uploads(shared: &Shared) {
    shared.apps.uploads.lock().unwrap_or_else(|e| e.into_inner()).retain(Upload::fresh);
}

/// Takes one piece of a file. Without `upload` it begins a new one. Returns its ID.
pub fn take_piece(
    shared: &Shared,
    app: &str,
    upload: Option<&str>,
    (name, size): (&str, usize),
    offset: usize,
    piece: &[u8],
) -> Result<String, &'static str> {
    let mut all = shared.apps.uploads.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(Upload::fresh);
    let at = match upload {
        Some(id) => all.iter().position(|u| u.app == app && u.id == id).ok_or(text::CARD_FILE_LOST)?,
        None => {
            check_announced(name, size)?;
            let of_app = all.iter().filter(|u| u.app == app).count();
            if of_app >= MAX_UPLOADS
                && let Some(oldest) = all.iter().position(|u| u.app == app)
            {
                all.remove(oldest);
            }
            let there = vec![false; size.div_ceil(PIECE)];
            let (id, app, name) = (new_id(), app.to_owned(), name.to_owned());
            all.push(Upload { id, app, name, bytes: vec![0; size], there, touched: Instant::now() });
            all.len() - 1
        }
    };
    let u = &mut all[at];
    let end = u.bytes.len().min(offset.saturating_add(PIECE));
    if !offset.is_multiple_of(PIECE) || offset >= end || piece.len() != end - offset {
        return Err(text::CARD_FILE_LOST);
    }
    u.bytes[offset..end].copy_from_slice(piece);
    u.there[offset / PIECE] = true;
    u.touched = Instant::now();
    Ok(u.id.clone())
}

/// The name and the content of a file that is all there. It is gone from here afterwards.
pub fn take_upload(shared: &Shared, app: &str, id: &str) -> Option<(String, Vec<u8>)> {
    let mut all = shared.apps.uploads.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(Upload::fresh);
    let at = all.iter().position(|u| u.app == app && u.id == id)?;
    let u = all.remove(at);
    u.there.iter().all(|t| *t).then_some((u.name, u.bytes))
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
fn write(app_dir: &Path, dir: &Path, name: &str, bytes: &[u8]) -> Result<String> {
    let free = (1..=9999)
        .map(|n| if n == 1 { name.to_owned() } else { numbered(name, n) })
        .find(|n| dir.join(n).symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
        .context("too many files with this name")?;
    let tmp = app_dir.join(format!(".{}", new_id()));
    files::create_private(&tmp, bytes)?;
    if let Err(e) = std::fs::rename(&tmp, dir.join(&free)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("placing a file in {}", dir.display()));
    }
    Ok(free)
}

/// Without a share the folder for a contact goes: the person stopped it, or it ended with an
/// earlier key. What it held stays closed, and a new share begins with the next file. The caller
/// holds `apps.sending`.
fn forget_closed(shared: &Shared, app: &str, device_id: &str) -> Result<()> {
    let shared_now = shared.store.active_given_grants(device_id)?.iter().any(|g| g.own_agent == app);
    if let Some(dir) = dir(shared, app, device_id).filter(|_| !shared_now) {
        remove(std::fs::remove_dir_all(dir), "the folder");
    }
    Ok(())
}

/// A file in the folder a contact reads.
struct Placed {
    name: String,
    /// The share, if it is new: the contact hears of it before the message goes out.
    new_share: Option<Grant>,
}

/// Puts a file into the contact's folder and shares that. The caller holds `apps.sending`, so
/// that "Disconnect" comes before or after it, and no name is given twice.
fn place(
    shared: &Arc<Shared>,
    app: &str,
    contact: &Contact,
    name: &str,
    bytes: &[u8],
) -> Result<Result<Placed, String>> {
    let Some(app) = shared.store.app(app)? else { return Ok(Err(text::APP_FILE_NO_APP.into())) };
    let (Some(above), Some(dir)) = (app_dir(shared, &app.name), dir(shared, &app.name, &contact.device_id)) else {
        return Ok(Err(text::NO_SUCH_CONTACT.into()));
    };
    forget_closed(shared, &app.name, &contact.device_id)?;
    private_dir(&shared.data_dir.join(DIR))?;
    private_dir(&above)?;
    private_dir(&dir)?;
    let name = write(&above, &dir, name, bytes)?;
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

/// Ends what is on its way from an app to contacts it is no longer for, and takes the files of
/// those messages back. The caller holds `apps.sending`.
pub(super) fn stop(shared: &Shared, app: &str) -> Result<()> {
    let stopped = shared.store.stop_app(app)?;
    for seq in &stopped {
        clear(shared, *seq)?;
    }
    if !stopped.is_empty() {
        tracing::info!(app, n = stopped.len(), "messages of an app stopped");
        shared.outbox_changed.send_modify(|n| *n += 1);
    }
    Ok(())
}

/// The bytes of the files in the folders of an app, one for each contact.
fn placed_bytes(shared: &Shared, app: &str) -> u64 {
    let files_in = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten();
    app_dir(shared, app)
        .into_iter()
        .flat_map(files_in)
        .flat_map(|contact| files_in(contact.path()))
        .filter_map(|f| f.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// The size of a file that is in a contact's folder already.
pub fn placed_size(shared: &Shared, m: &Message) -> Option<usize> {
    let name = m.ref_path.as_deref().filter(|n| valid_segment(n))?;
    let file = dir(shared, &m.from_agent, &m.contact)?.join(name);
    Some(file.symlink_metadata().ok()?.len() as usize)
}

/// "Disconnect": the folder of an app goes. Its shares have ended before.
pub fn forget_app(shared: &Shared, app: &str) {
    shared.apps.uploads.lock().unwrap_or_else(|e| e.into_inner()).retain(|u| u.app != app);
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
    /// An answer: what was asked did not work.
    pub failed: bool,
    pub deadline: Option<Duration>,
    pub file: Option<Given<'a>>,
}

/// A file that goes with a message, by its name.
pub enum Given<'a> {
    /// Text the app wrote.
    Text(&'a str, &'a str),
    /// What the person attached to a card.
    Attached(&'a str, &'a [u8]),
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

/// Why an app may send nothing more in this hour. Calls of tools count too.
pub(super) fn over_limit(shared: &Shared, app: &str) -> Result<Option<String>> {
    let hour_ago = super::linking::before(Duration::from_secs(3600));
    let limit = shared.store.limit()?;
    Ok((shared.store.written_since(app, &hour_ago)? >= limit).then(|| text::app_limit(limit)))
}

/// Sends a message of an app, or holds it. A file goes into the contact's folder first and the
/// contact hears of a new share before the message; with a held message it waits too.
pub async fn send(shared: &Arc<Shared>, m: &Outgoing<'_>) -> Result<Result<Message, Refusal>> {
    let (name, file, checked) = match m.file {
        Some(Given::Text(name, t)) => (name, t.as_bytes(), check(name, t)),
        Some(Given::Attached(name, bytes)) => (name, bytes, check_attached(name, bytes)),
        None => {
            let _one = shared.apps.sending();
            if let Some(no) = over_limit(shared, m.app)?.map(Refusal::Said) {
                return Ok(Err(no));
            }
            let sent = messages::send_with_ref(shared, m.app, m.to, m.text, m.reply_to, m.failed, None, m.deadline)?;
            return Ok(sent.map_err(Refusal::from));
        }
    };
    if let Err(why) = checked {
        return Ok(Err(Refusal::Said(why.into())));
    }
    // Before anything is written.
    if m.text.trim().is_empty() {
        return Ok(Err(SendError::Empty.into()));
    }
    if let Some(no) = over_limit(shared, m.app)?.map(Refusal::Said) {
        return Ok(Err(no));
    }
    {
        let _one = shared.apps.sending();
        forget_closed(shared, m.app, &m.contact.device_id)?;
    }
    if placed_bytes(shared, m.app) + shared.store.held_bytes(m.app)? + file.len() as u64 > MAX_KEPT {
        return Ok(Err(Refusal::Said(text::app_files_full(m.app))));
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
    let sent = match over_limit(shared, m.app)?.map(Refusal::Said) {
        Some(no) => Err(no),
        // Disconnected, or the contact unticked, while its computer heard of the share.
        None if !shared.store.agent(m.app)?.is_some_and(|a| a.visible_to_contact(&m.contact.device_id)) => {
            Err(SendError::AgentHidden.into())
        }
        None => messages::send_with_app_file(shared, m.app, m.to, m.text, m.reply_to, m.failed, file_ref, m.deadline)?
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
/// while it was about to go, or if it goes no more.
pub(super) fn clear(shared: &Shared, seq: i64) -> Result<()> {
    let Some(m) = shared.store.message(seq)? else { return Ok(()) };
    let stopped = m.state == "expired" || matches!(m.error.as_deref(), Some("discarded" | crate::store::APP_STOPPED));
    if let (true, Some(l), Some(name)) = (stopped, &m.ref_label, &m.ref_path)
        && *l == label(&m.from_agent)
        && shared.store.is_app(&m.from_agent)?
    {
        take_back(shared, &m.from_agent, &m.contact, name);
    }
    Ok(())
}

/// The share an incoming message points into, if it is one the app may read. One of the sender
/// comes first.
pub fn folder_of_note<'a>(folders: &'a [Grant], m: &Message) -> Option<&'a Grant> {
    let label = m.ref_label.as_deref()?;
    let with_label = || folders.iter().filter(|g| g.contact == m.contact && g.label == label);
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
    fn an_attached_file_is_what_a_contact_takes() {
        let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0; 64]].concat();
        for (name, bytes) in [("a.png", &png[..]), ("scan.PDF", b"%PDF-1.4\n"), ("a.txt", b"x")] {
            assert_eq!(check_attached(name, bytes), Ok(()), "{name}");
        }
        for name in ["a.sh", "a.html", "a.svg", "a.zip", "a.exe", "README", "a.heic"] {
            assert_eq!(check_attached(name, b"x"), Err(text::CARD_FILE_BAD_TYPE), "{name}");
        }
        for name in ["../a.png", ".a.png", "a/b.png", "a\u{202E}b.png"] {
            assert_eq!(check_attached(name, &png), Err(text::CARD_FILE_BAD_NAME), "{name:?}");
        }
        assert_eq!(check_attached("a.pdf", &png), Err(text::CARD_FILE_BAD_CONTENT));
        assert_eq!(check_attached("a.txt", b""), Err(text::CARD_FILE_EMPTY));
        assert_eq!(check_announced("a.pdf", MAX_ATTACHED), Ok(()));
        assert_eq!(check_announced("a.pdf", MAX_ATTACHED + 1), Err(text::CARD_FILE_TOO_LARGE));
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let above = tempfile::tempdir().unwrap();
        let dir = above.path().join("ben");
        std::fs::create_dir(&dir).unwrap();
        for (text, want) in [("1", "a.csv"), ("2", "a-2.csv"), ("3", "a-3.csv")] {
            assert_eq!(write(above.path(), &dir, "a.csv", text.as_bytes()).unwrap(), want);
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
