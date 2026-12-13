//! M1 check over the real network: start a second daemon in a temporary data directory and
//! exchange `hello` with a running `klopf daemon`, by its device ID alone.
//!
//!     cargo run --example hello -- <device-id>
//!
//! Not part of the `klopf` binary. In M2, `klopf link` replaces it.

use std::time::Instant;

use anyhow::{Context, Result};
use klopf::daemon::{Config, Daemon, Network};

#[tokio::main]
async fn main() -> Result<()> {
    let id = std::env::args().nth(1).context("usage: cargo run --example hello -- <device-id>")?;
    let remote: iroh::EndpointId = id.trim().parse().context("not a device ID")?;

    let dir = tempfile::tempdir()?;
    let daemon = Daemon::start(Config {
        data_dir: dir.path().to_path_buf(),
        http_port: 0,
        network: Network::Public,
        running_dir: None,
        notifier: klopf::daemon::notices::Notifier::Off,
        run_timing: Default::default(),
        peer_lookup: Default::default(),
    })
    .await?;
    println!("second daemon started, device {}", daemon.id().fmt_short());

    let t = Instant::now();
    let peer = daemon.connect(remote).await?;
    let h = peer.remote_hello();
    println!(
        "hello from {}: software {}, versions {:?}, features {:?}, their clock {} ({:?})",
        remote.fmt_short(),
        h.software,
        h.versions,
        h.features,
        h.now.as_deref().unwrap_or("?"),
        t.elapsed()
    );
    peer.close();
    daemon.shutdown().await;
    Ok(())
}
