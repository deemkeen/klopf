//! The daemon: the only process that touches the device key, the store and the network.

pub mod acks;
pub mod agents;
pub mod app_files;
pub mod app_tools;
pub mod approvals;
pub mod apps;
pub mod asks;
pub mod calls;
pub mod cards;
pub mod chat;
pub mod checks;
pub mod diagnosis;
pub mod documents;
pub mod fetches;
pub mod files;
pub mod first;
pub mod grants;
pub mod inbox;
pub mod linking;
pub mod messages;
pub mod notices;
pub mod on_message;
pub mod peer;
pub mod picture;
pub mod pin;
pub mod progress;
mod responder;
pub mod runner;
pub mod running;
pub mod scanner;
pub mod scripts;
pub mod serve;
pub mod settings;
pub mod summary;
pub mod task_agents;
pub mod tasks;
pub mod typecheck;
pub mod work;
pub mod writers;
pub mod writing;
pub mod written;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use anyhow::{Context, Result};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, Watcher, address_lookup::memory::MemoryLookup, endpoint::presets,
    protocol::Router,
};

use crate::{proto::ALPN, store::Store};
use peer::{PeerConn, PeerError};

/// How the endpoint finds other devices.
#[derive(Debug, Clone)]
pub enum Network {
    /// Address lookup and relays from `presets::N0`. The normal case.
    Public,
    /// No relays, no public lookup: devices are found in this shared table. For tests.
    Local(MemoryLookup),
}

#[derive(Debug, Clone)]
pub struct Config {
    pub data_dir: PathBuf,
    /// Port of the local HTTP server. 0 picks a free one, for tests.
    pub http_port: u16,
    pub network: Network,
    /// Where the daemons of this user announce themselves to each other
    /// ([`running::default_dir`]). `None` keeps this daemon to itself, as in tests.
    pub running_dir: Option<PathBuf>,
    /// Where notices go: the system's notifications, or a recorder in tests.
    pub notifier: notices::Notifier,
    /// The wait before a command starts and the length of a minute of its time limit.
    /// Tests make them shorter.
    pub run_timing: runner::Timing,
    /// Tells which account opened a local connection: the system, or a stand-in in tests.
    pub peer_lookup: crate::http::peer::Lookup,
}

/// State shared by the endpoint handlers and the HTTP server.
pub struct Shared {
    pub endpoint: Endpoint,
    pub store: Store,
    pub data_dir: PathBuf,
    running_dir: Option<PathBuf>,
    token: String,
    http_port: AtomicU64,
    /// The system cannot tell who connects to the local server, so it answers everyone.
    pub others_can_reach: bool,
    online: AtomicBool,
    rev: AtomicU64,
    /// The contacts' folders as the folders window listed them a moment ago.
    pub(crate) listed: crate::http::folders_ui::Listed,
    knock_locks: linking::KnockLocks,
    knock_wakeup: tokio::sync::Notify,
    outbox_locks: linking::KnockLocks,
    outbox_wakeup: tokio::sync::Notify,
    /// Grows with every change to an outgoing message's state.
    outbox_changed: tokio::sync::watch::Sender<u64>,
    /// The `seq` of the newest incoming message, for inbox calls that wait.
    pub inbox_seq: tokio::sync::watch::Sender<i64>,
    /// Counts locks of contacts, so that a running call of a contact just locked ends.
    pub(crate) lock_seq: tokio::sync::watch::Sender<u64>,
    rate: messages::RateLimiter,
    /// The same for `progress`, counted apart (SPEC-STATUS).
    progress_rate: messages::RateLimiter,
    /// What contacts shall hear of their messages, until it is sent.
    progress: progress::Outbox,
    /// A contact said that it works on one of our messages.
    progress_heard: tokio::sync::Notify,
    /// The features each device listed in its last `hello`, in either direction.
    peer_features: Mutex<HashMap<EndpointId, Vec<&'static str>>>,
    /// The time of the last `grants.list` per contact.
    pulls: grants::Pulls,
    /// The reads running per contact.
    reads: documents::ReadSlots,
    /// The scanner from `config.json`, read at the start.
    pub scanner: Option<scanner::Scanner>,
    fetch_wakeup: tokio::sync::Notify,
    /// Grows with every change to a fetch's state.
    fetch_changed: tokio::sync::watch::Sender<u64>,
    fetching: fetches::Running,
    /// One fetch per contact at a time, so that each sees the quota the others took.
    fetch_locks: linking::KnockLocks,
    /// One call at a time per agent (SPEC-TASKS).
    pub(crate) call_locks: linking::KnockLocks,
    ack_wakeup: tokio::sync::Notify,
    /// Wakes the sender of our card after a change of name or device label.
    card_wakeup: tokio::sync::Notify,
    /// The tries of sending our card, per contact.
    cards: cards::Pending,
    ask_wakeup: tokio::sync::Notify,
    /// Wakes the worker for proposals (SPEC-TASKS).
    pub(crate) tasks_wakeup: tokio::sync::Notify,
    /// The tries of acknowledgements sent again.
    acks: acks::Pending,
    /// For tests only: the fetching side leaves out the acknowledgement on the stream of a
    /// read, as if the stream broke there, so that it goes out as its own exchange.
    #[doc(hidden)]
    pub skip_ack_on_stream: AtomicBool,
    /// What contacts listed, for the hold switch.
    pub(crate) listings: documents::Listings,
    /// PIN checks: B's runs, A's tries.
    pub pins: pin::PinState,
    /// Notices for the person (SPEC-STAGE3).
    pub notices: notices::Notices,
    /// The inbox calls that wait, per agent. While one is open, no level acts.
    inbox_waiters: Mutex<HashMap<String, usize>>,
    /// The runs of commands that wait or run.
    pub runner: runner::Runner,
    /// The programs that can write for the person, and what they said lately.
    pub writers: writers::Writers,
    /// The run of a program that writes, and how the last ones ended.
    pub writing: writing::Writing,
    /// The person's private conversation with Klopf. In memory only.
    pub chat: chat::Talk,
    /// The private questions beside the contacts' conversations (CHAT-SPEC, C7).
    pub asides: chat::about::Asides,
    /// The agents each contact showed us lately, for pages that list them.
    pub(crate) known_agents: agents::KnownAgents,
    /// The way in for apps (SPEC-APPS).
    pub apps: apps::Apps,
    /// Set by `POST /api/shutdown`: whoever runs the daemon stops it.
    stop: tokio::sync::Notify,
    /// This value itself, so that a new connection can start a pull in the background.
    me: Weak<Shared>,
}

impl Shared {
    pub fn id(&self) -> EndpointId {
        self.endpoint.id()
    }

    /// Whether the endpoint is connected to its home relay, so others can reach it.
    pub fn online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }

    fn set_online(&self, online: bool) {
        if self.online.swap(online, Ordering::Relaxed) != online {
            tracing::info!(online, "endpoint state changed");
            self.bump();
            // Back online: what waits in the outbox may get through now.
            if online && self.store.retry_now(None).unwrap_or(0) > 0 {
                self.outbox_wakeup.notify_one();
            }
        }
    }

    /// A counter that grows with every change. It starts at the start time in milliseconds,
    /// so a restarted daemon never repeats a value a page has already seen.
    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::Relaxed)
    }

    pub fn bump(&self) {
        self.rev.fetch_add(1, Ordering::Relaxed);
        // Any change may be a block, a removal or a lost verification: a running call looks.
        self.lock_seq.send_modify(|n| *n += 1);
        // Or a new contact, who gets our card, and its picture with the answer, at once.
        self.card_wakeup.notify_one();
    }

    /// The API token, for embedding in pages served to an allowed host. Never log it.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Constant-time check of a bearer token.
    pub fn token_matches(&self, candidate: &str) -> bool {
        let (a, b) = (self.token.as_bytes(), candidate.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }

    pub fn http_port(&self) -> u16 {
        self.http_port.load(Ordering::Relaxed) as u16
    }

    /// Asks whoever runs the daemon to stop it, as `klopf stop` does through the local API.
    pub fn request_stop(&self) {
        // `notify_one` keeps the request until someone waits for it.
        self.stop.notify_one();
    }

    /// A contact just reached us, so it is online: try its queued messages now.
    pub(crate) fn contact_is_back(&self, device_id: &str) {
        self.reached(device_id);
        if self.store.retry_now(Some(device_id)).unwrap_or(0) > 0 {
            self.outbox_wakeup.notify_one();
        }
        if self.store.retry_asks_now(device_id).unwrap_or(0) > 0 {
            self.ask_wakeup.notify_one();
        }
    }

    /// A connection with a contact's computer succeeded, either way: the mark in the side
    /// list. Pages refresh only when it was unreachable before.
    pub(crate) fn reached(&self, device_id: &str) {
        if self.store.note_reached(device_id).unwrap_or(false) {
            self.bump();
        }
    }

    /// A connection to a contact's computer failed or did not answer in time. Only the
    /// first failure after a success counts.
    pub(crate) fn unreachable(&self, device_id: &str) {
        if self.store.note_unreachable(device_id).unwrap_or(false) {
            self.bump();
        }
    }

    /// Opens a connection to another device, exchanges `hello` and notes its features.
    pub async fn connect(&self, remote: EndpointId) -> Result<PeerConn, PeerError> {
        let peer = match PeerConn::open(&self.endpoint, remote).await {
            Ok(peer) => peer,
            Err(e) => {
                if matches!(e, PeerError::Unreachable(_)) {
                    self.unreachable(&remote.to_string());
                }
                return Err(e);
            }
        };
        self.reached(&remote.to_string());
        self.note_features(remote, &peer.remote_hello().known_features());
        self.pull_grants_soon(remote);
        Ok(peer)
    }

    /// Notes the features a device listed in its `hello`. The last `hello` counts, so a device
    /// that went back to an older build loses them.
    pub(crate) fn note_features(&self, remote: EndpointId, features: &[&'static str]) {
        let mut map = self.peer_features.lock().unwrap_or_else(|e| e.into_inner());
        let before = map.insert(remote, features.to_vec());
        if before.as_deref() != Some(features) {
            tracing::info!(peer = %remote.fmt_short(), features = %features.join(","), "peer features");
        }
    }

    /// The features a device listed in its last `hello`, or `None` if it has not sent one
    /// since this daemon started.
    pub fn peer_features(&self, remote: EndpointId) -> Option<Vec<&'static str>> {
        self.peer_features.lock().unwrap_or_else(|e| e.into_inner()).get(&remote).cloned()
    }

    /// Whether a device listed `feature` in its last `hello`. A Stage 2 message goes only to a
    /// device for which this is true.
    pub fn peer_has(&self, remote: EndpointId, feature: &str) -> bool {
        self.peer_features(remote).is_some_and(|f| f.contains(&feature))
    }

    /// Whether a contact's Klopf is known to be too old for the person's mailbox: it said
    /// hello without `person`. Unknown until it said hello since this daemon started.
    pub fn lacks_person(&self, device_id: &str) -> bool {
        crate::proto::link::parse_device_id(device_id)
            .and_then(|d| self.peer_features(d))
            .is_some_and(|f| !f.contains(&crate::proto::feature::PERSON))
    }

    /// Asks a contact for the folders it shares with us, if the last time was over a minute
    /// ago. Runs in the background.
    pub(crate) fn pull_grants_soon(&self, remote: EndpointId) {
        if let Some(me) = self.me.upgrade()
            && self.peer_has(remote, crate::proto::feature::GRANTS)
        {
            grants::pull_soon(&me, remote);
        }
    }

    /// Makes the outbox look at its queue now.
    pub fn wake_outbox(&self) {
        self.outbox_wakeup.notify_one();
    }

    /// Makes the sender of our card look at the contacts now.
    pub fn wake_cards(&self) {
        self.card_wakeup.notify_one();
    }

    /// Makes the sender of acknowledgements look at what is open now.
    pub fn wake_acks(&self) {
        self.ack_wakeup.notify_one();
    }

    /// Listens for changes to fetches.
    pub fn fetch_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.fetch_changed.subscribe()
    }

    /// Marks an inbox call of `agent` as waiting until the returned guard is dropped.
    pub fn inbox_call_waits(&self, agent: &str) -> InboxCallWaits<'_> {
        *self.inbox_waiters.lock().unwrap_or_else(|e| e.into_inner()).entry(agent.to_owned()).or_default() += 1;
        InboxCallWaits { shared: self, agent: agent.to_owned() }
    }

    /// The inbox calls of `agent` that wait now.
    pub fn waiting_inbox_calls(&self, agent: &str) -> usize {
        self.inbox_waiters.lock().unwrap_or_else(|e| e.into_inner()).get(agent).copied().unwrap_or(0)
    }

    /// Listens for changes to outgoing messages.
    pub fn outbox_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.outbox_changed.subscribe()
    }
}

/// An inbox call that waits, from [`Shared::inbox_call_waits`].
pub struct InboxCallWaits<'a> {
    shared: &'a Shared,
    agent: String,
}

impl Drop for InboxCallWaits<'_> {
    fn drop(&mut self) {
        let mut waiters = self.shared.inbox_waiters.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = waiters.get_mut(&self.agent) {
            *n -= 1;
            if *n == 0 {
                waiters.remove(&self.agent);
            }
        }
    }
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the token.
        f.debug_struct("Shared").field("id", &self.id().fmt_short().to_string()).finish_non_exhaustive()
    }
}

pub struct Daemon {
    shared: Arc<Shared>,
    router: Router,
    http: crate::http::Server,
    apps: crate::apps::Server,
}

impl Daemon {
    pub async fn start(cfg: Config) -> Result<Daemon> {
        files::prepare_dir(&cfg.data_dir)?;
        let key = files::load_or_create_key(&cfg.data_dir)?;
        let token = files::load_or_create_token(&cfg.data_dir)?;
        let store = Store::open(&cfg.data_dir.join(files::STORE))?;

        // Bind the HTTP port first: if another daemon runs, fail before touching the network.
        let listeners = crate::http::bind(cfg.http_port, cfg.peer_lookup).await?;

        let builder = match &cfg.network {
            Network::Public => Endpoint::builder(presets::N0),
            Network::Local(lookup) => {
                Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).address_lookup(lookup.clone())
            }
        };
        let endpoint = builder.secret_key(key).bind().await.context("binding the iroh endpoint")?;
        if let Network::Local(lookup) = &cfg.network {
            lookup.add_endpoint_info(endpoint.addr());
        }

        let start_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let shared = Arc::new_cyclic(|me| Shared {
            endpoint: endpoint.clone(),
            store,
            data_dir: cfg.data_dir.clone(),
            running_dir: cfg.running_dir.clone(),
            token,
            http_port: AtomicU64::new(listeners.port() as u64),
            others_can_reach: listeners.others_can_reach(),
            online: AtomicBool::new(false),
            rev: AtomicU64::new(start_ms),
            listed: Default::default(),
            knock_locks: Default::default(),
            knock_wakeup: Default::default(),
            outbox_locks: Default::default(),
            outbox_wakeup: Default::default(),
            outbox_changed: tokio::sync::watch::Sender::new(0),
            inbox_seq: tokio::sync::watch::Sender::new(0),
            lock_seq: tokio::sync::watch::Sender::new(0),
            rate: Default::default(),
            progress_rate: Default::default(),
            progress: Default::default(),
            progress_heard: Default::default(),
            peer_features: Default::default(),
            known_agents: Default::default(),
            pulls: Default::default(),
            reads: Default::default(),
            scanner: scanner::load(&cfg.data_dir),
            fetch_wakeup: Default::default(),
            fetch_changed: tokio::sync::watch::Sender::new(0),
            fetching: Default::default(),
            fetch_locks: Default::default(),
            call_locks: Default::default(),
            ack_wakeup: Default::default(),
            card_wakeup: Default::default(),
            cards: Default::default(),
            ask_wakeup: Default::default(),
            tasks_wakeup: Default::default(),
            acks: Default::default(),
            skip_ack_on_stream: AtomicBool::new(false),
            pins: pin::PinState::default(),
            listings: Default::default(),
            notices: notices::Notices::new(cfg.notifier.clone()),
            inbox_waiters: Default::default(),
            runner: runner::Runner::new(cfg.run_timing),
            writers: Default::default(),
            writing: Default::default(),
            chat: Default::default(),
            asides: Default::default(),
            apps: Default::default(),
            stop: tokio::sync::Notify::new(),
            me: me.clone(),
        });

        let router = Router::builder(endpoint).accept(ALPN, responder::Responder::new(shared.clone())).spawn();
        spawn_online_watch(shared.clone());
        linking::spawn_knocker(shared.clone());
        messages::spawn_outbox(shared.clone());
        progress::spawn_ends(shared.clone());
        fetches::spawn_fetcher(shared.clone());
        acks::spawn_ack_sender(shared.clone());
        cards::spawn_card_sender(shared.clone());
        asks::spawn_ask_sender(shared.clone());
        grants::spawn_sweeper(shared.clone());
        tasks::spawn_worker(shared.clone());
        notices::spawn_notifier(shared.clone());
        if let Err(e) = runner::startup(&shared) {
            tracing::error!("runner at startup: {e:#}");
        }
        if let Err(e) = writing::startup(&shared) {
            tracing::error!("writing at startup: {e:#}");
        }
        if let Err(e) = first::now(&shared) {
            tracing::error!("the first goal at startup: {e:#}");
        }
        if let Err(e) = chat::memory::startup(&shared) {
            tracing::error!("the conversation with Klopf at startup: {e:#}");
        }
        if let Err(e) = calls::startup(&shared) {
            tracing::error!("calls at startup: {e:#}");
        }
        let http = crate::http::serve(listeners, shared.clone());
        let apps = crate::apps::spawn(shared.clone());
        if let Err(e) = running::announce(&shared) {
            tracing::warn!("cannot tell other daemons on this computer about this one: {e:#}");
        }

        tracing::info!(device = %shared.id().fmt_short(), port = shared.http_port(), "daemon started");
        Ok(Daemon { shared, router, http, apps })
    }

    pub fn id(&self) -> EndpointId {
        self.shared.id()
    }

    /// The full address of the endpoint, with its current direct addresses.
    pub fn addr(&self) -> EndpointAddr {
        self.shared.endpoint.addr()
    }

    pub fn http_port(&self) -> u16 {
        self.shared.http_port()
    }

    /// Returns when the local API asked the daemon to stop.
    pub async fn stop_requested(&self) {
        self.shared.stop.notified().await;
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// Opens a connection to another device and exchanges `hello`.
    pub async fn connect(&self, remote: EndpointId) -> Result<PeerConn, PeerError> {
        self.shared.connect(remote).await
    }

    pub async fn shutdown(self) {
        running::withdraw(&self.shared);
        tokio::join!(self.http.shutdown(), self.apps.shutdown());
        match tokio::time::timeout(CLOSING, self.router.shutdown()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("shutting down the endpoint: {e}"),
            Err(_) => tracing::warn!("the endpoint did not close in time"),
        }
    }
}

/// How long a stop waits for the connections to other devices to close.
const CLOSING: std::time::Duration = std::time::Duration::from_secs(5);

/// Keeps `Shared::online` in step with the connection to the home relay.
fn spawn_online_watch(shared: Arc<Shared>) {
    let endpoint = shared.endpoint.clone();
    tokio::spawn(async move {
        let mut status = endpoint.home_relay_status();
        loop {
            shared.set_online(status.get().iter().any(|s| s.is_connected()));
            tokio::select! {
                r = status.updated() => if r.is_err() { break },
                _ = endpoint.closed() => break,
            }
        }
    });
}
