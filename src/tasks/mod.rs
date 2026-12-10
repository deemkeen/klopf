//! Klopf Tasks (SPEC-TASKS): a provider's agent proposes tools and tasks, the customer
//! approves them, and Klopf runs the approved programs on the customer's computer without
//! an LLM.
//!
//! This module holds what both sides share and what needs no daemon: the rules of a tool
//! and its parameters, proposals, hashes and the comparison of program versions. The
//! customer's side lives in `daemon::tasks`, the store in `store::tasks`.

pub mod call;
pub mod proposal;
pub mod toolbox;

/// The agent that receives proposals on the customer's side (SPEC-TASKS, "Proposal").
pub const TASKS_AGENT: &str = "tasks";
/// The agent that answers diagnosis calls (SPEC-TASKS, "Diagnosis").
pub const DIAGNOSE_AGENT: &str = "diagnose";
/// Names an own agent cannot have: Klopf keeps them for its agents.
pub const RESERVED_AGENTS: &[&str] = &[TASKS_AGENT, DIAGNOSE_AGENT];

/// The SHA-256 of `bytes` as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    data_encoding::HEXLOWER.encode(&Sha256::digest(bytes))
}

/// Whether `s` is 64 lowercase hex digits.
pub fn valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
