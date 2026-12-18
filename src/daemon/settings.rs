//! Own name, device label and the invite_only switch. The first save completes first-run setup.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::Shared;
use crate::store::keys;

pub const MAX_LEN: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub name: Option<String>,
    /// Whether there is a profile picture. It is read and set on its own.
    #[serde(default)]
    pub picture: bool,
    pub device_label: Option<String>,
    pub invite_only: bool,
    /// Where fetched files go.
    #[serde(default)]
    pub inbox_dir: String,
    /// How much one contact's folder in the inbox may hold, in MiB.
    #[serde(default)]
    pub inbox_quota_mb: u64,
    /// Whether `config.json` names a scanner. The command itself is never shown.
    #[serde(default)]
    pub scanner: bool,
    /// Share folders only with contacts verified with a PIN.
    #[serde(default)]
    pub verified_only: bool,
    /// The switch "Tell me when something waits for me".
    #[serde(default)]
    pub notify_waiting: bool,
    /// Whether this computer can show notices. Read only.
    #[serde(default)]
    pub notices: bool,
    /// Starts or calls an hour, and messages per conversation (SPEC-TASKS, "The limit").
    #[serde(default)]
    pub limit: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdate {
    pub name: Option<String>,
    pub device_label: Option<String>,
    pub invite_only: Option<bool>,
    pub inbox_dir: Option<String>,
    pub inbox_quota_mb: Option<u64>,
    pub verified_only: Option<bool>,
    pub notify_waiting: Option<bool>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Invalid {
    #[error("Enter a name.")]
    NameMissing,
    #[error("The name is too long. Use at most 64 characters.")]
    NameTooLong,
    #[error("The computer name is too long. Use at most 64 characters.")]
    LabelTooLong,
    #[error("Give the folder for received files as a full path.")]
    InboxNotAbsolute,
    #[error("Give the space per contact as a number of MiB, at least 1.")]
    QuotaInvalid,
    #[error("Give the limit as a number from 1 to 1,000.")]
    LimitInvalid,
}

pub fn read(shared: &Shared) -> Result<Settings> {
    let s = &shared.store;
    Ok(Settings {
        name: s.setting(keys::NAME)?,
        picture: s.setting(keys::PICTURE)?.is_some(),
        device_label: s.setting(keys::DEVICE_LABEL)?,
        invite_only: s.flag(keys::INVITE_ONLY)?,
        inbox_dir: inbox_dir(s).to_string_lossy().into_owned(),
        inbox_quota_mb: super::fetches::quota_bytes(shared) / (1024 * 1024),
        scanner: shared.scanner.is_some(),
        verified_only: s.flag(keys::VERIFIED_ONLY)?,
        notify_waiting: s.flag(keys::NOTIFY_WAITING)?,
        notices: shared.notices.available(),
        limit: s.limit()?,
    })
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_owned()
}

/// Applies an update. Changing the name or the device label raises the card version.
pub fn apply(shared: &Shared, update: SettingsUpdate) -> Result<std::result::Result<Settings, Invalid>> {
    let s = &shared.store;
    let current = read(shared)?;
    let name = match update.name.as_deref().map(clean) {
        Some(n) if n.is_empty() => return Ok(Err(Invalid::NameMissing)),
        Some(n) if n.chars().count() > MAX_LEN => return Ok(Err(Invalid::NameTooLong)),
        Some(n) => Some(n),
        None if current.name.is_none() => return Ok(Err(Invalid::NameMissing)),
        None => None,
    };
    let label = match update.device_label.as_deref().map(clean) {
        Some(l) if l.chars().count() > MAX_LEN => return Ok(Err(Invalid::LabelTooLong)),
        other => other,
    };

    let inbox = update.inbox_dir.as_deref().map(str::trim).filter(|d| !d.is_empty());
    if inbox.is_some_and(|d| !std::path::Path::new(d).is_absolute()) {
        return Ok(Err(Invalid::InboxNotAbsolute));
    }
    if update.inbox_quota_mb == Some(0) || update.inbox_quota_mb.is_some_and(|q| q > 1_000_000) {
        return Ok(Err(Invalid::QuotaInvalid));
    }
    if update.limit.is_some_and(|n| !(1..=crate::store::MAX_LIMIT).contains(&n)) {
        return Ok(Err(Invalid::LimitInvalid));
    }

    let mut card_changed = false;
    if let Some(n) = name.filter(|n| current.name.as_ref() != Some(n)) {
        s.set_setting(keys::NAME, &n)?;
        card_changed = true;
    }
    if let Some(l) = label.filter(|l| current.device_label.as_ref() != Some(l)) {
        s.set_setting(keys::DEVICE_LABEL, &l)?;
        card_changed = true;
    }
    // The first setup: what comes next is asked once.
    if current.name.is_none() && card_changed {
        super::first::begin(shared)?;
    }
    if card_changed {
        let v: u32 = s.setting(keys::CARD_VERSION)?.and_then(|v| v.parse().ok()).unwrap_or(0);
        s.set_setting(keys::CARD_VERSION, &(v + 1).to_string())?;
        // Every linked contact gets the new card by itself.
        shared.wake_cards();
    }
    if let Some(on) = update.invite_only {
        s.set_flag(keys::INVITE_ONLY, on)?;
    }
    if let Some(on) = update.verified_only {
        s.set_flag(keys::VERIFIED_ONLY, on)?;
    }
    if let Some(on) = update.notify_waiting {
        s.set_flag(keys::NOTIFY_WAITING, on)?;
    }
    if let Some(dir) = inbox {
        s.set_setting(keys::INBOX_DIR, dir)?;
    }
    if let Some(q) = update.inbox_quota_mb {
        s.set_setting(keys::INBOX_QUOTA_MB, &q.to_string())?;
    }
    if let Some(to) = update.limit {
        let from = s.set_limit(to)?;
        if from != to {
            tracing::info!(from, to, "limit changed");
            super::notices::notify(shared, super::notices::Cause::LimitChanged { from, to });
        }
    }
    shared.bump();
    if card_changed && let Err(e) = super::running::announce(shared) {
        tracing::warn!("cannot tell other daemons on this computer about the new name: {e:#}");
    }
    Ok(Ok(read(shared)?))
}

/// The user's home directory.
pub fn home_dir() -> Option<std::path::PathBuf> {
    directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf())
}

/// Where received files go: the setting `inbox_dir`, or `Klopf` in the home directory.
pub fn inbox_dir(store: &crate::store::Store) -> std::path::PathBuf {
    match store.setting(keys::INBOX_DIR).ok().flatten() {
        Some(dir) if !dir.is_empty() => dir.into(),
        _ => home_dir().unwrap_or_default().join("Klopf"),
    }
}

/// A default for "Name of this computer": the host name without `.local`.
pub fn default_device_label() -> String {
    let host = gethostname::gethostname().to_string_lossy().into_owned();
    let host = host.strip_suffix(".local").unwrap_or(&host);
    clean(host).chars().take(MAX_LEN).collect()
}
