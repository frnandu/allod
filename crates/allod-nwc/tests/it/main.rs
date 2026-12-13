//! NWC service tests: a real Nostr client talks to the service through an in-process relay.
//!
//! One test binary for the whole crate: each file under tests/ used to be its own
//! binary, linked separately against the full dependency tree.

mod account_connections;
mod accounts;
mod common;
mod contacts;
mod hub_port;
mod isolation;
mod nwc;
mod nwc08;
mod nwc_ext;
mod push;
