//! API tests for node (M2) and wallet (M3) routes against the mock backend.

use crate::common::*;
use allod_ln::mock::{sha256_hex, MockBackend, SendBehaviour};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn node_channels_and_peers() {
    let h = harness().await;
    let (s, n) = h.req("GET", "/api/node", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(n["network"], "regtest");
    assert_eq!(n["capabilities"]["bolt12"], true);

    let peer = format!("03{}", "44".repeat(32));
    let (s, _) = h
        .req(
            "POST",
            "/api/channels",
            Some(json!({"pubkey": "nope", "address": "x:1", "amount_sat": 50000})),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = h
        .req(
            "POST",
            "/api/channels",
            Some(json!({"pubkey": peer, "address": "x:1", "amount_sat": 1000})),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "below the minimum channel size");
    let (s, opened) = h
        .req(
            "POST",
            "/api/channels",
            Some(json!({"pubkey": format!("{peer}@bob:9735"), "amount_sat": 50000})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{opened}");
    let ucid = opened["user_channel_id"].as_str().unwrap().to_string();
    let (_, list) = h.req("GET", "/api/channels", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["outbound_capacity_msat"], 50_000_000);
    assert_eq!(list[0]["is_channel_ready"], false);
    let (s, balances) = h.req("GET", "/api/balances", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(balances["main_spendable_msat"], 0);

    let (s, _) = h
        .req(
            "PATCH",
            &format!("/api/channels/{ucid}"),
            Some(json!({"counterparty": peer, "fee_ppm": 250})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, list) = h.req("GET", "/api/channels", None).await;
    assert_eq!(list[0]["fee_ppm"], 250);
    let (s, _) = h.req("DELETE", &format!("/api/channels/{ucid}?counterparty={peer}"), None).await;
    assert_eq!(s, StatusCode::ACCEPTED);

    let (s, _) =
        h.req("POST", "/api/peers", Some(json!({"pubkey": format!("{peer}@bob:9735")}))).await;
    assert_eq!(s, StatusCode::CREATED);
    let (_, peers) = h.req("GET", "/api/peers", None).await;
    assert_eq!(peers[0]["node_id"], peer);
    let (s, _) = h.req("DELETE", &format!("/api/peers/{peer}"), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);

    let audit = h.db.audit_entries(Some("channel_opened"), 5).await.unwrap();
    assert_eq!(audit.len(), 1);
}

#[tokio::test]
async fn onchain_validation_and_balances() {
    let h = harness().await;
    let (s, a) = h.req("POST", "/api/onchain/address", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(a["address"].as_str().unwrap().starts_with("bcrt1"));
    let (s, _) = h
        .req("POST", "/api/onchain/send", Some(json!({"address": "bcrt1q", "amount_sat": 100})))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "dust");
    let (s, _) = h
        .req(
            "POST",
            "/api/onchain/send",
            Some(json!({"address": "bcrt1q", "amount_sat": 1000, "send_all": true})),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, sent) = h
        .req(
            "POST",
            "/api/onchain/send",
            Some(json!({"address": "bcrt1q", "amount_sat": 10000, "fee_rate_sat_vb": 2})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(sent["txid"].as_str().unwrap().len(), 64);

    let (s, b) = h.req("GET", "/api/balances", None).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["lightning"]["total_msat"], 1_000_000_000u64);
    assert_eq!(b["main_spendable_msat"], 0);
    assert_eq!(b["accounts_total_msat"], 0);
    assert_eq!(
        (
            b["lightning"]["reserve_msat"].clone(),
            b["lightning"]["counterparty_reserve_msat"].clone()
        ),
        (json!(0), json!(0))
    );

    // A just-in-time channel from an LSP: 6,000 sats ours, 1,000 of them its reserve.
    h.node.add_channel(allod_ln::types::Channel {
        channel_id: "ab".repeat(32),
        user_channel_id: "jit".into(),
        counterparty_node_id: "03".to_string() + &"cd".repeat(32),
        short_channel_id: None,
        funding_txid: Some("dd".repeat(32)),
        capacity_sat: 12_000,
        outbound_capacity_msat: 5_000_000,
        inbound_capacity_msat: 5_000_000,
        is_outbound: false,
        is_channel_ready: true,
        is_usable: true,
        is_announced: false,
        confirmations: Some(0),
        confirmations_required: Some(0),
        fee_base_msat: None,
        fee_ppm: None,
        cltv_expiry_delta: None,
        force_close_spend_delay: None,
        reserve_sat: 1_000,
        counterparty_reserve_sat: 1_000,
        counterparty_supports_splicing: true,
        counterparty_fee_base_msat: None,
        counterparty_fee_ppm: None,
        counterparty_cltv_expiry_delta: None,
    });
    let (_, b) = h.req("GET", "/api/balances", None).await;
    assert_eq!(b["main_spendable_msat"], 5_000_000);
    assert_eq!(b["lightning"]["reserve_msat"], 1_000_000);
    assert_eq!(b["lightning"]["counterparty_reserve_msat"], 1_000_000);
    let (_, ch) = h.req("GET", "/api/channels", None).await;
    let jit = ch.as_array().unwrap().iter().find(|c| c["user_channel_id"] == "jit").unwrap();
    assert_eq!(
        (jit["reserve_sat"].clone(), jit["counterparty_reserve_sat"].clone()),
        (json!(1_000), json!(1_000))
    );
    // Its funding transaction, kept as the channel's opening one.
    assert_eq!(jit["fundings"][0]["txid"], "dd".repeat(32));
    assert_eq!(jit["fundings"][0]["kind"], "open");
    // A higher fee for a pending splice: the node picks the rate.
    let body = json!({"counterparty": "03".to_string() + &"cd".repeat(32)});
    let (s, _) = h.req("POST", "/api/channels/jit/splice-bump", Some(body)).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    // Splice in: an amount, or all the node can spare; neither is refused.
    let lsp = "03".to_string() + &"cd".repeat(32);
    for (body, want) in [
        (json!({"counterparty": lsp, "all": true}), StatusCode::ACCEPTED),
        (json!({"counterparty": lsp, "amount_sat": 5_000}), StatusCode::ACCEPTED),
        (json!({"counterparty": lsp}), StatusCode::BAD_REQUEST),
    ] {
        let (s, v) = h.req("POST", "/api/channels/jit/splice-in", Some(body)).await;
        assert_eq!(s, want, "{v}");
    }
}

#[tokio::test]
async fn invoices_payments_and_history() {
    let h = harness().await;
    let (s, inv) = h
        .req("POST", "/api/invoices", Some(json!({"amount_msat": 21000, "description": "coffee"})))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{inv}");
    assert!(inv["payment_request"].as_str().unwrap().starts_with("lnbcrt"));

    *h.node.send.lock().unwrap() = SendBehaviour::Succeed { fee_msat: 1000 };
    let external = MockBackend::make_invoice(Some(50_000), &sha256_hex(b"x"));
    let (s, preview) =
        h.req("POST", "/api/payments/decode", Some(json!({"payment": external}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(preview["kind"], "bolt11");
    assert_eq!(preview["amount_msat"], 50_000);
    assert_eq!(preview["network_ok"], true);

    let (s, paid) = h.req("POST", "/api/payments", Some(json!({"payment": external}))).await;
    assert_eq!(s, StatusCode::OK, "{paid}");
    assert_eq!(paid["state"], "SETTLED");
    let (s, again) = h.req("POST", "/api/payments", Some(json!({"payment": external}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{again}");

    let (_, list) = h.req("GET", "/api/transactions", None).await;
    assert_eq!(list["total"], 1, "unpaid invoices are hidden by default");
    let (_, all) = h.req("GET", "/api/transactions?include_unpaid=true", None).await;
    assert_eq!(all["total"], 2);
    let id = paid["public_id"].as_str().unwrap();
    let (s, one) = h.req("GET", &format!("/api/transactions/{id}"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(one["fee_msat"], 1000);
    let (s, labeled) = h
        .req("PATCH", &format!("/api/transactions/{id}/labels"), Some(json!({"labels": ["rent"]})))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(labeled["labels"], json!(["rent"]));

    let (s, r) = h.req("POST", "/api/receive", Some(json!({"description": "tips"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(r["bip321"].as_str().unwrap().starts_with("bitcoin:?lno="));
    let (_, offers) = h.req("GET", "/api/offers", None).await;
    assert_eq!(offers.as_array().unwrap().len(), 1);

    let (s, check) = h.req("GET", "/api/ledger/check", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(check["ok"], true, "{check}");
}

#[tokio::test]
async fn readonly_tokens_cannot_move_money() {
    let h = harness().await;
    let (_, created) =
        h.req("POST", "/api/tokens", Some(json!({"name": "ro", "permission": "readonly"}))).await;
    let ro = created["token"].as_str().unwrap().to_string();
    let (s, _) = h.req_as(&ro, "GET", "/api/balances", None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) =
        h.req_as(&ro, "POST", "/api/payments", Some(json!({"payment": "lnbcrtmock1h00"}))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = h.req_as(&ro, "POST", "/api/channels", Some(json!({"pubkey": "x"}))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn event_tickets_are_single_use() {
    let h = harness().await;
    let (s, t) = h.req("POST", "/api/events/ticket", None).await;
    assert_eq!(s, StatusCode::OK);
    let ticket = t["ticket"].as_str().unwrap().to_string();
    let resp = h
        .app
        .clone()
        .oneshot(Request::get(format!("/api/events?ticket={ticket}")).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    drop(resp);
    let again = h
        .app
        .clone()
        .oneshot(Request::get(format!("/api/events?ticket={ticket}")).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
    assert!(!h.auth.take_ticket("nope", now()));
}

#[tokio::test]
async fn nwc08_authorize_creates_a_connection_for_the_apps_key() {
    let h = harness().await;
    let pictures = image_server().await;
    let request = |methods: &[&str]| {
        json!({
            "pubkey": "ef".repeat(32), "state": "9f".repeat(16), "name": "Example App",
            "request_methods": methods, "optional_request_methods": ["list_transactions"],
            "granted_optional_methods": [], "max_amount": 1_000_000, "renewal_period": "monthly",
            "relays": ["wss://app.relay.example"], "icon": format!("{pictures}/moved"),
        })
    };
    // A required method that cannot be granted declines the request: nothing is created.
    let (s, v) = h.req("POST", "/api/apps/authorize", Some(request(&["pay_keysend"]))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let (_, list) = h.req("GET", "/api/apps", None).await;
    assert!(list.as_array().unwrap().is_empty());

    let (s, v) =
        h.req("POST", "/api/apps/authorize", Some(request(&["pay_invoice", "get_balance"]))).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["state"], "9f".repeat(16));
    assert_eq!(v["relay_url"], "wss://relay.example");
    assert_eq!(v["wallet_pubkey"], v["app"]["wallet_pubkey"]);
    assert_eq!(v["app"]["app_pubkey"], "ef".repeat(32));
    assert_eq!(v["app"]["methods"], json!(["pay_invoice", "get_balance"]));
    assert_eq!(v["app"]["budget"]["total_budget"], 1_000_000);
    assert_eq!(v["app"]["budget"]["renewal_period"], "monthly");
    // The app's icon is fetched once (here through a redirect) and kept; the list shows
    // Allod's copy and where it came from.
    let icon = v["app"]["icon"].as_str().unwrap();
    assert!(icon.starts_with("/api/avatars/"), "{v}");
    assert_eq!(v["app"]["icon_from"], format!("{pictures}/moved"));
    // The same key cannot be connected twice.
    let (s, _) = h.req("POST", "/api/apps/authorize", Some(request(&["get_balance"]))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

/// The confirmation page shows the app's icon through Allod, never from the app's site,
/// and only pictures within the limits.
#[tokio::test]
async fn icon_preview_fetches_pictures_only() {
    let h = harness().await;
    let pictures = image_server().await;
    let preview = |url: String| h.req("POST", "/api/apps/icon-preview", Some(json!({"url": url})));
    let (s, v) = preview(format!("{pictures}/icon.png")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let data = v["data_url"].as_str().unwrap();
    assert!(data.starts_with("data:image/png;base64,"), "{data}");
    for bad in ["/page.svg", "/big.png", "/missing.png"] {
        let (s, v) = preview(format!("{pictures}{bad}")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}: {v}");
    }
    for bad in ["javascript:alert(1)", "data:image/png;base64,AAAA", "ftp://example.com/a.png"] {
        let (s, _) = preview(bad.into()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn connections_crud() {
    let h = harness().await;
    let (s, v) = h
        .req(
            "POST",
            "/api/apps",
            Some(json!({"name": "Shop", "scopes": ["pay_invoice", "get_balance"], "max_amount_msat": 50_000_000, "budget_renewal": "weekly"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let uri = v["pairing_uri"].as_str().unwrap();
    let wallet_pk = v["app"]["wallet_pubkey"].as_str().unwrap();
    assert!(uri.starts_with(&format!(
        "nostr+walletconnect://{wallet_pk}?relay=wss%3A%2F%2Frelay.example&secret="
    )));
    assert_eq!(v["app"]["budget"]["total_budget"], 50_000_000);
    assert_eq!(v["app"]["budget"]["renewal_period"], "weekly");
    let id = v["app"]["id"].as_i64().unwrap();

    // Wallet keys differ per connection.
    let (_, v2) =
        h.req("POST", "/api/apps", Some(json!({"name": "Other", "scopes": ["get_balance"]}))).await;
    assert_ne!(v2["app"]["wallet_pubkey"], v["app"]["wallet_pubkey"]);
    // A client pubkey given: no pairing URI.
    let (s, v3) = h
        .req(
            "POST",
            "/api/apps",
            Some(json!({"name": "Own key", "pubkey": "cd".repeat(32), "scopes": []})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(v3["pairing_uri"].is_null());
    // sign_message is not grantable to a connection inside an account.
    let (s, _) = h
        .req(
            "POST",
            "/api/apps",
            Some(
                json!({"name": "Iso", "new_account": {"name": "Iso"}, "scopes": ["sign_message"]}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let (s, list) = h.req("GET", "/api/apps", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 3);

    let (s, v) = h
        .req(
            "PATCH",
            &format!("/api/apps/{id}"),
            Some(json!({"name": "Shop 2", "scopes": ["get_balance"], "expires_at": null})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["name"], "Shop 2");
    assert_eq!(v["scopes"], json!(["get_balance"]));

    let (s, v) = h.req("POST", &format!("/api/apps/{id}/regenerate"), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["pairing_uri"].as_str().unwrap() != uri);

    let (s, v) = h.req("GET", &format!("/api/apps/{id}"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["requests"].is_array());
    let (s, _) = h.req("DELETE", &format!("/api/apps/{id}"), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    // Revoked, not deleted: the connection stays readable (its payments keep it) but
    // leaves the list and takes no changes.
    let (s, v) = h.req("GET", &format!("/api/apps/{id}"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["closed_at"].is_i64(), "{v}");
    let (_, list) = h.req("GET", "/api/apps", None).await;
    assert!(list.as_array().unwrap().iter().all(|a| a["id"] != id), "{list}");
    let (s, _) = h.req("PATCH", &format!("/api/apps/{id}"), Some(json!({"name": "x"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = h.req("POST", &format!("/api/apps/{id}/regenerate"), Some(json!({}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = h.req("DELETE", &format!("/api/apps/{id}"), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "revoking again does nothing");
    let audit = h.db.audit_entries(Some("app_revoked"), 5).await.unwrap();
    assert_eq!(audit.len(), 1);
}

#[tokio::test]
async fn allod_status_reports_each_part() {
    let h = harness().await;
    let (s, v) = h.req("GET", "/api/allod/status", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // No NWC service runs in this harness: relays configured, no states reported yet.
    assert!(v["relays"]["configured"].is_array(), "{v}");
    assert!(v["relays"]["states"].is_null(), "{v}");
    assert_eq!(v["activity"]["received"]["count"], 0);
    assert_eq!(v["activity"]["sent"]["count"], 0);
    assert_eq!(v["held_invoices"]["count"], 0);
    assert_eq!(v["push"]["devices"], 0);
    assert_eq!(v["database"]["backend"], "sqlite");
    assert!(v["database"]["size_bytes"].as_i64().unwrap() > 0);
    assert_eq!(v["database"]["litestream"], false);
    // Behind the owner's session like every other route.
    let resp = h
        .app
        .clone()
        .oneshot(Request::get("/api/allod/status").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}
