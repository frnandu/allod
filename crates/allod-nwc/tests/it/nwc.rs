//! NWC handler tests, M4 core methods (SPEC §16.2).

use std::time::{Duration, Instant};

use crate::common::*;
use allod_core::apps::{
    RequestAdmission, NWC_REQUEST_BYTES_GLOBAL, NWC_REQUEST_BYTES_PER_APP, NWC_REQUEST_ROWS_GLOBAL,
    NWC_REQUEST_ROWS_PER_APP,
};
use allod_ln::mock::{sha256_hex, MockBackend, SendBehaviour};
use futures_util::future::join_all;
use futures_util::StreamExt;
use nostr::prelude::*;
use nostr_sdk::client::{Client, ClientNotification};
use serde_json::json;

#[tokio::test]
async fn info_event_and_get_info() {
    let h = harness().await;
    let (c, _) = h.connect(&["get_info", "get_balance", "pay_invoice"], None, false).await;
    // Info event signed by the wallet key, listing the effective methods.
    let events = c
        .client
        .fetch_events(Filter::new().kind(Kind::WalletConnectInfo).author(c.wallet))
        .timeout(Duration::from_secs(5))
        .await
        .unwrap();
    let info = events.first().expect("info event");
    assert_eq!(info.content, "get_info get_budget get_balance pay_invoice multi_pay_invoice pay");
    assert!(info.tags.iter().any(|t| t.as_slice() == ["extensions", "06 08 321"]));
    assert!(info.tags.iter().any(|t| t.as_slice() == ["encryption", "nip44_v2 nip04"]));

    let r = c.call("get_info", json!({})).await;
    assert_eq!(r["result_type"], "get_info");
    assert_eq!(r["result"]["network"], "regtest");
    assert_eq!(
        r["result"]["methods"],
        json!(["get_info", "get_budget", "get_balance", "pay_invoice", "multi_pay_invoice", "pay"])
    );
    let r = c.call("get_balance", json!({})).await;
    // Main has a ledger balance, but the mock node has no usable outbound channels.
    assert_eq!(r["result"]["balance"], 0);
    let r = c.call("get_budget", json!({})).await;
    assert_eq!(r["result"], json!({}));
}

#[tokio::test]
async fn pay_invoice_respects_the_budget() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 1_000 };
    let (c, _) = h.connect(&["pay_invoice"], Some(150_000), false).await;
    let inv = MockBackend::make_invoice(Some(100_000), &sha256_hex(&[7; 32]));
    let r = c.call("pay_invoice", json!({"invoice": inv, "metadata": {"order": 1}})).await;
    assert_eq!(r["result_type"], "pay_invoice");
    assert_eq!(r["result"]["fees_paid"], 1_000);
    assert!(r["result"]["preimage"].as_str().is_some_and(|p| p.len() == 64));
    let b = c.call("get_budget", json!({})).await;
    assert_eq!(b["result"]["used_budget"], 101_000);
    assert_eq!(b["result"]["total_budget"], 150_000);
    assert_eq!(b["result"]["renewal_period"], "monthly");
    assert!(b["result"]["renews_at"].as_i64().is_some());
    // 101k used + 60k + reserve > 150k.
    let inv2 = MockBackend::make_invoice(Some(60_000), &sha256_hex(&[8; 32]));
    let r = c.call("pay_invoice", json!({"invoice": inv2})).await;
    assert_eq!(r["error"]["code"], "QUOTA_EXCEEDED");
    // Paying the same invoice twice is an error, not a second payment.
    let r = c.call("pay_invoice", json!({"invoice": inv})).await;
    assert!(r["error"]["code"].is_string());
}

#[tokio::test]
async fn failed_payment_returns_payment_failed() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Fail;
    let (c, _) = h.connect(&["pay_invoice"], None, false).await;
    let inv = MockBackend::make_invoice(Some(10_000), &sha256_hex(&[9; 32]));
    let r = c.call("pay_invoice", json!({"invoice": inv})).await;
    assert_eq!(r["error"]["code"], "PAYMENT_FAILED");
}

#[tokio::test]
async fn make_and_lookup_invoice_with_visibility() {
    let h = harness().await;
    let (c, _) = h.connect(&["make_invoice", "lookup_invoice"], None, false).await;
    let r = c
        .call(
            "make_invoice",
            json!({"amount": 21_000, "description": "coffee", "metadata": {"a": "b"}}),
        )
        .await;
    let tx = &r["result"];
    assert_eq!(tx["type"], "incoming");
    assert_eq!(tx["state"], "pending");
    assert_eq!(tx["amount"], 21_000);
    assert_eq!(tx["description"], "coffee");
    assert_eq!(tx["metadata"], json!({"a": "b"}));
    let hash = tx["payment_hash"].as_str().unwrap().to_string();
    let invoice = tx["invoice"].as_str().unwrap().to_string();

    let r = c.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(r["result"]["invoice"], invoice.as_str());
    let r = c.call("lookup_invoice", json!({"invoice": invoice})).await;
    assert_eq!(r["result"]["payment_hash"], hash.as_str());

    // An isolated connection cannot see it.
    let (iso, _) = h.connect(&["lookup_invoice"], None, true).await;
    let r = iso.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(r["error"]["code"], "NOT_FOUND");

    // Paid: the lookup reports settled.
    h.node.pay_invoice(&hash, 21_000);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = c.call("lookup_invoice", json!({"payment_hash": hash})).await;
    assert_eq!(r["result"]["state"], "settled");
    assert!(r["result"]["settled_at"].as_i64().is_some());
}

#[tokio::test]
async fn pipeline_rules() {
    let h = harness().await;
    let (c, id) = h.connect(&["get_balance"], None, false).await;
    // Missing scope → RESTRICTED (and audited).
    let r = c.call("pay_invoice", json!({"invoice": "lnbc1"})).await;
    assert_eq!(r["error"]["code"], "RESTRICTED");
    // Unknown method.
    let r = c.call("make_coffee", json!({})).await;
    assert_eq!(r["error"]["code"], "NOT_IMPLEMENTED");
    // NIP-04 requests get NIP-04 answers.
    let e = c.send_raw(json!({"method": "get_balance", "params": {}}), true, vec![]).await;
    let r = c.wait_response(e.id, true, Duration::from_secs(10)).await.expect("nip04 response");
    assert!(r["result"]["balance"].is_number());
    // Unsupported encryption.
    let ev = EventBuilder::new(Kind::WalletConnectRequest, "x")
        .tags([Tag::public_key(c.wallet), Tag::custom("encryption", ["rot13"])])
        .finalize(&c.keys)
        .unwrap();
    c.client.send_event(&ev).await.unwrap();
    let r = c.wait_response(ev.id, false, Duration::from_secs(10)).await.expect("error response");
    assert_eq!(r["error"]["code"], "UNSUPPORTED_ENCRYPTION");
    // Expired request (NIP-40): no reply.
    let past = Timestamp::from(Timestamp::now().as_secs() - 10);
    let e = c
        .send_raw(
            json!({"method": "get_balance", "params": {}}),
            false,
            vec![Tag::expiration(past)],
        )
        .await;
    assert!(c.wait_response(e.id, false, Duration::from_secs(2)).await.is_none());
    // The same event twice is answered once.
    let e = c.send_raw(json!({"method": "get_balance", "params": {}}), false, vec![]).await;
    assert!(c.wait_response(e.id, false, Duration::from_secs(10)).await.is_some());
    c.client.send_event(&e).await.unwrap();
    assert!(c.wait_response(e.id, false, Duration::from_secs(2)).await.is_none());
    // Request log keeps the method only.
    let log = h.apps.requests(id, 50).await.unwrap();
    assert!(log.iter().any(|l| l.method.as_deref() == Some("pay_invoice") && l.state == "error"));
    assert!(log
        .iter()
        .any(|l| l.method.as_deref() == Some("get_balance") && l.state == "executed"));
}

#[tokio::test]
async fn unknown_and_expired_connections() {
    let h = harness().await;
    let (c, id) = h.connect(&["get_balance"], None, false).await;
    // A stranger writing to this wallet key gets no answer.
    let stranger = C::new(c.client.clone(), Keys::generate(), c.wallet);
    let e = stranger.send_raw(json!({"method": "get_balance", "params": {}}), false, vec![]).await;
    assert!(stranger.wait_response(e.id, false, Duration::from_secs(2)).await.is_none());
    // Expired connection → EXPIRED.
    let now = Timestamp::now().as_secs() as i64;
    h.apps
        .update(
            id,
            allod_core::apps::AppPatch { expires_at: Some(Some(now - 1)), ..Default::default() },
            now,
        )
        .await
        .unwrap();
    // Requests already subscribed still arrive until the service resubscribes.
    let e = c.send_raw(json!({"method": "get_balance", "params": {}}), false, vec![]).await;
    if let Some(r) = c.wait_response(e.id, false, Duration::from_secs(3)).await {
        assert_eq!(r["error"]["code"], "EXPIRED");
    }
}

/// SPEC §16.2: a duplicate event id is handled once, and a NIP-40 expired request is
/// dropped. The events go straight into the pipeline, so a relay's own dedupe or
/// expiration handling cannot hide a bug in Allod.
#[tokio::test]
async fn duplicate_and_expired_requests_bypassing_the_relay() {
    let h = harness().await;
    let (c, id) = h.connect(&["get_balance"], None, false).await;
    let make = |extra: Vec<Tag>| {
        let body = json!({"method": "get_balance", "params": {}}).to_string();
        let content =
            nip44::encrypt(c.keys.secret_key(), &c.wallet, body, nip44::Version::V2).unwrap();
        let mut tags = vec![Tag::public_key(c.wallet), Tag::custom("encryption", ["nip44_v2"])];
        tags.extend(extra);
        EventBuilder::new(Kind::WalletConnectRequest, content).tags(tags).finalize(&c.keys).unwrap()
    };

    // Duplicate: the pipeline sees the same event three times, logs and answers it once.
    let dup = make(vec![]);
    let mut rx = c.client.notifications();
    for _ in 0..3 {
        h.nwc.clone().handle_event(dup.clone()).await;
    }
    let answers = count_responses(&mut rx, dup.id).await;
    assert_eq!(answers, 1, "one response for a duplicated event");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM request_events WHERE nostr_id = $1")
        .bind(dup.id.to_hex())
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);

    // NIP-40: expired → dropped without reply or durable row. Future expiration works.
    let expired = make(vec![Tag::expiration(Timestamp::from(Timestamp::now().as_secs() - 5))]);
    let mut rx = c.client.notifications();
    h.nwc.clone().handle_event(expired.clone()).await;
    assert_eq!(count_responses(&mut rx, expired.id).await, 0, "expired request answered");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM request_events WHERE nostr_id = $1")
        .bind(expired.id.to_hex())
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let live = make(vec![Tag::expiration(Timestamp::from(Timestamp::now().as_secs() + 600))]);
    let mut rx = c.client.notifications();
    h.nwc.clone().handle_event(live.clone()).await;
    assert_eq!(count_responses(&mut rx, live.id).await, 1);

    // Stale (> 6 h) payment request: dropped; a stale read-only request is still answered.
    let old = Timestamp::from(Timestamp::now().as_secs() - 7 * 3600);
    let body = json!({"method": "pay_invoice", "params": {"invoice": "lnbcrtmock1hx"}}).to_string();
    let content = nip44::encrypt(c.keys.secret_key(), &c.wallet, body, nip44::Version::V2).unwrap();
    let stale_pay = EventBuilder::new(Kind::WalletConnectRequest, content)
        .tags([Tag::public_key(c.wallet), Tag::custom("encryption", ["nip44_v2"])])
        .custom_created_at(old)
        .finalize(&c.keys)
        .unwrap();
    let mut rx = c.client.notifications();
    h.nwc.clone().handle_event(stale_pay.clone()).await;
    assert_eq!(count_responses(&mut rx, stale_pay.id).await, 0, "stale payment answered");
    let body = json!({"method": "get_balance", "params": {}}).to_string();
    let content = nip44::encrypt(c.keys.secret_key(), &c.wallet, body, nip44::Version::V2).unwrap();
    let stale_read = EventBuilder::new(Kind::WalletConnectRequest, content)
        .tags([Tag::public_key(c.wallet), Tag::custom("encryption", ["nip44_v2"])])
        .custom_created_at(old)
        .finalize(&c.keys)
        .unwrap();
    let mut rx = c.client.notifications();
    h.nwc.clone().handle_event(stale_read.clone()).await;
    assert_eq!(count_responses(&mut rx, stale_read.id).await, 1, "stale read-only request");
    let _ = id;
}

#[tokio::test]
async fn create_connection_replay_cannot_restore_revoked_key() {
    let h = harness().await;
    let (parent, _) = h.connect(&["superuser", "pay_invoice"], None, false).await;
    let make = |pubkey: &str, expiry: Option<u64>, created_at: Option<u64>| {
        let body = json!({
            "method": "create_connection",
            "params": {"pubkey": pubkey, "name": "child", "request_methods": ["pay_invoice"]}
        });
        let content = nip44::encrypt(
            parent.keys.secret_key(),
            &parent.wallet,
            body.to_string(),
            nip44::Version::V2,
        )
        .unwrap();
        let mut tags =
            vec![Tag::public_key(parent.wallet), Tag::custom("encryption", ["nip44_v2"])];
        if let Some(expiry) = expiry {
            tags.push(Tag::expiration(Timestamp::from(expiry)));
        }
        let mut event = EventBuilder::new(Kind::WalletConnectRequest, content).tags(tags);
        if let Some(created_at) = created_at {
            event = event.custom_created_at(Timestamp::from(created_at));
        }
        event.finalize(&parent.keys).unwrap()
    };
    let now = Timestamp::now().as_secs();
    let absent_pk = Keys::generate().public_key().to_hex();
    let absent = make(&absent_pk, None, None);
    let mut rx = parent.client.notifications();
    h.nwc.clone().handle_event(absent.clone()).await;
    assert_eq!(count_responses(&mut rx, absent.id).await, 1);
    // Alby Go sends no NIP-40 tag: the request is still served.
    assert!(h.apps.by_app_pubkey(&absent_pk).await.unwrap().is_some());

    let long_pk = Keys::generate().public_key().to_hex();
    let long = make(&long_pk, Some(now + 3600), None);
    let mut rx = parent.client.notifications();
    h.nwc.clone().handle_event(long.clone()).await;
    assert_eq!(count_responses(&mut rx, long.id).await, 1);
    assert!(h.apps.by_app_pubkey(&long_pk).await.unwrap().is_some());

    // Replaying the tagless request after its child is revoked does not bring it back.
    let absent_child = h.apps.by_app_pubkey(&absent_pk).await.unwrap().unwrap();
    h.apps.regenerate(absent_child.id, now as i64).await.unwrap();
    let mut rx = parent.client.notifications();
    h.nwc.clone().handle_event(absent.clone()).await;
    assert_eq!(count_responses(&mut rx, absent.id).await, 0);
    assert!(h.apps.by_app_pubkey(&absent_pk).await.unwrap().is_none());

    let old_pk = Keys::generate().public_key().to_hex();
    let old = make(&old_pk, None, Some(now - 7 * 3600));
    let mut rx = parent.client.notifications();
    h.nwc.clone().handle_event(old.clone()).await;
    assert_eq!(count_responses(&mut rx, old.id).await, 0);
    assert!(h.apps.by_app_pubkey(&old_pk).await.unwrap().is_none());

    let child_pk = Keys::generate().public_key().to_hex();
    let create = make(&child_pk, Some(now + 600), None);
    let mut rx = parent.client.notifications();
    h.nwc.clone().handle_event(create.clone()).await;
    assert_eq!(count_responses(&mut rx, create.id).await, 1);
    let child = h.apps.by_app_pubkey(&child_pk).await.unwrap().expect("created child");
    h.apps.regenerate(child.id, now as i64).await.unwrap();
    assert!(h.apps.by_app_pubkey(&child_pk).await.unwrap().is_none());

    let mut rx = parent.client.notifications();
    h.nwc.clone().handle_event(create.clone()).await;
    assert_eq!(count_responses(&mut rx, create.id).await, 0);
    assert!(h.apps.by_app_pubkey(&child_pk).await.unwrap().is_none());
}

#[tokio::test]
async fn unknown_author_flood_does_not_log_requests_or_delay_payment() {
    let h = harness().await;
    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 1_000 };
    let (payer, _) = h.connect(&["pay_invoice"], None, false).await;
    let attacker = Client::builder().build();
    attacker.add_relay(h.relay_url.as_str()).await.unwrap();
    attacker.connect().await;
    let attacker_keys = Keys::generate();
    let wallet = payer.wallet;
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let mut started_tx = Some(started_tx);
    let flood = tokio::spawn(async move {
        for i in 0..100 {
            let event = EventBuilder::new(Kind::WalletConnectRequest, i.to_string())
                .tags([Tag::public_key(wallet)])
                .finalize(&attacker_keys)
                .unwrap();
            attacker.send_event(&event).await.unwrap();
            if i == 9 {
                let _ = started_tx.take().unwrap().send(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    started_rx.await.unwrap();
    let invoice = MockBackend::make_invoice(Some(10_000), &sha256_hex(&[61; 32]));
    let start = Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        payer.call("pay_invoice", json!({"invoice": invoice})),
    )
    .await
    .expect("payment stalled behind unknown events");
    assert!(result["result"]["preimage"].is_string());
    assert!(start.elapsed() < Duration::from_secs(5));
    tokio::time::timeout(Duration::from_secs(10), flood)
        .await
        .expect("attacker relay flood stalled")
        .unwrap();
    let unknown_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM request_events WHERE app_id IS NULL")
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(unknown_rows, 0);
}

#[tokio::test]
async fn oversized_nwc_event_is_dropped_before_logging() {
    let h = harness().await;
    let (client, _) = h.connect(&["get_balance"], None, false).await;
    let event = EventBuilder::new(Kind::WalletConnectRequest, "x".repeat(65 * 1024))
        .tags([Tag::public_key(client.wallet)])
        .finalize(&client.keys)
        .unwrap();
    h.nwc.clone().handle_event(event.clone()).await;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM request_events WHERE nostr_id = $1")
        .bind(event.id.to_hex())
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn undecryptable_known_app_event_is_not_logged() {
    let h = harness().await;
    let (client, _) = h.connect(&["get_balance"], None, false).await;
    let event = EventBuilder::new(Kind::WalletConnectRequest, "not ciphertext")
        .tags([Tag::public_key(client.wallet), Tag::custom("encryption", ["nip44_v2"])])
        .finalize(&client.keys)
        .unwrap();
    h.nwc.clone().handle_event(event.clone()).await;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM request_events WHERE nostr_id = $1")
        .bind(event.id.to_hex())
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn permission_denial_audit_is_rate_limited() {
    let h = harness().await;
    let (client, app_id) = h.connect(&["get_info"], None, false).await;
    let mut requests = Vec::new();
    for i in 0..50 {
        let body = json!({"method": "get_balance", "params": {"attempt": i}}).to_string();
        let content =
            nip44::encrypt(client.keys.secret_key(), &client.wallet, body, nip44::Version::V2)
                .unwrap();
        let event = EventBuilder::new(Kind::WalletConnectRequest, content)
            .tags([Tag::public_key(client.wallet), Tag::custom("encryption", ["nip44_v2"])])
            .finalize(&client.keys)
            .unwrap();
        requests.push(h.nwc.clone().handle_event(event));
    }
    join_all(requests).await;
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE kind = 'nwc_permission_denied' AND app_id = $1",
    )
    .bind(app_id)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    // Concurrent excess may be dropped by per-app ingress admission before it can create an
    // audit write; admitted denials still never exceed the execution-rate burst.
    assert!((1..=30).contains(&count), "{count} denial audits");
}

/// Responses to `req` seen by the client within 2 s.
async fn count_responses(
    rx: &mut (impl futures_util::Stream<Item = ClientNotification> + Unpin),
    req: EventId,
) -> usize {
    let mut n = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
        match tokio::time::timeout(left, rx.next()).await {
            Ok(Some(ClientNotification::Event { event, .. }))
                if event.kind == Kind::WalletConnectResponse
                    && event.tags.event_ids().any(|e| e == req) =>
            {
                n += 1
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    n
}

/// Request log retention: old entries go, each connection keeps its newest 50, and
/// response rows go with their requests.
#[tokio::test]
async fn request_log_is_pruned() {
    let h = harness().await;
    let (_c, a) = h.connect(&["get_balance"], None, false).await;
    let (_d, b) = h.connect(&["get_balance"], None, false).await;
    let day = 86_400;
    let now = Timestamp::now().as_secs() as i64;
    // A: 80 old requests (10 days), B: 30 old and 5 recent.
    for i in 0..80 {
        let id = h
            .apps
            .record_request(&format!("a-old-{i}"), a, "get_balance", now - 10 * day + i)
            .await
            .unwrap();
        let RequestAdmission::Inserted(id) = id else { panic!("request not inserted") };
        h.apps.record_response(id, &format!("ra-{i}"), true, now - 10 * day + i).await.unwrap();
    }
    for i in 0..30 {
        h.apps
            .record_request(&format!("b-old-{i}"), b, "get_balance", now - 9 * day + i)
            .await
            .unwrap();
    }
    for i in 0..5 {
        h.apps.record_request(&format!("b-new-{i}"), b, "get_balance", now - 60 + i).await.unwrap();
    }
    let deleted = h.apps.prune_requests(now - 7 * day, 50).await.unwrap();
    assert_eq!(deleted, 30, "A keeps its newest 50 of 80; B keeps 35 (under 50)");
    assert_eq!(h.apps.requests(a, 1000).await.unwrap().len(), 50);
    assert_eq!(h.apps.requests(b, 1000).await.unwrap().len(), 35);
    let responses: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM response_events")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(responses, 50, "responses of deleted requests are gone too");
    // With nothing to keep per connection, all old entries go, recent ones stay.
    h.apps.prune_requests(now - 7 * day, 0).await.unwrap();
    assert_eq!(h.apps.requests(a, 1000).await.unwrap().len(), 0);
    assert_eq!(h.apps.requests(b, 1000).await.unwrap().len(), 5);
}

#[tokio::test]
async fn request_log_quota_rejects_without_leaving_a_row() {
    let h = harness().await;
    let (_client, app_id) = h.connect(&["get_balance"], None, false).await;
    sqlx::query("INSERT INTO nwc_request_usage (app_id, row_count, byte_count) VALUES ($1, $2, 0)")
        .bind(app_id)
        .bind(NWC_REQUEST_ROWS_PER_APP)
        .execute(&h.pool)
        .await
        .unwrap();

    let admission = h
        .apps
        .record_request("quota-rejected", app_id, "get_balance", Timestamp::now().as_secs() as i64)
        .await
        .unwrap();
    assert_eq!(admission, RequestAdmission::Full);

    sqlx::query("UPDATE nwc_request_usage SET row_count = 0, byte_count = $1 WHERE app_id = $2")
        .bind(NWC_REQUEST_BYTES_PER_APP)
        .bind(app_id)
        .execute(&h.pool)
        .await
        .unwrap();
    let admission = h
        .apps
        .record_request(
            "app-bytes-rejected",
            app_id,
            "get_balance",
            Timestamp::now().as_secs() as i64,
        )
        .await
        .unwrap();
    assert_eq!(admission, RequestAdmission::Full);

    sqlx::query("UPDATE nwc_request_usage SET byte_count = 0 WHERE app_id = $1")
        .bind(app_id)
        .execute(&h.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE nwc_request_usage_global SET row_count = $1 WHERE id = 1")
        .bind(NWC_REQUEST_ROWS_GLOBAL)
        .execute(&h.pool)
        .await
        .unwrap();
    let admission = h
        .apps
        .record_request(
            "global-rows-rejected",
            app_id,
            "get_balance",
            Timestamp::now().as_secs() as i64,
        )
        .await
        .unwrap();
    assert_eq!(admission, RequestAdmission::Full);

    sqlx::query("UPDATE nwc_request_usage_global SET row_count = 0, byte_count = $1 WHERE id = 1")
        .bind(NWC_REQUEST_BYTES_GLOBAL)
        .execute(&h.pool)
        .await
        .unwrap();
    let admission = h
        .apps
        .record_request(
            "global-bytes-rejected",
            app_id,
            "get_balance",
            Timestamp::now().as_secs() as i64,
        )
        .await
        .unwrap();
    assert_eq!(admission, RequestAdmission::Full);

    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM request_events WHERE nostr_id LIKE '%rejected'")
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(rows, 0);
}
