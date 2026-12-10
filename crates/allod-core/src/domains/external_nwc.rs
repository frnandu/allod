//! Lightning addresses paid by another wallet: the owner pastes a Nostr Wallet Connect
//! link (`nostr+walletconnect://…`) and Allod asks that wallet for each LNURL invoice
//! (`make_invoice`) and for its state (`lookup_invoice`, LUD-21). The money never touches
//! Allod's node or ledger, so such an address has no BOLT12 offer and no prism.
//!
//! Zaps (NIP-57) still work: the LNURL endpoint is Allod's, so Allod announces its own zap
//! key, has the invoice commit to the zap request, keeps the invoice (`external_invoices`),
//! learns when it is paid, and then signs and publishes
//! the receipt to the zap request's relays through [`ZapPublisher`] (allod-nwc's
//! public-only relay egress, since those relays are chosen by the payer).
//!
//! When the other wallet sends NIP-47 notifications (`payment_received` in `get_info`'s
//! `notifications`), Allod keeps a subscription to them per address and learns of a paid
//! zap at once; asking with `lookup_invoice` then only backs up a missed notification,
//! every few minutes. A wallet without notifications is asked often until the invoice
//! expires.
//!
//! The link holds a secret key: it is kept in the secret store, never in the database.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::StreamExt;
use nostr::nips::nip44;
use nostr::prelude::*;
use nostr_sdk::prelude::{Client, ClientNotification};
use serde_json::{json, Value};

use sqlx::Row;

use super::{now, DomainError, DomainService};

/// Publishes a signed event to the given relays; true when one accepted it.
pub trait ZapPublisher: Send + Sync {
    fn publish<'a>(
        &'a self,
        relays: Vec<String>,
        event: Event,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
}

/// Unpaid invoices one address may have open at once (as for this node's own).
const MAX_UNPAID: i64 = 32;
/// How long the watcher keeps trying to publish a paid zap's receipt.
const RECEIPT_WITHIN_SECS: i64 = 3 * 86_400;
/// Rows are kept a week (LUD-21 and receipts need them only shortly).
const KEEP_SECS: i64 = 7 * 86_400;
/// How often the watcher looks for invoices due a check.
const TICK: Duration = Duration::from_secs(3);
/// With notifications, how often a zap invoice is still asked about (a missed one).
const BACKUP_CHECK_SECS: i64 = 300;
/// How long before a wallet that did not answer, or sends no notifications, is asked
/// again whether it does.
const LISTEN_RETRY: Duration = Duration::from_secs(60);
const LISTEN_RECHECK: Duration = Duration::from_secs(3_600);
const NOTIFICATION_NIP44: u16 = 23_197;
const NOTIFICATION_NIP04: u16 = 23_196;

/// A subscription to one address's wallet notifications.
pub(crate) struct Listener {
    /// Wallet, relays and client key: a new link restarts the subscription.
    fingerprint: String,
    task: tokio::task::JoinHandle<()>,
    /// Subscribed to a wallet that sends `payment_received`.
    live: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) type Listeners = tokio::sync::Mutex<HashMap<i64, Listener>>;

/// How long a public LNURL callback waits for the other wallet.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// How long saving a link waits: a phone wallet (Minibits, …) may first need waking.
const CHECK_TIMEOUT: Duration = Duration::from_secs(45);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The secret-store name of an address's connection link.
pub(crate) fn secret_name(address_id: i64) -> String {
    format!("ln_address_{address_id}_nwc")
}

/// A parsed `nostr+walletconnect://<wallet pubkey>?relay=…&secret=…` link.
#[derive(Clone)]
pub struct NwcUri {
    pub wallet: PublicKey,
    pub relays: Vec<String>,
    keys: Keys,
}

impl std::fmt::Debug for NwcUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NwcUri")
            .field("wallet", &self.wallet.to_hex())
            .field("relays", &self.relays)
            .finish_non_exhaustive()
    }
}

impl NwcUri {
    pub fn parse(uri: &str) -> Result<Self, DomainError> {
        let bad =
            |m: &str| DomainError::BadRequest(format!("not a Nostr Wallet Connect link: {m}"));
        let uri = uri.trim();
        let rest = uri
            .strip_prefix("nostr+walletconnect://")
            .or_else(|| uri.strip_prefix("nostr+walletconnect:"))
            .ok_or_else(|| bad("it must start with nostr+walletconnect://"))?;
        // The query is decoded against a stand-in base.
        let (pubkey, query) = rest.split_once('?').ok_or_else(|| bad("no relay or secret"))?;
        let wallet = PublicKey::from_hex(pubkey.trim_end_matches('/'))
            .map_err(|_| bad("the wallet key is not a hex public key"))?;
        let parsed = reqwest::Url::parse(&format!("http://x/?{query}"))
            .map_err(|_| bad("the query is invalid"))?;
        let mut relays = Vec::new();
        let mut secret = None;
        for (k, v) in parsed.query_pairs() {
            match k.as_ref() {
                "relay" => {
                    let r = v.trim().to_string();
                    if !(r.starts_with("wss://") || r.starts_with("ws://")) {
                        return Err(bad("a relay is not a ws:// or wss:// URL"));
                    }
                    if !relays.contains(&r) {
                        relays.push(r);
                    }
                }
                "secret" => secret = Some(v.to_string()),
                _ => {}
            }
        }
        if relays.is_empty() {
            return Err(bad("no relay"));
        }
        let keys = Keys::parse(secret.as_deref().ok_or_else(|| bad("no secret"))?)
            .map_err(|_| bad("the secret is not a key"))?;
        Ok(NwcUri { wallet, relays, keys })
    }

    /// Sends one NIP-47 request and waits for its response's `result` (an error answer
    /// becomes `Err` with the wallet's message).
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let client = Client::builder().build();
        for r in &self.relays {
            client.add_relay(r.as_str()).await.map_err(|e| format!("relay {r}: {e}"))?;
        }
        let out = tokio::time::timeout(timeout, self.exchange(&client, method, params))
            .await
            .unwrap_or_else(|_| Err(format!("the wallet did not answer {method} in time")));
        client.shutdown().await;
        out
    }

    async fn exchange(
        &self,
        client: &Client,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        client.connect().and_wait(CONNECT_TIMEOUT).await;
        client
            .subscribe(
                Filter::new()
                    .kind(Kind::WalletConnectResponse)
                    .author(self.wallet)
                    .pubkey(self.keys.public_key()),
            )
            .await
            .map_err(|e| format!("cannot subscribe: {e}"))?;
        let body = json!({"method": method, "params": params}).to_string();
        let content =
            nip44::encrypt(self.keys.secret_key(), &self.wallet, body, nip44::Version::V2)
                .map_err(|e| e.to_string())?;
        let event = EventBuilder::new(Kind::WalletConnectRequest, content)
            .tags([Tag::public_key(self.wallet), Tag::custom("encryption", ["nip44_v2"])])
            .finalize(&self.keys)
            .map_err(|e| e.to_string())?;
        let mut n = client.notifications();
        client.send_event(&event).await.map_err(|e| format!("cannot reach the relays: {e}"))?;
        while let Some(msg) = n.next().await {
            let ClientNotification::Event { event: e, .. } = msg else { continue };
            if e.kind != Kind::WalletConnectResponse
                || e.pubkey != self.wallet
                || !e.tags.event_ids().any(|id| id == event.id)
            {
                continue;
            }
            let plain = nip44::decrypt(self.keys.secret_key(), &self.wallet, &e.content)
                .map_err(|_| "the wallet's answer cannot be decrypted".to_string())?;
            let v: Value = serde_json::from_str(&plain)
                .map_err(|_| "the wallet's answer is not JSON".to_string())?;
            if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
                let code = err["code"].as_str().unwrap_or("ERROR");
                let msg = err["message"].as_str().unwrap_or("");
                return Err(format!("{code}: {msg}"));
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
        Err("the relay connection closed".into())
    }

    /// Wallet, relays and client key; no secret.
    fn fingerprint(&self) -> String {
        format!("{}|{}|{}", self.wallet.to_hex(), self.relays.join(","), self.keys.public_key())
    }

    /// Calls `on_paid(payment_hash, preimage)` for every `payment_received` notification,
    /// as long as the wallet sends them; sets `live` while subscribed. Runs forever.
    async fn listen<F, Fut>(self, live: Arc<AtomicBool>, on_paid: F)
    where
        F: Fn(String, Option<String>) -> Fut,
        Fut: Future<Output = bool>,
    {
        loop {
            live.store(false, Ordering::Relaxed);
            let info = match self.call("get_info", json!({}), CALL_TIMEOUT).await {
                Ok(i) => i,
                Err(e) => {
                    tracing::debug!(error = %e, "zaps: the external wallet did not answer get_info");
                    tokio::time::sleep(LISTEN_RETRY).await;
                    continue;
                }
            };
            let notifies = info["notifications"]
                .as_array()
                .is_some_and(|n| n.iter().any(|t| t == "payment_received"));
            if !notifies {
                tokio::time::sleep(LISTEN_RECHECK).await;
                continue;
            }
            let client = Client::builder().build();
            for r in &self.relays {
                let _ = client.add_relay(r.as_str()).await;
            }
            client.connect().and_wait(CONNECT_TIMEOUT).await;
            let mut n = client.notifications();
            let filter = Filter::new()
                .kinds([Kind::Custom(NOTIFICATION_NIP44), Kind::Custom(NOTIFICATION_NIP04)])
                .author(self.wallet)
                .pubkey(self.keys.public_key());
            if let Err(e) = client.subscribe(filter).await {
                tracing::debug!(error = %e, "zaps: cannot subscribe to wallet notifications");
                client.shutdown().await;
                tokio::time::sleep(LISTEN_RETRY).await;
                continue;
            }
            live.store(true, Ordering::Relaxed);
            tracing::info!(wallet = %self.wallet, "zaps: listening to the external wallet's notifications");
            // The client reconnects and subscribes again by itself.
            while let Some(msg) = n.next().await {
                let ClientNotification::Event { event, .. } = msg else { continue };
                if event.pubkey != self.wallet {
                    continue;
                }
                let Some(v) = self.notification(&event) else { continue };
                if v["notification_type"] != "payment_received" {
                    continue;
                }
                let note = &v["notification"];
                let Some(hash) = note["payment_hash"].as_str() else { continue };
                let preimage = note["preimage"].as_str().filter(|p| !p.is_empty());
                on_paid(hash.to_ascii_lowercase(), preimage.map(String::from)).await;
            }
            client.shutdown().await;
            tokio::time::sleep(LISTEN_RETRY).await;
        }
    }

    /// The decrypted body of a notification (NIP-44, or NIP-04 from older wallets).
    fn notification(&self, event: &Event) -> Option<Value> {
        let plain = match event.kind.as_u16() {
            NOTIFICATION_NIP44 => {
                nip44::decrypt(self.keys.secret_key(), &self.wallet, &event.content).ok()?
            }
            NOTIFICATION_NIP04 => {
                nostr::nips::nip04::decrypt(self.keys.secret_key(), &self.wallet, &event.content)
                    .ok()?
            }
            _ => return None,
        };
        serde_json::from_str(&plain).ok()
    }

    /// Checks that the wallet answers and may make invoices for this connection.
    pub async fn check(&self) -> Result<(), DomainError> {
        let info = self.call("get_info", json!({}), CHECK_TIMEOUT).await.map_err(|e| {
            DomainError::Upstream(format!(
                "the wallet did not answer ({e}). A wallet that runs on a phone answers only \
                 while its app can: open it and try again"
            ))
        })?;
        if let Some(methods) = info.get("methods").and_then(Value::as_array) {
            if !methods.iter().any(|m| m == "make_invoice") {
                return Err(DomainError::BadRequest(
                    "this connection may not make invoices (no make_invoice permission)".into(),
                ));
            }
        }
        Ok(())
    }
}

/// An invoice made by the other wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalInvoice {
    pub invoice: String,
    pub payment_hash: String,
}

/// `make_invoice` with the LNURL description hash (LUD-06).
pub async fn make_invoice(
    uri: &NwcUri,
    amount_msat: u64,
    description: &str,
    description_hash: &str,
    expiry_secs: u32,
) -> Result<ExternalInvoice, String> {
    let r = uri
        .call(
            "make_invoice",
            json!({
                "amount": amount_msat,
                "description": description,
                "description_hash": description_hash,
                "expiry": expiry_secs,
            }),
            CALL_TIMEOUT,
        )
        .await?;
    let invoice = r["invoice"].as_str().filter(|s| !s.is_empty()).ok_or("no invoice")?.to_string();
    let payment_hash = r["payment_hash"].as_str().unwrap_or_default().to_string();
    Ok(ExternalInvoice { invoice, payment_hash })
}

/// Settled, preimage and invoice of an invoice this address's callback asked for (callers
/// only ask about rows of `external_invoices`). An answer naming another description hash
/// is refused: it is not that invoice.
pub async fn lookup_invoice(
    uri: &NwcUri,
    payment_hash: &str,
    description_hash: &str,
) -> Result<(bool, Option<String>, Option<String>), String> {
    let r = uri.call("lookup_invoice", json!({"payment_hash": payment_hash}), CALL_TIMEOUT).await?;
    if r["description_hash"].as_str().is_some_and(|h| !h.eq_ignore_ascii_case(description_hash)) {
        return Err("not an invoice of this address".into());
    }
    let settled = r["state"].as_str().map(|s| s.eq_ignore_ascii_case("settled")).unwrap_or(false)
        || r["settled_at"].as_i64().is_some_and(|t| t > 0);
    let preimage = r["preimage"].as_str().filter(|s| !s.is_empty()).map(String::from);
    let invoice = r["invoice"].as_str().filter(|s| !s.is_empty()).map(String::from);
    Ok((settled, preimage, invoice))
}

/// An invoice the other wallet made for an address (row of `external_invoices`).
#[derive(Debug, Clone)]
pub struct ExternalInvoiceRow {
    pub id: i64,
    pub address_id: i64,
    pub payment_hash: String,
    pub invoice: String,
    pub description_hash: String,
    pub zap_request: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
    pub settled_at: Option<i64>,
    pub preimage: Option<String>,
    pub zap_receipt: Option<String>,
}

const ROW_COLS: &str = "SELECT id, address_id, payment_hash, invoice, description_hash, \
    zap_request, created_at, expires_at, settled_at, preimage, zap_receipt FROM external_invoices";

fn row(r: &sqlx::any::AnyRow) -> Result<ExternalInvoiceRow, sqlx::Error> {
    Ok(ExternalInvoiceRow {
        id: r.try_get("id")?,
        address_id: r.try_get("address_id")?,
        payment_hash: r.try_get("payment_hash")?,
        invoice: r.try_get("invoice")?,
        description_hash: r.try_get("description_hash")?,
        zap_request: r.try_get("zap_request")?,
        created_at: r.try_get("created_at")?,
        expires_at: r.try_get("expires_at")?,
        settled_at: r.try_get("settled_at")?,
        preimage: r.try_get("preimage")?,
        zap_receipt: r.try_get("zap_receipt")?,
    })
}

/// When to ask about an unpaid zap invoice next: with notifications only now and then (a
/// missed one), else often while a payer is likely paying, then less.
fn next_check(created_at: i64, t: i64, notified: bool) -> i64 {
    let age = t - created_at;
    t + if notified {
        BACKUP_CHECK_SECS
    } else if age < 120 {
        3
    } else if age < 900 {
        15
    } else {
        60
    }
}

impl DomainService {
    /// Sets how zap receipts reach relays (allod-nwc's public-only egress).
    pub fn set_zap_publisher(&self, p: Arc<dyn ZapPublisher>) {
        let _ = self.zap_publisher.set(p);
    }

    /// Whether `address_id` may get another invoice (old rows are pruned first).
    pub(crate) async fn admit_external_invoice(
        &self,
        address_id: i64,
    ) -> Result<bool, DomainError> {
        let t = now();
        sqlx::query("DELETE FROM external_invoices WHERE created_at < $1")
            .bind(t - KEEP_SECS)
            .execute(&self.pool)
            .await?;
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM external_invoices WHERE address_id = $1 \
             AND settled_at IS NULL AND expires_at > $2",
        )
        .bind(address_id)
        .bind(t)
        .fetch_one(&self.pool)
        .await?;
        Ok(open < MAX_UNPAID)
    }

    pub(crate) async fn record_external_invoice(
        &self,
        address_id: i64,
        inv: &ExternalInvoice,
        amount_msat: u64,
        description_hash: &str,
        zap_request: Option<&str>,
        expiry_secs: u32,
    ) -> Result<(), DomainError> {
        let t = now();
        sqlx::query(
            "INSERT INTO external_invoices (address_id, payment_hash, invoice, amount_msat, \
             description_hash, zap_request, created_at, expires_at, next_check_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(address_id)
        .bind(&inv.payment_hash)
        .bind(&inv.invoice)
        .bind(amount_msat as i64)
        .bind(description_hash)
        .bind(zap_request)
        .bind(t)
        .bind(t + i64::from(expiry_secs))
        .bind(next_check(t, t, self.external_notified(address_id).await))
        .execute(&self.pool)
        .await?;
        if zap_request.is_some() {
            self.external_wake.notify_one();
        }
        Ok(())
    }

    pub(crate) async fn external_invoice(
        &self,
        address_id: i64,
        payment_hash: &str,
    ) -> Result<Option<ExternalInvoiceRow>, DomainError> {
        let q = format!("{ROW_COLS} WHERE address_id = $1 AND payment_hash = $2");
        let r = sqlx::query(&q)
            .bind(address_id)
            .bind(payment_hash.to_ascii_lowercase())
            .fetch_optional(&self.pool)
            .await?;
        Ok(r.as_ref().map(row).transpose()?)
    }

    /// Records that the other wallet says the invoice is paid.
    pub(crate) async fn mark_external_paid(
        &self,
        id: i64,
        preimage: Option<&str>,
    ) -> Result<(), DomainError> {
        sqlx::query(
            "UPDATE external_invoices SET settled_at = COALESCE(settled_at, $1), \
             preimage = COALESCE(preimage, $2) WHERE id = $3",
        )
        .bind(now())
        .bind(preimage)
        .bind(id)
        .execute(&self.pool)
        .await?;
        self.external_wake.notify_one();
        Ok(())
    }

    /// Whether `address_id`'s wallet notifications are subscribed to.
    pub(crate) async fn external_notified(&self, address_id: i64) -> bool {
        self.external_listeners
            .lock()
            .await
            .get(&address_id)
            .is_some_and(|l| l.live.load(Ordering::Relaxed))
    }

    /// One listener per address paid by another wallet, restarted when its link changes
    /// and stopped when it no longer is one.
    pub(crate) async fn sync_external_listeners(self: &Arc<Self>) {
        let Ok(addresses) = super::store::addresses(&self.pool, None).await else { return };
        let want: HashMap<i64, NwcUri> = addresses
            .iter()
            .filter(|a| a.external_nwc)
            .filter_map(|a| self.external_nwc_of(a.id).map(|u| (a.id, u)))
            .collect();
        let mut listeners = self.external_listeners.lock().await;
        listeners.retain(|id, l| want.get(id).is_some_and(|u| u.fingerprint() == l.fingerprint));
        for (id, uri) in want {
            if listeners.contains_key(&id) {
                continue;
            }
            let live = Arc::new(AtomicBool::new(false));
            let fingerprint = uri.fingerprint();
            let me: Weak<Self> = Arc::downgrade(self);
            let task = tokio::spawn(uri.listen(live.clone(), move |hash, preimage| {
                let me = me.clone();
                async move {
                    let Some(me) = me.upgrade() else { return false };
                    me.external_payment_received(id, &hash, preimage.as_deref()).await
                }
            }));
            listeners.insert(id, Listener { fingerprint, task, live });
        }
    }

    /// A `payment_received` notification: marks the address's invoice paid, if it is one
    /// of its own (the wallet's other payments are none of Allod's business).
    async fn external_payment_received(
        &self,
        address_id: i64,
        payment_hash: &str,
        preimage: Option<&str>,
    ) -> bool {
        match self.external_invoice(address_id, payment_hash).await {
            Ok(Some(inv)) if inv.settled_at.is_none() => {
                if let Err(e) = self.mark_external_paid(inv.id, preimage).await {
                    tracing::warn!(error = %e, "zaps: cannot record an external payment");
                    return false;
                }
                true
            }
            _ => false,
        }
    }

    pub(crate) fn spawn_external_zaps(self: &Arc<Self>) {
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                this.sync_external_listeners().await;
                this.external_zaps_tick().await;
                let _ = tokio::time::timeout(TICK, this.external_wake.notified()).await;
            }
        });
    }

    /// One pass: asks about unpaid zap invoices that are due, then publishes the receipts
    /// of paid ones not published yet.
    pub(crate) async fn external_zaps_tick(&self) {
        let t = now();
        let q = format!(
            "{ROW_COLS} WHERE zap_request IS NOT NULL AND settled_at IS NULL \
             AND expires_at > $1 AND next_check_at <= $1 ORDER BY next_check_at LIMIT 50"
        );
        let due = match sqlx::query(&q).bind(t).fetch_all(&self.pool).await {
            Ok(r) => r.iter().filter_map(|r| row(r).ok()).collect::<Vec<_>>(),
            Err(e) => {
                tracing::warn!(error = %e, "zaps: cannot read external invoices");
                return;
            }
        };
        for inv in due {
            let notified = self.external_notified(inv.address_id).await;
            let _ = sqlx::query("UPDATE external_invoices SET next_check_at = $1 WHERE id = $2")
                .bind(next_check(inv.created_at, t, notified))
                .bind(inv.id)
                .execute(&self.pool)
                .await;
            // The address may have moved back to this node: nothing to ask then.
            let Some(uri) = self.external_nwc_of(inv.address_id) else { continue };
            match lookup_invoice(&uri, &inv.payment_hash, &inv.description_hash).await {
                Ok((true, preimage, _)) => {
                    if let Err(e) = self.mark_external_paid(inv.id, preimage.as_deref()).await {
                        tracing::warn!(error = %e, "zaps: cannot record an external payment");
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::debug!(error = %e, "zaps: external lookup failed"),
            }
        }
        self.publish_external_receipts().await;
    }

    async fn publish_external_receipts(&self) {
        let Some(publisher) = self.zap_publisher.get() else { return };
        let Some(keys) = self
            .apps
            .get()
            .and_then(|a| a.zap_key().ok())
            .and_then(|k| Keys::parse(k.expose_secret_hex().as_str()).ok())
        else {
            return;
        };
        let q = format!(
            "{ROW_COLS} WHERE zap_request IS NOT NULL AND settled_at IS NOT NULL \
             AND settled_at > $1 AND zap_receipt IS NULL ORDER BY settled_at LIMIT 50"
        );
        let Ok(rows) =
            sqlx::query(&q).bind(now() - RECEIPT_WITHIN_SECS).fetch_all(&self.pool).await
        else {
            return;
        };
        for inv in rows.iter().filter_map(|r| row(r).ok()) {
            let (Some(raw), Some(paid_at)) = (inv.zap_request.as_deref(), inv.settled_at) else {
                continue;
            };
            let receipt = match allod_lnurl::server::zap_receipt(
                &keys,
                raw,
                &inv.invoice,
                inv.preimage.as_deref(),
                paid_at.max(0) as u64,
            ) {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(error = %e, "zaps: cannot build an external receipt");
                    continue;
                }
            };
            let relays = allod_lnurl::server::zap_relays(raw);
            if relays.is_empty() || !publisher.publish(relays, receipt.clone()).await {
                tracing::info!(invoice = inv.id, "zaps: external receipt not accepted yet");
                continue;
            }
            let _ = sqlx::query("UPDATE external_invoices SET zap_receipt = $1 WHERE id = $2")
                .bind(receipt.id.to_hex())
                .bind(inv.id)
                .execute(&self.pool)
                .await;
            tracing::info!(event = %receipt.id, "zaps: receipt published for another wallet");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PK: &str = "b889ff5b1513b641e2a139f661a661364979c5beee91842f8f0ef42ab558e9d4";
    const SK: &str = "71a8c14c1407c113601079c4302dab36460f0ccd0ad506f1f2dc73b5100e4f3c";

    #[test]
    fn parses_links() {
        let u = NwcUri::parse(&format!(
            "nostr+walletconnect://{PK}?relay=wss%3A%2F%2Frelay.example.com&relay=wss://r2.example&secret={SK}&lud16=a@b.c"
        ))
        .unwrap();
        assert_eq!(u.wallet.to_hex(), PK);
        assert_eq!(u.relays, ["wss://relay.example.com", "wss://r2.example"]);
        assert!(!format!("{u:?}").contains(SK), "the secret stays out of logs");
    }

    #[test]
    fn refuses_broken_links() {
        for bad in [
            format!("nostr+walletauth://{PK}?relay=wss://r&secret={SK}"),
            format!("nostr+walletconnect://{PK}?secret={SK}"),
            format!("nostr+walletconnect://{PK}?relay=wss://r"),
            format!("nostr+walletconnect://nothex?relay=wss://r&secret={SK}"),
            format!("nostr+walletconnect://{PK}?relay=https://r&secret={SK}"),
        ] {
            assert!(NwcUri::parse(&bad).is_err(), "{bad}");
        }
    }
}

/// Against a real wallet: `NWC_URI=nostr+walletconnect://… cargo test -p allod-core
/// real_wallet_answers -- --ignored --nocapture`.
#[cfg(test)]
#[tokio::test]
#[ignore]
async fn real_wallet_answers() {
    let uri = NwcUri::parse(&std::env::var("NWC_URI").expect("NWC_URI")).unwrap();
    let t = std::time::Instant::now();
    let r = uri.call("get_info", json!({}), CALL_TIMEOUT).await;
    println!("{:?} after {:?}", r.as_ref().map(|v| &v["methods"]), t.elapsed());
    r.unwrap();
}
