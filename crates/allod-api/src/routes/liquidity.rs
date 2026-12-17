//! Inbound channels bought at Amboss Magma (Settings → Lightning → Liquidity). The owner
//! orders a size, sees the invoice's amount, and confirms before Main pays it.

use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{unix_now, Auth};
use crate::error::ApiError;
use crate::routes::auth::audit;
use crate::AppState;

fn service(state: &AppState) -> Result<&std::sync::Arc<allod_core::DomainService>, ApiError> {
    state
        .domains
        .as_ref()
        .ok_or_else(|| ApiError::conflict("buying channels is not available on this installation"))
}

/// `GET /api/liquidity/magma`: what an order needs (the node's address, mainnet, the
/// price, the terms) and the orders so far.
pub async fn magma(State(state): State<AppState>, _auth: Auth) -> Result<Json<Value>, ApiError> {
    let Some(svc) = state.domains.as_ref() else {
        return Ok(Json(json!({ "available": false, "orders": [] })));
    };
    let mut v = svc.magma_view().await?;
    v["available"] = json!(true);
    Ok(Json(v))
}

pub async fn magma_session(
    State(state): State<AppState>,
    auth: Auth,
) -> Result<Json<Value>, ApiError> {
    auth.require_owner()?;
    Ok(Json(service(&state)?.magma_session(false)?))
}

pub async fn reveal_magma_session(
    State(state): State<AppState>,
    auth: Auth,
) -> Result<Json<Value>, ApiError> {
    auth.require_owner()?;
    Ok(Json(service(&state)?.magma_session(true)?))
}

#[derive(Deserialize)]
pub struct OrderRequest {
    /// Inbound sats wanted (Magma rounds to its price in US cents).
    size_sat: u64,
    /// Unannounced channel; left out: private unless the node announces itself.
    #[serde(default)]
    private: Option<bool>,
    /// The owner read and accepts Amboss's Terms of Service.
    #[serde(default)]
    accept_terms: bool,
}

/// `POST /api/liquidity/magma/orders {size_sat, private?, accept_terms?}`: orders a channel;
/// nothing is paid until the owner confirms the invoice's amount.
pub async fn order(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<OrderRequest>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    if req.size_sat == 0 {
        return Err(ApiError::bad_request("size_sat must be greater than 0"));
    }
    let svc = service(&state)?;
    let v = svc.magma_buy(req.size_sat, req.private, req.accept_terms).await?;
    audit(
        &state,
        "liquidity_order_created",
        json!({
            "provider": "magma",
            "order": v["id"],
            "size_sat": req.size_sat,
            "usd_cents": v["usd_cents"],
            "invoice_sat": v["invoice_sat"],
            "private": v["private"],
            "accepted_terms": req.accept_terms,
        }),
        unix_now(),
    )
    .await;
    Ok(Json(v))
}

/// `GET /api/liquidity/orders`.
pub async fn orders(State(state): State<AppState>, _auth: Auth) -> Result<Json<Value>, ApiError> {
    let Some(svc) = state.domains.as_ref() else { return Ok(Json(json!([]))) };
    Ok(Json(json!(svc.liquidity_orders().await?)))
}

/// `GET /api/liquidity/orders/{id}`.
pub async fn get_order(
    State(state): State<AppState>,
    _auth: Auth,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(service(&state)?.liquidity_order_view(id).await?))
}

#[derive(Deserialize)]
pub struct PayRequest {
    /// The invoice's amount, as shown to the owner: Main pays only that.
    amount_sat: u64,
}

/// `POST /api/liquidity/orders/{id}/pay {amount_sat}`: Main pays the order's invoice.
pub async fn pay(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<PayRequest>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let v = service(&state)?.liquidity_pay(id, req.amount_sat).await?;
    audit(
        &state,
        "liquidity_order_paid",
        json!({ "provider": "magma", "order": id, "amount_sat": req.amount_sat }),
        unix_now(),
    )
    .await;
    Ok(Json(v))
}

/// `DELETE /api/liquidity/orders/{id}`: drops an order not paid yet.
pub async fn cancel(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let v = service(&state)?.liquidity_cancel(id).await?;
    audit(&state, "liquidity_order_canceled", json!({ "order": id }), unix_now()).await;
    Ok(Json(v))
}
