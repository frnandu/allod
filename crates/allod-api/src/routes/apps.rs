//! NWC connections (SPEC §11.3, M4).

use std::sync::Arc;

use allod_core::apps::{authorization, AppPatch, AppView, AuthorizeRequest, NewApp};
use allod_core::{AppError, AppService};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use crate::auth::{unix_now, Auth};
use crate::error::ApiError;
use crate::routes::auth::audit;
use crate::routes::wallet::wallet;
use crate::AppState;

impl From<AppError> for ApiError {
    fn from(e: AppError) -> Self {
        match e {
            AppError::BadRequest(m) => ApiError::bad_request(m),
            AppError::NotFound => ApiError::not_found("connection not found"),
            AppError::Internal(m) => {
                tracing::error!(error = %m, "apps error");
                ApiError::internal("internal error")
            }
        }
    }
}

pub(crate) fn apps(state: &AppState) -> Result<Arc<AppService>, ApiError> {
    state.apps.get().cloned().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "NODE_NOT_READY",
            "connections are available once the Lightning node is ready",
        )
    })
}

/// The wallet a connection uses decides its address: its account's, else Main's.
pub(crate) async fn link_with_lud16(
    state: &AppState,
    app: &allod_core::App,
    uri: String,
) -> String {
    let target = app.account_id;
    let lud16 = match &state.domains {
        Some(d) => d.lud16_of(target).await,
        None => None,
    };
    allod_core::AppService::with_lud16(&uri, lud16.as_deref())
}

async fn view(state: &AppState, app: allod_core::App) -> Result<AppView, ApiError> {
    Ok(apps(state)?.view(app, &*wallet(state)?).await?)
}

/// `GET /api/apps`
pub async fn list(State(state): State<AppState>, _auth: Auth) -> Result<Json<Value>, ApiError> {
    let mut out = Vec::new();
    for app in apps(&state)?.list().await? {
        out.push(view(&state, app).await?);
    }
    Ok(Json(serde_json::to_value(out).unwrap_or_default()))
}

/// `GET /api/apps/{id}`: the connection and its latest requests.
pub async fn get(
    State(state): State<AppState>,
    _auth: Auth,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let svc = apps(&state)?;
    let app = svc.get(id).await?;
    let requests = svc.requests(id, 50).await?;
    let mut v = serde_json::to_value(view(&state, app).await?).unwrap_or_default();
    v["requests"] = serde_json::to_value(requests).unwrap_or_default();
    Ok(Json(v))
}

/// `POST /api/apps` → `{app, pairing_uri?}`. `account_id` puts the connection in an open
/// account, `new_account: {name}` in a new, empty one; neither: Main.
pub async fn create(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<NewApp>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require_full()?;
    let now = unix_now();
    let (app, uri) = apps(&state)?.create(req, None, now).await?;
    let uri = match uri {
        Some(u) => Some(link_with_lud16(&state, &app, u).await),
        None => None,
    };
    audit(
        &state,
        "app_created",
        json!({"app_id": app.id, "name": app.name, "scopes": app.scopes}),
        now,
    )
    .await;
    let app = view(&state, app).await?;
    Ok((StatusCode::CREATED, Json(json!({"app": app, "pairing_uri": uri}))))
}

/// `POST /api/apps/authorize` (NWC-08): the owner approved a client's request for a
/// connection to the client's own key → `{app, wallet_pubkey, relay_url, state}`.
/// The NWC service then publishes the info event that names the client, also to the
/// relays of the request. Declining is not a call: nothing is created or published.
pub async fn authorize(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<AuthorizeRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require_full()?;
    let now = unix_now();
    let svc = apps(&state)?;
    let bolt12 = crate::routes::node::node(&state).await?.capabilities().bolt12;
    let new = authorization(&req, bolt12)?;
    let (app, _) = svc.create(new, None, now).await?;
    audit(
        &state,
        "app_authorized",
        json!({"app_id": app.id, "name": app.name, "methods": app.methods}),
        now,
    )
    .await;
    let relay_url = svc.client_relays(&app).into_iter().next();
    let out = json!({
        "wallet_pubkey": app.wallet_pubkey,
        "relay_url": relay_url,
        "state": app.auth_state,
        "app": view(&state, app).await?,
    });
    Ok((StatusCode::CREATED, Json(out)))
}

/// `PATCH /api/apps/{id}`
pub async fn update(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(patch): Json<AppPatch>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let now = unix_now();
    let mut patch = patch;
    if let Some(m) = patch.metadata.take() {
        let current = apps(&state)?.get(id).await?;
        patch.metadata = Some(allod_core::apps::owner_metadata(&current.metadata, m)?);
    }
    let app = apps(&state)?.update(id, patch, now).await?;
    audit(&state, "app_updated", json!({"app_id": id, "scopes": app.scopes}), now).await;
    Ok(Json(serde_json::to_value(view(&state, app).await?).unwrap_or_default()))
}

/// `DELETE /api/apps/{id}`: revokes the connection and those it created. The rows stay
/// (closed), so their payments keep their connection.
pub async fn delete(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    auth.require_full()?;
    let now = unix_now();
    let revoked = apps(&state)?.revoke(id, now).await?;
    if !revoked.is_empty() {
        audit(&state, "app_revoked", json!({"app_id": id, "revoked": revoked}), now).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/apps/icon-preview` `{url}` → `{data_url}`: the icon an app named in its
/// request, fetched by Allod (public https hosts only, at most 512 KiB, a PNG, JPEG, WebP
/// or GIF image), so the confirmation page does not load it from the app's site.
pub async fn icon_preview(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    use base64::Engine;
    auth.require_full()?;
    let url = req.get("url").and_then(Value::as_str).unwrap_or_default();
    let (content_type, bytes) = apps(&state)?.preview_icon(url).await?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(Json(json!({"data_url": format!("data:{content_type};base64,{data}")})))
}

/// `PUT /api/apps/{id}/avatar`: the body is a PNG, JPEG, WebP or GIF picture (at most
/// 512 KiB), kept in `{data_dir}/avatars` and made the connection's or account's icon.
pub async fn upload_avatar(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let now = unix_now();
    let app = apps(&state)?.set_avatar(id, &body, now).await?;
    audit(&state, "app_avatar_set", json!({"app_id": id, "icon": app.icon}), now).await;
    Ok(Json(serde_json::to_value(view(&state, app).await?).unwrap_or_default()))
}

/// `GET /api/avatars/{sha256}.{ext}`: a picture the owner uploaded. Never changes under
/// its name, and is only ever shown as an image.
pub async fn avatar(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    use axum::http::header;
    use axum::response::IntoResponse;
    let not_found = || ApiError::not_found("no such picture");
    let (content_type, bytes) = apps(&state)?.avatar(&name).await.ok_or_else(not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
        ],
        bytes,
    )
        .into_response())
}

/// `POST /api/apps/{id}/regenerate` → new pairing URI; the old client stops working.
pub async fn regenerate(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let now = unix_now();
    let (app, uri) = apps(&state)?.regenerate(id, now).await?;
    let uri = link_with_lud16(&state, &app, uri).await;
    audit(&state, "app_regenerated", json!({"app_id": id}), now).await;
    let app = view(&state, app).await?;
    Ok(Json(json!({"app": app, "pairing_uri": uri})))
}
