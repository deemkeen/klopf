//! The Klopf wire protocol, version 1: frames, messages and error codes.

pub mod frame;
pub mod grant;
pub mod link;
pub mod msg;
pub mod path;
pub mod pin;
pub mod receipt;
pub mod signed;

/// ALPN of the Klopf protocol.
pub const ALPN: &[u8] = b"klopf/1";

/// Protocol versions this build speaks.
pub const VERSIONS: &[u32] = &[1];

/// Features of Stage 2, listed in `hello`. A Stage 2 message goes only to a peer that listed
/// its feature.
pub mod feature {
    /// Grants, document requests, receipts and asks.
    pub const GRANTS: &str = "grants";
    /// The PIN check.
    pub const PIN: &str = "pin";
    /// What this build speaks.
    pub const ALL: &[&str] = &[GRANTS, PIN];
}

/// The `software` field of our `hello`.
pub const SOFTWARE: &str = concat!("klopf/", env!("CARGO_PKG_VERSION"));
