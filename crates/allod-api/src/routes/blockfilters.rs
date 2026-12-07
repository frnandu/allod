//! Opt-in compact block filters (BIP158) for the stack's own bitcoind, chosen in the
//! setup wizard next to fast sync (SPEC §2.3.2). Offered where fast sync is: the helper
//! in the bitcoind container shares the same control directory.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use allod_core::blockfilters::{BlockFiltersError, FastSyncRoom};

use crate::auth::{unix_now, Auth};
use crate::error::ApiError;
use crate::routes::auth::audit;
use crate::routes::fastsync::offered;
use crate::AppState;

fn gb(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / 1e9)
}

/// Refusal when fast sync and block filters do not fit on the disk together.
pub(crate) fn no_room(room: &FastSyncRoom) -> ApiError {
    ApiError::conflict(format!(
        "Fast sync with block filters needs about {} of disk: the {} of blocks after the snapshot stay until the background check reaches height {}. This disk has {}. Choose full validation, or do not keep block filters.",
        gb(room.needed_bytes),
        gb(room.post_snapshot_bytes),
        room.snapshot_height,
        gb(room.space_bytes),
    ))
}

/// The disk check for fast sync with block filters, for the snapshot at `snapshot` (the
/// requested or suggested one when `None`).
pub(crate) async fn room(
    state: &AppState,
    fs: &allod_core::fastsync::FastSync,
    snapshot: Option<u32>,
) -> Option<FastSyncRoom> {
    let network = state.setup.network()?;
    let snapshot = snapshot.or_else(|| fs.snapshot_height(Some(network)))?;
    let progress = state.setup.progress().await;
    let headers = progress.bitcoind.as_ref().and_then(|b| b.get("headers")).and_then(Value::as_u64);
    let now = u64::try_from(unix_now()).unwrap_or(0);
    fs.block_filters().fast_sync_room(network, headers, snapshot, now)
}

fn error(e: BlockFiltersError) -> ApiError {
    match e {
        BlockFiltersError::Conflict(m) => ApiError::conflict(m),
        BlockFiltersError::Io(e) => ApiError::internal(e.to_string()),
    }
}

/// `GET /api/sync/blockfilters`: the helper's report, and the disk check for fast sync
/// with the suggested (or requested) snapshot.
pub async fn get(State(state): State<AppState>, _auth: Auth) -> Json<Value> {
    let Some(fs) = offered(&state) else {
        return Json(json!({"available": false}));
    };
    let bf = fs.block_filters();
    let room = room(&state, fs, None).await;
    Json(json!({
        "available": true,
        "requested": bf.requested(),
        "status": bf.status(),
        "fast_sync_room": room,
    }))
}

#[derive(Deserialize)]
pub struct Request {
    keep: bool,
}

/// `POST /api/sync/blockfilters {keep}`: keep block filters (or withdraw that) while the
/// node can still index from the first block.
pub async fn request(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<Request>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let fs = offered(&state).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_IMPLEMENTED,
            "NOT_SUPPORTED",
            "block filters can only be chosen for the Bitcoin node of this stack",
        )
    })?;
    let bf = fs.block_filters();
    if !req.keep {
        bf.cancel().map_err(error)?;
        return Ok(Json(json!({"requested": bf.requested()})));
    }
    if fs.loaded() {
        return Err(ApiError::conflict(
            "the fast sync snapshot is already loaded; block filters need a sync from the first block",
        ));
    }
    if fs.under_way() {
        if let Some(room) = room(&state, fs, None).await.filter(|r| !r.fits) {
            return Err(no_room(&room));
        }
    }
    bf.request().map_err(error)?;
    audit(&state, "block_filters_requested", json!({}), unix_now()).await;
    Ok(Json(json!({"requested": bf.requested()})))
}
