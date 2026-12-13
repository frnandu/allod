//! NWC connections ("apps"): scopes, budgets, visibility and wallet keys (SPEC §6.2,
//! §8.6, §9). Accounts (`kind = 'account'`, SPEC §10) share the table: an account row is
//! a wallet (balance, names, addresses, statement) that the owner funds and closes from
//! the UI. Every connection belongs to one wallet: `account_id` names its account,
//! `NULL` is Main. An account's `account_id` is its own id; an account made before
//! connections could share one keeps its own key as its first connection, one made
//! since has none (`wallet_pubkey IS NULL`) and only holds connections.

use std::sync::Arc;

use allod_keys::{KeyPair, NostrKeys};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use tokio::sync::watch;

use crate::wallet::budget::{self, Budget, Renewal};
use crate::wallet::outbox;

/// Stored permission scopes (SPEC §9.1).
pub const SCOPES: &[&str] = &[
    "pay_invoice",
    "get_balance",
    "get_info",
    "make_invoice",
    "lookup_invoice",
    "list_transactions",
    "sign_message",
    "notifications",
    "superuser",
];

/// NWC methods Allod answers today. Methods of later milestones stay out of info events
/// and `get_info` until they are implemented.
pub const IMPLEMENTED_METHODS: &[&str] = &[
    "get_info",
    "get_budget",
    "get_balance",
    "pay_invoice",
    "multi_pay_invoice",
    "pay",
    "make_invoice",
    "make_hold_invoice",
    "settle_hold_invoice",
    "cancel_hold_invoice",
    "receive",
    "make_offer",
    "lookup_invoice",
    "lookup_payment",
    "list_transactions",
    "sign_message",
    "create_connection",
    "register_push",
    "unregister_push",
];

/// Hard caps for durable NWC request/response history. Counts include both tables;
/// bytes are conservative stored-payload estimates, not database page sizes.
pub const NWC_REQUEST_ROWS_PER_APP: i64 = 10_000;
pub const NWC_REQUEST_BYTES_PER_APP: i64 = 4 * 1024 * 1024;
pub const NWC_REQUEST_ROWS_GLOBAL: i64 = 50_000;
pub const NWC_REQUEST_BYTES_GLOBAL: i64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestAdmission {
    Inserted(i64),
    Duplicate,
    Full,
}

/// NWC extensions advertised for an app's effective methods (SPEC §8.1).
pub fn extensions(methods: &[String], notifications: bool) -> Vec<&'static str> {
    let has = |m: &str| methods.iter().any(|x| x == m);
    let mut out = Vec::new();
    if notifications {
        out.push("02");
    }
    if has("make_hold_invoice") {
        out.push("03");
    }
    if has("list_transactions") {
        out.push("05");
    }
    out.push("06");
    // Client-initiated connections (NWC-08) are open to every app.
    out.push("08");
    if has("lookup_payment") {
        out.push("09");
    }
    if has("make_offer") && has("lookup_payment") {
        out.push("12");
    }
    if has("pay") || has("receive") {
        out.push("321");
    }
    out
}

/// Scopes of the connection made with an account on the Accounts page (SPEC §10).
pub const ACCOUNT_SCOPES: &[&str] = &[
    "pay_invoice",
    "get_balance",
    "get_info",
    "make_invoice",
    "lookup_invoice",
    "list_transactions",
    "notifications",
];

/// Metadata keys Allod sets itself: which account a connection credits (`account`) and what
/// kind of connection it is (`allod_kind`, which also decides whether it sees only its own
/// payments). Apps cannot set them, the owner API keeps them, and `get_info` leaves them out.
pub const RESERVED_METADATA_KEYS: &[&str] = &["account", "allod_kind", "lightning_addresses"];

/// Whether `m` sets one of [`RESERVED_METADATA_KEYS`].
pub fn has_reserved_metadata(m: &Value) -> bool {
    RESERVED_METADATA_KEYS.iter().any(|k| m.get(k).is_some())
}

/// Metadata the owner sends through the API to replace a connection's: it may not set the
/// reserved keys, and the connection keeps the ones it has. Replacing the metadata of an
/// Alby or ZEUS Pay connection must not drop `allod_kind`, or that service would start
/// reading Main's history.
pub fn owner_metadata(old: &Value, new: Value) -> Result<Value, AppError> {
    if has_reserved_metadata(&new) {
        return Err(AppError::BadRequest("metadata contains a reserved key".into()));
    }
    let mut new = new;
    let Some(o) = new.as_object_mut() else {
        return Err(AppError::BadRequest("metadata must be a JSON object".into()));
    };
    for k in RESERVED_METADATA_KEYS {
        if let Some(v) = old.get(*k) {
            o.insert((*k).to_string(), v.clone());
        }
    }
    Ok(new)
}

/// Lightning address usernames that cannot be taken (SPEC §12).
const RESERVED_USERNAMES: &[&str] = &[
    "admin",
    "administrator",
    "root",
    "allod",
    "api",
    "www",
    "mail",
    "support",
    "help",
    "info",
    "owner",
    "wallet",
    "main",
    "lnurlp",
    "well-known",
    "postmaster",
    "hostmaster",
    "abuse",
    "security",
    "noreply",
    "_",
];

/// Validates a Lightning address username (SPEC §12): `^[a-z0-9._-]{1,64}$`, not reserved.
pub fn validate_username(u: &str) -> Result<String, AppError> {
    let u = u.trim().to_ascii_lowercase();
    let ok = !u.is_empty()
        && u.len() <= 64
        && u.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
    if !ok {
        return Err(AppError::BadRequest(
            "username must be 1 to 64 characters of a-z, 0-9, '.', '_' or '-'".into(),
        ));
    }
    if RESERVED_USERNAMES.contains(&u.as_str()) {
        return Err(AppError::BadRequest(format!("the username {u} is reserved")));
    }
    Ok(u)
}

/// "the username sats is already used by Sara" (`owner` is an account name or "Main").
pub fn taken_message(username: &str, owner: &str) -> String {
    format!("the username {username} is already used by {owner}")
}

/// Methods granted by a scope (SPEC §9.1).
pub fn scope_methods(scope: &str) -> &'static [&'static str] {
    match scope {
        "pay_invoice" => &["pay_invoice", "multi_pay_invoice", "pay"],
        "get_balance" => &["get_balance"],
        "make_invoice" => &[
            "make_invoice",
            "make_hold_invoice",
            "settle_hold_invoice",
            "cancel_hold_invoice",
            "receive",
            "make_offer",
        ],
        "lookup_invoice" => &["lookup_invoice", "lookup_payment"],
        "list_transactions" => &["list_transactions"],
        "sign_message" => &["sign_message"],
        "superuser" => &["create_connection"],
        // Push endpoints carry the connection's notifications (NWC-XX, SPEC §8.9).
        "notifications" => &["register_push", "unregister_push"],
        _ => &[],
    }
}

/// The scope a method needs, `None` for always-granted methods.
pub fn method_scope(method: &str) -> Option<&'static str> {
    if matches!(method, "get_info" | "get_budget") {
        return None;
    }
    SCOPES.iter().copied().find(|s| scope_methods(s).contains(&method))
}

/// Effective methods of an app (SPEC §9.2), limited to what Allod implements.
pub fn effective_methods(scopes: &[String], bolt12: bool) -> Vec<String> {
    let mut out: Vec<String> = vec!["get_info".into(), "get_budget".into()];
    for s in scopes {
        for m in scope_methods(s) {
            if !bolt12 && *m == "make_offer" {
                continue;
            }
            if IMPLEMENTED_METHODS.contains(m) && !out.iter().any(|x| x == m) {
                out.push((*m).into());
            }
        }
    }
    out
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    BadRequest(String),
    #[error("not found")]
    NotFound,
    #[error("internal error: {0}")]
    Internal(String),
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}

impl From<crate::WalletError> for AppError {
    fn from(e: crate::WalletError) -> Self {
        match e {
            crate::WalletError::NotFound => AppError::NotFound,
            other => AppError::Internal(other.to_string()),
        }
    }
}

/// A connection or account.
#[derive(Debug, Clone, Serialize)]
pub struct App {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub app_pubkey: String,
    /// `None`: no key of its own (an account that only holds connections, or whose own
    /// key was revoked).
    pub wallet_pubkey: Option<String>,
    /// The account whose balance this connection uses; `None`: Main. An account's is
    /// its own id.
    pub account_id: Option<i64>,
    pub max_amount_msat: i64,
    pub budget_renewal: String,
    pub expires_at: Option<i64>,
    pub created_by_app_id: Option<i64>,
    pub lud16_username: Option<String>,
    pub metadata: Value,
    pub relay_urls: Option<Vec<String>>,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_used_at: Option<i64>,
    /// Set when an account was closed (SPEC §10); closed accounts answer no requests.
    pub closed_at: Option<i64>,
    /// NWC-08: the client's correlation value, repeated in the connection's info event.
    pub auth_state: Option<String>,
    /// NWC-08: the client's relays that still have to receive the info event.
    #[serde(skip)]
    pub auth_relays: Option<Vec<String>>,
    /// The methods the client asked for (NWC-08). `None`: all its permissions allow.
    pub methods: Option<Vec<String>>,
    /// The notification types the client asked for (NWC-08). `None`: all.
    pub notification_types: Option<Vec<String>>,
    /// The picture, a file Allod keeps (`/api/avatars/<sha256>.<ext>`); `None`: none.
    pub icon: Option<String>,
    /// The https URL the app named for its icon, when [`App::icon`] was fetched from
    /// there; `None` when the owner chose the picture.
    pub icon_from: Option<String>,
    /// For an account: the Nostr identity (hex key) the owner linked it to, from an npub,
    /// nprofile or NIP-05 address. Owner only: never sent to apps.
    pub nostr_pubkey: Option<String>,
    /// That identity's profile picture, kept like [`App::icon`]; shown when the account
    /// has no picture of its own.
    pub nostr_icon: Option<String>,
    /// The profile picture URL [`App::nostr_icon`] was fetched from.
    pub nostr_icon_from: Option<String>,
    pub scopes: Vec<String>,
}

impl App {
    pub fn is_expired(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|e| e <= now)
    }

    pub fn is_account(&self) -> bool {
        self.kind == "account"
    }

    /// Whether this connection spends from an account rather than Main.
    pub fn in_account(&self) -> bool {
        self.account_id.is_some()
    }

    /// Whether NWC requests can reach this row: it has a wallet key. An account made
    /// since accounts hold connections has none; nor has one whose own key was revoked.
    pub fn has_key(&self) -> bool {
        self.wallet_pubkey.is_some()
    }

    /// The transactions NWC shows this connection (SPEC §9.3): a connection inside an
    /// account sees the account's; the receive-only connections Allod makes for
    /// Lightning address services (Alby, ZEUS Pay) credit Main but see only their own
    /// invoices; any other connection sees Main's owner-made rows and its own.
    pub fn visibility(&self) -> Visibility {
        if let Some(account) = self.account_id {
            return Visibility::Account(account);
        }
        if matches!(
            self.metadata.get("allod_kind").and_then(Value::as_str),
            Some("alby" | "zeus_pay")
        ) {
            Visibility::Own
        } else {
            Visibility::Main
        }
    }

    /// The account a Lightning address service's connection makes invoices for (SPEC
    /// §12.6); `None`: its own wallet.
    pub fn credit_account(&self) -> Option<i64> {
        if self.created_by_app_id.is_some() {
            return None;
        }
        self.metadata.get("account").and_then(Value::as_i64)
    }

    /// Whether NWC requests from this app are answered at all.
    pub fn is_live(&self, now: i64) -> bool {
        self.closed_at.is_none() && !self.is_expired(now)
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }

    /// Whether the method is inside what the client asked for. A permission covers
    /// several methods (`pay_invoice` also pays offers), and NWC-08 forbids granting a
    /// method that was not requested. `get_info` and `get_budget` are always answered.
    pub fn permits_method(&self, method: &str) -> bool {
        matches!(method, "get_info" | "get_budget")
            || self.methods.as_ref().is_none_or(|m| m.iter().any(|x| x == method))
    }

    /// The methods this connection may call (SPEC §9.2).
    pub fn effective_methods(&self, bolt12: bool) -> Vec<String> {
        effective_methods(&self.scopes, bolt12)
            .into_iter()
            .filter(|m| self.permits_method(m))
            .collect()
    }

    /// The notification types this connection receives; empty without the permission.
    pub fn effective_notification_types(&self) -> Vec<&'static str> {
        if !self.has_scope("notifications") {
            return Vec::new();
        }
        outbox::TYPES
            .iter()
            .copied()
            .filter(|t| self.notification_types.as_ref().is_none_or(|n| n.iter().any(|x| x == t)))
            .collect()
    }
}

fn split_list(s: Option<String>) -> Option<Vec<String>> {
    s.map(|s| s.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect())
}

const APP_COLUMNS: &str = "id, name, description, kind, app_pubkey, wallet_pubkey, \
    account_id, max_amount_msat, budget_renewal, expires_at, \
    created_by_app_id, lud16_username, metadata, relay_urls, created_at, updated_at, \
    last_used_at, closed_at, auth_state, auth_relays, methods, notification_types, icon, icon_from, nostr_pubkey, nostr_icon, nostr_icon_from";

fn app_from_row(r: &AnyRow) -> Result<App, sqlx::Error> {
    let metadata: String = r.try_get("metadata")?;
    let relays: Option<String> = r.try_get("relay_urls")?;
    Ok(App {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        description: r.try_get("description")?,
        kind: r.try_get("kind")?,
        app_pubkey: r.try_get("app_pubkey")?,
        wallet_pubkey: r.try_get("wallet_pubkey")?,
        account_id: r.try_get("account_id")?,
        max_amount_msat: r.try_get("max_amount_msat")?,
        budget_renewal: r.try_get("budget_renewal")?,
        expires_at: r.try_get("expires_at")?,
        created_by_app_id: r.try_get("created_by_app_id")?,
        lud16_username: r.try_get("lud16_username")?,
        metadata: serde_json::from_str(&metadata).unwrap_or(Value::Object(Default::default())),
        relay_urls: relays.and_then(|s| serde_json::from_str(&s).ok()),
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
        last_used_at: r.try_get("last_used_at")?,
        closed_at: r.try_get("closed_at")?,
        auth_state: r.try_get("auth_state")?,
        auth_relays: split_list(r.try_get("auth_relays")?).filter(|r| !r.is_empty()),
        methods: split_list(r.try_get("methods")?),
        notification_types: split_list(r.try_get("notification_types")?),
        icon: r.try_get("icon")?,
        icon_from: r.try_get("icon_from")?,
        nostr_pubkey: r.try_get("nostr_pubkey")?,
        nostr_icon: r.try_get("nostr_icon")?,
        nostr_icon_from: r.try_get("nostr_icon_from")?,
        scopes: Vec::new(),
    })
}

/// A new, empty account made together with the connection that uses it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewAccountRef {
    pub name: String,
}

/// Request to create a connection.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewApp {
    pub name: String,
    /// `connection` (default) or `account`: an account whose own key is its first
    /// connection (the Accounts page, SPEC §10; owner only).
    pub kind: Option<String>,
    #[serde(default)]
    pub description: String,
    /// Client pubkey (hex). `None`: Allod generates the client key pair and returns
    /// the pairing URI once.
    pub pubkey: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub max_amount_msat: Option<i64>,
    pub budget_renewal: Option<String>,
    pub expires_at: Option<i64>,
    /// The open account the connection spends from and is credited to; `None`: Main.
    pub account_id: Option<i64>,
    /// Instead of `account_id`: a new, empty account for the connection.
    pub new_account: Option<NewAccountRef>,
    pub metadata: Option<Value>,
    pub relay_urls: Option<Vec<String>>,
    /// Lightning address username (SPEC §12).
    pub lud16_username: Option<String>,
    /// NWC-08 fields, set by [`authorization`] only (never read from a request body).
    #[serde(skip)]
    pub auth_state: Option<String>,
    #[serde(skip)]
    pub auth_relays: Option<Vec<String>>,
    #[serde(skip)]
    pub methods: Option<Vec<String>>,
    #[serde(skip)]
    pub notification_types: Option<Vec<String>>,
    /// The app's own icon (NWC-08 requests and `create_connection` only): an https URL
    /// Allod fetches once, with [`fetch_image`]'s limits, and keeps as a file.
    #[serde(skip)]
    pub icon: Option<String>,
}

/// A picture URL as Allod accepts it to fetch from: https (http only where local
/// addresses are allowed: tests, regtest), at most 2,048 bytes, no credentials, and a
/// public host. The address it resolves to is checked again when connecting.
pub fn app_icon(url: Option<&str>, allow_local: bool) -> Option<String> {
    let url = url?.trim();
    if url.len() > 2048 {
        return None;
    }
    allod_lnurl::check_egress_url(url, "https", Some("http"), allow_local).ok().map(String::from)
}

/// Resolves a picture's host when connecting and keeps only public addresses, so a name
/// cannot point the fetch at the node's own network, also not by rebinding its DNS.
struct PublicOnly {
    allow_local: bool,
}

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        let allow_local = self.allow_local;
        Box::pin(async move {
            let addrs = allod_lnurl::resolve_egress_addrs(&host, 0, allow_local).await?;
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Fetches a picture an app named (or the owner linked) once, so the browser never loads
/// it from that site: the site would learn the owner's address each time a list is shown
/// and could change the picture after approval. Public hosts only (also after up to two
/// redirects), no proxy (it would resolve names itself), 5 s, at most
/// [`AVATAR_MAX_BYTES`], and only a PNG, JPEG, WebP or GIF image. Returns its content type
/// and bytes.
pub async fn fetch_image(url: &str, allow_local: bool) -> Result<(&'static str, Vec<u8>), String> {
    let url = app_icon(Some(url), allow_local).ok_or("not a public https:// URL")?;
    let mut resp = public_client(allow_local, 2)?
        .get(&url)
        .header(reqwest::header::ACCEPT, "image/png, image/jpeg, image/webp, image/gif")
        .send()
        .await
        .map_err(|e| format!("could not be loaded: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("could not be loaded: HTTP {}", resp.status().as_u16()));
    }
    let too_big = || format!("larger than {} KiB", AVATAR_MAX_BYTES / 1024);
    if resp.content_length().is_some_and(|n| n > AVATAR_MAX_BYTES as u64) {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("could not be loaded: {e}"))? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > AVATAR_MAX_BYTES {
            return Err(too_big());
        }
    }
    let (_, content_type) = sniff_image(&bytes).ok_or("not a PNG, JPEG, WebP or GIF image")?;
    Ok((content_type, bytes))
}

/// An HTTP client for URLs the owner or an app named: public hosts only (checked when
/// connecting and after each redirect), no proxy, 5 s. Follows at most `redirects`.
pub(crate) fn public_client(
    allow_local: bool,
    redirects: usize,
) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= redirects {
                return attempt.error("too many redirects");
            }
            match app_icon(Some(attempt.url().as_str()), allow_local) {
                Some(_) => attempt.follow(),
                None => attempt.error("redirect to a URL that is not public https"),
            }
        }))
        .no_proxy()
        .dns_resolver(Arc::new(PublicOnly { allow_local }))
        .build()
        .map_err(|e| e.to_string())
}

/// Where Allod serves a picture the owner uploaded: `/api/avatars/<sha256>.<ext>`.
pub const AVATAR_PATH: &str = "/api/avatars/";

/// The largest picture the owner can upload. The web UI scales one down to 256 px first.
pub const AVATAR_MAX_BYTES: usize = 512 * 1024;

/// The file extension and content type of a PNG, JPEG, WebP or GIF image, judged by its
/// first bytes; `None` for anything else (SVG included: it can carry scripts).
pub fn sniff_image(b: &[u8]) -> Option<(&'static str, &'static str)> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(("jpg", "image/jpeg"))
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else {
        None
    }
}

/// The file name of an uploaded picture (`<sha256>.<ext>`) and its content type, from its
/// served path or the name alone; `None` for anything else, so no other file is reached.
pub fn avatar_file(name_or_url: &str) -> Option<(&str, &'static str)> {
    let name = name_or_url.strip_prefix(AVATAR_PATH).unwrap_or(name_or_url);
    let (hash, ext) = name.split_once('.')?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let content_type = match ext {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    Some((name, content_type))
}

/// A client's request for a connection to its own key (NWC-08), with the owner's choice
/// of optional methods.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AuthorizeRequest {
    pub pubkey: String,
    pub state: String,
    pub name: Option<String>,
    pub expires_at: Option<i64>,
    /// Millisatoshis per `renewal_period`.
    pub max_amount: Option<i64>,
    pub renewal_period: Option<String>,
    #[serde(default)]
    pub request_methods: Vec<String>,
    #[serde(default)]
    pub optional_request_methods: Vec<String>,
    /// The optional methods the owner left ticked. `None`: all that can be granted.
    pub granted_optional_methods: Option<Vec<String>>,
    #[serde(default)]
    pub notification_types: Vec<String>,
    /// The client asks for a balance of its own: the connection gets a new, empty
    /// account. Ignored when `account_id` is set.
    #[serde(default)]
    pub isolated: bool,
    /// The owner's choice: the account the connection uses (`None`: Main, unless
    /// `isolated`).
    pub account_id: Option<i64>,
    /// Name of the new account when `isolated` (default: the connection's name).
    pub account_name: Option<String>,
    pub metadata: Option<Value>,
    /// The app's icon (`icon` of the request), shown next to the connection.
    pub icon: Option<String>,
    /// Nostr flow: the client's relays, which receive the info event.
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Whether a connection made on a client's request can get this method. One inside an
/// account cannot sign with the node key, which is not the account's.
pub fn grantable_method(method: &str, in_account: bool, bolt12: bool) -> bool {
    IMPLEMENTED_METHODS.contains(&method)
        // Delegating access is the owner's own decision, made in Allod.
        && method != "create_connection"
        && (bolt12 || method != "make_offer")
        && !(in_account && method == "sign_message")
}

/// NWC-08: the client's `state` (at least 128 bits, lowercase hex) and the relays its
/// info event goes to. Shared by the web confirmation page and `create_connection`.
pub fn validate_auth_request(state: &str, relays: &[String]) -> Result<(), AppError> {
    let bad = |m: &str| AppError::BadRequest(m.into());
    if !(32..=128).contains(&state.len())
        || !state.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(bad("state must be 32 to 128 lowercase hex characters"));
    }
    if relays.len() > 10 {
        return Err(bad("at most 10 relays"));
    }
    if !relays.is_empty() {
        validate_relays(relays)?;
        if relays.iter().any(|r| r.contains(',') || r.len() > 300) {
            return Err(bad("invalid relay URL"));
        }
    }
    Ok(())
}

/// Turns an NWC-08 request into the connection to create. Every required method is
/// granted or the request is refused; nothing the client did not ask for is granted.
pub fn authorization(req: &AuthorizeRequest, bolt12: bool) -> Result<NewApp, AppError> {
    let bad = |m: String| AppError::BadRequest(m);
    if req.metadata.as_ref().is_some_and(has_reserved_metadata) {
        return Err(bad("metadata contains a reserved key".into()));
    }
    let pubkey = validate_hex_pubkey(&req.pubkey)?;
    let state = req.state.as_str();
    validate_auth_request(state, &req.relays)?;
    let in_account = req.isolated || req.account_id.is_some();
    let mut methods: Vec<String> = Vec::new();
    for m in &req.request_methods {
        if !grantable_method(m, in_account, bolt12) {
            return Err(bad(format!("{m} cannot be granted, so this request cannot be approved")));
        }
        if !methods.contains(m) {
            methods.push(m.clone());
        }
    }
    if let Some(granted) = &req.granted_optional_methods {
        if let Some(m) = granted.iter().find(|m| !req.optional_request_methods.contains(m)) {
            return Err(bad(format!("{m} is not among the optional methods of this request")));
        }
    }
    let optional = req.granted_optional_methods.as_ref().unwrap_or(&req.optional_request_methods);
    for m in optional {
        if grantable_method(m, in_account, bolt12) && !methods.contains(m) {
            methods.push(m.clone());
        }
    }
    let mut scopes: Vec<String> = Vec::new();
    for m in &methods {
        let scope = if m == "get_info" { Some("get_info") } else { method_scope(m) };
        if let Some(s) = scope {
            if !scopes.iter().any(|x| x == s) {
                scopes.push(s.into());
            }
        }
    }
    // Fewer types than requested is allowed: unknown ones are left out.
    let mut types: Vec<String> = Vec::new();
    for t in &req.notification_types {
        if outbox::TYPES.contains(&t.as_str()) && !types.contains(t) {
            types.push(t.clone());
        }
    }
    if !types.is_empty() && !scopes.iter().any(|s| s == "notifications") {
        scopes.push("notifications".into());
    }
    if req.max_amount.is_some_and(|m| m <= 0) {
        return Err(bad("max_amount must be a positive number of millisatoshis".into()));
    }
    if req.renewal_period.is_some() && req.max_amount.is_none() {
        return Err(bad("renewal_period needs max_amount".into()));
    }
    let renewal = req.renewal_period.as_deref().unwrap_or("never");
    if Renewal::parse(renewal).is_none() {
        return Err(bad("renewal_period must be never, daily, weekly, monthly or yearly".into()));
    }
    let name: String =
        req.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("App").into();
    let name: String = name.chars().take(100).collect();
    let new_account = (req.account_id.is_none() && req.isolated).then(|| NewAccountRef {
        name: req
            .account_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(&name)
            .into(),
    });
    Ok(NewApp {
        name,
        pubkey: Some(pubkey),
        scopes,
        max_amount_msat: req.max_amount,
        budget_renewal: Some(renewal.into()),
        expires_at: req.expires_at,
        account_id: req.account_id,
        new_account,
        metadata: req.metadata.clone().filter(|m| !m.is_null()),
        auth_state: Some(state.into()),
        auth_relays: Some(req.relays.clone()).filter(|r| !r.is_empty()),
        methods: Some(methods),
        notification_types: Some(types),
        icon: req.icon.clone(),
        ..Default::default()
    })
}

/// Changes to a connection. Absent fields stay as they are.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AppPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub scopes: Option<Vec<String>>,
    pub max_amount_msat: Option<i64>,
    pub budget_renewal: Option<String>,
    /// `Some(None)` clears the expiry.
    #[serde(default, with = "double_option")]
    pub expires_at: Option<Option<i64>>,
    pub metadata: Option<Value>,
    #[serde(default, with = "double_option")]
    pub relay_urls: Option<Option<Vec<String>>>,
    /// An https URL, or the icon it has now; `Some(None)` (or `""`) removes it. Uploaded
    /// pictures are set with [`AppService::set_avatar`].
    #[serde(default, with = "double_option")]
    pub icon: Option<Option<String>>,
}

mod double_option {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Option::<T>::deserialize(d).map(Some)
    }
}

/// A connection with its budget usage and, inside an account, the account's name and
/// balance.
#[derive(Debug, Clone, Serialize)]
pub struct AppView {
    #[serde(flatten)]
    pub app: App,
    pub budget: Option<Budget>,
    pub balance_msat: Option<i64>,
    /// The name of the account the connection uses; `None`: Main.
    pub account_name: Option<String>,
    /// For an account made by a connection (`create_connection`): that connection's
    /// name, so the Accounts page can group what each app made.
    pub created_by_name: Option<String>,
}

/// One logged NWC request (method and outcome only, SPEC §6.2).
#[derive(Debug, Clone, Serialize)]
pub struct RequestLog {
    pub id: i64,
    pub method: Option<String>,
    pub state: String,
    pub created_at: i64,
}

fn validate_hex_pubkey(pk: &str) -> Result<String, AppError> {
    let pk = pk.trim().to_ascii_lowercase();
    if pk.len() == 64 && pk.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(pk)
    } else {
        Err(AppError::BadRequest("pubkey must be a 32-byte hex Nostr public key".into()))
    }
}

fn validate_scopes(scopes: &[String], in_account: bool) -> Result<Vec<String>, AppError> {
    let mut out: Vec<String> = Vec::new();
    for s in scopes {
        if !SCOPES.contains(&s.as_str()) {
            return Err(AppError::BadRequest(format!("unknown scope: {s}")));
        }
        if in_account && s == "sign_message" {
            return Err(AppError::BadRequest(
                "sign_message cannot be granted to a connection inside an account: the node key is not the account's".into(),
            ));
        }
        if !out.contains(s) {
            out.push(s.clone());
        }
    }
    Ok(out)
}

fn validate_relays(relays: &[String]) -> Result<(), AppError> {
    if relays.is_empty() {
        return Err(AppError::BadRequest("relay_urls must not be empty".into()));
    }
    for r in relays {
        if !(r.starts_with("wss://") || r.starts_with("ws://")) {
            return Err(AppError::BadRequest(format!("invalid relay URL: {r}")));
        }
    }
    Ok(())
}

fn metadata_text(m: &Value) -> Result<String, AppError> {
    let s = m.to_string();
    if !m.is_object() {
        return Err(AppError::BadRequest("metadata must be a JSON object".into()));
    }
    if s.len() > 4096 {
        return Err(AppError::BadRequest("metadata is limited to 4096 bytes".into()));
    }
    Ok(s)
}

/// Connections, their permissions and wallet keys.
/// One Nostr relay of the NWC wallet service, as that service last saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RelayState {
    pub url: String,
    pub connected: bool,
    /// nostr-sdk's status in lower case: `connected`, `connecting`, `disconnected`, ….
    pub status: String,
    /// Unix seconds of the current connection, while connected.
    pub connected_at: Option<u64>,
}

/// The NWC service's relays and when it last looked at them.
#[derive(Debug, Clone, Serialize)]
pub struct RelayStates {
    pub updated_at: u64,
    pub relays: Vec<RelayState>,
}

pub struct AppService {
    pool: AnyPool,
    keys: Arc<NostrKeys>,
    relays: Vec<String>,
    /// Relays as clients reach them, written into connection links.
    client_relays: Vec<String>,
    /// Bumped on every change, so the NWC service resubscribes and republishes.
    changed: watch::Sender<u64>,
    /// Written by the NWC service (`allod-nwc`), read by the API for the node page.
    relay_states: std::sync::Mutex<Option<RelayStates>>,
    /// `{data_dir}/avatars`: the pictures of connections and accounts. Unset: none are
    /// kept.
    avatar_dir: std::sync::OnceLock<std::path::PathBuf>,
    /// Pictures may come from local addresses and http (tests, regtest).
    local_icons: std::sync::atomic::AtomicBool,
}

impl AppService {
    /// `client_relays`: the same relays as clients reach them (empty: same as `relays`).
    pub fn new(
        pool: AnyPool,
        keys: Arc<NostrKeys>,
        relays: Vec<String>,
        client_relays: Vec<String>,
    ) -> Arc<Self> {
        let (changed, _) = watch::channel(0);
        let client_relays = if client_relays.is_empty() { relays.clone() } else { client_relays };
        Arc::new(AppService {
            pool,
            keys,
            relays,
            client_relays,
            changed,
            relay_states: std::sync::Mutex::new(None),
            avatar_dir: std::sync::OnceLock::new(),
            local_icons: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Lets pictures come from local addresses over http (tests and regtest only).
    pub fn allow_local_icons(&self, allow: bool) {
        self.local_icons.store(allow, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether pictures and NIP-05 names may come from local addresses over http.
    pub fn local_icons(&self) -> bool {
        self.local_icons.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// A picture at a URL, fetched with [`fetch_image`]'s limits, for the owner to see
    /// before approving a request: the browser does not load it from that site.
    pub async fn preview_icon(&self, url: &str) -> Result<(&'static str, Vec<u8>), AppError> {
        fetch_image(url, self.local_icons())
            .await
            .map_err(|e| AppError::BadRequest(format!("the picture {e}")))
    }

    /// Keeps a picture as `{data_dir}/avatars/<sha256>.<ext>` and returns its served path.
    async fn store_avatar(&self, image: &[u8]) -> Result<String, AppError> {
        use sha2::{Digest, Sha256};
        let dir = self
            .avatar_dir
            .get()
            .ok_or_else(|| AppError::BadRequest("pictures cannot be stored here".into()))?;
        if image.len() > AVATAR_MAX_BYTES {
            return Err(AppError::BadRequest(format!(
                "the picture is larger than {} KiB",
                AVATAR_MAX_BYTES / 1024
            )));
        }
        let (ext, _) = sniff_image(image).ok_or_else(|| {
            AppError::BadRequest("the picture must be a PNG, JPEG, WebP or GIF image".into())
        })?;
        let name = format!("{}.{ext}", hex::encode(Sha256::digest(image)));
        let io = |e: std::io::Error| AppError::Internal(format!("picture not stored: {e}"));
        tokio::fs::create_dir_all(dir).await.map_err(io)?;
        let path = dir.join(&name);
        if tokio::fs::metadata(&path).await.is_err() {
            // Written whole, then renamed: a reader never sees half a picture.
            let tmp = dir.join(format!(".{name}.tmp"));
            tokio::fs::write(&tmp, image).await.map_err(io)?;
            tokio::fs::rename(&tmp, &path).await.map_err(io)?;
        }
        Ok(format!("{AVATAR_PATH}{name}"))
    }

    /// Fetches a picture from a URL and keeps it; returns its served path.
    async fn import_icon(&self, url: &str) -> Result<String, AppError> {
        let (_, bytes) = self.preview_icon(url).await?;
        self.store_avatar(&bytes).await
    }

    /// Sets the picture of a connection or account; the one it replaces is deleted when
    /// nothing else shows it.
    async fn set_icon(
        &self,
        app: &App,
        icon: Option<String>,
        from: Option<String>,
        now: i64,
    ) -> Result<(), AppError> {
        sqlx::query("UPDATE apps SET icon = $1, icon_from = $2, updated_at = $3 WHERE id = $4")
            .bind(&icon)
            .bind(&from)
            .bind(now)
            .bind(app.id)
            .execute(&self.pool)
            .await?;
        if icon != app.icon {
            self.forget_avatar(app.icon.as_deref()).await;
        }
        Ok(())
    }

    /// Where uploaded pictures are kept (`{data_dir}/avatars`); set once at startup.
    pub fn set_avatar_dir(&self, dir: std::path::PathBuf) {
        let _ = self.avatar_dir.set(dir);
    }

    /// Stores a picture the owner uploaded for a connection or account and makes it its
    /// picture. The file is named by its hash, so the same picture is kept once.
    pub async fn set_avatar(&self, id: i64, image: &[u8], now: i64) -> Result<App, AppError> {
        let app = self.get(id).await?;
        if app.closed_at.is_some() {
            return Err(AppError::BadRequest("this connection or account is closed".into()));
        }
        let url = self.store_avatar(image).await?;
        self.set_icon(&app, Some(url), None, now).await?;
        self.get(id).await
    }

    /// An uploaded picture by its file name: content type and bytes, `None` when there is
    /// no such picture.
    pub async fn avatar(&self, name: &str) -> Option<(&'static str, Vec<u8>)> {
        let (name, content_type) = avatar_file(name)?;
        let bytes = tokio::fs::read(self.avatar_dir.get()?.join(name)).await.ok()?;
        Some((content_type, bytes))
    }

    /// Deletes an uploaded picture that was the icon of a connection or account and no
    /// longer is the icon of any.
    async fn forget_avatar(&self, old_icon: Option<&str>) {
        let (Some(old), Some(dir)) = (old_icon, self.avatar_dir.get()) else { return };
        let Some((name, _)) = avatar_file(old) else { return };
        if !old.starts_with(AVATAR_PATH) {
            return;
        }
        let used: Result<i64, _> =
            sqlx::query_scalar("SELECT COUNT(*) FROM apps WHERE icon = $1 OR nostr_icon = $1")
                .bind(old)
                .fetch_one(&self.pool)
                .await;
        if used.is_ok_and(|n| n == 0) {
            if let Err(e) = tokio::fs::remove_file(dir.join(name)).await {
                tracing::debug!(error = %e, "unused picture not deleted");
            }
        }
    }

    /// Links an account to a Nostr identity (hex key; `None` unlinks). A different key
    /// drops the picture kept from the old one; the caller then keeps the new profile's
    /// with [`AppService::set_nostr_picture`].
    pub async fn set_nostr(
        &self,
        id: i64,
        pubkey: Option<&str>,
        now: i64,
    ) -> Result<App, AppError> {
        let app = self.get(id).await?;
        if !app.is_account() {
            return Err(AppError::BadRequest(
                "only an account can be linked to a Nostr profile".into(),
            ));
        }
        if app.closed_at.is_some() {
            return Err(AppError::BadRequest("this account is closed".into()));
        }
        let pubkey = pubkey.map(validate_hex_pubkey).transpose()?;
        if pubkey == app.nostr_pubkey {
            return Ok(app);
        }
        sqlx::query(
            "UPDATE apps SET nostr_pubkey = $1, nostr_icon = NULL, nostr_icon_from = NULL, \
             updated_at = $2 WHERE id = $3",
        )
        .bind(&pubkey)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        self.forget_avatar(app.nostr_icon.as_deref()).await;
        self.get(id).await
    }

    /// Keeps `picture`, the profile picture of the identity `pubkey`, as the account's
    /// Nostr picture: fetched once (like an app's icon) unless it is the one already kept,
    /// so the browser never loads it from that site. `None` drops it. Does nothing when the
    /// account was linked to another identity meanwhile. Returns the account.
    pub async fn set_nostr_picture(
        &self,
        id: i64,
        pubkey: &str,
        picture: Option<&str>,
        now: i64,
    ) -> Result<App, AppError> {
        let app = self.get(id).await?;
        if app.nostr_pubkey.as_deref() != Some(pubkey) {
            return Ok(app);
        }
        let picture = picture.map(str::trim).filter(|p| !p.is_empty());
        if picture.is_some()
            && picture == app.nostr_icon_from.as_deref()
            && app.nostr_icon.is_some()
        {
            return Ok(app);
        }
        let icon = match picture {
            Some(url) => Some(self.import_icon(url).await?),
            None => None,
        };
        let done = sqlx::query(
            "UPDATE apps SET nostr_icon = $1, nostr_icon_from = $2, updated_at = $3 \
             WHERE id = $4 AND nostr_pubkey = $5",
        )
        .bind(&icon)
        .bind(picture)
        .bind(now)
        .bind(id)
        .bind(pubkey)
        .execute(&self.pool)
        .await?;
        if done.rows_affected() == 0 {
            // Linked to someone else while the picture loaded: it is not theirs.
            self.forget_avatar(icon.as_deref()).await;
        } else if icon != app.nostr_icon {
            self.forget_avatar(app.nostr_icon.as_deref()).await;
        }
        self.get(id).await
    }

    /// Open accounts linked to a Nostr identity, for refreshing their kept pictures.
    pub async fn nostr_linked_accounts(&self) -> Result<Vec<App>, AppError> {
        self.query_list("kind = 'account' AND closed_at IS NULL AND nostr_pubkey IS NOT NULL").await
    }

    /// Records the NWC service's relay connections (it calls this every few seconds).
    pub fn set_relay_states(&self, relays: Vec<RelayState>, now: u64) {
        *self.relay_states.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(RelayStates { updated_at: now, relays });
    }

    /// The NWC service's relay connections; `None` before it first reported them.
    pub fn relay_states(&self) -> Option<RelayStates> {
        self.relay_states.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn relays(&self) -> &[String] {
        &self.relays
    }

    /// Notified when connections change.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn bump(&self) {
        self.changed.send_modify(|v| *v += 1);
    }

    /// Tells the NWC service that apps changed (e.g. an account was closed).
    pub fn notify_changed(&self) {
        self.bump();
    }

    /// The wallet key of a connection (`m/1237'/1'/{id}'`).
    pub fn wallet_key(&self, app_id: i64) -> Result<KeyPair, AppError> {
        self.keys.app_wallet_key(app_id as u64).map_err(|e| AppError::Internal(e.to_string()))
    }

    /// The key that signs NIP-57 zap receipts (`m/1237'/2'/0'`, SPEC §12).
    pub fn zap_key(&self) -> Result<KeyPair, AppError> {
        self.keys.zap_key().map_err(|e| AppError::Internal(e.to_string()))
    }

    /// The key Allod signs in to gateway providers with (LNVPS, SPEC §12.8).
    pub fn gateway_account_key(&self) -> Result<KeyPair, AppError> {
        self.keys.gateway_account_key().map_err(|e| AppError::Internal(e.to_string()))
    }

    /// Relays an app listens on.
    pub fn app_relays(&self, app: &App) -> Vec<String> {
        app.relay_urls.clone().unwrap_or_else(|| self.relays.clone())
    }

    /// The same relays as a client reaches them (written into links and `relay` tags).
    pub fn client_relays(&self, app: &App) -> Vec<String> {
        app.relay_urls.clone().unwrap_or_else(|| self.client_relays.clone())
    }

    /// The client's relays got the info event (NWC-08): nothing left to deliver.
    pub async fn clear_auth_relays(&self, id: i64) -> Result<(), AppError> {
        sqlx::query("UPDATE apps SET auth_relays = NULL WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// `nostr+walletconnect://` URI with the client secret (SPEC §8.6).
    pub fn pairing_uri(&self, app: &App, secret_hex: &str) -> String {
        let mut uri =
            format!("nostr+walletconnect://{}?", app.wallet_pubkey.as_deref().unwrap_or_default());
        let relays = app.relay_urls.clone().unwrap_or_else(|| self.client_relays.clone());
        for r in relays {
            uri.push_str("relay=");
            uri.push_str(&url_encode(&r));
            uri.push('&');
        }
        uri.push_str("secret=");
        uri.push_str(secret_hex);
        uri
    }

    /// The addresses a connection's wallet can be paid at (`get_info` metadata): its
    /// account's own, else Main's. `None` for a connection that may
    /// not receive, so a pay-only app does not learn the owner's names; an empty list says
    /// there are none (the app then forgets the ones it knew).
    pub async fn lightning_addresses(
        &self,
        app: &App,
        bolt12: bool,
    ) -> Option<Vec<crate::domains::LiveAddress>> {
        let methods = app.effective_methods(bolt12);
        if !methods.iter().any(|m| m == "make_invoice" || m == "make_offer") {
            return None;
        }
        Some(crate::domains::live_addresses(&self.pool, app.account_id).await)
    }

    /// Adds the wallet's Lightning address to a pairing URI (`lud16`, NIP-47), so the
    /// client can show it and receive to it.
    pub fn with_lud16(uri: &str, lud16: Option<&str>) -> String {
        match lud16 {
            Some(a) if !a.is_empty() => format!("{uri}&lud16={}", url_encode(a)),
            _ => uri.to_string(),
        }
    }

    async fn load_scopes(&self, app: &mut App) -> Result<(), AppError> {
        app.scopes = sqlx::query("SELECT scope FROM app_permissions WHERE app_id = $1 ORDER BY id")
            .bind(app.id)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| r.get::<String, _>(0))
            .collect();
        Ok(())
    }

    pub async fn get(&self, id: i64) -> Result<App, AppError> {
        let row = sqlx::query(&format!("SELECT {APP_COLUMNS} FROM apps WHERE id = $1"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        let mut app = app_from_row(&row)?;
        self.load_scopes(&mut app).await?;
        Ok(app)
    }

    /// The connection a NWC request comes from (by the client pubkey).
    pub async fn by_app_pubkey(&self, pubkey: &str) -> Result<Option<App>, AppError> {
        let Some(row) = sqlx::query(&format!(
            "SELECT {APP_COLUMNS} FROM apps WHERE app_pubkey = $1 AND closed_at IS NULL"
        ))
        .bind(pubkey)
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let mut app = app_from_row(&row)?;
        self.load_scopes(&mut app).await?;
        Ok(Some(app))
    }

    /// Every connection that is not revoked, newest first: on Main or in an account,
    /// including an account's own key.
    pub async fn list(&self) -> Result<Vec<App>, AppError> {
        self.query_list("closed_at IS NULL AND wallet_pubkey IS NOT NULL").await
    }

    /// The live connections of an account, newest first (its own key included).
    pub async fn account_connections(&self, account_id: i64) -> Result<Vec<App>, AppError> {
        let rows = sqlx::query(&format!(
            "SELECT {APP_COLUMNS} FROM apps WHERE account_id = $1 AND closed_at IS NULL \
             AND wallet_pubkey IS NOT NULL ORDER BY id DESC"
        ))
        .bind(account_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut app = app_from_row(r)?;
            self.load_scopes(&mut app).await?;
            out.push(app);
        }
        Ok(out)
    }

    /// Every app that answers NWC requests: open connections with a key.
    pub async fn list_nwc(&self) -> Result<Vec<App>, AppError> {
        self.query_list("closed_at IS NULL AND wallet_pubkey IS NOT NULL").await
    }

    /// Accounts, oldest first. Closed accounts are included only while they still hold
    /// funds (a payment to one of their old invoices can arrive after closing), so the
    /// owner can withdraw them.
    pub async fn list_accounts(&self) -> Result<Vec<App>, AppError> {
        self.query_list(
            "kind = 'account' AND (closed_at IS NULL OR id IN (\
               SELECT a.app_id FROM ledger_accounts a JOIN ledger_balances b ON b.account_id = a.id \
               WHERE a.app_id IS NOT NULL AND b.balance_msat <> 0))",
        )
        .await
        .map(|mut v| {
            v.reverse();
            v
        })
    }

    async fn query_list(&self, filter: &str) -> Result<Vec<App>, AppError> {
        let rows =
            sqlx::query(&format!("SELECT {APP_COLUMNS} FROM apps WHERE {filter} ORDER BY id DESC"))
                .fetch_all(&self.pool)
                .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let mut app = app_from_row(r)?;
            self.load_scopes(&mut app).await?;
            out.push(app);
        }
        Ok(out)
    }

    /// A connection with its budget usage and balance.
    pub async fn view(&self, app: App, wallet: &crate::Wallet) -> Result<AppView, AppError> {
        let budget = wallet.budget(app.id).await?;
        let balance_msat =
            if app.in_account() { Some(wallet.app_balance(Some(app.id)).await?) } else { None };
        let account_name = match app.account_id {
            Some(id) if id == app.id => Some(app.name.clone()),
            Some(id) => self.name_of(id).await?,
            None => None,
        };
        let created_by_name = match app.created_by_app_id {
            Some(id) if app.is_account() => self.name_of(id).await?,
            _ => None,
        };
        Ok(AppView { app, budget, balance_msat, account_name, created_by_name })
    }

    async fn name_of(&self, id: i64) -> Result<Option<String>, AppError> {
        Ok(sqlx::query_scalar("SELECT name FROM apps WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?)
    }

    /// The open account `id`, or a bad request naming what it is instead.
    async fn open_account(conn: &mut sqlx::AnyConnection, id: i64) -> Result<(), AppError> {
        let row: Option<(String, Option<i64>)> =
            sqlx::query_as("SELECT kind, closed_at FROM apps WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut *conn)
                .await?;
        match row {
            Some((kind, None)) if kind == "account" => Ok(()),
            Some((kind, Some(_))) if kind == "account" => {
                Err(AppError::BadRequest("this account is closed".into()))
            }
            _ => Err(AppError::BadRequest("account_id is not an account".into())),
        }
    }

    /// Creates a connection. Returns it and, when Allod generated the client key, the
    /// pairing URI (shown once; the client secret is not stored).
    pub async fn create(
        &self,
        req: NewApp,
        created_by: Option<i64>,
        now: i64,
    ) -> Result<(App, Option<String>), AppError> {
        let mut req = req;
        if created_by.is_some() && req.metadata.as_ref().is_some_and(has_reserved_metadata) {
            return Err(AppError::BadRequest("metadata contains a reserved key".into()));
        }
        let name = req.name.trim().to_string();
        if name.is_empty() || name.len() > 100 {
            return Err(AppError::BadRequest("name must be 1 to 100 characters".into()));
        }
        let kind = req.kind.clone().unwrap_or_else(|| "connection".into());
        match kind.as_str() {
            "connection" => {}
            "account" => {
                if created_by.is_some() {
                    return Err(AppError::BadRequest(
                        "accounts can only be created by the owner".into(),
                    ));
                }
                if req.account_id.is_some() || req.new_account.is_some() {
                    return Err(AppError::BadRequest(
                        "an account cannot belong to another account".into(),
                    ));
                }
                // SPEC §10: its own balance; its key gets the account scopes unless the
                // caller chose others, and no budget by default.
                if req.scopes.is_empty() {
                    req.scopes = ACCOUNT_SCOPES.iter().map(|s| s.to_string()).collect();
                }
                let mut m = req.metadata.take().unwrap_or(Value::Object(Default::default()));
                if let Some(o) = m.as_object_mut() {
                    o.insert("allod_kind".into(), "account".into());
                }
                req.metadata = Some(m);
                req.budget_renewal.get_or_insert_with(|| "never".into());
            }
            _ => return Err(AppError::BadRequest("kind must be connection or account".into())),
        }
        if req.account_id.is_some() && req.new_account.is_some() {
            return Err(AppError::BadRequest("give account_id or new_account, not both".into()));
        }
        let account_name = req.new_account.as_ref().map(|a| a.name.trim().to_string());
        if account_name.as_ref().is_some_and(|n| n.is_empty() || n.len() > 100) {
            return Err(AppError::BadRequest(
                "the account name must be 1 to 100 characters".into(),
            ));
        }
        let in_account = kind == "account" || req.account_id.is_some() || account_name.is_some();
        let username = req.lud16_username.as_deref().map(validate_username).transpose()?;
        if let Some(u) = &username {
            if let Some(owner) = self.username_owner(u, None).await? {
                return Err(AppError::BadRequest(taken_message(u, &owner)));
            }
        }
        let scopes = validate_scopes(&req.scopes, in_account)?;
        let renewal = req.budget_renewal.as_deref().unwrap_or("monthly");
        if Renewal::parse(renewal).is_none() {
            return Err(AppError::BadRequest(
                "budget_renewal must be daily, weekly, monthly, yearly or never".into(),
            ));
        }
        let max = req.max_amount_msat.unwrap_or(0);
        if max < 0 {
            return Err(AppError::BadRequest("max_amount_msat must not be negative".into()));
        }
        if req.expires_at.is_some_and(|e| e <= now) {
            return Err(AppError::BadRequest("expires_at must be in the future".into()));
        }
        if let Some(r) = &req.relay_urls {
            validate_relays(r)?;
        }
        let metadata =
            metadata_text(req.metadata.as_ref().unwrap_or(&Value::Object(Default::default())))?;
        let (app_pubkey, secret) = match &req.pubkey {
            Some(pk) => (validate_hex_pubkey(pk)?, None),
            None => {
                let kp = KeyPair::random();
                (kp.public_hex.clone(), Some(kp.expose_secret_hex()))
            }
        };

        let mut tx = self.pool.begin().await?;
        // A revoked connection keeps its row, and with it the key, which stays unique: an
        // app that brings its own key can connect again, so the old row gives it up.
        if req.pubkey.is_some() {
            sqlx::query(
                "UPDATE apps SET app_pubkey = $1 WHERE app_pubkey = $2 AND closed_at IS NOT NULL",
            )
            .bind(KeyPair::random().public_hex)
            .bind(&app_pubkey)
            .execute(&mut *tx)
            .await?;
        }
        let account_id = match &account_name {
            Some(n) => Some(Self::insert_account(&mut tx, n, created_by, now).await?),
            None => req.account_id,
        };
        let id: i64 = sqlx::query(
            "INSERT INTO apps (name, description, kind, app_pubkey, account_id, max_amount_msat, \
             budget_renewal, expires_at, created_by_app_id, metadata, relay_urls, created_at, updated_at, \
             lud16_username, auth_state, auth_relays, methods, notification_types) \
             VALUES ($1, $2, $12, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11, $13, $14, $15, $16, $17) \
             RETURNING id",
        )
        .bind(&name)
        .bind(req.description.trim())
        .bind(&app_pubkey)
        .bind(account_id)
        .bind(max)
        .bind(renewal)
        .bind(req.expires_at)
        .bind(created_by)
        .bind(&metadata)
        .bind(req.relay_urls.as_ref().map(|r| serde_json::to_string(r).unwrap_or_default()))
        .bind(now)
        .bind(&kind)
        .bind(&username)
        .bind(&req.auth_state)
        .bind(req.auth_relays.as_ref().map(|r| r.join(",")))
        .bind(req.methods.as_ref().map(|m| m.join(",")))
        .bind(req.notification_types.as_ref().map(|t| t.join(",")))
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match e {
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                AppError::BadRequest("a connection with this pubkey or username already exists".into())
            }
            e => e.into(),
        })?
        .get(0);
        // Checked after the first write: a transaction that reads first and then writes
        // can fail at once with SQLITE_BUSY instead of waiting for another writer.
        if let Some(account) = req.account_id {
            Self::open_account(&mut tx, account).await?;
        }
        let wallet_pubkey = self.wallet_key(id)?.public_hex;
        // An account is its own wallet.
        let own_account = (kind == "account").then_some(id).or(account_id);
        sqlx::query("UPDATE apps SET wallet_pubkey = $1, account_id = $2 WHERE id = $3")
            .bind(&wallet_pubkey)
            .bind(own_account)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for s in &scopes {
            sqlx::query(
                "INSERT INTO app_permissions (app_id, scope, created_at) VALUES ($1, $2, $3)",
            )
            .bind(id)
            .bind(s)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        let mut app = self.get(id).await?;
        // The app's icon is fetched once and kept; one that cannot be had is left out.
        if let Some(from) = app_icon(req.icon.as_deref(), self.local_icons()) {
            match self.import_icon(&from).await {
                Ok(icon) => {
                    self.set_icon(&app, Some(icon), Some(from), now).await?;
                    app = self.get(id).await?;
                }
                Err(e) => tracing::info!(app_id = id, error = %e, "app icon not kept"),
            }
        }
        let uri = secret.map(|s| self.pairing_uri(&app, &s));
        self.bump();
        Ok((app, uri))
    }

    /// Inserts an empty account that holds no key of its own (its connections are other
    /// rows) and returns its id.
    async fn insert_account(
        conn: &mut sqlx::AnyConnection,
        name: &str,
        created_by: Option<i64>,
        now: i64,
    ) -> Result<i64, AppError> {
        // `app_pubkey` is unique and required: a random key nobody holds.
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO apps (name, kind, app_pubkey, budget_renewal, created_by_app_id, \
             metadata, created_at, updated_at) VALUES ($1, 'account', $2, 'never', $3, $4, $5, $5) \
             RETURNING id",
        )
        .bind(name)
        .bind(KeyPair::random().public_hex)
        .bind(created_by)
        .bind(r#"{"allod_kind":"account"}"#)
        .bind(now)
        .fetch_one(&mut *conn)
        .await?;
        sqlx::query("UPDATE apps SET account_id = $1 WHERE id = $1")
            .bind(id)
            .execute(&mut *conn)
            .await?;
        Ok(id)
    }

    pub async fn update(&self, id: i64, patch: AppPatch, now: i64) -> Result<App, AppError> {
        let app = self.get(id).await?;
        if app.closed_at.is_some() {
            return Err(AppError::BadRequest(if app.is_account() {
                "this account is closed".into()
            } else {
                "this connection was revoked".into()
            }));
        }
        let connection_fields = patch.scopes.is_some()
            || patch.max_amount_msat.is_some()
            || patch.budget_renewal.is_some()
            || patch.expires_at.is_some()
            || patch.relay_urls.is_some();
        if !app.has_key() && connection_fields {
            return Err(AppError::BadRequest(
                "this account has no key of its own: change its connections instead".into(),
            ));
        }
        let name = patch.name.map(|n| n.trim().to_string()).unwrap_or(app.name.clone());
        if name.is_empty() || name.len() > 100 {
            return Err(AppError::BadRequest("name must be 1 to 100 characters".into()));
        }
        let renewal = patch.budget_renewal.unwrap_or(app.budget_renewal.clone());
        if Renewal::parse(&renewal).is_none() {
            return Err(AppError::BadRequest("invalid budget_renewal".into()));
        }
        let max = patch.max_amount_msat.unwrap_or(app.max_amount_msat);
        if max < 0 {
            return Err(AppError::BadRequest("max_amount_msat must not be negative".into()));
        }
        let metadata = metadata_text(patch.metadata.as_ref().unwrap_or(&app.metadata))?;
        let relays = patch.relay_urls.unwrap_or(app.relay_urls.clone());
        if let Some(r) = &relays {
            validate_relays(r)?;
        }
        let expires = patch.expires_at.unwrap_or(app.expires_at);
        // A link the owner gives is fetched once and kept, like an app's icon.
        let (icon, icon_from) = match patch.icon {
            None => (app.icon.clone(), app.icon_from.clone()),
            Some(None) => (None, None),
            Some(Some(url)) if url.trim().is_empty() => (None, None),
            Some(Some(url)) if Some(url.as_str()) == app.icon.as_deref() => {
                (app.icon.clone(), app.icon_from.clone())
            }
            Some(Some(url)) => {
                if app_icon(Some(&url), self.local_icons()).is_none() {
                    return Err(AppError::BadRequest(
                        "the picture must be a public https:// URL".into(),
                    ));
                }
                (Some(self.import_icon(&url).await?), None)
            }
        };
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE apps SET name = $1, description = $2, max_amount_msat = $3, budget_renewal = $4, \
             expires_at = $5, metadata = $6, relay_urls = $7, updated_at = $8, icon = $10, \
             icon_from = $11 WHERE id = $9",
        )
        .bind(&name)
        .bind(patch.description.unwrap_or(app.description.clone()).trim())
        .bind(max)
        .bind(&renewal)
        .bind(expires)
        .bind(&metadata)
        .bind(relays.as_ref().map(|r| serde_json::to_string(r).unwrap_or_default()))
        .bind(now)
        .bind(id)
        .bind(&icon)
        .bind(&icon_from)
        .execute(&mut *tx)
        .await?;
        if let Some(scopes) = patch.scopes {
            let scopes = validate_scopes(&scopes, app.in_account())?;
            // The owner now decides the permissions: the client's own list no longer
            // narrows them.
            sqlx::query("UPDATE apps SET methods = NULL, notification_types = NULL WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM app_permissions WHERE app_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            for s in &scopes {
                sqlx::query(
                    "INSERT INTO app_permissions (app_id, scope, created_at) VALUES ($1, $2, $3)",
                )
                .bind(id)
                .bind(s)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        if icon != app.icon {
            self.forget_avatar(app.icon.as_deref()).await;
        }
        self.bump();
        self.get(id).await
    }

    /// Revokes a connection and every connection it created (`create_connection`), which
    /// answer nothing from then on. The rows are closed, not deleted: their payments keep
    /// their connection, so apps sharing Main never see them, the ledger keeps its
    /// history, and they still count against the budget of the connection above. A
    /// connection holds no funds (its wallet does), so nothing has to be emptied first.
    /// An account's own key (an account made before accounts held several connections)
    /// is taken away instead of closing the row: the account, its balance and its other
    /// connections stay. So do accounts a revoked connection made, with their funds, for
    /// the owner to withdraw or close. Returns the ids revoked (`id` first: a connection
    /// is always older than those it created); revoking a revoked connection does nothing.
    pub async fn revoke(&self, id: i64, now: i64) -> Result<Vec<i64>, AppError> {
        let app = self.get(id).await?;
        if app.is_account() && !app.has_key() && app.closed_at.is_none() {
            return Err(AppError::BadRequest(
                "accounts are closed with DELETE /api/accounts/:id".into(),
            ));
        }
        if app.closed_at.is_some() || !app.has_key() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            "WITH RECURSIVE tree(id) AS ( \
             SELECT id FROM apps WHERE id = $1 \
             UNION ALL SELECT a.id FROM apps a JOIN tree t ON a.created_by_app_id = t.id \
             ) SELECT a.id, a.kind FROM apps a WHERE a.id IN (SELECT id FROM tree) \
             AND a.closed_at IS NULL AND a.wallet_pubkey IS NOT NULL ORDER BY a.id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let mut tx = self.pool.begin().await?;
        let mut ids = Vec::with_capacity(rows.len());
        for r in &rows {
            let (app_id, kind): (i64, String) = (r.get(0), r.get(1));
            if kind == "account" {
                sqlx::query(
                    "UPDATE apps SET wallet_pubkey = NULL, app_pubkey = $1, updated_at = $2 \
                     WHERE id = $3",
                )
                .bind(KeyPair::random().public_hex)
                .bind(now)
                .bind(app_id)
                .execute(&mut *tx)
                .await?;
            } else {
                sqlx::query(
                    "UPDATE apps SET closed_at = $1, updated_at = $1, lud16_username = NULL \
                     WHERE id = $2 AND closed_at IS NULL",
                )
                .bind(now)
                .bind(app_id)
                .execute(&mut *tx)
                .await?;
            }
            Self::forget_devices(&mut tx, app_id).await?;
            ids.push(app_id);
        }
        tx.commit().await?;
        self.bump();
        Ok(ids)
    }

    /// Nothing more reaches a revoked connection's devices or relays.
    pub(crate) async fn forget_devices(
        conn: &mut sqlx::AnyConnection,
        app_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM push_subscriptions WHERE app_id = $1")
            .bind(app_id)
            .execute(&mut *conn)
            .await?;
        sqlx::query("DELETE FROM notifications_outbox WHERE app_id = $1 AND state = 'pending'")
            .bind(app_id)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }

    /// The name of the app (other than `except`) that has `username`, closed or not.
    pub async fn username_owner(
        &self,
        username: &str,
        except: Option<i64>,
    ) -> Result<Option<String>, AppError> {
        let row: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT name, closed_at FROM apps WHERE lud16_username = $1 AND id <> $2",
        )
        .bind(username)
        .bind(except.unwrap_or(-1))
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(name, closed)| match closed {
            Some(_) => format!("{name} (closed)"),
            None => name,
        }))
    }

    /// Sets or clears an open account's Lightning address username (SPEC §12). Usernames
    /// are unique across accounts.
    pub async fn set_username(
        &self,
        id: i64,
        username: Option<&str>,
        now: i64,
    ) -> Result<App, AppError> {
        let app = self.get(id).await?;
        if !app.is_account() || app.closed_at.is_some() {
            return Err(AppError::BadRequest("not an open account".into()));
        }
        let username = username.map(validate_username).transpose()?;
        if let Some(u) = &username {
            if let Some(owner) = self.username_owner(u, Some(id)).await? {
                return Err(AppError::BadRequest(taken_message(u, &owner)));
            }
        }
        sqlx::query("UPDATE apps SET lud16_username = $1, updated_at = $2 WHERE id = $3")
            .bind(&username)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        self.bump();
        self.get(id).await
    }

    /// Replaces the client key of a connection and returns the new pairing URI. The old
    /// client stops working.
    pub async fn regenerate(&self, id: i64, now: i64) -> Result<(App, String), AppError> {
        let kp = KeyPair::random();
        let n = sqlx::query(
            "UPDATE apps SET app_pubkey = $1, updated_at = $2 WHERE id = $3 AND closed_at IS NULL \
             AND wallet_pubkey IS NOT NULL",
        )
        .bind(&kp.public_hex)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(AppError::NotFound);
        }
        let app = self.get(id).await?;
        let uri = self.pairing_uri(&app, &kp.expose_secret_hex());
        self.bump();
        Ok((app, uri))
    }

    /// Remembers which encryption the app used last (`nip44` | `nip04`, SPEC §8.5).
    pub async fn set_encryption(&self, id: i64, enc: &str) -> Result<(), AppError> {
        sqlx::query("UPDATE apps SET last_encryption = $1 WHERE id = $2 AND (last_encryption IS NULL OR last_encryption <> $1)")
            .bind(enc)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Whether notifications for this app also go out as NIP-04 (kind 23196): when its
    /// latest request used NIP-04, or it never sent one.
    pub async fn wants_nip04(&self, id: i64) -> Result<bool, AppError> {
        let enc: Option<String> = sqlx::query("SELECT last_encryption FROM apps WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .and_then(|r| r.get(0));
        Ok(enc.as_deref() != Some("nip44"))
    }

    pub async fn touch(&self, id: i64, now: i64) -> Result<(), AppError> {
        sqlx::query("UPDATE apps SET last_used_at = $1 WHERE id = $2")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Writes an `audit_log` row (e.g. `nwc_permission_denied`).
    pub async fn audit(&self, kind: &str, app_id: Option<i64>, data: Value, now: i64) {
        let r = sqlx::query(
            "INSERT INTO audit_log (kind, app_id, data, created_at) VALUES ($1, $2, $3, $4)",
        )
        .bind(kind)
        .bind(app_id)
        .bind(data.to_string())
        .bind(now)
        .execute(&self.pool)
        .await;
        if let Err(e) = r {
            tracing::warn!(error = %e, kind, "audit log write failed");
        }
    }

    // ------------------------------------------------------------ request log

    /// Atomically reserves request-log quota and records the dedupe barrier. Call only
    /// after cheap request validation, but before audits, state changes or dispatch.
    pub async fn record_request(
        &self,
        nostr_id: &str,
        app_id: i64,
        method: &str,
        now: i64,
    ) -> Result<RequestAdmission, AppError> {
        let storage_bytes =
            128_i64.saturating_add(nostr_id.len() as i64).saturating_add(method.len() as i64);
        let mut tx = self.pool.begin().await?;
        let inserted = sqlx::query_scalar::<_, i64>(
            "INSERT INTO request_events \
             (nostr_id, app_id, method, state, created_at, updated_at, storage_bytes) \
             VALUES ($1, $2, $3, 'executing', $4, $4, $5) \
             ON CONFLICT (nostr_id) DO NOTHING RETURNING id",
        )
        .bind(nostr_id)
        .bind(app_id)
        .bind(method)
        .bind(now)
        .bind(storage_bytes)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(id) = inserted else {
            tx.rollback().await?;
            return Ok(RequestAdmission::Duplicate);
        };

        let global = sqlx::query(
            "UPDATE nwc_request_usage_global \
             SET row_count = row_count + 1, byte_count = byte_count + $1 \
             WHERE id = 1 AND row_count < $2 AND byte_count <= $3 - $1",
        )
        .bind(storage_bytes)
        .bind(NWC_REQUEST_ROWS_GLOBAL)
        .bind(NWC_REQUEST_BYTES_GLOBAL)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if global == 0 {
            tx.rollback().await?;
            return Ok(RequestAdmission::Full);
        }

        sqlx::query(
            "INSERT INTO nwc_request_usage (app_id, row_count, byte_count) \
             VALUES ($1, 0, 0) ON CONFLICT (app_id) DO NOTHING",
        )
        .bind(app_id)
        .execute(&mut *tx)
        .await?;
        let per_app = sqlx::query(
            "UPDATE nwc_request_usage \
             SET row_count = row_count + 1, byte_count = byte_count + $1 \
             WHERE app_id = $2 AND row_count < $3 AND byte_count <= $4 - $1",
        )
        .bind(storage_bytes)
        .bind(app_id)
        .bind(NWC_REQUEST_ROWS_PER_APP)
        .bind(NWC_REQUEST_BYTES_PER_APP)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if per_app == 0 {
            tx.rollback().await?;
            return Ok(RequestAdmission::Full);
        }
        tx.commit().await?;
        Ok(RequestAdmission::Inserted(id))
    }

    pub async fn update_request(
        &self,
        id: i64,
        method: Option<&str>,
        state: &str,
        now: i64,
    ) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE request_events SET method = COALESCE($1, method), state = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(method)
        .bind(state)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn record_response(
        &self,
        request_id: i64,
        nostr_id: &str,
        sent: bool,
        now: i64,
    ) -> Result<bool, AppError> {
        let storage_bytes = 96_i64.saturating_add(nostr_id.len() as i64);
        let mut tx = self.pool.begin().await?;
        let Some(app_id) =
            sqlx::query_scalar::<_, i64>("SELECT app_id FROM request_events WHERE id = $1")
                .bind(request_id)
                .fetch_optional(&mut *tx)
                .await?
        else {
            tx.rollback().await?;
            return Ok(false);
        };
        let global = sqlx::query(
            "UPDATE nwc_request_usage_global \
             SET row_count = row_count + 1, byte_count = byte_count + $1 \
             WHERE id = 1 AND row_count < $2 AND byte_count <= $3 - $1",
        )
        .bind(storage_bytes)
        .bind(NWC_REQUEST_ROWS_GLOBAL)
        .bind(NWC_REQUEST_BYTES_GLOBAL)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let per_app = if global == 1 {
            sqlx::query(
                "UPDATE nwc_request_usage \
                 SET row_count = row_count + 1, byte_count = byte_count + $1 \
                 WHERE app_id = $2 AND row_count < $3 AND byte_count <= $4 - $1",
            )
            .bind(storage_bytes)
            .bind(app_id)
            .bind(NWC_REQUEST_ROWS_PER_APP)
            .bind(NWC_REQUEST_BYTES_PER_APP)
            .execute(&mut *tx)
            .await?
            .rows_affected()
        } else {
            0
        };
        if per_app == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO response_events \
             (nostr_id, request_id, state, replied_at, created_at, storage_bytes) \
             VALUES ($1, $2, $3, $4, $4, $5)",
        )
        .bind(nostr_id)
        .bind(request_id)
        .bind(if sent { "sent" } else { "failed" })
        .bind(now)
        .bind(storage_bytes)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Deletes request events older than `before` (unix seconds), keeping the newest
    /// `keep_per_app` of each connection for its request log. Their response events go
    /// with them (`ON DELETE CASCADE`). Runs in batches so SQLite is not locked for
    /// long. Returns how many request events were deleted.
    ///
    /// The log only has to cover the replay window: requests are deduplicated against
    /// it, and the subscription looks back at most 6 hours (SPEC §8.1–8.2).
    pub async fn prune_requests(&self, before: i64, keep_per_app: i64) -> Result<u64, AppError> {
        let mut total = 0;
        loop {
            let mut tx = self.pool.begin().await?;
            let n = sqlx::query(
                "DELETE FROM request_events WHERE id IN (\
                   SELECT id FROM (\
                     SELECT id, created_at, ROW_NUMBER() OVER (PARTITION BY app_id ORDER BY id DESC) AS rn \
                     FROM request_events\
                   ) AS ranked WHERE created_at < $1 AND rn > $2 LIMIT 5000)",
            )
            .bind(before)
            .bind(keep_per_app)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            // Lock counters in same global-then-app order as admission transactions.
            sqlx::query(
                "UPDATE nwc_request_usage_global SET \
                 row_count = (SELECT COUNT(*) FROM request_events) + (SELECT COUNT(*) FROM response_events), \
                 byte_count = COALESCE((SELECT SUM(storage_bytes) FROM request_events), 0) + \
                   COALESCE((SELECT SUM(storage_bytes) FROM response_events), 0) WHERE id = 1",
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE nwc_request_usage SET \
                 row_count = (SELECT COUNT(*) FROM request_events r WHERE r.app_id = nwc_request_usage.app_id) + \
                   (SELECT COUNT(*) FROM response_events e JOIN request_events r ON r.id = e.request_id WHERE r.app_id = nwc_request_usage.app_id), \
                 byte_count = COALESCE((SELECT SUM(storage_bytes) FROM request_events r WHERE r.app_id = nwc_request_usage.app_id), 0) + \
                   COALESCE((SELECT SUM(e.storage_bytes) FROM response_events e JOIN request_events r ON r.id = e.request_id WHERE r.app_id = nwc_request_usage.app_id), 0)",
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            total += n;
            if n < 5000 {
                return Ok(total);
            }
        }
    }

    /// The latest requests of a connection (connection detail page).
    pub async fn requests(&self, app_id: i64, limit: i64) -> Result<Vec<RequestLog>, AppError> {
        Ok(sqlx::query(
            "SELECT id, method, state, created_at FROM request_events WHERE app_id = $1 ORDER BY id DESC LIMIT $2",
        )
        .bind(app_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| RequestLog {
            id: r.get(0),
            method: r.get(1),
            state: r.get(2),
            created_at: r.get(3),
        })
        .collect())
    }

    /// Budget of a connection, computed by the wallet's rules.
    pub async fn budget(&self, app_id: i64, now: i64) -> Result<Option<Budget>, AppError> {
        let mut c = self.pool.acquire().await?;
        Ok(budget::get(&mut c, app_id, now).await?)
    }
}

/// Which transactions NWC shows a connection (SPEC §9.3), see [`App::visibility`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Main's owner-made rows and its own.
    Main,
    /// Only its own rows (and the invoices it asked for on behalf of an account).
    Own,
    /// Everything of this account: the rows of every one of its connections, and of the
    /// account itself (top-ups, address payments).
    Account(i64),
}

/// SQL condition for the transactions an app may see (SPEC §9.3), with the app id
/// bound as `$n`.
pub fn visibility_clause(v: Visibility, n: usize) -> String {
    match v {
        // The account id is a number from the database, never user text.
        Visibility::Account(account) => format!(
            "(app_id IN (SELECT id FROM apps WHERE account_id = {account}) OR via_app_id = ${n})"
        ),
        // Its own rows, and the invoices it asked for on behalf of an account.
        Visibility::Own => format!("(app_id = ${n} OR via_app_id = ${n})"),
        // Main is a shared wallet, but rows made by another delegated app are not
        // public to every other app holding the same wallet.
        Visibility::Main => format!("(app_id IS NULL OR app_id = ${n} OR via_app_id = ${n})"),
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// Serves two different PNG pictures at `/a.png` and `/b.png`.
    async fn picture_server() -> String {
        use axum::routing::get;
        let png = |tail: &'static [u8]| {
            move || async move {
                (
                    [(axum::http::header::CONTENT_TYPE, "image/png")],
                    [b"\x89PNG\r\n\x1a\n".as_slice(), tail].concat(),
                )
            }
        };
        let app = axum::Router::new()
            .route("/a.png", get(png(b"first")))
            .route("/b.png", get(png(b"second")));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn an_account_keeps_the_picture_of_the_profile_it_is_linked_to() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}/a.db", dir.path().display());
        allod_db::Db::connect(&url).await.unwrap();
        let pool = allod_db::Db::any_pool(&url).await.unwrap();
        let keys =
            allod_keys::NostrKeys::from_phrase(&allod_keys::RecoveryPhrase::generate().unwrap())
                .unwrap();
        let apps =
            AppService::new(pool, Arc::new(keys), vec!["wss://relay.example".into()], vec![]);
        apps.set_avatar_dir(dir.path().join("avatars"));
        apps.allow_local_icons(true);
        let pics = picture_server().await;
        let new =
            |kind: &str| NewApp { name: "x".into(), kind: Some(kind.into()), ..Default::default() };
        let (account, _) = apps.create(new("account"), None, 1).await.unwrap();
        let (conn, _) = apps.create(new("connection"), None, 1).await.unwrap();
        let (alice, bob) = ("a".repeat(64), "b".repeat(64));
        let file = |icon: &Option<String>| {
            dir.path()
                .join("avatars")
                .join(icon.as_deref().unwrap().trim_start_matches(AVATAR_PATH))
        };

        assert!(apps.set_nostr(conn.id, Some(&alice), 2).await.is_err(), "only accounts");
        assert!(apps.set_nostr(account.id, Some("npub-not-hex"), 2).await.is_err());

        let a = apps.set_nostr(account.id, Some(&alice), 2).await.unwrap();
        assert_eq!(a.nostr_pubkey.as_deref(), Some(alice.as_str()));
        assert!(a.nostr_icon.is_none());
        let a = apps
            .set_nostr_picture(account.id, &alice, Some(&format!("{pics}/a.png")), 3)
            .await
            .unwrap();
        let first = a.nostr_icon.clone();
        assert!(first.as_deref().unwrap().starts_with(AVATAR_PATH));
        assert_eq!(a.nostr_icon_from, Some(format!("{pics}/a.png")));
        assert!(a.icon.is_none(), "the account's own picture is left alone");
        assert!(file(&first).exists());

        // A picture for an identity the account is no longer linked to is not kept.
        let a = apps
            .set_nostr_picture(account.id, &bob, Some(&format!("{pics}/b.png")), 4)
            .await
            .unwrap();
        assert_eq!(a.nostr_icon, first);

        // The profile changed its picture: the new one replaces the old file.
        let a = apps
            .set_nostr_picture(account.id, &alice, Some(&format!("{pics}/b.png")), 5)
            .await
            .unwrap();
        assert_ne!(a.nostr_icon, first);
        assert!(file(&a.nostr_icon).exists());
        assert!(!file(&first).exists(), "nothing shows the old picture any more");

        // Linking someone else drops the picture of the one before; unlinking keeps none.
        let second = a.nostr_icon.clone();
        let a = apps.set_nostr(account.id, Some(&bob), 6).await.unwrap();
        assert!(a.nostr_icon.is_none() && a.nostr_icon_from.is_none());
        assert!(!file(&second).exists());
        let a = apps
            .set_nostr_picture(account.id, &bob, Some(&format!("{pics}/a.png")), 7)
            .await
            .unwrap();
        // A profile without a picture: none kept.
        let a2 = apps.set_nostr_picture(account.id, &bob, None, 8).await.unwrap();
        assert!(a2.nostr_icon.is_none());
        assert!(!file(&a.nostr_icon).exists());
        let a = apps.set_nostr(account.id, None, 9).await.unwrap();
        assert!(a.nostr_pubkey.is_none());
        assert_eq!(apps.nostr_linked_accounts().await.unwrap().len(), 0);
    }

    #[test]
    fn pairing_uri_names_the_lightning_address() {
        let uri = "nostr+walletconnect://ab?relay=wss%3A%2F%2Fr&secret=cd";
        assert_eq!(
            AppService::with_lud16(uri, Some("alice@example.org")),
            format!("{uri}&lud16=alice%40example.org")
        );
        assert_eq!(AppService::with_lud16(uri, None), uri);
        assert_eq!(AppService::with_lud16(uri, Some("")), uri);
    }

    #[test]
    fn owner_metadata_keeps_reserved_keys() {
        use serde_json::json;
        let old = json!({"allod_kind": "alby", "account": 7, "note": "x"});
        // Replacing the metadata keeps what Allod set and drops the rest.
        let new = super::owner_metadata(&old, json!({"note": "y"})).unwrap();
        assert_eq!(new, json!({"allod_kind": "alby", "account": 7, "note": "y"}));
        let new = super::owner_metadata(&old, json!({})).unwrap();
        assert_eq!(new, json!({"allod_kind": "alby", "account": 7}));
        // The owner API cannot set them.
        assert!(super::owner_metadata(&old, json!({"allod_kind": "account"})).is_err());
        assert!(super::owner_metadata(&json!({}), json!({"account": 3})).is_err());
        assert!(super::owner_metadata(&old, json!("text")).is_err());
        // Nothing to keep: unchanged.
        assert_eq!(super::owner_metadata(&json!({}), json!({"a": 1})).unwrap(), json!({"a": 1}));
    }

    use super::*;

    fn request() -> AuthorizeRequest {
        AuthorizeRequest {
            pubkey: "ab".repeat(32),
            state: "0f".repeat(16),
            request_methods: vec!["pay_invoice".into(), "get_info".into()],
            optional_request_methods: vec!["make_invoice".into(), "list_transactions".into()],
            ..Default::default()
        }
    }

    #[test]
    fn nwc08_grants_what_was_asked_and_nothing_else() {
        let new = authorization(&request(), true).unwrap();
        assert_eq!(new.scopes, ["pay_invoice", "get_info", "make_invoice", "list_transactions"]);
        // The permission also covers `pay` and `multi_pay_invoice`: the list keeps them out.
        assert_eq!(
            new.methods.as_deref().unwrap(),
            ["pay_invoice", "get_info", "make_invoice", "list_transactions"]
        );
        assert_eq!(new.budget_renewal.as_deref(), Some("never"));
        assert_eq!(new.max_amount_msat, None);
        assert_eq!(new.auth_state.as_deref(), Some("0f".repeat(16).as_str()));
        assert_eq!(new.name, "App");

        // The owner unticked one optional method.
        let mut r = request();
        r.granted_optional_methods = Some(vec!["make_invoice".into()]);
        let new = authorization(&r, true).unwrap();
        assert_eq!(new.methods.as_deref().unwrap(), ["pay_invoice", "get_info", "make_invoice"]);
        // ...but cannot add one the client never listed.
        r.granted_optional_methods = Some(vec!["sign_message".into()]);
        assert!(authorization(&r, true).is_err());

        // Client metadata cannot route credit to an account or forge a service connection.
        r = request();
        r.metadata = Some(serde_json::json!({"account": 7, "allod_kind": "alby"}));
        assert!(authorization(&r, true).is_err());

        // No methods asked: none granted (`get_info` and `get_budget` always answer).
        let mut r = request();
        r.request_methods.clear();
        r.optional_request_methods.clear();
        let new = authorization(&r, true).unwrap();
        assert!(new.scopes.is_empty() && new.methods.as_deref().unwrap().is_empty());
    }

    #[test]
    fn nwc08_refuses_what_it_cannot_honour() {
        let refused = |change: fn(&mut AuthorizeRequest), bolt12: bool| {
            let mut r = request();
            change(&mut r);
            authorization(&r, bolt12).is_err()
        };
        // A required method Allod cannot grant declines the whole request.
        assert!(refused(|r| r.request_methods.push("pay_keysend".into()), true));
        assert!(refused(|r| r.request_methods.push("create_connection".into()), true));
        assert!(refused(|r| r.request_methods.push("make_offer".into()), false));
        assert!(!refused(|r| r.request_methods.push("make_offer".into()), true));
        assert!(refused(
            |r| {
                r.isolated = true;
                r.request_methods.push("sign_message".into())
            },
            true
        ));
        assert!(refused(
            |r| {
                r.account_id = Some(3);
                r.request_methods.push("sign_message".into())
            },
            true
        ));
        // The same methods as optional ones are simply left out.
        let mut r = request();
        r.optional_request_methods = vec!["pay_keysend".into(), "create_connection".into()];
        assert_eq!(
            authorization(&r, true).unwrap().methods.as_deref().unwrap(),
            ["pay_invoice", "get_info"]
        );

        assert!(refused(|r| r.state = "short".into(), true));
        assert!(refused(|r| r.state = "0F".repeat(16), true), "lowercase hex only");
        assert!(refused(|r| r.pubkey = "npub1xyz".into(), true));
        assert!(refused(|r| r.max_amount = Some(0), true));
        assert!(refused(|r| r.renewal_period = Some("monthly".into()), true), "needs max_amount");
        assert!(refused(
            |r| {
                r.max_amount = Some(1000);
                r.renewal_period = Some("hourly".into())
            },
            true
        ));
        assert!(refused(|r| r.relays = vec!["https://relay.example".into()], true));

        let mut r = request();
        r.max_amount = Some(21_000);
        r.renewal_period = Some("weekly".into());
        r.notification_types = vec!["payment_received".into(), "made_up".into()];
        r.relays = vec!["wss://relay.example".into()];
        let new = authorization(&r, true).unwrap();
        assert_eq!(new.max_amount_msat, Some(21_000));
        assert_eq!(new.budget_renewal.as_deref(), Some("weekly"));
        assert_eq!(new.notification_types.as_deref().unwrap(), ["payment_received"]);
        assert!(new.scopes.iter().any(|s| s == "notifications"));
        assert_eq!(new.auth_relays.as_deref().unwrap(), ["wss://relay.example"]);
    }

    #[test]
    fn app_icons_are_public_https_urls_only() {
        assert_eq!(
            app_icon(Some(" https://app.example/icon.png "), false).as_deref(),
            Some("https://app.example/icon.png")
        );
        for bad in [
            "http://app.example/icon.png",
            "javascript:alert(1)",
            "data:image/png;base64,AAAA",
            "not a url",
            "https://user:pw@app.example/icon.png",
            "https://127.0.0.1/icon.png",
            "https://192.168.1.1/icon.png",
            "https://[::1]/icon.png",
            "https://router.lan/icon.png",
            "https://localhost/icon.png",
            "https://nas.local/icon.png",
        ] {
            assert_eq!(app_icon(Some(bad), false), None, "{bad}");
        }
        assert_eq!(app_icon(None, false), None);
        let long = format!("https://app.example/{}", "a".repeat(2048));
        assert_eq!(app_icon(Some(&long), false), None);
        // Tests and regtest: local http servers.
        assert!(app_icon(Some("http://127.0.0.1:8080/icon.png"), true).is_some());
    }

    #[test]
    fn effective_methods_follow_scopes_and_implementation() {
        let m = effective_methods(&["pay_invoice".into(), "lookup_invoice".into()], true);
        assert_eq!(
            m,
            vec![
                "get_info",
                "get_budget",
                "pay_invoice",
                "multi_pay_invoice",
                "pay",
                "lookup_invoice",
                "lookup_payment"
            ]
        );
        assert!(
            !effective_methods(&["make_invoice".into()], false).contains(&"make_offer".to_string())
        );
        let all = effective_methods(&["make_invoice".into(), "lookup_invoice".into()], true);
        assert_eq!(extensions(&all, true), vec!["02", "03", "06", "08", "09", "12", "321"]);
        assert_eq!(method_scope("pay_invoice"), Some("pay_invoice"));
        assert_eq!(method_scope("lookup_payment"), Some("lookup_invoice"));
        assert_eq!(method_scope("get_budget"), None);
        assert_eq!(method_scope("make_hold_invoice"), Some("make_invoice"));
    }

    #[test]
    fn scope_validation() {
        assert!(validate_scopes(&["sign_message".into()], true).is_err(), "not in an account");
        assert!(validate_scopes(&["sign_message".into()], false).is_ok());
        assert!(validate_scopes(&["nope".into()], false).is_err());
        assert_eq!(
            validate_scopes(&["get_balance".into(), "get_balance".into()], false).unwrap(),
            vec!["get_balance"]
        );
    }

    #[test]
    fn url_encoding_of_relays() {
        assert_eq!(url_encode("wss://relay.example/v1"), "wss%3A%2F%2Frelay.example%2Fv1");
    }
}
