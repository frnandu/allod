//! Gateways Allod rents and pays for itself (SPEC §12.8): what LNVPS and Sovereign Hybrid
//! Compute purchases share.
//!
//! A purchase is a sequence of steps kept on the gateway row (`provider_data`), so a
//! restart resumes where it stopped. Each provider runs its own steps ([`Rented::advance`]);
//! the loop around them, the retry backoff, paying a recorded invoice from Main, running
//! the setup script over SSH, the fiat caps and the expiry alerts are shared here.

use std::future::Future;
use std::net::Ipv4Addr;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::json;

use super::{lnvps, now, shc, ssh, store, DomainError, DomainService, Gateway};
use crate::wallet::{fee_reserve_msat, PayRequest, Tx, WalletError};

/// The SSH key Allod logs in to its gateways with.
const SSH_SECRET: &str = "gateway_ssh";
/// Renew this long before the paid time ends (less for short terms: half the term).
pub(super) const RENEW_BEFORE_SECS: i64 = 3 * 86_400;
/// After a failed payment, wait this long before asking for a new invoice.
pub(super) const PAY_RETRY_SECS: i64 = 600;
/// How often a running gateway's expiry is read again from its provider.
pub(super) const REFRESH_SECS: i64 = 6 * 3600;
/// After a failed step, wait this long before running it again; doubled after every
/// further failure, up to [`STEP_RETRY_MAX_SECS`].
const STEP_RETRY_SECS: i64 = 60;
const STEP_RETRY_MAX_SECS: i64 = 900;

/// `ip` if it is a globally reachable IPv4. The setup script carries the gateway's
/// WireGuard private key, so provider data must not point SSH (or the tunnel) at this host
/// or its local network. It cannot tell whose public server an address is: that still
/// rests on the provider. `allow_local` (the regtest/tests flag,
/// [`DomainConfig::lnurl_http`]) admits mock servers on the loopback.
pub(super) fn public_ipv4(ip: &str, allow_local: bool) -> Option<String> {
    let ip: Ipv4Addr = ip.trim().parse().ok()?;
    (allow_local || allod_lnurl::is_public_ip(ip.into())).then(|| ip.to_string())
}

/// The first public IPv4 among a server's addresses. `None` while the provider has not
/// assigned an IPv4 yet; an error when it lists only private ones, so the owner sees why
/// the gateway waits (the step is tried again and asks the provider anew).
pub(super) fn server_ipv4(ips: &[String], allow_local: bool) -> Result<Option<String>, String> {
    if let Some(ip) = ips.iter().find_map(|ip| public_ipv4(ip, allow_local)) {
        return Ok(Some(ip));
    }
    match ips.iter().find(|ip| ip.parse::<Ipv4Addr>().is_ok()) {
        Some(ip) => Err(format!("the provider lists no public IPv4 for the server, only {ip}")),
        None => Ok(None),
    }
}

/// The first IPv6 among a server's addresses.
pub(super) fn server_ipv6(ips: &[String]) -> Option<&str> {
    ips.iter().map(String::as_str).find(|ip| ip.contains(':'))
}

/// How long to wait before the next try after `failures` failures in a row.
pub(super) fn step_backoff(failures: u32) -> i64 {
    let n = failures.saturating_sub(1).min(10);
    (STEP_RETRY_SECS << n).min(STEP_RETRY_MAX_SECS)
}

/// Where a purchase stands; flattened into each provider's progress, so the stored JSON
/// keeps these as top-level fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Run {
    pub step: String,
    /// When the current step started (shown with how long it usually takes).
    #[serde(default)]
    pub step_since: i64,
    /// Failures of the current step in a row, and when it runs again after the last one.
    #[serde(default)]
    pub failures: u32,
    #[serde(default)]
    pub next_try_at: i64,
}

/// At most `amount` of `currency` per payment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FiatCap {
    pub currency: String,
    pub amount: f64,
}

/// A provider whose servers Allod buys, pays and renews.
pub(super) trait Rented: Serialize + DeserializeOwned + Default + Send + Sync {
    /// Shown to the owner and in logs.
    const NAME: &'static str;
    fn run(&mut self) -> &mut Run;
    /// Sets the fiat cap, and makes a payment that waited on the old one try again now.
    fn set_cap(&mut self, cap: Option<FiatCap>);
    /// Sats a recorded invoice asks that Main cannot pay: the owner pays it from another
    /// wallet, or adds funds to Main.
    fn needs_funds(&self) -> Option<u64>;
    /// The owner paid (or will pay) this step's invoices from another wallet: Main must
    /// not pay them. Cleared once the provider has the payment.
    fn set_pay_externally(&mut self, on: bool);
    /// Runs the steps that can run now.
    fn advance<'a>(
        svc: &'a DomainService,
        g: &'a Gateway,
        p: &'a mut Self,
    ) -> impl Future<Output = Result<(), String>> + Send + 'a;
}

/// What a recorded invoice's payment from Main looks like now.
pub(super) enum Sent {
    /// Never started (or started but lost before Lightning saw it).
    No,
    /// In flight or settled; the provider records it shortly.
    Yes(Box<Tx>),
    /// Failed for good: the invoice may be replaced.
    Failed(String),
}

impl DomainService {
    /// Advances every gateway Allod rents (buying, setting up, renewing).
    pub(super) async fn rented_upkeep(&self) {
        let Ok(_buying) = self.buying.try_lock() else { return };
        let Ok(gateways) = store::list_gateways(&self.pool).await else { return };
        let mut active = false;
        for g in gateways {
            active |= match g.provider.as_str() {
                lnvps::PROVIDER => self.upkeep_one::<lnvps::Progress>(&g).await,
                shc::PROVIDER => self.upkeep_one::<shc::Progress>(&g).await,
                _ => false,
            };
        }
        self.rented_active.store(active, std::sync::atomic::Ordering::Relaxed);
    }

    /// One pass over one gateway; true while it is mid-purchase.
    async fn upkeep_one<P: Rented>(&self, g: &Gateway) -> bool {
        let mut p: P = g
            .provider_data
            .as_deref()
            .and_then(|d| serde_json::from_str(d).ok())
            .unwrap_or_default();
        let before = serde_json::to_string(&p).unwrap_or_default();
        let step_before = p.run().step.clone();
        let t = now();
        if p.run().step_since == 0 {
            p.run().step_since = t;
        }
        // A failed step waits for its retry time; the last error stays shown meanwhile.
        let error = if p.run().next_try_at > t {
            g.error.clone()
        } else {
            match P::advance(self, g, &mut p).await {
                Ok(()) => {
                    p.run().failures = 0;
                    p.run().next_try_at = 0;
                    None
                }
                Err(e) => {
                    let r = p.run();
                    r.failures += 1;
                    r.next_try_at = now() + step_backoff(r.failures);
                    tracing::warn!(gateway = g.id, provider = P::NAME, error = %e, failures = r.failures, retry_in = r.next_try_at - now(), "rented gateway");
                    Some(e)
                }
            }
        };
        let step = p.run().step.clone();
        if step != step_before {
            tracing::info!(gateway = g.id, provider = P::NAME, from = %step_before, to = %step, "rented gateway: next step");
            let r = p.run();
            r.step_since = now();
            r.failures = 0;
            r.next_try_at = 0;
            self.trigger();
        }
        let after = serde_json::to_string(&p).unwrap_or_default();
        if after != before || error != g.error {
            let _ = sqlx::query("UPDATE gateways SET provider_data = $1, error = $2 WHERE id = $3")
                .bind(after)
                .bind(&error)
                .bind(g.id)
                .execute(&self.pool)
                .await;
        }
        if step == "done" || step == "renew" {
            // A renewal Main cannot pay is no error (the invoice waits for another wallet),
            // but the owner must hear about it like one.
            let alert = error.clone().or_else(|| {
                p.needs_funds().map(|sats| {
                    format!(
                        "Main does not have the {sats} sats it costs; add funds or pay the invoice from another wallet"
                    )
                })
            });
            self.gateway_alerts(g.id, P::NAME, &step, alert.as_deref()).await;
        }
        // Mid-purchase: the next step (or the retry of a failed one) comes soon.
        step != "done"
    }

    /// Sets the fiat cap of a rented gateway (first payment and renewals); `None` goes
    /// back to the sats caps.
    pub async fn gateway_set_cap(&self, id: i64, cap: Option<FiatCap>) -> Result<(), DomainError> {
        let cap = match cap {
            Some(c) => {
                if !(c.amount.is_finite() && c.amount > 0.0) || c.currency.trim().len() != 3 {
                    return Err(DomainError::BadRequest(
                        "the cap is an amount and a 3-letter currency".into(),
                    ));
                }
                Some(FiatCap { currency: c.currency.trim().to_ascii_uppercase(), amount: c.amount })
            }
            None => None,
        };
        self.change_progress(id, true, |p| {
            p.set_cap(cap.clone());
            p.run().next_try_at = 0;
        })
        .await
    }

    /// The owner paid the waiting invoice from another wallet (`on`), or wants Main to pay
    /// after all (`!on`). While on, Allod pays nothing of this step from Main and waits for
    /// the provider to see the payment.
    pub async fn gateway_pay_externally(&self, id: i64, on: bool) -> Result<(), DomainError> {
        self.change_progress(id, false, |p| {
            p.set_pay_externally(on);
            p.run().next_try_at = 0;
        })
        .await
    }

    /// Changes a rented gateway's stored progress, between upkeep passes (which hold
    /// `buying` and write the whole progress back).
    async fn change_progress(
        &self,
        id: i64,
        clear_error: bool,
        f: impl Fn(&mut dyn RentedChange),
    ) -> Result<(), DomainError> {
        let _buying = self.buying.lock().await;
        let g = store::gateway(&self.pool, id).await?.ok_or_else(|| super::not_found("gateway"))?;
        let data = match g.provider.as_str() {
            lnvps::PROVIDER => changed::<lnvps::Progress>(&g, &f),
            shc::PROVIDER => changed::<shc::Progress>(&g, &f),
            _ => {
                return Err(DomainError::BadRequest(
                    "only gateways Allod rents are paid by Allod".into(),
                ))
            }
        };
        let sql = if clear_error {
            "UPDATE gateways SET provider_data = $1, error = NULL WHERE id = $2"
        } else {
            "UPDATE gateways SET provider_data = $1 WHERE id = $2"
        };
        sqlx::query(sql).bind(data).bind(id).execute(&self.pool).await?;
        self.trigger();
        Ok(())
    }

    pub(super) fn ssh_key(&self) -> Result<String, DomainError> {
        if let Some(k) = self.secrets.read(SSH_SECRET)? {
            return Ok(k.to_string());
        }
        let k = ssh::new_key().map_err(DomainError::Internal)?;
        self.secrets.write(SSH_SECRET, &k)?;
        Ok(k)
    }

    /// A fiat cap in sats now, at the average exchange rate. No rate, no payment.
    pub(super) async fn fiat_cap_sats(&self, c: &FiatCap) -> Result<u64, String> {
        let price = self
            .btc_price(&c.currency)
            .await
            .map_err(|e| format!("cannot convert the cap of {} {}: {e}", c.amount, c.currency))?;
        Ok((c.amount / price * 100_000_000.0).floor() as u64)
    }

    /// The price of one bitcoin in `currency`: the average of the rate sources.
    pub(super) async fn btc_price(&self, currency: &str) -> Result<f64, String> {
        let fiat = self.fiat.get().ok_or("no exchange rates here")?;
        let price = fiat.price(&currency.to_ascii_uppercase()).await.map_err(|e| e.to_string())?;
        if !(price.is_finite() && price > 0.0) {
            return Err("the exchange rate is not usable".into());
        }
        Ok(price)
    }

    pub(super) async fn set_gateway(
        &self,
        id: i64,
        provider_ref: Option<&str>,
        ipv4: Option<&str>,
        ipv6: Option<&str>,
        expires_at: Option<i64>,
    ) {
        let _ = sqlx::query(
            "UPDATE gateways SET provider_ref = COALESCE($1, provider_ref), ipv4 = COALESCE($2, ipv4), \
             ipv6 = COALESCE($3, ipv6), expires_at = COALESCE($4, expires_at), \
             state = CASE WHEN state = 'expired' AND $4 > $5 THEN 'setup' ELSE state END WHERE id = $6",
        )
        .bind(provider_ref)
        .bind(ipv4)
        .bind(ipv6)
        .bind(expires_at)
        .bind(now())
        .bind(id)
        .execute(&self.pool)
        .await;
    }

    /// Marks a gateway expired once its paid time is over.
    pub(super) async fn mark_expired(&self, g: &Gateway) {
        if g.expires_at.is_some_and(|e| now() > e) && g.state != "expired" {
            let _ = sqlx::query("UPDATE gateways SET state = 'expired' WHERE id = $1")
                .bind(g.id)
                .execute(&self.pool)
                .await;
        }
    }

    /// Runs the gateway setup script on the server over SSH as `user`. Returns the
    /// server's host key, to pin for later logins.
    pub(super) async fn run_setup(
        &self,
        g: &Gateway,
        user: &str,
        host_key: Option<&str>,
    ) -> Result<Option<String>, String> {
        let ip = g.ipv4.as_deref().ok_or("no IPv4 yet")?;
        // Again here: the row may be older than the check in the provision step.
        let ip = public_ipv4(ip, self.cfg.lnurl_http)
            .ok_or("the gateway's IPv4 is not a public address")?;
        let script = self.setup_script(g.id).await.map_err(|e| e.to_string())?;
        let key = self.ssh_key().map_err(|e| e.to_string())?;
        let command = if user == "root" { "sh -s" } else { "sudo sh -s" };
        tracing::info!(
            gateway = g.id,
            ip = ip.as_str(),
            user,
            "running the gateway setup over SSH"
        );
        let out = ssh::run(ip.as_str(), user, &key, host_key, command, script.as_bytes()).await?;
        if out.exit != Some(0) {
            let code = out.exit.map_or("no exit code".into(), |c| format!("exit {c}"));
            return Err(format!(
                "the setup script failed ({code}): {}",
                out.output.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default()
            ));
        }
        // A running gateway's tunnel may reconnect before this script finishes. Keep
        // its active state during an upgrade; only a new gateway waits for first contact.
        let _ =
            sqlx::query("UPDATE gateways SET state = 'setup' WHERE id = $1 AND state != 'active'")
                .bind(g.id)
                .execute(&self.pool)
                .await;
        self.trigger();
        tracing::info!(
            gateway = g.id,
            ip = ip.as_str(),
            "gateway set up; payments can go through it"
        );
        Ok(host_key.map(str::to_string).or(out.host_key))
    }

    /// Upgrade managed gateways whenever the setup script gains a feature. This also
    /// revokes the last VPN device when an older script lacks peer removal.
    pub(super) async fn needs_setup_again(&self, g: &Gateway, script_version: u32) -> bool {
        script_version < super::gateway::SCRIPT_VERSION && g.ipv4.is_some()
    }

    /// Where Main's payment of a recorded `invoice` stands. A wallet call can fail after
    /// submitting Lightning, so every pending attempt is reconciled before an invoice is
    /// called unpaid.
    pub(super) async fn sent_state(&self, tx: Option<&str>, invoice: &str) -> Result<Sent, String> {
        let wallet = self.wallet.get().cloned().ok_or("the wallet is not running yet")?;
        wallet.reconcile().await.map_err(|e| format!("reconciling the payment failed: {e}"))?;
        let found = match tx {
            Some(id) => match wallet.transaction(id).await {
                Ok(tx) => Some(tx),
                Err(WalletError::NotFound) => None,
                Err(e) => return Err(format!("reading the payment failed: {e}")),
            },
            None => wallet
                .outgoing_transaction_for_invoice(invoice, None)
                .await
                .map_err(|e| format!("finding the payment failed: {e}"))?,
        };
        Ok(match found {
            Some(t) if t.state == "FAILED" => {
                Sent::Failed(t.failure_reason.unwrap_or_else(|| "payment failed".into()))
            }
            Some(t) => Sent::Yes(Box::new(t)),
            None => Sent::No,
        })
    }

    /// Main cannot pay `amount_msat` with the fee reserve the wallet holds back for it
    /// (the same rule the wallet applies before it pays).
    pub(super) async fn main_short(&self, amount_msat: u64) -> Result<bool, String> {
        let wallet = self.wallet.get().cloned().ok_or("the wallet is not running yet")?;
        let balance = wallet
            .balance(None)
            .await
            .map_err(|e| format!("reading Main's balance failed: {e}"))?;
        let need = amount_msat.saturating_add(fee_reserve_msat(amount_msat, None));
        Ok(balance < i64::try_from(need).unwrap_or(i64::MAX))
    }

    /// Pays a recorded invoice from Main; returns our transaction id. On an error the
    /// caller keeps the invoice: submission may have reached Lightning before the wallet
    /// stored it, and [`Self::sent_state`] finds out. [`WalletError::InsufficientBalance`]
    /// is refused before anything is sent.
    pub(super) async fn send_invoice(
        &self,
        invoice: &str,
        who: &str,
        comment: &str,
    ) -> Result<String, WalletError> {
        let wallet = self
            .wallet
            .get()
            .cloned()
            .ok_or_else(|| WalletError::Internal("the wallet is not running yet".into()))?;
        let tx = wallet
            .pay(PayRequest {
                app_id: None,
                payment: invoice.to_string(),
                metadata: Some(
                    json!({"recipient_data": {"identifier": who}, "comment": comment}).to_string(),
                ),
                ..Default::default()
            })
            .await?;
        Ok(tx.public_id)
    }

    /// Alerts the owner about a gateway's paid time (SPEC §8.9): 7 and 2 days before it
    /// ends when it does not renew itself, when it has ended, and when automatic renewal
    /// fails. Keys carry the paid-until time, so a renewal starts afresh and clears the old
    /// alerts.
    pub(super) async fn gateway_alerts(
        &self,
        id: i64,
        name: &str,
        step: &str,
        error: Option<&str>,
    ) {
        let Ok(Some(g)) = store::gateway(&self.pool, id).await else { return };
        let Some(exp) = g.expires_at else { return };
        let prefix = format!("gateway:{id}:");
        let current = format!("{prefix}{exp}:");
        let _ = crate::alerts::resolve_except(&self.pool, &prefix, &current).await;
        let served: Vec<String> = store::list_domains(&self.pool)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|d| d.gateway_id == Some(id))
            .map(|d| d.name)
            .collect();
        let serves = if served.is_empty() {
            String::new()
        } else {
            format!(" It serves {}.", served.join(", "))
        };
        let label = g.label.clone();
        let url = Some("/settings/gateways");
        let left = exp - now();
        let raise = |key: &'static str, title: String, body: String| {
            let pool = self.pool.clone();
            let key = format!("{current}{key}");
            async move {
                let _ = crate::alerts::raise(&pool, &key, "gateway", &title, &body, url).await;
            }
        };
        if step == "renew" {
            if let Some(e) = error {
                raise(
                    "renew_failed",
                    format!("Gateway {label}: automatic renewal failed"),
                    format!(
                        "{e}.{serves} Check the cap and Main's balance in Settings → Gateways."
                    ),
                )
                .await;
            }
        }
        if left <= 0 {
            raise(
                "expired",
                format!("Gateway {label} has expired"),
                format!(
                    "Payments through it stop.{serves} Renew it soon: after a grace period {name} deletes the server and its IP changes."
                ),
            )
            .await;
            return;
        }
        // With automatic renewal, only a renewal that keeps failing warns (above).
        if g.auto_renew {
            return;
        }
        let days = (left + 86_399) / 86_400;
        for (limit, key) in [(2 * 86_400, "2d"), (7 * 86_400, "7d")] {
            if left <= limit {
                raise(
                    key,
                    format!(
                        "Gateway {label} expires in {days} day{}",
                        if days == 1 { "" } else { "s" }
                    ),
                    format!(
                        "Renew it, or turn on automatic renewal, in Settings → Gateways.{serves}"
                    ),
                )
                .await;
                break;
            }
        }
    }
}

/// What an owner's change may touch in any provider's progress.
pub(super) trait RentedChange {
    fn run(&mut self) -> &mut Run;
    fn set_cap(&mut self, cap: Option<FiatCap>);
    fn set_pay_externally(&mut self, on: bool);
}

impl<P: Rented> RentedChange for P {
    fn run(&mut self) -> &mut Run {
        Rented::run(self)
    }
    fn set_cap(&mut self, cap: Option<FiatCap>) {
        Rented::set_cap(self, cap)
    }
    fn set_pay_externally(&mut self, on: bool) {
        Rented::set_pay_externally(self, on)
    }
}

fn changed<P: Rented>(g: &Gateway, f: &dyn Fn(&mut dyn RentedChange)) -> String {
    let mut p: P =
        g.provider_data.as_deref().and_then(|d| serde_json::from_str(d).ok()).unwrap_or_default();
    f(&mut p);
    serde_json::to_string(&p).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_step_waits_longer_each_time() {
        let waits: Vec<i64> = (1..=6).map(step_backoff).collect();
        assert_eq!(waits, [60, 120, 240, 480, 900, 900]);
        assert_eq!(step_backoff(u32::MAX), STEP_RETRY_MAX_SECS);
    }

    #[test]
    fn only_a_public_ipv4_reaches_the_gateway() {
        assert_eq!(public_ipv4("64.23.159.177", false).as_deref(), Some("64.23.159.177"));
        assert_eq!(public_ipv4(" 64.23.159.177 ", false).as_deref(), Some("64.23.159.177"));
        for bad in [
            "127.0.0.1",
            "10.0.0.5",
            "192.168.1.1",
            "172.16.0.9",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "::1",
            "example.com",
            "",
        ] {
            assert!(public_ipv4(bad, false).is_none(), "{bad}");
        }
        // regtest/tests: mock servers on the loopback are admitted.
        assert_eq!(public_ipv4("127.0.0.1", true).as_deref(), Some("127.0.0.1"));
        assert!(public_ipv4("example.com", true).is_none());
    }

    #[test]
    fn a_servers_public_ipv4_is_picked_among_its_addresses() {
        let ips = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let both = ips(&["2a13:2c0::1", "10.0.0.5", "64.23.159.177"]);
        assert_eq!(server_ipv4(&both, false).unwrap().as_deref(), Some("64.23.159.177"));
        assert_eq!(server_ipv6(&both), Some("2a13:2c0::1"));
        // Not assigned yet: wait. Only a private one: say so.
        assert_eq!(server_ipv4(&ips(&["2a13:2c0::1"]), false), Ok(None));
        assert_eq!(server_ipv4(&[], false), Ok(None));
        assert!(server_ipv4(&ips(&["10.0.0.5"]), false).unwrap_err().contains("10.0.0.5"));
    }
}
