//! `klopf setup`: what the first page of the web UI does, from a terminal. Installs the
//! service, starts the daemon, stores the two names and prints the next step. Running it
//! again changes nothing and says so.

use std::{
    io::{BufRead, IsTerminal, Write},
    path::Path,
};

use anyhow::{Result, bail};
use klopf::{
    client::{Client, ClientError},
    daemon::settings::{self, Settings},
};
use serde::Serialize;

use crate::{autostart, service};

/// The step after the setup.
const NEXT: &str = "klopf agent add <name>";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Answer<'a> {
    /// Something was installed, started or stored.
    changed: bool,
    name: &'a str,
    device: &'a str,
    service: &'a autostart::Installed,
    web_ui: String,
    next: &'static str,
}

pub async fn setup(data_dir: &Path, port: u16, name: Option<String>, device: Option<String>, json: bool) -> Result<()> {
    let ask = !json && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let installed = autostart::install(data_dir, port).await?;
    let client = Client::new(data_dir, port)?;
    let stored: Settings = client.get("/settings").await?;

    let mut name = name.or_else(|| stored.name.clone());
    let mut device = device.or_else(|| stored.device_label.clone());
    let mut stored_now = stored.clone();
    loop {
        if ask {
            if name.is_none() {
                name = Some(question("Your name, as others see it", None)?);
            }
            if device.is_none() {
                device = Some(question("Name of this computer", Some(&settings::default_device_label()))?);
            }
        }
        let (Some(n), Some(d)) = (name.as_deref(), device.as_deref()) else {
            bail!(
                "Give your name with --name and this computer's name with --device, or run `klopf setup` in a \
                 terminal to be asked."
            );
        };
        if Some(n) == stored.name.as_deref() && Some(d) == stored.device_label.as_deref() {
            break;
        }
        let body = serde_json::json!({ "name": n, "deviceLabel": d });
        match client.put::<_, Settings>("/settings", &body).await {
            Ok(s) => {
                stored_now = s;
                break;
            }
            Err(ClientError::Api(why)) if ask => {
                eprintln!("{why}");
                name = None;
                device = None;
            }
            Err(e) => return Err(e.into()),
        }
    }
    let names_changed = stored_now.name != stored.name || stored_now.device_label != stored.device_label;
    let changed = installed.changed || installed.started || installed.linger_turned_on || names_changed;
    let name = stored_now.name.unwrap_or_default();
    let device = stored_now.device_label.unwrap_or_default();

    if json {
        let answer = Answer {
            changed,
            name: &name,
            device: &device,
            service: &installed,
            web_ui: service::web_ui(port),
            next: NEXT,
        };
        println!("{}", serde_json::to_string(&answer)?);
        return Ok(());
    }
    if changed {
        println!("Klopf is set up.");
    } else {
        println!("Klopf is set up. Nothing changed.");
    }
    println!("Name       {name} ({device})");
    for line in autostart::describe(&installed) {
        println!("{line}");
    }
    println!("Daemon     running, PID {}. Web UI {}", installed.pid, service::web_ui(port));
    println!();
    println!("Next: create the agent that others may write to, and connect it:");
    println!("  {NEXT}");
    Ok(())
}

/// Asks one question on the terminal. An empty answer takes the default.
fn question(text: &str, default: Option<&str>) -> Result<String> {
    let mut out = std::io::stdout().lock();
    match default {
        Some(d) => write!(out, "{text} [{d}]: ")?,
        None => write!(out, "{text}: ")?,
    }
    out.flush()?;
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        bail!("No answer. Give --name and --device instead.");
    }
    let line = line.trim();
    Ok(match (line.is_empty(), default) {
        (true, Some(d)) => d.to_owned(),
        _ => line.to_owned(),
    })
}
