//! `klopf daemon` starts a daemon that runs on its own, apart from the shell that started it.
//! `klopf stop` ends it, `klopf logs` shows what it wrote. `klopf daemon --foreground` runs in
//! the terminal as before.
//!
//! These tests run the real binary, each with its own data directory, home directory and
//! port, so they never touch a daemon of the person.

#[path = "common/port.rs"]
mod port;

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
        let port = port::free();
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
            // Never launchd or systemd of the person who runs the tests.
            .env("KLOPF_SERVICE_MANAGER", "files-only")
            .env_remove("XDG_CONFIG_HOME")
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

    // `klopf stop` comes back once the process has ended, not only once its port is closed.
    let stop = own.run(&["stop"]);
    assert!(stop.status.success(), "{}", stderr(&stop));
    assert!(stdout(&stop).contains("Klopf stopped."), "{}", stdout(&stop));
    assert!(!alive(&pid), "the process ended before `klopf stop` came back");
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
        let took = started.elapsed();
        let mut said = String::new();
        child.0.stdout.take().unwrap().read_to_string(&mut said).unwrap();
        assert!(!status.success(), "klopf {args:?} on port {} succeeded after {took:?}: {said}", own.port);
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
    assert!(out.contains("Stopping."), "{out}");
    // Under launchd and systemd the output is a file: no lines meant for a person.
    assert!(!out.contains("Press Ctrl-C to stop."), "{out}");
}

// ---------- klopf setup and klopf service (R2) ----------

impl Own {
    /// Where `klopf service install` writes the service file under this test's home.
    fn service_file(&self) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.home.path().join("Library/LaunchAgents/klopf.daemon.plist")
        } else {
            self.home.path().join(".config/systemd/user/klopf.service")
        }
    }

    /// Runs a command and remembers the PID it printed, so the test ends that daemon.
    fn run_noting_pid(&self, args: &[&str]) -> Output {
        let out = self.run(args);
        if let Some(pid) = pid_in(&stdout(&out)) {
            self.pids.borrow_mut().push(pid);
        }
        out
    }
}

/// `klopf setup` installs the service, starts the daemon and stores the names. Run again, it
/// changes nothing and says so: same file, same daemon, same names.
#[test]
fn setup_twice_changes_nothing_the_second_time() {
    let own = Own::new();
    let first = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(first.status.success(), "{}", stderr(&first));
    let text = stdout(&first);
    assert!(text.starts_with("Klopf is set up.\n"), "{text}");
    assert!(text.contains("Name       Ben (Laptop)"), "{text}");
    assert!(text.contains("klopf agent add <name>"), "the next step: {text}");
    let pid = pid_in(&text).expect("a PID");
    assert!(alive(&pid));

    let file = own.service_file();
    let content = std::fs::read_to_string(&file).expect("the service file");
    assert!(content.contains(KLOPF), "the binary");
    assert!(content.contains(&std::env::var("PATH").unwrap()), "the PATH of the installing shell");
    let modified = std::fs::metadata(&file).unwrap().modified().unwrap();

    let second = own.run_noting_pid(&["setup"]);
    assert!(second.status.success(), "{}", stderr(&second));
    let text = stdout(&second);
    assert!(text.starts_with("Klopf is set up. Nothing changed.\n"), "{text}");
    assert!(text.contains("Name       Ben (Laptop)"), "{text}");
    assert_eq!(pid_in(&text).as_deref(), Some(pid.as_str()), "the same daemon");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), content, "the same file");
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), modified, "not written again");

    // The same flags again change nothing either.
    let third = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(stdout(&third).starts_with("Klopf is set up. Nothing changed.\n"), "{}", stdout(&third));
}

/// Without the flags, without stored names and without a terminal, setup says what it needs.
#[test]
fn setup_without_a_terminal_needs_the_flags() {
    let own = Own::new();
    let out = own.run_noting_pid(&["setup"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("Give your name with --name and this computer's name with --device"),
        "{}",
        stderr(&out)
    );
}

/// Every `--json` output is one line and parses.
#[test]
fn json_output_is_one_line() {
    let own = Own::new();
    let one_line = |out: &Output| -> serde_json::Value {
        assert!(out.status.success(), "{}", stderr(out));
        let text = stdout(out);
        assert_eq!(text.matches('\n').count(), 1, "one line: {text}");
        assert!(text.ends_with('\n'));
        serde_json::from_str(text.trim_end()).unwrap_or_else(|e| panic!("{e}: {text}"))
    };
    let setup = own.run(&["setup", "--name", "Ben", "--device", "Laptop", "--json"]);
    let v = one_line(&setup);
    own.pids.borrow_mut().push(v["service"]["pid"].to_string());
    assert_eq!(v["changed"], true);
    assert_eq!(v["name"], "Ben");
    assert_eq!(v["device"], "Laptop");
    assert_eq!(v["next"], "klopf agent add <name>");
    assert_eq!(one_line(&own.run(&["setup", "--json"]))["changed"], false);

    let status = one_line(&own.run(&["status", "--json"]));
    assert_eq!(status["running"], true);
    assert_eq!(status["name"], "Ben");
    assert_eq!(status["pid"], v["service"]["pid"]);
    let invite = one_line(&own.run(&["invite", "--json"]));
    // The invite itself is a secret of the test: not in a failure message.
    assert!(invite["url"].as_str().unwrap().starts_with("http://klopf.localhost:"), "the link");
    assert!(invite["text"].as_str().unwrap().starts_with("klopf:"), "the text line");
    let contacts = one_line(&own.run(&["contacts", "--json"]));
    assert_eq!(contacts, serde_json::json!([]));

    let installed = one_line(&own.run(&["service", "install", "--json"]));
    assert_eq!(installed["changed"], false);

    own.run(&["stop"]);
    let down = own.run(&["status", "--json"]);
    assert!(!down.status.success(), "exit code 1 when it does not run");
    assert_eq!(stdout(&down), "{\"running\":false}\n");
}

/// `klopf service status`, `restart` and `remove`.
#[test]
fn service_status_restart_and_remove() {
    let own = Own::new();
    let out = own.run(&["service", "status"]);
    assert!(stdout(&out).contains("Service    not installed. Run `klopf service install`."), "{}", stdout(&out));
    assert!(stdout(&out).contains("Daemon     not running."));

    let out = own.run_noting_pid(&["service", "install"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("The Klopf service is installed."), "{}", stdout(&out));
    let first = pid_in(&stdout(&out)).unwrap();
    let out = own.run(&["service", "status"]);
    assert!(stdout(&out).contains("Klopf starts when you log in."), "{}", stdout(&out));
    assert!(stdout(&out).contains(&format!("Daemon     running, PID {first}.")), "{}", stdout(&out));

    let out = own.run_noting_pid(&["service", "restart"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let second = pid_in(&stdout(&out)).unwrap();
    assert_ne!(first, second, "a new daemon");
    assert!(wait_until(10, || !alive(&first)), "the old one ended");

    let out = own.run(&["service", "remove"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("The Klopf service is removed."), "{}", stdout(&out));
    assert!(stdout(&out).contains(&format!("Your data stays in {}", own.data.path().display())), "{}", stdout(&out));
    assert!(!own.service_file().exists());
    assert!(own.data.path().join("api-token").exists(), "the data stays");
    assert!(wait_until(10, || !alive(&second)), "the daemon ended");
    let out = own.run(&["service", "remove"]);
    assert!(stdout(&out).contains("No Klopf service is installed."), "{}", stdout(&out));
}

/// `klopf service restart` under systemd, with stand-ins for `systemctl` and `loginctl`.
/// systemd counts a unit as active until its process has ended, and `start` on an active
/// unit does nothing: Klopf stayed stopped (0.5.0 and 0.5.1). So Klopf waits for the old
/// process to end, and asks for `restart`.
#[test]
fn restart_under_systemd_starts_klopf_again() {
    use std::os::unix::fs::PermissionsExt;

    let own = Own::new();
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).display().to_string();
    // The unit is active while its process is there. `start` does nothing for an active
    // unit; `restart` ends it first. Each of the two notes whether the unit was active.
    let systemctl = format!(
        r#"#!/bin/sh
pidfile='{pid}'
active() {{ [ -s "$pidfile" ] && /bin/kill -0 "$(cat "$pidfile")" 2>/dev/null; }}
note() {{ if active; then echo "$1 active" >> '{calls}'; else echo "$1 inactive" >> '{calls}'; fi; }}
start() {{
  '{klopf}' --data-dir '{data}' --port {port} daemon --foreground >> '{data}/klopf.log' 2>&1 < /dev/null &
  echo $! > "$pidfile"
}}
end() {{ if active; then /bin/kill "$(cat "$pidfile")"; while active; do sleep 0.1; done; fi; }}
case "$*" in
  '--user show-environment') ;;
  '--user is-enabled --quiet klopf.service') [ -e '{enabled}' ] ;;
  '--user daemon-reload') ;;
  '--user enable klopf.service') touch '{enabled}' ;;
  '--user start klopf.service') note start; active || start ;;
  '--user restart klopf.service') note restart; end; start ;;
  '--user disable --now klopf.service') rm -f '{enabled}'; end ;;
  *) echo "unexpected: $*" >> '{calls}'; exit 1 ;;
esac
"#,
        pid = at("unit.pid"),
        calls = at("calls"),
        enabled = at("enabled"),
        klopf = KLOPF,
        data = own.data.path().display(),
        port = own.port,
    );
    let loginctl = "#!/bin/sh\ncase \"$*\" in show-user*) echo yes;; *) exit 2;; esac\n";
    for (name, script) in [("systemctl", systemctl.as_str()), ("loginctl", loginctl)] {
        let program = dir.path().join(name);
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
    }
    let run = |args: &[&str]| {
        let out = own
            .command(args)
            .env("KLOPF_SERVICE_MANAGER", "systemd")
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .output()
            .unwrap();
        assert!(out.status.success(), "klopf {args:?}: {}{}", stdout(&out), stderr(&out));
        own.pids.borrow_mut().extend(pid_in(&stdout(&out)));
        stdout(&out)
    };
    let calls = || std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default();

    let text = run(&["service", "install"]);
    assert!(text.contains("The Klopf service is installed."), "{text}");
    let first = pid_in(&text).unwrap();
    assert!(alive(&first));

    // The restart: Klopf runs again, as a new process.
    let text = run(&["service", "restart"]);
    let second = pid_in(&text).unwrap();
    assert!(text.contains(&format!("Klopf restarted, PID {second}.")), "{text}");
    assert_ne!(first, second, "a new daemon");
    assert!(alive(&second) && !alive(&first));
    assert!(answers(own.port));
    assert!(run(&["service", "status"]).contains(&format!("Daemon     running, PID {second}.")));
    // When Klopf asked systemd, the old process had ended, and it asked for `restart`.
    assert_eq!(calls(), "restart inactive\nrestart inactive\n", "the install, then the restart");

    // `klopf daemon` after `klopf stop` starts it through the service, with `restart` too.
    assert!(run(&["stop"]).contains("Klopf stopped."));
    assert!(!alive(&second), "the process ended before `klopf stop` came back");
    let text = run(&["daemon"]);
    assert!(text.contains("Klopf is running as a service, PID "), "{text}");
    let third = pid_in(&text).unwrap();
    assert!(alive(&third) && third != second);
    assert_eq!(calls().lines().last(), Some("restart inactive"));
    assert!(!calls().contains("start active") && !calls().contains("unexpected"), "{}", calls());

    let text = run(&["service", "remove"]);
    assert!(text.contains("The Klopf service is removed."), "{text}");
    assert!(wait_until(10, || !alive(&third)), "the daemon ended");
}

/// A Linux account with linger off: Klopf turns it on itself, once, without asking for a
/// password. Where the system refuses, it says so and is set up all the same.
#[test]
fn klopf_turns_linger_on_itself() {
    use std::os::unix::fs::PermissionsExt;
    let script = |dir: &std::path::Path, allowed: bool| {
        let program = dir.join("loginctl");
        let (state, calls) = (dir.join("linger"), dir.join("calls"));
        let turn_on = if allowed { format!("touch '{}'", state.display()) } else { "exit 1".into() };
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\ncase \"$*\" in\n\
                 show-user*--property=Linger*) if [ -e '{}' ]; then echo yes; else echo no; fi;;\n\
                 '--no-ask-password enable-linger') echo on >> '{}'; {turn_on};;\n\
                 *) exit 2;;\nesac\n",
                state.display(),
                calls.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        program
    };
    let calls = |dir: &std::path::Path| {
        std::fs::read_to_string(dir.join("calls")).map(|s| s.lines().count()).unwrap_or_default()
    };
    let keeps = "Klopf starts with this computer and keeps running after you log out.";

    let own = Own::new();
    let dir = tempfile::tempdir().unwrap();
    let program = script(dir.path(), true);
    let run = |args: &[&str]| {
        let out = own.command(args).env("KLOPF_TEST_LOGINCTL", &program).output().unwrap();
        assert!(out.status.success(), "{}", stderr(&out));
        own.pids.borrow_mut().extend(pid_in(&stdout(&out)));
        stdout(&out)
    };
    let text = run(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(text.contains(keeps), "{text}");
    assert!(!text.contains("loginctl"), "nothing left to do for the person: {text}");
    let text = run(&["setup"]);
    assert!(text.starts_with("Klopf is set up. Nothing changed.\n"), "{text}");
    assert_eq!(calls(dir.path()), 1, "turned on once");

    // A service from before: linger is off while everything else is in place.
    std::fs::remove_file(dir.path().join("linger")).unwrap();
    let text = run(&["service", "status"]);
    assert!(text.contains("Klopf stops when you log out."), "{text}");
    assert_eq!(calls(dir.path()), 1, "looking changes nothing");
    let text = run(&["service", "restart"]);
    assert!(text.contains("Klopf now keeps running after you log out"), "{text}");
    assert!(run(&["service", "status"]).contains(keeps));
    std::fs::remove_file(dir.path().join("linger")).unwrap();
    let text = run(&["setup"]);
    assert!(text.starts_with("Klopf is set up.\n"), "linger changed: {text}");
    assert_eq!(calls(dir.path()), 3);

    let text = run(&["service", "remove"]);
    assert!(text.contains("Linger stays on for your account."), "{text}");

    // Refused: no polkit, or the admin forbids it.
    let own = Own::new();
    let dir = tempfile::tempdir().unwrap();
    let program = script(dir.path(), false);
    let out = own
        .command(&["setup", "--name", "Ben", "--device", "Laptop"])
        .env("KLOPF_TEST_LOGINCTL", &program)
        .output()
        .unwrap();
    own.pids.borrow_mut().extend(pid_in(&stdout(&out)));
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("sudo loginctl enable-linger <account>"), "{}", stdout(&out));
    let out = own.command(&["setup", "--json"]).env("KLOPF_TEST_LOGINCTL", &program).output().unwrap();
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["service"]["linger"], false);
    assert_eq!(v["changed"], false);
}

/// `klopf agent add` and `klopf agent connect` print the lines for Claude Code, Codex and
/// other MCP clients, with the full path to `klopf` when it is not on the PATH and this
/// Klopf's data directory and port.
#[test]
fn agent_add_and_connect_print_the_connect_lines() {
    let own = Own::new();
    let setup = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(setup.status.success(), "{}", stderr(&setup));
    let me = std::fs::canonicalize(KLOPF).unwrap();
    let data = own.data.path().display().to_string();
    let server = format!(
        "{} --data-dir {} --port {} mcp --agent tax",
        klopf::connect::sh_quote(&me.display().to_string()),
        klopf::connect::sh_quote(&data),
        own.port
    );

    // The test binary is not on the PATH of the command.
    let add = own.command(&["agent", "add", "tax"]).env("PATH", "/usr/bin:/bin").output().unwrap();
    assert!(add.status.success(), "{}", stderr(&add));
    let text = stdout(&add);
    assert!(text.starts_with("Added tax."), "{text}");
    assert!(text.contains(&format!("claude mcp add --transport stdio --scope user klopf -- {server}\n")), "{text}");
    assert!(text.contains(&format!("codex mcp add klopf -- {server}\n")), "{text}");
    let json_start = text.find("  {").expect("the JSON");
    let json_end = text.rfind("  }").unwrap() + 3;
    let v: serde_json::Value = serde_json::from_str(&text[json_start..json_end]).unwrap();
    assert_eq!(v["mcpServers"]["klopf"]["command"], me.display().to_string());
    assert_eq!(
        v["mcpServers"]["klopf"]["args"],
        serde_json::json!(["--data-dir", data, "--port", own.port.to_string(), "mcp", "--agent", "tax"])
    );

    let connect = own.command(&["agent", "connect", "tax"]).env("PATH", "/usr/bin:/bin").output().unwrap();
    assert!(connect.status.success(), "{}", stderr(&connect));
    assert!(text.ends_with(&stdout(&connect)), "the same lines");

    // On the PATH, the name is enough.
    let dir = me.parent().unwrap().display().to_string();
    let on_path =
        own.command(&["agent", "connect", "tax"]).env("PATH", format!("{dir}:/usr/bin:/bin")).output().unwrap();
    assert!(stdout(&on_path).contains("codex mcp add klopf -- klopf --data-dir"), "{}", stdout(&on_path));

    let missing = own.run(&["agent", "connect", "nobody"]);
    assert!(!missing.status.success());
    assert!(stderr(&missing).contains("You have no agent with that name."), "{}", stderr(&missing));
}

/// A CLI that talks to a daemon of another version says so, with what to do. The daemon
/// here is a stand-in that answers `/api/status` with another version.
#[test]
fn a_daemon_of_another_version_is_named() {
    // Bound first and kept, so no other test can take the port in between.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut own = Own::new();
    own.port = listener.local_addr().unwrap().port();
    std::fs::write(own.data.path().join("api-token"), "ab".repeat(32)).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).unwrap();
        let body = r#"{"deviceId":"x","name":"Ben","deviceLabel":"Laptop","online":true,"pendingKnocks":0,"unread":0,"rev":1,"pid":4711}"#;
        let answer = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nx-klopf-version: 0.0.1\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(answer.as_bytes()).unwrap();
    });
    let out = own.run(&["status"]);
    server.join().unwrap();
    let mine = env!("CARGO_PKG_VERSION");
    assert!(
        // No service is installed here, so the way to restart is stop and start.
        stderr(&out)
            .contains(&format!("The daemon runs 0.0.1, this is {mine}. Run `klopf stop`, then `klopf daemon`.")),
        "{}",
        stderr(&out)
    );
    assert!(stdout(&out).contains("Name       Ben (Laptop)"), "the command still works: {}", stdout(&out));
}

/// `klopf --version`: the version, and the commit only when the build was given one.
#[test]
fn version_names_the_version() {
    let out = Command::new(KLOPF).arg("--version").output().unwrap();
    let text = stdout(&out);
    let mine = env!("CARGO_PKG_VERSION");
    match option_env!("KLOPF_COMMIT").filter(|c| !c.is_empty()) {
        Some(c) => assert_eq!(text, format!("klopf {mine} ({})\n", &c[..c.len().min(12)])),
        None => assert_eq!(text, format!("klopf {mine}\n")),
    }
}

/// An agent that waits for a message for up to a minute does not hold the stop: whoever
/// restarts or updates Klopf would give up before that.
#[test]
fn a_waiting_agent_does_not_hold_the_stop() {
    let own = Own::new();
    let setup = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(setup.status.success(), "{}", stderr(&setup));
    assert!(own.run(&["agent", "add", "books"]).status.success());
    let mut wait = own.command(&["inbox", "--agent", "books", "--wait", "60"]);
    let mut waits = Killed(wait.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    std::thread::sleep(Duration::from_secs(1));
    assert!(waits.0.try_wait().unwrap().is_none(), "it waits");
    let begun = Instant::now();
    let stop = own.run(&["stop"]);
    assert!(stop.status.success(), "{}", stderr(&stop));
    assert!(begun.elapsed() < Duration::from_secs(10), "it took {:?}", begun.elapsed());
    assert!(wait_until(5, || waits.0.try_wait().unwrap().is_some()), "the one that waits ends too");
}

/// `klopf agent list`: the agents on this computer, one line each, or JSON lines with --json.
#[test]
fn agent_list_names_the_agents_on_this_computer() {
    let own = Own::new();
    let setup = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(setup.status.success(), "{}", stderr(&setup));

    let empty = own.run(&["agent", "list"]);
    assert!(empty.status.success(), "{}", stderr(&empty));
    assert_eq!(stdout(&empty), "No agents yet. Add one with `klopf agent add <name>`.\n");
    let empty_json = own.run(&["agent", "list", "--json"]);
    assert_eq!(stdout(&empty_json), "", "no lines, no text");

    for args in [
        &["agent", "add", "tax", "--description", "Taxes"][..],
        &["agent", "add", "books"][..],
        &["agent", "set", "books", "--notify"][..],
    ] {
        let out = own.run(args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
    }

    let list = own.run(&["agent", "list"]);
    assert!(list.status.success(), "{}", stderr(&list));
    assert_eq!(
        stdout(&list),
        "books: hidden. You get a notice for each message.\n\
         tax: hidden. Messages wait in its inbox.\n"
    );

    let json = own.run(&["agent", "list", "--json"]);
    assert!(json.status.success(), "{}", stderr(&json));
    let lines: Vec<serde_json::Value> =
        stdout(&json).lines().map(|l| serde_json::from_str(l).expect("one JSON object per line")).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["name"], "books");
    assert_eq!(lines[0]["onMessage"], "notify");
    assert_eq!(lines[1]["name"], "tax");
    assert_eq!(lines[1]["description"], "Taxes");
    assert_eq!(lines[1]["visibleToAll"], false);
    assert_eq!(lines[1]["visibleTo"], serde_json::json!([]));
    assert_eq!(lines[1]["onMessage"], "nothing");
}

/// `klopf version`: this Klopf with its commit, and the version of the running daemon, or
/// that none runs. Exit code 0 either way.
#[test]
fn version_names_this_klopf_and_the_daemon() {
    let own = Own::new();
    let mine = env!("CARGO_PKG_VERSION");
    let first = match option_env!("KLOPF_COMMIT").filter(|c| !c.is_empty()) {
        Some(c) => format!("klopf      {mine} ({})\n", &c[..c.len().min(12)]),
        None => format!("klopf      {mine}\n"),
    };

    let down = own.run(&["version"]);
    assert!(down.status.success(), "{}", stderr(&down));
    assert_eq!(stdout(&down), format!("{first}Daemon     not running. Start it with `klopf daemon`.\n"));
    let down_json = own.run(&["version", "--json"]);
    assert!(down_json.status.success());
    let v: serde_json::Value = serde_json::from_str(stdout(&down_json).trim()).unwrap();
    assert_eq!(v["version"], mine);
    assert_eq!(v["daemon"], serde_json::json!({ "running": false }));

    let setup = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(setup.status.success(), "{}", stderr(&setup));
    let up = own.run(&["version"]);
    assert!(up.status.success(), "{}", stderr(&up));
    let text = stdout(&up);
    assert!(text.starts_with(&first), "{text}");
    assert!(text.contains(&format!("Daemon     {mine}, PID ")), "{text}");
    assert_eq!(stderr(&up), "", "same version: no note");
    let up_json = own.run(&["version", "--json"]);
    let v: serde_json::Value = serde_json::from_str(stdout(&up_json).trim()).unwrap();
    assert_eq!(v["daemon"]["running"], true);
    assert_eq!(v["daemon"]["version"], mine);
    assert!(v["daemon"]["pid"].as_u64().is_some_and(|p| p > 0), "{v}");
}

/// `klopf settings` prints the limit; `--limit` changes it, and a value outside 1 to 1,000
/// is refused with the sentence and exit code 1.
#[test]
fn settings_shows_and_changes_the_limit() {
    let own = Own::new();
    let setup = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(setup.status.success(), "{}", stderr(&setup));
    let out = own.run(&["settings"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "Limit      60 starts or calls an hour, and messages per conversation\n");
    let out = own.run(&["settings", "--limit", "120"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "The limit was changed from 60 to 120.\n");
    let out = own.run(&["settings", "--json"]);
    let v: serde_json::Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    assert_eq!(v["limit"], 120);
    let out = own.run(&["settings", "--limit", "0"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out), "Give the limit as a number from 1 to 1,000.\n");
    let out = own.run(&["continue", "01NOSUCHMESSAGE"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out), "This message does not exist.\n");
}

/// `klopf settings --name` and `--device` rename; the same names again change nothing, and an
/// empty name is refused.
#[test]
fn settings_change_the_names() {
    let own = Own::new();
    let setup = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(setup.status.success(), "{}", stderr(&setup));
    let out = own.run(&["settings", "--name", "Dimi", "--device", "Mac"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "You are now Dimi (Mac). Your contacts get the new name by themselves, each when their computer is online.\n"
    );
    let out = own.run(&["settings", "--device", "Mac"]);
    assert_eq!(stdout(&out), "Your name and this computer's are like that already.\n");
    let out = own.run(&["settings", "--json"]);
    let v: serde_json::Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    assert_eq!((v["name"].as_str(), v["device"].as_str()), (Some("Dimi"), Some("Mac")));
    let out = own.run(&["status"]);
    assert!(stdout(&out).contains("Dimi (Mac)"), "{}", stdout(&out));
    let out = own.run(&["settings", "--name", " "]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!stderr(&out).is_empty());
}

/// `klopf settings --picture` takes a small PNG and refuses anything else; `--no-picture` removes it.
#[test]
fn settings_set_the_picture() {
    let own = Own::new();
    let setup = own.run_noting_pid(&["setup", "--name", "Ben", "--device", "Laptop"]);
    assert!(setup.status.success(), "{}", stderr(&setup));
    let dir = tempfile::tempdir().unwrap();
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let png = dir.path().join("me.png");
    std::fs::write(&png, data_encoding::BASE64.decode(dot.as_bytes()).unwrap()).unwrap();
    let svg = dir.path().join("me.svg");
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#).unwrap();

    let out = own.run(&["settings", "--picture", svg.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out), "Klopf takes a PNG, JPEG or WebP picture.\n");
    let out = own.run(&["settings", "--picture", png.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("Saved. Your contacts get the new picture"), "{}", stdout(&out));
    let v: serde_json::Value = serde_json::from_str(stdout(&own.run(&["settings", "--json"])).trim()).unwrap();
    assert_eq!(v["picture"], true);
    let out = own.run(&["settings", "--no-picture"]);
    assert_eq!(stdout(&out), "The picture is removed. Your contacts see your initial again.\n");
}
