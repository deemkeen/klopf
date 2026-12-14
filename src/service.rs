//! `klopf daemon`, `klopf stop` and `klopf logs`: the daemon as a process of its own.
//!
//! `klopf daemon` starts `klopf daemon --foreground` again (with a hidden `--background`), in a process group of its own,
//! with no terminal: standard input empty, output and errors appended to `klopf.log` in the
//! data directory. It comes back once the new daemon answers on its port, or says why it did
//! not start. The shell that started it, and its terminal, may then go away.
//!
//! `klopf stop` asks the daemon through the local API (`POST /api/shutdown`, with the token)
//! and waits until its port is closed and its process has ended. It sends no signal: the
//! process ID the daemon answered with is only looked at.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use klopf::client::{Client, ClientError};

/// The log of a daemon started with `klopf daemon`, in the data directory.
pub const LOG_FILE: &str = "klopf.log";
/// A log larger than this moves to `klopf.log.1` when the daemon starts.
const LOG_KEEP: u64 = 10 * 1024 * 1024;
/// How long `klopf daemon` waits for the new daemon to answer.
const START_WAIT: Duration = Duration::from_secs(30);
/// How long `klopf stop` waits for the port to close and the process to end.
const STOP_WAIT: Duration = Duration::from_secs(20);
/// How often `klopf logs --follow` looks for new lines.
const FOLLOW_EVERY: Duration = Duration::from_millis(250);

pub fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join(LOG_FILE)
}

pub fn web_ui(port: u16) -> String {
    format!("http://klopf.localhost:{port}/")
}

/// Whether something takes connections on the local port.
fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(300)).is_ok()
}

/// The status of a daemon of this data directory on `port`, if one answers.
pub async fn running(data_dir: &Path, port: u16) -> Result<Option<klopf::http::api::Status>> {
    let client = match Client::new(data_dir, port) {
        Ok(c) => c,
        Err(ClientError::NotStarted) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    match client.status().await {
        Ok(s) => Ok(Some(s)),
        Err(ClientError::NotRunning) => Ok(None),
        Err(ClientError::Api(_)) => bail!(
            "Port {port} is used by another Klopf daemon, with another data directory. Give this one \
             another port with --port."
        ),
        Err(e) => Err(e.into()),
    }
}

/// `klopf daemon`: starts the daemon in the background and prints where it is.
pub async fn start(data_dir: &Path, port: u16) -> Result<()> {
    let data_dir = std::path::absolute(data_dir).context("the data directory")?;
    if let Some(s) = running(&data_dir, port).await? {
        println!("Klopf is already running, PID {}.", s.pid);
        println!("Open the web UI: {}", web_ui(port));
        return Ok(());
    }
    // With a service installed, the service manager starts it, so it is started again
    // after a failure and after the next login.
    if let Some(pid) = crate::autostart::start_installed(&data_dir, port).await? {
        println!("Klopf is running as a service, PID {pid}.");
        println!("Open the web UI: {}", web_ui(port));
        println!("Log: {} (klopf logs). Stop it with klopf stop.", log_path(&data_dir).display());
        return Ok(());
    }
    let pid = spawn(&data_dir, port).await?;
    println!("Klopf is running in the background, PID {pid}.");
    println!("Open the web UI: {}", web_ui(port));
    println!("Log: {} (klopf logs). Stop it with klopf stop.", log_path(&data_dir).display());
    Ok(())
}

/// Starts `klopf daemon --foreground` in a process group of its own, logging to `klopf.log`,
/// and waits until it answers. Nothing must run on the port yet. Returns its PID.
pub async fn spawn(data_dir: &Path, port: u16) -> Result<u32> {
    let data_dir = std::path::absolute(data_dir).context("the data directory")?;
    klopf::daemon::files::prepare_dir(&data_dir)?;
    let log = log_path(&data_dir);
    let log_file = open_log(&log)?;
    let from = log_file.metadata().map(|m| m.len()).unwrap_or(0);

    let exe = std::env::current_exe().context("finding the klopf program")?;
    let mut cmd = Command::new(exe);
    cmd.arg("--data-dir")
        .arg(&data_dir)
        .arg("--port")
        .arg(port.to_string())
        .args(["daemon", "--foreground", "--background"])
        .env_remove("KLOPF_DATA_DIR")
        .env_remove("KLOPF_PORT")
        .current_dir(&data_dir)
        .stdin(Stdio::null())
        .stdout(log_file.try_clone()?)
        .stderr(log_file);
    // Not in the shell's process group: Ctrl-C and a closed terminal do not reach it.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().context("starting the daemon")?;
    let pid = child.id();

    let end = Instant::now() + START_WAIT;
    loop {
        if let Some(exit) = child.try_wait()? {
            let why = last_line_since(&log, from).unwrap_or_else(|| format!("it ended with {exit}"));
            bail!("The daemon did not start on port {port}: {why}. More with `klopf logs`.");
        }
        match running(&data_dir, port).await {
            Ok(Some(s)) if s.pid == pid => break,
            Ok(_) | Err(_) => {}
        }
        if Instant::now() > end {
            bail!(
                "The daemon did not answer on port {port} within {} seconds. It may still be starting, \
                 PID {pid}. More with `klopf logs`.",
                START_WAIT.as_secs()
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(pid)
}

/// Waits until a daemon of this data directory answers on `port` with a PID other than
/// `old`. `log_from` is where the log stood before the start, for the reason of a failure.
pub async fn wait_started(data_dir: &Path, port: u16, old: Option<u32>, log_from: u64) -> Result<u32> {
    let end = Instant::now() + START_WAIT;
    loop {
        match running(data_dir, port).await {
            Ok(Some(s)) if Some(s.pid) != old => return Ok(s.pid),
            Ok(_) | Err(_) => {}
        }
        if Instant::now() > end {
            let why = last_line_since(&log_path(data_dir), log_from)
                .map(|l| format!(" The log says: {l}."))
                .unwrap_or_default();
            bail!(
                "The daemon did not answer on port {port} within {} seconds.{why} More with `klopf logs`.",
                START_WAIT.as_secs()
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Opens the log for appending, readable only by the person. A large one moves aside first.
pub fn open_log(path: &Path) -> Result<File> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_KEEP) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        std::fs::rename(path, PathBuf::from(old)).context("moving the old log aside")?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    options.open(path).with_context(|| format!("opening {}", path.display()))
}

/// The last line the daemon wrote after `from`: why a start failed.
fn last_line_since(log: &Path, from: u64) -> Option<String> {
    let mut f = File::open(log).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut text = String::new();
    f.take(64 * 1024).read_to_string(&mut text).ok()?;
    let line = text.lines().rev().find(|l| !l.trim().is_empty())?;
    Some(crate::terminal_safe(line.trim().trim_end_matches('.')))
}

/// `klopf stop`: asks the daemon to stop and waits until its port is closed and its process
/// has ended. A daemon that does not run is no error.
pub async fn stop(data_dir: &Path, port: u16) -> Result<()> {
    if stop_quietly(data_dir, port).await? {
        println!("Klopf stopped.");
    } else {
        println!("The Klopf daemon is not running.");
    }
    Ok(())
}

/// Whether the process with this ID is gone: there is none, it is another account's (so
/// not the daemon, whose ID was given to a new process), or it has ended and only waits for
/// its parent to collect it. Looks only; signal 0 reaches no process.
fn gone(pid: u32) -> bool {
    let Ok(id) = libc::pid_t::try_from(pid) else { return true };
    // 0 and below would mean a process group.
    if id <= 0 {
        return true;
    }
    // SAFETY: `kill` with signal 0 only checks; it takes no pointers.
    if unsafe { libc::kill(id, 0) } != 0 {
        return true;
    }
    ended_uncollected(pid)
}

/// Whether the process has ended and still has its entry (a zombie), which `kill` reports as
/// there. A program that starts the daemon and never collects it leaves one.
#[cfg(target_os = "linux")]
fn ended_uncollected(pid: u32) -> bool {
    // "<pid> (<name>) <state> …"; the name may hold spaces and brackets.
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat.rsplit_once(')').is_some_and(|(_, rest)| rest.trim_start().starts_with(['Z', 'X'])),
        Err(_) => false,
    }
}

#[cfg(not(target_os = "linux"))]
fn ended_uncollected(pid: u32) -> bool {
    Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim_start().starts_with('Z'))
}

/// Stops the daemon of this data directory and waits for its port to close and its process
/// to end. Whether one ran.
///
/// The port closes about half a second before the process ends. A service manager asked to
/// start the service in between finds it still running and does nothing, so whoever starts
/// a daemon next needs the process to be gone.
pub async fn stop_quietly(data_dir: &Path, port: u16) -> Result<bool> {
    let client = match Client::new(data_dir, port) {
        Ok(c) => c,
        Err(ClientError::NotStarted) => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let answer = match client.shutdown().await {
        Ok(a) => a,
        Err(ClientError::NotRunning) => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let end = Instant::now() + STOP_WAIT;
    while answers(port) || !gone(answer.pid) {
        if Instant::now() > end {
            bail!("The daemon did not stop within {} seconds. Its PID is {}.", STOP_WAIT.as_secs(), answer.pid);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(true)
}

/// `klopf logs`: the last `lines` lines of the log, and with `follow` every new line until
/// Ctrl-C. Control characters are shown as escapes, so nothing in the log acts on the terminal.
pub async fn logs(data_dir: &Path, lines: usize, follow: bool) -> Result<()> {
    let path = log_path(data_dir);
    let Ok(mut file) = File::open(&path) else {
        bail!("There is no log yet. `klopf daemon` writes it to {}.", path.display());
    };
    let mut out = std::io::stdout().lock();
    for line in last_lines(&mut file, lines)? {
        writeln!(out, "{}", crate::terminal_safe(&line))?;
    }
    out.flush()?;
    drop(out);
    if !follow {
        return Ok(());
    }
    let mut pos = file.metadata()?.len();
    let mut id = file_id(&file.metadata()?);
    let mut carry: Vec<u8> = Vec::new();
    loop {
        tokio::time::sleep(FOLLOW_EVERY).await;
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        // A new file at the same path (moved aside at a start), or a shorter one: from its start.
        if file_id(&meta) != id || meta.len() < pos {
            let Ok(f) = File::open(&path) else { continue };
            file = f;
            id = file_id(&file.metadata()?);
            pos = 0;
            carry.clear();
        }
        if meta.len() <= pos {
            continue;
        }
        file.seek(SeekFrom::Start(pos))?;
        let mut fresh = Vec::new();
        let read = (&mut file).take(meta.len() - pos).read_to_end(&mut fresh)?;
        pos += read as u64;
        carry.extend_from_slice(&fresh);
        // Only whole lines; the rest waits for its end.
        if let Some(last) = carry.iter().rposition(|b| *b == b'\n') {
            let whole: Vec<u8> = carry.drain(..=last).collect();
            let mut out = std::io::stdout().lock();
            for line in String::from_utf8_lossy(&whole).lines() {
                writeln!(out, "{}", crate::terminal_safe(line))?;
            }
            out.flush()?;
        }
    }
}

#[cfg(unix)]
fn file_id(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ino()
}

/// The last `n` lines that are not empty, read from the end in blocks.
fn last_lines(file: &mut File, n: usize) -> Result<Vec<String>> {
    if n == 0 {
        return Ok(vec![]);
    }
    let len = file.metadata()?.len();
    let mut start = len;
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let step = (64 * 1024u64).min(start);
        let from = start.saturating_sub(step);
        let mut block = vec![0u8; (start - from) as usize];
        file.seek(SeekFrom::Start(from))?;
        file.read_exact(&mut block)?;
        block.extend_from_slice(&buf);
        buf = block;
        start = from;
        let newlines = buf.iter().filter(|b| **b == b'\n').count();
        if start == 0 || newlines > n {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let mut all: Vec<&str> = text.lines().collect();
    if start > 0 && !all.is_empty() {
        all.remove(0); // cut in the middle
    }
    let kept: Vec<String> = all.into_iter().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect();
    Ok(kept[kept.len().saturating_sub(n)..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process counts as gone once it has ended, also while its parent has not collected
    /// it yet; one that runs does not.
    #[test]
    fn a_process_is_gone_once_it_has_ended() {
        assert!(!gone(std::process::id()), "this process runs");
        assert!(gone(0) && gone(u32::MAX), "no process has such an ID");

        let mut child = Command::new("/bin/sh").args(["-c", "exec sleep 30"]).spawn().unwrap();
        assert!(!gone(child.id()));
        child.kill().unwrap();
        // Ended, and not collected: `kill` still finds it.
        let end = Instant::now() + Duration::from_secs(5);
        while !gone(child.id()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(child.id()), "ended and not collected yet");
        child.wait().unwrap();
        assert!(gone(child.id()), "collected");
    }
}
