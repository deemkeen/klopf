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
    /// The person's own mailbox: notes to the person, and folders the person shares without an
    /// agent (SPEC-UI, U6).
    pub const PERSON: &str = "person";
    /// A new name or device label, sent to the contacts by itself: `card`.
    pub const CARD: &str = "card";
    /// What became of a message that started an agent: `progress` (SPEC-STATUS).
    pub const PROGRESS: &str = "progress";
    /// What this build speaks.
    pub const ALL: &[&str] = &[GRANTS, PIN, PERSON, CARD, PROGRESS];
}

/// The `software` field of our `hello`.
pub const SOFTWARE: &str = concat!("klopf/", env!("CARGO_PKG_VERSION"));
