//! Apps from outside (SPEC-APPS): the rules of an app and whether apps can reach this Klopf.
//! The listener and the tools are in [`crate::apps`].
//!
//! An app is an agent of its own with a key. The contacts it knows are the ones its agent is
//! visible to. It never shares a folder, never knows "everyone", and its key is stored as a
//! hash only.

use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{
    Shared,
    grants::{Until, expires_now},
};
use crate::{
    http::text,
    proto::msg::now,
    store::{ALL, App, Contact, ContactState, Lookup, NewApp, keys, valid_agent_name},
    tasks::sha256_hex,
};

/// What every key begins with.
pub const KEY_PREFIX: &str = "klopf_app_";
/// A key ends after this many days unless the person chose otherwise.
pub const DEFAULT_DAYS: u32 = 90;
pub const MAX_DAYS: u32 = 3650;
pub const DEFAULT_LISTEN: &str = "127.0.0.1:7560";
/// Calls of one app at the same time.
pub const MAX_CALLS: usize = 4;
/// How long a change of the reach waits to see whether the port opened.
const SETTLE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AppError {
    #[error("Use 1 to 32 characters: lowercase letters, digits and dashes, starting with a letter or digit.")]
    BadName,
    #[error("Klopf uses this name itself. Choose another name.")]
    Reserved,
    #[error("{}", text::APP_TAKEN)]
    Taken,
    #[error("{}", text::APP_BAD_PROVIDER)]
    BadProvider,
    #[error("{}", text::APP_CHATGPT_LATER)]
    ChatGptLater,
    #[error("{}", text::APP_NOT_EVERYONE)]
    Everyone,
    #[error("{}", text::NO_SUCH_CONTACT)]
    NoSuchContact,
    #[error("{}", text::AMBIGUOUS_CONTACT)]
    Ambiguous,
    #[error("{}", text::ONLY_LINKED)]
    NotLinked,
    #[error("{}", text::APP_BAD_DAYS)]
    BadDays,
    #[error("{}", text::NO_SUCH_APP)]
    NoSuchApp,
    #[error("{}", text::APP_BAD_ADDRESS)]
    BadAddress,
    #[error("{}", text::APP_BAD_LISTEN)]
    BadListen,
    #[error("{}", text::APP_NEEDS_ADDRESS)]
    NeedsAddress,
    #[error("{}", text::APP_BAD_WAY)]
    BadWay,
}

// ---------- apps ----------

/// `None`: until "Disconnect".
pub type Days = Option<u32>;

pub struct Add<'a> {
    pub name: &'a str,
    pub provider: &'a str,
    /// Contacts by nickname, name or device ID.
    pub contacts: &'a [String],
    pub ask_first: bool,
    pub days: Days,
}

/// An app with its new key. The key is nowhere else and cannot be shown again.
pub struct WithKey {
    pub app: App,
    pub key: String,
}

fn new_key() -> String {
    KEY_PREFIX.to_owned() + &data_encoding::HEXLOWER.encode(&rand::random::<[u8; 32]>())
}

fn end_of(days: Days) -> Result<Result<Option<String>, AppError>> {
    let until = match days {
        None => Until::NoEnd,
        Some(d) if (1..=MAX_DAYS).contains(&d) => Until::Days(d),
        Some(_) => return Ok(Err(AppError::BadDays)),
    };
    Ok(Ok(expires_now(until)?))
}

/// The device IDs of linked contacts.
fn resolve(shared: &Shared, contacts: &[String]) -> Result<Result<Vec<String>, AppError>> {
    let mut ids = vec![];
    for reference in contacts {
        if reference.trim() == ALL {
            return Ok(Err(AppError::Everyone));
        }
        let id = match shared.store.find_contact(reference)? {
            Lookup::Found(c) if c.state == ContactState::Accepted => c.device_id,
            Lookup::Found(_) => return Ok(Err(AppError::NotLinked)),
            Lookup::NotFound => return Ok(Err(AppError::NoSuchContact)),
            Lookup::Ambiguous => return Ok(Err(AppError::Ambiguous)),
        };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(Ok(ids))
}

/// Adds an app with a new agent and a key. An agent that exists is refused.
pub fn add(shared: &Shared, new: &Add<'_>) -> Result<Result<WithKey, AppError>> {
    let name = new.name.trim();
    if !valid_agent_name(name) {
        return Ok(Err(AppError::BadName));
    }
    // `reach` is the address of the setting beside the apps.
    if name == "reach" || crate::tasks::RESERVED_AGENTS.contains(&name) || shared.store.is_klopf_agent(name)? {
        return Ok(Err(AppError::Reserved));
    }
    let description = match new.provider {
        "claude" => text::CLAUDE_APP,
        // It takes no fixed key: its sign-in is milestone 6 of SPEC-APPS.
        "chatgpt" => return Ok(Err(AppError::ChatGptLater)),
        _ => return Ok(Err(AppError::BadProvider)),
    };
    let contacts = match resolve(shared, new.contacts)? {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    let expires_at = match end_of(new.days)? {
        Ok(e) => e,
        Err(e) => return Ok(Err(e)),
    };
    let key = new_key();
    let added = shared.store.add_app(&NewApp {
        name,
        description,
        provider: new.provider,
        key_hash: &sha256_hex(key.as_bytes()),
        ask_first: new.ask_first,
        expires_at: expires_at.as_deref(),
        contacts: &contacts,
    })?;
    if !added {
        return Ok(Err(AppError::Taken));
    }
    tracing::info!(app = name, contacts = contacts.len(), "app added");
    shared.bump();
    Ok(Ok(WithKey { app: shared.store.app(name)?.expect("just added"), key }))
}

/// Changes an app. What is left out stays as it is.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub ask_first: Option<bool>,
    /// The whole new list.
    pub contacts: Option<Vec<String>>,
    /// A new end for the key it has, also for one that has ended.
    pub days: Option<Days>,
}

pub fn change(shared: &Shared, name: &str, change: &Change) -> Result<Result<App, AppError>> {
    if !shared.store.is_app(name)? {
        return Ok(Err(AppError::NoSuchApp));
    }
    // Everything is checked before anything is changed.
    let contacts = match change.contacts.as_deref().map(|c| resolve(shared, c)).transpose()? {
        Some(Err(e)) => return Ok(Err(e)),
        other => other.map(|c| c.expect("checked")),
    };
    let ends = match change.days.map(end_of).transpose()? {
        Some(Err(e)) => return Ok(Err(e)),
        other => other.map(|e| e.expect("checked")),
    };
    if let Some(ids) = contacts {
        super::agents::set_visibility(shared, name, &ids)?;
    }
    if let Some(on) = change.ask_first {
        shared.store.set_app_ask_first(name, on)?;
    }
    if let Some(end) = ends {
        shared.store.set_app_end(name, end.as_deref())?;
    }
    shared.bump();
    let app = shared.store.app(name)?;
    files_end_with(shared, app.as_ref())?;
    Ok(app.ok_or(AppError::NoSuchApp))
}

fn files_end_with(shared: &Shared, app: Option<&App>) -> Result<()> {
    match (shared.me.upgrade(), app) {
        (Some(me), Some(app)) => super::grants::end_with_app(&me, app),
        _ => Ok(()),
    }
}

/// A new key; the old one ends at once. The end date stays, unless it has passed: then the new
/// key ends after [`DEFAULT_DAYS`].
pub fn renew_key(shared: &Shared, name: &str) -> Result<Result<WithKey, AppError>> {
    let Some(app) = shared.store.app(name)? else { return Ok(Err(AppError::NoSuchApp)) };
    let ends = if app.ended(&now()) { expires_now(Until::Days(DEFAULT_DAYS))? } else { app.expires_at };
    let key = new_key();
    if !shared.store.set_app_key(name, &sha256_hex(key.as_bytes()), ends.as_deref())? {
        return Ok(Err(AppError::NoSuchApp));
    }
    tracing::info!(app = name, "app has a new key");
    shared.bump();
    let app = shared.store.app(name)?;
    files_end_with(shared, app.as_ref())?;
    Ok(match app {
        Some(app) => Ok(WithKey { app, key }),
        None => Err(AppError::NoSuchApp),
    })
}

/// "Disconnect": the key is gone, the agent hidden, what is still on its way does not go out, and
/// the files it gave contacts are no longer shared. The agent and its messages stay.
pub fn remove(shared: &Shared, name: &str) -> Result<bool> {
    let _one = shared.apps.sending();
    let gone = shared.store.remove_app(name)?;
    if gone {
        if let Some(me) = shared.me.upgrade() {
            super::grants::end_for_agent(&me, name)?;
        }
        super::app_files::stop(shared, name)?;
        super::app_files::forget_app(shared, name);
        tracing::info!(app = name, "app disconnected");
        shared.bump();
    }
    Ok(gone)
}

/// The contacts an app knows: linked, and ticked for it now. By name.
pub fn contacts_of(shared: &Shared, name: &str) -> Result<Vec<Contact>> {
    let Some(agent) = shared.store.agent(name)? else { return Ok(vec![]) };
    let mut known = shared.store.contacts()?;
    known.retain(|c| c.state == ContactState::Accepted && agent.visible_to.contains(&c.device_id));
    known.sort_by_key(|c| c.display_name().to_lowercase());
    Ok(known)
}

/// The app whose key this is, if the key is good now.
pub fn by_key(shared: &Shared, key: &str) -> Result<Option<App>> {
    if !key.starts_with(KEY_PREFIX) {
        return Ok(None);
    }
    shared.store.app_by_key(&sha256_hex(key.as_bytes()))
}

// ---------- whether apps can reach this Klopf ----------

/// What the listener for apps does now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Listening {
    #[default]
    Off,
    On(SocketAddr),
    /// The port cannot be opened yet, with the sentence why. Klopf tries again.
    Waiting(String),
}

/// The part of [`Shared`] that belongs to apps.
#[derive(Default)]
pub struct Apps {
    /// Grows with every change of the setting, for the listener.
    pub(crate) changes: tokio::sync::watch::Sender<u64>,
    /// What the listener does, and for which change.
    pub(crate) listening: tokio::sync::watch::Sender<(u64, Listening)>,
    /// The calls of each app that run now.
    calls: Mutex<HashMap<String, usize>>,
    /// Calls with a wrong key, by minute.
    wrong_keys: Mutex<VecDeque<(i64, u32)>>,
    /// Held while an app's message is counted and queued, so that calls at the same time
    /// cannot pass the limit together, and while a file of one is placed or an app ends.
    sending: Mutex<()>,
    /// Files a person attaches to a card, while their pieces arrive.
    pub(super) uploads: Mutex<Vec<super::app_files::Upload>>,
}

impl Apps {
    pub(super) fn sending(&self) -> std::sync::MutexGuard<'_, ()> {
        self.sending.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A running call of an app, until it is dropped.
pub struct Call {
    shared: Arc<Shared>,
    name: String,
}

impl Drop for Call {
    fn drop(&mut self) {
        let mut calls = self.shared.apps.calls.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = calls.get_mut(&self.name) {
            *n -= 1;
            if *n == 0 {
                calls.remove(&self.name);
            }
        }
    }
}

/// Counts a call of an app. `None` while [`MAX_CALLS`] of it run.
pub fn begin_call(shared: &Arc<Shared>, name: &str) -> Option<Call> {
    let mut calls = shared.apps.calls.lock().unwrap_or_else(|e| e.into_inner());
    let n = calls.entry(name.to_owned()).or_default();
    if *n >= MAX_CALLS {
        return None;
    }
    *n += 1;
    Some(Call { shared: shared.clone(), name: name.to_owned() })
}

const HOUR_MINUTES: i64 = 60;

pub fn note_wrong_key(shared: &Shared) {
    let minute = chrono::Utc::now().timestamp() / 60;
    {
        let mut wrong = shared.apps.wrong_keys.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((m, n)) = wrong.back_mut()
            && *m == minute
        {
            *n = n.saturating_add(1);
            return;
        }
        wrong.push_back((minute, 1));
        while wrong.front().is_some_and(|(m, _)| *m <= minute - HOUR_MINUTES) {
            wrong.pop_front();
        }
    }
    // At most once a minute: strangers must not keep every open page busy.
    shared.bump();
}

/// Calls with a wrong key in the last hour. Those without any key are not among them: Claude
/// makes one when the connector is added.
pub fn wrong_keys(shared: &Shared) -> u32 {
    let minute = chrono::Utc::now().timestamp() / 60;
    let wrong = shared.apps.wrong_keys.lock().unwrap_or_else(|e| e.into_inner());
    wrong.iter().filter(|(m, _)| *m > minute - HOUR_MINUTES).fold(0, |a, (_, n)| a.saturating_add(*n))
}

/// Whether Klopf may listen on this address: loopback and private networks only, since it
/// speaks plain HTTP here.
pub fn may_listen_on(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback() || v4.is_private() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.segments()[0] & 0xfe00 == 0xfc00,
    }
}

/// The addresses of this computer Klopf may listen on for apps, loopback first. A proxy or a
/// VPN reaches it at one of them.
pub fn own_addresses(shared: &Shared) -> Vec<IpAddr> {
    let mut found: Vec<IpAddr> = shared.endpoint.addr().ip_addrs().map(|a| a.ip()).collect();
    found.sort();
    found.dedup();
    // Among them may be an address of the provider's router: what is not of this computer
    // cannot be bound.
    found.retain(|ip| !ip.is_loopback() && may_listen_on(*ip) && std::net::UdpSocket::bind((*ip, 0)).is_ok());
    found.insert(0, IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    found
}

/// How the internet reaches this computer. Klopf cannot see it, so the person says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Tailscale,
    NetBird,
    /// A domain of one's own behind a reverse proxy.
    Own,
}

impl Way {
    pub const ALL: [Way; 3] = [Way::Tailscale, Way::NetBird, Way::Own];

    pub fn as_str(self) -> &'static str {
        match self {
            Way::Tailscale => "tailscale",
            Way::NetBird => "netbird",
            Way::Own => "own",
        }
    }

    pub fn parse(s: &str) -> Option<Way> {
        Way::ALL.into_iter().find(|w| w.as_str() == s)
    }

    /// The way an address gives away.
    fn of_address(address: &str) -> Option<Way> {
        if address.ends_with(".ts.net") {
            Some(Way::Tailscale)
        } else if address.ends_with(".netbird.services") {
            Some(Way::NetBird)
        } else {
            None
        }
    }
}

fn parse_listen(s: &str) -> Option<SocketAddr> {
    s.trim().parse::<SocketAddr>().ok().filter(|a| a.port() != 0 && may_listen_on(a.ip()))
}

/// `https://klopf.example.org`, from what the person typed: with `/mcp` or a slash at its end
/// too. Claude calls port 443 only, and Klopf answers at the top of the address only.
fn parse_address(s: &str) -> Option<String> {
    let url = reqwest::Url::parse(s.trim()).ok()?;
    let plain = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "/" | "/mcp" | "/mcp/");
    plain.then(|| format!("https://{}", url.host_str().unwrap_or_default()))
}

/// The address and port to listen on, if apps can reach this Klopf.
pub(crate) fn listen_now(shared: &Shared) -> Result<Option<SocketAddr>> {
    if !shared.store.flag(keys::APPS_ON)? {
        return Ok(None);
    }
    Ok(shared.store.setting(keys::APPS_LISTEN)?.as_deref().or(Some(DEFAULT_LISTEN)).and_then(parse_listen))
}

/// `GET /api/apps/reach`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    pub on: bool,
    /// The address on the internet, without `/mcp`.
    pub address: Option<String>,
    /// What to enter in the app.
    pub connector: Option<String>,
    pub listen: String,
    /// `tailscale`, `netbird` or `own`: as the person said, or as the address shows.
    #[serde(default)]
    pub way: Option<String>,
    /// `off`, `listening` or `waiting`.
    pub state: String,
    /// Why it waits.
    pub reason: Option<String>,
    /// Calls with a wrong key in the last hour.
    pub wrong_keys: u32,
}

pub fn reach(shared: &Shared) -> Result<Reach> {
    let address = shared.store.setting(keys::APPS_ADDRESS)?;
    let (state, reason) = match &shared.apps.listening.borrow().1 {
        Listening::Off => ("off", None),
        Listening::On(_) => ("listening", None),
        Listening::Waiting(why) => ("waiting", Some(why.clone())),
    };
    let way = shared.store.setting(keys::APPS_WAY)?.as_deref().and_then(Way::parse);
    let way = way.or_else(|| address.as_deref().and_then(Way::of_address));
    Ok(Reach {
        way: way.map(|w| w.as_str().to_owned()),
        on: shared.store.flag(keys::APPS_ON)?,
        connector: address.as_ref().map(|a| format!("{a}/mcp")),
        address,
        listen: shared.store.setting(keys::APPS_LISTEN)?.unwrap_or_else(|| DEFAULT_LISTEN.to_owned()),
        state: state.to_owned(),
        reason,
        wrong_keys: wrong_keys(shared),
    })
}

/// `PUT /api/apps/reach`. What is left out stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReachUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub way: Option<String>,
}

/// Changes whether and where apps can reach this Klopf, and waits a moment for the port.
pub async fn set_reach(shared: &Shared, update: &ReachUpdate) -> Result<Result<Reach, AppError>> {
    let address = match update.address.as_deref().map(parse_address) {
        Some(None) => return Ok(Err(AppError::BadAddress)),
        other => other.flatten(),
    };
    let listen = match update.listen.as_deref().map(parse_listen) {
        Some(None) => return Ok(Err(AppError::BadListen)),
        other => other.flatten(),
    };
    let way = match update.way.as_deref().map(Way::parse) {
        Some(None) => return Ok(Err(AppError::BadWay)),
        // A new address may belong to another way than the one before.
        other => other.flatten().or_else(|| address.as_deref().and_then(Way::of_address)),
    };
    if update.on == Some(true) && address.is_none() && shared.store.setting(keys::APPS_ADDRESS)?.is_none() {
        return Ok(Err(AppError::NeedsAddress));
    }
    if let Some(a) = &address {
        shared.store.set_setting(keys::APPS_ADDRESS, a)?;
    }
    if let Some(l) = listen {
        shared.store.set_setting(keys::APPS_LISTEN, &l.to_string())?;
    }
    if let Some(w) = way {
        shared.store.set_setting(keys::APPS_WAY, w.as_str())?;
    }
    if let Some(on) = update.on {
        shared.store.set_flag(keys::APPS_ON, on)?;
    }
    let mut listening = shared.apps.listening.subscribe();
    let mut change = 0;
    shared.apps.changes.send_modify(|n| {
        *n += 1;
        change = *n;
    });
    let _ = tokio::time::timeout(SETTLE, listening.wait_for(|(seen, _)| *seen >= change)).await;
    shared.bump();
    Ok(Ok(reach(shared)?))
}

// ---------- does the address lead here? ----------

/// What answered when this computer called its own address on the internet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    /// Klopf: it asks for a key.
    Klopf,
    /// Something before Klopf, with this status.
    Other(u16),
    /// Nothing: no such name, no certificate, no answer.
    Nothing,
}

/// Calls `connector` as an app does, without a key. Only the person's click does that; it
/// goes to their own address and says nothing.
pub async fn check(connector: &str) -> Result<Answered> {
    const WAIT: Duration = Duration::from_secs(10);
    let http = crate::client::local_http().redirect(reqwest::redirect::Policy::none()).timeout(WAIT).build()?;
    let mut answer = match http.post(connector).send().await {
        Ok(a) => a,
        Err(e) => {
            tracing::info!("the address for apps did not answer: {:#}", anyhow::Error::from(e.without_url()));
            return Ok(Answered::Nothing);
        }
    };
    let status = answer.status().as_u16();
    if status == 401 {
        // The words of the door. Whatever else is there may be long: its start is enough.
        let mut start = vec![];
        while start.len() < text::APP_NOT_SIGNED_IN.len() {
            match answer.chunk().await {
                Ok(Some(part)) => start.extend_from_slice(&part),
                _ => break,
            }
        }
        if start == text::APP_NOT_SIGNED_IN.as_bytes() {
            return Ok(Answered::Klopf);
        }
    }
    Ok(Answered::Other(status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_answers_at_the_address() {
        use axum::{Router, http::StatusCode, routing::post};
        let door = async || (StatusCode::UNAUTHORIZED, text::APP_NOT_SIGNED_IN);
        let app = Router::new()
            .route("/klopf", post(door))
            .route("/other", post(async || (StatusCode::UNAUTHORIZED, "Please sign in to the proxy, and then go on.")))
            .route("/gone", post(async || StatusCode::BAD_GATEWAY))
            .route("/away", post(async || axum::response::Redirect::to("/klopf")));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let serving = tokio::spawn(async move { axum::serve(listener, app).await });
        for (path, want) in [
            ("klopf", Answered::Klopf),
            ("other", Answered::Other(401)),
            ("gone", Answered::Other(502)),
            ("away", Answered::Other(303)),
        ] {
            assert_eq!(check(&format!("{at}/{path}")).await.unwrap(), want, "{path}");
        }
        serving.abort();
        let _ = serving.await;
        assert_eq!(check(&format!("{at}/klopf")).await.unwrap(), Answered::Nothing);
    }

    #[test]
    fn only_loopback_and_private_addresses_listen() {
        for ok in [
            "127.0.0.1:7560",
            "10.1.2.3:7560",
            "172.16.0.1:1",
            "172.31.9.9:7560",
            "192.168.1.5:7560",
            "100.64.0.1:7560",
            "100.127.255.254:7560",
            "[::1]:7560",
            "[fd00::1]:7560",
        ] {
            assert!(parse_listen(ok).is_some(), "{ok}");
        }
        for bad in [
            "0.0.0.0:7560",
            "[::]:7560",
            "8.8.8.8:7560",
            "172.32.0.1:7560",
            "100.63.255.255:7560",
            "100.128.0.1:7560",
            "169.254.1.1:7560",
            "[fe80::1]:7560",
            "[2001:db8::1]:7560",
            // An IPv4 address in IPv6 clothes is none of the allowed ones.
            "[::ffff:0.0.0.0]:7560",
            "127.0.0.1:0",
            "127.0.0.1",
            "localhost:7560",
            "",
        ] {
            assert!(parse_listen(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_address_on_the_internet() {
        for ok in [
            "https://klopf.example.org",
            " https://klopf.example.org/ ",
            "https://Klopf.example.org/mcp",
            "https://klopf.example.org:443/mcp/",
        ] {
            assert_eq!(parse_address(ok).as_deref(), Some("https://klopf.example.org"), "{ok}");
        }
        for bad in [
            "http://klopf.example.org",
            "klopf.example.org",
            "https://klopf.example.org:8443",
            "https://klopf.example.org/other",
            "https://klopf.example.org/mcp?key=1",
            "https://klopf.example.org/#x",
            "https://me:secret@klopf.example.org",
            "https://",
            "",
        ] {
            assert_eq!(parse_address(bad), None, "{bad}");
        }
    }
}
