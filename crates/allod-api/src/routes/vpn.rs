use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::auth::{unix_now, Auth};
use crate::error::ApiError;
use crate::routes::auth::audit;
use crate::AppState;

fn service(state: &AppState) -> Result<&Arc<allod_core::domains::DomainService>, ApiError> {
    state
        .domains
        .as_ref()
        .ok_or_else(|| ApiError::bad_request("VPN is unavailable in this deployment"))
}

pub async fn get(
    State(state): State<AppState>,
    _auth: Auth,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(service(&state)?.vpn_view().await?))
}

#[derive(Deserialize)]
pub struct NewVpn {
    pub name: String,
    pub gateway_id: i64,
}

pub async fn add(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<NewVpn>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_full()?;
    if req.name.trim().is_empty() {
        return Err(ApiError::bad_request("device name is required"));
    }
    let svc = service(&state)?;
    let device = svc.vpn_add(&req.name, req.gateway_id).await?;
    audit(&state, "vpn_device_added", json!({"gateway_id": req.gateway_id}), unix_now()).await;
    Ok(Json(device))
}

pub async fn config(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_full()?;
    let text = service(&state)?.vpn_config(&id).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=allod-vpn.conf"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        text,
    ))
}

pub async fn remove(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_full()?;
    service(&state)?.vpn_remove(&id).await?;
    audit(&state, "vpn_device_removed", json!({"id": id}), unix_now()).await;
    Ok(Json(json!({"ok": true})))
}
