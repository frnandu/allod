//! What each Allod release changed, read from Nostr, and installing a newer one where Allod
//! can replace its own programs or the stack's updater service can
//! (`allod_core::self_update`).

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use allod_core::self_update::{StartError, Updates};
use allod_core::wallet::InFlight;
use allod_db::config_keys;

use crate::auth::{reauthenticate, unix_now, Auth};
use crate::error::ApiError;
use crate::routes::auth::audit;
use crate::AppState;

fn updates(state: &AppState) -> Result<&std::sync::Arc<Updates>, ApiError> {
    state.updates.as_ref().ok_or_else(|| map_err(StartError::Unsupported))
}

fn map_err(e: StartError) -> ApiError {
    match e {
        StartError::Unsupported => {
            ApiError::new(StatusCode::NOT_IMPLEMENTED, "NOT_SUPPORTED", e.to_string())
        }
        StartError::InFlight => {
            ApiError::new(StatusCode::CONFLICT, "PAYMENTS_IN_FLIGHT", e.to_string())
        }
        StartError::Busy => ApiError::conflict(e.to_string()),
        StartError::Request(_) => ApiError::internal(e.to_string()),
        StartError::NotNewer(_) => ApiError::bad_request(e.to_string()),
    }
}

/// Payments a restart of the Lightning node would interrupt; none while it does not run.
async fn in_flight(state: &AppState) -> Result<InFlight, ApiError> {
    match state.wallet.get() {
        Some(wallet) => Ok(wallet.in_flight().await?),
        None => Ok(InFlight::default()),
    }
}

/// `GET /api/update`: `{version, seen, can_install, newer, releases: [{version, notes,
/// published_at}], state, progress, message, error, last_error}`. `seen` is the version whose
/// changes the owner has closed. The node asks the relays only for this request (the web UI
/// makes it when opened) and keeps the answer an hour.
pub async fn get(State(state): State<AppState>, _auth: Auth) -> Result<Json<Value>, ApiError> {
    let mut status = updates(&state)?.status().await;
    status["in_flight"] = json!(in_flight(&state).await?);
    status["seen"] = json!(state.db.config_get(config_keys::UPDATE_SEEN).await?.map(|e| e.value));
    Ok(Json(status))
}

/// `POST /api/update/seen`: the owner closed "What's new" for the running version, in every
/// browser.
pub async fn seen(State(state): State<AppState>, auth: Auth) -> Result<StatusCode, ApiError> {
    auth.require_full()?;
    state.db.config_set(config_keys::UPDATE_SEEN, &state.version, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// At startup: before setup nothing is new to the owner yet.
pub async fn note_first_version(state: &AppState) -> Result<(), allod_db::DbError> {
    if state.setup.is_complete() {
        return Ok(());
    }
    state.db.config_set(config_keys::UPDATE_SEEN, &state.version, false).await
}

#[derive(Deserialize)]
struct Start {
    version: String,
    /// Restart the Lightning node even while payments are in flight.
    #[serde(default)]
    anyway: bool,
}

/// `POST /api/update {version, anyway}` (re-authentication required): downloads and checks
/// that release, then restarts into it. `GET` shows how far it is. While payments are in
/// flight it goes on only if the Lightning node does not have to restart, or with `anyway`:
/// else `PAYMENTS_IN_FLIGHT`, or state `lightning_restart` once that is known.
pub async fn start(
    State(state): State<AppState>,
    auth: Auth,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    reauthenticate(&state, &auth, &headers, "POST", "/api/update", &body)?;
    let req: Start =
        serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("invalid body"))?;
    let restart_lightning = req.anyway || !in_flight(&state).await?.any();
    updates(&state)?.start(&req.version, restart_lightning).map_err(map_err)?;
    audit(
        &state,
        "update_started",
        json!({"from": state.version, "to": req.version, "anyway": req.anyway, "by": auth.require_owner()?}),
        unix_now(),
    )
    .await;
    Ok(StatusCode::ACCEPTED)
}
