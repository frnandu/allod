//! The wallet (SPEC §6–7): payments, invoices, offers, hold invoices, self payments
//! and internal transfers on a double-entry ledger, kept in step with the Lightning
//! backend by an event handler and a reconciler.
//!
//! Every money movement is one DB transaction that changes a `transactions` row with
//! `UPDATE … WHERE state = expected` and posts a uniquely keyed journal entry, so a
//! replayed event can never post twice. All wallet writes go through `write_lock`
//! (SQLite has one writer); network calls happen outside it.

pub mod accounts;
pub mod bip321;
pub mod bip353;
pub mod budget;
pub mod counterparty;
pub mod jit;
pub mod ledger;
pub mod outbox;
pub mod payout;
pub mod store;
mod zap;

use std::sync::Arc;
use std::time::Duration;

use allod_ln::types::{Direction, InvoiceDescription, LnEvent, LnPayment, LnPaymentKind, LnStatus};
use allod_ln::{BackendError, LightningBackend};
use allod_types::Network;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{AnyConnection, AnyPool, Row};
use tokio::sync::{broadcast, Mutex};

use bip321::Instruction;
pub use jit::{JitAdvisor, JitMode, JitOffer, JitPolicy, ReceivePlan};
pub use payout::{PayoutNote, PrismAttempt};
pub use store::{NewTx, OfferRow, Tx};

/// Wallet errors.
#[derive(Debug, thiserror::Error)]
pub enum WalletError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("insufficient balance")]
    InsufficientBalance,
    #[error("this payment would exceed the connection's budget")]
    QuotaExceeded,
    /// The node's channels cannot take the amount and no just-in-time channel can be had.
    #[error("{0}")]
    InsufficientInbound(String),
    #[error("this invoice has already been paid")]
    AlreadyPaid,
    #[error("a payment for this invoice is already in progress")]
    InProgress,
    #[error("not found")]
    NotFound,
    #[error("expired")]
    Expired,
    #[error("the payment instruction is for a different network than this node ({0})")]
    WrongNetwork(String),
    #[error("payment failed: {0}")]
    PaymentFailed(String),
    #[error(transparent)]
    Backend(#[from] BackendError),
    #[error("internal error: {0}")]
    Internal(String),
}

impl From<sqlx::Error> for WalletError {
    fn from(e: sqlx::Error) -> Self {
        WalletError::Internal(e.to_string())
    }
}

/// Change notifications for the UI (SSE) and later NWC notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WalletEvent {
    TransactionUpdated { public_id: String, state: String },
    BalanceChanged,
}

/// Smallest final CLTV delta of a hold invoice, in blocks (about a day). Less than this is
/// left to hold the payment: LDK fails it back 39 blocks before it expires and
/// `settle_safety_blocks` come off too, leaving about 100 blocks. LDK's default of 42 left
/// three, so a hold could be canceled half an hour after it was paid.
pub const MIN_HOLD_CLTV_DELTA: u16 = 144;
/// Largest delta a caller may ask for. Payers limit the whole route (LDK: 1008 blocks).
pub const MAX_HOLD_CLTV_DELTA: u16 = 720;

/// Tunables.
#[derive(Debug, Clone)]
pub struct WalletConfig {
    /// Blocks subtracted from ldk-server's claim deadline (SPEC §6.6.2).
    pub settle_safety_blocks: u32,
    /// How long `pay` waits for a terminal state before answering "pending".
    pub sync_timeout: Duration,
    /// How often the reconciler runs.
    pub reconcile_interval: Duration,
    /// Poll interval while waiting for a payment.
    pub poll_interval: Duration,
}

impl Default for WalletConfig {
    fn default() -> Self {
        WalletConfig {
            settle_safety_blocks: 3,
            sync_timeout: Duration::from_secs(55),
            reconcile_interval: Duration::from_secs(60),
            poll_interval: Duration::from_millis(500),
        }
    }
}

/// Request to pay something.
#[derive(Debug, Clone, Default)]
pub struct PayRequest {
    pub app_id: Option<i64>,
    /// Preallocated internal transaction id for crash-safe service workflows.
    pub transaction_id: Option<String>,
    /// Internal prism payout being paid; never populated from API or NWC metadata.
    pub prism_attempt: Option<PrismAttempt>,
    pub payment: String,
    pub amount_msat: Option<u64>,
    pub max_fee_msat: Option<u64>,
    pub payer_note: Option<String>,
    pub metadata: Option<String>,
}

/// Request for a BOLT11 invoice.
#[derive(Debug, Clone, Default)]
pub struct InvoiceRequest {
    pub app_id: Option<i64>,
    /// The connection asking, when the invoice belongs to another account (`app_id`): a
    /// Lightning address service's connection for that account (SPEC §12.6).
    pub via_app_id: Option<i64>,
    /// Set only by the local Lightning-address callback, never from caller metadata.
    pub ln_address_id: Option<i64>,
    pub amount_msat: Option<u64>,
    pub description: String,
    pub description_hash: Option<String>,
    pub expiry_secs: Option<u32>,
    /// Hold invoices only: the least final CLTV delta wanted, raised to
    /// [`MIN_HOLD_CLTV_DELTA`].
    pub min_cltv_expiry_delta: Option<u64>,
    pub metadata: Option<String>,
    /// Whether the invoice may go through an LSPS2 just-in-time channel (SPEC §7.4):
    /// automatically when the node's channels cannot take the amount (the default),
    /// always, or never.
    pub jit: JitMode,
    /// Cap on the total fee the LSP may deduct for opening the JIT channel.
    pub max_lsp_fee_msat: Option<u64>,
}

/// Request for a BOLT12 offer.
#[derive(Debug, Clone, Default)]
pub struct OfferRequest {
    pub app_id: Option<i64>,
    pub amount_msat: Option<u64>,
    pub description: String,
    pub expires_at: Option<i64>,
    pub metadata: Option<String>,
}

/// NWC `list_transactions` parameters (NWC-05).
#[derive(Debug, Clone)]
pub struct AppTxQuery {
    pub from: i64,
    pub until: i64,
    pub limit: i64,
    pub offset: i64,
    pub unpaid: bool,
    /// `incoming` | `outgoing`
    pub direction: Option<String>,
}

/// Filter for listing transactions.
#[derive(Debug, Clone, Default)]
pub struct TxFilter {
    /// `Some(None)` = Main only; `Some(Some(id))` = one app (an account: with every one
    /// of its connections); `None` = all.
    pub app_id: Option<Option<i64>>,
    pub direction: Option<String>,
    pub state: Option<String>,
    pub payment_type: Option<String>,
    /// Text search in description / payment hash.
    pub query: Option<String>,
    /// Include PENDING incoming invoices that were never paid.
    pub include_unpaid: bool,
    pub limit: i64,
    pub offset: i64,
}

/// How node funds are allocated (SPEC §6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Allocation {
    pub main_msat: i64,
    pub accounts_total_msat: i64,
    pub pending_out_msat: i64,
}

impl Allocation {
    /// Main's ledger balance limited to usable outbound capacity left after covering accounts.
    pub fn main_spendable_msat(&self, outbound_msat: u64) -> u64 {
        let for_main = outbound_msat.saturating_sub(self.accounts_total_msat.max(0) as u64);
        for_main.min(self.main_msat.max(0) as u64)
    }
}

/// Preview of a payment string for the Send screen.
#[derive(Debug, Clone, Serialize)]
pub struct Decoded {
    /// bolt11 | bolt12 | onchain | lnurl
    pub kind: &'static str,
    pub amount_msat: Option<u64>,
    pub description: Option<String>,
    pub payee: Option<String>,
    pub expires_at: Option<i64>,
    pub is_expired: bool,
    pub network_ok: bool,
    /// BOLT11 payment hash for internal workflows that must persist attempt identity.
    #[serde(skip)]
    pub payment_hash: Option<String>,
    /// The invoice or offer was created by this node.
    pub self_payment: bool,
    pub address: Option<String>,
    /// LNURL-pay limits and LUD-12 comment length (Lightning addresses).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_msat: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_msat: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_allowed: Option<u64>,
    /// The BIP-353 name (`user@domain`) whose DNSSEC-verified record gave this payment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bip353: Option<String>,
}

/// How long a just-in-time invoice stays payable. bLIP-52 §3 requires the invoice to
/// expire no later than the LSPS2 offer it was made from; ldk-node selects the cheapest
/// offer, which LSPs publish for about an hour (Megalith: one hour).
const JIT_MAX_EXPIRY_SECS: u32 = 3_600;
/// A JIT invoice expires this long before the LSP offer it was quoted from.
const JIT_OFFER_MARGIN_SECS: i64 = 120;

/// The smallest just-in-time payment. The LSP pays the new channel's anchors (660 sats)
/// and commitment fee and must keep the reserve the node asks of it (at least 1,000 sats,
/// LDK's `MIN_THEIR_CHAN_RESERVE_SATOSHIS`); what is left must still carry the payment.
/// Some LSPs size the channel to the payment or twice it, so below this the channel opens
/// but the payment never arrives (a 2,000-sat payment over a 4,000-sat channel does not fit).
pub const JIT_MIN_RECEIVE_MSAT: u64 = 5_000_000;
/// Internal holds have no HTLC deadline. Leave 24 hours after invoice expiry for an
/// in-flight settle/cancel request, then release payer reservation (SPEC §6.7).
const INTERNAL_HOLD_EXPIRY_GRACE_SECS: i64 = 24 * 60 * 60;
/// Journal entry kind that gives back to Main a reconcile loss later explained by a
/// payment settling after its reserve was released.
const RECONCILE_OFFSET: &str = "reconcile_offset";
/// Public LNURL callbacks may keep this many unpaid invoices for one address and overall.
const LNURL_PENDING_PER_ADDRESS: i64 = 32;
const LNURL_PENDING_GLOBAL: i64 = 1_024;
/// Hard storage-pressure caps include expired rows kept through pruning grace.
const LNURL_RETAINED_PER_ADDRESS: i64 = 1_024;
const LNURL_RETAINED_GLOBAL: i64 = 8_192;
/// Keep expired invoices through a long in-flight HTLC grace before deleting empty records.
const LNURL_PRUNE_GRACE_SECS: i64 = 14 * 24 * 60 * 60;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn random_preimage() -> String {
    use rand::RngCore;
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// SPEC §6.8: the caller's max fee, or max(1%, 10 sat).
pub fn fee_reserve_msat(amount_msat: u64, max_fee_msat: Option<u64>) -> u64 {
    max_fee_msat.unwrap_or_else(|| (amount_msat.div_ceil(100)).max(10_000))
}

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Checked `u64` → `i64` conversion for monetary amounts. The ledger and transaction
/// columns are signed 64-bit, so a value above `i64::MAX` must be rejected rather than
/// saturated: a saturated `i64::MAX` plus any reserve overflows the signed additions that
/// follow (C-1). Call it on `amount`, `fee_reserve`, and `max_fee` at the pay boundary.
fn msat(v: u64) -> Result<i64, WalletError> {
    i64::try_from(v)
        .map_err(|_| WalletError::BadRequest("amount exceeds the supported range".into()))
}

/// Resolves the amount to pay (SPEC §7.2.1): conflicting amounts are rejected.
pub fn resolve_amount(
    instruction_msat: Option<u64>,
    param_msat: Option<u64>,
    uri_msat: Option<u64>,
) -> Result<u64, WalletError> {
    for a in [param_msat, uri_msat].into_iter().flatten() {
        if a == 0 {
            return Err(WalletError::BadRequest("amount must be greater than 0".into()));
        }
    }
    match instruction_msat {
        Some(fixed) if fixed > 0 => {
            if param_msat.is_some_and(|a| a != fixed) || uri_msat.is_some_and(|a| a != fixed) {
                return Err(WalletError::BadRequest(
                    "amount conflicts with the amount of the payment instruction".into(),
                ));
            }
            Ok(fixed)
        }
        _ => match (param_msat, uri_msat) {
            (Some(a), Some(b)) if a != b => {
                Err(WalletError::BadRequest("amount conflicts with the URI amount".into()))
            }
            (Some(a), _) | (None, Some(a)) => Ok(a),
            (None, None) => Err(WalletError::BadRequest(
                "amount is required for this payment instruction".into(),
            )),
        },
    }
}

fn network_matches(node: Network, instruction: &str) -> bool {
    let i = instruction.to_ascii_lowercase();
    match node {
        Network::Bitcoin => i == "bitcoin" || i == "mainnet" || i == "bc",
        Network::Testnet => i.starts_with("testnet") && i != "testnet4",
        Network::Testnet4 => i == "testnet4" || i == "testnet",
        Network::Signet => i == "signet",
        Network::Regtest => i == "regtest",
    }
}

/// Settled payments of one direction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Tally {
    pub count: i64,
    pub msat: i64,
    pub fee_msat: i64,
}

/// What moved through the wallet since `since` (see [`Wallet::activity`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Activity {
    pub since: i64,
    pub received: Tally,
    pub sent: Tally,
    pub failed_sends: i64,
}

/// Paid hold invoices the receiver has not settled or cancelled yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HeldInvoices {
    pub count: i64,
    pub msat: i64,
    /// The earliest `settle_deadline` among them: the block height by which the receiver
    /// must settle, or the node cancels.
    pub next_deadline: Option<i64>,
}

/// Lightning payments a restart of the node would interrupt. The node takes them up again,
/// but an HTLC whose deadline passes while it is down can close the channel. Payments routed
/// for others are not in here: ldk-server does not tell about them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct InFlight {
    /// Paid hold invoices, not settled or cancelled yet.
    pub held: i64,
    /// See [`HeldInvoices::next_deadline`].
    pub next_deadline: Option<i64>,
    /// Payments sent and not finished.
    pub sending: i64,
}

impl InFlight {
    pub fn any(&self) -> bool {
        self.held > 0 || self.sending > 0
    }
}

/// The wallet service.
pub struct Wallet {
    pool: AnyPool,
    node: Arc<dyn LightningBackend>,
    write_lock: Mutex<()>,
    reconcile_lock: Mutex<()>,
    events: broadcast::Sender<WalletEvent>,
    cfg: WalletConfig,
    network: Mutex<Option<Network>>,
    /// Reasons of `PaymentFailed` events that arrived before their row knew the payment
    /// id (keyed by ln payment id), so polling can still record the real reason.
    early_failures: std::sync::Mutex<std::collections::HashMap<String, String>>,
    /// LNURL-pay client (https only unless `allow_http_lnurl` is called).
    lnurl: std::sync::RwLock<allod_lnurl::LnurlClient>,
    /// How BIP-353 names are resolved (DNSSEC through a recursive resolver).
    bip353: std::sync::RwLock<bip353::Bip353Resolver>,
    /// Splices started through Allod and not agreed yet: channel → `in` / `out`.
    splice_requests: std::sync::Mutex<std::collections::HashMap<String, &'static str>>,
    /// The Liquidity settings and the LSPs' offers, for automatic channels.
    jit_advisor: std::sync::OnceLock<Arc<dyn JitAdvisor>>,
}

/// A `channel_fundings` row: channel, txid, kind, seen at, direction, capacity.
type FundingRow = (String, String, String, i64, Option<String>, Option<i64>);

/// One funding transaction of a channel, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelFunding {
    pub txid: String,
    /// `open` or `splice`.
    pub kind: String,
    pub seen_at: i64,
    /// `in` / `out` for a splice Allod started; none for one the peer started.
    pub direction: Option<String>,
    /// The channel's capacity while this was its funding, when seen.
    pub capacity_sat: Option<u64>,
}

impl Wallet {
    pub fn new(pool: AnyPool, node: Arc<dyn LightningBackend>, cfg: WalletConfig) -> Arc<Self> {
        let (events, _) = broadcast::channel(512);
        Arc::new(Wallet {
            pool,
            node,
            write_lock: Mutex::new(()),
            reconcile_lock: Mutex::new(()),
            events,
            cfg,
            network: Mutex::new(None),
            early_failures: Default::default(),
            lnurl: std::sync::RwLock::new(allod_lnurl::LnurlClient::new(false)),
            bip353: Default::default(),
            splice_requests: Default::default(),
            jit_advisor: std::sync::OnceLock::new(),
        })
    }

    /// Lets invoices open a just-in-time channel when the node's own cannot take them.
    pub fn set_jit_advisor(&self, advisor: Arc<dyn JitAdvisor>) {
        let _ = self.jit_advisor.set(advisor);
    }

    /// Connects the node to every LSP in use it is not connected to, and returns how many
    /// were connected now (SPEC §7.4). A node without channels is reachable only through
    /// them: its offers name a connected peer as their introduction node, and its JIT
    /// invoices route through them. ldk-node connects to the LSPs when it starts but does
    /// not reconnect to one it has no channel with, so a dropped connection would leave
    /// its offers unanswered until the next restart. Not persisted as a peer: an LSP the
    /// owner stops using is not reconnected to.
    pub async fn keep_lsps_connected(&self) -> Result<usize, WalletError> {
        let Some(advisor) = self.jit_advisor.get() else { return Ok(0) };
        let lsps = advisor.lsps().await;
        if lsps.is_empty() {
            return Ok(0);
        }
        let peers = self.node.list_peers().await?;
        let mut connected = 0;
        for lsp in lsps {
            let Some((node_id, address)) = lsp.split_once('@') else { continue };
            if peers.iter().any(|p| p.node_id.eq_ignore_ascii_case(node_id) && p.is_connected) {
                continue;
            }
            match self.node.connect_peer(node_id, address, false).await {
                Ok(()) => {
                    connected += 1;
                    tracing::info!(lsp = %node_id, "connected to LSP");
                }
                Err(e) => tracing::warn!(lsp = %node_id, error = %e, "cannot connect to LSP"),
            }
        }
        Ok(connected)
    }

    /// What the node can receive over its channels now: the inbound capacity of every
    /// usable channel (peer connected, channel ready).
    pub async fn inbound_msat(&self) -> Result<u64, WalletError> {
        Ok(self
            .node
            .list_channels()
            .await?
            .iter()
            .filter(|c| c.is_usable)
            .map(|c| c.inbound_capacity_msat)
            .sum())
    }

    /// How an invoice for `amount_msat` would be received (SPEC §7.4): over the node's
    /// channels, or through a just-in-time channel. `Err` when it cannot be received at all
    /// (a channel is needed and cannot be had), or the request is not valid.
    pub async fn plan_receive(
        &self,
        amount_msat: Option<u64>,
        mode: JitMode,
        max_lsp_fee_msat: Option<u64>,
    ) -> Result<ReceivePlan, WalletError> {
        let jit_receive = self.node.capabilities().jit_receive;
        match mode {
            JitMode::Never => {
                return Ok(ReceivePlan::Channels { inbound_msat: self.inbound_msat().await? })
            }
            JitMode::Always => {
                // A JIT channel is sized for the payment, so the invoice needs an amount,
                // and the LSP must be configured.
                if !jit_receive {
                    return Err(WalletError::BadRequest(
                        "no LSPS2 LSP is configured for just-in-time receive".into(),
                    ));
                }
                let amount = amount_msat.filter(|a| *a > 0).ok_or_else(|| {
                    WalletError::BadRequest("just-in-time invoices need an amount".into())
                })?;
                if amount < JIT_MIN_RECEIVE_MSAT {
                    return Err(WalletError::BadRequest(
                        "just-in-time invoices need at least 5,000 sats: in a smaller channel the LSP's reserve and fees leave no room for the payment"
                            .into(),
                    ));
                }
                let inbound_msat = self.inbound_msat().await?;
                let Some(cap) = max_lsp_fee_msat else {
                    return Ok(ReceivePlan::Jit {
                        inbound_msat,
                        fee_msat: None,
                        valid_until: None,
                        lsp: None,
                    });
                };
                // ldk-node takes no fee cap per invoice: check the caller's against the
                // LSPs' offer before making it.
                let advisor = self.jit_advisor.get().ok_or_else(|| {
                    WalletError::BadRequest(
                        "max_lsp_fee_msat cannot be checked: the LSPs' fees are not known here"
                            .into(),
                    )
                })?;
                let offer = advisor.offer(amount).await.map_err(|why| {
                    WalletError::BadRequest(format!(
                        "no LSP offers a just-in-time channel for this amount ({why})"
                    ))
                })?;
                if offer.fee_msat > cap {
                    return Err(WalletError::BadRequest(format!(
                        "a just-in-time channel from {} costs {}, above max_lsp_fee_msat ({})",
                        offer.lsp,
                        jit::sats(offer.fee_msat),
                        jit::sats(cap),
                    )));
                }
                return Ok(ReceivePlan::Jit {
                    inbound_msat,
                    fee_msat: Some(offer.fee_msat),
                    valid_until: Some(offer.valid_until),
                    lsp: Some(offer.lsp),
                });
            }
            JitMode::Auto => {}
        }
        let inbound_msat = self.inbound_msat().await?;
        // Without an amount the payer decides how much: nothing to size a channel by.
        let Some(amount) = amount_msat.filter(|a| *a > 0) else {
            return Ok(ReceivePlan::Channels { inbound_msat });
        };
        if inbound_msat >= amount.saturating_add(jit::inbound_margin_msat(amount)) {
            return Ok(ReceivePlan::Channels { inbound_msat });
        }
        // Automatic channels off, or no LSP: the invoice is made as before.
        let advisor = match self.jit_advisor.get() {
            Some(a) if jit_receive => a.clone(),
            _ => return Ok(ReceivePlan::Channels { inbound_msat }),
        };
        let Some(policy) = advisor.policy().await else {
            return Ok(ReceivePlan::Channels { inbound_msat });
        };
        if amount < JIT_MIN_RECEIVE_MSAT {
            return Err(jit::short_inbound_error(amount, inbound_msat, &jit::below_minimum()));
        }
        let offer = advisor.offer(amount).await.map_err(|why| {
            jit::short_inbound_error(
                amount,
                inbound_msat,
                &format!("no LSP offers a just-in-time channel for it ({why})"),
            )
        })?;
        let limit = policy.limit_msat(amount).min(max_lsp_fee_msat.unwrap_or(u64::MAX));
        if offer.fee_msat > limit {
            // LSPs charge a minimum fee: a larger payment keeps the same fee within the
            // share. Said only when the owner's share, not a cap, is what the fee is above.
            let share_bound = policy.limit_msat(amount) < policy.max_fee_msat
                && max_lsp_fee_msat.is_none_or(|c| c >= policy.limit_msat(amount));
            let from = (share_bound
                && policy.max_fee_ppm > 0
                && offer.fee_msat <= policy.max_fee_msat)
                .then(|| offer.fee_msat.saturating_mul(1_000_000).div_ceil(policy.max_fee_ppm))
                .map(|a| {
                    format!("; at this fee, from {} it fits", jit::sats(a.div_ceil(1_000) * 1_000))
                })
                .unwrap_or_default();
            return Err(jit::short_inbound_error(
                amount,
                inbound_msat,
                &format!(
                    "a just-in-time channel from {} would cost {}, above the limit of {}{from} (Settings → Lightning → Liquidity)",
                    offer.lsp,
                    jit::sats(offer.fee_msat),
                    jit::sats(limit),
                ),
            ));
        }
        Ok(ReceivePlan::Jit {
            inbound_msat,
            fee_msat: Some(offer.fee_msat),
            valid_until: Some(offer.valid_until),
            lsp: Some(offer.lsp),
        })
    }

    /// Starts a write transaction. On SQLite it takes the write lock up front
    /// (`BEGIN IMMEDIATE`): a deferred transaction that reads first cannot upgrade while
    /// another connection (API audit log, settings) writes, and fails with "database is
    /// locked" instead of waiting for the busy timeout.
    async fn begin(&self) -> Result<sqlx::Transaction<'static, sqlx::Any>, sqlx::Error> {
        if self.pool.connect_options().database_url.scheme() == "sqlite" {
            self.pool.begin_with("BEGIN IMMEDIATE").await
        } else {
            let mut tx = self.pool.begin().await?;
            // Serialize wallet writes across processes. Distinct from the
            // daemon's session lock, so an accidental second wallet cannot
            // bypass balance and budget validation.
            sqlx::query("SELECT pg_advisory_xact_lock($1)")
                .bind(0x414C4C50_i64)
                .execute(&mut *tx)
                .await?;
            Ok(tx)
        }
    }

    fn postgres(&self) -> bool {
        self.pool.connect_options().database_url.scheme() != "sqlite"
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WalletEvent> {
        self.events.subscribe()
    }

    pub fn node(&self) -> &Arc<dyn LightningBackend> {
        &self.node
    }

    fn notify(&self, tx: &Tx) {
        let _ = self.events.send(WalletEvent::TransactionUpdated {
            public_id: tx.public_id.clone(),
            state: tx.state.clone(),
        });
        let _ = self.events.send(WalletEvent::BalanceChanged);
    }

    async fn network(&self) -> Result<Network, WalletError> {
        let mut cached = self.network.lock().await;
        if let Some(n) = *cached {
            return Ok(n);
        }
        let n = self.node.node_info().await?.network.unwrap_or(Network::Bitcoin);
        *cached = Some(n);
        Ok(n)
    }

    /// Starts the event handler and the periodic reconciler.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        let mut rx = self.node.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if let Err(e) = me.handle_event(ev).await {
                            tracing::warn!(error = %e, "wallet event handling failed");
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(
                            missed = n,
                            "wallet lagged behind backend events; reconciling"
                        );
                        let _ = me.reconcile().await;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                if let Err(e) = me.reconcile().await {
                    tracing::warn!(error = %e, "reconcile failed");
                }
                tokio::time::sleep(me.cfg.reconcile_interval).await;
            }
        });
    }

    async fn conn(&self) -> Result<sqlx::pool::PoolConnection<sqlx::Any>, WalletError> {
        Ok(self.pool.acquire().await?)
    }

    /// The budget of an app (NWC `get_budget`), `None` when it has no limit.
    pub async fn budget(&self, app_id: i64) -> Result<Option<budget::Budget>, WalletError> {
        let mut c = self.conn().await?;
        budget::get(&mut c, app_id, now()).await
    }

    /// Spendable balance of an app: its account's, else Main's.
    pub async fn app_balance(&self, app_id: Option<i64>) -> Result<i64, WalletError> {
        let mut c = self.conn().await?;
        let code = Self::wallet_code(&mut c, app_id).await?;
        Ok(ledger::balance(&mut c, &code).await?.max(0))
    }

    /// Balance exposed to NWC for a connection. Main must be limited to funds that
    /// channels can currently send; account balances are already isolated ledger funds.
    pub async fn nwc_balance(&self, app_id: i64) -> Result<i64, WalletError> {
        let mut c = self.conn().await?;
        let code = Self::wallet_code(&mut c, Some(app_id)).await?;
        if code != ledger::MAIN {
            return Ok(ledger::balance(&mut c, &code).await?.max(0));
        }
        drop(c);

        let outbound_msat: u64 = self
            .node
            .list_channels()
            .await?
            .into_iter()
            .filter(|channel| channel.is_usable)
            .map(|channel| channel.outbound_capacity_msat)
            .sum();
        let allocation = self.allocation().await?;
        Ok(i64::try_from(allocation.main_spendable_msat(outbound_msat)).unwrap_or(i64::MAX))
    }

    /// LNURL verification is scoped to the exact served address; a colliding
    /// invoice owned by another account must not shadow it.
    pub async fn incoming_lnurl_by_hash(
        &self,
        payment_hash: &str,
        address_id: i64,
    ) -> Result<Option<Tx>, WalletError> {
        let mut c = self.conn().await?;
        let mut rows = sqlx::query_as::<_, Tx>(&format!(
            "SELECT {} FROM transactions WHERE direction = 'incoming' AND payment_type = 'bolt11' \
             AND hold = FALSE AND payment_hash = $1 AND ln_address_id = $2 ORDER BY id DESC LIMIT 2",
            store::TX_COLUMNS
        ))
        .bind(payment_hash.to_ascii_lowercase())
        .bind(address_id)
        .fetch_all(&mut *c)
        .await?;
        match rows.len() {
            0 => Ok(None),
            1 => Ok(rows.pop()),
            _ => Err(WalletError::Internal("ambiguous LNURL invoice payment hash".into())),
        }
    }

    /// Newest outgoing transaction for a BOLT11 payment hash, only when unambiguous.
    pub async fn outgoing_by_hash(&self, payment_hash: &str) -> Result<Option<Tx>, WalletError> {
        let mut c = self.conn().await?;
        let mut rows = sqlx::query_as::<_, Tx>(&format!(
            "SELECT {} FROM transactions WHERE direction = 'outgoing' AND self_payment = FALSE \
             AND payment_hash = $1 ORDER BY id DESC LIMIT 2",
            store::TX_COLUMNS
        ))
        .bind(payment_hash.to_ascii_lowercase())
        .fetch_all(&mut *c)
        .await?;
        match rows.len() {
            0 => Ok(None),
            1 => Ok(rows.pop()),
            _ => Err(WalletError::Internal("ambiguous outgoing payment hash".into())),
        }
    }

    /// The newest incoming transaction for this invoice (bolt11 text), if unique.
    pub async fn incoming_by_invoice(&self, invoice: &str) -> Result<Option<Tx>, WalletError> {
        let mut c = self.conn().await?;
        let mut rows = sqlx::query_as::<_, Tx>(&format!(
            "SELECT {} FROM transactions WHERE direction = 'incoming' AND payment_request = $1 \
             ORDER BY id DESC LIMIT 2",
            store::TX_COLUMNS
        ))
        .bind(invoice.trim().to_ascii_lowercase())
        .fetch_all(&mut *c)
        .await?;
        match rows.len() {
            0 => Ok(None),
            1 => Ok(rows.pop()),
            _ => Err(WalletError::Internal("ambiguous incoming invoice text".into())),
        }
    }

    /// Exact incoming invoice text constrained to its expected account owner.
    pub(crate) async fn incoming_by_invoice_for_app(
        &self,
        invoice: &str,
        app_id: Option<i64>,
    ) -> Result<Option<Tx>, WalletError> {
        let owner = if app_id.is_some() { "app_id = $2" } else { "app_id IS NULL" };
        let sql = format!(
            "SELECT {} FROM transactions WHERE direction = 'incoming' AND payment_request = $1 \
             AND {owner} ORDER BY id DESC LIMIT 1",
            store::TX_COLUMNS
        );
        let mut query = sqlx::query_as::<_, Tx>(&sql).bind(invoice.trim().to_ascii_lowercase());
        if let Some(app_id) = app_id {
            query = query.bind(app_id);
        }
        let mut c = self.conn().await?;
        Ok(query.fetch_optional(&mut *c).await?)
    }

    /// Replaces a transaction's metadata (JSON text).
    pub async fn set_metadata(&self, public_id: &str, metadata: &str) -> Result<(), WalletError> {
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        sqlx::query("UPDATE transactions SET metadata = $1, updated_at = $2 WHERE public_id = $3")
            .bind(metadata)
            .bind(now())
            .bind(public_id)
            .execute(&mut *c)
            .await?;
        Ok(())
    }

    /// Ledger account that holds the funds of `app_id` (SPEC §6.3).
    async fn wallet_code(
        conn: &mut AnyConnection,
        app_id: Option<i64>,
    ) -> Result<String, WalletError> {
        let Some(id) = app_id else { return Ok(ledger::MAIN.into()) };
        // A connection uses its account's wallet (an account's `account_id` is itself);
        // `NULL` is Main.
        let account: Option<i64> = sqlx::query("SELECT account_id FROM apps WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .and_then(|r| r.get::<Option<i64>, _>(0));
        Ok(match account {
            Some(a) => ledger::app_wallet(a),
            None => ledger::MAIN.into(),
        })
    }

    // ------------------------------------------------------------------ queries

    pub async fn transaction(&self, public_id: &str) -> Result<Tx, WalletError> {
        let mut c = self.conn().await?;
        store::by_public_id(&mut c, public_id).await?.ok_or(WalletError::NotFound)
    }

    /// Finds latest outgoing attempt for exact BOLT11 invoice and owner without UI pagination.
    pub(crate) async fn outgoing_transaction_for_invoice(
        &self,
        invoice: &str,
        app_id: Option<i64>,
    ) -> Result<Option<Tx>, WalletError> {
        let owner = if app_id.is_some() { "app_id = $2" } else { "app_id IS NULL" };
        let sql = format!(
            "SELECT {} FROM transactions WHERE direction = 'outgoing' AND payment_type = 'bolt11' \
             AND LOWER(payment_request) = LOWER($1) AND {owner} ORDER BY id DESC LIMIT 1",
            store::TX_COLUMNS
        );
        let mut query = sqlx::query_as::<_, Tx>(&sql).bind(invoice);
        if let Some(app_id) = app_id {
            query = query.bind(app_id);
        }
        let mut c = self.conn().await?;
        Ok(query.fetch_optional(&mut *c).await?)
    }

    /// Lets LNURL use plain `http://` for localhost (tests and regtest only).
    pub fn allow_http_lnurl(&self) {
        *self.lnurl.write().unwrap_or_else(|e| e.into_inner()) =
            allod_lnurl::LnurlClient::new(true);
    }

    /// Sets how BIP-353 names are resolved (another DNS server, or fixed records in tests).
    pub fn set_bip353_resolver(&self, r: bip353::Bip353Resolver) {
        *self.bip353.write().unwrap_or_else(|e| e.into_inner()) = r;
    }

    /// Resolves `₿user@domain` / `user@domain` to its verified `bitcoin:` URI. `None`
    /// means "not a BIP-353 name": the caller falls back to LNURL.
    async fn resolve_bip353(
        &self,
        target: &str,
    ) -> Result<Option<(bip353::HumanName, bip321::Parsed)>, WalletError> {
        let Some(name) = bip353::parse_name(target) else {
            return Ok(None);
        };
        let resolver = self.bip353.read().unwrap_or_else(|e| e.into_inner()).clone();
        let uri = match resolver.resolve(&name).await {
            Ok(Some(uri)) => uri,
            Ok(None) if name.explicit => {
                return Err(WalletError::BadRequest(
                    bip353::Bip353Error::NotFound(name.address()).to_string(),
                ))
            }
            Ok(None) => return Ok(None),
            Err(e @ bip353::Bip353Error::Lookup(..)) if !name.explicit => {
                // DNS trouble: an LNURL address may still work.
                tracing::info!(error = %e, "BIP-353 lookup failed, trying LNURL");
                return Ok(None);
            }
            Err(e) => return Err(WalletError::BadRequest(e.to_string())),
        };
        let parsed = bip321::parse(&uri)?;
        match parsed.instruction {
            Instruction::Bolt11(_) | Instruction::Bolt12(_) => Ok(Some((name, parsed))),
            Instruction::Onchain { .. } => Err(WalletError::BadRequest(format!(
                "{} only takes on-chain payments; use on-chain send",
                name.address()
            ))),
            Instruction::Lnurl(_) => Err(WalletError::BadRequest(format!(
                "{} has no payment instruction Allod can use",
                name.address()
            ))),
        }
    }

    fn lnurl(&self) -> allod_lnurl::LnurlClient {
        self.lnurl.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Pays a Lightning address or LNURL: resolve, fetch an invoice for the amount (with
    /// the note as LUD-12 comment), check it, and pay it. The recipient's identifier and
    /// the comment are kept in the payment's metadata (NWC-06 `recipient_data`, `comment`).
    async fn pay_lnurl(
        &self,
        req: PayRequest,
        target: &str,
        zap: Option<&str>,
    ) -> Result<Tx, WalletError> {
        let amount = req.amount_msat.filter(|a| *a > 0).ok_or_else(|| {
            WalletError::BadRequest("enter an amount to pay a Lightning address".into())
        })?;
        let client = self.lnurl();
        let p = client.resolve(target).await.map_err(lnurl_error)?;
        let payout_note = req
            .prism_attempt
            .as_ref()
            .and_then(|a| a.note.fit(usize::try_from(p.comment_allowed).unwrap_or(usize::MAX)));
        let has_payout_note = payout_note.is_some();
        let mut comment = req.payer_note.clone().filter(|c| !c.is_empty()).or(payout_note);
        let invoice = match zap {
            Some(z) => client.zap_invoice(&p, amount, z).await,
            None => match client.invoice(&p, amount, comment.as_deref()).await {
                // Services count a comment's length differently (bytes, UTF-16 units): the
                // note of a payout must not be why it fails.
                Err(allod_lnurl::LnurlError::Service(e)) if has_payout_note => {
                    tracing::debug!(error = %e, "prism: asking for the invoice without a note");
                    comment = None;
                    client.invoice(&p, amount, None).await
                }
                r => r,
            },
        }
        .map_err(lnurl_error)?;
        let d = self.node.decode_invoice(&invoice).await.map_err(bad_input)?;
        let hash = d.description_hash.as_deref();
        match zap {
            Some(z) => p.check_zap_invoice(amount, z, d.amount_msat, hash),
            None => p.check_invoice(amount, d.amount_msat, hash),
        }
        .map_err(lnurl_error)?;
        let mut meta: serde_json::Map<String, serde_json::Value> =
            req.metadata.as_deref().and_then(|m| serde_json::from_str(m).ok()).unwrap_or_default();
        let identifier = p.identifier.clone().unwrap_or_else(|| p.target.clone());
        meta.entry("recipient_data")
            .or_insert_with(|| serde_json::json!({"identifier": identifier}));
        if let Some(c) = &comment {
            meta.entry("comment").or_insert_with(|| serde_json::json!(c));
        }
        let inner = PayRequest {
            payment: invoice.clone(),
            amount_msat: None,
            payer_note: None,
            metadata: Some(serde_json::Value::Object(meta).to_string()),
            ..req
        };
        self.pay_bolt11(&inner, &invoice, None).await
    }

    /// The pay parameters of a Lightning address or LNURL, e.g. whether it takes zaps.
    pub async fn lnurl_params(&self, target: &str) -> Result<allod_lnurl::PayParams, WalletError> {
        self.lnurl().resolve(target).await.map_err(lnurl_error)
    }

    /// What the Lightning backend supports.
    pub fn capabilities(&self) -> allod_ln::types::Capabilities {
        self.node.capabilities()
    }

    /// A transaction by its internal id.
    pub async fn transaction_by_id(&self, id: i64) -> Result<Tx, WalletError> {
        let mut c = self.conn().await?;
        store::by_id(&mut c, id).await?.ok_or(WalletError::NotFound)
    }

    /// Notifications ready to publish (SPEC §8.5).
    pub async fn outbox_due(&self, limit: i64) -> Result<Vec<outbox::Due>, WalletError> {
        let mut c = self.conn().await?;
        outbox::due(&mut c, now(), limit).await
    }

    pub async fn outbox_done(&self, d: &outbox::Due, sent: bool) -> Result<(), WalletError> {
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        if sent {
            outbox::mark_sent(&mut c, d.id).await
        } else {
            outbox::mark_failed(&mut c, d, now()).await
        }
    }

    /// NWC `list_transactions` (SPEC §8.4 #8, NWC-05): rows visible to the app (§9.3),
    /// newest first, with the total count before paging.
    pub async fn list_for_app(
        &self,
        app_id: i64,
        visibility: crate::apps::Visibility,
        q: &AppTxQuery,
    ) -> Result<(Vec<Tx>, i64), WalletError> {
        let mut conds = vec![crate::apps::visibility_clause(visibility, 1)];
        conds.push("created_at >= $2 AND created_at <= $3".into());
        if let Some(d) = &q.direction {
            if d != "incoming" && d != "outgoing" {
                return Err(WalletError::BadRequest("type must be incoming or outgoing".into()));
            }
            conds.push(format!("direction = '{d}'"));
        }
        if !q.unpaid {
            conds.push(
                "NOT (direction = 'incoming' AND state IN ('PENDING', 'EXPIRED', 'CANCELED'))"
                    .into(),
            );
        }
        let wh = conds.join(" AND ");
        let mut c = self.conn().await?;
        let total: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM transactions WHERE {wh}"))
                .bind(app_id)
                .bind(q.from)
                .bind(q.until)
                .fetch_one(&mut *c)
                .await?;
        let rows = sqlx::query_as::<_, Tx>(&format!(
            "SELECT {} FROM transactions WHERE {wh} ORDER BY created_at DESC, id DESC LIMIT $4 OFFSET $5",
            store::TX_COLUMNS
        ))
        .bind(app_id)
        .bind(q.from)
        .bind(q.until)
        .bind(q.limit)
        .bind(q.offset)
        .fetch_all(&mut *c)
        .await?;
        Ok((rows, total))
    }

    /// Rows visible to the app that match every `(column, value)` pair (at most 2, enough
    /// to detect `MULTIPLE_MATCHES` in NWC `lookup_payment`). Columns are fixed by callers.
    pub async fn find_for_app(
        &self,
        app_id: i64,
        visibility: crate::apps::Visibility,
        conds: &[(&str, String)],
    ) -> Result<Vec<Tx>, WalletError> {
        const ALLOWED: &[&str] =
            &["public_id", "payment_hash", "payment_request", "offer_id", "payment_type"];
        let mut wh = vec![crate::apps::visibility_clause(visibility, 1)];
        for (i, (col, _)) in conds.iter().enumerate() {
            if !ALLOWED.contains(col) {
                return Err(WalletError::Internal(format!("unexpected lookup column {col}")));
            }
            wh.push(format!("{col} = ${}", i + 2));
        }
        let sql = format!(
            "SELECT {} FROM transactions WHERE {} ORDER BY id DESC LIMIT 2",
            store::TX_COLUMNS,
            wh.join(" AND ")
        );
        let mut query = sqlx::query_as::<_, Tx>(&sql).bind(app_id);
        for (_, v) in conds {
            query = query.bind(v.clone());
        }
        let mut c = self.conn().await?;
        Ok(query.fetch_all(&mut *c).await?)
    }

    /// NWC `lookup_invoice` (SPEC §8.4 #7): the row with this payment hash or invoice
    /// that the app may see (§9.3). With several, prefer the app's own row, then the
    /// incoming one.
    pub async fn lookup_for_app(
        &self,
        app_id: i64,
        visibility: crate::apps::Visibility,
        payment_hash: Option<&str>,
        invoice: Option<&str>,
    ) -> Result<Tx, WalletError> {
        let (col, val) = match (payment_hash, invoice) {
            (Some(h), _) => ("payment_hash", h.to_ascii_lowercase()),
            (None, Some(i)) => ("payment_request", i.to_string()),
            (None, None) => {
                return Err(WalletError::BadRequest("payment_hash or invoice is required".into()))
            }
        };
        let mut c = self.conn().await?;
        let rows = sqlx::query_as::<_, Tx>(&format!(
            "SELECT {} FROM transactions WHERE {col} = $1 AND {} ORDER BY id DESC LIMIT 21",
            store::TX_COLUMNS,
            crate::apps::visibility_clause(visibility, 2)
        ))
        .bind(&val)
        .bind(app_id)
        .fetch_all(&mut *c)
        .await?;
        if rows.len() > 20 {
            return Err(WalletError::BadRequest(
                "several payments match; use transaction_id with lookup_payment".into(),
            ));
        }
        let owned = rows.iter().any(|t| t.app_id == Some(app_id));
        let visible: Vec<&Tx> =
            rows.iter().filter(|t| !owned || t.app_id == Some(app_id)).collect();
        let incoming = visible.iter().any(|t| t.direction == "incoming");
        let preferred: Vec<&&Tx> =
            visible.iter().filter(|t| !incoming || t.direction == "incoming").collect();
        let mut identities = std::collections::HashSet::new();
        for tx in &preferred {
            identities.insert((
                tx.app_id,
                tx.direction.as_str(),
                tx.payment_type.as_str(),
                tx.payment_request.as_deref(),
                tx.offer_id.as_deref(),
            ));
        }
        if identities.len() > 1 {
            return Err(WalletError::BadRequest(
                "several payments match; use transaction_id with lookup_payment".into(),
            ));
        }
        preferred.first().map(|tx| (**tx).clone()).ok_or(WalletError::NotFound)
    }

    pub async fn transactions(&self, f: &TxFilter) -> Result<(Vec<Tx>, i64), WalletError> {
        enum B {
            I(i64),
            S(String),
        }
        let mut conds: Vec<String> = Vec::new();
        let mut binds: Vec<B> = Vec::new();
        match &f.app_id {
            Some(None) => conds.push("app_id IS NULL".into()),
            // An account: every row of its connections and its own; a connection on
            // Main: its own rows.
            Some(Some(id)) => {
                binds.push(B::I(*id));
                conds.push(format!(
                    "app_id IN (SELECT id FROM apps WHERE id = ${n} OR account_id = ${n})",
                    n = binds.len()
                ));
            }
            None => {}
        }
        for (col, v) in
            [("direction", &f.direction), ("state", &f.state), ("payment_type", &f.payment_type)]
        {
            if let Some(v) = v {
                let v = if col == "state" { v.to_ascii_uppercase() } else { v.clone() };
                binds.push(B::S(v));
                conds.push(format!("{col} = ${}", binds.len()));
            }
        }
        if let Some(q) = f.query.as_ref().map(|q| q.trim()).filter(|q| !q.is_empty()) {
            binds.push(B::S(format!("%{}%", q.to_lowercase())));
            let like = binds.len();
            binds.push(B::S(q.to_lowercase()));
            conds.push(format!(
                "(LOWER(description) LIKE ${like} OR payment_hash = ${})",
                binds.len()
            ));
        }
        if !f.include_unpaid {
            conds.push("NOT (direction = 'incoming' AND state IN ('PENDING', 'EXPIRED', 'CANCELED') AND hold = FALSE)".into());
        }
        let wher =
            if conds.is_empty() { String::new() } else { format!("WHERE {}", conds.join(" AND ")) };
        let count_sql = format!("SELECT COUNT(*) FROM transactions {wher}");
        let list_sql = format!(
            "SELECT {} FROM transactions {wher} ORDER BY created_at DESC, id DESC LIMIT {} OFFSET {}",
            store::TX_COLUMNS,
            f.limit.clamp(1, 500),
            f.offset.max(0)
        );
        let mut c = self.conn().await?;
        let mut q = sqlx::query(&count_sql);
        for b in &binds {
            q = match b {
                B::I(v) => q.bind(*v),
                B::S(v) => q.bind(v.clone()),
            };
        }
        let total: i64 = q.fetch_one(&mut *c).await?.get(0);
        let mut q = sqlx::query_as::<_, Tx>(&list_sql);
        for b in &binds {
            q = match b {
                B::I(v) => q.bind(*v),
                B::S(v) => q.bind(v.clone()),
            };
        }
        Ok((q.fetch_all(&mut *c).await?, total))
    }

    pub async fn offers(&self, app_id: Option<Option<i64>>) -> Result<Vec<OfferRow>, WalletError> {
        let mut c = self.conn().await?;
        let rows = match app_id {
            None => {
                sqlx::query_as::<_, OfferRow>(&format!(
                    "SELECT {} FROM offers ORDER BY id DESC",
                    store::OFFER_COLUMNS
                ))
                .fetch_all(&mut *c)
                .await?
            }
            Some(None) => {
                sqlx::query_as::<_, OfferRow>(&format!(
                    "SELECT {} FROM offers WHERE app_id IS NULL ORDER BY id DESC",
                    store::OFFER_COLUMNS
                ))
                .fetch_all(&mut *c)
                .await?
            }
            Some(Some(id)) => {
                sqlx::query_as::<_, OfferRow>(&format!(
                    "SELECT {} FROM offers WHERE app_id = $1 ORDER BY id DESC",
                    store::OFFER_COLUMNS
                ))
                .bind(id)
                .fetch_all(&mut *c)
                .await?
            }
        };
        Ok(rows)
    }

    pub async fn set_offer_state(
        &self,
        offer_id: &str,
        state: &str,
    ) -> Result<OfferRow, WalletError> {
        if !["active", "disabled"].contains(&state) {
            return Err(WalletError::BadRequest("state must be active or disabled".into()));
        }
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        sqlx::query("UPDATE offers SET state = $1 WHERE offer_id = $2")
            .bind(state)
            .bind(offer_id)
            .execute(&mut *c)
            .await?;
        store::offer_by_id(&mut c, offer_id).await?.ok_or(WalletError::NotFound)
    }

    pub async fn allocation(&self) -> Result<Allocation, WalletError> {
        let mut c = self.conn().await?;
        Ok(Allocation {
            main_msat: ledger::balance(&mut c, ledger::MAIN).await?,
            accounts_total_msat: ledger::kind_total(&mut c, "wallet", Some(ledger::MAIN)).await?,
            pending_out_msat: ledger::balance(&mut c, ledger::PENDING_OUT).await?,
        })
    }

    pub async fn balance(&self, app_id: Option<i64>) -> Result<i64, WalletError> {
        let mut c = self.conn().await?;
        let code = Self::wallet_code(&mut c, app_id).await?;
        ledger::balance(&mut c, &code).await
    }

    /// Ledger invariant problems (empty = healthy).
    pub async fn ledger_check(&self) -> Result<Vec<String>, WalletError> {
        let mut c = self.conn().await?;
        ledger::check(&mut c).await
    }

    /// Payments since `since` (unix seconds), all accounts together. Transfers between
    /// own accounts (self payments) are left out: no money entered or left the node.
    pub async fn activity(&self, since: i64) -> Result<Activity, WalletError> {
        let rows = sqlx::query(
            "SELECT direction, state, COUNT(*) AS n, CAST(COALESCE(SUM(amount_msat), 0) AS BIGINT) AS msat, \
                    CAST(COALESCE(SUM(fee_msat), 0) AS BIGINT) AS fees \
             FROM transactions WHERE self_payment = FALSE AND COALESCE(settled_at, created_at) >= $1 \
             GROUP BY direction, state",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await?;
        let mut a = Activity { since, ..Default::default() };
        for r in &rows {
            let (direction, state): (String, String) = (r.get("direction"), r.get("state"));
            let (n, msat, fees): (i64, i64, i64) = (r.get("n"), r.get("msat"), r.get("fees"));
            match (direction.as_str(), state.as_str()) {
                ("incoming", "SETTLED") => a.received = Tally { count: n, msat, fee_msat: 0 },
                ("outgoing", "SETTLED") => a.sent = Tally { count: n, msat, fee_msat: fees },
                ("outgoing", "FAILED") => a.failed_sends += n,
                _ => {}
            }
        }
        Ok(a)
    }

    /// Hold invoices paid and waiting to be settled or cancelled.
    pub async fn held_invoices(&self) -> Result<HeldInvoices, WalletError> {
        let r = sqlx::query(
            "SELECT COUNT(*) AS n, CAST(COALESCE(SUM(amount_msat), 0) AS BIGINT) AS msat, \
                    MIN(settle_deadline) AS deadline \
             FROM transactions WHERE hold = TRUE AND state = 'ACCEPTED'",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(HeldInvoices {
            count: r.get("n"),
            msat: r.get("msat"),
            next_deadline: r.try_get::<Option<i64>, _>("deadline").ok().flatten(),
        })
    }

    pub async fn in_flight(&self) -> Result<InFlight, WalletError> {
        let r = sqlx::query(
            "SELECT CAST(COALESCE(SUM(CASE WHEN direction = 'incoming' THEN 1 ELSE 0 END), 0) AS BIGINT) AS held, \
                    CAST(COALESCE(SUM(CASE WHEN direction = 'outgoing' THEN 1 ELSE 0 END), 0) AS BIGINT) AS sending, \
                    MIN(CASE WHEN direction = 'incoming' THEN settle_deadline END) AS deadline \
             FROM transactions WHERE self_payment = FALSE AND payment_type <> 'onchain' AND ( \
                 (direction = 'outgoing' AND state = 'PENDING') \
                 OR (direction = 'incoming' AND hold = TRUE AND state IN ('ACCEPTED', 'CANCELING')))",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(InFlight {
            held: r.get("held"),
            next_deadline: r.try_get::<Option<i64>, _>("deadline").ok().flatten(),
            sending: r.get("sending"),
        })
    }

    pub async fn update_labels(
        &self,
        public_id: &str,
        labels: &[String],
    ) -> Result<Tx, WalletError> {
        let json =
            serde_json::to_string(labels).map_err(|e| WalletError::Internal(e.to_string()))?;
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        let n = sqlx::query(
            "UPDATE transactions SET labels = $1, updated_at = $2 WHERE public_id = $3",
        )
        .bind(json)
        .bind(now())
        .bind(public_id)
        .execute(&mut *c)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(WalletError::NotFound);
        }
        store::by_public_id(&mut c, public_id).await?.ok_or(WalletError::NotFound)
    }

    /// Preview for the Send screen.
    pub async fn decode(&self, payment: &str) -> Result<Decoded, WalletError> {
        let parsed = bip321::parse(payment)?;
        if let Instruction::Lnurl(target) = &parsed.instruction {
            if let Some((name, resolved)) = self.resolve_bip353(target).await? {
                let mut d = self.decode_parsed(resolved).await?;
                d.bip353 = Some(name.address());
                return Ok(d);
            }
        }
        self.decode_parsed(parsed).await
    }

    async fn decode_parsed(&self, parsed: bip321::Parsed) -> Result<Decoded, WalletError> {
        let network = self.network().await?;
        let mut c = self.conn().await?;
        Ok(match parsed.instruction {
            Instruction::Bolt11(inv) => {
                let d = self.node.decode_invoice(&inv).await.map_err(bad_input)?;
                let own: Option<i64> = sqlx::query("SELECT id FROM transactions WHERE direction = 'incoming' AND payment_request = $1")
                    .bind(&inv).fetch_optional(&mut *c).await?.map(|r| r.get(0));
                Decoded {
                    kind: "bolt11",
                    amount_msat: d.amount_msat.or(parsed.uri_amount_msat),
                    description: d.description,
                    payee: Some(d.destination),
                    expires_at: Some(i(d.timestamp + d.expiry_secs)),
                    is_expired: d.is_expired,
                    network_ok: network_matches(network, &d.network),
                    payment_hash: Some(d.payment_hash),
                    self_payment: own.is_some(),
                    address: None,
                    min_msat: None,
                    max_msat: None,
                    comment_allowed: None,
                    bip353: None,
                }
            }
            Instruction::Bolt12(offer) => {
                let d = self.node.decode_offer(&offer).await.map_err(bad_input)?;
                let own = store::offer_by_id(&mut c, &d.offer_id).await?.is_some();
                Decoded {
                    kind: "bolt12",
                    amount_msat: d.amount_msat.or(parsed.uri_amount_msat),
                    description: d.description,
                    payee: d.issuer,
                    expires_at: d.absolute_expiry.map(i),
                    is_expired: d.is_expired,
                    network_ok: d.chains.is_empty()
                        || d.chains.iter().any(|ch| network_matches(network, ch)),
                    payment_hash: None,
                    self_payment: own,
                    address: None,
                    min_msat: None,
                    max_msat: None,
                    comment_allowed: None,
                    bip353: None,
                }
            }
            Instruction::Onchain { address } => Decoded {
                kind: "onchain",
                amount_msat: parsed.uri_amount_msat,
                description: None,
                payee: None,
                expires_at: None,
                is_expired: false,
                network_ok: true,
                payment_hash: None,
                self_payment: false,
                address: Some(address),
                min_msat: None,
                max_msat: None,
                comment_allowed: None,
                bip353: None,
            },
            Instruction::Lnurl(target) => {
                drop(c);
                let p = self.lnurl().resolve(&target).await.map_err(lnurl_error)?;
                Decoded {
                    kind: "lnurl",
                    amount_msat: (p.min_sendable_msat == p.max_sendable_msat)
                        .then_some(p.min_sendable_msat),
                    description: p.description,
                    payee: p.identifier,
                    expires_at: None,
                    is_expired: false,
                    network_ok: true,
                    payment_hash: None,
                    self_payment: false,
                    address: None,
                    min_msat: Some(p.min_sendable_msat),
                    max_msat: Some(p.max_sendable_msat),
                    comment_allowed: Some(p.comment_allowed),
                    bip353: None,
                }
            }
        })
    }

    // ------------------------------------------------------------------ receive

    /// Expires and prunes old unpaid public-address invoices, then checks admission quotas.
    /// Caller serializes this check with its following `create_invoice` call.
    pub(crate) async fn admit_lnurl_invoice(&self, address_id: i64) -> Result<bool, WalletError> {
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        sqlx::query(
            "UPDATE transactions SET state = 'EXPIRED', updated_at = $1 \
             WHERE direction = 'incoming' AND payment_type = 'bolt11' AND hold = FALSE \
               AND ln_address_id IS NOT NULL AND state = 'PENDING' \
               AND expires_at IS NOT NULL AND expires_at <= $1",
        )
        .bind(t)
        .execute(&mut *dbtx)
        .await?;
        // These rows never moved money. Keep a long post-expiry grace and check every possible
        // local reference before removing history.
        sqlx::query(
            "DELETE FROM transactions WHERE direction = 'incoming' AND payment_type = 'bolt11' \
               AND hold = FALSE AND ln_address_id IS NOT NULL AND state = 'EXPIRED' \
               AND expires_at IS NOT NULL AND expires_at <= $1 \
               AND counterpart_tx_id IS NULL \
               AND NOT EXISTS (SELECT 1 FROM journal_entries j WHERE j.transaction_id = transactions.id) \
               AND NOT EXISTS (SELECT 1 FROM prism_payouts p WHERE p.incoming_tx_id = transactions.id) \
               AND NOT EXISTS (SELECT 1 FROM transactions c WHERE c.counterpart_tx_id = transactions.id)",
        )
        .bind(t - LNURL_PRUNE_GRACE_SECS)
        .execute(&mut *dbtx)
        .await?;
        let address_pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM transactions WHERE direction = 'incoming' \
             AND payment_type = 'bolt11' AND hold = FALSE AND state = 'PENDING' \
             AND ln_address_id = $1",
        )
        .bind(address_id)
        .fetch_one(&mut *dbtx)
        .await?;
        let global_pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM transactions WHERE direction = 'incoming' \
             AND payment_type = 'bolt11' AND hold = FALSE AND state = 'PENDING' \
             AND ln_address_id IS NOT NULL",
        )
        .fetch_one(&mut *dbtx)
        .await?;
        let address_retained: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM transactions WHERE direction = 'incoming' \
             AND payment_type = 'bolt11' AND hold = FALSE AND state IN ('PENDING', 'EXPIRED') \
             AND ln_address_id = $1",
        )
        .bind(address_id)
        .fetch_one(&mut *dbtx)
        .await?;
        let global_retained: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM transactions WHERE direction = 'incoming' \
             AND payment_type = 'bolt11' AND hold = FALSE AND state IN ('PENDING', 'EXPIRED') \
             AND ln_address_id IS NOT NULL",
        )
        .fetch_one(&mut *dbtx)
        .await?;
        dbtx.commit().await?;
        Ok(address_pending < LNURL_PENDING_PER_ADDRESS
            && global_pending < LNURL_PENDING_GLOBAL
            && address_retained < LNURL_RETAINED_PER_ADDRESS
            && global_retained < LNURL_RETAINED_GLOBAL)
    }

    /// Creates a BOLT11 invoice (SPEC §7.4).
    pub async fn create_invoice(&self, req: InvoiceRequest) -> Result<Tx, WalletError> {
        if req.amount_msat == Some(0) {
            return Err(WalletError::BadRequest("amount must be greater than 0".into()));
        }
        let expiry = req.expiry_secs.unwrap_or(86_400).clamp(60, 31_536_000);
        let plan = self.plan_receive(req.amount_msat, req.jit, req.max_lsp_fee_msat).await?;
        let desc = match &req.description_hash {
            Some(h) => InvoiceDescription::Hash(h.clone()),
            None => InvoiceDescription::Direct(req.description.clone()),
        };
        let (created, expiry) = match &plan {
            ReceivePlan::Jit { valid_until, .. } => {
                // LSPS2 (bLIP-52 §3) requires a JIT invoice to expire no later than the
                // selected `opening_fee_params.valid_until`, because the LSP stops honouring
                // the offer after it. ldk-node picks the cheapest offer, and LSPs publish that
                // one for about an hour (Megalith: exactly one hour), so a longer-lived invoice
                // could be handed out only to be failed by the LSP when it is finally paid.
                let mut expiry = expiry.min(JIT_MAX_EXPIRY_SECS);
                if let Some(until) = valid_until {
                    let left = until - JIT_OFFER_MARGIN_SECS - now();
                    expiry = expiry.min(u32::try_from(left.max(60)).unwrap_or(expiry));
                }
                let amount = req.amount_msat.unwrap_or_default();
                (self.node.bolt11_receive_jit(amount, desc, expiry).await?, expiry)
            }
            ReceivePlan::Channels { .. } => {
                (self.node.bolt11_receive(req.amount_msat, desc, expiry).await?, expiry)
            }
        };
        // ldk-node keeps the preimage of invoices it created (needed for self payments).
        let preimage = self
            .node
            .payment(&created.payment_hash)
            .await
            .ok()
            .flatten()
            .and_then(|p| p.kind.preimage().map(str::to_string));
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        let tx = store::insert(
            &mut c,
            &NewTx {
                app_id: req.app_id,
                via_app_id: req.via_app_id,
                ln_address_id: req.ln_address_id,
                direction: "incoming",
                payment_type: "bolt11",
                state: "PENDING",
                amount_msat: i(req.amount_msat.unwrap_or(0)),
                ln_payment_id: Some(created.payment_hash.clone()),
                payment_request: Some(created.invoice.to_ascii_lowercase()),
                payment_hash: Some(created.payment_hash),
                payment_secret: Some(created.payment_secret),
                preimage,
                description: req.description,
                description_hash: req.description_hash,
                metadata: req.metadata,
                expires_at: Some(t + i64::from(expiry)),
                jit: plan.is_jit(),
                ..Default::default()
            },
            t,
        )
        .await?;
        drop(c);
        self.notify(&tx);
        Ok(tx)
    }

    /// Creates a hold invoice for a caller-chosen payment hash (SPEC §7.5).
    pub async fn create_hold_invoice(
        &self,
        req: InvoiceRequest,
        payment_hash: &str,
    ) -> Result<Tx, WalletError> {
        let hash = payment_hash.trim().to_ascii_lowercase();
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(WalletError::BadRequest("payment_hash must be 32 bytes of hex".into()));
        }
        let amount = req
            .amount_msat
            .filter(|a| *a > 0)
            .ok_or_else(|| WalletError::BadRequest("hold invoices need an amount".into()))?;
        let cltv_delta = u16::try_from(req.min_cltv_expiry_delta.unwrap_or(0))
            .ok()
            .filter(|d| *d <= MAX_HOLD_CLTV_DELTA)
            .ok_or_else(|| {
                WalletError::BadRequest(format!(
                    "min_cltv_expiry_delta is limited to {MAX_HOLD_CLTV_DELTA} blocks"
                ))
            })?
            .max(MIN_HOLD_CLTV_DELTA);
        let expiry = req.expiry_secs.unwrap_or(86_400).clamp(60, 31_536_000);
        let desc = match &req.description_hash {
            Some(h) => InvoiceDescription::Hash(h.clone()),
            None => InvoiceDescription::Direct(req.description.clone()),
        };
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        let duplicate: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM transactions WHERE direction = 'incoming' AND payment_hash = $1 \
             AND state NOT IN ('FAILED', 'CANCELED') LIMIT 1",
        )
        .bind(&hash)
        .fetch_optional(&mut *c)
        .await?;
        if duplicate.is_some() {
            return Err(WalletError::BadRequest("payment_hash is already in use".into()));
        }
        drop(c);
        let created = self
            .node
            .bolt11_receive_for_hash(Some(amount), desc, expiry, &hash, cltv_delta)
            .await?;
        if !created.payment_hash.eq_ignore_ascii_case(&hash) {
            return Err(WalletError::Internal(
                "backend returned a hold invoice with the wrong payment hash".into(),
            ));
        }
        let mut c = self.conn().await?;
        let tx = store::insert(
            &mut c,
            &NewTx {
                app_id: req.app_id,
                direction: "incoming",
                payment_type: "bolt11",
                state: "PENDING",
                amount_msat: i(amount),
                ln_payment_id: Some(hash.clone()),
                payment_request: Some(created.invoice.to_ascii_lowercase()),
                payment_hash: Some(hash),
                payment_secret: Some(created.payment_secret),
                description: req.description,
                description_hash: req.description_hash,
                metadata: req.metadata,
                hold: true,
                expires_at: Some(t + i64::from(expiry)),
                ..Default::default()
            },
            t,
        )
        .await?;
        drop(c);
        self.notify(&tx);
        Ok(tx)
    }

    /// Creates a BOLT12 offer owned by `app_id` (SPEC §6.6.4).
    pub async fn create_offer(&self, mut req: OfferRequest) -> Result<OfferRow, WalletError> {
        if req.amount_msat == Some(0) {
            return Err(WalletError::BadRequest("amount must be greater than 0".into()));
        }
        // BOLT12 requires a description when the offer has an amount. The description is
        // optional for the user, so fall back to the node alias, or "Payment".
        if req.amount_msat.is_some() && req.description.trim().is_empty() {
            let alias = self.node.node_info().await.ok().and_then(|n| n.alias);
            req.description = alias
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| "Payment".into());
        }
        let t = now();
        let expiry_secs = match req.expires_at {
            Some(e) if e <= t => {
                return Err(WalletError::BadRequest("expires_at must be in the future".into()))
            }
            Some(e) => Some(u32::try_from(e - t).unwrap_or(u32::MAX)),
            None => None,
        };
        let created =
            self.node.bolt12_receive(&req.description, req.amount_msat, expiry_secs).await?;
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        sqlx::query(
            "INSERT INTO offers (offer_id, offer, app_id, amount_msat, description, single_use, metadata, \
             state, expires_at, created_at) VALUES ($1, $2, $3, $4, $5, FALSE, $6, 'active', $7, $8)",
        )
        .bind(&created.offer_id).bind(&created.offer).bind(req.app_id).bind(req.amount_msat.map(i))
        .bind(&req.description).bind(&req.metadata).bind(req.expires_at).bind(t)
        .execute(&mut *c).await?;
        store::offer_by_id(&mut c, &created.offer_id).await?.ok_or(WalletError::NotFound)
    }

    /// BIP-321 receive (SPEC §8.4.15): with an amount, a BOLT11 invoice and a fixed
    /// offer; without, a variable-amount offer. The invoice goes through a just-in-time
    /// channel when `req.jit` asks for one, or when the node's channels cannot take the
    /// amount; the offer does the same on its own (ldk-node opens one for an offer payment
    /// its channels cannot take, under its global fee limit). A node that cannot make an
    /// offer (no channels and no connected peer to name as its introduction node) still
    /// hands out the invoice alone.
    pub async fn receive(&self, req: InvoiceRequest) -> Result<(String, Option<Tx>), WalletError> {
        let offer_req = OfferRequest {
            app_id: req.app_id,
            amount_msat: req.amount_msat,
            description: req.description.clone(),
            metadata: req.metadata.clone(),
            ..Default::default()
        };
        match req.amount_msat {
            Some(_) => {
                let tx = self.create_invoice(req).await?;
                let inv = tx.payment_request.clone().unwrap_or_default();
                match self.create_offer(offer_req).await {
                    Ok(offer) => {
                        Ok((format!("bitcoin:?lightning={inv}&lno={}", offer.offer), Some(tx)))
                    }
                    Err(e @ (WalletError::Backend(_) | WalletError::Unsupported(_))) => {
                        tracing::warn!(error = %e, "receive: no offer, the invoice goes alone");
                        Ok((format!("bitcoin:?lightning={inv}"), Some(tx)))
                    }
                    Err(e) => Err(e),
                }
            }
            None => {
                let offer = self.create_offer(offer_req).await?;
                Ok((format!("bitcoin:?lno={}", offer.offer), None))
            }
        }
    }

    /// Settles an accepted hold invoice owned by `app_id` (SPEC §7.5, §6.6.1).
    pub async fn settle_hold(
        &self,
        app_id: Option<i64>,
        preimage: &str,
    ) -> Result<Tx, WalletError> {
        let pre = preimage.trim().to_ascii_lowercase();
        let bytes = hex::decode(&pre)
            .ok()
            .filter(|b| b.len() == 32)
            .ok_or_else(|| WalletError::BadRequest("preimage must be 32 bytes of hex".into()))?;
        let hash = sha256_hex(&bytes);
        let tx = self.owned_hold(app_id, &hash).await?;
        if tx.state != "ACCEPTED" {
            return Err(WalletError::BadRequest(format!(
                "hold invoice is {}, not ACCEPTED",
                tx.state
            )));
        }
        if tx.counterpart_tx_id.is_some() {
            return self.settle_internal_hold(&tx, &pre).await;
        }
        let ln_id = tx.ln_payment_id.clone().unwrap_or(hash);
        // ldk-node's `claim_for_id` only checks that the payment is known and that the
        // preimage matches. It returns Ok when there is nothing left to claim: HTLCs
        // failed back at the claim deadline (which leaves the node's record pending)
        // or by a concurrent cancel. So the hold is credited only with what the node
        // reports as received, never on the strength of the claim call.
        match self.node.payment(&ln_id).await? {
            Some(p) if p.status == LnStatus::Succeeded => {
                self.apply_inbound(&p).await?;
                return self.settled_hold(tx.id, &pre).await;
            }
            Some(p) if p.status == LnStatus::Pending => {}
            Some(_) => {
                self.hold_failed_by_node(tx.id).await?;
                return Err(WalletError::BadRequest(
                    "the node already failed this hold invoice's payment".into(),
                ));
            }
            None => {
                return Err(WalletError::PaymentFailed(
                    "the node has no payment for this hold invoice".into(),
                ));
            }
        }
        if let Some(deadline) = tx.settle_deadline {
            let height = i64::from(self.node.node_info().await?.summary.block_height);
            if height >= deadline {
                return Err(WalletError::BadRequest(
                    "hold invoice is past its settle deadline".into(),
                ));
            }
        }
        self.node.bolt11_claim_for_id(&ln_id, &pre).await?;
        let until = tokio::time::Instant::now() + self.cfg.sync_timeout;
        loop {
            if let Ok(Some(p)) = self.node.payment(&ln_id).await {
                match p.status {
                    LnStatus::Succeeded => {
                        self.apply_inbound(&p).await?;
                        break;
                    }
                    LnStatus::Failed => {
                        self.hold_failed_by_node(tx.id).await?;
                        break;
                    }
                    LnStatus::Pending => {}
                }
            }
            if tokio::time::Instant::now() >= until {
                break;
            }
            tokio::time::sleep(self.cfg.poll_interval).await;
        }
        self.settled_hold(tx.id, &pre).await
    }

    /// The result of settling an external hold: SETTLED once the node reported the
    /// payment received; still ACCEPTED while it has not (its `PaymentReceived` event
    /// or reconciliation credits it later), any other state when it was canceled.
    async fn settled_hold(&self, tx_id: i64, preimage: &str) -> Result<Tx, WalletError> {
        let out = {
            let _g = self.write_lock.lock().await;
            let mut c = self.conn().await?;
            sqlx::query(
                "UPDATE transactions SET preimage = COALESCE(preimage, $1) \
                 WHERE id = $2 AND state = 'SETTLED'",
            )
            .bind(preimage)
            .bind(tx_id)
            .execute(&mut *c)
            .await?;
            store::by_id(&mut c, tx_id).await?.ok_or(WalletError::NotFound)?
        };
        self.notify(&out);
        match out.state.as_str() {
            "SETTLED" => Ok(out),
            "ACCEPTED" => Err(WalletError::PaymentFailed(
                "the node has not confirmed receiving this payment yet; it is credited once it does"
                    .into(),
            )),
            other => Err(WalletError::BadRequest(format!("hold invoice is {other}"))),
        }
    }

    /// Cancels a hold invoice owned by `app_id`.
    pub async fn cancel_hold(
        &self,
        app_id: Option<i64>,
        payment_hash: &str,
    ) -> Result<Tx, WalletError> {
        let hash = payment_hash.trim().to_ascii_lowercase();
        let tx = self.owned_hold(app_id, &hash).await?;
        if !["PENDING", "ACCEPTED", "CANCELING"].contains(&tx.state.as_str()) {
            return Err(WalletError::BadRequest(format!("hold invoice is {}", tx.state)));
        }
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        if let Some(out_id) = tx.counterpart_tx_id {
            if store::transition(&mut dbtx, tx.id, &["PENDING", "ACCEPTED"], "CANCELED", t).await? {
                if let Some(out) = store::by_id(&mut dbtx, out_id).await? {
                    Self::release(&mut dbtx, &out, "canceled by recipient", t).await?;
                }
            }
        } else {
            // Persist intent before the RPC: a lost reply must not make the hold
            // look canceled while the node may still receive or settle it.
            store::transition(&mut dbtx, tx.id, &["PENDING", "ACCEPTED"], "CANCELING", t).await?;
        }
        let out = store::by_id(&mut dbtx, tx.id).await?.ok_or(WalletError::NotFound)?;
        dbtx.commit().await?;
        drop(_g);
        self.notify(&out);
        if out.state == "CANCELING" {
            self.retry_cancel_hold(&out).await
        } else {
            Ok(out)
        }
    }

    /// Complete an external cancellation only when the backend confirms failure.
    async fn retry_cancel_hold(&self, tx: &Tx) -> Result<Tx, WalletError> {
        let id = tx.ln_payment_id.as_deref().ok_or_else(|| {
            WalletError::Internal("external hold has no backend payment id".into())
        })?;
        match self.node.payment(id).await {
            Ok(Some(p)) if p.status == LnStatus::Succeeded => {
                self.apply_inbound(&p).await?;
            }
            Ok(Some(p)) if p.status == LnStatus::Failed => {
                self.hold_failed_by_node(tx.id).await?;
            }
            _ => {
                // An unpaid invoice has no backend payment yet. InvalidPaymentId,
                // transport errors, and timeouts all leave the outcome unknown.
                if self.node.bolt11_fail_for_id(id).await.is_ok() {
                    self.hold_failed_by_node(tx.id).await?;
                }
            }
        }
        let mut c = self.conn().await?;
        store::by_id(&mut c, tx.id).await?.ok_or(WalletError::NotFound)
    }

    async fn owned_hold(&self, app_id: Option<i64>, hash: &str) -> Result<Tx, WalletError> {
        let mut c = self.conn().await?;
        let owner = if app_id.is_some() { "app_id = $2" } else { "app_id IS NULL" };
        let sql = format!(
            "SELECT {} FROM transactions WHERE direction = 'incoming' AND hold = TRUE \
             AND payment_hash = $1 AND {owner} ORDER BY id DESC LIMIT 2",
            store::TX_COLUMNS
        );
        let mut query = sqlx::query_as::<_, Tx>(&sql).bind(hash);
        if let Some(app_id) = app_id {
            query = query.bind(app_id);
        }
        let mut rows = query.fetch_all(&mut *c).await?;
        match rows.len() {
            0 => Err(WalletError::NotFound),
            1 => Ok(rows.remove(0)),
            _ => Err(WalletError::Internal("ambiguous owned hold invoice payment hash".into())),
        }
    }

    // ------------------------------------------------------------------ pay

    /// Pays a BOLT11 invoice, BOLT12 offer or BIP-321 URI (SPEC §7.2–7.3).
    pub async fn pay(&self, req: PayRequest) -> Result<Tx, WalletError> {
        if let Some(prism) = &req.prism_attempt {
            let mut c = self.conn().await?;
            let valid: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM prism_payouts WHERE id = $1 AND attempts = $2 \
                 AND state = 'PAYING' AND destination = $3",
            )
            .bind(prism.payout_id)
            .bind(prism.attempt)
            .bind(&req.payment)
            .fetch_optional(&mut *c)
            .await?;
            if valid.is_none() {
                return Err(WalletError::BadRequest("invalid prism payout attempt".into()));
            }
        }
        let parsed = bip321::parse(&req.payment)?;
        if let Instruction::Lnurl(target) = &parsed.instruction {
            // `user@domain`: a BIP-353 name when it has a signed record, else LNURL.
            return match self.resolve_bip353(target).await? {
                Some((name, resolved)) => {
                    let mut meta: serde_json::Map<String, serde_json::Value> = req
                        .metadata
                        .as_deref()
                        .and_then(|m| serde_json::from_str(m).ok())
                        .unwrap_or_default();
                    meta.entry("recipient_data").or_insert_with(
                        || serde_json::json!({"identifier": name.address(), "bip353": true}),
                    );
                    let req = PayRequest {
                        metadata: Some(serde_json::Value::Object(meta).to_string()),
                        ..req
                    };
                    self.pay_parsed(req, resolved).await
                }
                None => {
                    let target = target.clone();
                    self.pay_lnurl(req, &target, None).await
                }
            };
        }
        self.pay_parsed(req, parsed).await
    }

    async fn pay_parsed(&self, req: PayRequest, parsed: bip321::Parsed) -> Result<Tx, WalletError> {
        match parsed.instruction {
            Instruction::Bolt11(inv) => self.pay_bolt11(&req, &inv, parsed.uri_amount_msat).await,
            // A node without BOLT12 pays the URI's BOLT11 invoice, if it has one.
            Instruction::Bolt12(_) if !self.node.capabilities().bolt12 => {
                match parsed.bolt11_fallback {
                    Some(inv) => self.pay_bolt11(&req, &inv, parsed.uri_amount_msat).await,
                    None => {
                        Err(WalletError::Unsupported("this node cannot pay BOLT12 offers".into()))
                    }
                }
            }
            Instruction::Bolt12(offer) => {
                self.pay_bolt12(&req, &offer, parsed.uri_amount_msat).await
            }
            Instruction::Lnurl(target) => self.pay_lnurl(req, &target, None).await,
            Instruction::Onchain { .. } => Err(WalletError::BadRequest(
                "this is an on-chain address; use on-chain send".into(),
            )),
        }
    }

    async fn pay_bolt11(
        &self,
        req: &PayRequest,
        inv: &str,
        uri_amount: Option<u64>,
    ) -> Result<Tx, WalletError> {
        if req.payer_note.as_deref().is_some_and(|n| !n.is_empty()) {
            return Err(WalletError::BadRequest("payer notes need a BOLT12 offer".into()));
        }
        let d = self.node.decode_invoice(inv).await.map_err(bad_input)?;
        let network = self.network().await?;
        if !network_matches(network, &d.network) {
            return Err(WalletError::WrongNetwork(network.to_string()));
        }
        if d.is_expired {
            return Err(WalletError::Expired);
        }
        let amount = resolve_amount(d.amount_msat, req.amount_msat, uri_amount)?;

        // Self payment: the invoice was created by this node (SPEC §6.7).
        {
            let mut c = self.conn().await?;
            let own = sqlx::query_as::<_, Tx>(&format!(
                "SELECT {} FROM transactions WHERE direction = 'incoming' AND payment_request = $1 ORDER BY id DESC LIMIT 2",
                store::TX_COLUMNS
            ))
            .bind(inv)
            .fetch_all(&mut *c)
            .await?;
            if own.len() > 1 {
                return Err(WalletError::Internal(
                    "ambiguous self-payment invoice identity".into(),
                ));
            }
            if let Some(incoming) = own.into_iter().next() {
                drop(c);
                return self.self_pay_bolt11(req, incoming, amount).await;
            }
        }

        // A BOLT11 retry reuses its payment hash, and so may a different invoice: the
        // backend keys payments by hash and keeps one record per hash, which the next
        // send overwrites. Attempts are therefore counted per hash, whatever the
        // invoice, and the backend record of the previous one is snapshotted so its
        // stale FAILED record/event cannot release this attempt's reserve (SPEC §7.2).
        let previous = {
            let mut c = self.conn().await?;
            sqlx::query_as::<_, Tx>(&format!(
                "SELECT {} FROM transactions WHERE direction = 'outgoing' AND payment_type = 'bolt11' \
                 AND self_payment = FALSE AND payment_hash = $1 ORDER BY attempt_number DESC, id DESC LIMIT 1",
                store::TX_COLUMNS
            ))
            .bind(&d.payment_hash)
            .fetch_optional(&mut *c)
            .await?
        };
        let (attempt_number, attempt_baseline_updated_at) = match previous.as_ref() {
            Some(old) if old.state == "FAILED" => match self.node.payment(&d.payment_hash).await? {
                Some(p) if p.status == LnStatus::Succeeded => {
                    // The hash was paid, possibly through another invoice: book it on
                    // the row whose secret it carries.
                    self.apply_outgoing_success(&p, None, None).await?;
                    return Err(WalletError::AlreadyPaid);
                }
                Some(p) if p.status == LnStatus::Pending => return Err(WalletError::InProgress),
                Some(p) => (
                    old.attempt_number + 1,
                    Some(i64::try_from(p.updated_at).map_err(|_| {
                        WalletError::Internal("backend payment timestamp is out of range".into())
                    })?),
                ),
                None => {
                    return Err(WalletError::PaymentFailed(
                        "cannot safely retry: previous backend attempt is unavailable".into(),
                    ));
                }
            },
            Some(old) => (old.attempt_number + 1, None),
            None => (1, None),
        };

        let reserve = fee_reserve_msat(amount, req.max_fee_msat);
        let amount_msat = msat(amount)?;
        let fee_reserve = msat(reserve)?;
        let max_fee = req.max_fee_msat.map(msat).transpose()?;
        let tx = self
            .reserve(
                req,
                NewTx {
                    public_id: req.transaction_id.clone(),
                    app_id: req.app_id,
                    direction: "outgoing",
                    payment_type: "bolt11",
                    state: "PENDING",
                    amount_msat,
                    fee_reserve_msat: fee_reserve,
                    max_fee_msat: max_fee,
                    ln_payment_id: Some(d.payment_hash.clone()),
                    payment_request: Some(inv.to_string()),
                    payment_hash: Some(d.payment_hash.clone()),
                    payment_secret: Some(d.payment_secret.clone()),
                    description: d.description.clone().unwrap_or_default(),
                    description_hash: d.description_hash.clone(),
                    metadata: req.metadata.clone(),
                    expires_at: Some(i(d.timestamp + d.expiry_secs)),
                    attempt_number,
                    attempt_baseline_updated_at,
                    attempt_state: "prepared",
                    ..Default::default()
                },
                Some(inv),
            )
            .await?;

        let send_amount = if d.amount_msat.unwrap_or(0) == 0 { Some(amount) } else { None };
        let send_result = self.node.bolt11_send(inv, send_amount, Some(reserve)).await;
        match send_result {
            Ok(_) => self.mark_attempt_state(tx.id, "submitted").await?,
            Err(
                e @ (BackendError::InvalidRequest(_)
                | BackendError::Lightning(_)
                | BackendError::Permission(_)),
            ) => {
                self.fail_outgoing(tx.id, &e.to_string()).await?;
                return Err(WalletError::PaymentFailed(e.to_string()));
            }
            // Outcome unknown: keep PENDING for the reconciler (payment id = hash).
            Err(e) => {
                self.mark_attempt_state(tx.id, "ambiguous").await?;
                tracing::warn!(error = %e, "bolt11 send outcome unknown; reconciler will resolve it")
            }
        }
        self.wait(tx.id, &d.payment_hash).await
    }

    async fn mark_attempt_state(&self, tx_id: i64, state: &str) -> Result<(), WalletError> {
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        sqlx::query(
            "UPDATE transactions SET attempt_state = $1, \
             attempt_submitted_at = CASE WHEN $1 = 'submitted' THEN $2 ELSE NULL END, \
             updated_at = $2 WHERE id = $3 AND state = 'PENDING' AND attempt_state = 'prepared'",
        )
        .bind(state)
        .bind(now())
        .bind(tx_id)
        .execute(&mut *c)
        .await?;
        Ok(())
    }

    /// Events for retries share one payment hash and carry no attempt generation. A newer
    /// backend timestamp proves provenance; equal-second events remain untrusted.
    fn event_failure_matches_attempt(tx: &Tx, payment: &LnPayment) -> bool {
        tx.payment_type != "bolt11"
            || (tx.attempt_state == "submitted"
                && (tx.attempt_number == 1 || Self::failure_is_newer_than_baseline(tx, payment)))
            || (["ambiguous", "review"].contains(&tx.attempt_state.as_str())
                && Self::failure_is_newer_than_baseline(tx, payment))
    }

    /// A successful send RPC establishes current generation. Polls performed afterwards
    /// may trust FAILED even when backend timestamp has only one-second resolution.
    fn polled_failure_matches_attempt(tx: &Tx, payment: &LnPayment) -> bool {
        tx.payment_type != "bolt11"
            || tx.attempt_state == "submitted"
            || (tx.attempt_state == "ambiguous"
                && Self::failure_is_newer_than_baseline(tx, payment))
            || (tx.attempt_state == "review" && Self::failure_is_newer_than_baseline(tx, payment))
            || (tx.attempt_state == "legacy"
                && tx.attempt_submitted_at.is_some()
                && Self::failure_is_newer_than_baseline(tx, payment))
    }

    fn failure_is_newer_than_baseline(tx: &Tx, payment: &LnPayment) -> bool {
        tx.attempt_baseline_updated_at.is_none_or(|baseline| payment.updated_at > baseline as u64)
    }

    async fn flag_ambiguous_bolt11(&self, tx: &Tx, t: i64) -> Result<(), WalletError> {
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        let changed = sqlx::query(
            "UPDATE transactions SET attempt_state = 'review', \
             failure_reason = 'send outcome ambiguous; owner review required', updated_at = $1 \
             WHERE id = $2 AND state = 'PENDING' AND attempt_state = 'ambiguous'",
        )
        .bind(t)
        .bind(tx.id)
        .execute(&mut *dbtx)
        .await?
        .rows_affected()
            == 1;
        if changed {
            let data = serde_json::json!({
                "severity": "warning",
                "public_id": tx.public_id,
                "attempt": tx.attempt_number,
            })
            .to_string();
            sqlx::query("INSERT INTO audit_log (kind, app_id, data, created_at) VALUES ('bolt11_attempt_ambiguous', $1, $2, $3)")
                .bind(tx.app_id).bind(data).bind(t).execute(&mut *dbtx).await?;
        }
        let current = store::by_id(&mut dbtx, tx.id).await?;
        dbtx.commit().await?;
        if let Some(current) = current {
            self.notify(&current);
        }
        Ok(())
    }

    /// Owner-confirmed release for a bounded ambiguous BOLT11 attempt. Backend must still
    /// report FAILED; success or pending evidence always wins.
    pub async fn resolve_ambiguous_bolt11_failure(
        &self,
        public_id: &str,
    ) -> Result<Tx, WalletError> {
        let tx = self.transaction(public_id).await?;
        if tx.direction != "outgoing"
            || tx.payment_type != "bolt11"
            || tx.state != "PENDING"
            || tx.attempt_state != "review"
        {
            return Err(WalletError::BadRequest(
                "payment is not awaiting ambiguous-attempt review".into(),
            ));
        }
        let id = tx.ln_payment_id.as_deref().ok_or_else(|| {
            WalletError::Internal("ambiguous BOLT11 payment has no backend id".into())
        })?;
        match self.node.payment(id).await? {
            Some(payment) if payment.status == LnStatus::Succeeded => {
                self.apply_outgoing_success(&payment, None, Some(tx.id)).await?;
                return Err(WalletError::AlreadyPaid);
            }
            Some(payment) if payment.status == LnStatus::Failed => {}
            Some(_) => return Err(WalletError::InProgress),
            None => {
                return Err(WalletError::PaymentFailed(
                    "backend does not confirm this payment failed".into(),
                ));
            }
        }
        self.fail_outgoing(tx.id, "owner resolved ambiguous failed attempt").await?;
        self.transaction(public_id).await
    }

    async fn pay_bolt12(
        &self,
        req: &PayRequest,
        offer: &str,
        uri_amount: Option<u64>,
    ) -> Result<Tx, WalletError> {
        let d = self.node.decode_offer(offer).await.map_err(bad_input)?;
        if d.is_expired {
            return Err(WalletError::Expired);
        }
        if d.currency.is_some() {
            return Err(WalletError::Unsupported("offers priced in fiat are not supported".into()));
        }
        let network = self.network().await?;
        if !d.chains.is_empty() && !d.chains.iter().any(|c| network_matches(network, c)) {
            return Err(WalletError::WrongNetwork(network.to_string()));
        }
        let amount = resolve_amount(d.amount_msat, req.amount_msat, uri_amount)?;
        let payer_note = req.payer_note.clone().filter(|n| !n.is_empty()).or_else(|| {
            req.prism_attempt.as_ref().and_then(|a| a.note.fit(payout::NOTE_MAX_CHARS))
        });
        {
            let mut c = self.conn().await?;
            if let Some(own) = store::offer_by_id(&mut c, &d.offer_id).await? {
                drop(c);
                return self.self_pay_bolt12(req, own, amount, payer_note).await;
            }
        }
        let reserve = fee_reserve_msat(amount, req.max_fee_msat);
        let amount_msat = msat(amount)?;
        let fee_reserve = msat(reserve)?;
        let max_fee = req.max_fee_msat.map(msat).transpose()?;
        let tx = self
            .reserve(
                req,
                NewTx {
                    app_id: req.app_id,
                    direction: "outgoing",
                    payment_type: "bolt12",
                    state: "PENDING",
                    amount_msat,
                    fee_reserve_msat: fee_reserve,
                    max_fee_msat: max_fee,
                    offer_id: Some(d.offer_id.clone()),
                    offer: Some(offer.to_string()),
                    payer_note: payer_note.clone(),
                    description: d.description.clone().unwrap_or_default(),
                    metadata: req.metadata.clone(),
                    ..Default::default()
                },
                None,
            )
            .await?;
        let send_amount = if d.amount_msat.is_none() { Some(amount) } else { None };
        let payment_id = match self
            .node
            .bolt12_send(offer, send_amount, payer_note, Some(reserve))
            .await
        {
            Ok(id) => id,
            Err(
                e @ (BackendError::InvalidRequest(_)
                | BackendError::Lightning(_)
                | BackendError::Permission(_)),
            ) => {
                self.fail_outgoing(tx.id, &e.to_string()).await?;
                return Err(WalletError::PaymentFailed(e.to_string()));
            }
            Err(e) => {
                tracing::warn!(error = %e, "bolt12 send outcome unknown; reconciler will resolve it");
                return self.transaction(&tx.public_id).await;
            }
        };
        {
            let _g = self.write_lock.lock().await;
            let mut c = self.conn().await?;
            sqlx::query("UPDATE transactions SET ln_payment_id = $1 WHERE id = $2")
                .bind(&payment_id)
                .bind(tx.id)
                .execute(&mut *c)
                .await?;
        }
        self.wait(tx.id, &payment_id).await
    }

    /// Validation and the PENDING insert under the write lock (SPEC §7.1).
    async fn reserve(
        &self,
        req: &PayRequest,
        new: NewTx,
        invoice: Option<&str>,
    ) -> Result<Tx, WalletError> {
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        if let Some(inv) = invoice {
            // One outgoing BOLT11 payment per payment hash at a time, whatever the
            // invoice: two invoices can share a hash, the backend keeps one record per
            // hash, and a failure event of the earlier payment would otherwise be
            // taken for the later one, releasing a reserve still in flight.
            let live: Option<String> = sqlx::query(
                "SELECT state FROM transactions WHERE direction = 'outgoing' AND payment_type = 'bolt11' \
                 AND (payment_request = $1 OR payment_hash = $2) AND state IN ('PENDING', 'SETTLED') \
                 ORDER BY CASE WHEN state = 'SETTLED' THEN 0 ELSE 1 END LIMIT 1",
            )
            .bind(inv)
            .bind(new.payment_hash.as_deref())
            .fetch_optional(&mut *dbtx)
            .await?
            .map(|r| r.get(0));
            match live.as_deref() {
                Some("SETTLED") => return Err(WalletError::AlreadyPaid),
                Some(_) => return Err(WalletError::InProgress),
                None => {}
            }
        }
        let code = Self::wallet_code(&mut dbtx, req.app_id).await?;
        let amount = new.amount_msat;
        let reserve = new.fee_reserve_msat;
        if amount <= 0 {
            return Err(WalletError::BadRequest("amount must be greater than 0".into()));
        }
        if reserve < 0 {
            return Err(WalletError::BadRequest("fee reserve must not be negative".into()));
        }
        let total = amount.checked_add(reserve).ok_or_else(|| {
            WalletError::BadRequest("amount plus fee reserve is too large".into())
        })?;
        budget::check(&mut dbtx, req.app_id, total, now(), self.postgres()).await?;
        if ledger::balance_locked(&mut dbtx, &code, self.postgres()).await? < total {
            return Err(WalletError::InsufficientBalance);
        }
        let tx = store::insert(&mut dbtx, &new, t).await?;
        self.bind_prism_payout(&mut dbtx, req, &tx).await?;
        ledger::post(
            &mut dbtx,
            "payment_reserve",
            Some(tx.id),
            "payment started",
            &[(&code, -total), (ledger::PENDING_OUT, total)],
            t,
        )
        .await?;
        dbtx.commit().await?;
        self.notify(&tx);
        Ok(tx)
    }

    async fn bind_prism_payout(
        &self,
        dbtx: &mut sqlx::Transaction<'_, sqlx::Any>,
        req: &PayRequest,
        tx: &Tx,
    ) -> Result<(), WalletError> {
        let Some(prism) = &req.prism_attempt else {
            return Ok(());
        };
        let linked = sqlx::query(
            "UPDATE prism_payouts SET out_tx_id = $1 WHERE id = $2 AND state = 'PAYING' \
             AND out_tx_id IS NULL AND attempts = $5 AND amount_msat = $3 \
             AND EXISTS (SELECT 1 FROM ln_addresses a WHERE a.id = prism_payouts.address_id \
             AND (a.app_id = $4 OR (a.app_id IS NULL AND $4 IS NULL)))",
        )
        .bind(tx.id)
        .bind(prism.payout_id)
        .bind(tx.amount_msat)
        .bind(req.app_id)
        .bind(prism.attempt)
        .execute(&mut **dbtx)
        .await?;
        if linked.rows_affected() != 1 {
            return Err(WalletError::BadRequest("invalid prism payout reservation".into()));
        }
        Ok(())
    }

    /// Waits for a terminal state, polling the backend; events may settle it first.
    async fn wait(&self, tx_id: i64, ln_id: &str) -> Result<Tx, WalletError> {
        let deadline = tokio::time::Instant::now() + self.cfg.sync_timeout;
        // When polling sees a failure first, the `PaymentFailed` event (which carries the
        // reason, e.g. `RouteNotFound`) gets a short grace period to record it.
        let mut failed_since: Option<tokio::time::Instant> = None;
        loop {
            let current = {
                let mut c = self.conn().await?;
                store::by_id(&mut c, tx_id).await?
            }
            .ok_or(WalletError::NotFound)?;
            if current.state != "PENDING" {
                return Ok(current);
            }
            if let Ok(Some(p)) = self.node.payment(ln_id).await {
                match p.status {
                    LnStatus::Succeeded => {
                        self.apply_outgoing_success(&p, None, Some(tx_id)).await?;
                    }
                    LnStatus::Failed if Self::polled_failure_matches_attempt(&current, &p) => {
                        let since = *failed_since.get_or_insert_with(tokio::time::Instant::now);
                        let early = self
                            .early_failures
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(ln_id);
                        if let Some(reason) = early {
                            self.fail_outgoing(tx_id, &reason).await?;
                        } else if since.elapsed() >= Duration::from_secs(1) {
                            self.fail_outgoing(tx_id, "payment failed").await?;
                        }
                    }
                    LnStatus::Failed | LnStatus::Pending => {}
                }
            }
            if tokio::time::Instant::now() >= deadline {
                if failed_since.is_some() {
                    self.fail_outgoing(tx_id, "payment failed").await?;
                }
                return {
                    let mut c = self.conn().await?;
                    store::by_id(&mut c, tx_id).await?
                }
                .ok_or(WalletError::NotFound);
            }
            tokio::time::sleep(self.cfg.poll_interval).await;
        }
    }

    /// Marks an outgoing payment failed and releases its reserve (idempotent).
    async fn fail_outgoing(&self, tx_id: i64, reason: &str) -> Result<(), WalletError> {
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        let Some(tx) = store::by_id(&mut dbtx, tx_id).await? else { return Ok(()) };
        Self::release(&mut dbtx, &tx, reason, t).await?;
        let out = store::by_id(&mut dbtx, tx_id).await?;
        dbtx.commit().await?;
        if let Some(out) = out {
            self.notify(&out);
        }
        Ok(())
    }

    /// Net loss booked to Main by node-balance reconciles since `tx_id`'s reserve was
    /// released, minus what earlier repairs already gave back (never negative). A gain in
    /// the same window lowers it; the next reconcile settles whatever remains.
    async fn reconcile_loss_since_release(
        conn: &mut AnyConnection,
        tx_id: i64,
    ) -> Result<i64, WalletError> {
        let Some(release_entry): Option<i64> = sqlx::query_scalar(
            "SELECT id FROM journal_entries WHERE transaction_id = $1 AND kind = 'payment_release'",
        )
        .bind(tx_id)
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(0);
        };
        let net: i64 = sqlx::query_scalar(
            "SELECT CAST(COALESCE(SUM(p.amount_msat), 0) AS BIGINT) FROM postings p \
             JOIN journal_entries e ON e.id = p.entry_id \
             JOIN ledger_accounts a ON a.id = p.account_id \
             WHERE a.code = $1 AND e.kind IN ('reconcile', $2) AND e.id > $3",
        )
        .bind(ledger::MAIN)
        .bind(RECONCILE_OFFSET)
        .bind(release_entry)
        .fetch_one(&mut *conn)
        .await?;
        Ok((-net).max(0))
    }

    async fn release(
        conn: &mut AnyConnection,
        tx: &Tx,
        reason: &str,
        t: i64,
    ) -> Result<(), WalletError> {
        if store::transition(conn, tx.id, &["PENDING"], "FAILED", t).await? {
            sqlx::query(
                "UPDATE transactions SET failure_reason = $1, fee_reserve_msat = 0 WHERE id = $2",
            )
            .bind(reason)
            .bind(tx.id)
            .execute(&mut *conn)
            .await?;
            let code = Self::wallet_code(conn, tx.app_id).await?;
            let total = tx.amount_msat.checked_add(tx.fee_reserve_msat).ok_or_else(|| {
                WalletError::Internal("amount plus fee reserve overflowed".into())
            })?;
            ledger::post(
                conn,
                "payment_release",
                Some(tx.id),
                reason,
                &[(ledger::PENDING_OUT, -total), (&code, total)],
                t,
            )
            .await?;
        }
        Ok(())
    }

    async fn outgoing_candidates(&self, payment: &LnPayment) -> Result<Vec<Tx>, WalletError> {
        let mut c = self.conn().await?;
        match &payment.kind {
            LnPaymentKind::Bolt11 { payment_hash, payment_secret, .. } => {
                store::outgoing_bolt11_candidates(&mut c, payment_hash, payment_secret.as_deref())
                    .await
            }
            LnPaymentKind::Bolt12Offer { .. } => store::outgoing_by_id(&mut c, &payment.id).await,
            _ => Ok(Vec::new()),
        }
    }

    fn latest_attempt(mut rows: Vec<Tx>, payment: &LnPayment) -> Result<Option<Tx>, WalletError> {
        let identities: std::collections::HashSet<_> = rows
            .iter()
            .map(|tx| {
                (
                    tx.direction.as_str(),
                    tx.payment_type.as_str(),
                    tx.payment_request.as_deref(),
                    tx.offer_id.as_deref(),
                )
            })
            .collect();
        if identities.len() > 1 {
            return Err(WalletError::Internal(format!(
                "ambiguous outgoing payment identity for backend payment {}",
                payment.id
            )));
        }
        let Some(latest) = rows.iter().map(|tx| tx.attempt_number).max() else {
            return Ok(None);
        };
        rows.retain(|tx| tx.attempt_number == latest);
        match rows.len() {
            0 => Ok(None),
            1 => Ok(rows.pop()),
            _ => Err(WalletError::Internal(format!(
                "ambiguous outgoing payment identity for backend payment {}",
                payment.id
            ))),
        }
    }

    async fn outgoing_success_candidate(
        &self,
        payment: &LnPayment,
        expected_tx_id: Option<i64>,
    ) -> Result<Option<Tx>, WalletError> {
        if let Some(id) = expected_tx_id {
            let mut c = self.conn().await?;
            let tx = store::by_id(&mut c, id).await?.ok_or(WalletError::NotFound)?;
            let identity_matches = match (&tx, &payment.kind) {
                (
                    Tx { direction, payment_type, self_payment, .. },
                    LnPaymentKind::Bolt11 { payment_hash, payment_secret, .. },
                ) if direction == "outgoing" && payment_type == "bolt11" && !self_payment => {
                    tx.payment_hash.as_deref() == Some(payment_hash.as_str())
                        && match (tx.payment_secret.as_deref(), payment_secret.as_deref()) {
                            (Some(stored), Some(reported)) => stored == reported,
                            _ => true,
                        }
                }
                (
                    Tx { direction, payment_type, self_payment, .. },
                    LnPaymentKind::Bolt12Offer { .. },
                ) if direction == "outgoing" && payment_type == "bolt12" && !self_payment => {
                    tx.ln_payment_id.as_deref() == Some(payment.id.as_str())
                }
                _ => false,
            };
            if !identity_matches {
                return Err(WalletError::Internal(
                    "backend payment does not match the selected outgoing transaction".into(),
                ));
            }
            return Ok(Some(tx));
        }
        let rows = self.outgoing_candidates(payment).await?;
        Self::latest_attempt(rows, payment)
    }

    async fn outgoing_failure_candidate(
        &self,
        payment: &LnPayment,
    ) -> Result<Option<Tx>, WalletError> {
        let rows = self
            .outgoing_candidates(payment)
            .await?
            .into_iter()
            .filter(|tx| tx.state == "PENDING" && Self::event_failure_matches_attempt(tx, payment))
            .collect();
        Self::latest_attempt(rows, payment)
    }

    /// Settles an outgoing payment from a backend record (idempotent).
    async fn apply_outgoing_success(
        &self,
        p: &LnPayment,
        bolt12_invoice: Option<String>,
        expected_tx_id: Option<i64>,
    ) -> Result<(), WalletError> {
        let Some(tx) = self.outgoing_success_candidate(p, expected_tx_id).await? else {
            return Ok(());
        };
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        let Some(tx) = store::by_id(&mut dbtx, tx.id).await? else {
            return Ok(());
        };
        let repairing_release = tx.state == "FAILED";
        if tx.state == "PENDING" && p.fee_msat.is_some_and(|fee| i(fee) > tx.fee_reserve_msat) {
            let fee = p.fee_msat.unwrap_or_default();
            let data = serde_json::json!({
                "public_id": tx.public_id,
                "fee_msat": fee,
                "fee_reserve_msat": tx.fee_reserve_msat,
            })
            .to_string();
            sqlx::query("INSERT INTO audit_log (kind, app_id, data, created_at) SELECT 'fee_cap_violation', $1, $2, $3 WHERE NOT EXISTS (SELECT 1 FROM audit_log WHERE kind = 'fee_cap_violation' AND data = $2)")
                .bind(tx.app_id).bind(data).bind(t).execute(&mut *dbtx).await?;
            dbtx.commit().await?;
            tracing::error!(public_id = %tx.public_id, fee_msat = fee, reserve_msat = tx.fee_reserve_msat, "backend reported routing fee above reserved cap");
            return Err(WalletError::Internal("backend routing fee exceeded reserved cap".into()));
        }
        if store::transition(&mut dbtx, tx.id, &["PENDING", "FAILED"], "SETTLED", t).await? {
            let fee = i(p.fee_msat.unwrap_or(0));
            sqlx::query(
                "UPDATE transactions SET fee_msat = $1, fee_reserve_msat = 0, preimage = COALESCE($2, preimage), \
                 payment_hash = COALESCE(payment_hash, $3), payment_request = COALESCE(payment_request, $4), \
                 failure_reason = NULL WHERE id = $5",
            )
            .bind(fee)
            .bind(p.kind.preimage())
            .bind(p.kind.payment_hash())
            .bind(&bolt12_invoice)
            .bind(tx.id)
            .execute(&mut *dbtx)
            .await?;
            let code = Self::wallet_code(&mut dbtx, tx.app_id).await?;
            let a = tx.amount_msat;
            let r = if repairing_release {
                let amount = u64::try_from(a).map_err(|_| {
                    WalletError::Internal("stored payment amount is invalid".into())
                })?;
                i(fee_reserve_msat(amount, tx.max_fee_msat.and_then(|v| u64::try_from(v).ok())))
            } else {
                tx.fee_reserve_msat
            };
            let reserved = a.checked_add(r).ok_or_else(|| {
                WalletError::Internal("amount plus fee reserve overflowed".into())
            })?;
            if repairing_release {
                // Reserve was already returned. Debit actual amount and fee from
                // the payer so a proven settlement can never remain refunded.
                let debit = a.checked_add(fee).ok_or_else(|| {
                    WalletError::Internal("settled amount plus fee overflowed".into())
                })?;
                ledger::post(
                    &mut dbtx,
                    "payment_settle_after_release",
                    Some(tx.id),
                    "payment settled after stale failure release",
                    &[(&code, -debit), (ledger::EXTERNAL, a), (ledger::FEES, fee)],
                    t,
                )
                .await?;
                // While the payment looked failed, a reconcile may already have booked the
                // node's lower balance to Main as an unexplained loss. Now that the payer
                // carries it, give that loss back to Main, or it is counted twice.
                let absorbed = Self::reconcile_loss_since_release(&mut dbtx, tx.id).await?;
                let offset = absorbed.min(debit);
                if offset > 0 {
                    ledger::post(
                        &mut dbtx,
                        RECONCILE_OFFSET,
                        Some(tx.id),
                        "reconcile loss returned: the payment that caused it settled",
                        &[(ledger::MAIN, offset), (ledger::EQUITY, -offset)],
                        t,
                    )
                    .await?;
                }
            } else {
                ledger::post(
                    &mut dbtx,
                    "payment_settle",
                    Some(tx.id),
                    "payment settled",
                    &[
                        (ledger::PENDING_OUT, -reserved),
                        (ledger::EXTERNAL, a),
                        (ledger::FEES, fee),
                        (&code, r - fee),
                    ],
                    t,
                )
                .await?;
            }
            sqlx::query("UPDATE apps SET last_settled_tx_at = $1 WHERE id = $2")
                .bind(t)
                .bind(tx.app_id)
                .execute(&mut *dbtx)
                .await?;
        }
        // Polling may have settled it first, without the invoice only the event carries.
        if let Some(invoice) = &bolt12_invoice {
            sqlx::query(
                "UPDATE transactions SET payment_request = $1 WHERE id = $2 \
                 AND payment_type = 'bolt12' AND state = 'SETTLED' AND payment_request IS NULL",
            )
            .bind(invoice)
            .bind(tx.id)
            .execute(&mut *dbtx)
            .await?;
        }
        let out = store::by_id(&mut dbtx, tx.id).await?;
        dbtx.commit().await?;
        // Release the lock before the payer-proof call, which takes it again.
        drop(_g);
        if let Some(out) = out {
            // Payer proof (BOLT12): best effort, never fails the payment.
            if out.payment_type == "bolt12"
                && out.payer_proof.is_none()
                && self.node.capabilities().payer_proof
            {
                if let (Some(pre), Some(inv)) = (&out.preimage, &out.payment_request) {
                    let zap = out
                        .payer_note
                        .as_deref()
                        .is_some_and(|n| n.starts_with(allod_lnurl::zap::BOLT12_NOTE_PREFIX));
                    if let Ok(proof) = self.node.bolt12_payer_proof(&p.id, pre, inv, zap).await {
                        let _g2 = self.write_lock.lock().await;
                        let mut c = self.conn().await?;
                        sqlx::query("UPDATE transactions SET payer_proof = $1 WHERE id = $2")
                            .bind(proof)
                            .bind(out.id)
                            .execute(&mut *c)
                            .await?;
                    }
                }
            }
            self.notify(&out);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ self payments

    async fn self_pay_bolt11(
        &self,
        req: &PayRequest,
        incoming: Tx,
        amount: u64,
    ) -> Result<Tx, WalletError> {
        if incoming.state != "PENDING" {
            return Err(WalletError::BadRequest(format!(
                "this invoice is {}",
                incoming.state.to_lowercase()
            )));
        }
        // ldk-server does not return the preimage of invoices it creates (O-13), so a
        // self payment of a normal invoice may settle without one: Allod books both sides
        // and needs no proof of payment from itself.
        let t = now();
        let a = i(amount);
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        if let (Some(prism), Some(address)) = (&req.prism_attempt, incoming.ln_address_id) {
            payout::refuse_loop(&mut dbtx, prism, address).await?;
        }
        let payer = Self::wallet_code(&mut dbtx, req.app_id).await?;
        let receiver = Self::wallet_code(&mut dbtx, incoming.app_id).await?;
        budget::check(&mut dbtx, req.app_id, a, t, self.postgres()).await?;
        if ledger::balance_locked(&mut dbtx, &payer, self.postgres()).await? < a {
            return Err(WalletError::InsufficientBalance);
        }
        let out = store::insert(
            &mut dbtx,
            &NewTx {
                app_id: req.app_id,
                direction: "outgoing",
                payment_type: "bolt11",
                state: if incoming.hold { "PENDING" } else { "SETTLED" },
                amount_msat: a,
                payment_request: incoming.payment_request.clone(),
                payment_hash: incoming.payment_hash.clone(),
                preimage: if incoming.hold { None } else { incoming.preimage.clone() },
                description: incoming.description.clone(),
                metadata: req.metadata.clone(),
                self_payment: true,
                settled_at: (!incoming.hold).then_some(t),
                ..Default::default()
            },
            t,
        )
        .await?;
        self.bind_prism_payout(&mut dbtx, req, &out).await?;
        sqlx::query("UPDATE transactions SET counterpart_tx_id = $1 WHERE id = $2")
            .bind(incoming.id)
            .bind(out.id)
            .execute(&mut *dbtx)
            .await?;
        sqlx::query("UPDATE transactions SET counterpart_tx_id = $1, self_payment = TRUE, amount_msat = $2 WHERE id = $3")
            .bind(out.id).bind(a).bind(incoming.id).execute(&mut *dbtx).await?;
        if incoming.hold {
            // Internal hold: reserve on the payer; the receiver accepts (SPEC §6.7).
            store::transition(&mut dbtx, incoming.id, &["PENDING"], "ACCEPTED", t).await?;
            ledger::post(
                &mut dbtx,
                "payment_reserve",
                Some(out.id),
                "internal hold payment",
                &[(&payer, -a), (ledger::PENDING_OUT, a)],
                t,
            )
            .await?;
        } else {
            store::transition(&mut dbtx, incoming.id, &["PENDING"], "SETTLED", t).await?;
            ledger::post(
                &mut dbtx,
                "transfer",
                Some(out.id),
                "self payment",
                &[(&payer, -a), (&receiver, a)],
                t,
            )
            .await?;
        }
        let result = store::by_id(&mut dbtx, out.id).await?.ok_or(WalletError::NotFound)?;
        let incoming = store::by_id(&mut dbtx, incoming.id).await?;
        dbtx.commit().await?;
        self.notify(&result);
        if let Some(inc) = incoming {
            self.notify(&inc);
        }
        Ok(result)
    }

    /// A hold invoice whose failure the node confirmed: nothing was credited.
    async fn hold_failed_by_node(&self, tx_id: i64) -> Result<(), WalletError> {
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut c = self.conn().await?;
        if store::transition(
            &mut c,
            tx_id,
            &["PENDING", "ACCEPTED", "EXPIRED", "CANCELING"],
            "CANCELED",
            t,
        )
        .await?
        {
            sqlx::query(
                "UPDATE transactions SET failure_reason = COALESCE(failure_reason, 'canceled by the node') WHERE id = $1",
            )
            .bind(tx_id)
            .execute(&mut *c)
            .await?;
            if let Some(tx) = store::by_id(&mut c, tx_id).await? {
                drop(c);
                self.notify(&tx);
            }
        }
        Ok(())
    }

    async fn settle_internal_hold(&self, incoming: &Tx, preimage: &str) -> Result<Tx, WalletError> {
        let t = now();
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        let out_id = incoming.counterpart_tx_id.ok_or(WalletError::NotFound)?;
        if store::transition(&mut dbtx, incoming.id, &["ACCEPTED"], "SETTLED", t).await? {
            store::transition(&mut dbtx, out_id, &["PENDING"], "SETTLED", t).await?;
            sqlx::query("UPDATE transactions SET preimage = $1 WHERE id IN ($2, $3)")
                .bind(preimage)
                .bind(incoming.id)
                .bind(out_id)
                .execute(&mut *dbtx)
                .await?;
            let receiver = Self::wallet_code(&mut dbtx, incoming.app_id).await?;
            let a = incoming.amount_msat;
            ledger::post(
                &mut dbtx,
                "payment_settle",
                Some(out_id),
                "internal hold settled",
                &[(ledger::PENDING_OUT, -a), (&receiver, a)],
                t,
            )
            .await?;
        }
        let result = store::by_id(&mut dbtx, incoming.id).await?.ok_or(WalletError::NotFound)?;
        let out = store::by_id(&mut dbtx, out_id).await?;
        dbtx.commit().await?;
        self.notify(&result);
        if let Some(o) = out {
            self.notify(&o);
        }
        Ok(result)
    }

    /// Expires one internal hold and releases its paired payer reservation atomically.
    /// Manual settle/cancel uses same write lock and conditional ACCEPTED transition, so
    /// whichever operation wins becomes terminal without double-posting ledger entries.
    async fn expire_internal_hold(&self, incoming_id: i64, t: i64) -> Result<(), WalletError> {
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        let Some(incoming) = store::by_id(&mut dbtx, incoming_id).await? else {
            return Ok(());
        };
        let past_grace =
            incoming.expires_at.is_some_and(|expiry| expiry <= t - INTERNAL_HOLD_EXPIRY_GRACE_SECS);
        if !incoming.hold || !incoming.self_payment || incoming.state != "ACCEPTED" || !past_grace {
            return Ok(());
        }
        let out_id = incoming.counterpart_tx_id.ok_or_else(|| {
            WalletError::Internal("internal hold has no paired outgoing payment".into())
        })?;
        if store::transition(&mut dbtx, incoming.id, &["ACCEPTED"], "CANCELED", t).await? {
            sqlx::query(
                "UPDATE transactions SET failure_reason = 'internal hold expired' WHERE id = $1",
            )
            .bind(incoming.id)
            .execute(&mut *dbtx)
            .await?;
            let out = store::by_id(&mut dbtx, out_id)
                .await?
                .ok_or_else(|| WalletError::Internal("internal hold payer vanished".into()))?;
            Self::release(&mut dbtx, &out, "internal hold expired", t).await?;
        }
        let incoming = store::by_id(&mut dbtx, incoming.id).await?;
        let outgoing = store::by_id(&mut dbtx, out_id).await?;
        dbtx.commit().await?;
        if let Some(tx) = incoming {
            self.notify(&tx);
        }
        if let Some(tx) = outgoing {
            self.notify(&tx);
        }
        Ok(())
    }

    async fn self_pay_bolt12(
        &self,
        req: &PayRequest,
        offer: OfferRow,
        amount: u64,
        payer_note: Option<String>,
    ) -> Result<Tx, WalletError> {
        if offer.state != "active" && offer.state != "disabled" {
            return Err(WalletError::BadRequest(format!("this offer is {}", offer.state)));
        }
        if offer.expires_at.is_some_and(|e| e <= now()) {
            return Err(WalletError::Expired);
        }
        let preimage = random_preimage();
        let hash = sha256_hex(&hex::decode(&preimage).unwrap_or_default());
        let t = now();
        let a = i(amount);
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        if let Some(prism) = &req.prism_attempt {
            let address: Option<i64> =
                sqlx::query_scalar("SELECT id FROM ln_addresses WHERE offer_id = $1 LIMIT 1")
                    .bind(&offer.offer_id)
                    .fetch_optional(&mut *dbtx)
                    .await?;
            if let Some(address) = address {
                payout::refuse_loop(&mut dbtx, prism, address).await?;
            }
        }
        let payer = Self::wallet_code(&mut dbtx, req.app_id).await?;
        let receiver = Self::wallet_code(&mut dbtx, offer.app_id).await?;
        budget::check(&mut dbtx, req.app_id, a, t, self.postgres()).await?;
        if ledger::balance_locked(&mut dbtx, &payer, self.postgres()).await? < a {
            return Err(WalletError::InsufficientBalance);
        }
        let base = NewTx {
            payment_type: "bolt12",
            state: "SETTLED",
            amount_msat: a,
            payment_hash: Some(hash),
            preimage: Some(preimage),
            offer_id: Some(offer.offer_id.clone()),
            offer: Some(offer.offer.clone()),
            payer_note,
            description: offer.description.clone().unwrap_or_default(),
            self_payment: true,
            settled_at: Some(t),
            ..Default::default()
        };
        let out = store::insert(
            &mut dbtx,
            &NewTx {
                app_id: req.app_id,
                direction: "outgoing",
                metadata: req.metadata.clone(),
                ..base.clone()
            },
            t,
        )
        .await?;
        self.bind_prism_payout(&mut dbtx, req, &out).await?;
        let inc = store::insert(
            &mut dbtx,
            &NewTx {
                app_id: offer.app_id,
                direction: "incoming",
                metadata: offer.metadata.clone(),
                ..base
            },
            t,
        )
        .await?;
        sqlx::query("UPDATE transactions SET counterpart_tx_id = $1 WHERE id = $2")
            .bind(inc.id)
            .bind(out.id)
            .execute(&mut *dbtx)
            .await?;
        sqlx::query("UPDATE transactions SET counterpart_tx_id = $1 WHERE id = $2")
            .bind(out.id)
            .bind(inc.id)
            .execute(&mut *dbtx)
            .await?;
        ledger::post(
            &mut dbtx,
            "transfer",
            Some(out.id),
            "self payment (offer)",
            &[(&payer, -a), (&receiver, a)],
            t,
        )
        .await?;
        let result = store::by_id(&mut dbtx, out.id).await?.ok_or(WalletError::NotFound)?;
        dbtx.commit().await?;
        self.notify(&result);
        self.notify(&inc);
        Ok(result)
    }

    // ------------------------------------------------------------------ events

    async fn handle_event(&self, ev: LnEvent) -> Result<(), WalletError> {
        match ev {
            LnEvent::PaymentSuccessful { payment, bolt12_invoice, .. }
                if payment.direction == allod_ln::types::Direction::Outbound =>
            {
                self.apply_outgoing_success(&payment, bolt12_invoice, None).await
            }
            LnEvent::PaymentFailed { payment, .. }
                if payment.direction == allod_ln::types::Direction::Outbound
                    && payment.status != LnStatus::Failed =>
            {
                // ldk-server attaches the payment record as it is when it publishes the
                // event, not when the payment failed. A record that no longer says
                // FAILED belongs to a newer send with the same hash (or a success), so
                // this failure is stale and must not touch the in-flight attempt.
                tracing::warn!(
                    payment_id = %payment.id,
                    status = ?payment.status,
                    "ignored outgoing failure event whose payment record is no longer failed"
                );
                Ok(())
            }
            LnEvent::PaymentFailed { payment, reason }
                if payment.direction == allod_ln::types::Direction::Outbound =>
            {
                let tx = self.outgoing_failure_candidate(&payment).await?;
                match tx {
                    Some(tx) if Self::event_failure_matches_attempt(&tx, &payment) => {
                        self.fail_outgoing(tx.id, reason.as_deref().unwrap_or("payment failed"))
                            .await?
                    }
                    Some(tx)
                        if tx.payment_type == "bolt11"
                            && tx.attempt_state == "prepared"
                            && (tx.attempt_number == 1
                                || Self::failure_is_newer_than_baseline(&tx, &payment)) =>
                    {
                        // Synchronous backends may emit before the send RPC returns.
                        // Preserve reason, but do not release until submission is recorded.
                        if let Some(reason) = reason {
                            let mut m =
                                self.early_failures.lock().unwrap_or_else(|e| e.into_inner());
                            if m.len() > 1000 {
                                m.clear();
                            }
                            m.insert(payment.id.clone(), reason);
                        }
                    }
                    Some(tx) => {
                        tracing::warn!(
                            public_id = %tx.public_id,
                            attempt = tx.attempt_number,
                            backend_updated_at = payment.updated_at,
                            "ignored stale BOLT11 failure from a previous attempt"
                        );
                    }
                    None => {
                        if let Some(r) = reason {
                            let mut m =
                                self.early_failures.lock().unwrap_or_else(|e| e.into_inner());
                            if m.len() > 1000 {
                                m.clear();
                            }
                            m.insert(payment.id.clone(), r);
                        }
                    }
                }
                Ok(())
            }
            LnEvent::PaymentFailed { payment, .. }
                if payment.direction == allod_ln::types::Direction::Inbound =>
            {
                let tx = {
                    let mut c = self.conn().await?;
                    match payment.kind.payment_hash() {
                        Some(hash) => {
                            store::by_inbound_bolt11(
                                &mut c,
                                &payment.id,
                                hash,
                                payment.kind.payment_secret(),
                            )
                            .await?
                        }
                        None => None,
                    }
                };
                if let Some(tx) = tx.filter(|t| {
                    t.hold
                        && ["PENDING", "ACCEPTED", "EXPIRED", "CANCELING"]
                            .contains(&t.state.as_str())
                }) {
                    self.hold_failed_by_node(tx.id).await?;
                }
                Ok(())
            }
            LnEvent::PaymentReceived { payment } => self.apply_inbound(&payment).await,
            LnEvent::PaymentClaimable { payment, claim_deadline, claimable_amount_msat } => {
                self.apply_claimable(&payment, claim_deadline, claimable_amount_msat).await
            }
            LnEvent::StreamConnected => self.reconcile().await,
            LnEvent::SpliceNegotiated { user_channel_id, funding_txid } => {
                self.record_funding(&user_channel_id, &funding_txid, true, None).await?;
                let _ = self.events.send(WalletEvent::BalanceChanged);
                Ok(())
            }
            LnEvent::ChannelStateChanged {
                state, reason, user_channel_id, funding_txid, ..
            } => {
                if let (Some(u), Some(f)) = (&user_channel_id, &funding_txid) {
                    self.record_funding(u, f, false, None).await?;
                }
                // A JIT receive opens a channel on the first payment. The LSP can abort that
                // opening (it failed to fund it, its fee offer lapsed, ...): the channel is
                // dropped and the payment fails back to the payer. The invoice itself stays
                // payable, so record why the last attempt did not arrive instead of leaving
                // the user watching an idle "waiting for payment" screen.
                if state == "OpenFailed" {
                    let why = reason
                        .filter(|r| !r.trim().is_empty())
                        .unwrap_or_else(|| "the LSP aborted the channel opening".to_string());
                    tracing::warn!(reason = %why, "JIT channel opening failed");
                    self.record_jit_open_failure(&why).await?;
                } else {
                    tracing::debug!(state, "channel state changed");
                }
                let _ = self.events.send(WalletEvent::BalanceChanged);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Notes the direction of a splice about to be started, for its transaction's label.
    pub fn note_splice(&self, user_channel_id: &str, direction: &'static str) {
        self.splice_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(user_channel_id.to_string(), direction);
    }

    /// Remembers a funding transaction of a channel: `splice` for one a splice made, else
    /// the opening one when the channel has none yet (a later unknown one is a splice).
    /// `capacity_sat`: the channel's capacity now that this is its funding.
    pub async fn record_funding(
        &self,
        user_channel_id: &str,
        txid: &str,
        splice: bool,
        capacity_sat: Option<u64>,
    ) -> Result<(), WalletError> {
        let mut c = self.conn().await?;
        let known: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM channel_fundings WHERE user_channel_id = $1")
                .bind(user_channel_id)
                .fetch_one(&mut *c)
                .await?;
        let seen: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM channel_fundings WHERE user_channel_id = $1 AND txid = $2",
        )
        .bind(user_channel_id)
        .bind(txid)
        .fetch_one(&mut *c)
        .await?;
        if seen == 0 {
            let kind = if splice || known > 0 { "splice" } else { "open" };
            let direction = (kind == "splice")
                .then(|| {
                    self.splice_requests
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(user_channel_id)
                })
                .flatten();
            sqlx::query(
                "INSERT INTO channel_fundings (user_channel_id, txid, kind, seen_at, direction, capacity_sat) \
                 VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
            )
            .bind(user_channel_id)
            .bind(txid)
            .bind(kind)
            .bind(now())
            .bind(direction)
            .bind(capacity_sat.map(i))
            .execute(&mut *c)
            .await?;
        } else if let Some(cap) = capacity_sat {
            sqlx::query(
                "UPDATE channel_fundings SET capacity_sat = $3 \
                 WHERE user_channel_id = $1 AND txid = $2 AND capacity_sat IS NULL",
            )
            .bind(user_channel_id)
            .bind(txid)
            .bind(i(cap))
            .execute(&mut *c)
            .await?;
        }
        Ok(())
    }

    /// Each channel's funding transactions, oldest first.
    pub async fn channel_fundings(
        &self,
    ) -> Result<std::collections::HashMap<String, Vec<ChannelFunding>>, WalletError> {
        let mut c = self.conn().await?;
        let rows: Vec<FundingRow> = sqlx::query_as(
            "SELECT user_channel_id, txid, kind, seen_at, direction, capacity_sat FROM channel_fundings \
             ORDER BY seen_at, CASE kind WHEN 'open' THEN 0 ELSE 1 END",
        )
        .fetch_all(&mut *c)
        .await?;
        let mut out: std::collections::HashMap<String, Vec<ChannelFunding>> = Default::default();
        for (u, txid, kind, seen_at, direction, capacity) in rows {
            out.entry(u).or_default().push(ChannelFunding {
                txid,
                kind,
                seen_at,
                direction,
                capacity_sat: capacity.and_then(|c| u64::try_from(c).ok()),
            });
        }
        Ok(out)
    }

    /// Attributes a failed JIT channel opening to the invoice it was serving.
    ///
    /// Only the most recent pending JIT invoice can be waiting for a channel (an LSP opens
    /// one on the first payment), so it is the one the close belongs to. The invoice keeps
    /// its `PENDING` state: the payer can pay it again while the LSP's offer lasts.
    async fn record_jit_open_failure(&self, reason: &str) -> Result<(), WalletError> {
        let t = now();
        let tx = {
            let _g = self.write_lock.lock().await;
            let mut c = self.conn().await?;
            let tx = sqlx::query_as::<_, Tx>(&format!(
                "SELECT {} FROM transactions WHERE direction = 'incoming' AND state = 'PENDING' \
                 AND jit = TRUE AND (expires_at IS NULL OR expires_at > $1) \
                 ORDER BY created_at DESC LIMIT 1",
                store::TX_COLUMNS
            ))
            .bind(t)
            .fetch_optional(&mut *c)
            .await?;
            match tx {
                Some(tx) => {
                    sqlx::query(
                        "UPDATE transactions SET failure_reason = $1, updated_at = $2 WHERE id = $3",
                    )
                    .bind(reason)
                    .bind(t)
                    .bind(tx.id)
                    .execute(&mut *c)
                    .await?;
                    store::by_id(&mut c, tx.id).await?
                }
                None => None,
            }
        };
        if let Some(tx) = tx {
            self.notify(&tx);
        }
        Ok(())
    }

    /// A received payment (SPEC §7.4). Idempotent.
    async fn apply_inbound(&self, p: &LnPayment) -> Result<(), WalletError> {
        if p.status != LnStatus::Succeeded {
            return Ok(());
        }
        let t = now();
        let amount = p
            .amount_msat
            .filter(|amount| *amount > 0)
            .ok_or_else(|| {
                WalletError::Internal("successful inbound payment has no positive amount".into())
            })
            .and_then(|amount| {
                i64::try_from(amount).map_err(|_| {
                    WalletError::Internal(
                        "inbound payment amount exceeds the supported range".into(),
                    )
                })
            })?;
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        let touched: Option<i64> = match &p.kind {
            LnPaymentKind::Bolt11 { payment_hash, preimage, payment_secret } => {
                match store::by_inbound_bolt11(
                    &mut dbtx,
                    &p.id,
                    payment_hash,
                    payment_secret.as_deref(),
                )
                .await?
                {
                    Some(tx) => {
                        if store::transition(
                            &mut dbtx,
                            tx.id,
                            &["PENDING", "ACCEPTED", "EXPIRED", "CANCELING", "CANCELED"],
                            "SETTLED",
                            t,
                        )
                        .await?
                        {
                            // ldk-node reports a JIT receipt after the LSPS2 opening fee was
                            // deducted. The fixed invoice amount is the gross payment, so its
                            // difference from the actual receipt exposes the LSP fee. Credit
                            // only what reached the node; otherwise reconciliation moves the
                            // shortfall from Main instead of charging this receiving account.
                            let (a, fee) = if tx.jit {
                                (amount, tx.amount_msat.saturating_sub(amount))
                            } else {
                                (amount, 0)
                            };
                            let gross = a.checked_add(fee).ok_or_else(|| {
                                WalletError::Internal(
                                    "JIT receipt plus opening fee overflowed".into(),
                                )
                            })?;
                            sqlx::query("UPDATE transactions SET amount_msat = $1, fee_msat = $2, preimage = COALESCE(preimage, $3), failure_reason = NULL WHERE id = $4")
                                .bind(a).bind(fee).bind(preimage).bind(tx.id).execute(&mut *dbtx).await?;
                            let code = Self::wallet_code(&mut dbtx, tx.app_id).await?;
                            ledger::post(
                                &mut dbtx,
                                "receive_settle",
                                Some(tx.id),
                                "payment received",
                                &[(ledger::EXTERNAL, -gross), (ledger::FEES, fee), (&code, a)],
                                t,
                            )
                            .await?;
                            Some(tx.id)
                        } else {
                            None
                        }
                    }
                    None => {
                        // Invoice created outside Allod: credit Main.
                        let tx = store::insert(
                            &mut dbtx,
                            &NewTx {
                                direction: "incoming",
                                payment_type: "bolt11",
                                state: "SETTLED",
                                amount_msat: amount,
                                ln_payment_id: Some(p.id.clone()),
                                payment_hash: Some(payment_hash.clone()),
                                payment_secret: payment_secret.clone(),
                                preimage: preimage.clone(),
                                settled_at: Some(t),
                                ..Default::default()
                            },
                            t,
                        )
                        .await?;
                        ledger::post(
                            &mut dbtx,
                            "receive_settle",
                            Some(tx.id),
                            "payment received",
                            &[(ledger::EXTERNAL, -amount), (ledger::MAIN, amount)],
                            t,
                        )
                        .await?;
                        Some(tx.id)
                    }
                }
            }
            LnPaymentKind::Bolt12Offer {
                payment_hash,
                preimage,
                offer_id,
                payer_note,
                quantity,
                lsp_fee_msat,
            } => {
                let exists: Option<i64> = sqlx::query("SELECT id FROM transactions WHERE direction = 'incoming' AND ln_payment_id = $1")
                    .bind(&p.id).fetch_optional(&mut *dbtx).await?.map(|r| r.get(0));
                if exists.is_some() {
                    None
                } else {
                    let offer = store::offer_by_id(&mut dbtx, offer_id).await?;
                    let app_id = offer.as_ref().and_then(|o| o.app_id);
                    let tx = store::insert(
                        &mut dbtx,
                        &NewTx {
                            app_id,
                            direction: "incoming",
                            payment_type: "bolt12",
                            state: "SETTLED",
                            amount_msat: amount,
                            ln_payment_id: Some(p.id.clone()),
                            payment_hash: payment_hash.clone(),
                            preimage: preimage.clone(),
                            offer_id: Some(offer_id.clone()),
                            offer: offer.as_ref().map(|o| o.offer.clone()),
                            payer_note: payer_note.clone(),
                            quantity: quantity.map(i),
                            description: offer
                                .as_ref()
                                .and_then(|o| o.description.clone())
                                .unwrap_or_default(),
                            metadata: offer.as_ref().and_then(|o| o.metadata.clone()),
                            settled_at: Some(t),
                            ..Default::default()
                        },
                        t,
                    )
                    .await?;
                    // Through a just-in-time channel the LSP withheld its opening fee:
                    // `amount` is what reached the node, as for a BOLT11 JIT receipt.
                    // The receiving wallet bears the fee; the payer sent the gross.
                    let fee = lsp_fee_msat.map(i).unwrap_or(0);
                    let gross = amount.checked_add(fee).ok_or_else(|| {
                        WalletError::Internal("offer receipt plus LSP fee overflowed".into())
                    })?;
                    if fee > 0 {
                        sqlx::query(
                            "UPDATE transactions SET fee_msat = $1, jit = $2 WHERE id = $3",
                        )
                        .bind(fee)
                        .bind(true)
                        .bind(tx.id)
                        .execute(&mut *dbtx)
                        .await?;
                    }
                    let code = Self::wallet_code(&mut dbtx, app_id).await?;
                    ledger::post(
                        &mut dbtx,
                        "receive_settle",
                        Some(tx.id),
                        "offer payment received",
                        &[(ledger::EXTERNAL, -gross), (ledger::FEES, fee), (&code, amount)],
                        t,
                    )
                    .await?;
                    if let Some(o) = offer.filter(|o| o.single_use && o.state == "active") {
                        sqlx::query("UPDATE offers SET state = 'used' WHERE id = $1")
                            .bind(o.id)
                            .execute(&mut *dbtx)
                            .await?;
                    }
                    Some(tx.id)
                }
            }
            // Keysend and refunds are out of scope (SPEC §1.2); reconciliation books
            // such funds to Main.
            _ => None,
        };
        let out = match touched {
            Some(id) => store::by_id(&mut dbtx, id).await?,
            None => None,
        };
        dbtx.commit().await?;
        if let Some(out) = out {
            self.notify(&out);
        }
        Ok(())
    }

    /// An HTLC is held for one of our hold invoices (SPEC §7.5, §6.6.2–3).
    async fn apply_claimable(
        &self,
        p: &LnPayment,
        claim_deadline: Option<u32>,
        claimable: u64,
    ) -> Result<(), WalletError> {
        let tx = {
            let mut c = self.conn().await?;
            let (Some(hash), secret) = (p.kind.payment_hash(), p.kind.payment_secret()) else {
                return Ok(());
            };
            store::by_inbound_bolt11(&mut c, &p.id, hash, secret).await?
        };
        let Some(tx) = tx.filter(|t| t.hold) else { return Ok(()) };
        if ["CANCELING", "CANCELED"].contains(&tx.state.as_str()) {
            // A claimable callback can race cancellation. Keep intent and retry
            // failure; never report this HTLC as accepted for settlement.
            if tx.state == "CANCELED" {
                match self.node.payment(&p.id).await {
                    Ok(Some(current)) if current.status == LnStatus::Pending => {
                        let _g = self.write_lock.lock().await;
                        let mut c = self.conn().await?;
                        store::transition(&mut c, tx.id, &["CANCELED"], "CANCELING", now()).await?;
                    }
                    Ok(Some(current)) if current.status == LnStatus::Succeeded => {
                        self.apply_inbound(&current).await?;
                        return Ok(());
                    }
                    _ => return Ok(()),
                }
            }
            let _ = self.retry_cancel_hold(&tx).await?;
            return Ok(());
        }
        let t = now();
        if i(claimable) < tx.amount_msat {
            let _g = self.write_lock.lock().await;
            let mut dbtx = self.begin().await?;
            let changed =
                store::transition(&mut dbtx, tx.id, &["PENDING", "EXPIRED"], "CANCELING", t)
                    .await?;
            if changed {
                sqlx::query("UPDATE transactions SET failure_reason = 'underpaid' WHERE id = $1")
                    .bind(tx.id)
                    .execute(&mut *dbtx)
                    .await?;
            }
            dbtx.commit().await?;
            drop(_g);
            if changed {
                let _ = self.retry_cancel_hold(&tx).await?;
            }
            return Ok(());
        }
        let deadline =
            claim_deadline.map(|d| i64::from(d.saturating_sub(self.cfg.settle_safety_blocks)));
        let _g = self.write_lock.lock().await;
        let mut dbtx = self.begin().await?;
        if store::transition(&mut dbtx, tx.id, &["PENDING", "EXPIRED"], "ACCEPTED", t).await? {
            sqlx::query("UPDATE transactions SET settle_deadline = $1, claimable_amount_msat = $2, ln_payment_id = $3 WHERE id = $4")
                .bind(deadline).bind(i(claimable)).bind(&p.id).bind(tx.id).execute(&mut *dbtx).await?;
        } else if deadline.is_some() {
            // Reconciliation may have recovered this HTLC first, without its
            // deadline, possibly after `tx` was read, so its state here can be stale.
            // The live event can still supply the missing height; the WHERE clause
            // only touches a row that is ACCEPTED in the database now.
            sqlx::query("UPDATE transactions SET settle_deadline = $1 WHERE id = $2 AND state = 'ACCEPTED' AND settle_deadline IS NULL")
                .bind(deadline).bind(tx.id).execute(&mut *dbtx).await?;
        }
        let out = store::by_id(&mut dbtx, tx.id).await?;
        dbtx.commit().await?;
        if let Some(out) = out {
            self.notify(&out);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ reconcile

    /// Brings the ledger in line with the backend (SPEC §7.6).
    pub async fn reconcile(&self) -> Result<(), WalletError> {
        let _reconcile_guard = self.reconcile_lock.lock().await;
        let t = now();
        // 1–2. Outgoing payments still pending.
        let pending: Vec<Tx> = {
            let mut c = self.conn().await?;
            sqlx::query_as::<_, Tx>(&format!("SELECT {} FROM transactions WHERE direction = 'outgoing' AND state = 'PENDING' AND self_payment = FALSE", store::TX_COLUMNS))
                .fetch_all(&mut *c).await?
        };
        // An ID-less BOLT12 send may have reached the node before its RPC reply
        // was lost. Finish a complete backend scan before releasing any reserve.
        let bolt12_without_id: Vec<&Tx> = pending
            .iter()
            .filter(|tx| tx.payment_type == "bolt12" && tx.ln_payment_id.is_none())
            .collect();
        let mut outbound = Vec::new();
        if !bolt12_without_id.is_empty() {
            let mut token = None;
            let mut seen_tokens = std::collections::HashSet::new();
            loop {
                let (page, next) = self.node.list_payments(token).await?;
                outbound.extend(page.into_iter().filter(|p| p.direction == Direction::Outbound));
                match next {
                    Some(next) if seen_tokens.insert(next.clone()) => token = Some(next),
                    Some(_) => {
                        return Err(WalletError::Internal(
                            "backend payment pagination repeated a token".into(),
                        ));
                    }
                    None => break,
                }
            }
        }
        for tx in &pending {
            match &tx.ln_payment_id {
                Some(id) => match self.node.payment(id).await {
                    Ok(Some(p)) if p.status == LnStatus::Succeeded => {
                        self.apply_outgoing_success(&p, None, Some(tx.id)).await?
                    }
                    Ok(Some(p))
                        if p.status == LnStatus::Failed
                            && Self::polled_failure_matches_attempt(tx, &p) =>
                    {
                        self.fail_outgoing(tx.id, "payment failed").await?
                    }
                    Ok(Some(p))
                        if p.status == LnStatus::Failed
                            && tx.attempt_state == "ambiguous"
                            && t - tx.created_at > 600 =>
                    {
                        self.flag_ambiguous_bolt11(tx, t).await?
                    }
                    Ok(None)
                        if tx.payment_type == "bolt11"
                            && tx.attempt_state == "ambiguous"
                            && t - tx.created_at > 600 =>
                    {
                        self.flag_ambiguous_bolt11(tx, t).await?
                    }
                    Ok(None) if t - tx.created_at > 600 => {
                        self.fail_outgoing(tx.id, "unknown to the node").await?
                    }
                    _ => {}
                },
                None if tx.payment_type == "bolt12" => {
                    let matches: Vec<&LnPayment> = outbound
                        .iter()
                        .filter(|p| {
                            matches!(
                                &p.kind,
                                LnPaymentKind::Bolt12Offer { offer_id, .. }
                                    if Some(offer_id) == tx.offer_id.as_ref()
                            ) && p.amount_msat == u64::try_from(tx.amount_msat).ok()
                                && p.updated_at >= tx.created_at as u64
                        })
                        .collect();
                    let matching_rows = matches.first().map_or(0, |p| {
                        bolt12_without_id
                            .iter()
                            .filter(|other| {
                                other.offer_id == tx.offer_id
                                    && other.amount_msat == tx.amount_msat
                                    && p.updated_at >= other.created_at as u64
                            })
                            .count()
                    });
                    match matches.as_slice() {
                        [p] if matching_rows == 1 => {
                            let _g = self.write_lock.lock().await;
                            let mut c = self.conn().await?;
                            sqlx::query("UPDATE transactions SET ln_payment_id = $1 WHERE id = $2 AND state = 'PENDING' AND ln_payment_id IS NULL")
                                .bind(&p.id).bind(tx.id).execute(&mut *c).await?;
                            drop(c);
                            drop(_g);
                            match p.status {
                                LnStatus::Succeeded => {
                                    self.apply_outgoing_success(p, None, Some(tx.id)).await?
                                }
                                LnStatus::Failed => {
                                    self.fail_outgoing(tx.id, "payment failed").await?
                                }
                                LnStatus::Pending => {}
                            }
                        }
                        // A lost send response leaves submission outcome unknown. Backend
                        // payment indexes may expose an accepted payment much later, so an
                        // empty scan can never prove that nothing left the wallet. Keep the
                        // reserve and scan again on every reconciliation.
                        [] => {}
                        _ => {
                            tracing::error!(public_id = %tx.public_id, matches = matches.len(), "ambiguous BOLT12 payment recovery");
                            let data = serde_json::json!({
                                "severity": "critical",
                                "public_id": tx.public_id,
                                "candidate_payment_ids": matches.iter().map(|p| &p.id).collect::<Vec<_>>()
                            }).to_string();
                            let mut c = self.conn().await?;
                            sqlx::query("INSERT INTO audit_log (kind, app_id, data, created_at) SELECT 'bolt12_reconcile_ambiguous', $1, $2, $3 WHERE NOT EXISTS (SELECT 1 FROM audit_log WHERE kind = 'bolt12_reconcile_ambiguous' AND data = $2)")
                                .bind(tx.app_id).bind(data).bind(t).execute(&mut *c).await?;
                        }
                    }
                }
                None => {}
            }
        }
        // Snapshot before scanning inbound payments. If a receipt settles after this point,
        // either the scan or its event posts it and changes `generation`, invalidating the
        // generic balance adjustment below. This prevents one receipt from being credited
        // first as an unexplained Main balance and later to its invoice owner.
        let balance_snapshot: Option<(i64, i64)> = {
            let mut c = self.conn().await?;
            let busy: i64 = sqlx::query(
                "SELECT COUNT(*) FROM transactions WHERE \
                 (direction = 'outgoing' AND state = 'PENDING') OR state = 'ACCEPTED'",
            )
            .fetch_one(&mut *c)
            .await?
            .get(0);
            if busy == 0 {
                let generation = sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM postings")
                    .fetch_one(&mut *c)
                    .await?;
                drop(c);
                let node_msat =
                    i(self.node.balances().await?.lightning_total_sat.saturating_mul(1000));
                Some((generation, node_msat))
            } else {
                None
            }
        };

        // 3–4. Received payments we may have missed.
        let mut token = None;
        let mut seen_tokens = std::collections::HashSet::new();
        loop {
            let (page, next) = self.node.list_payments(token).await?;
            for p in page.iter().filter(|p| {
                p.direction == allod_ln::types::Direction::Inbound
                    && p.status == LnStatus::Succeeded
            }) {
                self.apply_inbound(p).await?;
            }
            match next {
                Some(next) if seen_tokens.insert(next.clone()) => token = Some(next),
                Some(_) => {
                    return Err(WalletError::Internal(
                        "backend payment pagination repeated a token".into(),
                    ));
                }
                None => break,
            }
        }
        // Recover held HTLCs even if PaymentClaimable was missed. An invoice
        // does not have a backend payment record until an HTLC arrives.
        let holds: Vec<Tx> = {
            let mut c = self.conn().await?;
            sqlx::query_as::<_, Tx>(&format!(
                "SELECT {} FROM transactions WHERE direction = 'incoming' AND hold = TRUE \
                 AND self_payment = FALSE AND state IN ('PENDING', 'EXPIRED', 'CANCELING')",
                store::TX_COLUMNS
            ))
            .fetch_all(&mut *c)
            .await?
        };
        let mut absent_cancel_ids = std::collections::HashSet::new();
        for tx in holds {
            let Some(id) = tx.ln_payment_id.as_deref().or(tx.payment_hash.as_deref()) else {
                continue;
            };
            match self.node.payment(id).await {
                Ok(Some(p))
                    if p.direction == Direction::Inbound
                        && matches!(p.kind, LnPaymentKind::Bolt11 { .. })
                        && p.kind.payment_hash() == tx.payment_hash.as_deref() =>
                {
                    let matched = {
                        let mut c = self.conn().await?;
                        store::by_inbound_bolt11(
                            &mut c,
                            &p.id,
                            p.kind.payment_hash().unwrap_or_default(),
                            p.kind.payment_secret(),
                        )
                        .await?
                    };
                    if matched.as_ref().is_none_or(|matched| matched.id != tx.id) {
                        continue;
                    }
                    match p.status {
                        LnStatus::Succeeded => self.apply_inbound(&p).await?,
                        LnStatus::Failed => self.hold_failed_by_node(tx.id).await?,
                        LnStatus::Pending if tx.state == "CANCELING" => {
                            let _ = self.retry_cancel_hold(&tx).await?;
                        }
                        LnStatus::Pending => {
                            if let Some(amount) = p.amount_msat {
                                self.apply_claimable(&p, None, amount).await?;
                            }
                        }
                    }
                }
                Ok(None) if tx.state == "CANCELING" => {
                    // No HTLC exists yet. Keep cancellation intent for any
                    // late arrival, but it does not block unrelated balances.
                    absent_cancel_ids.insert(tx.id);
                }
                Ok(None) if tx.state == "PENDING" && tx.expires_at.is_some_and(|e| e < t) => {
                    let _g = self.write_lock.lock().await;
                    let mut c = self.conn().await?;
                    store::transition(&mut c, tx.id, &["PENDING"], "EXPIRED", t).await?;
                }
                _ => {} // Unknown backend outcome is never expiry or cancellation.
            }
        }
        // Internal holds have no real HTLC or block deadline. Once invoice expiry plus
        // safety grace passes, cancel receiver and release payer reserve in one DB tx.
        let expired_internal_holds: Vec<i64> = {
            let mut c = self.conn().await?;
            sqlx::query_scalar(
                "SELECT id FROM transactions WHERE direction = 'incoming' AND hold = TRUE \
                 AND self_payment = TRUE AND state = 'ACCEPTED' AND expires_at IS NOT NULL \
                 AND expires_at <= $1",
            )
            .bind(t - INTERNAL_HOLD_EXPIRY_GRACE_SECS)
            .fetch_all(&mut *c)
            .await?
        };
        for id in expired_internal_holds {
            self.expire_internal_hold(id, t).await?;
        }
        // 5. Expiry of ordinary invoices and offers.
        {
            let _g = self.write_lock.lock().await;
            let mut c = self.conn().await?;
            sqlx::query("UPDATE transactions SET state = 'EXPIRED', updated_at = $1 WHERE direction = 'incoming' \
                         AND hold = FALSE AND state = 'PENDING' AND expires_at IS NOT NULL AND expires_at < $1")
                .bind(t).execute(&mut *c).await?;
            sqlx::query("UPDATE offers SET state = 'expired' WHERE state = 'active' AND expires_at IS NOT NULL AND expires_at < $1")
                .bind(t).execute(&mut *c).await?;
        }
        // 6. Accepted holds past their deadline.
        let height = i64::from(self.node.node_info().await?.summary.block_height);
        let late: Vec<Tx> = {
            let mut c = self.conn().await?;
            sqlx::query_as::<_, Tx>(&format!(
                "SELECT {} FROM transactions WHERE hold = TRUE AND state = 'ACCEPTED' \
                AND settle_deadline IS NOT NULL AND settle_deadline <= $1",
                store::TX_COLUMNS
            ))
            .bind(height)
            .fetch_all(&mut *c)
            .await?
        };
        for tx in late {
            if let Some(h) = &tx.payment_hash {
                tracing::warn!(
                    transaction = %tx.public_id, settle_deadline = tx.settle_deadline, height,
                    "hold invoice reached its settle deadline; returning the payment"
                );
                {
                    let _g = self.write_lock.lock().await;
                    let mut c = self.conn().await?;
                    sqlx::query(
                        "UPDATE transactions SET failure_reason = 'settle deadline passed' \
                         WHERE id = $1 AND state = 'ACCEPTED'",
                    )
                    .bind(tx.id)
                    .execute(&mut *c)
                    .await?;
                }
                let _ = self.cancel_hold(tx.app_id, h).await;
            }
        }
        // 6b. Accepted holds the node failed on its own (or someone failed outside Allod):
        //     report them as canceled, never as still settleable (Hub fund-loss note 3).
        let accepted: Vec<Tx> = {
            let mut c = self.conn().await?;
            sqlx::query_as::<_, Tx>(&format!(
                "SELECT {} FROM transactions WHERE hold = TRUE AND state = 'ACCEPTED' \
                 AND self_payment = FALSE AND ln_payment_id IS NOT NULL",
                store::TX_COLUMNS
            ))
            .fetch_all(&mut *c)
            .await?
        };
        for tx in accepted {
            if let Ok(Some(p)) =
                self.node.payment(tx.ln_payment_id.as_deref().unwrap_or_default()).await
            {
                if p.status == LnStatus::Failed {
                    self.hold_failed_by_node(tx.id).await?;
                }
            }
        }
        // 7. Book differences the ledger did not see (channel opens/closes, forwarding,
        //    keysend) to Main, only while nothing is in flight.
        let (busy, canceling): (i64, Vec<i64>) = {
            let mut c = self.conn().await?;
            let busy = sqlx::query("SELECT COUNT(*) FROM transactions WHERE (direction = 'outgoing' AND state = 'PENDING') OR state = 'ACCEPTED'")
                .fetch_one(&mut *c).await?.get(0);
            let canceling =
                sqlx::query_scalar("SELECT id FROM transactions WHERE state = 'CANCELING'")
                    .fetch_all(&mut *c)
                    .await?;
            (busy, canceling)
        };
        if busy == 0 && canceling.iter().all(|id| absent_cancel_ids.contains(id)) {
            if let Some((generation, node_msat)) = balance_snapshot {
                let _g = self.write_lock.lock().await;
                let mut dbtx = self.begin().await?;
                let current_generation: i64 =
                    sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM postings")
                        .fetch_one(&mut *dbtx)
                        .await?;
                let current_busy: i64 = sqlx::query("SELECT COUNT(*) FROM transactions WHERE (direction = 'outgoing' AND state = 'PENDING') OR state = 'ACCEPTED'")
                .fetch_one(&mut *dbtx).await?.get(0);
                let current_canceling: Vec<i64> =
                    sqlx::query_scalar("SELECT id FROM transactions WHERE state = 'CANCELING'")
                        .fetch_all(&mut *dbtx)
                        .await?;
                if current_generation == generation
                    && current_busy == 0
                    && current_canceling.iter().all(|id| absent_cancel_ids.contains(id))
                {
                    let wallets = ledger::kind_total(&mut dbtx, "wallet", None).await?;
                    let pending = ledger::balance(&mut dbtx, ledger::PENDING_OUT).await?;
                    let diff = node_msat - wallets - pending;
                    if diff.abs() >= 1000 {
                        ledger::post(
                            &mut dbtx,
                            "reconcile",
                            None,
                            "node balance reconciliation",
                            &[(ledger::MAIN, diff), (ledger::EQUITY, -diff)],
                            t,
                        )
                        .await?;
                        tracing::info!(diff_msat = diff, "reconciled Main with the node balance");
                    }
                }
                dbtx.commit().await?;
            }
        }
        // 8. Invariants.
        let problems = self.ledger_check().await?;
        if !problems.is_empty() {
            tracing::error!(?problems, "ledger invariant check failed");
        }
        let _ = self.events.send(WalletEvent::BalanceChanged);
        Ok(())
    }
}

fn lnurl_error(e: allod_lnurl::LnurlError) -> WalletError {
    match e {
        allod_lnurl::LnurlError::Service(m) => WalletError::PaymentFailed(format!("LNURL: {m}")),
        other => WalletError::BadRequest(other.to_string()),
    }
}

fn bad_input(e: BackendError) -> WalletError {
    match e {
        BackendError::InvalidRequest(m) => WalletError::BadRequest(m),
        other => WalletError::Backend(other),
    }
}

#[cfg(test)]
mod tests;
