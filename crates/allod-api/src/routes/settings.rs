use allod_core::RateSource;
use allod_db::{config_keys, ConfigEntry};
use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::auth::{unix_now, Auth};
use crate::error::ApiError;
use crate::routes::auth::audit;
use crate::AppState;

#[derive(Serialize)]
pub struct Settings {
    /// ISO 4217 code, or "none" for bitcoin only.
    fiat_currency: String,
    /// Where rates come from: all of them, averaged (shown to the owner).
    fiat_sources: Vec<SourceDto>,
    /// How bitcoin amounts are written: `sats` (21,000 sats) or `bip177` (₿21,000).
    bitcoin_unit: &'static str,
    /// How fiat amounts are written: `symbol` ($100, 100 zł) or `code` (USD 100, 100 PLN).
    fiat_format: &'static str,
}

#[derive(Serialize)]
struct SourceDto {
    id: RateSource,
    name: &'static str,
    host: &'static str,
}

fn source_dto(s: RateSource) -> SourceDto {
    SourceDto { id: s, name: s.name(), host: s.host() }
}

/// The ways bitcoin amounts can be written (BIP 177 drops "sats" for ₿ on whole units).
const BITCOIN_UNITS: [&str; 2] = ["sats", "bip177"];

/// The ways fiat amounts can be written; the first is the default.
const FIAT_FORMATS: [&str; 2] = ["symbol", "code"];

/// Display currency until the owner picks another in Settings.
pub const DEFAULT_CURRENCY: &str = "USD";

/// The stored bitcoin unit; "sats" when unset or unknown.
pub async fn bitcoin_unit(state: &AppState) -> Result<&'static str, ApiError> {
    let stored = state.db.config_get(config_keys::BITCOIN_UNIT).await?.map(|e| e.value);
    Ok(BITCOIN_UNITS.into_iter().find(|u| stored.as_deref() == Some(*u)).unwrap_or("sats"))
}

/// The stored fiat format; "symbol" when unset or unknown.
async fn fiat_format(state: &AppState) -> Result<&'static str, ApiError> {
    let stored = state.db.config_get(config_keys::FIAT_FORMAT).await?.map(|e| e.value);
    Ok(FIAT_FORMATS.into_iter().find(|f| stored.as_deref() == Some(*f)).unwrap_or("symbol"))
}

async fn currency(state: &AppState) -> Result<String, ApiError> {
    Ok(state
        .db
        .config_get(config_keys::FIAT_CURRENCY)
        .await?
        .map(|e| e.value)
        .unwrap_or_else(|| DEFAULT_CURRENCY.into()))
}

async fn to_dto(state: &AppState, currency: String) -> Result<Settings, ApiError> {
    Ok(Settings {
        fiat_currency: currency,
        fiat_sources: RateSource::ALL.into_iter().map(source_dto).collect(),
        bitcoin_unit: bitcoin_unit(state).await?,
        fiat_format: fiat_format(state).await?,
    })
}

fn rate_error(e: allod_core::FiatError) -> ApiError {
    ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "RATE_SOURCE", e.to_string())
}

/// `GET /api/settings`
pub async fn get(State(state): State<AppState>, _auth: Auth) -> Result<Json<Settings>, ApiError> {
    let c = currency(&state).await?;
    Ok(Json(to_dto(&state, c).await?))
}

#[derive(Deserialize)]
pub struct Patch {
    fiat_currency: Option<String>,
    bitcoin_unit: Option<String>,
    fiat_format: Option<String>,
}

/// `PATCH /api/settings`
pub async fn patch(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<Patch>,
) -> Result<Json<Settings>, ApiError> {
    auth.require_full()?;
    let unit = match req.bitcoin_unit.as_deref() {
        Some(u) => Some(
            BITCOIN_UNITS
                .into_iter()
                .find(|known| *known == u)
                .ok_or_else(|| ApiError::bad_request("bitcoin_unit must be sats or bip177"))?,
        ),
        None => None,
    };
    let format = match req.fiat_format.as_deref() {
        Some(f) => Some(
            FIAT_FORMATS
                .into_iter()
                .find(|known| *known == f)
                .ok_or_else(|| ApiError::bad_request("fiat_format must be symbol or code"))?,
        ),
        None => None,
    };
    let currency = match req.fiat_currency {
        Some(c) => {
            let c = c.trim().to_ascii_uppercase();
            if c == "NONE" {
                Some("none".to_string())
            } else {
                if c.len() != 3 || !c.chars().all(|c| c.is_ascii_uppercase()) {
                    return Err(ApiError::bad_request(
                        "fiat_currency must be an ISO 4217 code or none",
                    ));
                }
                let offered = state.fiat.currencies().await.map_err(rate_error)?;
                if !offered.contains(&c) {
                    return Err(ApiError::bad_request(format!(
                        "no exchange rate source offers {c}"
                    )));
                }
                Some(c)
            }
        }
        None => None,
    };
    let entry = |k: &str, v: &str| ConfigEntry { key: k.into(), value: v.into(), encrypted: false };
    let mut entries = Vec::new();
    if let Some(c) = &currency {
        entries.push(entry(config_keys::FIAT_CURRENCY, c));
    }
    if let Some(u) = unit {
        entries.push(entry(config_keys::BITCOIN_UNIT, u));
    }
    if let Some(f) = format {
        entries.push(entry(config_keys::FIAT_FORMAT, f));
    }
    if !entries.is_empty() {
        state.db.config_set_many(&entries).await?;
        audit(
            &state,
            "settings_changed",
            json!({"fiat_currency": currency, "bitcoin_unit": unit, "fiat_format": format}),
            unix_now(),
        )
        .await;
    }
    let c = match currency {
        Some(c) => c,
        None => self::currency(&state).await?,
    };
    Ok(Json(to_dto(&state, c).await?))
}

/// `GET /api/fiat/currencies`: every currency at least one rate source offers.
pub async fn currencies(
    State(state): State<AppState>,
    _auth: Auth,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = state.fiat.currencies().await.map_err(rate_error)?;
    Ok(Json(json!({"currencies": list})))
}

#[derive(Deserialize)]
pub struct RateQuery {
    currency: Option<String>,
}

/// `GET /api/fiat/rate`: BTC price in the chosen currency (or the requested currency),
/// the average of the sources that quote it (each listed with its own price).
pub async fn rate(
    State(state): State<AppState>,
    _auth: Auth,
    Query(query): Query<RateQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let currency = match query.currency {
        Some(currency) => currency,
        None => currency(&state).await?,
    };
    if currency == "none" {
        return Ok(Json(json!({"currency": "none"})));
    }
    let quote = state.fiat.quote(&currency).await.map_err(rate_error)?;
    let sources: Vec<_> = quote
        .sources
        .iter()
        .map(|(s, price)| json!({"id": s, "name": s.name(), "host": s.host(), "price": price}))
        .collect();
    Ok(Json(json!({
        "currency": currency,
        "btc_price": quote.price,
        "sources": sources,
        "fetched_at": unix_now(),
    })))
}

fn chain_source_dto(state: &AppState) -> serde_json::Value {
    use allod_core::chain_source::presets;
    let network = state.setup.network().unwrap_or(allod_types::Network::Bitcoin);
    let store = state.chain_source.as_deref();
    json!({
        // The stack's default from ALLOD_CHAIN; `active.mode` is what the node runs with.
        "default_mode": state.deployment.chain_mode,
        "network": network,
        // Allod can only change the chain source of an ldk-server it manages.
        "editable": store.is_some(),
        "active": store.and_then(|s| s.active()),
        "requested": store.and_then(|s| s.requested()).map(|r| r.view()),
        "restart_pending": store.is_some_and(|s| s.restart_pending()),
        // Why the node cannot start with the source, while that is so.
        "problem": store.and_then(|s| s.problem()),
        "presets": presets(network),
        "standby": standby_dto(state),
    })
}

/// Whether Allod suggests the standby bitcoind (SPEC §2.3.2): the node runs on the
/// stack's external bitcoind, and that node has not answered for a few minutes.
pub fn standby_suggested(state: &AppState, now: i64) -> bool {
    let (Some(standby), Some(store)) = (state.setup.standby(), state.chain_source.as_deref())
    else {
        return false;
    };
    state.deployment.chain_mode == Some(allod_types::ChainMode::ExternalBitcoind)
        && store.default_in_use()
        && standby.outage_long_enough(now)
}

fn standby_dto(state: &AppState) -> serde_json::Value {
    let Some(standby) = state.setup.standby() else { return serde_json::Value::Null };
    let now = unix_now();
    let outage = standby.outage();
    json!({
        "enabled": standby.enabled(),
        "in_use": state.chain_source.as_deref().is_some_and(|s| s.wants_standby()),
        "outage_since": outage.as_ref().map(|o| o.0),
        "outage_error": outage.map(|o| o.1),
        "suggested": standby_suggested(state, now),
    })
}

/// `POST /api/settings/chain-source/standby`: starts the stack's standby bitcoind and
/// points ldk-server at it. The node waits for its initial sync before it starts.
pub async fn use_standby_bitcoind(
    State(state): State<AppState>,
    auth: Auth,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_full()?;
    let not_supported = || {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "NOT_SUPPORTED",
            "this installation has no built-in Bitcoin node to start",
        )
    };
    let standby = state.setup.standby().ok_or_else(not_supported)?;
    let store = state.chain_source.as_deref().ok_or_else(not_supported)?;
    let now = unix_now();
    standby.enable(now).map_err(|e| ApiError::internal(e.to_string()))?;
    let source = store.request_standby(standby).map_err(|e| ApiError::internal(e.to_string()))?;
    standby.reset_probe();
    audit(&state, "chain_source_changed", json!(source.view()), now).await;
    Ok(Json(chain_source_dto(&state)))
}

/// `GET /api/settings/chain-source`
pub async fn chain_source(State(state): State<AppState>, _auth: Auth) -> Json<serde_json::Value> {
    Json(chain_source_dto(&state))
}

/// `PUT /api/settings/chain-source`: picks the chain source; ldk-server restarts with it.
pub async fn set_chain_source(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<allod_core::chain_source::SourceRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use allod_core::chain_source::ChainSourceError;
    auth.require_full()?;
    let store = state.chain_source.as_deref().ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "NOT_SUPPORTED",
            "the chain source can only be changed when Allod manages ldk-server",
        )
    })?;
    let network = state.setup.network().unwrap_or(allod_types::Network::Bitcoin);
    let source = store.request_tested(req, network).await.map_err(|e| match e {
        ChainSourceError::BadRequest(m) => ApiError::bad_request(m),
        ChainSourceError::Io(e) => ApiError::internal(e.to_string()),
    })?;
    audit(&state, "chain_source_changed", json!(source.view()), unix_now()).await;
    Ok(Json(chain_source_dto(&state)))
}
