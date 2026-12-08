//! The optional scanner (SPEC-STAGE2, "Scanner"). Its command is read from `config.json` in
//! the data directory when the daemon starts. It cannot be set through the API, the CLI or MCP.

use std::{path::Path, time::Duration};

use serde::Deserialize;

/// The file in the data directory that may name a scanner.
pub const CONFIG_FILE: &str = "config.json";
/// How long one scan may run.
pub const SCAN_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Default, Deserialize)]
struct ConfigFile {
    #[serde(default)]
    scan_command: Option<Vec<String>>,
}

/// A scanner command: a program and its arguments, `{file}` among them. Without a command it
/// stands for a `config.json` that could not be used, and finds no file clean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scanner {
    command: Vec<String>,
}

/// Reads the scanner from `config.json`, if one is set. A file that is there but cannot be
/// used, because others may change it, it is not valid JSON or its command is empty, fails
/// closed: a broken scanner that rejects every file, logged.
pub fn load(data_dir: &Path) -> Option<Scanner> {
    let file = data_dir.join(CONFIG_FILE);
    let meta = match std::fs::symlink_metadata(&file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return broken(&file, &format!("it cannot be read: {e}")),
    };
    if !meta.is_file() {
        return broken(&file, "it is not a file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return broken(&file, "it must have mode 0600");
        }
    }
    let config: ConfigFile = match std::fs::read(&file).map(|b| serde_json::from_slice(&b)) {
        Ok(Ok(c)) => c,
        _ => return broken(&file, "it is not valid JSON"),
    };
    let command = config.scan_command?;
    match Scanner::new(command) {
        Some(scanner) => {
            tracing::info!("a scanner is set");
            Some(scanner)
        }
        None => broken(&file, "its scan_command is empty"),
    }
}

fn broken(file: &Path, why: &str) -> Option<Scanner> {
    tracing::warn!("{} cannot be used: {why}. Every fetched file is rejected until it is fixed", file.display());
    Some(Scanner { command: vec![] })
}

impl Scanner {
    pub fn new(command: Vec<String>) -> Option<Scanner> {
        (!command.is_empty() && !command[0].is_empty()).then_some(Scanner { command })
    }

    /// Runs the scanner on a file, without a shell. Clean only with exit code 0 within the time.
    pub async fn clean(&self, file: &Path, timeout: Duration) -> bool {
        if self.command.is_empty() {
            // The config could not be used: fail closed.
            return false;
        }
        let arg = |a: &String| -> std::ffi::OsString {
            if a == "{file}" {
                file.as_os_str().to_owned()
            } else {
                a.replace("{file}", &file.to_string_lossy()).into()
            }
        };
        let mut cmd = tokio::process::Command::new(arg(&self.command[0]));
        cmd.args(self.command[1..].iter().map(arg))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("the scanner did not start: {e}");
                return false;
            }
        };
        match tokio::time::timeout(timeout, child.wait()).await {
            Ok(Ok(status)) => status.success(),
            Ok(Err(e)) => {
                tracing::warn!("the scanner failed: {e}");
                false
            }
            Err(_) => {
                tracing::warn!("the scanner took longer than {} seconds", timeout.as_secs());
                let _ = child.kill().await;
                false
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn data(json: &str, mode: u32) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(CONFIG_FILE);
        std::fs::write(&file, json).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        dir
    }

    #[test]
    fn the_command_comes_from_config_json() {
        let d = data(r#"{ "scan_command": ["clamscan", "--no-summary", "{file}"] }"#, 0o600);
        assert_eq!(load(d.path()), Scanner::new(vec!["clamscan".into(), "--no-summary".into(), "{file}".into()]));
        assert!(load(d.path()).is_some());
        // No file, or none set: no scanner.
        assert_eq!(load(data("{}", 0o600).path()), None);
        assert_eq!(load(tempfile::tempdir().unwrap().path()), None);
    }

    /// A `config.json` that is there but cannot be used fails closed: the person meant to have
    /// files scanned, so every file is rejected until it is fixed.
    #[tokio::test]
    async fn a_broken_config_rejects_every_file() {
        let f = tempfile::NamedTempFile::new().unwrap();
        let broken = [
            data(r#"{ "scan_command": [] }"#, 0o600),
            data(r#"{ "scan_command": [""] }"#, 0o600),
            data(r#"{ "scan_command": ["/bin/true", "{file}"] }"#, 0o644),
            data("not json", 0o600),
        ];
        for d in &broken {
            let scanner = load(d.path()).expect("a broken config still counts as a scanner");
            assert!(!scanner.clean(f.path(), SCAN_TIMEOUT).await);
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(CONFIG_FILE)).unwrap();
        assert!(!load(dir.path()).unwrap().clean(f.path(), SCAN_TIMEOUT).await, "a folder named config.json");
    }

    fn sh(script: &str) -> Scanner {
        Scanner::new(vec!["/bin/sh".into(), "-c".into(), script.into(), "scan".into(), "{file}".into()]).unwrap()
    }

    #[tokio::test]
    async fn exit_code_0_is_clean_and_anything_else_is_not() {
        let f = tempfile::NamedTempFile::new().unwrap();
        assert!(sh("exit 0").clean(f.path(), SCAN_TIMEOUT).await);
        assert!(!sh("exit 1").clean(f.path(), SCAN_TIMEOUT).await);
        assert!(!sh("kill -9 $$").clean(f.path(), SCAN_TIMEOUT).await);
        assert!(
            !Scanner::new(vec!["/no/such/scanner".into(), "{file}".into()])
                .unwrap()
                .clean(f.path(), SCAN_TIMEOUT)
                .await
        );
    }

    #[tokio::test]
    async fn the_file_is_passed_as_one_argument_without_a_shell() {
        let dir = tempfile::tempdir().unwrap();
        let odd = dir.path().join("a b; touch pwned.txt");
        std::fs::write(&odd, b"x").unwrap();
        // $1 is the whole path: the scan sees the file, and nothing runs from its name.
        assert!(sh(r#"test -f "$1""#).clean(&odd, SCAN_TIMEOUT).await);
        assert!(!dir.path().join("pwned.txt").exists());
        assert!(!std::path::Path::new("pwned.txt").exists());
    }

    #[tokio::test]
    async fn a_scan_that_takes_too_long_is_not_clean() {
        let f = tempfile::NamedTempFile::new().unwrap();
        let started = std::time::Instant::now();
        assert!(!sh("sleep 5").clean(f.path(), Duration::from_millis(300)).await);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
