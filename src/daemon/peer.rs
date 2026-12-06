//! The requesting side: a connection to another device, opened with `hello`.

use iroh::{Endpoint, EndpointId, endpoint::Connection};

use crate::proto::{
    ALPN,
    frame::{FrameError, read_frame, write_frame},
    msg::{ErrorCode, ErrorMsg, Hello, Msg, decode, encode},
};

#[derive(Debug, thiserror::Error)]
pub enum PeerError {
    /// The device could not be reached, or the stream broke before an answer arrived.
    #[error("could not reach the device: {0}")]
    Unreachable(String),
    /// The device answered with an error.
    #[error("the device answered {}", .0.code.as_str())]
    Rejected(ErrorMsg),
    /// The device answered with something that is not a valid response.
    #[error("the device sent an invalid answer: {0}")]
    Protocol(String),
}

pub struct PeerConn {
    conn: Connection,
    hello: Hello,
}

impl PeerConn {
    /// Connects to `remote` by device ID alone and exchanges `hello`.
    pub async fn open(endpoint: &Endpoint, remote: EndpointId) -> Result<Self, PeerError> {
        let conn = endpoint
            .connect(remote, ALPN)
            .await
            .map_err(|e| PeerError::Unreachable(e.to_string()))?;
        match exchange_on(&conn, &Msg::Hello(Hello::request())).await? {
            Msg::Hello(hello) if hello.common_version().is_some() => Ok(PeerConn { conn, hello }),
            Msg::Hello(_) => {
                conn.close(1u32.into(), b"unsupported_version");
                Err(PeerError::Rejected(ErrorMsg::new(ErrorCode::UnsupportedVersion, None)))
            }
            Msg::Error(e) => Err(PeerError::Rejected(e)),
            other => Err(PeerError::Protocol(format!("{} instead of hello", other.type_name()))),
        }
    }

    pub fn remote_id(&self) -> EndpointId {
        self.conn.remote_id()
    }

    /// The `hello` the other device answered with.
    pub fn remote_hello(&self) -> &Hello {
        &self.hello
    }

    /// One exchange on a new stream. An `error` answer becomes [`PeerError::Rejected`].
    pub async fn exchange(&self, request: &Msg) -> Result<Msg, PeerError> {
        match exchange_on(&self.conn, request).await? {
            Msg::Error(e) => Err(PeerError::Rejected(e)),
            other => Ok(other),
        }
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

async fn exchange_on(conn: &Connection, request: &Msg) -> Result<Msg, PeerError> {
    let broken = |e: &dyn std::fmt::Display| PeerError::Unreachable(e.to_string());
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| broken(&e))?;
    write_frame(&mut send, &encode(request)).await.map_err(|e| broken(&e))?;
    send.finish().map_err(|e| broken(&e))?;
    let body = match read_frame(&mut recv).await {
        Ok(body) => body,
        Err(FrameError::TooLarge(n)) => return Err(PeerError::Protocol(format!("answer of {n} bytes"))),
        Err(e) => return Err(broken(&e)),
    };
    decode(&body).map_err(|_| PeerError::Protocol("unreadable answer".into()))
}
