//! The data directory: `device.key`, `api-token` and `klopf.sqlite`, each with mode 0600.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use data_encoding::HEXLOWER;
use iroh::SecretKey;

pub const DEVICE_KEY: &str = "device.key";
pub const API_TOKEN: &str = "api-token";
pub const STORE: &str = "klopf.sqlite";

/// The platform's data directory for Klopf, for example
/// `~/Library/Application Support/klopf` on macOS or `~/.local/share/klopf` on Linux.
pub fn default_data_dir() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", "klopf")
        .context("could not find a home directory for the data directory")?;
    Ok(dirs.data_dir().to_path_buf())
}

/// Creates the data directory, readable only by its owner.
pub fn prepare_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Creates a new file with mode 0600 and writes `bytes`. Fails if the file exists.
pub fn create_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).with_context(|| format!("creating {}", path.display()))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

/// Reads 32 bytes written as 64 lowercase hex characters.
fn read_hex32(path: &Path) -> Result<Option<[u8; 32]>> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let bytes = HEXLOWER.decode(text.trim().as_bytes()).ok();
    match bytes.and_then(|b| <[u8; 32]>::try_from(b).ok()) {
        Some(b) => Ok(Some(b)),
        None => bail!("{} is damaged: expected 64 hex characters", path.display()),
    }
}

fn load_or_create_hex32(path: &Path) -> Result<[u8; 32]> {
    if let Some(b) = read_hex32(path)? {
        return Ok(b);
    }
    let b: [u8; 32] = rand::random();
    create_private(path, format!("{}\n", HEXLOWER.encode(&b)).as_bytes())?;
    Ok(b)
}

/// The device key. Created on first start; its public half is the device ID.
pub fn load_or_create_key(dir: &Path) -> Result<SecretKey> {
    Ok(SecretKey::from_bytes(&load_or_create_hex32(&dir.join(DEVICE_KEY))?))
}

/// The token for the local API, as 64 hex characters. Created on first start.
pub fn load_or_create_token(dir: &Path) -> Result<String> {
    Ok(HEXLOWER.encode(&load_or_create_hex32(&dir.join(API_TOKEN))?))
}

/// The token for the local API, if the daemon has ever started with this data directory.
pub fn read_token(dir: &Path) -> Result<Option<String>> {
    Ok(read_hex32(&dir.join(API_TOKEN))?.map(|b| HEXLOWER.encode(&b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_stable_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let a = load_or_create_key(dir.path()).unwrap();
        let b = load_or_create_key(dir.path()).unwrap();
        assert_eq!(a.public(), b.public());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.path().join(DEVICE_KEY)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn token_is_stable() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_token(dir.path()).unwrap(), None);
        let t = load_or_create_token(dir.path()).unwrap();
        assert_eq!(t.len(), 64);
        assert_eq!(read_token(dir.path()).unwrap(), Some(t.clone()));
        assert_eq!(load_or_create_token(dir.path()).unwrap(), t);
    }

    #[test]
    fn damaged_key_is_an_error_not_a_new_key() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(DEVICE_KEY), "nonsense").unwrap();
        assert!(load_or_create_key(dir.path()).is_err());
    }
}
