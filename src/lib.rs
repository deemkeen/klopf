//! Klopf: link two computers with an invite and let their agents exchange messages.
//!
//! The binary in `main.rs` is a thin clap entry point. Everything else lives here so the
//! integration tests in `tests/` can start several daemons in one process.

#[cfg(not(unix))]
compile_error!("Klopf does not support Windows yet.");

pub mod apps;
pub mod client;
pub mod connect;
pub mod daemon;
pub mod http;
pub mod mcp;
pub mod open;
pub mod proto;
pub mod store;
pub mod tasks;
pub mod watch;
pub mod write;

/// The version of this Klopf, from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The header with the daemon's version on every answer of the local HTTP server.
pub const VERSION_HEADER: &str = "x-klopf-version";

/// The fixed port of the local HTTP server.
pub const DEFAULT_PORT: u16 = 7557;
