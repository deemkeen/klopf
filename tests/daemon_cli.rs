//! `klopf daemon` starts a daemon that runs on its own, apart from the shell that started it.
//! `klopf stop` ends it, `klopf logs` shows what it wrote. `klopf daemon --foreground` runs in
//! the terminal as before.
//!
//! These tests run the real binary, each with its own data directory, home directory and
//! port, so they never touch a daemon of the person.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use tempfile::TempDir;

const KLOPF: &str = env!("CARGO_BIN_EXE_klopf");

/// One Klopf of its own: data directory, home directory and a free port. Dropping it stops a
/// daemon that still runs, so a failed test leaves nothing behind.
struct Own {
    data: TempDir,
    home: TempDir,
    port: u16,
    pids: std::cell::RefCell<Vec<String>>,
}

impl Own {
    fn new() -> Own {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        Own { data: tempfile::tempdir().unwrap(), home: tempfile::tempdir().unwrap(), port, pids: Default::default() }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(KLOPF);
        c.arg("--data-dir")
            .arg(self.data.path())
            .arg("--port")
            .arg(self.port.to_string())
            .args(args)
            .env("HOME", self.home.path())
            .env_remove("KLOPF_DATA_DIR")
            .env_remove("KLOPF_PORT")
            .env_remove("RUST_LOG")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// `klopf daemon`, and the PID it printed.
    fn start(&self) -> (Output, String) {
        let out = self.run(&["daemon"]);
        let pid = pid_in(&stdout(&out)).unwrap_or_default();
        if !pid.is_empty() {
            self.pids.borrow_mut().push(pid.clone());
        }
        (out, pid)
    }

    fn log(&self) -> PathBuf {
        self.data.path().join("klopf.log")
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        let _ = self.run(&["stop"]);
        for pid in self.pids.borrow().iter() {
            let _ = Command::new("/bin/kill").args(["-KILL", pid]).stderr(Stdio::null()).status();
        }
    }
}

/// A child that is ended when the test ends, also when it fails.
struct Killed(std::process::Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// The number after "PID " in the output of `klopf daemon`.
fn pid_in(out: &str) -> Option<String> {
    let at = out.find("PID ")? + 4;
    let digits: String = out[at..].chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

fn alive(pid: &str) -> bool {
    Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .map(|o| {
            let stat = String::from_utf8_lossy(&o.stdout);
            o.status.success() && !stat.trim().is_empty() && !stat.trim().starts_with('Z')
        })
        .unwrap_or(false)
}

fn process_group(pid: &str) -> String {
    let o = Command::new("/bin/ps").args(["-o", "pgid=", "-p", pid]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

fn answers(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_ok()
}

fn wait_until(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    f()
}

/// A raw HTTP request to the local API, without the token.
fn post_without_token(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "POST /api{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    answer.lines().next().unwrap_or_default().to_owned()
}

fn read_token(data: &Path) -> String {
    std::fs::read_to_string(data.join("api-token")).unwrap().trim().to_owned()
}

/// `klopf daemon` comes back once the daemon answers, with the address and the PID. The
/// daemon runs in a process group of its own, so the shell and its terminal can go away.
/// `klopf status` reaches it, a second `klopf daemon` says it runs already, and `klopf stop`
/// ends it.
#[test]
fn daemon_runs_on_its_own_and_stop_ends_it() {
    let own = Own::new();
    let started = Instant::now();
    let (out, pid) = own.start();
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(started.elapsed() < Duration::from_secs(30));
    let text = stdout(&out);
    assert!(text.contains("Klopf is running"), "{text}");
    assert!(text.contains(&format!("http://klopf.localhost:{}/", own.port)), "{text}");
    assert!(text.contains(&own.log().display().to_string()), "names the log: {text}");
    assert!(!pid.is_empty() && alive(&pid), "{text}");
    assert_eq!(process_group(&pid), pid, "a process group of its own");
    assert!(answers(own.port));

    let status = own.run(&["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    assert!(stdout(&status).contains(&format!("PID {pid}")), "{}", stdout(&status));

    let again = own.run(&["daemon"]);
    assert!(again.status.success());
    assert!(stdout(&again).contains("already running"), "{}", stdout(&again));
    assert!(stdout(&again).contains(&format!("PID {pid}")), "{}", stdout(&again));

    let stop = own.run(&["stop"]);
    assert!(stop.status.success(), "{}", stderr(&stop));
    assert!(stdout(&stop).contains("Klopf stopped."), "{}", stdout(&stop));
    assert!(wait_until(5, || !alive(&pid)), "the process ended");
    assert!(!answers(own.port));

    let status = own.run(&["status"]);
    assert!(!status.status.success());
    assert!(stderr(&status).contains("The Klopf daemon is not running."));
    let stop = own.run(&["stop"]);
    assert!(stop.status.success(), "stopping a stopped daemon is fine");
    assert!(stdout(&stop).contains("The Klopf daemon is not running."), "{}", stdout(&stop));
}

/// The log holds what the daemon wrote, readable only by the person, and never the token.
/// `klopf logs -n` prints the last lines; `--follow` goes on printing new ones.
#[test]
fn logs_show_the_end_and_follow() {
    let own = Own::new();
    let none = own.run(&["logs"]);
    assert!(!none.status.success());
    assert!(stderr(&none).contains("There is no log yet."), "{}", stderr(&none));

    let (out, _pid) = own.start();
    assert!(out.status.success(), "{}", stderr(&out));
    let log_has = |what: &str| std::fs::read_to_string(own.log()).unwrap_or_default().contains(what);
    assert!(wait_until(5, || log_has("daemon started")), "the daemon logs its start");
    let log = std::fs::read_to_string(own.log()).unwrap();
    assert!(!log.contains(&read_token(own.data.path())), "the token is not in the log");
    assert!(!log.contains('\u{1b}'), "no colour codes in the file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(own.log()).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // --follow prints what comes after it started: here the lines of the stop.
    let mut follow = Killed(own.command(&["logs", "--follow", "-n", "0"]).stdout(Stdio::piped()).spawn().unwrap());
    let reader = BufReader::new(follow.0.stdout.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    std::thread::sleep(Duration::from_millis(500));
    let early: Vec<String> = rx.try_iter().collect();
    assert!(!early.iter().any(|l| l.contains("daemon started")), "-n 0 prints nothing old: {early:?}");
    assert!(own.run(&["stop"]).status.success());
    let mut seen = vec![];
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !seen.iter().any(|l: &String| l.contains("daemon stopped")) {
        if let Ok(l) = rx.recv_timeout(Duration::from_millis(200)) {
            seen.push(l);
        }
    }
    drop(follow);
    assert!(seen.iter().any(|l| l.contains("daemon stopped")), "followed: {seen:?}");

    // With the daemon stopped the log stands still: -n 2 is its last two lines.
    let log = std::fs::read_to_string(own.log()).unwrap();
    assert!(!log.contains("Press Ctrl-C"), "no lines meant for a terminal");
    let last = own.run(&["logs", "-n", "2"]);
    assert!(last.status.success(), "{}", stderr(&last));
    let lines: Vec<String> = stdout(&last).lines().map(str::to_owned).collect();
    let all: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines, all[all.len() - 2..].iter().map(|l| l.to_string()).collect::<Vec<_>>());
}

/// Stopping needs the token like every other call of the local API.
#[test]
fn stopping_needs_the_token() {
    let own = Own::new();
    let (out, pid) = own.start();
    assert!(out.status.success(), "{}", stderr(&out));
    let answer = post_without_token(own.port, "/shutdown");
    assert!(answer.contains("401"), "{answer}");
    std::thread::sleep(Duration::from_millis(300));
    assert!(alive(&pid) && answers(own.port), "still running");
}

/// A port that another program holds: `klopf daemon` says why, with exit code 1, and leaves
/// no daemon behind.
#[test]
fn a_taken_port_is_reported() {
    let own = Own::new();
    let _holder = TcpListener::bind(("127.0.0.1", own.port)).unwrap();
    let (out, pid) = own.start();
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(pid.is_empty() || !alive(&pid));
    let err = stderr(&out);
    assert!(err.contains(&own.port.to_string()), "names the port: {err}");
    assert!(err.contains("klopf logs") || err.contains("klopf.log"), "points to the log: {err}");
}

/// A port held by a program that takes connections but never answers: `klopf daemon` and
/// `klopf stop` do not wait forever. Here the data directory has its token already, so both
/// ask the port before they do anything.
#[test]
fn a_port_that_does_not_answer_is_reported() {
    let own = Own::new();
    let (out, _pid) = own.start();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(own.run(&["stop"]).status.success());
    assert!(wait_until(10, || !answers(own.port)));

    let holder = TcpListener::bind(("127.0.0.1", own.port)).unwrap();
    std::thread::spawn(move || {
        let mut kept = vec![];
        for s in holder.incoming().map_while(Result::ok) {
            kept.push(s); // never answered
        }
    });
    for args in [&["daemon"][..], &["stop"][..], &["status"][..]] {
        let started = Instant::now();
        let mut child = Killed(own.command(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
        let status = loop {
            if let Some(s) = child.0.try_wait().unwrap() {
                break Some(s);
            }
            if started.elapsed() > Duration::from_secs(20) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let status = status.unwrap_or_else(|| panic!("klopf {args:?} did not return within 20 seconds"));
        assert!(!status.success(), "klopf {args:?}");
        let mut err = String::new();
        child.0.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        assert!(err.contains(&own.port.to_string()), "klopf {args:?} names the port: {err}");
    }
}

/// `klopf daemon --foreground` stays in the terminal, logs to it, and ends cleanly on SIGTERM
/// as sent by `kill`, launchd or systemd.
#[test]
fn foreground_runs_in_the_terminal_and_ends_on_sigterm() {
    let own = Own::new();
    let mut child =
        Killed(own.command(&["daemon", "--foreground"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let pid = child.0.id().to_string();
    own.pids.borrow_mut().push(pid.clone());
    assert!(wait_until(30, || answers(own.port)), "it answers");
    assert!(!own.log().exists(), "no log file in the foreground");
    let killed = Command::new("/bin/kill").args(["-TERM", &pid]).status().unwrap();
    assert!(killed.success());
    let end = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = child.0.try_wait().unwrap() {
            break Some(s);
        }
        if Instant::now() > end {
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let status = status.expect("ended within 10 seconds");
    assert!(status.success(), "{status:?}");
    let mut out = String::new();
    child.0.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(out.contains("Press Ctrl-C to stop."), "{out}");
}
