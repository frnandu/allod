//! API tests against the mock backend.
//!
//! One test binary for the whole crate: each file under tests/ used to be its own
//! binary, linked separately against the full dependency tree.

mod accounts_flow;
mod auth_flow;
mod chain_source_flow;
mod common;
mod domains_flow;
mod nip05;
mod node_wallet_flow;
mod public_name_flow;
mod push_flow;
mod setup_flow;
