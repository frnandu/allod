//! LNURL-pay for Lightning addresses on served domains (SPEC §12): who an address pays
//! (Main, an account, or another wallet over Nostr Wallet Connect), its payRequest, the
//! callback's invoice and LUD-21 verify. The HTTP routes are in `allod-api`; zap receipts
//! are published by `allod-nwc`.

use std::collections::HashMap;

use allod_lnurl::server;
use serde_json::{json, Value};

use super::{external_nwc, store, DomainService};
use crate::wallet::InvoiceRequest;

/// How long an LNURL invoice stays payable.
const INVOICE_EXPIRY_SECS: u32 = 3_600;

/// An address that answers: `username@domain`, paying into `app_id` (`None`: Main), or
/// into another wallet when `external_nwc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LnurlTarget {
    /// The `ln_addresses` row, for the address's prism splits.
    pub address_id: i64,
    pub app_id: Option<i64>,
    pub external_nwc: bool,
    pub username: String,
    pub domain: String,
}

impl LnurlTarget {
    pub fn address(&self) -> String {
        format!("{}@{}", self.username, self.domain)
    }

    fn metadata(&self) -> String {
        server::metadata(&self.address(), &format!("Sats for {}", self.address()))
    }
}

/// An LNURL failure: the HTTP status and the reason in the LNURL error body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LnurlFailure {
    pub status: u16,
    pub reason: String,
}

impl LnurlFailure {
    fn new(status: u16, reason: impl Into<String>) -> Self {
        LnurlFailure { status, reason: reason.into() }
    }
    pub fn body(&self) -> Value {
        server::error(&self.reason)
    }
}

/// The domain of a `Host` header: lowercase, without port or trailing dot.
fn host_domain(host: &str) -> String {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    match h.rsplit_once(':') {
        Some((d, p)) if p.chars().all(|c| c.is_ascii_digit()) => d.to_string(),
        _ => h,
    }
}

impl DomainService {
    /// Who `username` at `host` pays, if that address exists on a served domain.
    pub async fn lnurl_target(&self, host: &str, username: &str) -> Option<LnurlTarget> {
        let d = store::domain_by_name(&self.pool, &host_domain(host)).await.ok()??;
        if !d.served() {
            return None;
        }
        let username = username.to_ascii_lowercase();
        let a = store::addresses(&self.pool, Some(d.id))
            .await
            .ok()?
            .into_iter()
            .find(|a| a.username == username && a.lnurl)?;
        Some(LnurlTarget {
            address_id: a.id,
            app_id: a.app_id,
            external_nwc: a.external_nwc,
            username,
            domain: d.name,
        })
    }

    fn base_url(&self, domain: &str) -> String {
        let scheme = if self.cfg.lnurl_http { "http" } else { "https" };
        format!("{scheme}://{domain}")
    }

    /// The payRequest at `/.well-known/lnurlp/{username}` (LUD-16).
    pub async fn lnurl_pay_request(
        &self,
        host: &str,
        username: &str,
    ) -> Result<Value, LnurlFailure> {
        let t = self
            .lnurl_target(host, username)
            .await
            .ok_or_else(|| LnurlFailure::new(404, "no such Lightning address"))?;
        let callback = format!("{}/lnurlp/{}/callback", self.base_url(&t.domain), t.username);
        // Also for another wallet's address: Allod watches those zap invoices itself.
        let zap = self.apps.get().and_then(|a| a.zap_key().ok()).map(|k| k.public_hex);
        Ok(server::pay_request(&callback, &t.metadata(), zap.as_deref()))
    }

    /// The callback: checks the request and answers `{pr, routes, verify}` with an
    /// invoice owned by the address's account.
    pub async fn lnurl_callback(
        &self,
        host: &str,
        username: &str,
        q: &HashMap<String, String>,
    ) -> Result<Value, LnurlFailure> {
        let t = self
            .lnurl_target(host, username)
            .await
            .ok_or_else(|| LnurlFailure::new(404, "no such Lightning address"))?;
        // The key the payRequest announced (and signs receipts with): zap requests must
        // name it, so Allod never attests a zap of someone else.
        let zap = self.apps.get().and_then(|a| a.zap_key().ok()).map(|k| k.public_hex);
        let c = server::parse_callback(q, zap.as_deref()).map_err(|e| LnurlFailure::new(400, e))?;
        if t.external_nwc {
            return self.external_callback(&t, &c).await;
        }
        let wallet =
            self.wallet.get().ok_or_else(|| LnurlFailure::new(503, "the wallet is starting"))?;
        let _mint = self
            .lnurl_invoice_lock
            .try_lock()
            .map_err(|_| LnurlFailure::new(503, "invoice creation is busy; try again"))?;
        let admitted = wallet.admit_lnurl_invoice(t.address_id).await.map_err(|e| {
            tracing::warn!(address = %t.address(), error = %e, "LNURL: cannot check invoice quota");
            LnurlFailure::new(500, "could not check invoice capacity")
        })?;
        if !admitted {
            return Err(LnurlFailure::new(
                429,
                "too many unpaid invoices; try again after one expires",
            ));
        }
        let metadata = t.metadata();
        // What the invoice records, so the prism worker knows which address was paid.
        let mut record = c.record();
        if let Some(m) = record.as_object_mut() {
            m.insert("lightning_address".into(), json!(t.address()));
            m.insert("ln_address_id".into(), json!(t.address_id));
        }
        let tx = wallet
            .create_invoice(InvoiceRequest {
                app_id: t.app_id,
                ln_address_id: Some(t.address_id),
                amount_msat: Some(c.amount_msat),
                description: c.note().unwrap_or_else(|| format!("Payment to {}", t.address())),
                description_hash: Some(c.description_hash(&metadata)),
                expiry_secs: Some(INVOICE_EXPIRY_SECS),
                metadata: Some(record.to_string()),
                ..Default::default()
            })
            .await
            .map_err(|e| {
                tracing::warn!(address = %t.address(), error = %e, "LNURL: no invoice");
                match e {
                    // The payer learns the amount cannot be received, not the node's
                    // liquidity or the LSP's price.
                    crate::wallet::WalletError::InsufficientInbound(_) => LnurlFailure::new(
                        400,
                        "this address cannot receive that amount right now; try a smaller one",
                    ),
                    _ => LnurlFailure::new(500, "could not create an invoice"),
                }
            })?;
        let pr = tx.payment_request.unwrap_or_default();
        let hash = tx.payment_hash.unwrap_or_default();
        Ok(json!({
            "pr": pr,
            "routes": [],
            "verify": format!("{}/lnurlp/{}/verify/{hash}", self.base_url(&t.domain), t.username),
        }))
    }

    /// The callback of an address paid by another wallet: that wallet makes the invoice,
    /// committing to the zap request for a zap (NIP-57) or to the metadata (LUD-06). The
    /// invoice is checked (when this node can decode it) and kept, for LUD-21 and for the
    /// zap receipt once the other wallet says it is paid.
    async fn external_callback(
        &self,
        t: &LnurlTarget,
        c: &server::Callback,
    ) -> Result<Value, LnurlFailure> {
        let uri = self.external_nwc_of(t.address_id).ok_or_else(|| {
            tracing::warn!(address = %t.address(), "LNURL: the external wallet's link is missing");
            LnurlFailure::new(503, "this address's wallet is not configured")
        })?;
        let admitted = self.admit_external_invoice(t.address_id).await.map_err(|e| {
            tracing::warn!(address = %t.address(), error = %e, "LNURL: cannot check invoice quota");
            LnurlFailure::new(500, "could not check invoice capacity")
        })?;
        if !admitted {
            return Err(LnurlFailure::new(
                429,
                "too many unpaid invoices; try again after one expires",
            ));
        }
        let metadata = t.metadata();
        let hash = c.description_hash(&metadata);
        // What the hash commits to: the zap request for a zap, else the metadata.
        let committed = c.zap_request.clone().unwrap_or(metadata);
        let note = c.note().unwrap_or_else(|| format!("Payment to {}", t.address()));
        // Some wallets ignore `description_hash` and hash the `description` they get
        // (coinos): those are sent the committed text itself, so their hash is right.
        // Learned per address on the first mismatch.
        let mut verbatim = self.external_verbatim.lock().unwrap().contains(&t.address_id);
        let mut inv = loop {
            let description = if verbatim { committed.as_str() } else { note.as_str() };
            let mut inv = external_nwc::make_invoice(
                &uri,
                c.amount_msat,
                description,
                &hash,
                INVOICE_EXPIRY_SECS,
            )
            .await
            .map_err(|e| {
                tracing::warn!(address = %t.address(), error = %e, "LNURL: the external wallet made no invoice");
                LnurlFailure::new(502, "the receiving wallet could not create an invoice")
            })?;
            // The payer's wallet refuses an invoice for another amount or description;
            // so would a zap client. Say so here rather than hand out one that cannot
            // be paid.
            let Some(d) = self.decode_external(&inv.invoice).await else { break inv };
            let wrong_amount = d.amount_msat.is_some_and(|a| a != c.amount_msat);
            let wrong_hash =
                !d.description_hash.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&hash));
            if !wrong_amount && !wrong_hash {
                inv.payment_hash = d.payment_hash;
                break inv;
            }
            tracing::warn!(
                address = %t.address(), wrong_amount, wrong_hash, verbatim,
                want = %hash, got = ?d.description_hash,
                "LNURL: the external wallet's invoice does not match"
            );
            if wrong_hash && !wrong_amount && !verbatim {
                verbatim = true;
                continue;
            }
            return Err(LnurlFailure::new(
                502,
                "the receiving wallet made an invoice that does not match the request",
            ));
        };
        if verbatim {
            self.external_verbatim.lock().unwrap().insert(t.address_id);
        }
        inv.payment_hash = inv.payment_hash.to_ascii_lowercase();
        let mut out = json!({"pr": inv.invoice, "routes": []});
        if inv.payment_hash.is_empty() {
            // Neither the wallet nor this node said which payment it is: no LUD-21, no zap
            // receipt.
            return Ok(out);
        }
        if let Err(e) = self
            .record_external_invoice(
                t.address_id,
                &inv,
                c.amount_msat,
                &hash,
                c.zap_request.as_deref(),
                INVOICE_EXPIRY_SECS,
            )
            .await
        {
            tracing::warn!(address = %t.address(), error = %e, "LNURL: cannot keep the external invoice");
        }
        out["verify"] = json!(format!(
            "{}/lnurlp/{}/verify/{}",
            self.base_url(&t.domain),
            t.username,
            inv.payment_hash
        ));
        Ok(out)
    }

    async fn decode_external(&self, invoice: &str) -> Option<allod_ln::types::DecodedInvoice> {
        let w = self.wallet.get()?;
        tokio::time::timeout(std::time::Duration::from_secs(5), w.node().decode_invoice(invoice))
            .await
            .ok()?
            .ok()
    }

    /// LUD-21: whether the address's invoice with `payment_hash` is paid.
    pub async fn lnurl_verify(
        &self,
        host: &str,
        username: &str,
        payment_hash: &str,
    ) -> Result<Value, LnurlFailure> {
        let not_found = || LnurlFailure::new(404, "Not found");
        let t = self.lnurl_target(host, username).await.ok_or_else(not_found)?;
        if t.external_nwc {
            let inv = self
                .external_invoice(t.address_id, payment_hash)
                .await
                .map_err(|_| not_found())?
                .ok_or_else(not_found)?;
            if inv.settled_at.is_none() {
                // Ask the other wallet; a paid zap's receipt follows from this too.
                if let Some(uri) = self.external_nwc_of(t.address_id) {
                    if let Ok((true, preimage, _)) =
                        external_nwc::lookup_invoice(&uri, &inv.payment_hash, &inv.description_hash)
                            .await
                    {
                        let _ = self.mark_external_paid(inv.id, preimage.as_deref()).await;
                        return Ok(json!({
                            "status": "OK", "settled": true,
                            "preimage": preimage, "pr": inv.invoice,
                        }));
                    }
                }
            }
            let settled = inv.settled_at.is_some();
            return Ok(json!({
                "status": "OK",
                "settled": settled,
                "preimage": if settled { inv.preimage.map(Value::from).unwrap_or(Value::Null) } else { Value::Null },
                "pr": inv.invoice,
            }));
        }
        let wallet =
            self.wallet.get().ok_or_else(|| LnurlFailure::new(503, "the wallet is starting"))?;
        let tx = wallet
            .incoming_lnurl_by_hash(payment_hash, t.address_id)
            .await
            .map_err(|e| {
                tracing::warn!(address = %t.address(), error = %e, "LNURL: ambiguous invoice");
                LnurlFailure::new(409, "ambiguous invoice payment hash")
            })?
            .filter(|tx| tx.app_id == t.app_id)
            .ok_or_else(not_found)?;
        let settled = tx.state == "SETTLED";
        Ok(json!({
            "status": "OK",
            "settled": settled,
            "preimage": if settled { tx.preimage.map(Value::from).unwrap_or(Value::Null) } else { Value::Null },
            "pr": tx.payment_request,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::host_domain;

    #[test]
    fn host_domains() {
        assert_eq!(host_domain("Pay.Example.com"), "pay.example.com");
        assert_eq!(host_domain("pay.example.com:443"), "pay.example.com");
        assert_eq!(host_domain("pay.example.com."), "pay.example.com");
    }
}
