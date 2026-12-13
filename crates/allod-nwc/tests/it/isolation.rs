//! SPEC §16.3 isolation property test. For several random data sets: app A is an account,
//! B an isolated connection, C a connection that is not isolated. Each makes invoices (paid and unpaid), offers (paid), hold
//! invoices (accepted) and outgoing payments. Then every NWC method is called by every
//! app, including lookups with the other apps' identifiers. No response or notification
//! of an app may contain an identifier of another app's rows.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::common::*;
use allod_core::wallet::TxFilter;
use allod_ln::mock::{sha256_hex, MockBackend, SendBehaviour};
use futures_util::future::join_all;
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde_json::{json, Value};

const SCOPES: &[&str] = &[
    "pay_invoice",
    "get_balance",
    "get_info",
    "make_invoice",
    "lookup_invoice",
    "list_transactions",
    "notifications",
];

/// Every identifier of an app's rows and offers.
async fn identifiers(h: &H, app_id: i64, offers: &[String]) -> HashSet<String> {
    let (rows, _) = h
        .wallet
        .transactions(&TxFilter {
            app_id: Some(Some(app_id)),
            include_unpaid: true,
            limit: 1000,
            ..Default::default()
        })
        .await
        .unwrap();
    let mut ids: HashSet<String> = offers.iter().cloned().collect();
    for t in rows {
        ids.insert(t.public_id);
        ids.extend(t.payment_hash);
        ids.extend(t.payment_request);
        ids.extend(t.offer_id);
        ids.extend(t.preimage);
    }
    ids
}

fn leaks(text: &str, foreign: &HashSet<String>) -> Vec<String> {
    foreign.iter().filter(|id| id.len() >= 20 && text.contains(id.as_str())).cloned().collect()
}

// One test per data set, so they run in parallel.
#[tokio::test]
async fn apps_never_see_each_others_rows_0() {
    run(0).await;
}

#[tokio::test]
async fn apps_never_see_each_others_rows_1() {
    run(1).await;
}

#[tokio::test]
async fn apps_never_see_each_others_rows_2() {
    run(2).await;
}

#[tokio::test]
async fn apps_never_see_each_others_rows_3() {
    run(3).await;
}

async fn run(seed: u64) {
    let mut rng = StdRng::seed_from_u64(seed);
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 0 };
    // A is an account (SPEC §10), B an isolated connection: both must be sealed off.
    let (a, a_id) = h.account("A").await;
    let (b, b_id) = h.connect(SCOPES, None, true).await;
    let (c, c_id) = h.connect(SCOPES, None, false).await;
    for id in [a_id, b_id] {
        h.wallet.transfer(None, Some(id), 500_000, "fund".into()).await.unwrap();
    }
    let apps = [("A", &a, a_id), ("B", &b, b_id), ("C", &c, c_id)];
    let mut offers: HashMap<i64, Vec<String>> = HashMap::new();
    let mut tag: u8 = (seed as u8) * 60;

    // Data.
    for (_, cl, id) in &apps {
        for _ in 0..rng.gen_range(1..=3) {
            let r = cl.call("make_invoice", json!({"amount": rng.gen_range(1_000..9_000)})).await;
            let hash = r["result"]["payment_hash"].as_str().unwrap().to_string();
            if rng.gen_bool(0.6) {
                h.node.pay_invoice(&hash, r["result"]["amount"].as_u64().unwrap());
            }
        }
        for _ in 0..rng.gen_range(1..=2) {
            let r = cl.call("make_offer", json!({"description": "o"})).await;
            let offer_id = r["result"]["offer_id"].as_str().unwrap().to_string();
            offers
                .entry(*id)
                .or_default()
                .extend([offer_id.clone(), r["result"]["offer"].as_str().unwrap().into()]);
            h.node.pay_offer(&offer_id, rng.gen_range(1_000..5_000), Some("note".into()));
        }
        for _ in 0..rng.gen_range(0..=2) {
            tag = tag.wrapping_add(1);
            let inv = MockBackend::make_invoice(
                Some(rng.gen_range(1_000..4_000)),
                &sha256_hex(&[tag; 32]),
            );
            cl.call("pay_invoice", json!({"invoice": inv})).await;
        }
        if rng.gen_bool(0.5) {
            tag = tag.wrapping_add(1);
            let hash = sha256_hex(&[tag, 7, 7, 7]);
            cl.call("make_hold_invoice", json!({"amount": 3_000, "payment_hash": hash})).await;
            h.node.hold_htlc(&hash, 3_000, 900);
        }
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut ids: HashMap<i64, HashSet<String>> = HashMap::new();
    for (_, _, id) in &apps {
        ids.insert(
            *id,
            identifiers(&h, *id, offers.get(id).map(Vec::as_slice).unwrap_or(&[])).await,
        );
    }

    // Every method, from every app. Each connection has its own rate limit, so the apps
    // run side by side: first each one's own calls, then every probe of the others' rows
    // (which then include the invoices those calls made).
    let responses = join_all(apps.iter().map(|(_, cl, _)| async move {
        let mut responses: Vec<Value> = Vec::new();
        for (m, p) in [
            ("get_info", json!({})),
            ("get_balance", json!({})),
            ("get_budget", json!({})),
            ("list_transactions", json!({"unpaid": true, "limit": 100})),
            ("list_transactions", json!({"type": "incoming", "limit": 100})),
            ("make_invoice", json!({"amount": 1_000})),
            ("receive", json!({"amount": 2_000})),
        ] {
            responses.push(cl.call(m, p).await);
        }
        responses
    }))
    .await;
    let (h, ids) = (&h, &ids);
    join_all(apps.iter().zip(responses).map(|((name, cl, me), responses)| async move {
        let foreign: HashSet<String> =
            ids.iter().filter(|(k, _)| *k != me).flat_map(|(_, v)| v.iter().cloned()).collect();
        for (other, set) in ids.iter().filter(|(k, _)| *k != me) {
            let (rows, _) = h
                .wallet
                .transactions(&TxFilter {
                    app_id: Some(Some(*other)),
                    include_unpaid: true,
                    limit: 1000,
                    ..Default::default()
                })
                .await
                .unwrap();
            for t in rows.iter().take(4) {
                let hash = t.payment_hash.clone().unwrap_or_default();
                let mut probes = vec![
                    ("lookup_payment", json!({"transaction_id": t.public_id})),
                    ("lookup_invoice", json!({"payment_hash": hash})),
                    ("lookup_payment", json!({"payment_hash": hash})),
                    ("cancel_hold_invoice", json!({"payment_hash": hash})),
                ];
                if let Some(o) = &t.offer_id {
                    probes.push((
                        "lookup_payment",
                        json!({"payment_type": "bolt12", "lookup": {"offer_id": o}}),
                    ));
                }
                if let Some(inv) = &t.payment_request {
                    probes.push(("lookup_invoice", json!({"invoice": inv})));
                }
                for (m, p) in probes {
                    let r = cl.call(m, p.clone()).await;
                    assert!(
                        r.get("result").is_none() || m == "lookup_invoice" && hash.is_empty(),
                        "seed {seed}: {name} {m} {p} on app {other}'s row answered {r}"
                    );
                    assert!(
                        matches!(
                            r["error"]["code"].as_str(),
                            Some("NOT_FOUND") | Some("BAD_REQUEST")
                        ),
                        "seed {seed}: {name} {m}: {r}"
                    );
                }
            }
            let _ = set;
        }
        for r in &responses {
            let text = r.to_string();
            let l = leaks(&text, &foreign);
            assert!(l.is_empty(), "seed {seed}: {name} saw foreign identifiers {l:?} in {text}");
        }
        // Notifications too.
        while let Some(n) = cl.wait_notification("payment_received", Duration::from_millis(1)).await
        {
            let l = leaks(&n.to_string(), &foreign);
            assert!(l.is_empty(), "seed {seed}: {name} notified about {l:?}");
        }
        while let Some(n) =
            cl.wait_notification("hold_invoice_accepted", Duration::from_millis(1)).await
        {
            let l = leaks(&n.to_string(), &foreign);
            assert!(l.is_empty(), "seed {seed}: {name} notified about {l:?}");
        }
        while let Some(n) = cl.wait_notification("payment_sent", Duration::from_millis(1)).await {
            let l = leaks(&n.to_string(), &foreign);
            assert!(l.is_empty(), "seed {seed}: {name} notified about {l:?}");
        }
    }))
    .await;
    // The isolated apps' own lists contain exactly their own rows.
    for (name, cl, me) in &apps[..2] {
        let r = cl.call("list_transactions", json!({"unpaid": true, "limit": 100})).await;
        // Fresh: the probe phase created more of the app's own invoices.
        let own = &identifiers(h, *me, offers.get(me).map(Vec::as_slice).unwrap_or(&[])).await;
        for t in r["result"]["transactions"].as_array().unwrap() {
            let tid = t["transaction_id"].as_str().unwrap();
            assert!(own.contains(tid), "seed {seed}: {name} listed a row that is not its own: {t}");
        }
    }
    assert!(h.wallet.ledger_check().await.unwrap().is_empty());
}

/// A Lightning address service's connection made for an account (SPEC §12.6): its
/// invoices belong to the account (balance, history), and it sees those invoices only.
#[tokio::test]
async fn an_address_service_connection_makes_its_accounts_invoices() {
    let h = harness().await;
    let (_kid, kid_id) = h.account("Kid").await;
    let (svc, svc_id) = h
        .connect_with(allod_core::apps::NewApp {
            name: "Alby Lightning address (Kid)".into(),
            scopes: ["get_info", "make_invoice", "lookup_invoice", "list_transactions"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            budget_renewal: Some("never".into()),
            metadata: Some(json!({"allod_kind": "alby", "account": kid_id})),
            ..Default::default()
        })
        .await;
    let (other, _) = h.connect(&["lookup_invoice", "list_transactions"], None, true).await;

    let r = svc.call("make_invoice", json!({"amount": 21_000})).await;
    let hash = r["result"]["payment_hash"].as_str().unwrap().to_string();
    h.node.pay_invoice(&hash, 21_000);
    h.wallet.reconcile().await.unwrap();

    // The account got it.
    assert_eq!(h.wallet.balance(Some(kid_id)).await.unwrap(), 21_000);
    let (rows, _) = h
        .wallet
        .transactions(&TxFilter { app_id: Some(Some(kid_id)), limit: 10, ..Default::default() })
        .await
        .unwrap();
    assert!(
        rows.iter().any(|t| t.payment_hash.as_deref() == Some(hash.as_str())),
        "in the account's history"
    );

    // The service's connection sees its invoice; another connection does not.
    let r = svc.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(r["result"]["payment_hash"], hash.as_str(), "{r}");
    let r = other.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert!(r["error"].is_object(), "{r}");
    let r = svc.call("list_transactions", json!({})).await;
    assert_eq!(r["result"]["transactions"].as_array().unwrap().len(), 1, "only its own invoice");
    let _ = svc_id;
}

#[tokio::test]
async fn ordinary_main_connections_do_not_read_each_others_rows() {
    let h = harness().await;
    let scopes = ["make_invoice", "lookup_invoice", "list_transactions"];
    let (a, _) = h.connect(&scopes, None, false).await;
    let (b, _) = h.connect(&scopes, None, false).await;
    let invoice = a.call("make_invoice", json!({"amount": 21_000})).await;
    let hash = invoice["result"]["payment_hash"].as_str().unwrap().to_string();
    h.node.pay_invoice(&hash, 21_000);
    h.wallet.reconcile().await.unwrap();

    let rows = a.call("list_transactions", json!({"limit": 100})).await;
    assert!(rows["result"]["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tx| tx["payment_hash"] == hash));
    assert!(a.call("lookup_invoice", json!({"payment_hash": hash})).await["result"]["state"]
        .is_string());

    let rows = b.call("list_transactions", json!({"unpaid": true, "limit": 100})).await;
    assert!(!rows["result"]["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tx| tx["payment_hash"] == hash));
    let looked = b.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(looked["error"]["code"], "NOT_FOUND", "{looked}");
    let looked = b.call("lookup_payment", json!({"payment_hash": hash})).await;
    assert_eq!(looked["error"]["code"], "NOT_FOUND", "{looked}");
}
