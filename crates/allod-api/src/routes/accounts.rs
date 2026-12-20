//! Accounts (SPEC §10, §11.3, M6): separate balances on the node, each used by any number
//! of NWC connections, funded from and returned to Main by internal transfers.

use allod_core::apps::{AppView, NewApp};
use allod_core::wallet::accounts::StatementQuery;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{reauthenticate, unix_now, Auth};
use crate::error::ApiError;
use crate::routes::apps::apps;
use crate::routes::auth::audit;
use crate::routes::wallet::wallet;
use crate::AppState;

/// The account `id`, or 404 (connections are not accounts).
async fn account(state: &AppState, id: i64) -> Result<allod_core::App, ApiError> {
    match apps(state)?.get(id).await {
        Ok(a) if a.is_account() => Ok(a),
        Ok(_) | Err(allod_core::AppError::NotFound) => {
            Err(ApiError::not_found("account not found"))
        }
        Err(e) => Err(e.into()),
    }
}

async fn view(state: &AppState, app: allod_core::App) -> Result<AppView, ApiError> {
    Ok(apps(state)?.view(app, &*wallet(state)?).await?)
}

/// `GET /api/accounts` → `{items, total}`, oldest first. Closed accounts appear only
/// while they still hold funds.
pub async fn list(State(state): State<AppState>, _auth: Auth) -> Result<Json<Value>, ApiError> {
    let mut items = Vec::new();
    for app in apps(&state)?.list_accounts().await? {
        items.push(view(&state, app).await?);
    }
    Ok(Json(json!({"total": items.len(), "items": items})))
}

/// `GET /api/accounts/summary` → `{count, total_balance_msat}`: open accounts, and the
/// balance of every account (including closed ones that still hold funds).
pub async fn summary(State(state): State<AppState>, _auth: Auth) -> Result<Json<Value>, ApiError> {
    let accounts = apps(&state)?.list_accounts().await?;
    let w = wallet(&state)?;
    let mut total = 0i64;
    for a in &accounts {
        total += w.app_balance(Some(a.id)).await?;
    }
    let count = accounts.iter().filter(|a| a.closed_at.is_none()).count();
    Ok(Json(json!({"count": count, "total_balance_msat": total})))
}

/// `GET /api/accounts/{id}`: the account, its live connections (its own key among them
/// when it has one) and the latest requests of its own key.
pub async fn get(
    State(state): State<AppState>,
    _auth: Auth,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let app = account(&state, id).await?;
    let svc = apps(&state)?;
    let requests = svc.requests(id, 20).await?;
    let mut connections = Vec::new();
    for c in svc.account_connections(id).await? {
        connections.push(view(&state, c).await?);
    }
    let mut v = serde_json::to_value(view(&state, app).await?).unwrap_or_default();
    v["requests"] = serde_json::to_value(requests).unwrap_or_default();
    v["connections"] = serde_json::to_value(connections).unwrap_or_default();
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct StatementParams {
    from: Option<i64>,
    until: Option<i64>,
    limit: Option<i64>,
    offset: Option<i64>,
}

/// `GET /api/accounts/{id}/statement?from=&until=&limit=&offset=` → the
/// account's movements with the balance after each, newest first; a settled payment is one
/// line with its `fee_msat`. `main` is the Main account.
pub async fn statement(
    State(state): State<AppState>,
    _auth: Auth,
    Path(id): Path<String>,
    Query(q): Query<StatementParams>,
) -> Result<Json<Value>, ApiError> {
    let app_id = if id == "main" {
        None
    } else {
        let id: i64 =
            id.parse().map_err(|_| ApiError::bad_request("id must be main or a number"))?;
        account(&state, id).await?;
        Some(id)
    };
    let s = wallet(&state)?
        .statement(
            app_id,
            &StatementQuery {
                from: q.from,
                until: q.until,
                limit: q.limit.unwrap_or(50),
                offset: q.offset.unwrap_or(0),
            },
        )
        .await?;
    Ok(Json(serde_json::to_value(s).unwrap_or_default()))
}

#[derive(Deserialize)]
pub struct NewAccount {
    name: String,
    lud16_username: Option<String>,
}

/// `POST /api/accounts {name, lud16_username?}` → `{account, pairing_uri, bip353?}`.
/// The connection URI is returned once (SPEC §10).
pub async fn create(
    State(state): State<AppState>,
    auth: Auth,
    Json(req): Json<NewAccount>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require_full()?;
    let now = unix_now();
    // A username becomes an address on the first domain (SPEC §12.1).
    let wanted = req
        .lud16_username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(|u| allod_core::apps::validate_username(&u.to_ascii_lowercase()))
        .transpose()?;
    let domain = match (&wanted, &state.domains) {
        (None, _) => None,
        (Some(_), None) => return Err(ApiError::bad_request("add a domain first")),
        (Some(u), Some(svc)) => {
            let d = svc
                .first_domain()
                .await
                .ok_or_else(|| ApiError::bad_request("add a domain first (Settings → Domains)"))?;
            if !svc.username_free(d.id, u).await {
                return Err(ApiError::bad_request(format!("{u}@{} is taken", d.name)));
            }
            Some((svc.clone(), d))
        }
    };
    let (app, uri) = apps(&state)?
        .create(
            NewApp { name: req.name, kind: Some("account".into()), ..Default::default() },
            None,
            now,
        )
        .await?;
    audit(&state, "app_created", json!({"app_id": app.id, "kind": "account"}), now).await;
    let mut bip353 = Value::Null;
    if let (Some(u), Some((svc, d))) = (wanted, domain) {
        match svc.add_address(d.id, &u, Some(app.id)).await {
            Ok(a) => {
                let txt = match (a.offer_id.as_deref(), state.wallet.get()) {
                    (Some(o), Some(w)) => w
                        .offers(Some(Some(app.id)))
                        .await
                        .ok()
                        .and_then(|l| l.into_iter().find(|x| x.offer_id == o))
                        .map(|x| format!("bitcoin:?lno={}", x.offer)),
                    _ => None,
                };
                bip353 = json!({
                    "address": format!("{u}@{}", d.name),
                    "name": format!("{}.{}.", allod_core::public_name::bip353_subname(&u), d.name),
                    "txt": txt,
                    "offer_id": a.offer_id,
                });
            }
            Err(e) => tracing::info!(error = %e, "no address for the new account"),
        }
    }
    // After the address above, so a new account's link already names it once verified.
    let uri = match uri {
        Some(u) => Some(crate::routes::apps::link_with_lud16(&state, &app, u).await),
        None => None,
    };
    let app = view(&state, app).await?;
    Ok((StatusCode::CREATED, Json(json!({"account": app, "pairing_uri": uri, "bip353": bip353}))))
}

#[derive(Deserialize)]
pub struct Amount {
    amount_msat: u64,
}

/// `POST /api/accounts/{id}/topup {amount_msat}`: internal transfer from Main.
pub async fn topup(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<Amount>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let a = account(&state, id).await?;
    let tx = wallet(&state)?
        .transfer(None, Some(id), req.amount_msat, format!("Top up {}", a.name))
        .await?;
    Ok(Json(serde_json::to_value(tx).unwrap_or_default()))
}

/// `POST /api/accounts/{id}/withdraw {amount_msat}`: internal transfer to Main.
pub async fn withdraw(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<Amount>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    let a = account(&state, id).await?;
    let tx = wallet(&state)?
        .transfer(Some(id), None, req.amount_msat, format!("Withdraw from {}", a.name))
        .await?;
    Ok(Json(serde_json::to_value(tx).unwrap_or_default()))
}

#[derive(Deserialize)]
pub struct CloseParams {
    #[serde(default)]
    sweep: bool,
}

/// `DELETE /api/accounts/{id}?sweep=true`: closes the account and revokes its
/// connections. Without `sweep` it must be empty. Sweeping a balance to Main needs a fresh NIP-98 signature over this exact
/// request (SPEC §11.1).
pub async fn close(
    State(state): State<AppState>,
    auth: Auth,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(q): Query<CloseParams>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    account(&state, id).await?;
    let w = wallet(&state)?;
    if q.sweep && w.app_balance(Some(id)).await? > 0 {
        let path = format!("/api/accounts/{id}?sweep=true");
        reauthenticate(&state, &auth, &headers, "DELETE", &path, b"")?;
    }
    let swept = w.close_account(id, q.sweep).await?;
    let svc = apps(&state)?;
    svc.notify_changed();
    if let Some(public_name) = &state.public_name {
        public_name.trigger();
    }
    audit(
        &state,
        "app_deleted",
        json!({"app_id": id, "kind": "account", "swept_msat": swept.as_ref().map(|t| t.amount_msat)}),
        unix_now(),
    )
    .await;
    let app = svc.get(id).await?;
    Ok(Json(json!({"account": view(&state, app).await?, "sweep": swept})))
}

/// The hex key of an npub, nprofile, hex key or NIP-05 address. A NIP-05 address on a
/// domain this node serves is read from its own names; any other is asked of its domain.
pub(crate) async fn resolve_identity(state: &AppState, input: &str) -> Result<String, ApiError> {
    use allod_core::nostr_identity::{fetch_nip05, names_lookup, parse, Identity};
    match parse(input).map_err(ApiError::bad_request)? {
        Identity::Key(k) => Ok(k),
        Identity::Nip05 { name, domain } => {
            if let Some(svc) = &state.domains {
                if let Ok(Some(body)) = svc.nip05_names(&domain, &name).await {
                    let body = serde_json::to_vec(&body).unwrap_or_default();
                    return names_lookup(&body, &name).ok_or_else(|| {
                        ApiError::bad_request(format!("{name}@{domain} is not a Nostr name"))
                    });
                }
            }
            let local = apps(state)?.local_icons();
            fetch_nip05(&name, &domain, local).await.map_err(ApiError::bad_request)
        }
    }
}

#[derive(Deserialize)]
pub struct IdentityQuery {
    q: String,
}

/// `GET /api/nostr/identity?q=` → `{pubkey, npub, profile}`: what an npub, nprofile or
/// NIP-05 address names, with its profile as the node's relays know it (`null`: none
/// found). The owner checks it before linking an account to it.
pub async fn identity(
    State(state): State<AppState>,
    _auth: Auth,
    Query(q): Query<IdentityQuery>,
) -> Result<Json<Value>, ApiError> {
    use nostr::prelude::{PublicKey, ToBech32};
    let pubkey = resolve_identity(&state, &q.q).await?;
    let npub = PublicKey::from_hex(&pubkey).ok().and_then(|k| k.to_bech32().ok());
    let profile = match crate::routes::contacts::contacts(&state) {
        Ok(c) => c.profiles(std::slice::from_ref(&pubkey), false).await.into_iter().next(),
        Err(_) => None,
    };
    Ok(Json(json!({"pubkey": pubkey, "npub": npub, "profile": profile})))
}

/// Keeps the profile picture of the identity `app` is linked to, asking the relays again.
/// Returns the account and, when the picture could not be kept, why. A profile the relays
/// do not answer for leaves the kept picture as it is.
pub async fn refresh_nostr_picture(
    state: &AppState,
    app: allod_core::App,
) -> Result<(allod_core::App, Option<String>), ApiError> {
    let Some(pubkey) = app.nostr_pubkey.clone() else { return Ok((app, None)) };
    let Ok(contacts) = crate::routes::contacts::contacts(state) else {
        return Ok((app, Some("profiles are not available yet".into())));
    };
    let Some(profile) =
        contacts.profiles(std::slice::from_ref(&pubkey), true).await.into_iter().next()
    else {
        return Ok((app, Some("no profile found on the relays".into())));
    };
    let svc = apps(state)?;
    match svc.set_nostr_picture(app.id, &pubkey, profile.picture.as_deref(), unix_now()).await {
        Ok(app) => Ok((app, None)),
        Err(allod_core::AppError::BadRequest(e)) => Ok((app, Some(e))),
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize)]
pub struct NostrLink {
    /// An npub, nprofile, hex key or NIP-05 address; `null` or empty unlinks.
    nostr: Option<String>,
}

/// `PUT /api/accounts/{id}/nostr {nostr}`: links the account to a Nostr identity, kept as
/// a hex key and never sent to apps, and keeps that profile's picture on the node (shown
/// when the account has none of its own). Linking the same identity again fetches its
/// picture again. Returns the account, plus `picture_error` when its picture could not
/// be kept.
pub async fn set_nostr(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(req): Json<NostrLink>,
) -> Result<Json<Value>, ApiError> {
    auth.require_full()?;
    account(&state, id).await?;
    let input = req.nostr.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let pubkey = match input {
        Some(i) => Some(resolve_identity(&state, i).await?),
        None => None,
    };
    let now = unix_now();
    let app = apps(&state)?.set_nostr(id, pubkey.as_deref(), now).await?;
    audit(&state, "account_nostr", json!({"app_id": id, "linked": pubkey.is_some()}), now).await;
    let (app, picture_error) = refresh_nostr_picture(&state, app).await?;
    let mut v = serde_json::to_value(view(&state, app).await?).unwrap_or_default();
    if let Some(e) = picture_error {
        v["picture_error"] = json!(e);
    }
    Ok(Json(v))
}

/// Fetches again the profile pictures of accounts linked to a Nostr identity, so a
/// changed profile picture shows (once a day, from the daemon).
pub async fn refresh_nostr_pictures(state: &AppState) {
    let Ok(svc) = apps(state) else { return };
    let accounts = match svc.nostr_linked_accounts().await {
        Ok(a) => a,
        Err(e) => return tracing::warn!(error = %e, "account pictures: cannot list accounts"),
    };
    for app in accounts {
        let id = app.id;
        match refresh_nostr_picture(state, app).await {
            Ok((_, Some(e))) => {
                tracing::info!(account = id, error = %e, "account picture not refreshed")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(account = id, error = ?e, "account picture not refreshed"),
        }
    }
}
