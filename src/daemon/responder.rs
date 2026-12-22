//! The responding side of the protocol: one handler per incoming connection.
//!
//! The first exchange on every connection is `hello`. After it, every bidirectional stream
//! carries one request frame and one response frame.

use std::{sync::Arc, time::Duration};

use iroh::{
    EndpointId,
    endpoint::{Connection, RecvStream, SendStream},
    protocol::{AcceptError, ProtocolHandler},
};

use super::{
    Shared, agents, asks, cards,
    documents::{self, Reply},
    grants, linking, messages, pin, progress,
};
use crate::proto::{
    frame::{FrameError, read_frame, write_frame},
    msg::{ErrorCode, ErrorMsg, Hello, Msg, decode, encode},
};

pub(crate) struct Responder {
    shared: Arc<Shared>,
}

impl Responder {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Responder { shared }
    }
}

impl std::fmt::Debug for Responder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Responder").finish_non_exhaustive()
    }
}

impl ProtocolHandler for Responder {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        // The only trusted identity of the peer. An ID inside a frame is never used for this.
        let remote = connection.remote_id();

        let Ok((send, mut recv)) = connection.accept_bi().await else {
            return Ok(());
        };
        let (refusal, features) = match read_request(&mut recv).await {
            Ok(Msg::Hello(h)) if h.common_version().is_some() => (None, h.known_features()),
            Ok(Msg::Hello(_)) => (Some(ErrorMsg::new(ErrorCode::UnsupportedVersion, None)), vec![]),
            Ok(_) => (Some(ErrorMsg::new(ErrorCode::BadRequest, None)), vec![]),
            Err(e) => (Some(e), vec![]),
        };
        match refusal {
            None => {
                self.shared.note_features(remote, &features);
                respond(send, recv, &Msg::Hello(Hello::response())).await;
                tracing::info!(peer = %remote.fmt_short(), features = %features.join(","), "hello");
                self.shared.contact_is_back(&remote.to_string());
                self.shared.pull_grants_soon(remote);
            }
            Some(err) => {
                let reason = err.code.as_str().to_owned();
                let send = respond(send, recv, &Msg::Error(err)).await;
                // Give the answer a moment to arrive before the connection goes away.
                let _ = tokio::time::timeout(Duration::from_secs(5), send.stopped()).await;
                connection.close(1u32.into(), reason.as_bytes());
                tracing::info!(peer = %remote.fmt_short(), %reason, "connection refused at hello");
                return Ok(());
            }
        }

        while let Ok((send, recv)) = connection.accept_bi().await {
            let shared = self.shared.clone();
            tokio::spawn(handle_stream(shared, remote, send, recv));
        }
        Ok(())
    }
}

/// One exchange after `hello`.
///
/// `hello` and `knock` are open to any device. Every other request needs an accepted contact,
/// which its handler checks first.
async fn handle_stream(shared: Arc<Shared>, remote: EndpointId, mut send: SendStream, mut recv: RecvStream) {
    let reply = match read_request(&mut recv).await {
        Ok(Msg::Hello(h)) => {
            shared.note_features(remote, &h.known_features());
            Msg::Hello(Hello::response())
        }
        Ok(Msg::Knock(knock)) => match linking::handle_knock(&shared, remote, knock) {
            Some(reply) => {
                // The hello came before the knock made them a contact: note it now.
                shared.reached(&remote.to_string());
                reply
            }
            None => {
                // Blocked, or invite_only: close the stream without a frame.
                let _ = send.finish();
                let _ = recv.stop(0u32.into());
                return;
            }
        },
        Ok(Msg::AgentsList(_)) => agents::handle_agents_list(&shared, remote),
        Ok(Msg::Request(req)) => {
            // The store and the file system block: not on the runtime's threads.
            let worker = shared.clone();
            let reply = tokio::task::spawn_blocking(move || messages::handle_request(&worker, remote, req)).await;
            match reply {
                Ok(Reply::Frame(msg)) => msg,
                Ok(Reply::Read(served)) => {
                    documents::send_served(&shared, remote, served, &mut send, &mut recv).await;
                    let _ = send.finish();
                    let _ = recv.stop(0u32.into());
                    return;
                }
                Err(e) => {
                    tracing::error!("handling a request: {e}");
                    Msg::Error(ErrorMsg::new(ErrorCode::Internal, None))
                }
            }
        }
        Ok(Msg::ReceiptAck(ack)) => documents::handle_ack(&shared, remote, ack),
        Ok(Msg::GrantOffer(offer)) => grants::handle_offer(&shared, remote, offer),
        Ok(Msg::GrantRevoke(revoke)) => grants::handle_revoke(&shared, remote, revoke),
        Ok(Msg::GrantsList(_)) => grants::handle_list(&shared, remote),
        Ok(Msg::PinStart(start)) => pin::handle_start(&shared, remote, start),
        Ok(Msg::PinConfirm(confirm)) => pin::handle_confirm(&shared, remote, confirm),
        Ok(Msg::GrantAsk(ask)) => asks::handle_ask(&shared, remote, ask),
        Ok(Msg::Card(update)) => cards::handle_card(&shared, remote, update),
        Ok(Msg::Progress(p)) => progress::handle_progress(&shared, remote, p),
        // Answers are never requests.
        Ok(
            Msg::Error(_)
            | Msg::KnockReply(_)
            | Msg::Agents(_)
            | Msg::Result(_)
            | Msg::Status(_)
            | Msg::Grants(_)
            | Msg::PinReply(_),
        ) => Msg::Error(ErrorMsg::new(ErrorCode::BadRequest, None)),
        Err(e) => Msg::Error(e),
    };
    respond(send, recv, &reply).await;
}

/// Reads one request frame, or returns the error to answer with.
async fn read_request(recv: &mut RecvStream) -> Result<Msg, ErrorMsg> {
    match read_frame(recv).await {
        Ok(body) => decode(&body).map_err(|bad| ErrorMsg::new(ErrorCode::BadRequest, bad.id)),
        Err(FrameError::TooLarge(_)) => Err(ErrorMsg::new(ErrorCode::TooLarge, None)),
        Err(FrameError::Truncated | FrameError::Io(_)) => Err(ErrorMsg::new(ErrorCode::BadRequest, None)),
    }
}

/// Writes the one response frame, finishes our side and stops reading theirs.
async fn respond(mut send: SendStream, mut recv: RecvStream, reply: &Msg) -> SendStream {
    if let Err(e) = write_frame(&mut send, &encode(reply)).await {
        tracing::debug!("writing a response: {e}");
    }
    let _ = send.finish();
    let _ = recv.stop(0u32.into());
    send
}
