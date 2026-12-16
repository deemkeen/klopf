//! The way in for apps (SPEC-APPS): a listener of its own that serves MCP over HTTP and
//! nothing else.
//!
//! The portal and the API are never served here, and this code never holds the API token. The
//! other end is a proxy, so there is no check of the account as in [`crate::http::peer`]: the
//! app's key decides. Every request passes [`gate`] before anything else sees it.

mod cards;
mod listener;
mod tools;

use std::{future::IntoFuture, io, net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{Request, State},
    http::{Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use tokio::{net::TcpListener, sync::watch, task::JoinHandle};

use crate::{
    daemon::{
        Shared,
        apps::{self, KEY_PREFIX, Listening},
    },
    http::text,
};
pub use tools::AppTools;

/// The one path that answers.
pub const PATH: &str = "/mcp";
/// The largest request: a message of 16 KiB with a file of 100,000 bytes, each written as JSON,
/// where a byte may take six.
pub const MAX_BODY: usize = 1024 * 1024;
/// Klopf tries again this often while it cannot open the port: the address of a VPN may not
/// be there yet.
const RETRY: Duration = Duration::from_secs(10);
/// How long open connections get to end when the listener closes. They answer nothing more.
const CLOSING: Duration = Duration::from_secs(2);

/// The app that calls, for the tools. [`gate`] puts it into the request.
#[derive(Clone)]
pub(crate) struct Caller {
    pub name: String,
    /// The hash of its key, to check it again before a waiting call answers.
    pub key_hash: String,
    /// Counts the call until every part of it is done.
    _call: Arc<apps::Call>,
}

/// The task that opens and closes the listener as the person's setting says.
pub struct Server {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Server {
    pub async fn shutdown(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

pub fn spawn(shared: Arc<Shared>) -> Server {
    let (stop, rx) = watch::channel(false);
    Server { stop, task: tokio::spawn(run(shared, rx)) }
}

fn why(e: &io::Error, at: SocketAddr) -> String {
    match e.kind() {
        io::ErrorKind::AddrNotAvailable => text::app_waiting_for_address(&at.ip().to_string()),
        io::ErrorKind::AddrInUse => text::app_port_taken(at.port()),
        _ => text::app_cannot_listen(&at.to_string()),
    }
}

async fn run(shared: Arc<Shared>, mut stop: watch::Receiver<bool>) {
    let mut changes = shared.apps.changes.subscribe();
    loop {
        let change = *changes.borrow_and_update();
        let tell = |now: Listening| {
            let before = shared.apps.listening.send_replace((change, now.clone())).1;
            if before != now {
                tracing::info!("apps: {now:?}");
                shared.bump();
            }
        };
        let at = apps::listen_now(&shared).unwrap_or_else(|e| {
            tracing::error!("reading whether apps can reach this Klopf: {e:#}");
            None
        });
        let Some(at) = at else {
            tell(Listening::Off);
            tokio::select! {
                _ = changes.changed() => continue,
                _ = stop.wait_for(|s| *s) => return,
            }
        };
        let listener = match TcpListener::bind(at).await {
            Ok(l) => l,
            Err(e) => {
                tell(Listening::Waiting(why(&e, at)));
                tokio::select! {
                    _ = changes.changed() => continue,
                    _ = tokio::time::sleep(RETRY) => continue,
                    _ = stop.wait_for(|s| *s) => return,
                }
            }
        };
        tell(Listening::On(at));
        let (close, closed) = watch::channel(false);
        let mut serving = tokio::spawn(serve(listener, shared.clone(), closed));
        let ended = loop {
            tokio::select! {
                _ = changes.changed() => {
                    let change = *changes.borrow_and_update();
                    if apps::listen_now(&shared).ok().flatten() != Some(at) {
                        break false;
                    }
                    // Another change, such as the address on the internet: it stays open.
                    shared.apps.listening.send_replace((change, Listening::On(at)));
                }
                _ = stop.wait_for(|s| *s) => break true,
                // It does not end by itself; if it did, it is opened again.
                _ = &mut serving => break false,
            }
        };
        let _ = close.send(true);
        if !serving.is_finished() {
            let _ = serving.await;
        }
        if ended {
            return;
        }
    }
}

async fn serve(listener: TcpListener, shared: Arc<Shared>, closed: watch::Receiver<bool>) {
    let app = router(shared, closed.clone());
    let mut first = closed.clone();
    let serving = axum::serve(listener::Limited::new(listener), app)
        .with_graceful_shutdown(async move {
            let _ = first.wait_for(|c| *c).await;
        })
        .into_future();
    let mut second = closed;
    tokio::select! {
        r = serving => if let Err(e) = r { tracing::error!("the listener for apps: {e}") },
        _ = async {
            let _ = second.wait_for(|c| *c).await;
            tokio::time::sleep(CLOSING).await;
        } => {}
    }
}

#[derive(Clone)]
struct Door {
    shared: Arc<Shared>,
    closed: watch::Receiver<bool>,
}

fn router(shared: Arc<Shared>, closed: watch::Receiver<bool>) -> Router {
    // No sessions and plain JSON: what 2026-07-28 asks for and 2025-11-25 allows. The key
    // decides, not the name in `Host`, which is whatever the proxy puts there.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(MAX_BODY)
        .disable_allowed_hosts();
    let tools = AppTools::new(shared.clone());
    let mcp = StreamableHttpService::new(move || Ok(tools.clone()), Arc::new(LocalSessionManager::default()), config);
    Router::new().route_service(PATH, mcp).layer(middleware::from_fn_with_state(Door { shared, closed }, gate))
}

/// A key in an address ends up in the log of every proxy on the way. `_` may be written as `%5F`.
fn has_key(address: &str) -> bool {
    address.to_ascii_lowercase().replace("%5f", "_").contains(KEY_PREFIX)
}

fn warn_of_key_in_address() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    // At most once a minute: strangers must not be able to fill the log.
    if last.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
        *last = Some(std::time::Instant::now());
        tracing::warn!("a call with a key in its address was refused. If it was yours, make a new key.");
    }
}

/// The one `Authorization: Bearer …` of a request.
fn bearer(req: &Request) -> Option<&str> {
    let mut all = req.headers().get_all(header::AUTHORIZATION).iter();
    let (one, None) = (all.next()?, all.next()) else { return None };
    one.to_str().ok()?.strip_prefix("Bearer ")
}

fn not_signed_in() -> Response {
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")], text::APP_NOT_SIGNED_IN).into_response()
}

/// Refuses everything but a call of `POST /mcp` with a good key. Whoever has none learns
/// nothing, not even that this is Klopf.
async fn gate(State(mut door): State<Door>, mut req: Request, next: Next) -> Response {
    if *door.closed.borrow() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if has_key(&req.uri().to_string()) {
        warn_of_key_in_address();
        return StatusCode::BAD_REQUEST.into_response();
    }
    if req.uri().path() != PATH {
        return StatusCode::NOT_FOUND.into_response();
    }
    // The server of an app is no browser.
    if req.headers().contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.method() != Method::POST {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response();
    }
    if !req.headers().contains_key(header::AUTHORIZATION) {
        return not_signed_in();
    }
    let shared = &door.shared;
    let key = bearer(&req).unwrap_or_default().to_owned();
    let app = match apps::by_key(shared, &key) {
        Ok(Some(app)) => app,
        Ok(None) => {
            apps::note_wrong_key(shared);
            return not_signed_in();
        }
        Err(e) => {
            tracing::error!("looking for an app: {e:#}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let Some(call) = apps::begin_call(shared, &app.name) else {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "5")], text::APP_TOO_MANY_CALLS).into_response();
    };
    match shared.store.note_app_used(&app.name) {
        // The page "Apps" may be waiting for the first call.
        Ok(noted) if noted => shared.bump(),
        Ok(_) => {}
        Err(e) => tracing::warn!("noting the last call of an app: {e:#}"),
    }
    // Nothing behind this needs the key, so nothing behind this can log it.
    req.headers_mut().remove(header::AUTHORIZATION);
    let key_hash = crate::tasks::sha256_hex(key.as_bytes());
    req.extensions_mut().insert(Caller { name: app.name, key_hash, _call: Arc::new(call) });
    tokio::select! {
        answer = next.run(req) => answer,
        // Turned off meanwhile: a waiting call gets no message.
        _ = door.closed.wait_for(|c| *c) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_in_an_address_is_seen() {
        for bad in ["/mcp?key=klopf_app_00", "/klopf_app_00/mcp", "/mcp?k=klopf%5Fapp%5f00", "/mcp?K=KLOPF_APP_00"] {
            assert!(has_key(bad), "{bad}");
        }
        assert!(!has_key("/mcp"));
        assert!(!has_key("/api/status"));
    }
}
