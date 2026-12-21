//! Business rules. M1: first-run setup and node credentials (SPEC §3.2–3.3, §2.3.3).
//! Ledger, payments, budgets, permissions and accounts follow in M3–M6.

pub mod alerts;
pub mod apps;
pub mod bitcoind_status;
mod bitcoind_zmq;
pub mod blockfilters;
pub mod chain_source;
pub mod domains;
pub mod fastsync;
pub mod fiat;
pub mod hostnet;
pub mod lsps0;
pub mod nostr_identity;
pub mod public_name;
pub mod push;
pub mod release;
pub mod self_update;
pub mod setup;
pub mod standby_bitcoind;
pub mod wallet;

pub use apps::{App, AppError, AppService};
pub use domains::{DomainConfig, DomainError, DomainService};
pub use fiat::{FiatError, FiatService, Quote, RateSource, Rates};
pub use public_name::{PublicNameConfig, PublicNameError, PublicNameService};
pub use push::{PushError, PushService};
pub use wallet::{Allocation, ChannelFunding, Wallet, WalletConfig, WalletError, WalletEvent};

pub use setup::{
    BitcoindRpc, ProvisionState, SeedSources, SetupConfig, SetupError, SetupOutcome, SetupProgress,
    SetupRequest, SetupService,
};
