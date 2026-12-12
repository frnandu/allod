//! Just-in-time receive without asking (SPEC §7.4). An invoice normally rides the node's
//! own channels. When they cannot take the amount and the owner allows it (Settings →
//! Lightning → Liquidity), the invoice goes through an LSPS2 channel instead: the LSP opens
//! a channel when it is paid and takes its fee out of the payment. Every invoice Allod makes
//! goes through this decision (Receive, NWC `make_invoice`/`receive`, Lightning addresses),
//! so nobody has to know about JIT for a payment to arrive.
//!
//! When a channel is needed but cannot be had (amount below the JIT minimum, no LSP answers,
//! a fee above the owner's limit), the invoice is refused instead of being handed out to
//! fail at the payer.

use std::future::Future;
use std::pin::Pin;

use super::{WalletError, JIT_MIN_RECEIVE_MSAT};

/// Whether an invoice may, must or must not use a just-in-time channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum JitMode {
    /// A channel only when the node's own cannot take the amount (the default).
    #[default]
    Auto,
    /// Always (the caller asked for it).
    Always,
    /// Never: the caller opted out.
    Never,
}

impl JitMode {
    /// From an optional `jit` flag of the API or NWC: left out means automatic.
    pub fn from_flag(flag: Option<bool>) -> Self {
        match flag {
            None => JitMode::Auto,
            Some(true) => JitMode::Always,
            Some(false) => JitMode::Never,
        }
    }
}

/// The owner's limit on what an automatic channel may cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JitPolicy {
    /// Share of the payment, parts per million.
    pub max_fee_ppm: u64,
    /// Absolute cap, msat.
    pub max_fee_msat: u64,
}

impl JitPolicy {
    /// The most an automatic channel may cost for a payment of `amount_msat`.
    pub fn limit_msat(&self, amount_msat: u64) -> u64 {
        let share = u128::from(amount_msat) * u128::from(self.max_fee_ppm) / 1_000_000;
        u64::try_from(share).unwrap_or(u64::MAX).min(self.max_fee_msat)
    }
}

/// The cheapest LSP offer for a payment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JitOffer {
    pub fee_msat: u64,
    /// When the LSP stops honouring the offer (unix seconds); the invoice expires before.
    pub valid_until: i64,
    /// The LSP's name, for messages.
    pub lsp: String,
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the wallet asks about automatic channels: the owner's policy and the LSPs' offers.
/// Implemented by the domain service, which keeps the Liquidity settings.
pub trait JitAdvisor: Send + Sync {
    /// The policy, or `None` when automatic channels are off or no LSP is in use.
    fn policy(&self) -> BoxFuture<'_, Option<JitPolicy>>;
    /// The cheapest offer for `amount_msat`, or why there is none.
    fn offer(&self, amount_msat: u64) -> BoxFuture<'_, Result<JitOffer, String>>;
    /// The LSPs in use (`pubkey@host:port`), which the node stays connected to.
    fn lsps(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }
}

/// How an invoice for an amount will be received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceivePlan {
    /// Over the node's own channels.
    Channels { inbound_msat: u64 },
    /// Through a just-in-time channel. `fee_msat` and `valid_until` are known when the
    /// LSPs were asked (automatic channels, or a caller's fee cap); ldk-node then picks
    /// the cheapest offer itself, under its global fee limit.
    Jit { inbound_msat: u64, fee_msat: Option<u64>, valid_until: Option<i64>, lsp: Option<String> },
}

impl ReceivePlan {
    pub fn is_jit(&self) -> bool {
        matches!(self, ReceivePlan::Jit { .. })
    }
}

/// Room kept above the amount before the node's channels are trusted to take a payment:
/// a payer splits it over routes that do not always line up with what each channel can
/// still receive. 1%, at least 1,000 sats.
pub fn inbound_margin_msat(amount_msat: u64) -> u64 {
    (amount_msat / 100).max(1_000_000)
}

/// "21,000 sats" for messages.
pub(crate) fn sats(msat: u64) -> String {
    let s = (msat / 1_000).to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} sats")
}

/// The automatic decision once the node's inbound is known and short.
pub(crate) fn short_inbound_error(amount_msat: u64, inbound_msat: u64, why: &str) -> WalletError {
    WalletError::InsufficientInbound(format!(
        "this node can receive at most {} over its channels, not {}, and {why}",
        sats(inbound_msat),
        sats(amount_msat),
    ))
}

/// Why an amount below the JIT minimum cannot get a channel.
pub(crate) fn below_minimum() -> String {
    format!("a just-in-time channel needs a payment of at least {}", sats(JIT_MIN_RECEIVE_MSAT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_limit_is_the_smaller_of_share_and_cap() {
        let p = JitPolicy { max_fee_ppm: 50_000, max_fee_msat: 10_000_000 };
        // 5% of 100,000 sats is 5,000 sats.
        assert_eq!(p.limit_msat(100_000_000), 5_000_000);
        // 5% of 1M sats is 50,000 sats: capped at 10,000.
        assert_eq!(p.limit_msat(1_000_000_000), 10_000_000);
        assert_eq!(p.limit_msat(0), 0);
        assert_eq!(p.limit_msat(u64::MAX), 10_000_000);
    }

    #[test]
    fn margin_and_flags() {
        assert_eq!(inbound_margin_msat(10_000_000), 1_000_000);
        assert_eq!(inbound_margin_msat(1_000_000_000), 10_000_000);
        assert_eq!(JitMode::from_flag(None), JitMode::Auto);
        assert_eq!(JitMode::from_flag(Some(true)), JitMode::Always);
        assert_eq!(JitMode::from_flag(Some(false)), JitMode::Never);
        assert_eq!(sats(21_000_000), "21,000 sats");
        assert_eq!(sats(999_999), "999 sats");
        assert_eq!(sats(1_234_567_000), "1,234,567 sats");
    }
}
