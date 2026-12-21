//! Settings: chain source of the managed ldk-server (SPEC §2.3.2).

use crate::common::*;
use allod_types::ChainMode;
use axum::http::StatusCode;
use serde_json::{json, Value};

const PATH: &str = "/api/settings/chain-source";

/// What ldk-server's entrypoint writes after starting with the request.
fn node_restarted(h: &H, mode: &str, kind: &str, extra: Value) {
    let handoff = h.dir.path().join("handoff");
    let req: Value =
        serde_json::from_str(&std::fs::read_to_string(handoff.join("chain-source.json")).unwrap())
            .unwrap();
    let mut active = json!({"mode": mode, "kind": kind, "request_id": req["id"]});
    active.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    std::fs::write(handoff.join("chain-source.active.json"), active.to_string()).unwrap();
}

#[tokio::test]
async fn switches_from_bundled_to_esplora_and_back() {
    let h = harness_chain(ChainMode::Bundled).await;
    let (st, v) = h.req("GET", PATH, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["editable"], true);
    assert_eq!(v["default_mode"], "bundled");
    assert!(v["presets"].as_array().unwrap().iter().any(|p| p["id"] == "alby-esplora"));

    let (st, v) = h.req("PUT", PATH, Some(json!({"kind": "electrum", "url": "https://x"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");
    // ldk-node has no Electrum client any more: no Electrum preset, and none can be chosen.
    let (_, list) = h.req("GET", PATH, None).await;
    assert!(list["presets"].as_array().unwrap().iter().all(|p| p["kind"] != "electrum"));
    let (st, v) = h
        .req(
            "PUT",
            PATH,
            Some(json!({"kind": "electrum", "url": "ssl://electrum.getalbypro.com:50002"})),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("Esplora"), "{v}");

    let (st, v) = h
        .req("PUT", PATH, Some(json!({"kind": "esplora", "url": "https://mempool.space/api/"})))
        .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["requested"], json!({"kind": "esplora", "url": "https://mempool.space/api"}));
    assert_eq!(v["restart_pending"], true);

    node_restarted(&h, "esplora", "esplora", json!({"url": "https://mempool.space/api"}));
    let (_, v) = h.req("GET", PATH, None).await;
    assert_eq!(v["restart_pending"], false);
    assert_eq!(v["active"]["mode"], "esplora");
    let (_, info) = h.req("GET", "/api/info", None).await;
    assert_eq!(info["deployment"]["chain_mode"], "esplora");

    // Back to the stack's own bitcoind.
    let (st, v) = h.req("PUT", PATH, Some(json!({"kind": "default"}))).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["restart_pending"], true);
}

/// A Bitcoin node on `chain` that takes user `ldk` with `s3cret`, or the token `ab01`.
async fn bitcoin_node(chain: &'static str) -> String {
    let app = axum::Router::new().route(
        "/",
        axum::routing::post(move |headers: axum::http::HeaderMap| async move {
            let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
            if !["Basic bGRrOnMzY3JldA==", "Bearer ab01"].contains(&auth) {
                return (StatusCode::UNAUTHORIZED, axum::Json(Value::Null));
            }
            (StatusCode::OK, axum::Json(json!({"result": {"chain": chain}, "error": null})))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

/// The chain `getblockchaininfo` names on the harness's network.
async fn chain_name(h: &H) -> &'static str {
    let (_, v) = h.req("GET", PATH, None).await;
    match v["network"].as_str().unwrap() {
        "bitcoin" => "main",
        "testnet" => "test",
        "testnet4" => "testnet4",
        "signet" => "signet",
        _ => "regtest",
    }
}

#[tokio::test]
async fn a_bitcoin_node_that_does_not_work_is_refused_with_the_reason() {
    let h = harness_chain(ChainMode::Bundled).await;
    let node = bitcoin_node(chain_name(&h).await).await;
    let other_network = bitcoin_node("another").await;
    let gone = {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().to_string()
    };
    let token = |address: &str, token: &str| json!({"kind": "bitcoind", "rpc_address": address, "rpc_auth": "token", "rpc_token": token});
    let password =
        json!({"kind": "bitcoind", "rpc_address": node, "rpc_user": "ldk", "rpc_password": "no"});
    for (body, reason) in [
        (token(&gone, "ab01"), "cannot connect"),
        (token(&node, "ff"), "refused the RPC token"),
        (password, "refused the RPC user and password"),
        (token(&other_network, "ab01"), "another network"),
    ] {
        let (st, v) = h.req("PUT", PATH, Some(body)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");
        assert!(v["error"]["message"].as_str().unwrap().contains(reason), "{reason}: {v}");
    }
    // Nothing was saved: the Lightning node keeps running with its source.
    let (_, v) = h.req("GET", PATH, None).await;
    assert_eq!((&v["requested"], &v["restart_pending"]), (&Value::Null, &json!(false)));

    let (st, v) = h.req("PUT", PATH, Some(token(&node, "ab01"))).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["problem"], Value::Null);

    // The entrypoint says why the node does not start; an older request's reason is not shown.
    let handoff = h.dir.path().join("handoff");
    let request = std::fs::read_to_string(handoff.join("chain-source.json")).unwrap();
    let id = serde_json::from_str::<Value>(&request).unwrap()["id"].clone();
    let report = |id: Value| {
        let problem = json!({"request_id": id, "message": "it is gone"}).to_string();
        std::fs::write(handoff.join("chain-source.problem.json"), problem).unwrap();
    };
    report(id);
    let (_, v) = h.req("GET", PATH, None).await;
    assert_eq!(v["problem"], "it is gone");
    report(json!("older"));
    let (_, v) = h.req("GET", PATH, None).await;
    assert_eq!(v["problem"], Value::Null);
}

#[tokio::test]
async fn external_bitcoind_hides_the_password() {
    let h = harness_chain(ChainMode::Electrum).await;
    let node = bitcoin_node(chain_name(&h).await).await;
    let body = json!({"kind": "bitcoind", "rpc_address": node, "rpc_user": "ldk"});
    let (st, _) = h.req("PUT", PATH, Some(body.clone())).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "password required");
    let mut with_pass = body.clone();
    with_pass["rpc_password"] = json!("s3cret");
    let (st, v) = h.req("PUT", PATH, Some(with_pass)).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(
        v["requested"],
        json!({"kind": "bitcoind", "rpc_address": node, "rpc_user": "ldk", "rpc_auth": "password"})
    );
    assert!(!v.to_string().contains("s3cret"));
    // Re-saving the same node keeps the stored password.
    let (st, _) = h.req("PUT", PATH, Some(body)).await;
    assert_eq!(st, StatusCode::OK);
    let stored = std::fs::read_to_string(h.dir.path().join("handoff/chain-source.json")).unwrap();
    assert!(stored.contains("s3cret"));
}

#[tokio::test]
async fn active_esplora_supplies_fee_estimates() {
    let app = axum::Router::new().route(
        "/fee-estimates",
        axum::routing::get(|| async {
            axum::Json(json!({"1": 8.5, "2": 7.0, "6": 4.0, "12": 2.5,
                               "144": 1.2, "1008": 0.9}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let h = harness_chain(ChainMode::Bundled).await;
    let (status, _) = h.req("PUT", PATH, Some(json!({"kind": "esplora", "url": url}))).await;
    assert_eq!(status, StatusCode::OK);
    node_restarted(&h, "esplora", "esplora", json!({"url": url}));

    let (status, fees) = h.req("GET", "/api/fees", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fees["source"], "esplora");
    assert_eq!(fees["available"], true);
    assert_eq!(fees["targets"][0], json!({"blocks": 1, "sat_per_vb": 8.5}));
}

#[tokio::test]
async fn starts_the_standby_bitcoind() {
    // No standby node in this stack: nothing to offer or start.
    let h = harness_chain(ChainMode::ExternalBitcoind).await;
    let (_, v) = h.req("GET", PATH, None).await;
    assert_eq!(v["standby"], Value::Null);
    let (st, _) = h.req("POST", &format!("{PATH}/standby"), None).await;
    assert_eq!(st, StatusCode::CONFLICT);

    let h = harness_standby(ChainMode::ExternalBitcoind).await;
    let (_, v) = h.req("GET", PATH, None).await;
    assert_eq!(v["standby"]["enabled"], false);
    assert_eq!(v["standby"]["in_use"], false);
    assert_eq!(v["standby"]["suggested"], false, "the external node was never unreachable");

    let (st, v) = h.req("POST", &format!("{PATH}/standby"), None).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(h.dir.path().join("control/bitcoind-enabled").exists(), "container told to start");
    assert_eq!(v["standby"]["enabled"], true);
    assert_eq!(v["standby"]["in_use"], true);
    assert_eq!(
        v["requested"],
        json!({"kind": "bitcoind", "rpc_address": "allod_bitcoind_1:8332", "rpc_user": "ldk", "rpc_auth": "password", "standby": true})
    );
    assert!(!v.to_string().contains("standby-pass"));
    assert_eq!(v["restart_pending"], true);
    let stored = std::fs::read_to_string(h.dir.path().join("handoff/chain-source.json")).unwrap();
    assert!(stored.contains("standby-pass"), "ldk-server gets the RPC password");

    node_restarted(
        &h,
        "external-bitcoind",
        "bitcoind",
        json!({"rpc_address": "allod_bitcoind_1:8332"}),
    );
    let (_, v) = h.req("GET", PATH, None).await;
    assert_eq!(v["restart_pending"], false);
}

#[tokio::test]
async fn fast_sync_follows_the_standby_bitcoind() {
    let h = harness_standby(ChainMode::ExternalBitcoind).await;
    // The node still reads from the external node: no fast sync to offer.
    let (_, v) = h.req("GET", "/api/sync/fast", None).await;
    assert_eq!(v["available"], false);
    let snapshot = json!({"url": "https://mirror.example/utxo-935000.dat"});
    let (st, _) = h.req("POST", "/api/sync/fast", Some(snapshot.clone())).await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);

    let (st, _) = h.req("POST", &format!("{PATH}/standby"), None).await;
    assert_eq!(st, StatusCode::OK);
    let (_, v) = h.req("GET", "/api/sync/fast", None).await;
    assert_eq!(v["available"], true, "{v}");
    let (st, v) = h.req("POST", "/api/sync/fast", Some(snapshot)).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(h.dir.path().join("control/fastsync-request.json").exists(), "helper asked");

    // Back to the external node: not offered any more.
    let (st, _) = h.req("PUT", PATH, Some(json!({"kind": "default"}))).await;
    assert_eq!(st, StatusCode::OK);
    let (_, v) = h.req("GET", "/api/sync/fast", None).await;
    assert_eq!(v["available"], false);
}

#[tokio::test]
async fn block_filters_are_chosen_while_the_node_is_fresh() {
    let h = harness_standby(ChainMode::ExternalBitcoind).await;
    const BF: &str = "/api/sync/blockfilters";
    let (_, v) = h.req("GET", BF, None).await;
    assert_eq!(v["available"], false, "not this stack's bitcoind");
    let (st, _) = h.req("POST", BF, Some(json!({"keep": true}))).await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);

    let (st, _) = h.req("POST", &format!("{PATH}/standby"), None).await;
    assert_eq!(st, StatusCode::OK);
    let control = h.dir.path().join("control");
    let report = |state: &str| {
        std::fs::write(
            control.join("blockfilters-status.json"),
            json!({"state": state, "prune_mib": 10000, "reserve_mib": 24000,
                   "free_bytes": 500_000_000_000u64, "used_bytes": 0})
            .to_string(),
        )
        .unwrap();
    };
    let (st, v) = h.req("POST", BF, Some(json!({"keep": true}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "the helper has not reported: {v}");

    report("too_late");
    let (st, v) = h.req("POST", BF, Some(json!({"keep": true}))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(v["error"]["message"].as_str().unwrap().contains("oldest blocks"), "{v}");

    report("available");
    let (_, v) = h.req("GET", BF, None).await;
    assert_eq!((v["available"].clone(), v["requested"].clone()), (json!(true), json!(false)));
    assert_eq!(v["status"]["state"], "available");
    let (st, v) = h.req("POST", BF, Some(json!({"keep": true}))).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(control.join("blockfilters-request.json").exists(), "helper asked");
    let (st, _) = h.req("POST", BF, Some(json!({"keep": false}))).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!control.join("blockfilters-request.json").exists(), "withdrawn");

    report("active");
    let (st, _) = h.req("POST", BF, Some(json!({"keep": false}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "a running index is kept");

    report("available");
    std::fs::write(control.join("fastsync-status.json"), r#"{"state":"loaded"}"#).unwrap();
    let (st, v) = h.req("POST", BF, Some(json!({"keep": true}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "too late after a snapshot load: {v}");
}
