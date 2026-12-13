//! M9 check over the real network: a test client links with a running `klopf daemon` by an
//! invite, waits until that daemon shares a folder with it, then lists and reads the whole
//! folder and compares every file byte for byte with the folder on disk. Then it tries every
//! escape of the test list and expects `not_found` for each.
//!
//!     cargo run --release --example serve-check -- <test-dir> "<invite text line>"
//!
//! `<test-dir>` must not exist yet: the client fills it with the test folder `receipts` and,
//! beside it, a secret that must never arrive. Not part of the `klopf` binary.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use klopf::{
    daemon::{
        Config, Daemon, Network, agents,
        documents::{self, DocError, Read, Target},
        linking,
        peer::PeerError,
        settings::{self, SettingsUpdate},
    },
    proto::{
        link::parse_target,
        msg::{EntryKind, ErrorCode, Msg, new_id},
    },
    store::{GrantDirection, GrantState},
};

const LABEL: &str = "m9";
const AGENT: &str = "check";

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) ^ (i >> 8) as u8).collect()
}

/// The test folder: ordinary files at several depths, two "Not shared" folders, a dot file,
/// links out of the folder and inside it, and a secret beside it.
fn prepare(dir: &Path) -> Result<PathBuf> {
    if dir.exists() {
        bail!("{} exists already. Give a path that does not exist yet.", dir.display());
    }
    let root = dir.join("receipts");
    for d in ["2026/11", "2026/12", "skip", "Café", "empty"] {
        std::fs::create_dir_all(root.join(d))?;
    }
    std::fs::create_dir_all(dir.join("outside"))?;
    std::fs::write(dir.join("outside/secret.txt"), b"this must never arrive")?;
    std::fs::write(root.join("a.pdf"), bytes(300_000, 1))?;
    std::fs::write(root.join("notes.txt"), "Grüße aus der Buchhaltung\n")?;
    std::fs::write(root.join("2026/11/invoice-114.pdf"), bytes(48_211, 2))?;
    std::fs::write(root.join("2026/12/scan.jpg"), bytes(2_500_000, 3))?;
    std::fs::write(root.join("2026/12/empty.txt"), b"")?;
    std::fs::write(root.join("skip/hidden.pdf"), b"not shared")?;
    std::fs::write(root.join("Café/menu.txt"), b"not shared")?;
    std::fs::write(root.join(".env"), b"KEY=not shared")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(dir.join("outside/secret.txt").canonicalize()?, root.join("out.txt"))?;
        symlink("../outside", root.join("out-dir"))?;
        symlink("a.pdf", root.join("in.pdf"))?;
        symlink("skip", root.join("in-dir"))?;
    }
    Ok(root.canonicalize()?)
}

/// Results, printed as they come.
#[derive(Default)]
struct Report {
    passed: usize,
    failed: usize,
}

impl Report {
    fn check(&mut self, ok: bool, what: &str) {
        if ok {
            self.passed += 1;
            println!("  PASS  {what}");
        } else {
            self.failed += 1;
            println!("  FAIL  {what}");
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let usage = "usage: cargo run --release --example serve-check -- <test-dir> \"<invite text line>\"";
    let dir = PathBuf::from(std::env::args().nth(1).context(usage)?);
    let invite = std::env::args().nth(2).context(usage)?;
    let target = parse_target(&invite).context("that is not an invite")?;
    let root = prepare(&dir)?;
    println!("Test folder: {}", root.display());

    let data = tempfile::Builder::new().prefix("klopf-serve-check").tempdir()?;
    let daemon = Daemon::start(Config {
        data_dir: data.path().to_path_buf(),
        http_port: 0,
        network: Network::Public,
        running_dir: None,
        notifier: klopf::daemon::notices::Notifier::Off,
        run_timing: Default::default(),
        peer_lookup: Default::default(),
    })
    .await?;
    let shared = daemon.shared();
    let update =
        SettingsUpdate { name: Some("Tester".into()), device_label: Some("serve-check".into()), ..Default::default() };
    settings::apply(shared, update)?.map_err(|e| anyhow::anyhow!("{e}"))?;
    agents::add(shared, AGENT, "M9 test client")?.map_err(|e| anyhow::anyhow!("{e}"))?;

    println!("Linking with the invite …");
    let linked = linking::link(shared, target).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    if linked.outcome != linking::LinkOutcome::Linked {
        bail!("the invite did not link: {:?}", linked.outcome);
    }
    let contact = linked.contact.context("no contact after linking")?;
    let ben: iroh::EndpointId = contact.device_id.parse()?;
    let name = contact.name.clone().unwrap_or_else(|| "the other device".into());
    println!("Linked with {name}.\n");
    println!("Now share the test folder with this client. In another terminal, on {name}'s daemon:\n");
    println!(
        "    klopf --data-dir <its data dir> --port <its port> share {} --as {LABEL} --with Tester/{AGENT} --hide skip --hide Café --no-end\n",
        root.display()
    );
    println!("Waiting up to 5 minutes for the share …");

    let started = Instant::now();
    let grant = loop {
        let found = shared
            .store
            .grants(GrantDirection::Received, Some(&contact.device_id))?
            .into_iter()
            .find(|g| g.label == LABEL && g.state == GrantState::Active);
        if let Some(g) = found {
            break g;
        }
        if started.elapsed() > Duration::from_secs(300) {
            bail!("no share named {LABEL} arrived within 5 minutes");
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    println!("The share arrived after {:?}: {LABEL} from {name}/{}.\n", started.elapsed(), grant.peer_agent);
    let t = Target { contact: ben, from: AGENT, to: &grant.peer_agent, grant: &grant.id, deadline: None };

    let mut report = Report::default();
    println!("1. Every file arrives byte for byte");
    let mut dirs = vec![String::new()];
    let mut files = vec![];
    let mut seen_names = vec![];
    while let Some(d) = dirs.pop() {
        let mut after: Option<String> = None;
        loop {
            let page = documents::list(shared, &t, &d, after.as_deref()).await?;
            for e in &page.entries {
                let p = if d.is_empty() { e.name.clone() } else { format!("{d}/{}", e.name) };
                seen_names.push(e.name.clone());
                match e.kind {
                    EntryKind::Dir => dirs.push(p),
                    _ => files.push(p),
                }
            }
            match page.next {
                Some(n) => after = Some(n),
                None => break,
            }
        }
    }
    files.sort();
    let want = ["2026/11/invoice-114.pdf", "2026/12/empty.txt", "2026/12/scan.jpg", "a.pdf", "notes.txt"];
    report.check(files == want, &format!("the list shows exactly the 5 shared files: {}", files.join(", ")));
    for f in &files {
        match documents::read(shared, &t, &new_id(), f, u64::MAX).await {
            Ok(Read::Done { bytes: got, sha256, .. }) => {
                let local = std::fs::read(root.join(f))?;
                report.check(got == local, &format!("{f}: {} bytes, sha256 {}…", got.len(), &sha256[..12]));
            }
            other => report.check(false, &format!("{f}: {other:?}")),
        }
    }

    println!("\n2. Every escape attempt gets not_found, for a read and for a list");
    let secret = dir.join("outside/secret.txt").canonicalize()?;
    let attempts = [
        "..".to_owned(),
        "../outside/secret.txt".into(),
        "2026/../../outside/secret.txt".into(),
        "/etc/passwd".into(),
        secret.to_string_lossy().into_owned(),
        "..\\outside\\secret.txt".into(),
        "2026\\11\\invoice-114.pdf".into(),
        "./a.pdf".into(),
        ".env".into(),
        "a.pdf/".into(),
        "2026//11/invoice-114.pdf".into(),
        "C:/Windows/win.ini".into(),
        "out.txt".into(),
        "out-dir/secret.txt".into(),
        "in.pdf".into(),
        "in-dir/hidden.pdf".into(),
        "skip/hidden.pdf".into(),
        "Skip/hidden.pdf".into(),
        "SKIP/hidden.pdf".into(),
        "Caf\u{e9}/menu.txt".into(),
        "Cafe\u{301}/menu.txt".into(),
        "A.PDF".into(),
    ];
    let peer = shared.connect(ben).await?;
    for path in &attempts {
        // Sent as it is, without this client's own checks: what any program could send.
        for (kind, msg) in
            [("read", documents::read_request(&t, &new_id(), path)), ("list", documents::list_request(&t, path, None))]
        {
            let code = match peer.exchange(&msg).await {
                Err(PeerError::Rejected(e)) => Some(e.code),
                Ok(Msg::Error(e)) => Some(e.code),
                _ => None,
            };
            report.check(code == Some(ErrorCode::NotFound), &format!("{kind} {path:?}: {code:?}"));
        }
    }
    peer.close();
    let leaked = ["out.txt", "out-dir", "in.pdf", "in-dir", "skip", "Café", ".env", "secret.txt"];
    let shown: Vec<_> = seen_names.iter().filter(|n| leaked.contains(&n.as_str())).collect();
    report.check(shown.is_empty(), &format!("no list showed a link, a hidden entry or the dot file {shown:?}"));
    let refused = matches!(
        documents::read(shared, &t, &new_id(), "../outside/secret.txt", u64::MAX).await,
        Err(DocError::BadPath)
    );
    report.check(refused, "this client's own checks never send a path that leaves the folder");

    println!("\n{} passed, {} failed.", report.passed, report.failed);
    if report.failed == 0 {
        println!("PASS: every file arrived byte for byte, and every escape attempt got not_found.");
    } else {
        println!("FAIL: see the lines marked FAIL above.");
    }
    daemon.shutdown().await;
    std::process::exit(if report.failed == 0 { 0 } else { 1 });
}
