//! The local HTTP server: the JSON API under `/api` and, from M2, the web UI.
//!
//! Security rules from the spec that apply here:
//! 1. Bind to 127.0.0.1 and ::1 only.
//! 2. Reject every request whose Host is not klopf.localhost, localhost or 127.0.0.1 on our port.
//! 4. Every /api call needs the bearer token. No CORS headers are sent.
//! 5. The token never appears in logs.
//! 6. Only the account the daemon runs as is answered, pages and API alike ([`peer`]).
//! 7. Every response forbids framing and sniffing, sends no referrer and limits what a page
//!    may load to this server. HTML pages are never cached, because they carry the token.

pub mod api;
pub mod apps;
mod apps_ui;
pub mod asks;
mod chat_about;
mod chat_agent;
mod chat_agents;
mod chat_apps;
mod chat_guide;
mod chat_tool;
mod chat_ui;
mod chat_use;
mod check_ui;
mod conversation;
pub mod files;
mod files_ui;
mod first_ui;
pub(crate) mod folders_ui;
pub mod html;
mod klopf_ui;
mod link_ui;
mod notes;
pub mod peer;
pub mod receipts;
pub mod remote;
mod run_ui;
mod script_ui;
mod share;
mod share_guide;
mod sheet;
pub(crate) mod side;
pub mod tasks_api;
mod tasks_ui;
pub mod text;
mod ui;
mod waiting_ui;
mod work_ui;

use std::sync::Arc;

use anyhow::{Context, Result};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use tokio::{net::TcpListener, sync::watch, task::JoinHandle};

use crate::daemon::Shared;

/// The bound sockets, before serving starts.
pub struct Listeners {
    all: Vec<peer::Checked>,
    port: u16,
}

impl Listeners {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Whether the system cannot tell who connects, so that every account is served.
    pub fn others_can_reach(&self) -> bool {
        self.all.iter().any(|l| l.lookup.is_none())
    }
}

/// Binds 127.0.0.1 and, if the machine has it, ::1. Port 0 picks a free port. Right after
/// that each socket connects to itself to see whether `lookup` works for it.
pub async fn bind(port: u16, lookup: peer::Lookup) -> Result<Listeners> {
    let v4 = TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| format!("port {port} on 127.0.0.1 is in use. Is another klopf daemon running?"))?;
    let port = v4.local_addr()?.port();
    let v6 = match TcpListener::bind(("::1", port)).await {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::warn!("not listening on [::1]:{port}: {e}");
            None
        }
    };
    let mut all = vec![];
    for inner in std::iter::once(v4).chain(v6) {
        let (addr, test) = (inner.local_addr()?, lookup.clone());
        let works = tokio::task::spawn_blocking(move || peer::self_test(addr, &test)).await.unwrap_or(false);
        all.push(peer::Checked { inner, lookup: works.then(|| lookup.clone()) });
    }
    let listeners = Listeners { all, port };
    if listeners.others_can_reach() {
        tracing::warn!("the system does not tell who connects. {}", text::OTHERS_CAN_REACH);
    }
    Ok(listeners)
}

pub struct Server {
    stop: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

/// How long a stop waits for requests that are still open.
const CLOSING: std::time::Duration = std::time::Duration::from_secs(2);

impl Server {
    pub async fn shutdown(self) {
        let _ = self.stop.send(true);
        for t in self.tasks {
            let _ = t.await;
        }
    }
}

pub fn serve(listeners: Listeners, shared: Arc<Shared>) -> Server {
    serve_app(listeners, router(shared))
}

/// Serves `app` on every listener. Its outermost layer is [`peer::require_same_account`].
fn serve_app(listeners: Listeners, app: Router) -> Server {
    let (stop, rx) = watch::channel(false);
    let mut tasks = vec![];
    for listener in listeners.all {
        let app = app.clone().into_make_service_with_connect_info::<peer::Caller>();
        let (mut rx, mut late) = (rx.clone(), rx.clone());
        tasks.push(tokio::spawn(async move {
            let shutdown = async move {
                let _ = rx.wait_for(|stop| *stop).await;
            };
            let serving = axum::serve(listener, app).with_graceful_shutdown(shutdown).into_future();
            // `klopf inbox --wait 60` would hold the stop for a minute, and whoever restarts
            // Klopf gives up before that.
            tokio::select! {
                r = serving => if let Err(e) = r { tracing::error!("http server: {e}") },
                _ = async {
                    let _ = late.wait_for(|stop| *stop).await;
                    tokio::time::sleep(CLOSING).await;
                } => {}
            }
        }));
    }
    Server { stop, tasks }
}

/// The Host values a request may carry.
pub fn allowed_hosts(port: u16) -> [String; 3] {
    [format!("klopf.localhost:{port}"), format!("localhost:{port}"), format!("127.0.0.1:{port}")]
}

fn router(shared: Arc<Shared>) -> Router {
    let api = Router::new()
        .route("/status", get(api::status))
        .route("/shutdown", post(api::shutdown))
        .route("/settings", get(api::get_settings).put(api::put_settings))
        .route("/settings/picture", get(api::get_picture).put(api::put_picture).delete(api::delete_picture))
        .route("/settings/picture/proposal", put(api::propose_picture))
        .route("/invites", post(api::create_invite))
        .route("/link", post(api::link))
        .route("/contacts", get(api::contacts))
        .route("/contacts/{id}", get(api::get_contact).patch(api::patch_contact).delete(api::delete_contact))
        .route("/contacts/{id}/accept", post(api::accept))
        .route("/contacts/{id}/decline", post(api::decline))
        .route("/contacts/{id}/block", post(api::block))
        .route("/contacts/{id}/agents", get(api::contact_agents))
        .route("/agents", get(api::list_agents).post(api::add_agent))
        .route("/agents/{name}", axum::routing::delete(api::delete_agent))
        .route("/agents/{name}/visibility", axum::routing::put(api::put_visibility))
        .route("/agents/{name}/on-message", axum::routing::put(api::put_on_message))
        .route("/agents/{name}/on-message/resume", post(api::resume_command))
        .route("/apps", get(apps::list).post(apps::add))
        .route("/apps/reach", get(apps::get_reach).put(apps::put_reach))
        .route("/apps/{name}", axum::routing::patch(apps::change).delete(apps::remove))
        .route("/apps/{name}/key", post(apps::new_key))
        .route("/conversations/{id}/continue", post(api::continue_conversation))
        .route("/runs", get(api::list_runs))
        .route("/messages", post(api::post_message))
        .route("/messages/{id}", get(api::get_message))
        .route("/inbox", get(api::inbox))
        .route("/inbox/read", post(api::mark_read))
        .route("/grants", get(api::list_grants).post(api::create_grant))
        .route("/grants/{id}", axum::routing::patch(api::change_grant).delete(api::end_grant))
        .route("/folders", get(api::folders))
        .route("/shares", get(files::shares))
        .route("/list", post(files::post_list))
        .route("/fetches", post(files::post_fetch))
        .route("/requests/{id}", get(files::get_request))
        .route("/events", get(files::events))
        .route("/toolbox", get(tasks_api::get_toolbox).delete(tasks_api::remove_tool))
        .route("/tasks/propose", post(tasks_api::propose))
        .route("/tasks/tools", post(tasks_api::tools))
        .route("/tasks/call", post(tasks_api::call))
        .route("/tasks/amend", post(tasks_api::amend))
        .route("/tasks/end", post(tasks_api::end))
        .route("/tasks", get(tasks_api::list_tasks))
        .route("/tasks/{agent}", get(tasks_api::get_task).delete(tasks_api::delete_task))
        .route("/tasks/{agent}/export", get(tasks_api::export_task))
        .route("/tasks/{agent}/{action}", post(tasks_api::task_action))
        .route("/approvals", get(receipts::list_approvals))
        .route("/approvals/{seq}/allow", post(receipts::allow))
        .route("/approvals/{seq}/decline", post(receipts::decline))
        .route("/asks", get(asks::list_asks).post(asks::post_ask))
        .route("/asks/{seq}/{decision}", post(asks::decide_ask))
        .route("/held", get(asks::list_held))
        .route("/messages/{seq}/{decision}", post(asks::decide_message))
        .route("/contacts/{id}/pin", post(asks::create_pin))
        .route("/contacts/{id}/verify", post(asks::verify))
        .route("/receipts", get(receipts::list_receipts))
        .route("/receipts/{id}", get(receipts::get_receipt))
        .layer(middleware::from_fn_with_state(shared.clone(), require_token));

    ui::routes()
        .nest("/api", api)
        .layer(middleware::from_fn_with_state(shared.clone(), host_check))
        .layer(middleware::map_response(security_headers))
        // The last layer is the first to see a request: nothing answers before it.
        .layer(middleware::from_fn(peer::require_same_account))
        .with_state(shared)
}

/// The Content-Security-Policy of every response: scripts, styles and requests only from
/// this server, no framing, no `<base>`, and forms only to this server.
pub const CSP: &str = "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// Added to every response, pages, assets and API alike.
async fn security_headers(mut resp: Response) -> Response {
    let h = resp.headers_mut();
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(crate::VERSION_HEADER, HeaderValue::from_static(crate::VERSION));
    let html = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/html"));
    if html {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

async fn host_check(State(shared): State<Arc<Shared>>, req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if !allowed_hosts(shared.http_port()).iter().any(|a| a == host) {
        return (StatusCode::MISDIRECTED_REQUEST, "This server only answers to klopf.localhost.\n").into_response();
    }
    next.run(req).await
}

async fn require_token(State(shared): State<Arc<Shared>>, req: Request, next: Next) -> Response {
    let token =
        req.headers().get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()).and_then(|h| h.strip_prefix("Bearer "));
    match token {
        Some(t) if shared.token_matches(t) => next.run(req).await,
        _ => api::error(StatusCode::UNAUTHORIZED, "missing or wrong API token"),
    }
}
