//! The daemons running on this computer, for the landing page.
//!
//! A link always names port 7557, so it reaches whichever daemon has that port. When a
//! computer runs several daemons, each writes `<port>.json` into one directory per user, and
//! the landing page offers the others. A file whose port takes no connection is stale.

use std::{
    fs,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{Shared, files};
use crate::store::keys;

/// One running daemon, as it describes itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub port: u16,
    pub device_id: String,
    pub name: String,
    pub device_label: String,
}

impl Running {
    /// "Ben · Office Mac", or the short device ID before setup.
    pub fn label(&self) -> String {
        match (self.name.trim(), self.device_label.trim()) {
            ("", _) => self.device_id[..8.min(self.device_id.len())].to_owned(),
            (name, "") => name.to_owned(),
            (name, label) => format!("{name} · {label}"),
        }
    }
}

/// The directory shared by the daemons of this user: the platform's runtime directory for
/// Klopf, or else its cache directory, for example `~/Library/Caches/klopf/running`.
pub fn default_dir() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", "klopf").context("could not find a home directory")?;
    Ok(match dirs.runtime_dir() {
        Some(d) => d.join("running"),
        None => dirs.cache_dir().join("running"),
    })
}

fn path(dir: &Path, port: u16) -> PathBuf {
    dir.join(format!("{port}.json"))
}

/// Writes or rewrites this daemon's file. Without a directory, there is nothing to do.
pub fn announce(shared: &Shared) -> Result<()> {
    let Some(dir) = &shared.running_dir else { return Ok(()) };
    files::prepare_dir(dir)?;
    let me = Running {
        port: shared.http_port(),
        device_id: shared.id().to_string(),
        name: shared.store.setting(keys::NAME)?.unwrap_or_default(),
        device_label: shared.store.setting(keys::DEVICE_LABEL)?.unwrap_or_default(),
    };
    let tmp = dir.join(format!("{}.json.tmp", me.port));
    let _ = fs::remove_file(&tmp);
    files::create_private(&tmp, &serde_json::to_vec(&me)?)?;
    fs::rename(&tmp, path(dir, me.port)).with_context(|| format!("writing {}", path(dir, me.port).display()))?;
    Ok(())
}

/// Removes this daemon's file, if it is still ours.
pub fn withdraw(shared: &Shared) {
    let Some(dir) = &shared.running_dir else { return };
    let p = path(dir, shared.http_port());
    if read(&p).is_some_and(|r| r.device_id == shared.id().to_string()) {
        let _ = fs::remove_file(p);
    }
}

fn read(p: &Path) -> Option<Running> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

fn listening(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(200)).is_ok()
}

/// The other daemons running on this computer, by port. Removes stale files.
pub fn others(shared: &Shared) -> Vec<Running> {
    let Some(dir) = &shared.running_dir else { return vec![] };
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let own = shared.id().to_string();
    let mut out = vec![];
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        match read(&p) {
            Some(r) if r.device_id == own => {}
            Some(r) if r.port != 0 && listening(r.port) => out.push(r),
            _ => {
                let _ = fs::remove_file(&p);
            }
        }
    }
    out.sort_by_key(|r| r.port);
    out
}
