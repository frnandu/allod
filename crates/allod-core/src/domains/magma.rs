//! Inbound channels bought at Amboss Magma (Settings → Lightning → Liquidity).
//!
//! Magma is a marketplace: a seller opens a channel to this node and is paid only once it
//! is open (a hold invoice). The seller connects to this node, so the order carries the
//! node's own address (`pubkey@host:port`, from Settings → Lightning → Connectivity); only
//! Magma's GraphQL `account.liquidity.buy` takes one (its LSPS1 REST API looks the node up
//! in the gossip graph, which knows no address for a node without public channels).
//!
//! That call needs an Amboss API key. Allod gets its own, with nobody visiting Amboss: it
//! signs Amboss's login challenge with the node key (`node_login`, as ThunderHub does) and
//! creates a key on that account (`api_keys.create`). Amboss refuses the node login to a
//! node without a public channel in the graph, which is every new node buying its first
//! channel: Allod then makes an anonymous Amboss account (`session_login.create`, as
//! Magma's own site does for buyers without an account) and signs in with its session key,
//! kept in `secrets/amboss_session`; once made, that account is used for good, so its
//! orders stay visible. The order names the node by `connection_uri`, whatever the account.
//! The key lives in `secrets/` and is made again before it expires or when Amboss refuses
//! it.
//! The owner accepts Amboss's Terms of Service once, on the page, before the first order.
//!
//! An order: Allod asks Magma for a channel of a given inbound size (Magma prices in US
//! cents), checks the invoice it gets (network, amount, against the exchange rate), and
//! pays it from Main only after the owner confirms the amount. Then it follows the order
//! until Magma reports the channel open, and links the order to the node's channel. The
//! payment itself is an ordinary outgoing payment: the wallet settles or fails it when the
//! node does (a seller that never opens lets the hold invoice expire, and Main gets the
//! sats back). Magma runs on mainnet only.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::any::AnyRow;
use sqlx::Row;

use super::lightning::Clearnet;
use super::rented::Sent;
use super::{now, store, DomainError, DomainService};
use crate::wallet::WalletError;

pub const DEFAULT_URL: &str = "https://magma.amboss.tech/graphql";
pub const DEFAULT_ACCOUNT_URL: &str = "https://account.amboss.tech/graphql";
/// `liquidity_orders.provider`.
pub const PROVIDER: &str = "magma";
/// Shown to the owner (and as the payment's recipient in Activity).
pub const NAME: &str = "Magma by Amboss";
pub const TERMS_URL: &str = "https://amboss.tech/terms";
/// The API key Allod made for itself.
const KEY_SECRET: &str = "amboss_api_key";
/// The session key of the anonymous Amboss account, when the node login was refused.
const SESSION_SECRET: &str = "amboss_session";
/// The cookie Amboss's session login answers with: the account's session token.
const SESSION_COOKIE: &str = "amboss-platform-auth";
/// `config` key: when the owner accepted Amboss's terms, when the key expires.
const CONFIG_KEY: &str = "liquidity.magma";
/// Magma's smallest order.
pub const MIN_USD_CENTS: u64 = 500;
/// LDK refuses inbound channels above 2^24 − 1 sats (no large channels).
pub const NODE_MAX_CHANNEL_SAT: u64 = (1 << 24) - 1;
/// The largest inbound size Allod orders: below [`NODE_MAX_CHANNEL_SAT`], with room for
/// the price to move between the order and the channel.
pub const MAX_ORDER_SAT: u64 = 15_000_000;
/// How long a key Allod makes is valid (ThunderHub's six months), and how long before its
/// end Allod makes a new one.
const KEY_LIFETIME_SECS: i64 = 180 * 86_400;
const KEY_RENEW_BEFORE_SECS: i64 = 7 * 86_400;
/// An invoice may ask at most this much more than the order's dollars at the average
/// exchange rate (rates differ between sources and move).
const RATE_TOLERANCE: f64 = 1.15;
/// Orders followed: how often Magma is asked (it asks for no more than one call per 5 s
/// per order, and 60 per minute per IP), and after a failure.
const CHECK_EVERY_SECS: i64 = 30;
const CHECK_AWAITING_SECS: i64 = 60;
/// An unpaid order: often, so a payment from another wallet shows soon.
const CHECK_PAYMENT_SECS: i64 = 15;
const RETRY_MAX_SECS: i64 = 600;
/// A payment that never reached the wallet after this long is called not started.
const PAYMENT_LOST_SECS: i64 = 600;

/// Magma's order states that mean the channel is open.
const OPEN_STATES: [&str; 2] = ["VALID_CHANNEL_OPENING", "CHANNEL_MONITORING_FINISHED"];
/// Magma's order states after the payment is held, before the channel is open.
const HELD_STATES: [&str; 5] = [
    "WAITING_FOR_CHANNEL_OPEN",
    "SELLER_SENT_TRANSACTION",
    "WAITING_FOR_ON_CHAIN_CONFIRMATION",
    "ON_CHAIN_CONFIRMATION",
    "SELLER_OPENED_CHANNEL",
];
/// Magma's order states that end an order without a channel. `TRANSACTION_*`: Allod's
/// names for the order's transaction failing, when Magma shows no market order.
const FAILED_STATES: [&str; 10] = [
    "TRANSACTION_FAILED",
    "TRANSACTION_CANCELLED",
    "SELLER_REJECTED",
    "SELLER_FAILED_TO_REACT",
    "BUYER_REJECTED",
    "BUYER_FAILED_TO_PAY",
    "SELLER_FAILED_TO_OPEN_CHANNEL",
    "SELLER_FAILED_TO_SEND_SWAP",
    "INVALID_CHANNEL_OPENING",
    "ADMIN_CLOSED",
];
/// Allod's states of an order still followed.
const ACTIVE: [&str; 4] = ["ordering", "awaiting_payment", "paying", "paid"];

/// What Allod keeps about its Amboss account (`config`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Account {
    #[serde(default)]
    terms_accepted_at: Option<i64>,
    #[serde(default)]
    key_expires_at: Option<i64>,
}

#[derive(Debug)]
enum GqlError {
    /// Amboss does not accept the key (expired, deleted).
    Unauthorized(String),
    /// The account has not accepted Amboss's terms.
    Terms(String),
    /// Amboss answered with an error.
    Api(String),
    /// No usable answer.
    Transport(String),
}

impl std::fmt::Display for GqlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GqlError::Unauthorized(m) | GqlError::Terms(m) | GqlError::Api(m) => {
                write!(f, "Magma: {m}")
            }
            GqlError::Transport(m) => write!(f, "Magma did not answer: {m}"),
        }
    }
}

impl From<GqlError> for DomainError {
    fn from(e: GqlError) -> Self {
        match e {
            GqlError::Api(_) => DomainError::BadRequest(e.to_string()),
            GqlError::Terms(_) => {
                DomainError::Conflict(format!("{e}. Accept Amboss's Terms of Service to order."))
            }
            _ => DomainError::Upstream(e.to_string()),
        }
    }
}

/// An order Magma took: its id and the invoice to pay.
#[derive(Debug, Clone)]
struct Bought {
    order_id: String,
    invoice: String,
    sats: u64,
}

/// What Magma says about an order now.
#[derive(Debug, Clone, Default)]
struct Remote {
    status: Option<String>,
    payment_status: Option<String>,
    size_sat: Option<u64>,
    seller_pubkey: Option<String>,
    seller_alias: Option<String>,
    seller_sockets: Vec<String>,
    channel_id: Option<String>,
    /// The seller's promises, locked in when it accepted: blocks the channel stays open
    /// at least, and the routing fees it charges at most meanwhile.
    lease_blocks: Option<i64>,
    fee_rate_cap_ppm: Option<i64>,
    base_fee_cap_sat: Option<i64>,
}

impl Remote {
    /// Magma holds the payment for the order (from whichever wallet paid it).
    fn paid(&self) -> bool {
        let s = self.status.as_deref().unwrap_or_default();
        HELD_STATES.contains(&s)
            || OPEN_STATES.contains(&s)
            || self.payment_status.as_deref() == Some("SUCCESSFUL_PAYMENT")
    }
}

/// Magma's GraphQL API, and Amboss's account API (login and keys).
#[derive(Debug, Clone)]
pub struct Magma {
    http: reqwest::Client,
    url: String,
    account_url: String,
    /// The last price asked (unix seconds, sats per dollar), for the page.
    price: std::sync::Arc<std::sync::Mutex<Option<(i64, u64)>>>,
}

/// How long the page shows a price before asking again.
const PRICE_TTL_SECS: i64 = 300;

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Amounts arrive as strings ("675063", sometimes "675063.0").
fn sats_of(v: &Value) -> Option<u64> {
    let s = text(v)?;
    s.parse::<u64>()
        .ok()
        .or_else(|| s.parse::<f64>().ok().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f as u64))
}

impl Magma {
    pub fn new(url: &str, account_url: &str) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("allod/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        Magma {
            http,
            url: url.to_string(),
            account_url: account_url.to_string(),
            price: Default::default(),
        }
    }

    /// One GraphQL call; `data` on success. Amboss answers errors with HTTP 200 and an
    /// `errors` list.
    async fn gql(
        &self,
        url: &str,
        bearer: Option<&str>,
        query: &str,
        variables: Value,
    ) -> Result<Value, GqlError> {
        Ok(self.gql_full(url, bearer, query, variables).await?.0)
    }

    /// [`Self::gql`], with the answer's headers.
    async fn gql_full(
        &self,
        url: &str,
        bearer: Option<&str>,
        query: &str,
        variables: Value,
    ) -> Result<(Value, reqwest::header::HeaderMap), GqlError> {
        let mut req = self.http.post(url).json(&json!({ "query": query, "variables": variables }));
        if let Some(b) = bearer {
            req = req.bearer_auth(b);
        }
        let res = req.send().await.map_err(|e| GqlError::Transport(e.without_url().to_string()))?;
        let status = res.status();
        let headers = res.headers().clone();
        let body: Value = res.json().await.unwrap_or(Value::Null);
        let message = body["errors"]
            .as_array()
            .and_then(|e| e.first())
            .and_then(|e| e["message"].as_str())
            .map(str::to_string);
        if let Some(m) = message {
            let lower = m.to_ascii_lowercase();
            return Err(if lower.contains("unauthorized") || lower.contains("unauthenticated") {
                GqlError::Unauthorized(m)
            } else if lower.contains("terms of service") {
                GqlError::Terms(m)
            } else {
                GqlError::Api(m)
            });
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(GqlError::Unauthorized("unauthorized".into()));
        }
        if !status.is_success() {
            return Err(GqlError::Transport(format!("HTTP {status}")));
        }
        match body.get("data") {
            Some(d) if !d.is_null() => Ok((d.clone(), headers)),
            _ => Err(GqlError::Transport("an answer without data".into())),
        }
    }

    /// Inbound sats one US dollar buys now (an estimate, not a quote).
    async fn sats_per_usd(&self) -> Result<u64, GqlError> {
        let d = self
            .gql(
                &self.url,
                None,
                "{ market { liquidity { liquidity_per_usd { sats } } } }",
                json!({}),
            )
            .await?;
        let p = sats_of(&d["market"]["liquidity"]["liquidity_per_usd"]["sats"])
            .filter(|s| *s > 0)
            .ok_or_else(|| GqlError::Transport("no price".into()))?;
        *self.price.lock().unwrap() = Some((now(), p));
        Ok(p)
    }

    /// The price as asked in the last few minutes, else asked now.
    async fn recent_sats_per_usd(&self) -> Result<u64, GqlError> {
        if let Some((at, p)) = *self.price.lock().unwrap() {
            if now() - at < PRICE_TTL_SECS {
                return Ok(p);
            }
        }
        self.sats_per_usd().await
    }

    /// Amboss's login challenge: (identifier, message for the node to sign).
    async fn login_challenge(&self) -> Result<(String, String), GqlError> {
        let d = self
            .gql(
                &self.account_url,
                None,
                "{ login { node_login { identifier message } } }",
                json!({}),
            )
            .await?;
        let c = &d["login"]["node_login"];
        match (text(&c["identifier"]), text(&c["message"])) {
            (Some(i), Some(m)) => Ok((i, m)),
            _ => Err(GqlError::Transport("no login challenge".into())),
        }
    }

    /// Exchanges the signed challenge for a short-lived session token.
    async fn node_login(&self, identifier: &str, signature: &str) -> Result<String, GqlError> {
        let d = self
            .gql(
                &self.account_url,
                None,
                "mutation Login($input: NodeLoginInput!) { public { node_login(input: $input) { jwt } } }",
                json!({ "input": { "identifier": identifier, "signature": signature } }),
            )
            .await?;
        text(&d["public"]["node_login"]["jwt"])
            .ok_or_else(|| GqlError::Api("the node login was refused".into()))
    }

    /// A new anonymous Amboss account: its session key.
    async fn create_session_account(&self) -> Result<String, GqlError> {
        let d = self
            .gql(
                &self.account_url,
                None,
                "mutation { public { session_login { create { account_id session_key } } } }",
                json!({}),
            )
            .await?;
        text(&d["public"]["session_login"]["create"]["session_key"])
            .ok_or_else(|| GqlError::Transport("no session key in the answer".into()))
    }

    /// Signs in to the anonymous account: its session token, which Amboss sets as a cookie.
    async fn session_login(&self, session_key: &str) -> Result<String, GqlError> {
        let (d, headers) = self
            .gql_full(
                &self.account_url,
                None,
                "mutation Login($input: SessionLoginInput!) { public { session_login { login(input: $input) { success } } } }",
                json!({ "input": { "session_key": session_key } }),
            )
            .await?;
        if d["public"]["session_login"]["login"]["success"] != json!(true) {
            return Err(GqlError::Unauthorized("the session login was refused".into()));
        }
        headers
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| {
                let (name, rest) = c.split_once('=')?;
                (name.trim() == SESSION_COOKIE)
                    .then(|| rest.split(';').next().unwrap_or_default().to_string())
            })
            .filter(|t| !t.is_empty())
            .ok_or_else(|| GqlError::Transport("no session token in the answer".into()))
    }

    /// A new API key on the logged-in account, valid `seconds`.
    async fn create_key(
        &self,
        jwt: &str,
        pubkey: Option<&str>,
        seconds: i64,
    ) -> Result<String, GqlError> {
        let mut input =
            json!({ "details": "Allod", "seconds": seconds, "notify_on_expiry": false });
        if let Some(p) = pubkey {
            input["pubkey"] = json!(p);
        }
        let d = self
            .gql(
                &self.account_url,
                Some(jwt),
                "mutation Key($input: ApiKeyInput!) { api_keys { create(input: $input) { token } } }",
                json!({ "input": input }),
            )
            .await?;
        text(&d["api_keys"]["create"]["token"])
            .ok_or_else(|| GqlError::Transport("no API key in the answer".into()))
    }

    async fn accept_terms(&self, key: &str) -> Result<(), GqlError> {
        let d = self
            .gql(
                &self.url,
                Some(key),
                "mutation { legal { accept(input: { terms_of_service: true }) { terms_of_service } } }",
                json!({}),
            )
            .await?;
        if d["legal"]["accept"]["terms_of_service"] == true {
            Ok(())
        } else {
            Err(GqlError::Api("the terms were not recorded as accepted".into()))
        }
    }

    async fn buy(
        &self,
        key: &str,
        connection_uri: &str,
        usd_cents: u64,
        private: bool,
        idempotency_key: &str,
    ) -> Result<Bought, GqlError> {
        let d = self
            .gql(
                &self.url,
                Some(key),
                "mutation Buy($input: LiquidityOrderInput!) { account { liquidity { buy(input: $input) { \
                 order { transaction_id } payment { lightning_invoice amount { sats } } } } } }",
                json!({ "input": {
                    "connection_uri": connection_uri,
                    "usd_cents": usd_cents.to_string(),
                    "idempotency_key": idempotency_key,
                    "options": { "private": private },
                } }),
            )
            .await?;
        let b = &d["account"]["liquidity"]["buy"];
        match (
            text(&b["order"]["transaction_id"]),
            text(&b["payment"]["lightning_invoice"]),
            sats_of(&b["payment"]["amount"]["sats"]),
        ) {
            (Some(order_id), Some(invoice), Some(sats)) => Ok(Bought { order_id, invoice, sats }),
            _ => Err(GqlError::Transport("the order came back without an invoice".into())),
        }
    }

    /// The order's state. An order placed with `account.liquidity.buy` is a transaction
    /// of the account; the marketplace order behind it may not be the account's to see
    /// (`get_order` answers "Order not found!"), so then the transaction tells whether it
    /// is paid or ended, and the node's channels whether it is open.
    async fn order(&self, key: &str, order_id: &str) -> Result<Remote, GqlError> {
        match self.market_order(key, order_id).await {
            Err(GqlError::Api(m)) if m.to_ascii_lowercase().contains("not found") => {
                self.transaction(key, order_id).await
            }
            r => r,
        }
    }

    async fn transaction(&self, key: &str, id: &str) -> Result<Remote, GqlError> {
        let d = self
            .gql(
                &self.url,
                Some(key),
                "query Tx($id: String!) { user { transactions { get_one(transaction_id: $id) { status } } } }",
                json!({ "id": id }),
            )
            .await?;
        let status = text(&d["user"]["transactions"]["get_one"]["status"])
            .ok_or_else(|| GqlError::Api(format!("order {id} not found")))?;
        Ok(Remote {
            status: match status.as_str() {
                "FAILED" => Some("TRANSACTION_FAILED".into()),
                "CANCELLED" => Some("TRANSACTION_CANCELLED".into()),
                _ => None,
            },
            payment_status: match status.as_str() {
                "CONFIRMED" => Some("SUCCESSFUL_PAYMENT".into()),
                "PENDING" => Some("PENDING_PAYMENT".into()),
                _ => None,
            },
            size_sat: None,
            seller_pubkey: None,
            seller_alias: None,
            seller_sockets: Vec::new(),
            channel_id: None,
            lease_blocks: None,
            fee_rate_cap_ppm: None,
            base_fee_cap_sat: None,
        })
    }

    async fn market_order(&self, key: &str, order_id: &str) -> Result<Remote, GqlError> {
        let d = self
            .gql(
                &self.url,
                Some(key),
                "query Order($id: String!) { user { market { orders { get_order(order_id: $id) { \
                 status payment_status channel_id amount { satoshi { sats } } \
                 source { pubkey alias sockets } promises { locked_min_block_length \
                 locked_fee_rate_cap { sats } locked_base_fee_cap { sats } } } } } } }",
                json!({ "id": order_id }),
            )
            .await?;
        let o = &d["user"]["market"]["orders"]["get_order"];
        if o.is_null() {
            return Err(GqlError::Api(format!("order {order_id} not found")));
        }
        let sockets = match &o["source"]["sockets"] {
            Value::String(s) => {
                s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
            }
            Value::Array(a) => a.iter().filter_map(text).collect(),
            _ => Vec::new(),
        };
        Ok(Remote {
            status: text(&o["status"]),
            payment_status: text(&o["payment_status"]),
            size_sat: sats_of(&o["amount"]["satoshi"]["sats"]),
            seller_pubkey: text(&o["source"]["pubkey"]).map(|p| p.to_ascii_lowercase()),
            seller_alias: text(&o["source"]["alias"]),
            seller_sockets: sockets,
            channel_id: text(&o["channel_id"]),
            lease_blocks: o["promises"]["locked_min_block_length"]
                .as_f64()
                .filter(|b| *b > 0.0)
                .map(|b| b as i64),
            fee_rate_cap_ppm: sats_of(&o["promises"]["locked_fee_rate_cap"]["sats"])
                .map(|v| v as i64),
            base_fee_cap_sat: sats_of(&o["promises"]["locked_base_fee_cap"]["sats"])
                .map(|v| v as i64),
        })
    }
}

/// A `liquidity_orders` row.
#[derive(Debug, Clone)]
struct Order {
    id: i64,
    order_id: Option<String>,
    connection_uri: String,
    private: bool,
    usd_cents: i64,
    est_size_sat: i64,
    size_sat: Option<i64>,
    invoice: Option<String>,
    invoice_sat: Option<i64>,
    payment_tx: Option<String>,
    paid_from: Option<String>,
    state: String,
    provider_status: Option<String>,
    seller_pubkey: Option<String>,
    seller_alias: Option<String>,
    user_channel_id: Option<String>,
    lease_blocks: Option<i64>,
    fee_rate_cap_ppm: Option<i64>,
    base_fee_cap_sat: Option<i64>,
    invoice_expires_at: Option<i64>,
    error: Option<String>,
    next_check_at: i64,
    paid_at: Option<i64>,
    opened_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    channel_ids_at_order: Option<String>,
}

const ORDER_COLS: &str =
    "SELECT id, order_id, connection_uri, CAST(private AS INTEGER) AS private, \
    usd_cents, est_size_sat, size_sat, invoice, invoice_sat, payment_tx, paid_from, state, provider_status, \
    seller_pubkey, seller_alias, user_channel_id, lease_blocks, fee_rate_cap_ppm, \
    base_fee_cap_sat, invoice_expires_at, error, next_check_at, paid_at, \
    opened_at, created_at, updated_at, channel_ids_at_order FROM liquidity_orders";

fn order_row(r: &AnyRow) -> Result<Order, sqlx::Error> {
    Ok(Order {
        id: r.try_get("id")?,
        order_id: r.try_get("order_id")?,
        connection_uri: r.try_get("connection_uri")?,
        private: r.try_get::<i64, _>("private")? != 0,
        usd_cents: r.try_get("usd_cents")?,
        est_size_sat: r.try_get("est_size_sat")?,
        size_sat: r.try_get("size_sat")?,
        invoice: r.try_get("invoice")?,
        invoice_sat: r.try_get("invoice_sat")?,
        payment_tx: r.try_get("payment_tx")?,
        paid_from: r.try_get("paid_from")?,
        state: r.try_get("state")?,
        provider_status: r.try_get("provider_status")?,
        seller_pubkey: r.try_get("seller_pubkey")?,
        seller_alias: r.try_get("seller_alias")?,
        user_channel_id: r.try_get("user_channel_id")?,
        lease_blocks: r.try_get("lease_blocks")?,
        fee_rate_cap_ppm: r.try_get("fee_rate_cap_ppm")?,
        base_fee_cap_sat: r.try_get("base_fee_cap_sat")?,
        invoice_expires_at: r.try_get("invoice_expires_at")?,
        error: r.try_get("error")?,
        next_check_at: r.try_get("next_check_at")?,
        paid_at: r.try_get("paid_at")?,
        opened_at: r.try_get("opened_at")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
        channel_ids_at_order: r.try_get("channel_ids_at_order")?,
    })
}

impl Order {
    fn view(&self) -> Value {
        json!({
            "id": self.id,
            "provider": PROVIDER,
            "provider_name": NAME,
            "order_id": self.order_id,
            "state": self.state,
            "provider_status": self.provider_status,
            "connection_uri": self.connection_uri,
            "private": self.private,
            "usd_cents": self.usd_cents,
            "est_size_sat": self.est_size_sat,
            "size_sat": self.size_sat,
            "invoice": self.invoice,
            "invoice_sat": self.invoice_sat,
            "payment_tx": self.payment_tx,
            "paid_from": self.paid_from,
            "seller_pubkey": self.seller_pubkey,
            "seller_alias": self.seller_alias,
            "user_channel_id": self.user_channel_id,
            "lease_blocks": self.lease_blocks,
            "fee_rate_cap_ppm": self.fee_rate_cap_ppm,
            "base_fee_cap_sat": self.base_fee_cap_sat,
            "invoice_expires_at": self.invoice_expires_at,
            // About when the seller may close: ten minutes a block from the opening.
            "lease_ends_at": self.opened_at.zip(self.lease_blocks).map(|(o, b)| o + b * 600),
            "error": self.error,
            "paid_at": self.paid_at,
            "opened_at": self.opened_at,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
        })
    }
}

/// US cents to ask for `size_sat` of inbound at `sats_per_usd`, at least Magma's minimum.
pub fn usd_cents_for(size_sat: u64, sats_per_usd: u64) -> u64 {
    let cents = (size_sat as u128 * 100).div_ceil(sats_per_usd.max(1) as u128);
    (cents as u64).max(MIN_USD_CENTS)
}

/// The inbound size `usd_cents` buys at `sats_per_usd`.
pub fn size_for(usd_cents: u64, sats_per_usd: u64) -> u64 {
    (usd_cents as u128 * sats_per_usd as u128 / 100) as u64
}

/// The wait before the next check after `failures` failures in a row.
fn backoff(failures: i64) -> i64 {
    let n = failures.clamp(1, 10) - 1;
    (CHECK_EVERY_SECS << n).min(RETRY_MAX_SECS)
}

fn random_key() -> String {
    let b: [u8; 16] = rand::random();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl DomainService {
    async fn magma_account(&self) -> Result<Account, DomainError> {
        Ok(self
            .db
            .config_get(CONFIG_KEY)
            .await?
            .and_then(|e| serde_json::from_str(&e.value).ok())
            .unwrap_or_default())
    }

    async fn save_magma_account(&self, a: &Account) -> Result<(), DomainError> {
        let v = serde_json::to_string(a).map_err(|e| DomainError::Internal(e.to_string()))?;
        self.db.config_set(CONFIG_KEY, &v, false).await?;
        Ok(())
    }

    fn node(&self) -> Result<std::sync::Arc<dyn allod_ln::LightningBackend>, DomainError> {
        self.wallet
            .get()
            .map(|w| w.node().clone())
            .ok_or_else(|| DomainError::Conflict("the wallet is not running yet".into()))
    }

    /// The API key: the saved one while it is valid, else a new one (node login).
    async fn amboss_key(&self, fresh: bool) -> Result<String, DomainError> {
        let mut account = self.magma_account().await?;
        if !fresh {
            let valid = account.key_expires_at.is_some_and(|e| e - now() > KEY_RENEW_BEFORE_SECS);
            if let (true, Some(k)) = (valid, self.secrets.read(KEY_SECRET)?) {
                return Ok(k.to_string());
            }
        }
        let key = match self.secrets.read(SESSION_SECRET)? {
            Some(session) => self.session_key_for(&session).await?,
            None => match self.node_key_for().await {
                Ok(key) => key,
                // Amboss signs in only nodes with a public channel in its graph: a node
                // buying its first channel has none.
                Err(DomainError::BadRequest(m)) => {
                    tracing::info!(
                        "magma: Amboss refused the node login ({m}); using an anonymous Amboss account"
                    );
                    let session = self.magma.create_session_account().await?;
                    self.secrets.write(SESSION_SECRET, &session)?;
                    self.session_key_for(&session).await?
                }
                Err(e) => return Err(e),
            },
        };
        self.secrets.write(KEY_SECRET, &key)?;
        account.key_expires_at = Some(now() + KEY_LIFETIME_SECS);
        self.save_magma_account(&account).await?;
        Ok(key)
    }

    /// A key on the account of the node key.
    async fn node_key_for(&self) -> Result<String, DomainError> {
        let node = self.node()?;
        let pubkey = node
            .node_info()
            .await
            .map_err(|e| DomainError::Upstream(format!("the Lightning node: {e}")))?
            .summary
            .pubkey;
        let (identifier, message) = self.magma.login_challenge().await?;
        let signature = node.sign_message(message.as_bytes()).await.map_err(|e| {
            DomainError::Upstream(format!("the node could not sign in to Amboss: {e}"))
        })?;
        let jwt = self.magma.node_login(&identifier, &signature).await?;
        let key = self.magma.create_key(&jwt, Some(&pubkey), KEY_LIFETIME_SECS).await?;
        tracing::info!("magma: signed in to Amboss with the node key and made an API key");
        Ok(key)
    }

    /// A key on the anonymous account.
    async fn session_key_for(&self, session: &str) -> Result<String, DomainError> {
        let jwt = self.magma.session_login(session).await?;
        let key = self.magma.create_key(&jwt, None, KEY_LIFETIME_SECS).await?;
        tracing::info!("magma: signed in to Allod's anonymous Amboss account and made an API key");
        Ok(key)
    }

    /// Runs `f` with the API key; once more with a new key when Amboss refuses it.
    async fn with_key<T, F, Fut>(&self, f: F) -> Result<T, DomainError>
    where
        F: Fn(String) -> Fut,
        Fut: std::future::Future<Output = Result<T, GqlError>>,
    {
        let key = self.amboss_key(false).await?;
        match f(key).await {
            Err(GqlError::Unauthorized(_)) => Ok(f(self.amboss_key(true).await?).await?),
            r => Ok(r?),
        }
    }

    /// The address Magma's seller connects to: `pubkey@host:port`, from the chosen
    /// Connectivity (the clearnet path first, else the onion). `Err`: the reason there is
    /// none.
    pub(super) async fn magma_connection_uri(&self) -> Result<String, String> {
        let c = self.ensure_connectivity().await.map_err(|e| e.to_string())?;
        let gateways = store::list_gateways(&self.pool).await.map_err(|e| e.to_string())?;
        let plan = self.plan(&c, &gateways);
        let address = plan.clearnet.or(plan.onion).ok_or_else(|| {
            if c.tor || c.clearnet != Clearnet::None {
                "the node's address is not ready yet (Settings → Lightning → Connectivity)".to_string()
            } else {
                "the seller has to connect to your node, and it is private: turn on Tor or an internet path in Settings → Lightning → Connectivity".to_string()
            }
        })?;
        let node = self.node().map_err(|e| e.to_string())?;
        let info = node.node_info().await.map_err(|e| format!("the Lightning node: {e}"))?;
        Ok(format!("{}@{address}", info.summary.pubkey))
    }

    /// Whether ldk-node would take a public channel: it needs an alias and an address,
    /// else it refuses announced channels.
    async fn may_announce(&self) -> bool {
        let Ok(node) = self.node() else { return false };
        node.node_info().await.is_ok_and(|i| {
            i.alias.as_deref().is_some_and(|a| !a.trim().is_empty())
                && !(i.announcement_addresses.is_empty() && i.listening_addresses.is_empty())
        })
    }

    async fn on_mainnet(&self) -> Result<bool, DomainError> {
        let info = self
            .node()?
            .node_info()
            .await
            .map_err(|e| DomainError::Upstream(format!("the Lightning node: {e}")))?;
        Ok(info.network == Some(allod_types::Network::Bitcoin))
    }

    /// Settings → Lightning → Liquidity → Buy inbound channel.
    pub async fn magma_view(&self) -> Result<Value, DomainError> {
        let mainnet = self.on_mainnet().await?;
        let uri = self.magma_connection_uri().await;
        let reach = self.status.lock().unwrap().lightning.clone();
        let account = self.magma_account().await?;
        let sats_per_usd = if mainnet { self.magma.recent_sats_per_usd().await.ok() } else { None };
        let min_size = sats_per_usd.map(|p| size_for(MIN_USD_CENTS, p));
        // What Main could pay over Lightning now: a node without channels (buying its
        // first) cannot, so the page offers another wallet.
        let main_balance_sat = match self.wallet.get() {
            Some(w) => w.balance(None).await.ok().map(|m| m.max(0) / 1000),
            None => None,
        };
        let outbound_sat = match self.node() {
            Ok(n) => n.list_channels().await.ok().map(|cs| {
                cs.iter().filter(|c| c.is_usable).map(|c| c.outbound_capacity_msat).sum::<u64>()
                    / 1000
            }),
            Err(_) => None,
        };
        // What a dollar costs in sats now, for the page to show the price in sats too.
        let dollar_sat = match self.btc_price("USD").await {
            Ok(p) if p > 0.0 => Some((1e8 / p).round() as u64),
            _ => None,
        };
        Ok(json!({
            "provider": PROVIDER,
            "name": NAME,
            "terms_url": TERMS_URL,
            "mainnet": mainnet,
            "connection_uri": uri.as_ref().ok(),
            "connection_error": uri.as_ref().err(),
            "reach": reach,
            "may_announce": self.may_announce().await,
            "terms_accepted": account.terms_accepted_at.is_some(),
            "sats_per_usd": sats_per_usd,
            "min_usd_cents": MIN_USD_CENTS,
            "min_size_sat": min_size,
            "max_size_sat": MAX_ORDER_SAT,
            "main_balance_sat": main_balance_sat,
            "outbound_sat": outbound_sat,
            "dollar_sat": dollar_sat,
            "orders": self.liquidity_orders().await?,
        }))
    }

    /// The anonymous Amboss session key, masked by default and owner-only when revealed.
    pub fn magma_session(&self, reveal: bool) -> Result<Value, DomainError> {
        let Some(session) = self.secrets.read(SESSION_SECRET)? else {
            return Ok(json!({ "available": false, "session": Value::Null }));
        };
        Ok(
            json!({ "available": true, "session": if reveal { json!(session.as_str()) } else { json!("******") }, "revealed": reveal }),
        )
    }

    pub async fn liquidity_orders(&self) -> Result<Vec<Value>, DomainError> {
        let rows = sqlx::query(&format!("{ORDER_COLS} ORDER BY id DESC LIMIT 50"))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(|r| order_row(r).map(|o| o.view()).map_err(DomainError::from)).collect()
    }

    async fn liquidity_order(&self, id: i64) -> Result<Order, DomainError> {
        let r = sqlx::query(&format!("{ORDER_COLS} WHERE id = $1"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| DomainError::NotFound("no such order".into()))?;
        Ok(order_row(&r)?)
    }

    pub async fn liquidity_order_view(&self, id: i64) -> Result<Value, DomainError> {
        Ok(self.liquidity_order(id).await?.view())
    }

    /// Orders an inbound channel of about `size_sat` at Magma; nothing is paid yet. The
    /// answer carries the invoice's amount for the owner to confirm.
    pub async fn magma_buy(
        &self,
        size_sat: u64,
        private: Option<bool>,
        accept_terms: bool,
    ) -> Result<Value, DomainError> {
        let _g = self.liquidity_lock.lock().await;
        if !self.on_mainnet().await? {
            return Err(DomainError::Conflict("Magma sells channels on mainnet only".into()));
        }
        let uri = self.magma_connection_uri().await.map_err(DomainError::Conflict)?;
        let may_announce = self.may_announce().await;
        let private = private.unwrap_or(!may_announce);
        if !private && !may_announce {
            return Err(DomainError::BadRequest(
                "the node announces no name and address, so it refuses public channels: order a private one".into(),
            ));
        }
        let sats_per_usd = self.magma.sats_per_usd().await?;
        let usd_cents = usd_cents_for(size_sat, sats_per_usd);
        let est = size_for(usd_cents, sats_per_usd);
        if est > MAX_ORDER_SAT {
            return Err(DomainError::BadRequest(format!(
                "at most {MAX_ORDER_SAT} sats: the node takes no larger channel"
            )));
        }
        let mut account = self.magma_account().await?;
        if account.terms_accepted_at.is_none() {
            if !accept_terms {
                return Err(DomainError::Conflict(
                    "accept Amboss's Terms of Service to order".into(),
                ));
            }
            let magma = &self.magma;
            self.with_key(|k| async move { magma.accept_terms(&k).await }).await?;
            account = self.magma_account().await?;
            account.terms_accepted_at = Some(now());
            self.save_magma_account(&account).await?;
        }
        let idem = random_key();
        let t = now();
        let channel_ids_at_order = serde_json::to_string(
            &self
                .node()
                .map_err(|e| DomainError::Conflict(e.to_string()))?
                .list_channels()
                .await
                .map_err(|e| DomainError::Conflict(format!("the Lightning node: {e}")))?
                .into_iter()
                .map(|c| c.user_channel_id)
                .collect::<Vec<_>>(),
        )
        .map_err(|e| DomainError::Conflict(format!("channel snapshot: {e}")))?;
        let id: i64 = sqlx::query(
            "INSERT INTO liquidity_orders (provider, idempotency_key, connection_uri, private, \
             usd_cents, est_size_sat, channel_ids_at_order, state, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'ordering', $8, $8) RETURNING id",
        )
        .bind(PROVIDER)
        .bind(&idem)
        .bind(&uri)
        .bind(private)
        .bind(usd_cents as i64)
        .bind(est as i64)
        .bind(channel_ids_at_order)
        .bind(t)
        .fetch_one(&self.pool)
        .await?
        .try_get("id")?;
        let magma = &self.magma;
        let bought = self
            .with_key(|k| {
                let (uri, idem) = (uri.clone(), idem.clone());
                async move { magma.buy(&k, &uri, usd_cents, private, &idem).await }
            })
            .await;
        let bought = match bought {
            Ok(b) => b,
            Err(e) => {
                if matches!(&e, DomainError::Conflict(m) if m.contains("Terms of Service")) {
                    account.terms_accepted_at = None;
                    let _ = self.save_magma_account(&account).await;
                }
                self.end_order(id, "failed", Some(&e.to_string())).await?;
                return Err(e);
            }
        };
        let expires_at = match self.check_invoice(&bought, usd_cents).await {
            Ok(at) => at,
            Err(e) => {
                sqlx::query(
                    "UPDATE liquidity_orders SET order_id = $1, state = 'failed', error = $2, \
                 updated_at = $3 WHERE id = $4",
                )
                .bind(&bought.order_id)
                .bind(&e)
                .bind(now())
                .bind(id)
                .execute(&self.pool)
                .await?;
                return Err(DomainError::Upstream(e));
            }
        };
        sqlx::query(
            "UPDATE liquidity_orders SET order_id = $1, invoice = $2, invoice_sat = $3, \
             invoice_expires_at = $4, state = 'awaiting_payment', next_check_at = $5, \
             updated_at = $5 WHERE id = $6",
        )
        .bind(&bought.order_id)
        .bind(&bought.invoice)
        .bind(bought.sats as i64)
        .bind(expires_at)
        .bind(now())
        .bind(id)
        .execute(&self.pool)
        .await?;
        // The seller accepted before Magma made the invoice, so its promises (how long the
        // channel stays open, its fee caps) are known: shown before the owner pays.
        if let Ok(o) = self.liquidity_order(id).await {
            match self.remote(&o).await {
                Ok(r) => {
                    let _ = self.store_remote(id, &r).await;
                }
                Err(e) => tracing::debug!(order = id, "magma: the order's terms: {e}"),
            }
        }
        tracing::info!(order = id, magma = %bought.order_id, sats = bought.sats, usd_cents, "magma: ordered an inbound channel");
        self.liquidity_order_view(id).await
    }

    /// The invoice is for this node's network, asks exactly what Magma said, has not
    /// expired, and is not far above the order's dollars at the exchange rate. `Ok`: when
    /// it expires.
    async fn check_invoice(&self, b: &Bought, usd_cents: u64) -> Result<i64, String> {
        let node = self.node().map_err(|e| e.to_string())?;
        let d = node
            .decode_invoice(&b.invoice)
            .await
            .map_err(|e| format!("Magma's invoice cannot be read: {e}"))?;
        if d.network != "bitcoin" {
            return Err(format!("Magma's invoice is for {}, not mainnet", d.network));
        }
        if d.amount_msat != Some(b.sats.saturating_mul(1000)) {
            return Err("Magma's invoice asks another amount than its order".into());
        }
        if d.is_expired {
            return Err("Magma's invoice has already expired".into());
        }
        if let Ok(price) = self.btc_price("USD").await {
            let fair = usd_cents as f64 / 100.0 / price * 100_000_000.0;
            if b.sats as f64 > fair * RATE_TOLERANCE + 1_000.0 {
                return Err(format!(
                    "Magma asks {} sats for ${:.2}, more than the exchange rate allows ({:.0} sats)",
                    b.sats,
                    usd_cents as f64 / 100.0,
                    fair
                ));
            }
        }
        Ok(d.timestamp.saturating_add(d.expiry_secs) as i64)
    }

    async fn end_order(
        &self,
        id: i64,
        state: &str,
        error: Option<&str>,
    ) -> Result<(), DomainError> {
        sqlx::query(
            "UPDATE liquidity_orders SET state = $1, error = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(state)
        .bind(error)
        .bind(now())
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The owner confirmed: Main pays the order's invoice. The payment is a hold invoice
    /// that stays pending until the channel opens, so it is sent in the background; the
    /// order shows `paying`, then `paid`.
    pub async fn liquidity_pay(
        self: &std::sync::Arc<Self>,
        id: i64,
        confirm_sat: u64,
    ) -> Result<Value, DomainError> {
        let _g = self.liquidity_lock.lock().await;
        let o = self.liquidity_order(id).await?;
        if o.state != "awaiting_payment" {
            return Err(DomainError::Conflict(format!(
                "the order is {}, not waiting for payment",
                o.state
            )));
        }
        let (Some(invoice), Some(sats)) = (o.invoice.clone(), o.invoice_sat) else {
            return Err(DomainError::Conflict("the order has no invoice".into()));
        };
        if confirm_sat != sats as u64 {
            return Err(DomainError::Conflict(format!(
                "the invoice asks {sats} sats, not the {confirm_sat} confirmed"
            )));
        }
        // Paid from another wallet already (Magma holds the payment): Main pays nothing.
        if let Ok(r) = self.remote(&o).await {
            self.store_remote(id, &r).await.map_err(DomainError::Upstream)?;
            if r.paid() {
                self.magma_saw_payment(&o).await.map_err(DomainError::Upstream)?;
                return self.liquidity_order_view(id).await;
            }
        }
        let node = self.node()?;
        if node.decode_invoice(&invoice).await.is_ok_and(|d| d.is_expired) {
            self.end_order(id, "expired", Some("the invoice expired before it was paid")).await?;
            return Err(DomainError::Conflict("the invoice has expired: order again".into()));
        }
        // An earlier attempt may have reached the node: never pay twice.
        match self
            .sent_state(o.payment_tx.as_deref(), &invoice)
            .await
            .map_err(DomainError::Upstream)?
        {
            Sent::Yes(tx) => {
                self.mark_paid(id, &tx.public_id).await?;
                return self.liquidity_order_view(id).await;
            }
            Sent::No | Sent::Failed(_) => {}
        }
        if self.main_short(sats as u64 * 1000).await.map_err(DomainError::Upstream)? {
            return Err(DomainError::Conflict(format!(
                "Main does not have the {sats} sats it costs (plus the routing fee reserve)"
            )));
        }
        sqlx::query(
            "UPDATE liquidity_orders SET state = 'paying', error = NULL, payment_tx = NULL, \
             next_check_at = $1, updated_at = $1 WHERE id = $2 AND state = 'awaiting_payment'",
        )
        .bind(now())
        .bind(id)
        .execute(&self.pool)
        .await?;
        let this = self.clone();
        let size = o.size_sat.unwrap_or(o.est_size_sat);
        tokio::spawn(async move {
            let comment = format!("Inbound channel of about {size} sats");
            match this.send_invoice(&invoice, NAME, &comment).await {
                Ok(tx) => {
                    if let Err(e) = this.mark_paid(id, &tx).await {
                        tracing::warn!(order = id, error = %e, "magma: recording the payment failed");
                    }
                }
                // Refused before anything was sent: the owner may try again.
                Err(WalletError::InsufficientBalance) => {
                    let _ = sqlx::query(
                        "UPDATE liquidity_orders SET state = 'awaiting_payment', error = $1, \
                         updated_at = $2 WHERE id = $3 AND state = 'paying'",
                    )
                    .bind("Main does not have enough sats")
                    .bind(now())
                    .bind(id)
                    .execute(&this.pool)
                    .await;
                }
                // The outcome is unknown: the follow-up finds the payment, or calls it
                // not started after a while.
                Err(e) => {
                    tracing::warn!(order = id, error = %e, "magma: paying the order");
                    let _ = sqlx::query(
                        "UPDATE liquidity_orders SET error = $1, updated_at = $2 WHERE id = $3",
                    )
                    .bind(format!("paying: {e}"))
                    .bind(now())
                    .bind(id)
                    .execute(&this.pool)
                    .await;
                }
            }
            this.wake.notify_one();
        });
        self.liquidity_order_view(id).await
    }

    async fn mark_paid(&self, id: i64, tx: &str) -> Result<(), DomainError> {
        let t = now();
        sqlx::query(
            "UPDATE liquidity_orders SET state = 'paid', payment_tx = $1, paid_from = 'main', error = NULL, \
             paid_at = COALESCE(paid_at, $2), next_check_at = $2, updated_at = $2 \
             WHERE id = $3 AND state IN ('awaiting_payment', 'paying', 'paid')",
        )
        .bind(tx)
        .bind(t)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Magma holds the order's payment while Allod waited for one: Main's, if the wallet
    /// sent one for the invoice (from Send, say), else another wallet's. Either way the
    /// seller is paid only once the channel is open; Main's ledger moves only for its own.
    async fn magma_saw_payment(&self, o: &Order) -> Result<(), String> {
        let invoice = o.invoice.as_deref().unwrap_or_default();
        if let Sent::Yes(tx) = self.sent_state(None, invoice).await? {
            return self.mark_paid(o.id, &tx.public_id).await.map_err(|e| e.to_string());
        }
        let t = now();
        sqlx::query(
            "UPDATE liquidity_orders SET state = 'paid', paid_from = 'external', payment_tx = NULL, \
             error = NULL, paid_at = COALESCE(paid_at, $1), next_check_at = $1, updated_at = $1 \
             WHERE id = $2 AND state = 'awaiting_payment'",
        )
        .bind(t)
        .bind(o.id)
        .execute(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        tracing::info!(order = o.id, "magma: the order was paid from another wallet");
        Ok(())
    }

    /// Drops an order not paid yet (Magma lets its invoice expire).
    pub async fn liquidity_cancel(&self, id: i64) -> Result<Value, DomainError> {
        let _g = self.liquidity_lock.lock().await;
        let o = self.liquidity_order(id).await?;
        if !matches!(o.state.as_str(), "awaiting_payment" | "ordering") {
            return Err(DomainError::Conflict(format!(
                "the order is {}: it cannot be canceled",
                o.state
            )));
        }
        self.end_order(id, "canceled", None).await?;
        self.liquidity_order_view(id).await
    }

    /// Orders called expired in the last two weeks are asked of Magma once more: an
    /// earlier Allod called an order expired when its invoice expired and Magma could not
    /// be asked, though another wallet had paid it. One Magma reports paid is followed
    /// again; the others are not asked again (`next_check_at` -1).
    async fn recheck_expired(&self) {
        let t = now();
        let Ok(rows) = sqlx::query(&format!(
            "{ORDER_COLS} WHERE state = 'expired' AND order_id IS NOT NULL AND next_check_at >= 0 \
             AND next_check_at <= $1 AND updated_at > $2 ORDER BY id"
        ))
        .bind(t)
        .bind(t - 14 * 86_400)
        .fetch_all(&self.pool)
        .await
        else {
            return;
        };
        for o in rows.iter().filter_map(|r| order_row(r).ok()) {
            let next = match self.remote(&o).await {
                Ok(r) if r.paid() => {
                    tracing::info!(
                        order = o.id,
                        "magma: an order called expired was paid: following it again"
                    );
                    let _ = self.store_remote(o.id, &r).await;
                    let _ = sqlx::query(
                        "UPDATE liquidity_orders SET state = 'awaiting_payment' WHERE id = $1 AND state = 'expired'",
                    )
                    .bind(o.id)
                    .execute(&self.pool)
                    .await;
                    let o = Order { state: "awaiting_payment".into(), ..o.clone() };
                    if let Err(e) = self.magma_saw_payment(&o).await {
                        tracing::warn!(order = o.id, error = %e, "magma: an order paid after all");
                    }
                    t
                }
                Ok(_) => -1,
                Err(e) => {
                    tracing::debug!(order = o.id, error = %e, "magma: asking about an expired order");
                    t + RETRY_MAX_SECS
                }
            };
            let _ = sqlx::query(
                "UPDATE liquidity_orders SET next_check_at = $1 WHERE id = $2 AND state = 'expired'",
            )
            .bind(next)
            .bind(o.id)
            .execute(&self.pool)
            .await;
        }
    }

    /// Follows every order not finished (from the background loop).
    pub(super) async fn liquidity_upkeep(&self) {
        let Ok(_g) = self.liquidity_lock.try_lock() else { return };
        self.recheck_expired().await;
        let list = format!(
            "{ORDER_COLS} WHERE state IN ({}) ORDER BY id",
            ACTIVE.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", ")
        );
        let Ok(rows) = sqlx::query(&list).fetch_all(&self.pool).await else { return };
        let orders: Vec<Order> = rows.iter().filter_map(|r| order_row(r).ok()).collect();
        let active = !orders.is_empty();
        let t = now();
        for o in orders {
            if o.next_check_at > t {
                continue;
            }
            let (next, failures) = match self.follow(&o).await {
                Ok(wait) => (now() + wait, 0),
                Err(e) => {
                    let f = self.order_failures(o.id) + 1;
                    tracing::warn!(order = o.id, error = %e, failures = f, "magma: following the order");
                    let _ = sqlx::query("UPDATE liquidity_orders SET error = $1 WHERE id = $2")
                        .bind(&e)
                        .bind(o.id)
                        .execute(&self.pool)
                        .await;
                    (now() + backoff(f), f)
                }
            };
            self.set_order_failures(o.id, failures);
            let _ = sqlx::query("UPDATE liquidity_orders SET next_check_at = $1 WHERE id = $2")
                .bind(next)
                .bind(o.id)
                .execute(&self.pool)
                .await;
        }
        self.liquidity_active.store(active, std::sync::atomic::Ordering::Relaxed);
    }

    fn order_failures(&self, id: i64) -> i64 {
        self.liquidity_failures.lock().unwrap().get(&id).copied().unwrap_or(0)
    }

    fn set_order_failures(&self, id: i64, n: i64) {
        let mut m = self.liquidity_failures.lock().unwrap();
        if n == 0 {
            m.remove(&id);
        } else {
            m.insert(id, n);
        }
    }

    /// One look at one order; `Ok`: seconds until the next look.
    async fn follow(&self, o: &Order) -> Result<i64, String> {
        match o.state.as_str() {
            // The process stopped while Magma was asked: whether it took the order is not
            // known, and nothing was paid. Its invoice, if any, expires unpaid.
            "ordering" => {
                if now() - o.created_at > 120 {
                    self.end_order(
                        o.id,
                        "failed",
                        Some("the order was interrupted before Magma answered"),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                }
                Ok(CHECK_EVERY_SECS)
            }
            // The owner may pay from another wallet (the node's first channel cannot be
            // paid from Main): Magma tells when it holds the payment.
            "awaiting_payment" => {
                let invoice = o.invoice.as_deref().unwrap_or_default();
                let node = self.node().map_err(|e| e.to_string())?;
                let expired = node.decode_invoice(invoice).await.is_ok_and(|d| d.is_expired);
                let ended = |e: DomainError| e.to_string();
                match self.remote(o).await {
                    Ok(r) => {
                        self.store_remote(o.id, &r).await?;
                        if let Some(s) = r.status.as_deref().filter(|s| FAILED_STATES.contains(s)) {
                            self.end_order(o.id, "failed", Some(&failure_text(s)))
                                .await
                                .map_err(ended)?;
                        } else if r.paid() {
                            self.magma_saw_payment(o).await?;
                        } else if expired {
                            self.end_order(
                                o.id,
                                "expired",
                                Some("the invoice expired before it was paid"),
                            )
                            .await
                            .map_err(ended)?;
                        }
                    }
                    // Not even an expired invoice ends the order before Magma says it is
                    // unpaid: it may have been paid before it expired (only Magma knows of
                    // another wallet's payment).
                    Err(e) => return Err(e),
                }
                Ok(CHECK_PAYMENT_SECS)
            }
            "paying" => {
                let invoice = o.invoice.as_deref().unwrap_or_default();
                match self.sent_state(o.payment_tx.as_deref(), invoice).await? {
                    Sent::Yes(tx) => {
                        self.mark_paid(o.id, &tx.public_id).await.map_err(|e| e.to_string())?;
                    }
                    Sent::Failed(reason) => self.payment_failed(o, &reason).await?,
                    Sent::No if now() - o.updated_at > PAYMENT_LOST_SECS => {
                        self.payment_failed(o, "the payment did not start").await?
                    }
                    Sent::No => {}
                }
                Ok(CHECK_EVERY_SECS)
            }
            "paid" => self.follow_paid(o).await,
            _ => Ok(CHECK_AWAITING_SECS),
        }
    }

    /// Main's payment failed (or the seller let the hold invoice expire): the order can be
    /// paid again while its invoice is valid, unless Magma ended it.
    async fn payment_failed(&self, o: &Order, reason: &str) -> Result<(), String> {
        let r = self.remote(o).await.ok();
        if let Some(r) = &r {
            self.store_remote(o.id, r).await?;
        }
        let ended = r
            .as_ref()
            .and_then(|r| r.status.clone())
            .filter(|s| FAILED_STATES.contains(&s.as_str()));
        let expired = match self.node() {
            Ok(n) => n
                .decode_invoice(o.invoice.as_deref().unwrap_or_default())
                .await
                .is_ok_and(|d| d.is_expired),
            Err(_) => false,
        };
        let (state, error) = match ended {
            Some(s) => ("failed", format!("{}; the payment came back to Main", failure_text(&s))),
            None if expired => {
                ("expired", format!("the payment failed ({reason}) and the invoice has expired"))
            }
            None => ("awaiting_payment", format!("the payment failed: {reason}")),
        };
        sqlx::query(
            "UPDATE liquidity_orders SET state = $1, error = $2, payment_tx = NULL, updated_at = $3 \
             WHERE id = $4",
        )
        .bind(state)
        .bind(error)
        .bind(now())
        .bind(o.id)
        .execute(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn follow_paid(&self, o: &Order) -> Result<i64, String> {
        let invoice = o.invoice.as_deref().unwrap_or_default();
        // Another wallet's payment: nothing of Main's to follow, Magma's word is all there is.
        let external = o.paid_from.as_deref() == Some("external");
        let sent = if external {
            Sent::No
        } else {
            self.sent_state(o.payment_tx.as_deref(), invoice).await?
        };
        if let Sent::Failed(reason) = &sent {
            self.payment_failed(o, reason).await?;
            return Ok(CHECK_EVERY_SECS);
        }
        let r = self.remote(o).await?;
        self.store_remote(o.id, &r).await?;
        let status = r.status.as_deref().unwrap_or_default();
        if FAILED_STATES.contains(&status) {
            // The hold invoice is canceled: the wallet sees the payment fail and gives the
            // sats back to Main. Nothing is marked here before the node says so.
            let mut why = failure_text(status);
            if status.starts_with("TRANSACTION_") {
                // Magma shows no more than that: whether the payment comes back is Amboss's.
                why.push_str(&format!(
                    "; if the payment shows as completed in the wallet that paid, ask Amboss \
                     support about order {}",
                    o.order_id.as_deref().unwrap_or_default()
                ));
            } else if external {
                why.push_str("; the wallet that paid gets its sats back");
            }
            self.end_order(o.id, "failed", Some(&why)).await.map_err(|e| e.to_string())?;
            return Ok(CHECK_EVERY_SECS);
        }
        let node = self.node().map_err(|e| e.to_string())?;
        // Magma shows no seller (only the order's transaction): the order is open once the
        // node has a new inbound channel of about its size.
        let payment_settled = external || matches!(&sent, Sent::Yes(tx) if tx.state == "SETTLED");
        if r.seller_pubkey.is_none() && o.seller_pubkey.is_none() && !OPEN_STATES.contains(&status)
        {
            if payment_settled {
                if let Some(channel) = self.match_channel_by_size(o).await? {
                    return self.opened(o, Some(channel)).await;
                }
            }
            return Ok(CHECK_EVERY_SECS);
        }
        // While the seller has to open: be connected to it, if it published an address.
        if !OPEN_STATES.contains(&status) {
            if let (Some(pk), Some(socket)) = (r.seller_pubkey.as_deref(), r.seller_sockets.first())
            {
                let connected = node
                    .list_peers()
                    .await
                    .map(|p| p.iter().any(|p| p.node_id == pk && p.is_connected))
                    .unwrap_or(false);
                if !connected {
                    let _ = node.connect_peer(pk, socket, false).await;
                }
            }
            return Ok(CHECK_EVERY_SECS);
        }
        // Open: link it to the node's channel from the seller.
        let channel = match r.seller_pubkey.as_deref().or(o.seller_pubkey.as_deref()) {
            Some(pk) => self.match_channel(o, pk).await?,
            None => self.match_channel_by_size(o).await?,
        };
        let settled = matches!(&sent, Sent::Yes(tx) if tx.state == "SETTLED");
        if channel.is_none() && !settled && !external {
            // Magma says open, but neither the node nor the payment shows it yet.
            return Ok(CHECK_EVERY_SECS);
        }
        if !settled && !external {
            return Ok(CHECK_EVERY_SECS);
        }
        self.opened(o, channel).await
    }

    async fn opened(&self, o: &Order, channel: Option<String>) -> Result<i64, String> {
        let t = now();
        sqlx::query(
            "UPDATE liquidity_orders SET state = 'open', user_channel_id = $1, error = NULL, \
             opened_at = $2, updated_at = $2 WHERE id = $3",
        )
        .bind(channel)
        .bind(t)
        .bind(o.id)
        .execute(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        tracing::info!(order = o.id, "magma: the inbound channel is open");
        Ok(CHECK_AWAITING_SECS)
    }

    /// The node's channel from `seller` that no other order claims, nearest the size.
    async fn match_channel(&self, o: &Order, seller: &str) -> Result<Option<String>, String> {
        let node = self.node().map_err(|e| e.to_string())?;
        let channels =
            node.list_channels().await.map_err(|e| format!("the Lightning node: {e}"))?;
        let taken: Vec<String> = sqlx::query_scalar(
            "SELECT user_channel_id FROM liquidity_orders WHERE user_channel_id IS NOT NULL AND id <> $1",
        )
        .bind(o.id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        let size = o.size_sat.unwrap_or(o.est_size_sat).max(0) as u64;
        Ok(channels
            .into_iter()
            .filter(|c| c.counterparty_node_id.eq_ignore_ascii_case(seller) && !c.is_outbound)
            .filter(|c| !taken.contains(&c.user_channel_id))
            .min_by_key(|c| c.capacity_sat.abs_diff(size))
            .map(|c| c.user_channel_id))
    }

    /// A new inbound channel no other order claims, of about the order's size: for an
    /// order whose seller Magma does not show. The size ordered is Magma's estimate at its
    /// price then; the seller it matches sets the real one (seen: 74% of the estimate), so
    /// half to twice the estimate counts, the nearest first.
    async fn match_channel_by_size(&self, o: &Order) -> Result<Option<String>, String> {
        let node = self.node().map_err(|e| e.to_string())?;
        let channels =
            node.list_channels().await.map_err(|e| format!("the Lightning node: {e}"))?;
        let taken: Vec<String> = sqlx::query_scalar(
            "SELECT user_channel_id FROM liquidity_orders WHERE user_channel_id IS NOT NULL AND id <> $1",
        )
        .bind(o.id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        let Some(snapshot) = o.channel_ids_at_order.as_deref() else {
            return Ok(None);
        };
        let existing: Vec<String> = serde_json::from_str(snapshot).map_err(|e| e.to_string())?;
        let size = o.size_sat.unwrap_or(o.est_size_sat).max(0) as u64;
        Ok(channels
            .into_iter()
            .filter(|c| !c.is_outbound && !taken.contains(&c.user_channel_id))
            .filter(|c| !existing.contains(&c.user_channel_id))
            .filter(|c| c.capacity_sat * 2 >= size && c.capacity_sat <= size * 2)
            .min_by_key(|c| c.capacity_sat.abs_diff(size))
            .map(|c| c.user_channel_id))
    }

    async fn remote(&self, o: &Order) -> Result<Remote, String> {
        let id = o.order_id.clone().ok_or("the order has no Magma id")?;
        let magma = &self.magma;
        self.with_key(|k| {
            let id = id.clone();
            async move { magma.order(&k, &id).await }
        })
        .await
        .map_err(|e| e.to_string())
    }

    async fn store_remote(&self, id: i64, r: &Remote) -> Result<(), String> {
        sqlx::query(
            "UPDATE liquidity_orders SET provider_status = COALESCE($1, provider_status), \
             payment_status = COALESCE($2, payment_status), size_sat = COALESCE($3, size_sat), \
             seller_pubkey = COALESCE($4, seller_pubkey), seller_alias = COALESCE($5, seller_alias), \
             provider_channel = COALESCE($6, provider_channel), \
             lease_blocks = COALESCE($7, lease_blocks), \
             fee_rate_cap_ppm = COALESCE($8, fee_rate_cap_ppm), \
             base_fee_cap_sat = COALESCE($9, base_fee_cap_sat), error = NULL WHERE id = $10",
        )
        .bind(&r.status)
        .bind(&r.payment_status)
        .bind(r.size_sat.map(|s| s as i64))
        .bind(&r.seller_pubkey)
        .bind(r.seller_alias.as_deref().map(sanitize))
        .bind(&r.channel_id)
        .bind(r.lease_blocks)
        .bind(r.fee_rate_cap_ppm)
        .bind(r.base_fee_cap_sat)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// A seller's alias is untrusted text: printable, short.
fn sanitize(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(64).collect()
}

/// Magma's ending, for the owner.
fn failure_text(status: &str) -> String {
    match status {
        "SELLER_REJECTED" => "the seller rejected the order",
        "SELLER_FAILED_TO_REACT" => "no seller took the order in time",
        "BUYER_REJECTED" => "the order was rejected",
        "BUYER_FAILED_TO_PAY" => "the order was not paid in time",
        "SELLER_FAILED_TO_OPEN_CHANNEL" => {
            "the seller did not open the channel (could it connect to the node's address?)"
        }
        "SELLER_FAILED_TO_SEND_SWAP" => "the seller failed to deliver",
        "INVALID_CHANNEL_OPENING" => "the channel the seller opened did not match the order",
        "ADMIN_CLOSED" => "Amboss closed the order",
        "TRANSACTION_FAILED" => "Magma reports the order failed",
        "TRANSACTION_CANCELLED" => "Magma canceled the order",
        other => return format!("Magma ended the order ({other})"),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dollars_and_sizes() {
        // $5 is the least Magma takes.
        assert_eq!(usd_cents_for(1_000_000, 675_063), MIN_USD_CENTS);
        assert_eq!(size_for(500, 675_063), 3_375_315);
        // Enough cents to cover the size, rounded up.
        assert_eq!(usd_cents_for(10_000_000, 675_063), 1482);
        assert!(size_for(1482, 675_063) >= 10_000_000);
        const { assert!(MAX_ORDER_SAT < NODE_MAX_CHANNEL_SAT) };
    }

    #[test]
    fn amounts_come_as_strings() {
        assert_eq!(sats_of(&json!("675063")), Some(675_063));
        assert_eq!(sats_of(&json!("12.0")), Some(12));
        assert_eq!(sats_of(&json!(7)), Some(7));
        assert_eq!(sats_of(&json!(null)), None);
    }

    #[test]
    fn checks_slow_down_after_failures() {
        let waits: Vec<i64> = (1..=7).map(backoff).collect();
        assert_eq!(waits, [30, 60, 120, 240, 480, 600, 600]);
    }
}
