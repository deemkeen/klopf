//! The web UI of a Klopf on another computer, at an address of its own here (`klopf open`).
//!
//! [`crate::open`] holds the SSH connection, which ends in a Unix socket here. This server
//! takes the browser's requests and passes them on through that socket, with the Host that
//! the other Klopf accepts. Two checks come first, as at Klopf's own server: only this
//! account is answered ([`super::peer`]), and only under the names of this address.

use std::{path::Path, sync::Arc};

use anyhow::{Context, Result};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
};

use super::{Listeners, Server, peer, serve_app, text};

/// The largest request passed on. The web UI sends forms and small JSON only.
const MAX_BODY: usize = 4 * 1024 * 1024;

/// Headers of one connection, not of the request or the answer (RFC 9110, 7.6.1).
const OF_THE_CONNECTION: [HeaderName; 7] = [
    header::CONNECTION,
    header::PROXY_AUTHENTICATE,
    header::PROXY_AUTHORIZATION,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];

/// The other Klopf, reached through the socket.
#[derive(Clone)]
pub struct Remote {
    http: reqwest::Client,
    /// `http://127.0.0.1:<its port>`: the Host its own check accepts.
    base: String,
    /// The computer as the person typed it, for messages.
    who: String,
}

/// What answers at the other end.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Klopf,
    /// Klopf runs there under another account than the one SSH signs in with.
    OtherAccount,
    /// Nothing takes the connection there.
    Nothing,
    /// Something answers, but it is not Klopf.
    Foreign,
    /// The socket is not ready yet.
    NotYet,
}

impl Remote {
    pub fn new(socket: &Path, port: u16, who: &str) -> Result<Remote> {
        let http = crate::client::local_http()
            .redirect(reqwest::redirect::Policy::none())
            .unix_socket(socket)
            .build()
            .context("the HTTP client")?;
        Ok(Remote { http, base: format!("http://127.0.0.1:{port}"), who: who.to_owned() })
    }

    /// Asks once what is at the other end.
    pub async fn find(&self) -> Found {
        let wait = std::time::Duration::from_secs(10);
        match self.http.get(format!("{}/api/status", self.base)).timeout(wait).send().await {
            Err(e) if e.is_connect() => Found::NotYet,
            Err(_) => Found::Nothing,
            Ok(r) if r.headers().contains_key(crate::VERSION_HEADER) => Found::Klopf,
            Ok(r) if r.status() == StatusCode::FORBIDDEN => match r.text().await {
                Ok(t) if t.trim() == text::OTHER_ACCOUNT => Found::OtherAccount,
                _ => Found::Foreign,
            },
            Ok(_) => Found::Foreign,
        }
    }

    /// Passes one request on and brings the answer back as it is.
    async fn pass(&self, req: Request) -> Response {
        let (mut parts, body) = req.into_parts();
        let Ok(body) = to_bytes(body, MAX_BODY).await else {
            return (StatusCode::PAYLOAD_TOO_LARGE, "The request is too large.\n").into_response();
        };
        of_the_message(&mut parts.headers);
        // Both are written anew: the Host from the address, the length from the body.
        parts.headers.remove(header::HOST);
        parts.headers.remove(header::CONTENT_LENGTH);
        let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
        let sent = self.http.request(parts.method, format!("{}{path}", self.base)).headers(parts.headers).body(body);
        match sent.send().await {
            Ok(answer) => {
                let (mut parts, body) = axum::http::Response::<reqwest::Body>::from(answer).into_parts();
                of_the_message(&mut parts.headers);
                Response::from_parts(parts, Body::new(body))
            }
            Err(_) => (StatusCode::BAD_GATEWAY, format!("{}\n", text::remote_gone(&self.who))).into_response(),
        }
    }
}

/// Takes out what belongs to one connection, also what `Connection` names.
fn of_the_message(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    for name in named.iter().chain(&OF_THE_CONNECTION) {
        headers.remove(name);
    }
    headers.remove("keep-alive");
}

struct Front {
    remote: Remote,
    /// The Host values a request may carry.
    hosts: [String; 3],
}

/// Serves the other Klopf at `name` (`dabox.localhost`) on these listeners.
pub fn serve(listeners: Listeners, name: &str, remote: Remote) -> Server {
    let port = listeners.port();
    let hosts = [format!("{name}:{port}"), format!("localhost:{port}"), format!("127.0.0.1:{port}")];
    let app = Router::new()
        .fallback(front)
        .with_state(Arc::new(Front { remote, hosts }))
        .layer(middleware::from_fn(peer::require_same_account));
    serve_app(listeners, app)
}

/// A page elsewhere whose name points here must not read this one (DNS rebinding).
async fn front(State(f): State<Arc<Front>>, req: Request) -> Response {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if !f.hosts.iter().any(|a| a == host) {
        return (StatusCode::MISDIRECTED_REQUEST, format!("This server only answers to {}.\n", f.hosts[0]))
            .into_response();
    }
    f.remote.pass(req).await
}
