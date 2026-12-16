//! API tests for accounts (SPEC §10, M6) against the mock backend.

use crate::common::*;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use base64::Engine;
use nostr::prelude::*;
use serde_json::{json, Value};
use tower::ServiceExt;

const HOST: &str = "allod.test";

fn nip98(keys: &Keys, path: &str, method: &str) -> String {
    let event = EventBuilder::new(Kind::HttpAuth, "")
        .tags([
            Tag::parse(["u", &format!("http://{HOST}{path}")]).unwrap(),
            Tag::parse(["method", method]).unwrap(),
        ])
        .custom_created_at(Timestamp::from(now() as u64))
        .finalize(keys)
        .unwrap();
    format!("Nostr {}", base64::engine::general_purpose::STANDARD.encode(event.as_json()))
}

async fn delete_signed(h: &H, keys: &Keys, path: &str) -> (StatusCode, Value) {
    let req = Request::delete(path)
        .header(header::HOST, HOST)
        .header("x-allod-session", &h.token)
        .header(header::AUTHORIZATION, nip98(keys, path, "DELETE"))
        .body(Body::empty())
        .unwrap();
    let resp = h.app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn create(h: &H, body: Value) -> (StatusCode, Value) {
    h.req("POST", "/api/accounts", Some(body)).await
}

#[tokio::test]
async fn create_fund_and_statement() {
    let h = harness().await;
    let (s, r) = create(&h, json!({"name": "Kid"})).await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
    let acct = &r["account"];
    let id = acct["id"].as_i64().unwrap();
    assert_eq!(acct["kind"], "account");
    assert_eq!(acct["account_id"], id, "an account is its own wallet");
    assert_eq!(acct["metadata"]["allod_kind"], "account");
    assert_eq!(acct["max_amount_msat"], 0, "no budget by default");
    assert_eq!(acct["balance_msat"], 0);
    let scopes: Vec<&str> =
        acct["scopes"].as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect();
    assert_eq!(
        scopes,
        [
            "pay_invoice",
            "get_balance",
            "get_info",
            "make_invoice",
            "lookup_invoice",
            "list_transactions",
            "notifications"
        ]
    );
    assert!(r["pairing_uri"].as_str().unwrap().starts_with("nostr+walletconnect://"));
    assert!(r["bip353"].is_null(), "no username, so no address");

    // Its key is its first connection: listed with the others and in the account.
    let (_, conns) = h.req("GET", "/api/apps", None).await;
    assert_eq!(conns.as_array().unwrap().len(), 1, "{conns}");
    assert_eq!(conns[0]["id"], id);
    assert_eq!(conns[0]["account_name"], "Kid");
    let (_, a) = h.req("GET", &format!("/api/accounts/{id}"), None).await;
    assert_eq!(a["connections"][0]["id"], id, "{a}");
    // Its permissions can be narrowed, to receive only for example.
    let (s, narrowed) = h
        .req(
            "PATCH",
            &format!("/api/apps/{id}"),
            Some(json!({"scopes": ["get_balance", "make_invoice"]})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{narrowed}");
    let (s, _) =
        h.req("PATCH", &format!("/api/apps/{id}"), Some(json!({"scopes": ["sign_message"]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "the node key is not the account's");
    let (s, renamed) =
        h.req("PATCH", &format!("/api/apps/{id}"), Some(json!({"name": "Kiddo"}))).await;
    assert_eq!(s, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "Kiddo");

    // Top up and withdraw are internal transfers.
    let (s, t) = h
        .req("POST", &format!("/api/accounts/{id}/topup"), Some(json!({"amount_msat": 300_000})))
        .await;
    assert_eq!(s, StatusCode::OK, "{t}");
    assert_eq!(t["payment_type"], "internal");
    let (s, _) = h
        .req("POST", &format!("/api/accounts/{id}/withdraw"), Some(json!({"amount_msat": 100_000})))
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, e) = h
        .req("POST", &format!("/api/accounts/{id}/withdraw"), Some(json!({"amount_msat": 200_001})))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(e["error"]["code"], "INSUFFICIENT_BALANCE");

    let (_, a) = h.req("GET", &format!("/api/accounts/{id}"), None).await;
    assert_eq!(a["balance_msat"], 200_000);
    let (_, list) = h.req("GET", "/api/accounts", None).await;
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["id"], id);
    let (_, sum) = h.req("GET", "/api/accounts/summary", None).await;
    assert_eq!(sum, json!({"count": 1, "total_balance_msat": 200_000}));
    let (_, b) = h.req("GET", "/api/balances", None).await;
    assert_eq!(b["main_spendable_msat"], 0, "the node has no usable channels");
    assert_eq!(b["accounts_total_msat"], 200_000);

    // Statement: newest first with the running balance.
    let (s, st) = h.req("GET", &format!("/api/accounts/{id}/statement"), None).await;
    assert_eq!(s, StatusCode::OK, "{st}");
    assert_eq!(st["total"], 2);
    assert_eq!(st["balance_msat"], 200_000);
    let items = st["items"].as_array().unwrap();
    assert_eq!(items[0]["amount_msat"], -100_000);
    assert_eq!(items[0]["balance_msat"], 200_000);
    assert_eq!(items[0]["entry_kind"], "transfer");
    assert_eq!(items[0]["direction"], "outgoing");
    assert_eq!(items[1]["amount_msat"], 300_000);
    assert_eq!(items[1]["balance_msat"], 300_000);
    assert!(items[1]["transaction_id"].is_string());
    let (_, page) =
        h.req("GET", &format!("/api/accounts/{id}/statement?limit=1&offset=1"), None).await;
    assert_eq!(page["items"][0]["amount_msat"], 300_000);
    assert_eq!(page["total"], 2);
    let (_, none) = h.req("GET", &format!("/api/accounts/{id}/statement?until=1"), None).await;
    assert_eq!(none["total"], 0);
    let (s, main) = h.req("GET", "/api/accounts/main/statement", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(main["balance_msat"], 1_000_000_000i64 - 200_000);

    // Account history stays with the account.
    let (_, txs) = h.req("GET", &format!("/api/transactions?account={id}"), None).await;
    assert_eq!(txs["total"], 2);
    // Each payment names its account (for its picture); the owner made these, no connection.
    for tx in txs["items"].as_array().unwrap() {
        assert_eq!(tx["account"]["id"], id, "{tx}");
        assert!(tx["account"]["name"].is_string());
        assert!(tx["connection"].is_null());
    }
    let one = txs["items"][0]["public_id"].as_str().unwrap();
    let (_, tx) = h.req("GET", &format!("/api/transactions/{one}"), None).await;
    assert_eq!(tx["account"]["id"], id);
    // Main's side of the transfers belongs to no account.
    let (_, main_txs) = h.req("GET", "/api/transactions?account=main", None).await;
    for tx in main_txs["items"].as_array().unwrap() {
        assert!(tx["account"].is_null(), "{tx}");
    }
}

#[tokio::test]
async fn usernames_become_addresses_on_the_first_domain() {
    let h = harness().await;
    // No domain yet: a username cannot be given.
    let (s, _) = create(&h, json!({"name": "A", "lud16_username": "alice"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = create(&h, json!({"name": "A", "lud16_username": ""})).await;
    assert_eq!(s, StatusCode::CREATED, "an empty username means none");
    let (s, v) = h.req("POST", "/api/domains", Some(json!({"name": "pay.example.com"}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    for bad in ["admin", "Has Space", &"x".repeat(65)] {
        let (s, _) = create(&h, json!({"name": "A", "lud16_username": bad})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (s, r) = create(&h, json!({"name": "A", "lud16_username": "Alice.B"})).await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
    assert_eq!(r["bip353"]["address"], "alice.b@pay.example.com");
    assert_eq!(r["bip353"]["name"], "alice.b.user._bitcoin-payment.pay.example.com.");
    assert!(r["bip353"]["txt"].as_str().unwrap().starts_with("bitcoin:?lno=lno1"));
    let (s, e) = create(&h, json!({"name": "B", "lud16_username": "alice.b"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(e["error"]["message"], "alice.b@pay.example.com is taken");
}

#[tokio::test]
async fn connections_and_unknown_ids_are_not_accounts() {
    let h = harness().await;
    // A connection inside an account is not the account.
    let (_, c) = h
        .req("POST", "/api/apps", Some(json!({"name": "c", "new_account": {"name": "Box"}})))
        .await;
    let cid = c["app"]["id"].as_i64().unwrap();
    assert_ne!(c["app"]["account_id"], cid, "{c}");
    for path in [
        format!("/api/accounts/{cid}"),
        format!("/api/accounts/{cid}/statement"),
        "/api/accounts/999".into(),
    ] {
        assert_eq!(h.req("GET", &path, None).await.0, StatusCode::NOT_FOUND, "{path}");
    }
    let (s, _) = h
        .req("POST", &format!("/api/accounts/{cid}/topup"), Some(json!({"amount_msat": 1000})))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(
        h.req("DELETE", &format!("/api/accounts/{cid}"), None).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn closing_an_account() {
    let owner = Keys::generate();
    let h = harness_for(&owner.public_key().to_hex()).await;

    // An empty account closes without re-authentication.
    let (_, r) = create(&h, json!({"name": "Empty"})).await;
    let empty = r["account"]["id"].as_i64().unwrap();
    let (s, closed) = h.req("DELETE", &format!("/api/accounts/{empty}"), None).await;
    assert_eq!(s, StatusCode::OK, "{closed}");
    assert!(closed["account"]["closed_at"].is_i64());
    assert!(closed["sweep"].is_null());
    let (s, _) = h.req("DELETE", &format!("/api/accounts/{empty}"), None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "already closed");
    let (s, _) = h
        .req("POST", &format!("/api/accounts/{empty}/topup"), Some(json!({"amount_msat": 1000})))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "no top-up of a closed account");
    let (s, _) =
        h.req("PATCH", &format!("/api/apps/{empty}"), Some(json!({"name": "again"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = h.req("POST", &format!("/api/apps/{empty}/regenerate"), Some(json!({}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "a closed account gets no new connection");

    // A funded one needs an explicit sweep, and the sweep needs a fresh signature.
    let (_, r) = create(&h, json!({"name": "Funded"})).await;
    let id = r["account"]["id"].as_i64().unwrap();
    h.req("POST", &format!("/api/accounts/{id}/topup"), Some(json!({"amount_msat": 50_000}))).await;
    let (s, e) = h.req("DELETE", &format!("/api/accounts/{id}"), None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(e["error"]["message"].as_str().unwrap().contains("holds funds"));
    let path = format!("/api/accounts/{id}?sweep=true");
    let (s, _) = h.req("DELETE", &path, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "sweeping needs re-authentication");
    let (s, _) = delete_signed(&h, &Keys::generate(), &path).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "signed by someone else");
    let (s, closed) = delete_signed(&h, &owner, &path).await;
    assert_eq!(s, StatusCode::OK, "{closed}");
    assert_eq!(closed["sweep"]["amount_msat"], 50_000);
    assert_eq!(closed["account"]["balance_msat"], 0);

    let (_, list) = h.req("GET", "/api/accounts", None).await;
    assert_eq!(list["total"], 0, "closed accounts without funds are not listed");
    let (s, main) = h.req("GET", "/api/accounts/main/statement", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(main["balance_msat"], 1_000_000_000i64);
    // History and statement stay with the closed account.
    let (_, st) = h.req("GET", &format!("/api/accounts/{id}/statement"), None).await;
    assert_eq!(st["total"], 2);
    let (_, txs) = h.req("GET", &format!("/api/transactions?account={id}"), None).await;
    assert_eq!(txs["total"], 2);
    let (_, ok) = h.req("GET", "/api/ledger/check", None).await;
    assert_eq!(ok["ok"], true, "{ok}");

    let audit = h.db.audit_entries(Some("app_deleted"), 5).await.unwrap();
    assert_eq!(audit.len(), 2);
}

/// An account's picture: uploaded (kept in `{data_dir}/avatars`, served by its hash),
/// replaced by a URL, or removed so the UI falls back to the NIP-05 profile picture.
#[tokio::test]
async fn account_picture_is_uploaded_served_and_replaced() {
    let h = harness().await;
    let (_, r) = create(&h, json!({"name": "Kid"})).await;
    let id = r["account"]["id"].as_i64().unwrap();
    assert!(r["account"]["icon"].is_null());

    let put = |body: Vec<u8>| {
        let req = Request::builder()
            .method("PUT")
            .uri(format!("/api/apps/{id}/avatar"))
            .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(body))
            .unwrap();
        let app = h.app.clone();
        async move {
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
        }
    };
    // Only pictures: SVG or anything else is refused, and so is a large file.
    let (s, _) = put(b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
    big.resize(600 * 1024, 0);
    let (s, _) = put(big).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), b"rest of a picture"].concat();
    let (s, v) = put(png.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let icon = v["icon"].as_str().unwrap().to_string();
    assert!(icon.starts_with("/api/avatars/") && icon.ends_with(".png"), "{icon}");
    let file = h.dir.path().join("avatars").join(icon.trim_start_matches("/api/avatars/"));
    assert_eq!(std::fs::read(&file).unwrap(), png);
    let (_, a) = h.req("GET", &format!("/api/accounts/{id}"), None).await;
    assert_eq!(a["icon"], icon);

    // Served without a session, as an image only.
    let resp = h
        .app
        .clone()
        .oneshot(Request::builder().uri(&icon).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    assert_eq!(body.as_ref(), png.as_slice());
    let (s, _) = h.req("GET", "/api/avatars/..%2Fsecrets%2Fphrase", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Saving the account with its icon unchanged keeps it.
    let (s, v) = h.req("PATCH", &format!("/api/apps/{id}"), Some(json!({"icon": icon}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(file.exists());
    // Only web links otherwise, and another kept picture cannot be named.
    for bad in ["javascript:alert(1)", "/api/avatars/../../secrets/phrase"] {
        let (s, _) = h.req("PATCH", &format!("/api/apps/{id}"), Some(json!({"icon": bad}))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}");
    }
    // A link is fetched once and kept; it replaces the upload, whose file goes.
    let pictures = image_server().await;
    let link = json!({"icon": format!("{pictures}/icon.png")});
    let (s, v) = h.req("PATCH", &format!("/api/apps/{id}"), Some(link)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let linked = v["icon"].as_str().unwrap();
    assert!(linked.starts_with("/api/avatars/") && linked != icon, "{v}");
    assert!(v["icon_from"].is_null(), "the owner chose it");
    assert!(!file.exists());
    // A link that gives no picture is refused, and the picture stays.
    let svg = json!({"icon": format!("{pictures}/page.svg")});
    let (s, _) = h.req("PATCH", &format!("/api/apps/{id}"), Some(svg)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // Removed: back to the Nostr profile picture of its NIP-05 name, or the symbol.
    let (_, v) = h.req("PATCH", &format!("/api/apps/{id}"), Some(json!({"icon": null}))).await;
    assert!(v["icon"].is_null(), "{v}");
}

#[tokio::test]
async fn an_account_holds_several_connections() {
    let h = harness().await;
    let (_, r) = create(&h, json!({"name": "Shop"})).await;
    let acct = r["account"]["id"].as_i64().unwrap();
    // A second connection in the account, with its own permissions and budget.
    let (s, c) = h
        .req(
            "POST",
            "/api/apps",
            Some(json!({
                "name": "Till", "account_id": acct, "scopes": ["make_invoice", "pay_invoice"],
                "max_amount_msat": 50_000, "budget_renewal": "daily",
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{c}");
    let till = c["app"]["id"].as_i64().unwrap();
    assert_eq!(c["app"]["account_id"], acct);
    assert_eq!(c["app"]["account_name"], "Shop");
    assert!(c["pairing_uri"].as_str().unwrap().starts_with("nostr+walletconnect://"));

    // Both use the account's balance.
    h.req("POST", &format!("/api/accounts/{acct}/topup"), Some(json!({"amount_msat": 70_000})))
        .await;
    let (_, t) = h.req("GET", &format!("/api/apps/{till}"), None).await;
    assert_eq!(t["balance_msat"], 70_000, "{t}");
    assert_eq!(t["budget"]["total_budget"], 50_000);
    let (_, a) = h.req("GET", &format!("/api/accounts/{acct}"), None).await;
    let ids: Vec<i64> =
        a["connections"].as_array().unwrap().iter().map(|c| c["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [till, acct], "newest first");

    // Revoking the account's own key leaves the account, its funds and the till alone.
    let (s, _) = h.req("DELETE", &format!("/api/apps/{acct}"), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, a) = h.req("GET", &format!("/api/accounts/{acct}"), None).await;
    assert_eq!(a["balance_msat"], 70_000);
    assert!(a["closed_at"].is_null() && a["wallet_pubkey"].is_null(), "{a}");
    assert_eq!(a["connections"].as_array().unwrap().len(), 1);
    let (s, _) = h.req("POST", &format!("/api/apps/{acct}/regenerate"), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "no key to replace");
    let (s, _) = h.req("DELETE", &format!("/api/apps/{acct}"), None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "accounts are closed on their own route");
    let (s, _) =
        h.req("PATCH", &format!("/api/apps/{acct}"), Some(json!({"max_amount_msat": 1}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "no key: no connection settings");

    // A connection can only join an open account.
    let (s, e) = h.req("POST", "/api/apps", Some(json!({"name": "x", "account_id": till}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{e}");

    // A new account made with its first connection, from the New connection form.
    let (s, n) = h
        .req(
            "POST",
            "/api/apps",
            Some(json!({"name": "Phone", "new_account": {"name": "Pocket money"}})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{n}");
    let pocket = n["app"]["account_id"].as_i64().unwrap();
    assert_eq!(n["app"]["account_name"], "Pocket money");
    let (_, p) = h.req("GET", &format!("/api/accounts/{pocket}"), None).await;
    assert!(p["wallet_pubkey"].is_null(), "the account holds no key of its own: {p}");
    assert_eq!(p["connections"][0]["name"], "Phone");
    let (_, list) = h.req("GET", "/api/accounts", None).await;
    assert_eq!(list["total"], 2);
    let (_, b) = h.req("GET", "/api/balances", None).await;
    assert_eq!(b["accounts_total_msat"], 70_000, "In accounts means exactly the accounts");

    // Closing an account revokes all its connections.
    h.req("POST", &format!("/api/accounts/{acct}/withdraw"), Some(json!({"amount_msat": 70_000})))
        .await;
    let (s, _) = h.req("DELETE", &format!("/api/accounts/{acct}"), None).await;
    assert_eq!(s, StatusCode::OK);
    let (_, t) = h.req("GET", &format!("/api/apps/{till}"), None).await;
    assert!(t["closed_at"].is_number(), "{t}");
    let (_, conns) = h.req("GET", "/api/apps", None).await;
    let names: Vec<&str> =
        conns.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Phone"]);
    let (s, _) =
        h.req("POST", "/api/apps", Some(json!({"name": "late", "account_id": acct}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "closed");
}

#[tokio::test]
async fn an_account_is_linked_to_a_nostr_profile_by_npub_or_nip05() {
    let h = harness().await;
    let (_, r) = create(&h, json!({"name": "Kid"})).await;
    let id = r["account"]["id"].as_i64().unwrap();
    assert!(r["account"]["nostr_pubkey"].is_null());
    let kid = Keys::generate().public_key();
    let path = format!("/api/accounts/{id}/nostr");

    // An npub (with or without `nostr:`), an nprofile or a hex key: kept as hex.
    let npub = kid.to_bech32().unwrap();
    for given in [npub.clone(), format!("nostr:{npub}"), kid.to_hex()] {
        let (s, v) = h.req("PUT", &path, Some(json!({"nostr": given}))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["nostr_pubkey"], kid.to_hex());
        // The harness has no relays: linked all the same, without a picture.
        assert!(v["picture_error"].is_string(), "{v}");
        assert!(v["nostr_icon"].is_null());
    }
    let (_, list) = h.req("GET", "/api/accounts", None).await;
    assert_eq!(list["items"][0]["nostr_pubkey"], kid.to_hex());

    // What is not an identity is refused and changes nothing.
    for bad in ["npub1nope", "not a name", "kid@localhost"] {
        let (s, v) = h.req("PUT", &path, Some(json!({"nostr": bad}))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}: {v}");
    }
    let (_, a) = h.req("GET", &format!("/api/accounts/{id}"), None).await;
    assert_eq!(a["nostr_pubkey"], kid.to_hex());

    // A NIP-05 address on a domain this node serves is read from its own names.
    let (_, d) = h
        .req("POST", "/api/domains", Some(json!({"name": "id.example.org", "direct": true})))
        .await;
    let domain_id = d["domains"][0]["id"].as_i64().unwrap();
    let other = Keys::generate().public_key();
    let (s, v) = h
        .req(
            "POST",
            "/api/nip05",
            Some(json!({"domain_id": domain_id, "username": "kid", "npub": other.to_bech32().unwrap()})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = h.req("GET", "/api/nostr/identity?q=Kid@id.example.org", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["pubkey"], other.to_hex());
    assert_eq!(v["npub"], other.to_bech32().unwrap());
    let (s, v) = h.req("PUT", &path, Some(json!({"nostr": "kid@id.example.org"}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["nostr_pubkey"], other.to_hex());
    let (s, v) = h.req("GET", "/api/nostr/identity?q=nobody@id.example.org", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");

    // Only accounts; unlinking with null.
    let (_, c) = h.req("POST", "/api/apps", Some(json!({"name": "App"}))).await;
    let conn = c["app"]["id"].as_i64().or(c["id"].as_i64()).unwrap();
    let (s, _) =
        h.req("PUT", &format!("/api/accounts/{conn}/nostr"), Some(json!({"nostr": npub}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, v) = h.req("PUT", &path, Some(json!({"nostr": null}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["nostr_pubkey"].is_null());
}
