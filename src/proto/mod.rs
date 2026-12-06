//! The Klopf wire protocol, version 1: frames, messages and error codes.

pub mod frame;
pub mod link;
pub mod msg;

/// ALPN of the Klopf protocol.
pub const ALPN: &[u8] = b"klopf/1";

/// Protocol versions this build speaks.
pub const VERSIONS: &[u32] = &[1];

/// The `software` field of our `hello`.
pub const SOFTWARE: &str = concat!("klopf/", env!("CARGO_PKG_VERSION"));
