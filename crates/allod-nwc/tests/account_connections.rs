//! Several connections in one account: they share its balance and history, each keeps
//! its own budget, and a connection on Main sees none of it.

mod common;

use std::time::Duration;

use allod_core::apps::NewApp;
use allod_ln::mock::{sha256_hex, MockBackend, SendBehaviour};
use common::*;
use serde_json::json;

const SECS: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(1500);

#[tokio::test]
async fn connections_share_their_account() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 0 };
    let scopes: Vec<String> =
        ["pay_invoice", "make_invoice", "get_balance", "list_transactions", "notifications"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    let (a, a_id) = h
        .connect_idle(NewApp {
            name: "phone".into(),
            scopes: scopes.clone(),
            max_amount_msat: Some(40_000),
            budget_renewal: Some("never".into()),
            new_account: Some(allod_core::apps::NewAccountRef { name: "Shop".into() }),
            ..Default::default()
        })
        .await;
    let account = h.apps.get(a_id).await.unwrap().account_id.unwrap();
    let (b, b_id) = h
        .connect_idle(NewApp {
            name: "till".into(),
            scopes,
            max_amount_msat: Some(30_000),
            budget_renewal: Some("never".into()),
            account_id: Some(account),
            ..Default::default()
        })
        .await;
    let (m, _) =
        h.connect(&["list_transactions", "notifications", "get_balance"], None, false).await;
    a.wait_until_served().await;
    b.wait_until_served().await;

    // A top-up reaches every connection of the account.
    h.wallet.transfer(None, Some(account), 100_000, "fund".into()).await.unwrap();
    for c in [&a, &b] {
        let n = c.wait_notification("payment_received", SECS).await.expect("top-up told");
        assert_eq!(n["amount"], 100_000);
        let r = c.call("get_balance", json!({})).await;
        assert_eq!(r["result"]["balance"], 100_000, "{r}");
    }

    // B receives: A is told too (both have the notifications scope), Main is not.
    let inv = b.call("make_invoice", json!({"amount": 20_000})).await;
    let hash = inv["result"]["payment_hash"].as_str().unwrap().to_string();
    h.node.pay_invoice(&hash, 20_000);
    for c in [&a, &b] {
        let n = c.wait_notification("payment_received", SECS).await.expect("notified");
        assert_eq!(n["payment_hash"], hash.as_str());
    }
    assert!(m.wait_notification("payment_received", QUIET).await.is_none(), "Main sees none");

    // Each budget is its own: A may spend 40 sats, B 30, from the shared 120 (a payment
    // reserves at least 10 sats of fees against the budget until it settles).
    let r = pay(&a, 1, 25_000).await;
    assert!(r["result"]["preimage"].is_string(), "{r}");
    let r = pay(&b, 2, 20_000).await;
    assert!(r["result"]["preimage"].is_string(), "B's budget is not A's: {r}");
    let r = pay(&a, 3, 6_000).await;
    assert_eq!(r["error"]["code"], "QUOTA_EXCEEDED", "{r}");
    let r = b.call("get_balance", json!({})).await;
    assert_eq!(r["result"]["balance"], 120_000 - 25_000 - 20_000);

    // Both see the account's whole history.
    for c in [&a, &b] {
        let r = c.call("list_transactions", json!({})).await;
        assert_eq!(r["result"]["total_count"], 4, "{r}");
    }
    // Main sees only its own side of the top-up.
    let r = m.call("list_transactions", json!({})).await;
    assert_eq!(r["result"]["total_count"], 1, "{r}");
    assert_eq!(r["result"]["transactions"][0]["type"], "outgoing");

    // Revoking A leaves B and the account alone.
    h.apps.revoke(a_id, 0).await.unwrap();
    let r = b.call("get_balance", json!({})).await;
    assert_eq!(r["result"]["balance"], 75_000);
    assert!(h.apps.get(b_id).await.unwrap().closed_at.is_none());
}

async fn pay(c: &C, seed: u8, amount: u64) -> serde_json::Value {
    let invoice = MockBackend::make_invoice(Some(amount), &sha256_hex(&[seed; 32]));
    c.call("pay_invoice", json!({"invoice": invoice})).await
}
