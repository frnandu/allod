//! NWC extension tests, M5 (SPEC §16.2): notifications, hold invoices, BOLT12,
//! lookup_payment, list_transactions, create_connection, self payments, multi_pay, 321.

use std::time::Duration;

use crate::common::*;
use allod_core::apps::AppPatch;
use allod_core::wallet::{InvoiceRequest, PayRequest, WalletError};
use allod_ln::mock::{sha256_hex, MockBackend, SendBehaviour};
use futures_util::StreamExt;
use nostr::prelude::*;
use nostr_sdk::prelude::*;
use serde_json::{json, Value};

const SECS: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(1500);

fn preimage(seed: u8) -> (String, String) {
    let p = [seed; 32];
    (hex::encode(p), sha256_hex(&p))
}

#[tokio::test]
async fn notifications_follow_visibility() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 0 };
    let (c, c_id) = h.connect(&["notifications", "pay_invoice"], None, false).await;
    let (a, _) = h.connect(&["notifications", "make_invoice"], None, true).await;
    // A listener that never sends a request (legacy-style client).
    let (d, _) = h.connect(&["notifications"], None, false).await;
    let info = c.call("get_info", json!({})).await;
    assert_eq!(
        info["result"]["notifications"],
        json!(["payment_received", "payment_sent", "hold_invoice_accepted"])
    );
    assert_eq!(info["result"]["extensions"], json!(["02", "06", "08", "321"]));

    // Main receives: the non-isolated connection is told, the isolated one is not.
    let main = h
        .wallet
        .create_invoice(InvoiceRequest {
            amount_msat: Some(5_000),
            description: "main".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    h.node.pay_invoice(main.payment_hash.as_deref().unwrap(), 5_000);
    let n = c.wait_notification("payment_received", SECS).await.expect("C notified");
    assert_eq!(n["payment_hash"], main.payment_hash.as_deref().unwrap());
    assert_eq!(n["state"], "settled");
    assert!(
        a.wait_notification("payment_received", QUIET).await.is_none(),
        "isolated app must not see Main"
    );

    // The isolated app's own invoice: only it is told.
    let inv = a.call("make_invoice", json!({"amount": 7_000})).await;
    let hash = inv["result"]["payment_hash"].as_str().unwrap().to_string();
    h.node.pay_invoice(&hash, 7_000);
    let n = a.wait_notification("payment_received", SECS).await.expect("A notified");
    assert_eq!(n["payment_hash"], hash.as_str());
    assert_eq!(n["details"]["payment_hash"], hash.as_str());
    assert!(
        c.wait_notification("payment_received", QUIET).await.is_none(),
        "C must not see A's payment"
    );

    // payment_sent for the payer.
    let ext = MockBackend::make_invoice(Some(1_000), &sha256_hex(&[42; 32]));
    let r = c.call("pay_invoice", json!({"invoice": ext})).await;
    assert!(r["result"]["preimage"].is_string(), "{r}");
    let n = c.wait_notification("payment_sent", SECS).await.expect("payment_sent");
    assert_eq!(n["type"], "outgoing");

    // C sent NIP-44 requests: NIP-44 notifications only. D never sent a request: both.
    assert!(!c.notification_kinds().contains(&23196), "{:?}", c.notification_kinds());
    d.wait_notification("payment_received", SECS).await.expect("D notified");
    assert!(d.notification_kinds().contains(&23196), "{:?}", d.notification_kinds());
    let _ = c_id;
}

/// NWC-321 `receive` with `jit`: the invoice comes back through the LSPS2 LSP, next to
/// the offer (which opens a channel on its own). Without a configured LSP the request
/// fails cleanly.
#[tokio::test]
async fn receive_can_ask_for_a_jit_channel_invoice() {
    let h = harness().await;
    let (a, _) = h.connect(&["make_invoice"], None, false).await;
    // No LSP configured yet: a clear error, not a broken invoice.
    let r = a.call("receive", json!({"amount": 9_000_000, "jit": true})).await;
    assert!(r["error"].is_object(), "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("LSPS2"), "{r}");

    h.node.jit_receive.store(true, std::sync::atomic::Ordering::Relaxed);
    let r = a.call("receive", json!({"amount": 9_000_000, "jit": true})).await;
    let uri = r["result"]["bip321"].as_str().unwrap_or_default();
    assert!(uri.contains("lightning=") && uri.contains("lno="), "{r}");
    assert!(r["result"]["transaction_id"].is_string(), "{r}");
    assert_eq!(h.node.jit_invoices().len(), 1);

    // A fee cap makes no sense for an invoice that opted out of JIT.
    let r = a
        .call("receive", json!({"amount": 9_000_000, "jit": false, "max_lsp_fee_msat": 1_500}))
        .await;
    assert!(r["error"].is_object(), "{r}");
}

/// The policy of the Liquidity settings, for the tests below.
struct Advisor(Result<u64, String>);

impl allod_core::wallet::JitAdvisor for Advisor {
    fn policy(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Option<allod_core::wallet::JitPolicy>> + Send + '_>,
    > {
        Box::pin(async {
            Some(allod_core::wallet::JitPolicy { max_fee_ppm: 50_000, max_fee_msat: 10_000_000 })
        })
    }
    fn offer(
        &self,
        _amount_msat: u64,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<allod_core::wallet::JitOffer, String>>
                + Send
                + '_,
        >,
    > {
        let r = self.0.clone().map(|fee_msat| allod_core::wallet::JitOffer {
            fee_msat,
            valid_until: allod_core::wallet::now() + 3_600,
            lsp: "Test LSP".into(),
        });
        Box::pin(async move { r })
    }
}

/// `make_invoice` without any JIT parameter: a node without inbound liquidity hands out an
/// invoice through the LSP, refuses one whose channel would cost too much (OTHER, with the
/// reason), and `jit: false` opts out.
#[tokio::test]
async fn make_invoice_opens_a_channel_when_inbound_is_short() {
    let h = harness().await;
    let (a, _) = h.connect(&["make_invoice"], None, false).await;
    h.node.jit_receive.store(true, std::sync::atomic::Ordering::Relaxed);
    h.wallet.set_jit_advisor(std::sync::Arc::new(Advisor(Ok(2_500_000))));

    let r = a.call("make_invoice", json!({"amount": 100_000_000})).await;
    assert!(r["result"]["invoice"].is_string(), "{r}");
    assert_eq!(h.node.jit_invoices().len(), 1);

    // 2,500 sats for a 20,000-sat payment is above the 5% limit.
    let r = a.call("make_invoice", json!({"amount": 20_000_000})).await;
    assert_eq!(r["error"]["code"], "OTHER", "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("above the limit"), "{r}");

    // Opted out: a plain invoice, as before.
    let r = a.call("make_invoice", json!({"amount": 20_000_000, "jit": false})).await;
    assert!(r["result"]["invoice"].is_string(), "{r}");
    assert_eq!(h.node.jit_invoices().len(), 1);
}

#[tokio::test]
async fn hold_invoices_ownership_and_notifications() {
    let h = harness().await;
    let (a, _) = h.connect(&["notifications", "make_invoice", "lookup_invoice"], None, true).await;
    let (b, _) = h.connect(&["make_invoice"], None, true).await;

    let (pre, hash) = preimage(1);
    let r = a
        .call(
            "make_hold_invoice",
            json!({"amount": 10_000, "payment_hash": hash, "description": "hold"}),
        )
        .await;
    assert_eq!(r["result"]["state"], "pending", "{r}");
    assert_eq!(h.node.last_hold_cltv_delta(), Some(144), "about a day unless more is asked");
    for (seed, asked, used) in [(9, 18, 144), (10, 300, 300)] {
        let r = a
            .call(
                "make_hold_invoice",
                json!({"amount": 10_000, "payment_hash": preimage(seed).1, "min_cltv_expiry_delta": asked}),
            )
            .await;
        assert_eq!(r["result"]["state"], "pending", "{r}");
        assert_eq!(h.node.last_hold_cltv_delta(), Some(used));
    }
    for too_long in [721, 70_000] {
        let r = a
            .call(
                "make_hold_invoice",
                json!({"amount": 10_000, "payment_hash": preimage(11).1, "min_cltv_expiry_delta": too_long}),
            )
            .await;
        assert_eq!(r["error"]["code"], "BAD_REQUEST", "{r}");
    }

    // Another app cannot touch it.
    let r = b.call("settle_hold_invoice", json!({"preimage": pre})).await;
    assert_eq!(r["error"]["code"], "NOT_FOUND");
    let r = b.call("cancel_hold_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(r["error"]["code"], "NOT_FOUND");

    h.node.hold_htlc(&hash, 10_000, 1_000);
    let n = a.wait_notification("hold_invoice_accepted", SECS).await.expect("accepted");
    assert_eq!(n["state"], "accepted");
    let deadline = n["settle_deadline"].as_i64().unwrap();
    assert!(deadline < 1_000, "settle_deadline below the claim deadline: {deadline}");
    let r = a.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(r["result"]["state"], "accepted", "{r}");
    assert_eq!(r["result"]["settle_deadline"], deadline, "{r}");
    let r = a.call("settle_hold_invoice", json!({"preimage": pre})).await;
    assert_eq!(r["result"], json!({}), "{r}");
    let r = a.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(r["result"]["state"], "settled");
    assert!(r["result"].get("settle_deadline").is_none(), "{r}");
    assert!(h.node.claimed().iter().any(|(id, p)| id == &hash && p == &pre));

    // Cancel path.
    let (_, hash2) = preimage(2);
    a.call("make_hold_invoice", json!({"amount": 3_000, "payment_hash": hash2})).await;
    h.node.hold_htlc(&hash2, 3_000, 1_000);
    a.wait_notification("hold_invoice_accepted", SECS).await.expect("accepted");
    let r = a.call("cancel_hold_invoice", json!({"payment_hash": hash2})).await;
    assert_eq!(r["result"], json!({}));
    assert!(h.node.failed().contains(&hash2));

    // An unpaid invoice has no backend payment to fail yet. Cancellation stays
    // pending and NWC does not claim success until a later HTLC is failed.
    let (_, hash4) = preimage(4);
    a.call("make_hold_invoice", json!({"amount": 3_000, "payment_hash": hash4})).await;
    let r = a.call("cancel_hold_invoice", json!({"payment_hash": hash4})).await;
    assert_eq!(r["error"]["code"], "TEMPORARILY_UNAVAILABLE", "{r}");
    let r = a.call("lookup_invoice", json!({"payment_hash": hash4})).await;
    assert_eq!(r["result"]["state"], "pending", "{r}");
    h.node.hold_htlc(&hash4, 3_000, 1_000);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = a.call("lookup_invoice", json!({"payment_hash": hash4})).await;
    assert_eq!(r["result"]["state"], "canceled", "{r}");

    // Underpaid: failed back, and no notification.
    let (_, hash3) = preimage(3);
    a.call("make_hold_invoice", json!({"amount": 8_000, "payment_hash": hash3})).await;
    h.node.hold_htlc(&hash3, 5_000, 1_000);
    assert!(a.wait_notification("hold_invoice_accepted", QUIET).await.is_none());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(h.node.failed().contains(&hash3));
}

#[tokio::test]
async fn offers_credit_and_notify_their_owner() {
    let h = harness().await;
    let (a, a_id) = h
        .connect(&["notifications", "make_invoice", "lookup_invoice", "get_balance"], None, true)
        .await;
    let (c, _) = h.connect(&["notifications"], None, false).await;

    for (params, what) in [
        (json!({"issuer": "example.com"}), "issuer"),
        (json!({"single_use": true}), "single_use"),
        (json!({"amount": 1000}), "description"),
    ] {
        let r = a.call("make_offer", params).await;
        assert_eq!(r["error"]["code"], "BAD_REQUEST", "{what}: {r}");
    }
    let r = a.call("make_offer", json!({"description": "tips", "metadata": {"k": "v"}})).await;
    let offer_id = r["result"]["offer_id"].as_str().unwrap().to_string();
    assert!(r["result"]["offer"].as_str().unwrap().starts_with("lno1"));
    assert_eq!(r["result"]["amount"], Value::Null);
    assert_eq!(r["result"]["single_use"], false);

    let p1 = h.node.pay_offer(&offer_id, 4_000, Some("hi".into()));
    let n = a.wait_notification("payment_received", SECS).await.expect("offer payment notified");
    assert_eq!(n["payment_type"], "bolt12");
    assert_eq!(n["details"]["offer_id"], offer_id.as_str());
    assert_eq!(n["details"]["payer_note"], "hi");
    assert!(
        c.wait_notification("payment_received", QUIET).await.is_none(),
        "only the owner is told"
    );
    let b = a.call("get_balance", json!({})).await;
    assert_eq!(b["result"]["balance"], 4_000);
    let _ = a_id;

    // lookup_payment by offer: one match, then two.
    let r = a
        .call("lookup_payment", json!({"payment_type": "bolt12", "lookup": {"offer_id": offer_id}}))
        .await;
    assert_eq!(r["result"]["amount"], 4_000, "{r}");
    h.node.pay_offer(&offer_id, 6_000, None);
    a.wait_notification("payment_received", SECS).await.expect("second payment");
    let r = a
        .call("lookup_payment", json!({"payment_type": "bolt12", "lookup": {"offer_id": offer_id}}))
        .await;
    assert_eq!(r["error"]["code"], "MULTIPLE_MATCHES");
    let hash1 = p1.kind.payment_hash().unwrap().to_string();
    let r = a
        .call("lookup_payment", json!({"payment_type": "bolt12", "lookup": {"offer_id": offer_id, "payment_hash": hash1}}))
        .await;
    assert_eq!(r["result"]["amount"], 4_000);
    assert_eq!(r["result"]["metadata"], json!({"k": "v"}));
}

#[tokio::test]
async fn lookup_payment_forms() {
    let h = harness().await;
    let (a, _) = h.connect(&["make_invoice", "lookup_invoice"], None, false).await;
    let (iso, _) = h.connect(&["lookup_invoice"], None, true).await;
    let r = a.call("make_invoice", json!({"amount": 2_000, "description": "x"})).await;
    let tid = r["result"]["transaction_id"].as_str().unwrap().to_string();
    let hash = r["result"]["payment_hash"].as_str().unwrap().to_string();
    let inv = r["result"]["invoice"].as_str().unwrap().to_string();

    for params in [
        json!({"transaction_id": tid}),
        json!({"payment_hash": hash}),
        json!({"invoice": inv}),
        json!({"payment_type": "bolt11", "lookup": {"payment_hash": hash}}),
    ] {
        let r = a.call("lookup_payment", params.clone()).await;
        assert_eq!(r["result"]["transaction_id"], tid.as_str(), "{params}: {r}");
        assert_eq!(r["result"]["payment_type"], "bolt11");
        assert_eq!(r["result"]["details"]["payment_hash"], hash.as_str());
        assert!(r["result"]["details"].get("preimage").is_none(), "unpaid: no preimage");
    }
    let r = a.call("lookup_payment", json!({"transaction_id": tid, "payment_hash": hash})).await;
    assert_eq!(r["error"]["code"], "BAD_REQUEST");
    let r = a
        .call("lookup_payment", json!({"payment_type": "onchain", "lookup": {"txid": "00"}}))
        .await;
    assert_eq!(r["error"]["code"], "UNSUPPORTED_PAYMENT_TYPE");
    let r = iso.call("lookup_payment", json!({"transaction_id": tid})).await;
    assert_eq!(r["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn list_transactions_pages_and_filters() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 0 };
    let (a, _) =
        h.connect(&["make_invoice", "pay_invoice", "list_transactions"], None, false).await;
    for i in 0..3u64 {
        a.call("make_invoice", json!({"amount": 1_000 + i})).await;
    }
    let ext = MockBackend::make_invoice(Some(500), &sha256_hex(&[77; 32]));
    a.call("pay_invoice", json!({"invoice": ext})).await;

    let r = a.call("list_transactions", json!({})).await;
    assert_eq!(r["result"]["total_count"], 1, "unpaid invoices are left out: {r}");
    let r = a.call("list_transactions", json!({"unpaid": true})).await;
    assert_eq!(r["result"]["total_count"], 4);
    let r =
        a.call("list_transactions", json!({"unpaid": true, "type": "incoming", "limit": 2})).await;
    assert_eq!(r["result"]["total_count"], 3);
    let items = r["result"]["transactions"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|t| t["type"] == "incoming" && t["details"].is_object()));
    let r = a.call("list_transactions", json!({"limit": 101})).await;
    assert_eq!(r["error"]["code"], "BAD_REQUEST");
}

#[tokio::test]
async fn create_connection_cannot_escalate() {
    let h = harness().await;
    let (s, s_id) = h
        .connect(
            &["superuser", "pay_invoice", "get_balance", "notifications"],
            Some(100_000),
            false,
        )
        .await;
    let pk = || Keys::generate().public_key().to_hex();
    let r = s.call("create_connection", json!({"pubkey": pk(), "name": "x", "request_methods": ["create_connection"], "max_amount": 1000})).await;
    assert_eq!(r["error"]["code"], "RESTRICTED");
    let r = s
        .call(
            "create_connection",
            json!({"pubkey": pk(), "name": "x", "request_methods": ["pay_invoice"]}),
        )
        .await;
    assert_eq!(
        r["error"]["code"], "QUOTA_EXCEEDED",
        "max_amount required when the caller has a budget"
    );
    let r = s.call("create_connection", json!({"pubkey": pk(), "name": "x", "request_methods": ["pay_invoice"], "max_amount": 200_000})).await;
    assert_eq!(r["error"]["code"], "QUOTA_EXCEEDED");
    // A caller cannot grant a permission it does not hold: a `superuser`-only key
    // manages connections, it does not mint paying ones (the budget-limited grants
    // above are its own scope).
    let (esc, _) = h.connect(&["superuser"], None, false).await;
    let r = esc.call("create_connection", json!({"pubkey": pk(), "name": "esc", "request_methods": ["pay_invoice"], "max_amount": 1000})).await;
    assert_eq!(r["error"]["code"], "RESTRICTED", "{r}");
    let r = esc
        .call(
            "create_connection",
            json!({"pubkey": pk(), "name": "esc2", "request_methods": ["get_balance"]}),
        )
        .await;
    assert_eq!(r["error"]["code"], "RESTRICTED", "{r}");
    let r = esc.call("create_connection", json!({"pubkey": pk(), "name": "esc3", "request_methods": ["get_budget"], "notification_types": ["payment_sent"]})).await;
    assert_eq!(r["error"]["code"], "RESTRICTED", "{r}");
    // get_info is answered to every connection: granted without the scope.
    let ok_pk = pk();
    let r = esc
        .call(
            "create_connection",
            json!({"pubkey": ok_pk, "name": "esc4", "request_methods": ["get_info"]}),
        )
        .await;
    assert!(r["result"]["wallet_pubkey"].is_string(), "{r}");
    let bare = h.apps.by_app_pubkey(&ok_pk).await.unwrap().unwrap();
    assert!(!bare.has_scope("get_info"));
    let new_pk = pk();
    let r = s
        .call(
            "create_connection",
            json!({"pubkey": new_pk, "name": "child", "request_methods": ["pay_invoice", "get_balance"], "max_amount": 50_000, "notification_types": ["payment_sent"]}),
        )
        .await;
    let wallet_pk = r["result"]["wallet_pubkey"].as_str().expect("wallet_pubkey").to_string();
    let child = h.apps.by_app_pubkey(&new_pk).await.unwrap().unwrap();
    assert_eq!(child.created_by_app_id, Some(s_id));
    assert_eq!(child.wallet_pubkey.as_deref(), Some(wallet_pk.as_str()));
    assert_eq!(child.max_amount_msat, 50_000);
    assert!(child.has_scope("notifications") && !child.has_scope("superuser"));
    // Wallet auth: the new app knows only its own key, and finds the wallet key through
    // the info event that names it (how the NDK wallet connects through Alby Go).
    let found = s
        .client
        .fetch_events(
            Filter::new()
                .kind(Kind::WalletConnectInfo)
                .pubkey(PublicKey::from_hex(&new_pk).unwrap()),
        )
        .timeout(Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(found.first().expect("info event naming the app").pubkey.to_hex(), wallet_pk);

    let until = Timestamp::now().as_secs() as i64 + 3600;
    h.apps
        .update(
            s_id,
            AppPatch { expires_at: Some(Some(until)), ..Default::default() },
            until - 3600,
        )
        .await
        .unwrap();
    let r = s.call("create_connection", json!({"pubkey": pk(), "name": "fast", "request_methods": ["pay_invoice"], "max_amount": 1000, "budget_renewal": "daily"})).await;
    assert_eq!(r["error"]["code"], "RESTRICTED", "{r}");
    let r = s.call("create_connection", json!({"pubkey": pk(), "name": "long", "request_methods": ["pay_invoice"], "max_amount": 1000, "expires_at": until + 1})).await;
    assert_eq!(r["error"]["code"], "RESTRICTED", "{r}");
    let inherited_pk = pk();
    let r = s.call("create_connection", json!({"pubkey": inherited_pk, "name": "bounded", "request_methods": ["pay_invoice"], "max_amount": 1000})).await;
    assert!(r["result"]["wallet_pubkey"].is_string(), "{r}");
    let bounded = h.apps.by_app_pubkey(&inherited_pk).await.unwrap().unwrap();
    assert_eq!(bounded.expires_at, Some(until));
    assert_eq!(bounded.budget_renewal, "monthly");

    // A connection inside an account hands out that account, never Main.
    let (iso, iso_id) = h.connect(&["superuser", "get_balance"], None, true).await;
    let account = h.apps.get(iso_id).await.unwrap().account_id.unwrap();
    let sibling_pk = pk();
    let r = iso
        .call(
            "create_connection",
            json!({"pubkey": sibling_pk, "name": "y", "request_methods": ["get_balance"]}),
        )
        .await;
    assert!(r["result"]["wallet_pubkey"].is_string(), "{r}");
    let sibling = h.apps.by_app_pubkey(&sibling_pk).await.unwrap().unwrap();
    assert_eq!(sibling.account_id, Some(account), "same account as its maker");
    // Not even to sign with the node key.
    let r = iso
        .call(
            "create_connection",
            json!({"pubkey": pk(), "name": "s", "request_methods": ["sign_message"]}),
        )
        .await;
    assert!(r["error"].is_object(), "{r}");
    // `isolated`: a new, empty account made by the caller.
    let new_pk = pk();
    let r = iso.call("create_connection", json!({"pubkey": new_pk, "name": "y", "request_methods": ["get_balance"], "isolated": true})).await;
    assert!(r["result"]["wallet_pubkey"].is_string(), "{r}");
    let child = h.apps.by_app_pubkey(&new_pk).await.unwrap().unwrap();
    let new_account = h.apps.get(child.account_id.unwrap()).await.unwrap();
    assert!(new_account.is_account() && new_account.id != account);
    assert_eq!(new_account.created_by_app_id, Some(iso_id));
    assert_eq!(h.wallet.app_balance(Some(child.id)).await.unwrap(), 0);
}

#[tokio::test]
async fn delegated_siblings_share_parent_budget() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 0 };
    let (parent, parent_id) = h.connect(&["superuser", "pay_invoice"], Some(100_000), false).await;
    let mut children = Vec::new();
    for _ in 0..2 {
        let pubkey = Keys::generate().public_key().to_hex();
        let r = parent
            .call(
                "create_connection",
                json!({
                    "pubkey": pubkey, "name": "child", "request_methods": ["pay_invoice"],
                    "max_amount": 100_000
                }),
            )
            .await;
        assert!(r["result"]["wallet_pubkey"].is_string(), "{r}");
        children.push(h.apps.by_app_pubkey(&pubkey).await.unwrap().unwrap().id);
    }
    let pay = |app_id, seed| PayRequest {
        app_id: Some(app_id),
        payment: MockBackend::make_invoice(Some(60_000), &sha256_hex(&[seed; 32])),
        max_fee_msat: Some(0),
        ..Default::default()
    };
    let (a, b) =
        tokio::join!(h.wallet.pay(pay(children[0], 71)), h.wallet.pay(pay(children[1], 72)));
    assert_eq!(a.is_ok() as u8 + b.is_ok() as u8, 1, "{a:?} {b:?}");
    assert!(matches!(
        (&a, &b),
        (Err(WalletError::QuotaExceeded), _) | (_, Err(WalletError::QuotaExceeded))
    ));
    assert_eq!(h.wallet.budget(parent_id).await.unwrap().unwrap().used_budget, 60_000);
    let remaining = h
        .wallet
        .pay(PayRequest {
            app_id: Some(children[1]),
            payment: MockBackend::make_invoice(Some(40_000), &sha256_hex(&[73; 32])),
            max_fee_msat: Some(0),
            ..Default::default()
        })
        .await;
    assert!(remaining.is_ok(), "{remaining:?}");
    let over = h
        .wallet
        .pay(PayRequest {
            app_id: Some(children[0]),
            payment: MockBackend::make_invoice(Some(1), &sha256_hex(&[74; 32])),
            max_fee_msat: Some(0),
            ..Default::default()
        })
        .await;
    assert!(matches!(over, Err(WalletError::QuotaExceeded)), "{over:?}");
    assert_eq!(h.wallet.budget(parent_id).await.unwrap().unwrap().used_budget, 100_000);
    // Revoking a child keeps what it spent on the parent's budget.
    let now = Timestamp::now().as_secs() as i64;
    assert_eq!(h.apps.revoke(children[0], now).await.unwrap(), vec![children[0]]);
    assert_eq!(h.wallet.budget(parent_id).await.unwrap().unwrap().used_budget, 100_000);
}

#[tokio::test]
async fn revoking_keeps_payments_with_their_connection() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 0 };
    let (parent, parent_id) = h.connect(&["superuser", "pay_invoice"], None, false).await;
    let (sibling, _) = h.connect(&["list_transactions"], None, false).await;
    let child_pk = Keys::generate().public_key().to_hex();
    let create = json!({"pubkey": child_pk, "name": "child", "request_methods": ["pay_invoice"]});
    let r = parent.call("create_connection", create.clone()).await;
    assert!(r["result"]["wallet_pubkey"].is_string(), "{r}");
    let child = h.apps.by_app_pubkey(&child_pk).await.unwrap().unwrap();
    let hash = sha256_hex(&[81; 32]);
    h.wallet
        .pay(PayRequest {
            app_id: Some(child.id),
            payment: MockBackend::make_invoice(Some(10_000), &hash),
            max_fee_msat: Some(0),
            ..Default::default()
        })
        .await
        .unwrap();

    let now = Timestamp::now().as_secs() as i64;
    assert_eq!(h.apps.revoke(child.id, now).await.unwrap(), vec![child.id]);
    let revoked = h.apps.get(child.id).await.unwrap();
    assert_eq!(revoked.closed_at, Some(now));
    assert!(h.apps.by_app_pubkey(&child_pk).await.unwrap().is_none(), "answers nothing");
    assert!(h.apps.list().await.unwrap().iter().all(|a| a.id != child.id));
    // Its payment stays its own: another app sharing Main does not see it.
    let r = sibling.call("list_transactions", json!({})).await;
    let txs = r["result"]["transactions"].as_array().expect("transactions");
    assert!(txs.iter().all(|t| t["payment_hash"] != hash.as_str()), "{r}");
    assert!(h.apps.revoke(child.id, now).await.unwrap().is_empty());

    // The same app key can be connected again.
    let r = parent.call("create_connection", create).await;
    assert!(r["result"]["wallet_pubkey"].is_string(), "{r}");
    let again = h.apps.by_app_pubkey(&child_pk).await.unwrap().unwrap();
    assert_ne!(again.id, child.id);
    assert_ne!(h.apps.get(child.id).await.unwrap().app_pubkey, child_pk);

    // Revoking a connection revokes those it created.
    let ids = h.apps.revoke(parent_id, now).await.unwrap();
    assert_eq!(ids, vec![parent_id, again.id]);
    assert!(h.apps.get(again.id).await.unwrap().closed_at.is_some());
}

#[tokio::test]
async fn self_payments_between_isolated_apps() {
    let h = harness().await;
    // Any Lightning send would fail: self payments must stay internal.
    *h.node.send.lock().unwrap() = SendBehaviour::Fail;
    let (a, a_id) = h.connect(&["pay_invoice", "get_balance"], None, true).await;
    let (b, b_id) = h.connect(&["make_invoice", "get_balance", "notifications"], None, true).await;
    h.wallet.transfer(None, Some(a_id), 100_000, "fund A".into()).await.unwrap();

    // bolt11
    let inv = b.call("make_invoice", json!({"amount": 10_000})).await;
    let r = a.call("pay_invoice", json!({"invoice": inv["result"]["invoice"]})).await;
    assert_eq!(r["result"]["fees_paid"], 0, "{r}");
    // bolt12 through `pay`
    let o = b.call("make_offer", json!({"amount": 5_000, "description": "item"})).await;
    let uri = format!("bitcoin:?lno={}", o["result"]["offer"].as_str().unwrap());
    let r = a.call("pay", json!({"payment": uri})).await;
    assert_eq!(r["result"]["instruction_type"], "bolt12", "{r}");
    assert_eq!(r["result"]["state"], "settled");
    // hold: A's payment waits until B settles.
    let (pre, hash) = preimage(5);
    let hold = b.call("make_hold_invoice", json!({"amount": 2_000, "payment_hash": hash})).await;
    let invoice = hold["result"]["invoice"].as_str().unwrap().to_string();
    let payer = tokio::spawn(async move {
        let r = a.call("pay_invoice", json!({"invoice": invoice})).await;
        (a, r)
    });
    let n =
        b.wait_notification("hold_invoice_accepted", SECS).await.expect("internal hold accepted");
    assert_eq!(n["amount"], 2_000);
    let r = b.call("settle_hold_invoice", json!({"preimage": pre})).await;
    assert_eq!(r["result"], json!({}), "{r}");
    let (a, r) = payer.await.unwrap();
    assert_eq!(r["result"]["preimage"], pre.as_str());

    let ba = a.call("get_balance", json!({})).await;
    let bb = b.call("get_balance", json!({})).await;
    assert_eq!(ba["result"]["balance"], 100_000 - 17_000);
    assert_eq!(bb["result"]["balance"], 17_000);
    assert!(h.wallet.ledger_check().await.unwrap().is_empty());
    let _ = b_id;
}

#[tokio::test]
async fn multi_pay_invoice_answers_per_item() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 10 };
    // Each payment reserves 10,000 + the 10-sat minimum fee reserve; the budget fits one.
    let (c, _) = h.connect(&["pay_invoice"], Some(25_000), false).await;
    let invs: Vec<String> = (0..3u8)
        .map(|i| MockBackend::make_invoice(Some(10_000), &sha256_hex(&[100 + i; 32])))
        .collect();
    let e = c
        .send_raw(
            json!({"method": "multi_pay_invoice", "params": {"invoices": [
                {"id": "a", "invoice": invs[0]}, {"id": "b", "invoice": invs[1]}, {"id": "c", "invoice": invs[2]}
            ]}}),
            false,
            vec![],
        )
        .await;
    let mut n = c.client.notifications();
    let mut got: Vec<(String, Value)> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while got.len() < 3 {
        let left =
            deadline.checked_duration_since(tokio::time::Instant::now()).expect("3 responses");
        if let Ok(Some(ClientNotification::Event { event, .. })) =
            tokio::time::timeout(left, n.next()).await
        {
            if event.kind == Kind::WalletConnectResponse
                && event.tags.event_ids().any(|id| id == e.id)
            {
                let plain = nip44::decrypt(c.keys.secret_key(), &c.wallet, &event.content).unwrap();
                got.push((
                    event.tags.identifier().unwrap().to_string(),
                    serde_json::from_str(&plain).unwrap(),
                ));
            }
        }
    }
    got.sort_by(|x, y| x.0.cmp(&y.0));
    assert_eq!(got.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
    let ok = got.iter().filter(|g| g.1["result"]["preimage"].is_string()).count();
    let quota = got.iter().filter(|g| g.1["error"]["code"] == "QUOTA_EXCEEDED").count();
    assert_eq!((ok, quota), (1, 2), "{got:?}");
}

#[tokio::test]
async fn pay_and_receive_bip321() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 3 };
    let (c, _) = h.connect(&["pay_invoice", "make_invoice"], None, false).await;
    let r = c.call("receive", json!({"amount": 9_000, "description": "both"})).await;
    let uri = r["result"]["bip321"].as_str().unwrap();
    assert!(uri.contains("lightning=") && uri.contains("lno="), "{uri}");
    assert!(r["result"]["transaction_id"].is_string());
    let r = c.call("receive", json!({})).await;
    assert!(r["result"]["bip321"].as_str().unwrap().starts_with("bitcoin:?lno="));
    assert!(r["result"].get("transaction_id").is_none());

    let bolt11 = MockBackend::make_invoice(Some(1_000), &sha256_hex(&[61; 32]));
    let r = c
        .call("pay", json!({"payment": format!("bitcoin:?lightning={bolt11}"), "payer_note": "hi"}))
        .await;
    assert_eq!(r["error"]["code"], "BAD_REQUEST", "payer_note needs BOLT12");
    let r =
        c.call("pay", json!({"payment": format!("bitcoin:?lightning={bolt11}&req-pop=x")})).await;
    assert_eq!(r["error"]["code"], "BAD_REQUEST");
    let r = c
        .call("pay", json!({"payment": "bitcoin:bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080"}))
        .await;
    assert_eq!(r["error"]["code"], "UNSUPPORTED_PAYMENT_INSTRUCTION", "{r}");
    let r = c
        .call("pay", json!({"payment": format!("bitcoin:?lightning={bolt11}"), "max_fee": 50}))
        .await;
    assert_eq!(r["result"]["instruction_type"], "bolt11", "{r}");
    assert_eq!(r["result"]["fees_paid"], 3);
    assert!(r["result"]["transaction_id"].is_string());
    let r = c
        .call(
            "pay",
            json!({"payment": "lno1mockexternal", "amount": 2_000, "payer_note": "thanks"}),
        )
        .await;
    assert_eq!(r["result"]["instruction_type"], "bolt12", "{r}");
}

#[tokio::test]
async fn stale_payment_requests_are_dropped() {
    let h = harness().await;
    let (c, _) = h.connect(&["pay_invoice", "get_balance"], None, false).await;
    let old = Timestamp::from(Timestamp::now().as_secs() - 7 * 3600);
    let body =
        json!({"method": "pay_invoice", "params": {"invoice": "lnbcrtmock1000hx"}}).to_string();
    let content = nip44::encrypt(c.keys.secret_key(), &c.wallet, body, nip44::Version::V2).unwrap();
    let ev = EventBuilder::new(Kind::WalletConnectRequest, content)
        .tags([Tag::public_key(c.wallet), Tag::custom("encryption", ["nip44_v2"])])
        .custom_created_at(old)
        .finalize(&c.keys)
        .unwrap();
    c.client.send_event(&ev).await.unwrap();
    assert!(c.wait_response(ev.id, false, Duration::from_secs(2)).await.is_none());
}

#[tokio::test]
async fn sign_message_for_non_isolated() {
    let h = harness().await;
    let (c, _) = h.connect(&["sign_message"], None, false).await;
    let r = c.call("sign_message", json!({"message": "hello"})).await;
    assert_eq!(r["result"]["message"], "hello");
    assert!(r["result"]["signature"].is_string(), "{r}");
}
