//! HTTP API (SPEC §11). M0 serves `/api/info`, `/api/health` and the embedded web UI.

mod aliases;
pub mod auth;
mod error;
mod routes;
mod state;
mod ui;

use allod_types::{Check, HealthResponse, HealthStatus, InfoResponse};
use axum::extract::connect_info::ConnectInfo;
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

pub use auth::AuthState;
pub use routes::accounts::refresh_nostr_pictures;
pub use routes::owners::normalize_pubkey;
pub use routes::settings::standby_suggested;
pub use routes::update::note_first_version;
pub use state::{AppState, GossipMonitor, LdkSource, TrustedSetupProxy};

/// Builds the router.
pub fn router(state: AppState) -> Router {
    // Routes that need a completed setup (SPEC §3.3).
    let after_setup = Router::new()
        .route("/api/owners", get(routes::owners::list).post(routes::owners::add))
        .route("/api/owners/{pubkey}", delete(routes::owners::remove))
        .route("/api/tokens", get(routes::tokens::list).post(routes::tokens::create))
        .route("/api/tokens/{id}", delete(routes::tokens::delete))
        .route("/api/push", get(routes::push::get))
        .route("/api/alerts", get(routes::push::alerts))
        .route("/api/alerts/{id}/dismiss", post(routes::push::dismiss_alert))
        .route("/api/push/subscriptions", post(routes::push::subscribe))
        .route(
            "/api/push/subscriptions/{id}",
            patch(routes::push::update).delete(routes::push::delete),
        )
        .route("/api/push/subscriptions/{id}/test", post(routes::push::test))
        .route("/api/recovery-phrase", post(routes::setup::reveal))
        .route("/api/backup", get(routes::setup::backup_status))
        .route("/api/onchain/watch-only", get(routes::setup::watch_only))
        .route("/api/backup/verify", post(routes::setup::verify_backup))
        .route("/api/settings", get(routes::settings::get).patch(routes::settings::patch))
        .route(
            "/api/settings/chain-source",
            get(routes::settings::chain_source).put(routes::settings::set_chain_source),
        )
        .route("/api/settings/chain-source/standby", post(routes::settings::use_standby_bitcoind))
        // Lightning connections through a gateway (SPEC §12.7.2)
        .route("/api/settings/lightning", get(routes::lightning::get).put(routes::lightning::set))
        .route("/api/settings/lightning/check", post(routes::lightning::check))
        .route(
            "/api/settings/lightning/liquidity",
            get(routes::lightning::liquidity).put(routes::lightning::set_liquidity),
        )
        .route("/api/settings/lightning/detect-ip", post(routes::lightning::detect_ip))
        .route("/api/settings/vpn", get(routes::vpn::get).post(routes::vpn::add))
        .route("/api/settings/vpn/{id}", delete(routes::vpn::remove))
        .route("/api/settings/vpn/{id}/config", get(routes::vpn::config))
        // inbound channels bought at Amboss Magma
        .route("/api/liquidity/magma", get(routes::liquidity::magma))
        .route(
            "/api/liquidity/magma/session",
            get(routes::liquidity::magma_session).post(routes::liquidity::reveal_magma_session),
        )
        .route("/api/liquidity/magma/orders", post(routes::liquidity::order))
        .route("/api/liquidity/orders", get(routes::liquidity::orders))
        .route(
            "/api/liquidity/orders/{id}",
            get(routes::liquidity::get_order).delete(routes::liquidity::cancel),
        )
        .route("/api/liquidity/orders/{id}/pay", post(routes::liquidity::pay))
        // network settings of the appliance host (Wi-Fi)
        .route("/api/system/network", get(routes::network::status))
        .route("/api/system/network/scan", post(routes::network::scan))
        .route("/api/system/network/wifi", post(routes::network::connect))
        .route("/api/system/network/wifi/forget", post(routes::network::forget))
        .route("/api/system/network/country", put(routes::network::country))
        .route("/api/fiat/currencies", get(routes::settings::currencies))
        .route("/api/fiat/rate", get(routes::settings::rate))
        // node (M2)
        .route("/api/node", get(routes::node::info))
        .route("/api/node/gossip", get(routes::node::gossip))
        .route("/api/fees", get(routes::node::fees))
        .route("/api/node/bitcoind", get(routes::node::bitcoind))
        .route("/api/allod/status", get(routes::allod::status))
        // Allod's releases (from Nostr) and installing one where that works
        .route("/api/update", get(routes::update::get).post(routes::update::start))
        .route("/api/update/seen", post(routes::update::seen))
        // the Android app: Zapstore page and newest APK (from Nostr)
        .route("/api/mobile-app", get(routes::mobile::get))
        .route("/api/balances", get(routes::node::balances))
        .route("/api/channels", get(routes::node::channels).post(routes::node::open))
        .route("/api/channels/{id}", patch(routes::node::update).delete(routes::node::close))
        .route("/api/channels/{id}/splice-in", post(routes::node::splice_in))
        .route("/api/channels/{id}/splice-out", post(routes::node::splice_out))
        .route("/api/channels/{id}/splice-bump", post(routes::node::splice_bump))
        .route("/api/peers", get(routes::node::peers).post(routes::node::connect))
        .route("/api/peers/{pubkey}", delete(routes::node::disconnect))
        .route("/api/onchain/address", post(routes::node::new_address))
        .route("/api/onchain/send", post(routes::node::onchain_send))
        .route("/api/onchain/bump-fee", post(routes::node::bump_fee))
        .route("/api/onchain/transactions", get(routes::node::onchain_transactions))
        .route("/api/forwards", get(routes::node::forwards))
        .route("/api/sign-message", post(routes::node::sign_message))
        .route("/api/verify-message", post(routes::node::verify_message))
        // optional fast sync (AssumeUTXO) for the bundled bitcoind
        .route(
            "/api/sync/fast",
            get(routes::fastsync::get)
                .post(routes::fastsync::request)
                .delete(routes::fastsync::cancel),
        )
        // opt-in compact block filters (BIP158) for the same bitcoind
        .route(
            "/api/sync/blockfilters",
            get(routes::blockfilters::get).post(routes::blockfilters::request),
        )
        // Nostr contacts
        .route("/api/contacts", get(routes::contacts::list))
        .route("/api/profiles", get(routes::contacts::profiles))
        // zaps (NIP-57, NIP-B1)
        .route("/api/zaps", post(routes::zaps::prepare))
        .route("/api/zaps/check", post(routes::zaps::check))
        .route("/api/zaps/{id}/receipt", post(routes::zaps::receipt))
        // connections (M4)
        .route("/api/apps", get(routes::apps::list).post(routes::apps::create))
        .route(
            "/api/apps/{id}",
            get(routes::apps::get).patch(routes::apps::update).delete(routes::apps::delete),
        )
        .route("/api/apps/authorize", post(routes::apps::authorize))
        .route("/api/apps/icon-preview", post(routes::apps::icon_preview))
        .route("/api/apps/{id}/regenerate", post(routes::apps::regenerate))
        .route("/api/apps/{id}/avatar", axum::routing::put(routes::apps::upload_avatar))
        // Public: an `<img>` sends no session, and the name is the picture's own hash.
        .route("/api/avatars/{name}", get(routes::apps::avatar))
        // accounts (M6)
        .route("/api/accounts", get(routes::accounts::list).post(routes::accounts::create))
        .route("/api/accounts/summary", get(routes::accounts::summary))
        .route("/api/accounts/{id}", get(routes::accounts::get).delete(routes::accounts::close))
        .route("/api/accounts/{id}/statement", get(routes::accounts::statement))
        .route("/api/accounts/{id}/nostr", put(routes::accounts::set_nostr))
        .route("/api/nostr/identity", get(routes::accounts::identity))
        .route("/api/accounts/{id}/topup", post(routes::accounts::topup))
        .route("/api/accounts/{id}/withdraw", post(routes::accounts::withdraw))
        .route("/api/public-name", get(routes::public_name::get))
        // own domains, DNS providers, gateways (SPEC §12.1, §12.7, §12.8)
        .route("/api/domains", get(routes::domains::get).post(routes::domains::add))
        .route("/api/nip05", get(routes::domains::nip05_list).post(routes::domains::nip05_add))
        .route(
            "/api/nip05/{id}",
            patch(routes::domains::nip05_update).delete(routes::domains::nip05_remove),
        )
        .route("/api/domains/check", post(routes::domains::check))
        .route("/api/domains/{id}", patch(routes::domains::update).delete(routes::domains::remove))
        .route("/api/domains/{id}/addresses", post(routes::domains::add_address))
        .route(
            "/api/addresses/{id}",
            patch(routes::domains::update_address).delete(routes::domains::remove_address),
        )
        .route(
            "/api/addresses/{id}/prism",
            get(routes::domains::get_prism).put(routes::domains::set_prism),
        )
        .route("/api/addresses/{id}/prism/retry", post(routes::domains::retry_prism))
        .route("/api/addresses/{id}/prism/reset", post(routes::domains::reset_prism_failed))
        .route("/api/addresses/{id}/prism/payouts", get(routes::domains::prism_payouts))
        .route("/api/prism/failures", get(routes::domains::prism_failures))
        .route("/api/dns-providers", post(routes::domains::add_provider))
        .route("/api/dns-providers/desec/captcha", post(routes::domains::desec_captcha))
        .route("/api/dns-providers/desec/signup", post(routes::domains::desec_signup))
        .route("/api/dns-providers/desec/credentials", get(routes::domains::desec_credentials))
        .route("/api/dns-providers/njalla/signup", post(routes::domains::njalla_signup))
        .route("/api/njalla/search", get(routes::domains::njalla_search))
        .route(
            "/api/njalla/buy",
            post(routes::domains::njalla_buy).delete(routes::domains::njalla_buy_cancel),
        )
        .route("/api/dns-providers/njalla/credentials", get(routes::domains::njalla_credentials))
        .route(
            "/api/dns-providers/njalla/{id}/token",
            get(routes::domains::njalla_token).post(routes::domains::reveal_njalla_token),
        )
        .route(
            "/api/dns-providers/{id}",
            patch(routes::domains::update_provider).delete(routes::domains::remove_provider),
        )
        .route("/api/gateways", post(routes::domains::add_gateway))
        .route("/api/gateways/lnvps/quote", get(routes::domains::lnvps_quote))
        .route("/api/gateways/lnvps/login-key", post(routes::domains::lnvps_login_key))
        .route("/api/gateways/lnvps/email", put(routes::domains::lnvps_email))
        .route("/api/gateways/shc/quote", get(routes::domains::shc_quote))
        .route(
            "/api/gateways/shc/account",
            post(routes::domains::shc_create_account)
                .put(routes::domains::shc_connect_account)
                .delete(routes::domains::shc_forget_account),
        )
        .route(
            "/api/gateways/{id}",
            patch(routes::domains::update_gateway).delete(routes::domains::remove_gateway),
        )
        .route("/api/gateways/{id}/setup", get(routes::domains::setup_script))
        .route("/api/gateways/{id}/pay-externally", put(routes::domains::pay_externally))
        .route("/api/gateways/{id}/shc/terms", get(routes::domains::shc_terms))
        .route("/api/gateways/{id}/shc/term-preview", post(routes::domains::shc_term_preview))
        .route(
            "/api/gateways/{id}/shc/term",
            put(routes::domains::shc_change_term).delete(routes::domains::shc_cancel_term_change),
        )
        .route("/api/public-name/refresh", post(routes::public_name::refresh))
        .route("/api/public-name/twelve-cash", post(routes::public_name::twelve_add))
        .route("/api/public-name/twelve-cash/offer", get(routes::public_name::twelve_offer))
        .route("/api/public-name/twelve-cash/buy", post(routes::public_name::twelve_buy))
        .route("/api/public-name/twelve-cash/{target}", delete(routes::public_name::twelve_forget))
        .route("/api/public-name/names/check", post(routes::public_name::names_check))
        .route(
            "/api/public-name/zeus",
            post(routes::public_name::zeus_add)
                .put(routes::public_name::zeus_rename)
                .delete(routes::public_name::zeus_remove),
        )
        .route(
            "/api/public-name/zeus/plus",
            post(routes::public_name::zeus_plus_buy).put(routes::public_name::zeus_plus_settings),
        )
        .route("/api/public-name/zeus/refresh", post(routes::public_name::zeus_refresh))
        .route("/api/public-name/zeus/target", put(routes::public_name::zeus_target))
        .route(
            "/api/public-name/prefs",
            put(routes::public_name::set_prefs).delete(routes::public_name::reset_prefs),
        )
        .route("/api/public-name/alby/connection", post(routes::public_name::alby_connection))
        .route("/api/public-name/alby", post(routes::public_name::alby_link))
        .route("/api/public-name/alby/{connection_id}", delete(routes::public_name::alby_remove))
        .route("/api/public-name/clank", post(routes::public_name::clank_add))
        .route("/api/public-name/clank/available", get(routes::public_name::clank_available))
        .route("/api/public-name/clank/proof", post(routes::public_name::clank_proof))
        .route("/api/public-name/clank/{target}", delete(routes::public_name::clank_forget))
        // wallet (M3)
        .route("/api/transactions", get(routes::wallet::list))
        .route("/api/transactions/{id}", get(routes::wallet::get))
        .route("/api/transactions/{id}/labels", patch(routes::wallet::labels))
        .route("/api/transactions/{id}/resolve-failed", post(routes::wallet::resolve_failed))
        .route("/api/payments", post(routes::wallet::pay))
        .route("/api/payments/decode", post(routes::wallet::decode))
        .route("/api/invoices", post(routes::wallet::invoice))
        .route("/api/invoices/jit-quote", get(routes::lightning::jit_quote))
        .route("/api/invoices/receive-plan", get(routes::lightning::receive_plan))
        .route("/api/offers", get(routes::wallet::offers).post(routes::wallet::new_offer))
        .route("/api/offers/{id}", patch(routes::wallet::offer_state))
        .route("/api/receive", post(routes::wallet::receive))
        .route("/api/hold-invoices", post(routes::wallet::hold))
        .route("/api/hold-invoices/settle", post(routes::wallet::hold_settle))
        .route("/api/hold-invoices/cancel", post(routes::wallet::hold_cancel))
        .route("/api/transfers", post(routes::wallet::transfer))
        .route("/api/ledger/check", get(routes::wallet::ledger_check))
        .route("/api/events/ticket", post(routes::wallet::ticket))
        .route("/api/events", get(routes::wallet::events))
        .route_layer(axum::middleware::from_fn_with_state(state.clone(), require_setup));

    Router::new()
        .route("/api/info", get(info))
        .route("/api/health", get(health))
        .route("/api/internal/tls-ask", get(routes::domains::tls_ask))
        .route("/.well-known/nostr.json", get(routes::nip05::lookup))
        // Lightning addresses (LUD-16), public
        .route("/.well-known/lnurlp/{username}", get(routes::lnurl::pay_request))
        .route("/lnurlp/{username}/callback", get(routes::lnurl::callback))
        .route("/lnurlp/{username}/verify/{hash}", get(routes::lnurl::verify))
        .route("/api/setup/claim", get(routes::setup::claim_status).post(routes::setup::claim))
        .route("/api/setup", post(routes::setup::run))
        .route("/api/setup/progress", get(routes::setup::progress))
        .route("/api/auth/challenge", get(routes::auth::challenge))
        .route("/api/auth/login", post(routes::auth::login))
        .route("/api/auth/logout", post(routes::auth::logout))
        .route("/api/auth/session", get(routes::auth::session))
        .merge(after_setup)
        .fallback(ui::serve)
        .with_state(state.clone())
        .layer(axum::middleware::from_fn_with_state(state, limit_public_auth))
        .layer(TraceLayer::new_for_http())
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; connect-src 'self' wss: ws:; img-src 'self' data: https:; \
                 style-src 'self' 'unsafe-inline'; font-src 'self'; frame-ancestors 'none'",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
}

async fn limit_public_auth(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> axum::response::Response {
    let endpoint = public_endpoint(req.method(), req.uri().path());
    if let Some(endpoint) = endpoint {
        let source = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|address| address.0.ip())
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        if !state.auth.allow_public(endpoint, source) {
            if endpoint == auth::PublicEndpoint::LnurlCallback {
                return routes::lnurl::too_many();
            }
            return error::ApiError::too_many("too many requests").into_response();
        }
    }
    next.run(req).await
}

fn public_endpoint(method: &Method, path: &str) -> Option<auth::PublicEndpoint> {
    use auth::PublicEndpoint;
    match (method, path) {
        (&Method::GET | &Method::HEAD, "/api/auth/challenge") => Some(PublicEndpoint::Challenge),
        (&Method::POST, "/api/auth/login") => Some(PublicEndpoint::Login),
        (&Method::POST, "/api/setup") => Some(PublicEndpoint::Setup),
        (&Method::POST, "/api/setup/claim") => Some(PublicEndpoint::Setup),
        (&Method::GET | &Method::HEAD, "/api/setup/claim") => Some(PublicEndpoint::Setup),
        (&Method::GET | &Method::HEAD, p)
            if p.starts_with("/lnurlp/") && p.ends_with("/callback") =>
        {
            Some(PublicEndpoint::LnurlCallback)
        }
        _ => None,
    }
}

async fn require_setup(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> axum::response::Response {
    if !state.setup.check_complete().await {
        return error::ApiError::new(StatusCode::CONFLICT, "SETUP_REQUIRED", "finish setup first")
            .into_response();
    }
    next.run(req).await
}

async fn info(State(state): State<AppState>) -> Json<InfoResponse> {
    let network = match state.ldk.backend().await {
        Ok(backend) => backend.node_info().await.ok().and_then(|i| i.network),
        Err(_) => None,
    };
    Json(InfoResponse {
        version: state.version.clone(),
        setup_completed: state.setup.check_complete().await,
        running: true,
        backend_type: "ldk-server".into(),
        network,
        deployment: {
            // The chain mode the node runs with, when it was changed in Settings.
            let mut d = state.deployment.clone();
            if let Some(mode) = state
                .chain_source
                .as_deref()
                .and_then(|s| s.active())
                .and_then(|a| a.mode.parse().ok())
            {
                d.chain_mode = Some(mode);
            }
            d.archipelago_phrase = (d.platform == allod_types::Platform::Archipelago
                && state.setup.archipelago_phrase().is_ok_and(|p| p.is_some()))
            .then(|| {
                state
                    .setup
                    .archipelago_phrase_source()
                    .unwrap_or(allod_types::ArchipelagoPhrase::Unconfirmed)
            });
            d
        },
    })
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let db = match state.db.ping().await {
        Ok(()) => Check::pass(state.db.backend_name()),
        Err(e) => Check::fail(e.to_string()),
    };
    let (ldk_server, node) = match state.ldk.backend().await {
        Ok(backend) => match backend.node_info().await {
            Ok(info) => (Check::pass(format!("LDK Server {}", info.version)), Some(info.summary)),
            Err(e) => (Check::fail(e.to_string()), None),
        },
        Err(e) => (Check::fail(e), None),
    };
    let status = if !db.ok {
        HealthStatus::Down
    } else if !ldk_server.ok {
        HealthStatus::Degraded
    } else {
        HealthStatus::Ok
    };
    let code =
        if status == HealthStatus::Down { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::OK };
    (code, Json(HealthResponse { status, db, ldk_server, node }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use allod_types::{DeploymentInfo, DeploymentMode, Platform};
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn test_state() -> (AppState, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let db = allod_db::Db::connect(&format!("sqlite://{}/t.db", dir.path().display()))
            .await
            .unwrap();
        let setup = std::sync::Arc::new(
            allod_core::SetupService::new(
                db.clone(),
                allod_core::SetupConfig {
                    mode: DeploymentMode::Standalone,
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
        let state = AppState {
            version: "test".into(),
            db,
            ldk: LdkSource::new(None, Some(setup.clone()), None),
            setup,
            trusted_setup_proxy: None,
            archipelago_setup_pubkeys: Vec::new(),
            fiat: std::sync::Arc::new(allod_core::FiatService::new()),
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
            gossip: std::sync::Arc::new(GossipMonitor::new(None)),
            auth: std::sync::Arc::new(AuthState::new()),
            public_url: None,
            deployment: DeploymentInfo {
                mode: DeploymentMode::Standalone,
                platform: Platform::Docker,
                chain_mode: None,
                node_explorer_url: None,
                skip_backup_check: false,
                archipelago_signer_setup: false,
                archipelago_phrase: None,
            },
        };
        (state, dir)
    }

    async fn get_json(app: Router, uri: &str) -> (StatusCode, serde_json::Value) {
        let resp = app.oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn health_is_degraded_without_ldk_server() {
        let (state, _dir) = test_state().await;
        let (status, body) = get_json(router(state), "/api/health").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "degraded");
        assert_eq!(body["db"]["ok"], true);
        assert_eq!(body["ldk_server"]["ok"], false);
    }

    #[tokio::test]
    async fn info_reports_deployment() {
        let (state, _dir) = test_state().await;
        let (status, body) = get_json(router(state), "/api/info").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["backend_type"], "ldk-server");
        assert_eq!(body["deployment"]["mode"], "standalone");
        assert_eq!(body["setup_completed"], false);
    }

    #[tokio::test]
    async fn unknown_paths_serve_the_spa_with_security_headers() {
        let (state, _dir) = test_state().await;
        let resp = router(state)
            .oneshot(Request::get("/wallet/send").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[header::X_FRAME_OPTIONS], "DENY");
        assert!(resp.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));
    }

    #[tokio::test]
    async fn unknown_api_paths_are_404() {
        let (state, _dir) = test_state().await;
        let resp = router(state)
            .oneshot(Request::get("/api/nope").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn public_limiter_classifies_only_lnurl_callbacks() {
        assert_eq!(
            public_endpoint(&Method::GET, "/lnurlp/alice/callback"),
            Some(auth::PublicEndpoint::LnurlCallback)
        );
        assert_eq!(
            public_endpoint(&Method::HEAD, "/lnurlp/alice/callback"),
            Some(auth::PublicEndpoint::LnurlCallback)
        );
        assert_eq!(public_endpoint(&Method::GET, "/.well-known/lnurlp/alice"), None);
        assert_eq!(public_endpoint(&Method::GET, "/lnurlp/alice/verify/hash"), None);
    }

    #[tokio::test]
    async fn lnurl_callback_source_limit_returns_lnurl_error_with_cors() {
        let (state, _dir) = test_state().await;
        let app = router(state);
        for _ in 0..30 {
            let response = app
                .clone()
                .oneshot(
                    Request::get("/lnurlp/alice/callback?amount=1000").body(Body::empty()).unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
        let response = app
            .oneshot(
                Request::get("/lnurlp/alice/callback?amount=1000").body(Body::empty()).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["status"], "ERROR");
    }
}
