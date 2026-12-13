//! `klopf open <computer>`: the web UI of your Klopf on another computer, in the browser here.
//!
//! The way there is the person's own SSH: whoever can sign in there can do everything with
//! `klopf` already, so this gives nobody anything new, and the other computer needs no change.
//! `ssh` runs as a child, asks for a password or a new host key in this terminal itself, and
//! forwards a Unix socket in a directory only this account can open. A local port of `ssh`
//! would be open to every account here; the port the browser uses checks the account
//! ([`crate::http::remote`]). Everything ends with the command.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

use crate::http::{
    self, Listeners, peer,
    remote::{self, Found, Remote},
    text,
};

/// The first local port tried, and how many after it. The address stays the same from one
/// time to the next, so the browser keeps the colors chosen there.
const FIRST_PORT: u16 = 7570;
const PORTS: u16 = 20;

pub struct Options {
    /// What `ssh` takes: a name from `~/.ssh/config`, `user@host` or `ssh://user@host:port`.
    pub computer: String,
    pub remote_port: u16,
    pub local_port: Option<u16>,
    pub browser: bool,
}

/// The name in the address: `dabox` from `anna@dabox`, `192-168-1-5` from an IP address.
pub fn label(computer: &str) -> String {
    let host = computer.strip_prefix("ssh://").unwrap_or(computer);
    let host = host.rsplit('@').next().unwrap_or_default();
    // A port only after ssh://, where an IPv6 address stands in brackets.
    let host = match computer.starts_with("ssh://") {
        true => match host.rsplit_once(':') {
            Some((h, port)) if port.trim_end_matches('/').bytes().all(|b| b.is_ascii_digit()) => h,
            _ => host,
        },
        false => host,
    };
    let mut out = String::new();
    for c in host.chars() {
        match c {
            c if c.is_ascii_alphanumeric() => out.push(c.to_ascii_lowercase()),
            _ if out.is_empty() || out.ends_with('-') => {}
            _ => out.push('-'),
        }
    }
    out.truncate(63);
    let out = out.trim_end_matches('-');
    if out.is_empty() { "computer".into() } else { out.into() }
}

/// What `ssh` is started with.
fn ssh_args(socket: &Path, o: &Options) -> Vec<String> {
    let mut args: Vec<String> = ["-N", "-T", "-a", "-x"].map(str::to_owned).into();
    for option in [
        // A shared connection would keep the way open after this command ends.
        "ControlMaster=no",
        "ControlPath=none",
        // A computer that went to sleep is noticed within a minute.
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "StreamLocalBindMask=0177",
    ] {
        args.extend(["-o".to_owned(), option.to_owned()]);
    }
    args.extend(["-L".to_owned(), format!("{}:127.0.0.1:{}", socket.display(), o.remote_port)]);
    args.extend(["--".to_owned(), o.computer.clone()]);
    args
}

/// A directory only this account can open, removed with everything in it at the end.
struct Private(PathBuf);

impl Private {
    fn new() -> Result<Private> {
        use std::os::unix::fs::DirBuilderExt;
        let name = format!("klopf-open-{:016x}", rand::random::<u64>());
        let mut base = std::env::temp_dir();
        // A socket's path holds about 100 bytes, and `ssh -L` reads a colon as a separator.
        let fits = |p: &Path| p.to_str().is_some_and(|s| s.len() <= 70 && !s.contains([':', ' ', '\\']));
        if !fits(&base) {
            base = "/tmp".into();
        }
        let dir = base.join(name);
        std::fs::DirBuilder::new().mode(0o700).create(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Private(dir))
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The port the browser uses: the one asked for, or the first free one.
async fn listen(port: Option<u16>) -> Result<Listeners> {
    let listeners = match port {
        Some(p) => http::bind(p, peer::Lookup::default()).await?,
        None => {
            let mut found = None;
            for p in FIRST_PORT..FIRST_PORT + PORTS {
                // `http::bind` goes on without ::1. A browser may try it first, so a port
                // somebody has there will not do.
                let taken =
                    std::net::TcpListener::bind(("::1", p)).is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse);
                if !taken && let Ok(l) = http::bind(p, peer::Lookup::default()).await {
                    found = Some(l);
                    break;
                }
            }
            found.with_context(|| text::open_no_port(FIRST_PORT, FIRST_PORT + PORTS - 1))?
        }
    };
    if listeners.others_can_reach() {
        bail!(text::OPEN_OTHERS_CAN_REACH);
    }
    Ok(listeners)
}

/// Runs until Ctrl-C, or until the connection ends.
pub async fn run(o: Options) -> Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    if o.computer.is_empty() || o.computer.starts_with('-') {
        bail!(text::OPEN_BAD_NAME);
    }
    let listeners = listen(o.local_port).await?;
    let dir = Private::new()?;
    let socket = dir.0.join("s");
    let remote = Remote::new(&socket, o.remote_port, &o.computer)?;

    let (mut int, mut term, mut hup) =
        (signal(SignalKind::interrupt())?, signal(SignalKind::terminate())?, signal(SignalKind::hangup())?);
    let stop = async {
        tokio::select! { _ = int.recv() => {}, _ = term.recv() => {}, _ = hup.recv() => {} }
    };
    tokio::pin!(stop);

    let mut ssh = Command::new("ssh")
        .args(ssh_args(&socket, &o))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => anyhow::anyhow!(text::OPEN_NO_SSH),
            _ => anyhow::Error::from(e).context("starting ssh"),
        })?;

    let mut said = tokio::spawn(show(ssh.stderr.take().expect("piped")));

    // `ssh` may wait for a password as long as the person needs.
    let found = tokio::select! {
        () = &mut stop => {
            end(&mut ssh).await;
            return Ok(());
        }
        _ = ssh.wait() => {
            last_words(&mut said).await;
            bail!(text::open_no_way(&o.computer));
        }
        found = ready(&socket, &remote) => found,
    };
    let problem = match found {
        Found::Klopf => None,
        Found::OtherAccount => Some(text::open_other_account(&o.computer)),
        Found::Foreign => Some(text::open_foreign(&o.computer, o.remote_port)),
        Found::Nothing | Found::NotYet => Some(text::open_nothing(&o.computer, o.remote_port)),
    };
    if let Some(p) = problem {
        end(&mut ssh).await;
        last_words(&mut said).await;
        bail!(p);
    }

    let name = format!("{}.localhost", label(&o.computer));
    let url = format!("http://{name}:{}/", listeners.port());
    // Dropped with the runtime: an open page must not hold up the end.
    let _server = remote::serve(listeners, &name, remote);
    println!("{}", text::open_ready(&o.computer, &url));
    if o.browser {
        browse(&url);
    }
    tokio::select! {
        () = &mut stop => {
            end(&mut ssh).await;
            Ok(())
        }
        _ = ssh.wait() => {
            last_words(&mut said).await;
            bail!(text::open_ended(&o.computer));
        }
    }
}

/// Shows what `ssh` says, but for a line that macOS's `ssh` writes for every connection
/// through a Unix socket and that means nothing. It asks for passwords on the terminal
/// itself, not here.
async fn show(from: tokio::process::ChildStderr) {
    let mut lines = BufReader::new(from).split(b'\n');
    while let Ok(Some(line)) = lines.next_segment().await {
        let line = String::from_utf8_lossy(&line);
        if !line.starts_with("setsockopt TCP_NODELAY:") {
            eprintln!("{}", line.trim_end_matches('\r'));
        }
    }
}

/// `ssh` ended: what it said last comes before our own sentence.
async fn last_words(said: &mut tokio::task::JoinHandle<()>) {
    let _ = tokio::time::timeout(std::time::Duration::from_millis(500), said).await;
}

/// Waits for the socket, then says what is behind it.
async fn ready(socket: &Path, remote: &Remote) -> Found {
    loop {
        if socket.exists() {
            match remote.find().await {
                Found::NotYet => {}
                found => return found,
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Ctrl-C reaches `ssh` too, and it puts the terminal back as it was if it was asking for a
/// password. So it gets a moment before it is killed.
async fn end(ssh: &mut Child) {
    if tokio::time::timeout(std::time::Duration::from_millis(500), ssh.wait()).await.is_err() {
        let _ = ssh.kill().await;
    }
}

/// Opens the browser, if this computer has a screen. The address is printed anyway.
fn browse(url: &str) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        "xdg-open"
    } else {
        return;
    };
    let null = std::process::Stdio::null;
    if let Ok(mut child) =
        std::process::Command::new(program).arg(url).stdin(null()).stdout(null()).stderr(null()).spawn()
    {
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_names_the_computer() {
        for (typed, name) in [
            ("dabox", "dabox"),
            ("anna@DaBox", "dabox"),
            ("dabox.example.net", "dabox-example-net"),
            ("anna@192.168.1.5", "192-168-1-5"),
            ("ssh://anna@dabox:2222", "dabox"),
            ("ssh://dabox", "dabox"),
            ("ssh://anna@[fe80::1]:22", "fe80-1"),
            ("fe80::1", "fe80-1"),
            ("_", "computer"),
            ("-evil\"<", "evil"),
        ] {
            assert_eq!(label(typed), name, "{typed}");
        }
        assert_eq!(label(&"a".repeat(80)).len(), 63);
    }

    #[test]
    fn ssh_gets_the_computer_as_a_name_and_never_as_an_option() {
        let o = Options { computer: "dabox".into(), remote_port: 7557, local_port: None, browser: false };
        let args = ssh_args(Path::new("/tmp/k/s"), &o);
        assert_eq!(args[args.len() - 4..], ["-L", "/tmp/k/s:127.0.0.1:7557", "--", "dabox"]);
    }

    #[test]
    fn the_socket_lies_where_only_this_account_can_go() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Private::new().unwrap();
        let path = dir.0.clone();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(path.join("s").as_os_str().len() < 100);
        drop(dir);
        assert!(!path.exists());
    }
}
