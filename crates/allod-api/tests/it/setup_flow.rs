//! HTTP-level tests of first-run setup (SPEC §3.2–3.3).

use std::net::SocketAddr;
use std::sync::Arc;

use allod_api::{AppState, AuthState, LdkSource, TrustedSetupProxy};
use allod_types::{DeploymentInfo, DeploymentMode, Platform};
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use nostr::prelude::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const HOST: &str = "127.0.0.1:8029";

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

async fn app(dir: &tempfile::TempDir) -> Router {
    app_with_platform(dir, Platform::Docker, None, Vec::new()).await
}

async fn app_with_proxy(
    dir: &tempfile::TempDir,
    trusted_setup_proxy: Option<Arc<TrustedSetupProxy>>,
) -> Router {
    app_with_platform(dir, Platform::Umbrel, trusted_setup_proxy, Vec::new()).await
}

async fn app_with_platform(
    dir: &tempfile::TempDir,
    platform: Platform,
    trusted_setup_proxy: Option<Arc<TrustedSetupProxy>>,
    archipelago_setup_pubkeys: Vec<String>,
) -> Router {
    let db =
        allod_db::Db::connect(&format!("sqlite://{}/t.db", dir.path().display())).await.unwrap();
    std::fs::create_dir_all(dir.path().join("handoff")).unwrap();
    let setup = Arc::new(
        allod_core::SetupService::new(
            db.clone(),
            allod_core::SetupConfig {
                mode: DeploymentMode::Managed,
                secrets_dir: dir.path().join("secrets"),
                handoff_dir: dir.path().join("handoff"),
                managed_ldk_address: "ldk-server:3536".into(),
                network: None,
                bitcoind: None,
            },
        )
        .await
        .unwrap(),
    );
    allod_api::router(AppState {
        version: "test".into(),
        db,
        ldk: LdkSource::new(None, Some(setup.clone()), None),
        deployment: DeploymentInfo {
            mode: DeploymentMode::Managed,
            platform,
            chain_mode: None,
            node_explorer_url: None,
            skip_backup_check: false,
            archipelago_signer_setup: !archipelago_setup_pubkeys.is_empty(),
            archipelago_phrase: None,
        },
        auth: Arc::new(AuthState::new()),
        public_url: None,
        setup,
        trusted_setup_proxy,
        archipelago_setup_pubkeys,
        fiat: Arc::new(allod_core::FiatService::new()),
        wallet: Default::default(),
        apps: Default::default(),
        contacts: Default::default(),
        push: Default::default(),
        fast_sync: None,
        host_network: None,
        updates: None,
        chain_source: None,
        public_name: None,
        domains: None,
        gossip: std::sync::Arc::new(allod_api::GossipMonitor::new(None)),
    })
}

#[tokio::test]
async fn authenticated_platform_proxy_can_open_setup_without_capability_in_url() {
    let dir = tempfile::tempdir().unwrap();
    let app =
        app_with_proxy(&dir, Some(Arc::new(TrustedSetupProxy::new("127.0.0.1".into())))).await;

    let mut direct = Request::get("/api/setup/claim").body(Body::empty()).unwrap();
    direct.extensions_mut().insert(ConnectInfo(SocketAddr::from(([192, 0, 2, 1], 1234))));
    assert_eq!(call(&app, direct).await.0, StatusCode::UNAUTHORIZED);

    let mut proxied = Request::get("/api/setup/claim").body(Body::empty()).unwrap();
    proxied.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1234))));
    let response = app.clone().oneshot(proxied).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(response.headers().contains_key(header::SET_COOKIE));
}

#[tokio::test]
async fn any_listed_proxy_can_open_setup() {
    // umbrelOS 1.x names a container that 2.x does not have; the host's address works there.
    let dir = tempfile::tempdir().unwrap();
    let proxy = TrustedSetupProxy::new("no-such-proxy.invalid, 127.0.0.1".into());
    let app = app_with_proxy(&dir, Some(Arc::new(proxy))).await;
    let claim = |ip: [u8; 4]| {
        let mut r = Request::get("/api/setup/claim").body(Body::empty()).unwrap();
        r.extensions_mut().insert(ConnectInfo(SocketAddr::from((ip, 1234))));
        r
    };
    assert_eq!(
        app.clone().oneshot(claim([127, 0, 0, 1])).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(call(&app, claim([10, 21, 0, 9])).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn startos_interface_still_requires_setup_capability() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_platform(&dir, Platform::Startos, None, Vec::new()).await;
    let response =
        app.oneshot(Request::get("/api/setup/claim").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn archipelago_signer_claims_setup_without_host_link() {
    let dir = tempfile::tempdir().unwrap();
    let owner = Keys::generate();
    let outsider = Keys::generate();
    let app =
        app_with_platform(&dir, Platform::Archipelago, None, vec![owner.public_key().to_hex()])
            .await;
    let (_, info) = call(&app, Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert_eq!(info["deployment"]["archipelago_signer_setup"], true);
    let body = json!({"mode": "create"}).to_string();
    assert_eq!(
        call(&app, post_signed(&outsider, "/api/setup", &body, None)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, post_signed(&owner, "/api/setup", &body, None)).await.0,
        StatusCode::CREATED
    );
}

const ARCHIPELAGO_WORDS: &str = "legal winner thank year wave sausage worth useful legal winner \
                                 thank year wave sausage worth useful legal winner thank year \
                                 wave sausage worth title";

#[tokio::test]
async fn archipelago_phrase_sets_up_the_node_and_can_be_revealed() {
    let dir = tempfile::tempdir().unwrap();
    let owner = Keys::generate();
    let app =
        app_with_platform(&dir, Platform::Archipelago, None, vec![owner.public_key().to_hex()])
            .await;
    let (_, info) = call(&app, Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert!(info["deployment"].get("archipelago_phrase").is_none());

    std::fs::write(dir.path().join("secrets/archipelago_mnemonic"), ARCHIPELAGO_WORDS).unwrap();
    let (_, info) = call(&app, Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert_eq!(info["deployment"]["archipelago_phrase"], "unconfirmed");
    std::fs::write(dir.path().join("secrets/archipelago_mnemonic_source"), "node-seed\n").unwrap();
    let (_, info) = call(&app, Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert_eq!(info["deployment"]["archipelago_phrase"], "node_seed");

    let body = json!({"mode": "archipelago"}).to_string();
    let (status, created) = call(&app, post_signed(&owner, "/api/setup", &body, None)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    // Archipelago's words are the backup: the response shows no new phrase.
    assert!(created.get("recovery_phrase").is_none_or(Value::is_null), "{created}");
    let handed = std::fs::read_to_string(dir.path().join("handoff/keys_mnemonic")).unwrap();
    assert_eq!(
        handed.split_whitespace().collect::<Vec<_>>(),
        ARCHIPELAGO_WORDS.split_whitespace().collect::<Vec<_>>()
    );

    let token = created["token"].as_str().unwrap().to_string();
    let backup = Request::get("/api/backup")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let (status, backup) = call(&app, backup).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(backup, json!({"verified": true, "archipelago": "covered"}));

    // The owner can still show the words, to import the wallet elsewhere.
    let (status, revealed) =
        call(&app, post_signed(&owner, "/api/recovery-phrase", "", Some(&token))).await;
    assert_eq!(status, StatusCode::OK, "{revealed}");
    assert_eq!(
        revealed["recovery_phrase"].as_str().unwrap().split_whitespace().collect::<Vec<_>>(),
        ARCHIPELAGO_WORDS.split_whitespace().collect::<Vec<_>>()
    );
}

/// Archipelago 2.1.33 sets Allod up from its dashboard: it sends the phrase it keeps in
/// `allod-mnemonic` as a restore. On a node without a saved seed that phrase is random, so
/// without the source marker Allod must not say that Archipelago's words restore the wallet.
#[tokio::test]
async fn archipelago_dashboard_setup_claims_only_what_is_confirmed() {
    const OWN: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon \
                       abandon abandon about";
    for (sent, source, expected) in [
        (ARCHIPELAGO_WORDS, Some("node-seed"), "covered"),
        (ARCHIPELAGO_WORDS, None, "unconfirmed"),
        (OWN, Some("node-seed"), "separate"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let owner = Keys::generate();
        let app =
            app_with_platform(&dir, Platform::Archipelago, None, vec![owner.public_key().to_hex()])
                .await;
        let secrets = dir.path().join("secrets");
        std::fs::write(secrets.join("archipelago_mnemonic"), ARCHIPELAGO_WORDS).unwrap();
        if let Some(source) = source {
            std::fs::write(secrets.join("archipelago_mnemonic_source"), source).unwrap();
        }
        let body = json!({"mode": "restore", "recovery_phrase": sent}).to_string();
        let (status, reply) = call(&app, post_signed(&owner, "/api/setup", &body, None)).await;
        assert_eq!(status, StatusCode::CREATED, "{reply}");
        let backup = Request::get("/api/backup")
            .header(header::AUTHORIZATION, format!("Bearer {}", reply["token"].as_str().unwrap()))
            .body(Body::empty())
            .unwrap();
        let (_, backup) = call(&app, backup).await;
        assert_eq!(backup["archipelago"], expected, "{backup}");
    }
}

#[tokio::test]
async fn archipelago_phrase_is_refused_on_other_platforms() {
    let dir = tempfile::tempdir().unwrap();
    let router = app(&dir).await;
    let owner = Keys::generate();
    std::fs::create_dir_all(dir.path().join("secrets")).unwrap();
    std::fs::write(dir.path().join("secrets/archipelago_mnemonic"), ARCHIPELAGO_WORDS).unwrap();
    let (_, info) = call(&router, Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert!(info["deployment"].get("archipelago_phrase").is_none());
    let claim = setup_cookie(&router, &dir).await;
    let body = json!({"mode": "archipelago"}).to_string();
    let (status, _) = call(&router, post_setup(&owner, &body, &claim)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!dir.path().join("handoff/keys_mnemonic").exists());
}

#[tokio::test]
async fn non_archipelago_cannot_use_signer_allowlist() {
    let dir = tempfile::tempdir().unwrap();
    let owner = Keys::generate();
    let app =
        app_with_platform(&dir, Platform::Docker, None, vec![owner.public_key().to_hex()]).await;
    let body = json!({"mode": "create"}).to_string();
    assert_eq!(
        call(&app, post_signed(&owner, "/api/setup", &body, None)).await.0,
        StatusCode::UNAUTHORIZED
    );
}

fn nip98(keys: &Keys, path: &str, body: &[u8]) -> String {
    let mut tags = vec![
        Tag::parse(["u", &format!("http://{HOST}{path}")]).unwrap(),
        Tag::parse(["method", "POST"]).unwrap(),
    ];
    if !body.is_empty() {
        tags.push(Tag::parse(["payload", &hex::encode(Sha256::digest(body))]).unwrap());
    }
    let event = EventBuilder::new(Kind::HttpAuth, "")
        .tags(tags)
        .custom_created_at(Timestamp::from(now() as u64))
        .finalize(keys)
        .unwrap();
    format!("Nostr {}", B64.encode(event.as_json()))
}

async fn call(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    let value =
        if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() };
    (status, value)
}

async fn setup_cookie(app: &Router, dir: &tempfile::TempDir) -> String {
    let token = std::fs::read_to_string(dir.path().join("secrets/setup_bootstrap")).unwrap();
    let resp = app
        .clone()
        .oneshot(
            Request::post("/api/setup/claim")
                .header(header::HOST, HOST)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"token": token.trim()}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    resp.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string()
}

fn post_signed(keys: &Keys, path: &str, body: &str, session: Option<&str>) -> Request<Body> {
    let mut b = Request::post(path)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, nip98(keys, path, body.as_bytes()));
    if let Some(s) = session {
        b = b.header("x-allod-session", s);
    }
    b.body(Body::from(body.to_string())).unwrap()
}

fn post_setup(keys: &Keys, body: &str, cookie: &str) -> Request<Body> {
    let mut req = post_signed(keys, "/api/setup", body, None);
    req.headers_mut().insert(header::COOKIE, cookie.parse().unwrap());
    req
}

#[tokio::test]
async fn create_setup_then_reveal_phrase() {
    let dir = tempfile::tempdir().unwrap();
    let router = app(&dir).await;
    let owner = Keys::generate();
    let setup_claim = setup_cookie(&router, &dir).await;

    let (status, info) =
        call(&router, Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["setup_completed"], false);

    // Before setup, guarded routes answer SETUP_REQUIRED.
    let (status, err) =
        call(&router, Request::get("/api/owners").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "SETUP_REQUIRED");

    let body = json!({"mode": "create"}).to_string();
    let (status, created) = call(&router, post_setup(&owner, &body, &setup_claim)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let phrase = created["recovery_phrase"].as_str().unwrap().to_string();
    assert_eq!(phrase.split_whitespace().count(), 12);
    let token = created["token"].as_str().unwrap().to_string();
    assert_eq!(created["pubkey"], owner.public_key().to_hex());
    assert!(dir.path().join("secrets/setup_bootstrap").exists());

    // The phrase was handed to ldk-server.
    let handed = std::fs::read_to_string(dir.path().join("handoff/keys_mnemonic")).unwrap();
    assert_eq!(handed.trim(), phrase);

    // Lost response is recoverable: same bound owner gets same phrase and a new session.
    let (status, retried) = call(&router, post_setup(&owner, &body, &setup_claim)).await;
    assert_eq!(status, StatusCode::CREATED, "{retried}");
    assert_eq!(retried["recovery_phrase"], phrase);

    // Process restart loses browser claims, but host setup link can issue another one.
    let restarted = app(&dir).await;
    let retry_cookie = setup_cookie(&restarted, &dir).await;
    let (status, retried) = call(&restarted, post_setup(&owner, &body, &retry_cookie)).await;
    assert_eq!(status, StatusCode::CREATED, "{retried}");
    assert_eq!(retried["recovery_phrase"], phrase);

    let (_, info) = call(&router, Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert_eq!(info["setup_completed"], true);

    let progress = Request::get("/api/setup/progress")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let (status, p) = call(&router, progress).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(p["seed_handoff"], "waiting_for_ldk_server");

    // Revealing the phrase needs a fresh signature.
    let plain = Request::post("/api/recovery-phrase")
        .header(header::HOST, HOST)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&router, plain).await.0, StatusCode::UNAUTHORIZED);
    let (status, revealed) =
        call(&router, post_signed(&owner, "/api/recovery-phrase", "", Some(&token))).await;
    assert_eq!(status, StatusCode::OK, "{revealed}");
    assert_eq!(revealed["recovery_phrase"], phrase);
}

fn bearer(method: &str, path: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

#[tokio::test]
async fn generated_phrase_stays_unverified_until_checked() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir).await;
    let owner = Keys::generate();
    let setup_cookie = setup_cookie(&app, &dir).await;
    let body = json!({"mode": "create"}).to_string();
    let (_, created) = call(&app, post_setup(&owner, &body, &setup_cookie)).await;
    let token = created["token"].as_str().unwrap().to_string();
    let words: Vec<String> =
        created["recovery_phrase"].as_str().unwrap().split(' ').map(String::from).collect();

    let (status, b) = call(&app, bearer("GET", "/api/backup", &token, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(b["verified"], false);

    // Too few words, then a wrong word: still unverified.
    let few = json!({"words": {"0": words[0]}});
    let (status, _) = call(&app, bearer("POST", "/api/backup/verify", &token, Some(few))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let wrong = json!({"words": {"0": words[0], "5": words[5], "9": "zzzz"}});
    let (status, err) = call(&app, bearer("POST", "/api/backup/verify", &token, Some(wrong))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "WRONG_WORDS");
    let (_, b) = call(&app, bearer("GET", "/api/backup", &token, None)).await;
    assert_eq!(b["verified"], false);

    let right = json!({"words": {"0": words[0], "5": words[5].to_uppercase(), "11": words[11]}});
    let (status, _) = call(&app, bearer("POST", "/api/backup/verify", &token, Some(right))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!dir.path().join("secrets/setup_bootstrap").exists());
    let (_, b) = call(&app, bearer("GET", "/api/backup", &token, None)).await;
    assert_eq!(b["verified"], true);
    assert_eq!(call(&app, post_setup(&owner, &body, &setup_cookie)).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn create_mixes_the_browser_entropy_into_the_phrase() {
    let dir = tempfile::tempdir().unwrap();
    let router = app(&dir).await;
    let owner = Keys::generate();
    let setup_claim = setup_cookie(&router, &dir).await;

    let bad = json!({"mode": "create", "client_entropy": "abcd"}).to_string();
    let (status, err) = call(&router, post_setup(&owner, &bad, &setup_claim)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");
    assert!(!err.to_string().contains("abcd"), "the value is never echoed: {err}");

    let client = "07".repeat(32);
    let body = json!({"mode": "create", "client_entropy": client}).to_string();
    let (status, created) = call(&router, post_setup(&owner, &body, &setup_claim)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let phrase = created["recovery_phrase"].as_str().unwrap();
    assert_eq!(created["seed_sources"]["client"], client);
    let mut os = [0u8; 32];
    hex::decode_to_slice(created["seed_sources"]["os"].as_str().unwrap(), &mut os).unwrap();
    let expected = allod_keys::RecoveryPhrase::from_sources(&os, Some(&[7u8; 32])).unwrap();
    assert_eq!(expected.expose_words().as_str(), phrase);

    // A retry returns the stored phrase without sources.
    let (status, retried) = call(&router, post_setup(&owner, &body, &setup_claim)).await;
    assert_eq!(status, StatusCode::CREATED, "{retried}");
    assert_eq!(retried["recovery_phrase"], phrase);
    assert!(retried.get("seed_sources").is_none());
}

#[tokio::test]
async fn setup_requires_a_valid_signature_and_body() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir).await;
    let owner = Keys::generate();
    let setup_cookie = setup_cookie(&app, &dir).await;

    let unsigned = Request::post("/api/setup")
        .header(header::HOST, HOST)
        .body(Body::from(json!({"mode": "create"}).to_string()))
        .unwrap();
    assert_eq!(call(&app, unsigned).await.0, StatusCode::UNAUTHORIZED);

    // Any valid Nostr key still needs host-issued browser claim.
    assert_eq!(
        call(&app, post_signed(&owner, "/api/setup", r#"{"mode":"create"}"#, None)).await.0,
        StatusCode::UNAUTHORIZED
    );

    let bad_phrase = json!({"mode": "restore", "recovery_phrase": "not a phrase"}).to_string();
    assert_eq!(
        call(&app, post_setup(&owner, &bad_phrase, &setup_cookie)).await.0,
        StatusCode::BAD_REQUEST
    );
    let stranger = Keys::generate();
    assert_eq!(
        call(&app, post_setup(&stranger, r#"{"mode":"create"}"#, &setup_cookie)).await.0,
        StatusCode::UNAUTHORIZED
    );
    let wrong_mode = json!({
        "mode": "standalone", "ldk_server_address": "x:1",
        "ldk_server_tls_cert_pem": "", "ldk_server_macaroon_hex": ""
    })
    .to_string();
    assert_eq!(
        call(&app, post_setup(&owner, &wrong_mode, &setup_cookie)).await.0,
        StatusCode::BAD_REQUEST
    );

    let restore = json!({
        "mode": "restore",
        "recovery_phrase": "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        "birthday_height": 100
    })
    .to_string();
    let (status, body) = call(&app, post_setup(&owner, &restore, &setup_cookie)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body.get("recovery_phrase").is_none(), "a restored phrase is never echoed back");
    // The owner typed the phrase in, so it counts as backed up.
    let token = body["token"].as_str().unwrap();
    let (_, b) = call(&app, bearer("GET", "/api/backup", token, None)).await;
    assert_eq!(b["verified"], true);
}

#[tokio::test]
async fn rotating_bootstrap_invalidates_existing_browser_claim() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir).await;
    let cookie = setup_cookie(&app, &dir).await;
    std::fs::write(dir.path().join("secrets/setup_bootstrap"), format!("{}\n", "aa".repeat(32)))
        .unwrap();
    let status = call(
        &app,
        Request::get("/api/setup/claim")
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .0;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn fiat_settings_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let db =
        allod_db::Db::connect(&format!("sqlite://{}/t.db", dir.path().display())).await.unwrap();
    std::fs::create_dir_all(dir.path().join("handoff")).unwrap();
    let setup = Arc::new(
        allod_core::SetupService::new(
            db.clone(),
            allod_core::SetupConfig {
                mode: DeploymentMode::Managed,
                secrets_dir: dir.path().join("secrets"),
                handoff_dir: dir.path().join("handoff"),
                managed_ldk_address: "ldk-server:3536".into(),
                network: None,
                bitcoind: None,
            },
        )
        .await
        .unwrap(),
    );
    let fiat = Arc::new(allod_core::FiatService::new());
    // No network in tests: preload the sources the settings will use.
    fiat.preload(
        allod_core::RateSource::Yadio,
        [("EUR".to_string(), 73000.0), ("ARS".to_string(), 1.3e8)].into(),
    )
    .await;
    fiat.preload(allod_core::RateSource::Blockchain, [("EUR".to_string(), 75000.0)].into()).await;
    let auth = Arc::new(AuthState::new());
    let app = allod_api::router(AppState {
        version: "test".into(),
        db: db.clone(),
        ldk: LdkSource::new(None, Some(setup.clone()), None),
        deployment: DeploymentInfo {
            mode: DeploymentMode::Managed,
            platform: Platform::Docker,
            chain_mode: None,
            node_explorer_url: None,
            skip_backup_check: false,
            archipelago_signer_setup: false,
            archipelago_phrase: None,
        },
        auth: auth.clone(),
        public_url: None,
        setup: setup.clone(),
        trusted_setup_proxy: None,
        archipelago_setup_pubkeys: Vec::new(),
        fiat,
        wallet: Default::default(),
        apps: Default::default(),
        contacts: Default::default(),
        push: Default::default(),
        fast_sync: None,
        host_network: None,
        updates: None,
        chain_source: None,
        public_name: None,
        domains: None,
        gossip: std::sync::Arc::new(allod_api::GossipMonitor::new(None)),
    });
    let owner = Keys::generate();
    setup.run(allod_core::SetupRequest::Create, &owner.public_key().to_hex(), now()).await.unwrap();
    let (token, _) = auth.issue_session(&owner.public_key().to_hex(), now()).unwrap();
    let bearer = format!("Bearer {token}");

    let get = |path: &str| {
        Request::get(path).header(header::AUTHORIZATION, &bearer).body(Body::empty()).unwrap()
    };
    let (_, s) = call(&app, get("/api/settings")).await;
    assert_eq!(s["fiat_currency"], "USD", "USD until the owner picks another");
    assert_eq!(s["fiat_sources"][2]["host"], "blockchain.info", "{s}");

    let (status, list) = call(&app, get("/api/fiat/currencies")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["currencies"], json!(["ARS", "EUR"]));

    let patch = |body: Value| {
        Request::patch("/api/settings")
            .header(header::AUTHORIZATION, &bearer)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    assert_eq!(call(&app, patch(json!({"fiat_currency": "XYZ"}))).await.0, StatusCode::BAD_REQUEST);
    let (status, s) = call(&app, patch(json!({"fiat_currency": "ars"}))).await;
    assert_eq!(status, StatusCode::OK, "{s}");
    assert_eq!(s["fiat_currency"], "ARS");
    let (_, r) = call(&app, get("/api/fiat/rate")).await;
    assert_eq!(r["btc_price"], 1.3e8);
    // EUR is quoted by two sources: the price is their average.
    call(&app, patch(json!({"fiat_currency": "EUR"}))).await;
    let (_, r) = call(&app, get("/api/fiat/rate")).await;
    assert_eq!(r["btc_price"], 74000.0);
    assert_eq!(r["sources"].as_array().unwrap().len(), 2, "{r}");
    let (_, s) = call(&app, patch(json!({"fiat_currency": "none"}))).await;
    assert_eq!(s["fiat_currency"], "none");

    // Bitcoin unit: sats until the owner picks BIP 177; unknown units are refused.
    assert_eq!(s["bitcoin_unit"], "sats");
    assert_eq!(call(&app, patch(json!({"bitcoin_unit": "btc"}))).await.0, StatusCode::BAD_REQUEST);
    let (status, s) = call(&app, patch(json!({"bitcoin_unit": "bip177"}))).await;
    assert_eq!(status, StatusCode::OK, "{s}");
    assert_eq!(s["bitcoin_unit"], "bip177");
    assert_eq!(s["fiat_currency"], "none", "the unit alone leaves the currency as it was");
    let (_, s) = call(&app, get("/api/settings")).await;
    assert_eq!(s["bitcoin_unit"], "bip177");

    // Fiat amounts carry the currency's symbol until the owner picks its code.
    assert_eq!(s["fiat_format"], "symbol");
    assert_eq!(call(&app, patch(json!({"fiat_format": "name"}))).await.0, StatusCode::BAD_REQUEST);
    let (status, s) = call(&app, patch(json!({"fiat_format": "code"}))).await;
    assert_eq!(status, StatusCode::OK, "{s}");
    assert_eq!(s["fiat_format"], "code");
    let (_, s) = call(&app, get("/api/settings")).await;
    assert_eq!(s["fiat_format"], "code");
    assert_eq!(s["bitcoin_unit"], "bip177", "the format alone leaves the unit as it was");
}

#[tokio::test]
async fn watch_only_export_is_owner_only_and_never_guesses_the_network() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir).await;
    let owner = Keys::generate();
    let setup_cookie = setup_cookie(&app, &dir).await;
    let body = json!({"mode": "create"}).to_string();
    let (_, created) = call(&app, post_setup(&owner, &body, &setup_cookie)).await;
    let token = created["token"].as_str().unwrap().to_string();

    let anonymous = Request::get("/api/onchain/watch-only").body(Body::empty()).unwrap();
    assert_eq!(call(&app, anonymous).await.0, StatusCode::UNAUTHORIZED);
    // No ALLOD_NETWORK and no ldk-server to ask: the coin type would be a guess.
    let (status, err) = call(&app, bearer("GET", "/api/onchain/watch-only", &token, None)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{err}");
    assert_eq!(err["error"]["code"], "NODE_NOT_READY");
}
