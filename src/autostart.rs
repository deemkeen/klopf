//! `klopf service install|remove|restart|status`: the daemon as a service of the user.
//!
//! On macOS a LaunchAgent in `~/Library/LaunchAgents`, on Linux a systemd user unit in
//! `~/.config/systemd/user`. Both run `klopf daemon --foreground` as the user, never as root,
//! start it when the user logs in and start it again after a failure, not after `klopf stop`.
//! On Linux it also turns on linger for the account, so that the daemon outlives a logout.
//! The file carries the `PATH` of the shell that installed it: launchd and systemd start a
//! service with a short `PATH` of their own, where a command such as `claude` is not found.
//!
//! `KLOPF_SERVICE_MANAGER=files-only` writes the service file but leaves launchd and systemd
//! alone and starts the daemon as `klopf daemon` does. The tests use it, so they never touch
//! the services of the person who runs them. `KLOPF_TEST_LOGINCTL` names a stand-in for
//! `loginctl` there. `KLOPF_SERVICE_MANAGER=systemd` takes systemd whatever the system is; a
//! test gives it stand-ins for `systemctl` and `loginctl` on the `PATH`.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::service;

/// The launchd label and the systemd unit name.
pub const LABEL: &str = "klopf.daemon";
const UNIT: &str = "klopf.service";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Manager {
    Launchd,
    Systemd,
    /// Writes the file, starts the daemon itself. For tests.
    FilesOnly,
    /// Linux without a systemd user manager: nothing to install.
    None,
}

impl Manager {
    pub fn detect() -> Manager {
        match std::env::var("KLOPF_SERVICE_MANAGER").as_deref() {
            Ok("files-only") => return Manager::FilesOnly,
            Ok("systemd") => return Manager::Systemd,
            _ => {}
        }
        if cfg!(target_os = "macos") {
            return Manager::Launchd;
        }
        let user_manager = Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if user_manager { Manager::Systemd } else { Manager::None }
    }

    /// What the file is, for the person: "LaunchAgent", "systemd user unit".
    fn kind(self) -> &'static str {
        match self {
            Manager::Launchd => "LaunchAgent",
            Manager::Systemd => "systemd user unit",
            Manager::FilesOnly if cfg!(target_os = "macos") => "LaunchAgent (file only)",
            Manager::FilesOnly => "systemd user unit (file only)",
            Manager::None => "none",
        }
    }

    fn launchd_format(self) -> bool {
        self == Manager::Launchd || (self == Manager::FilesOnly && cfg!(target_os = "macos"))
    }
}

/// What goes into the service file.
#[derive(Debug, Clone)]
pub struct Spec {
    pub exe: PathBuf,
    pub data_dir: PathBuf,
    pub port: u16,
    pub path: String,
}

impl Spec {
    pub fn here(data_dir: &Path, port: u16) -> Result<Spec> {
        Ok(Spec {
            exe: std::env::current_exe().context("finding the klopf program")?,
            data_dir: std::path::absolute(data_dir).context("the data directory")?,
            port,
            path: std::env::var("PATH").unwrap_or_default(),
        })
    }

    fn args(&self) -> Vec<String> {
        let mut args = vec![self.exe.to_string_lossy().into_owned()];
        args.extend(["--data-dir".into(), self.data_dir.to_string_lossy().into_owned()]);
        if self.port != klopf::DEFAULT_PORT {
            args.extend(["--port".into(), self.port.to_string()]);
        }
        args.extend(["daemon".into(), "--foreground".into()]);
        args
    }
}

/// The LaunchAgent. `KeepAlive` with `SuccessfulExit` false: started again after a crash,
/// not after `klopf stop`, which ends with exit code 0.
pub fn launchd_plist(spec: &Spec) -> String {
    let x = xml_escape;
    let args: String = spec.args().iter().map(|a| format!("\t\t<string>{}</string>\n", x(a))).collect();
    let log = x(&service::log_path(&spec.data_dir).to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
{args}	</array>
	<key>EnvironmentVariables</key>
	<dict>
		<key>PATH</key>
		<string>{path}</string>
	</dict>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ThrottleInterval</key>
	<integer>10</integer>
	<key>StandardOutPath</key>
	<string>{log}</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#,
        path = x(&spec.path),
    )
}

/// The systemd user unit. `Restart=on-failure`: started again after a crash, not after
/// `klopf stop`.
pub fn systemd_unit(spec: &Spec) -> String {
    let exec: Vec<String> = spec.args().iter().map(|a| systemd_quote(a, true)).collect();
    let log = service::log_path(&spec.data_dir).to_string_lossy().replace('%', "%%");
    format!(
        "[Unit]\n\
         Description=Klopf daemon\n\
         \n\
         [Service]\n\
         ExecStart={exec}\n\
         Environment={path}\n\
         Restart=on-failure\n\
         RestartSec=10\n\
         StandardOutput=append:{log}\n\
         StandardError=append:{log}\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exec = exec.join(" "),
        path = systemd_quote(&format!("PATH={}", spec.path), false),
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One word in double quotes for systemd. In `ExecStart` a `$` would start a variable.
fn systemd_quote(s: &str, exec: bool) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            '$' if exec => out.push_str("$$"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Where the service file goes, under the person's home or config directory.
pub fn file_path(manager: Manager) -> Result<Option<PathBuf>> {
    let dirs = directories::BaseDirs::new().context("could not find the home directory")?;
    Ok(match manager {
        Manager::None => None,
        m if m.launchd_format() => Some(dirs.home_dir().join("Library/LaunchAgents").join(format!("{LABEL}.plist"))),
        _ => Some(dirs.config_dir().join("systemd/user").join(UNIT)),
    })
}

/// Whether the installed file runs the daemon of this data directory and port. The program
/// and the `PATH` may differ.
fn serves(manager: Manager, content: &str, spec: &Spec) -> bool {
    let args = spec.args();
    let rest = &args[1..];
    let fragment: String = if manager.launchd_format() {
        rest.iter().map(|a| format!("<string>{}</string>\n\t\t", xml_escape(a))).collect::<String>()
    } else {
        rest.iter().map(|a| systemd_quote(a, true)).collect::<Vec<_>>().join(" ") + "\n"
    };
    let fragment = fragment.trim_end_matches("\n\t\t");
    content.contains(fragment)
}

fn render(manager: Manager, spec: &Spec) -> String {
    if manager.launchd_format() { launchd_plist(spec) } else { systemd_unit(spec) }
}

/// The user's numeric ID, from `id -u`: no libc needed.
fn uid() -> Result<u32> {
    let out = Command::new("id").arg("-u").output().context("running id -u")?;
    String::from_utf8_lossy(&out.stdout).trim().parse().context("reading the output of id -u")
}

fn refuse_root() -> Result<()> {
    if uid()? == 0 {
        bail!("Klopf runs as your own user, never as root. Run it again without sudo.");
    }
    Ok(())
}

/// Runs a service manager command. Its error output becomes the error.
fn run(program: &str, args: &[&str]) -> Result<()> {
    let out =
        Command::new(program).args(args).stdin(Stdio::null()).output().with_context(|| format!("running {program}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        bail!("`{program} {}` failed: {}", args.join(" "), crate::terminal_safe(why.trim()));
    }
    Ok(())
}

fn quiet(program: impl AsRef<OsStr>, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn launchd_target() -> Result<String> {
    Ok(format!("gui/{}/{LABEL}", uid()?))
}

/// Whether the service manager knows the service now.
fn loaded(manager: Manager) -> Result<bool> {
    Ok(match manager {
        Manager::Launchd => quiet("launchctl", &["print", &launchd_target()?]),
        Manager::Systemd => quiet("systemctl", &["--user", "is-enabled", "--quiet", UNIT]),
        Manager::FilesOnly => file_path(manager)?.is_some_and(|p| p.exists()),
        Manager::None => false,
    })
}

/// What `install` did.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub manager: Manager,
    pub file: Option<PathBuf>,
    /// The file was written or the service loaded.
    pub changed: bool,
    /// The daemon was started.
    pub started: bool,
    pub pid: u32,
    /// systemd only: whether the user's services run without a login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linger: Option<bool>,
    /// Linger was off and this call turned it on.
    #[serde(skip)]
    pub linger_turned_on: bool,
}

/// Installs the service, makes sure the daemon runs under it and, on Linux, that it keeps
/// running when nobody is logged in. Changes nothing when all of that is so already.
pub async fn install(data_dir: &Path, port: u16) -> Result<Installed> {
    let mut i = install_service(data_dir, port).await?;
    if i.linger == Some(false) {
        i.linger = Some(turn_linger_on(i.manager));
        i.linger_turned_on = i.linger == Some(true);
    }
    Ok(i)
}

async fn install_service(data_dir: &Path, port: u16) -> Result<Installed> {
    refuse_root()?;
    let manager = Manager::detect();
    let spec = Spec::here(data_dir, port)?;
    klopf::daemon::files::prepare_dir(&spec.data_dir)?;
    let data_dir = spec.data_dir.as_path();
    let running = service::running(data_dir, port).await?;

    let Some(file) = file_path(manager)? else {
        // No service manager: start it the way `klopf daemon` does.
        let (started, pid) = match running {
            Some(s) => (false, s.pid),
            None => (true, service::spawn(data_dir, port).await?),
        };
        return Ok(Installed {
            manager,
            file: None,
            changed: false,
            started,
            pid,
            linger: None,
            linger_turned_on: false,
        });
    };
    let content = render(manager, &spec);
    let same = std::fs::read_to_string(&file).is_ok_and(|old| old == content);
    if same && loaded(manager)? {
        let old = match running {
            Some(s) if s.version == klopf::VERSION => {
                return Ok(Installed {
                    manager,
                    file: Some(file),
                    changed: false,
                    started: false,
                    pid: s.pid,
                    linger: linger(manager),
                    linger_turned_on: false,
                });
            }
            // A daemon of another version, such as the one before an update: start this one.
            Some(s) => {
                service::stop_quietly(data_dir, port).await?;
                Some(s.pid)
            }
            None => None,
        };
        let pid = start_loaded(manager, data_dir, port, old).await?;
        return Ok(Installed {
            manager,
            file: Some(file),
            changed: false,
            started: true,
            pid,
            linger: linger(manager),
            linger_turned_on: false,
        });
    }

    // A daemon that runs outside the service, or under the old file, holds the port.
    service::stop_quietly(data_dir, port).await?;
    unload(manager)?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(&file, &content).with_context(|| format!("writing {}", file.display()))?;
    // launchd and systemd create the log with the default mode; Klopf's is the person's only.
    let log_from = service::open_log(&service::log_path(data_dir))?.metadata().map(|m| m.len()).unwrap_or(0);
    let pid = match manager {
        Manager::Launchd => {
            run("launchctl", &["bootstrap", &format!("gui/{}", uid()?), &file.to_string_lossy()])?;
            service::wait_started(data_dir, port, None, log_from).await?
        }
        Manager::Systemd => {
            run("systemctl", &["--user", "daemon-reload"])?;
            run("systemctl", &["--user", "enable", UNIT])?;
            run("systemctl", &["--user", "restart", UNIT])?;
            service::wait_started(data_dir, port, None, log_from).await?
        }
        _ => service::spawn(data_dir, port).await?,
    };
    Ok(Installed {
        manager,
        file: Some(file),
        changed: true,
        started: true,
        pid,
        linger: linger(manager),
        linger_turned_on: false,
    })
}

/// Takes the service out of launchd or systemd, which stops a daemon it runs.
fn unload(manager: Manager) -> Result<()> {
    match manager {
        Manager::Launchd => {
            if loaded(manager)? {
                run("launchctl", &["bootout", &launchd_target()?])?;
            }
        }
        Manager::Systemd => {
            let _ = quiet("systemctl", &["--user", "disable", "--now", UNIT]);
        }
        Manager::FilesOnly | Manager::None => {}
    }
    Ok(())
}

/// Starts a loaded service whose daemon does not run, and waits for it.
async fn start_loaded(manager: Manager, data_dir: &Path, port: u16, old: Option<u32>) -> Result<u32> {
    let log_from = service::open_log(&service::log_path(data_dir))?.metadata().map(|m| m.len()).unwrap_or(0);
    match manager {
        Manager::Launchd => run("launchctl", &["kickstart", &launchd_target()?])?,
        // `restart`, not `start`: systemd counts a unit as active until its process has
        // ended, and `start` on an active unit does nothing. `restart` starts one that is
        // not active just the same.
        Manager::Systemd => run("systemctl", &["--user", "restart", UNIT])?,
        _ => return service::spawn(data_dir, port).await,
    }
    service::wait_started(data_dir, port, old, log_from).await
}

/// `klopf daemon` with a service installed: the service manager starts it. `None` when no
/// service is installed.
pub async fn start_installed(data_dir: &Path, port: u16) -> Result<Option<u32>> {
    let manager = Manager::detect();
    if !matches!(manager, Manager::Launchd | Manager::Systemd) || !loaded(manager)? {
        return Ok(None);
    }
    let spec = Spec::here(data_dir, port)?;
    let content = file_path(manager)?.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    if !serves(manager, &content, &spec) {
        return Ok(None);
    }
    let pid = start_loaded(manager, &spec.data_dir, port, None).await?;
    keep_running(manager);
    Ok(Some(pid))
}

/// The program that shows and turns on linger, where there is such a thing. A test that
/// writes only the files gives its own.
fn loginctl(manager: Manager) -> Option<OsString> {
    match manager {
        Manager::Systemd => Some("loginctl".into()),
        Manager::FilesOnly => std::env::var_os("KLOPF_TEST_LOGINCTL"),
        _ => None,
    }
}

/// Whether systemd keeps the user's services running without a login.
fn linger(manager: Manager) -> Option<bool> {
    let out = Command::new(loginctl(manager)?)
        .args(["show-user", &uid().ok()?.to_string(), "--property=Linger", "--value"])
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim() == "yes")
}

/// Turns linger on for this account, and says whether it is on now. systemd lets every
/// account do that for itself, without root and over SSH too; a system without polkit, or one
/// whose admin forbids it, refuses. It never asks for a password.
fn turn_linger_on(manager: Manager) -> bool {
    // Without a name, loginctl means the account it runs as.
    if let Some(program) = loginctl(manager) {
        let _ = quiet(program, &["--no-ask-password", "enable-linger"]);
    }
    linger(manager) == Some(true)
}

/// For a service that the person starts again by hand: a service from before Klopf turned
/// linger on gets it here, after an update.
fn keep_running(manager: Manager) {
    if linger(manager) == Some(false) {
        println!("{}", if turn_linger_on(manager) { LINGER_TURNED_ON } else { LINGER_REFUSED });
    }
}

const LINGER_TURNED_ON: &str = "Klopf now keeps running after you log out (linger is on for your account).";
const LINGER_REFUSED: &str = "Klopf stops when you log out: this computer does not let your account keep programs \
                              running. Someone with admin rights can allow it: sudo loginctl enable-linger <account>";

/// When the service starts and stops, after "Service    …: ".
fn runs_when(linger: Option<bool>) -> &'static str {
    match linger {
        Some(true) => "Klopf starts with this computer and keeps running after you log out.",
        _ => "Klopf starts when you log in.",
    }
}

fn no_systemd() -> String {
    "This system has no systemd user service, so Klopf does not start by itself. After a restart, \
     start it with:\n  klopf daemon"
        .into()
}

/// The lines about the service, for `klopf setup` and `klopf service install`.
pub fn describe(i: &Installed) -> Vec<String> {
    let mut lines = Vec::new();
    match &i.file {
        Some(file) => {
            lines.push(format!("Service    {}: {}. {}", i.manager.kind(), file.display(), runs_when(i.linger)))
        }
        None => lines.push(no_systemd()),
    }
    if i.linger == Some(false) {
        lines.push(LINGER_REFUSED.into());
    }
    lines
}

/// `klopf service install`.
pub async fn cmd_install(data_dir: &Path, port: u16, json: bool) -> Result<()> {
    let i = install(data_dir, port).await?;
    if json {
        println!("{}", serde_json::to_string(&i)?);
        return Ok(());
    }
    println!(
        "{}",
        if i.changed || i.linger_turned_on {
            "The Klopf service is installed."
        } else {
            "The Klopf service was already installed."
        }
    );
    for line in describe(&i) {
        println!("{line}");
    }
    println!("Daemon     running, PID {}. Web UI {}", i.pid, service::web_ui(port));
    Ok(())
}

/// `klopf service remove`: stops the daemon the service runs and deletes the file. The data
/// directory stays.
pub async fn cmd_remove(data_dir: &Path, port: u16) -> Result<()> {
    let manager = Manager::detect();
    let lingers = linger(manager) == Some(true);
    let Some(file) = file_path(manager)? else {
        println!("{}", no_systemd());
        return Ok(());
    };
    let was_loaded = loaded(manager)?;
    if !file.exists() && !was_loaded {
        println!("No Klopf service is installed.");
        return Ok(());
    }
    unload(manager)?;
    if manager == Manager::FilesOnly {
        service::stop_quietly(data_dir, port).await?;
    }
    match std::fs::remove_file(&file) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("deleting {}", file.display())),
    }
    if manager == Manager::Systemd {
        let _ = quiet("systemctl", &["--user", "daemon-reload"]);
    }
    let data_dir = std::path::absolute(data_dir).context("the data directory")?;
    println!("The Klopf service is removed. Klopf no longer starts by itself.");
    if lingers {
        // Other services of this account may need it, so Klopf leaves it.
        println!("Linger stays on for your account. If nothing else needs it: loginctl disable-linger");
    }
    println!("Your data stays in {}.", data_dir.display());
    Ok(())
}

/// `klopf service restart`: stops the daemon and lets the service manager start it again,
/// for example after an update.
pub async fn cmd_restart(data_dir: &Path, port: u16) -> Result<()> {
    let manager = Manager::detect();
    if manager == Manager::None {
        bail!("{}", no_systemd());
    }
    if !loaded(manager)? {
        bail!("No Klopf service is installed. Run `klopf service install`.");
    }
    let spec = Spec::here(data_dir, port)?;
    let content = file_path(manager)?.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    if !serves(manager, &content, &spec) {
        bail!(
            "The Klopf service runs another data directory or port. Run `klopf service install` to switch it to \
             this one."
        );
    }
    let data_dir = spec.data_dir;
    let old = service::running(&data_dir, port).await?.map(|s| s.pid);
    service::stop_quietly(&data_dir, port).await?;
    let pid = start_loaded(manager, &data_dir, port, old).await?;
    println!("Klopf restarted, PID {pid}.");
    keep_running(manager);
    Ok(())
}

/// Whether a loaded service of the user runs the daemon of this data directory and port, so
/// that `klopf service restart` would restart it. Never fails: any doubt is "no".
pub fn serves_here(data_dir: &Path, port: u16) -> bool {
    let manager = Manager::detect();
    if manager == Manager::None || !loaded(manager).unwrap_or(false) {
        return false;
    }
    let Ok(spec) = Spec::here(data_dir, port) else { return false };
    let content = file_path(manager).ok().flatten().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    serves(manager, &content, &spec)
}

/// `klopf service status`.
pub async fn cmd_status(data_dir: &Path, port: u16) -> Result<()> {
    let manager = Manager::detect();
    match file_path(manager)? {
        None => println!("{}", no_systemd()),
        Some(file) if file.exists() && loaded(manager)? => {
            let linger = linger(manager);
            println!("Service    {}: {}. {}", manager.kind(), file.display(), runs_when(linger));
            if linger == Some(false) {
                println!("Klopf stops when you log out. `klopf service install` changes that.");
            }
        }
        Some(file) if file.exists() => {
            println!("Service    {} {} is not loaded. Run `klopf service install`.", manager.kind(), file.display())
        }
        Some(_) => println!("Service    not installed. Run `klopf service install`."),
    }
    match service::running(data_dir, port).await? {
        Some(s) => println!("Daemon     running, PID {}.", s.pid),
        None => println!("Daemon     not running."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            exe: "/Users/ben/.local/bin/klopf".into(),
            data_dir: "/Users/ben/Library/Application Support/klopf".into(),
            port: klopf::DEFAULT_PORT,
            path: "/Users/ben/.local/bin:/opt/homebrew/bin:/usr/bin:/bin".into(),
        }
    }

    #[test]
    fn the_launch_agent_names_the_binary_the_path_and_no_root() {
        let plist = launchd_plist(&spec());
        assert!(plist.contains("<string>klopf.daemon</string>"));
        assert!(plist.contains(
            "<string>/Users/ben/.local/bin/klopf</string>\n\t\t<string>--data-dir</string>\n\t\t\
             <string>/Users/ben/Library/Application Support/klopf</string>\n\t\t<string>daemon</string>\n\t\t\
             <string>--foreground</string>"
        ));
        assert!(
            plist.contains(
                "<key>PATH</key>\n\t\t<string>/Users/ben/.local/bin:/opt/homebrew/bin:/usr/bin:/bin</string>"
            )
        );
        assert!(plist.contains("<key>SuccessfulExit</key>\n\t\t<false/>"), "started again only after a failure");
        assert!(plist.contains("klopf/klopf.log</string>"));
        for root in ["UserName", "GroupName", "root", "sudo"] {
            assert!(!plist.contains(root), "{root}");
        }
        assert!(!plist.contains("--port"), "the default port is not written");
    }

    #[test]
    fn the_systemd_unit_names_the_binary_the_path_and_no_root() {
        let unit = systemd_unit(&Spec { port: 7560, ..spec() });
        assert!(unit.contains(
            "ExecStart=\"/Users/ben/.local/bin/klopf\" \"--data-dir\" \"/Users/ben/Library/Application Support/klopf\" \
             \"--port\" \"7560\" \"daemon\" \"--foreground\"\n"
        ));
        assert!(unit.contains("Environment=\"PATH=/Users/ben/.local/bin:/opt/homebrew/bin:/usr/bin:/bin\"\n"));
        assert!(unit.contains("Restart=on-failure\n"));
        assert!(unit.contains("WantedBy=default.target\n"));
        for root in ["User=", "Group=", "root", "sudo"] {
            assert!(!unit.contains(root), "{root}");
        }
    }

    #[test]
    fn a_service_file_serves_its_own_data_directory_and_port() {
        for manager in [Manager::Launchd, Manager::Systemd] {
            let installed = render(manager, &spec());
            let other_shell = Spec { exe: "/tmp/other/klopf".into(), path: "/usr/bin".into(), ..spec() };
            assert!(serves(manager, &installed, &other_shell), "{manager:?}: program and PATH may differ");
            assert!(!serves(manager, &installed, &Spec { port: 7560, ..spec() }), "{manager:?}: another port");
            let elsewhere = Spec { data_dir: "/Users/ben/Library/Application Support/klopf-2".into(), ..spec() };
            assert!(!serves(manager, &installed, &elsewhere), "{manager:?}: another data directory");
            let on_7560 = render(manager, &Spec { port: 7560, ..spec() });
            assert!(!serves(manager, &on_7560, &spec()), "{manager:?}: the default port");
        }
    }

    #[test]
    fn odd_characters_are_quoted() {
        let s = Spec {
            exe: "/home/a&b/<k>/kl\"opf".into(),
            data_dir: "/home/x/100%/$HOME".into(),
            path: "/a:/b c:/d%e".into(),
            ..spec()
        };
        let plist = launchd_plist(&s);
        assert!(plist.contains("<string>/home/a&amp;b/&lt;k&gt;/kl&quot;opf</string>"));
        let unit = systemd_unit(&s);
        assert!(unit.contains("\"/home/a&b/<k>/kl\\\"opf\""));
        assert!(unit.contains("\"/home/x/100%%/$$HOME\""));
        assert!(unit.contains("Environment=\"PATH=/a:/b c:/d%%e\""));
    }
}
