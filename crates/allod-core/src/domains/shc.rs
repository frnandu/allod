//! Sovereign Hybrid Compute gateways (SPEC §12.8): Allod rents a small KVM server at SHC
//! (a Blesta storefront with a customer API), pays it from Main over Lightning, sets it up
//! over SSH and renews it.
//!
//! - **Account**: Allod registers one itself (email `npub…@uid.ovh` from the gateway
//!   account key, a password it makes; the owner accepts SHC's terms) or uses the owner's
//!   (email and password, or a full-scope API key). Credentials are a secret file, never
//!   in the database or logs. SHC's API has no public catalog, so an account comes first.
//! - **Prices** are in USD. SHC takes Lightning through its BTCPay Server; an invoice's
//!   own checkout is a web page, so Allod buys account credit for the amount due (that
//!   answer carries a BOLT11 invoice), pays it from Main, waits for the credit and then
//!   settles the invoice from it.
//! - **Confirmation**: SHC answers every spend with `409 confirmation_required` and a
//!   single-use id, to be repeated with `X-User-Api-Confirm` once a person approved. The
//!   owner's purchase (with its cap) and automatic renewal (with its cap) are that
//!   approval: Allod confirms only inside those steps and never above the cap.
//!
//! Steps: `order` → `pay` → `provision` (wait for the IPv4) → `setup` → `done`, and `renew`
//! before the paid term ends. Every spend carries an idempotency key that is saved first,
//! and a top-up invoice is recorded before it is paid and never paid twice.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine as _;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::rented::{
    server_ipv4, server_ipv6, FiatCap, Rented, Run, Sent, PAY_RETRY_SECS, REFRESH_SECS,
    RENEW_BEFORE_SECS,
};
use super::{mailbox, now, ssh, store, DomainError, DomainService, Gateway};

pub const DEFAULT_URL: &str = "https://blesta.sovereignhybridcompute.com/user-api/v2";
/// `gateways.provider`.
pub const PROVIDER: &str = "shc";
/// SHC's terms, which the owner accepts before Allod registers an account.
pub const TERMS_URL: &str = "https://blesta.sovereignhybridcompute.com/tos";
/// The account Allod uses at SHC (JSON [`Account`]).
const ACCOUNT_SECRET: &str = "shc_account";
/// The billing terms Allod offers, shortest first.
pub const TERMS: [&str; 4] = ["day", "week", "month", "year"];
/// How long SHC's catalog and the account's credit are reused for the price list.
const QUOTE_CACHE_SECS: i64 = 3600;
/// SHC said its REST API is going away: warned once per run.
static SUNSET_WARNED: AtomicBool = AtomicBool::new(false);

/// SHC's catalog and the account's credit (USD cents), and when they were asked.
pub(super) type QuoteCache = std::sync::Mutex<Option<(i64, Value, Option<u64>)>>;

#[derive(Debug, Clone)]
pub struct Shc {
    http: reqwest::Client,
    url: String,
}

/// How Allod signs in at SHC.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Account {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    password: Option<String>,
    /// A full-scope `shc_live_…` key (an owner's account with two-factor sign-in).
    #[serde(default)]
    api_key: Option<String>,
    /// Registered by Allod (else the owner's).
    #[serde(default)]
    auto: bool,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account").field("email", &self.email).field("auto", &self.auto).finish()
    }
}

/// An SHC API error.
#[derive(Debug, Clone)]
pub(super) struct CallError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.code.is_empty() {
            write!(f, "SHC: {}", self.message)
        } else {
            write!(f, "SHC: {} ({})", self.message, self.code)
        }
    }
}

impl From<CallError> for String {
    fn from(e: CallError) -> String {
        e.to_string()
    }
}

/// What Allod orders: the cheapest server for a term, on Debian or Ubuntu.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub package_id: u64,
    pub pricing_id: u64,
    pub name: String,
    #[serde(default)]
    pub cpu: u64,
    #[serde(default)]
    pub memory_mb: u64,
    #[serde(default)]
    pub disk_gb: u64,
    /// `day`, `week`, `month` or `year`.
    pub term: String,
    /// One term's price, in cents of `currency`.
    pub price_cents: u64,
    pub currency: String,
    #[serde(default)]
    pub module_group_id: Option<u64>,
    #[serde(default)]
    pub region: String,
    pub template: String,
    /// The image's login user.
    pub username: String,
}

/// A billing term the owner chose for a running server: from its next renewal, or now
/// (SHC renews the server on the new term at once).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub(super) struct TermChange {
    pricing_id: u64,
    /// `day`, `week`, `month` or `year`.
    term: String,
    /// One new term's price, in USD cents.
    price_cents: u64,
    #[serde(default)]
    now: bool,
    /// The change's `idempotency_key`, chosen before it is sent.
    #[serde(default)]
    key: String,
}

/// A top-up of account credit being paid.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Topup {
    /// Cents of USD it adds.
    amount_cents: u64,
    invoice: String,
    sats: u64,
    /// Our transaction, once the payment started.
    tx: Option<String>,
    expires_at: i64,
}

/// The purchase's progress (`gateways.provider_data`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Progress {
    #[serde(flatten)]
    run: Run,
    plan: Plan,
    /// Most the first payment may cost.
    #[serde(default)]
    max_sats: u64,
    /// A cap in a fiat currency (e.g. 10 USD), converted to sats at the average exchange
    /// rate when an invoice arrives; it replaces the sats caps.
    #[serde(default)]
    cap: Option<FiatCap>,
    /// The order's `Idempotency-Key`, chosen before it is sent.
    #[serde(default)]
    order_key: String,
    #[serde(default)]
    service_id: Option<u64>,
    /// The invoice being paid (the order's, then each renewal's).
    #[serde(default)]
    invoice_id: Option<u64>,
    #[serde(default)]
    topup: Option<Topup>,
    /// Main cannot pay the recorded top-up: it waits to be paid from another wallet (or
    /// for Main to have enough).
    #[serde(default)]
    needs_funds: bool,
    /// The owner paid this step's credit invoice from another wallet: Main pays none of it.
    #[serde(default)]
    pay_externally: bool,
    /// A billing term the owner chose, not applied yet.
    #[serde(default)]
    term_change: Option<TermChange>,
    /// SHC refused the last term change: its answer, shown until the owner chooses again.
    #[serde(default)]
    term_refused: Option<String>,
    /// SHC holds the order for a manual review before it provisions.
    #[serde(default)]
    manual_review: bool,
    #[serde(default)]
    host_key: Option<String>,
    #[serde(default)]
    retry_at: i64,
    #[serde(default)]
    refreshed_at: i64,
    /// Sats paid so far.
    #[serde(default)]
    paid_sats: u64,
    /// `gateway::SCRIPT_VERSION` of the setup script last run on the server.
    #[serde(default)]
    script_version: u32,
}

impl Rented for Progress {
    const NAME: &'static str = "Sovereign Hybrid Compute";

    fn run(&mut self) -> &mut Run {
        &mut self.run
    }

    fn set_cap(&mut self, cap: Option<FiatCap>) {
        self.cap = cap;
        self.retry_at = 0;
    }

    fn needs_funds(&self) -> Option<u64> {
        self.topup.as_ref().filter(|_| self.needs_funds && !self.pay_externally).map(|t| t.sats)
    }

    fn set_pay_externally(&mut self, on: bool) {
        self.pay_externally = on;
    }

    fn advance<'a>(
        svc: &'a DomainService,
        g: &'a Gateway,
        p: &'a mut Self,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send + 'a {
        svc.shc_step(g, p)
    }
}

/// A random idempotency key (SHC: 16–128 of `[A-Za-z0-9_-]`).
fn new_key(prefix: &str) -> String {
    let mut b = [0u8; 18];
    rand::thread_rng().fill_bytes(&mut b);
    format!("{prefix}-{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b))
}

/// `"7.32"` → 732 cents.
fn cents(v: &Value) -> Option<u64> {
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
    if frac.len() > 2 || whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let frac = format!("{frac:0<2}");
    Some(whole.parse::<u64>().ok()? * 100 + frac.parse::<u64>().ok()?)
}

fn dollars(cents: u64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

/// A catalog price's term, when it is one Allod offers.
fn term_of(price: &Value) -> Option<&'static str> {
    let n = price["term"].as_u64()?;
    match (n, price["period"].as_str()?) {
        (1, "day") => Some("day"),
        (1, "week") | (7, "day") => Some("week"),
        (1, "month") => Some("month"),
        (1, "year") | (12, "month") => Some("year"),
        _ => None,
    }
}

/// Seconds one term buys (roughly; SHC's renewal date is what counts).
pub fn term_secs(term: &str) -> i64 {
    match term {
        "day" => 86_400,
        "week" => 7 * 86_400,
        "year" => 365 * 86_400,
        _ => 30 * 86_400,
    }
}

/// The cheapest Debian/Ubuntu server with an IPv4 for `term`, in USD.
fn pick_plan(catalog: &Value, term: &str) -> Option<Plan> {
    let items = catalog["items"].as_array().or(catalog.as_array())?;
    let mut best: Option<Plan> = None;
    for it in items {
        if it["ipv4"].as_u64().unwrap_or(1) == 0 {
            continue;
        }
        let template = it["template"].as_str().or(it["image"]["name"].as_str()).unwrap_or("");
        if !(template.starts_with("debian") || template.starts_with("ubuntu")) {
            continue;
        }
        let groups = it["module_groups"].as_array().cloned().unwrap_or_default();
        let group = it["default_module_group_id"]
            .as_u64()
            .or_else(|| groups.first().and_then(|g| g["id"].as_u64()));
        let region = groups
            .iter()
            .find(|g| g["id"].as_u64() == group)
            .and_then(|g| g["name"].as_str())
            .unwrap_or_default()
            .to_string();
        for pr in it["pricing"].as_array().into_iter().flatten() {
            if term_of(pr) != Some(term) || pr["currency"].as_str().unwrap_or("USD") != "USD" {
                continue;
            }
            let (Some(price), Some(pricing_id)) = (cents(&pr["price"]), pr["pricing_id"].as_u64())
            else {
                continue;
            };
            let setup = cents(&pr["setup_fee"]).unwrap_or(0);
            let plan = Plan {
                package_id: it["package_id"].as_u64().unwrap_or_default(),
                pricing_id,
                name: it["name"].as_str().unwrap_or_default().to_string(),
                cpu: it["cpu"].as_u64().unwrap_or_default(),
                memory_mb: it["memory_mb"].as_u64().unwrap_or_default(),
                disk_gb: it["disk_gb"].as_u64().unwrap_or_default(),
                term: term.to_string(),
                price_cents: price + setup,
                currency: "USD".into(),
                module_group_id: group,
                region: region.clone(),
                template: template.to_string(),
                username: it["image"]["default_user"].as_str().unwrap_or("debian").to_string(),
            };
            if best.as_ref().is_none_or(|b| plan.price_cents < b.price_cents) {
                best = Some(plan);
            }
        }
    }
    best
}

/// The server's addresses, without the prefix length.
fn vm_ips(vm: &Value) -> Vec<String> {
    let list = vm["ips"].as_array().into_iter().flatten();
    list.filter_map(|a| {
        Some(a["ip"].as_str().or(a["cidr"].as_str())?.split('/').next()?.to_string())
    })
    .collect()
}

fn vm_expires(vm: &Value) -> Option<i64> {
    crate::public_name::zeus::parse_time(&vm["date_renews"])
}

/// SHC refused a request (as opposed to failing to answer it): retrying the same
/// request cannot help.
fn refused(e: &CallError) -> bool {
    matches!(e.status, 400 | 403 | 404 | 409 | 422) && e.code != "confirmation_required"
}

/// The terms SHC offers a server (`GET /vm/{id}/term-options`), each with its price in
/// USD cents; terms Allod does not know are left out.
fn term_options(v: &Value) -> Vec<(u64, &'static str, u64, bool)> {
    v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|it| it["currency"].as_str().is_none_or(|c| c.eq_ignore_ascii_case("USD")))
        .filter_map(|it| {
            let price = cents(&it["price_renews"]).or_else(|| cents(&it["price"]))?;
            Some((it["pricing_id"].as_u64()?, term_of(it)?, price, it["is_current"] == true))
        })
        .collect()
}

/// The term the owner chose is the server's term now.
fn apply_term(p: &mut Progress) {
    if let Some(c) = p.term_change.take() {
        tracing::info!(term = %c.term, "SHC: the server is billed by the {} now", c.term);
        p.plan.pricing_id = c.pricing_id;
        p.plan.term = c.term;
        p.plan.price_cents = c.price_cents;
    }
}

/// The id of the invoice a renewal or order answer points at.
fn invoice_of(v: &Value) -> Option<u64> {
    v["invoice_id"]
        .as_u64()
        .or(v["invoice"]["invoice_id"].as_u64())
        .or(v["invoice"]["id"].as_u64())
        .or_else(|| v["invoice"].as_u64())
}

/// USD credit on the account, in cents.
fn credit_cents(balance: &Value) -> u64 {
    balance["credit"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["currency"].as_str().unwrap_or("USD") == "USD")
        .filter_map(|c| cents(&c["amount"]))
        .sum()
}

impl Shc {
    pub fn new(url: &str) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("allod/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        Shc { http, url: url.trim_end_matches('/').to_string() }
    }

    /// One API call; the answer's `data`. With `confirm`, a `confirmation_required`
    /// answer is repeated once, byte for byte, with its confirmation id: only for spends
    /// the owner approved (see the module docs).
    async fn call(
        &self,
        account: Option<&Account>,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        idempotency_key: Option<&str>,
        confirm: bool,
    ) -> Result<Value, CallError> {
        let raw = body.map(|b| b.to_string());
        let mut confirmation: Option<String> = None;
        for _ in 0..2 {
            let mut req = self.http.request(method.clone(), format!("{}{path}", self.url));
            match account {
                Some(Account { api_key: Some(k), .. }) => req = req.bearer_auth(k),
                Some(Account { email: Some(e), password: Some(p), .. }) => {
                    req = req.basic_auth(e, Some(p))
                }
                _ => {}
            }
            if let Some(r) = &raw {
                req = req.header("content-type", "application/json").body(r.clone());
            }
            if let Some(k) = idempotency_key {
                req = req.header("Idempotency-Key", k);
            }
            if let Some(c) = &confirmation {
                req = req.header("X-User-Api-Confirm", c);
            }
            let resp = req.send().await.map_err(|e| CallError {
                status: 0,
                code: String::new(),
                message: format!("cannot reach SHC: {e}"),
            })?;
            let status = resp.status();
            if let Some(s) = resp.headers().get("sunset").and_then(|v| v.to_str().ok()) {
                if !SUNSET_WARNED.swap(true, Ordering::Relaxed) {
                    tracing::warn!(sunset = s, "SHC: its REST API announces an end date");
                }
            }
            let text = resp.text().await.unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if status.is_success() {
                return Ok(v.get("data").cloned().unwrap_or(v));
            }
            let code = v["error"]["error_code"]
                .as_str()
                .or(v["error"]["code"].as_str())
                .unwrap_or_default()
                .to_string();
            if status.as_u16() == 409
                && code == "confirmation_required"
                && confirm
                && confirmation.is_none()
            {
                let id = v["confirmation"]["confirmation_id"]
                    .as_str()
                    .or(v["error"]["confirmation"]["confirmation_id"].as_str())
                    .or(v["confirmation_id"].as_str());
                if let Some(id) = id {
                    tracing::info!(path, "SHC: confirming a spend the owner approved");
                    confirmation = Some(id.to_string());
                    continue;
                }
            }
            let message = v["error"]["message"].as_str().map(str::to_string).unwrap_or_else(|| {
                format!("HTTP {status}: {}", text.chars().take(200).collect::<String>())
            });
            return Err(CallError { status: status.as_u16(), code, message });
        }
        Err(CallError {
            status: 409,
            code: "confirmation_required".into(),
            message: "SHC asked for a confirmation again".into(),
        })
    }

    async fn get(&self, account: &Account, path: &str) -> Result<Value, CallError> {
        self.call(Some(account), reqwest::Method::GET, path, None, None, false).await
    }

    /// The catalog (one page holds every plan SHC sells today).
    async fn catalog(&self, account: &Account) -> Result<Value, CallError> {
        self.get(account, "/ordering/catalog?limit=100").await
    }
}

impl DomainService {
    pub(super) fn shc_account(&self) -> Result<Option<Account>, DomainError> {
        Ok(self.secrets.read(ACCOUNT_SECRET)?.and_then(|s| serde_json::from_str(&s).ok()))
    }

    fn shc_require_account(&self) -> Result<Account, DomainError> {
        self.shc_account()?.ok_or_else(|| {
            DomainError::Conflict(
                "connect an SHC account first (Settings → Gateways → Sovereign Hybrid Compute)"
                    .into(),
            )
        })
    }

    /// The SHC account as the owner sees it (no secrets).
    pub(super) fn shc_view(&self) -> Value {
        match self.shc_account().ok().flatten() {
            Some(a) => json!({
                "connected": true,
                "email": a.email,
                "auto": a.auto,
                "signs_in_with": if a.api_key.is_some() { "api_key" } else { "password" },
                "terms_url": TERMS_URL,
            }),
            None => json!({"connected": false, "terms_url": TERMS_URL}),
        }
    }

    /// Registers an SHC account for Allod: the owner accepted SHC's terms.
    pub async fn shc_create_account(
        &self,
        tos_accepted: bool,
        country: Option<&str>,
    ) -> Result<(), DomainError> {
        if !tos_accepted {
            return Err(DomainError::BadRequest(format!(
                "accept SHC's terms of service first ({TERMS_URL})"
            )));
        }
        if self.shc_account()?.is_some() {
            return Err(DomainError::Conflict("an SHC account is connected already".into()));
        }
        let country = country.map(str::trim).filter(|c| !c.is_empty()).unwrap_or("US");
        if country.len() != 2 || !country.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(DomainError::BadRequest("the country is a 2-letter code".into()));
        }
        let keys = self.lnvps_keys()?;
        let email = mailbox::address(&keys).map_err(DomainError::Internal)?;
        // SHC's mail (password resets, renewal notices) reaches the uid.ovh mailbox; the
        // relays it needs are published in the background (it can take seconds).
        #[cfg(not(test))]
        {
            let keys = keys.clone();
            tokio::spawn(async move {
                if let Err(e) = mailbox::publish_relay_lists(&keys).await {
                    tracing::warn!(error = %e, "SHC: publishing the mailbox relays failed");
                }
            });
        }
        let mut pw = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut pw);
        let password = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(pw);
        let body = json!({
            "email": email, "password": password, "first_name": "Allod", "last_name": "Gateway",
            "country": country.to_ascii_uppercase(), "tos_accepted": true, "scope": "read",
        });
        let r =
            self.shc.call(None, reqwest::Method::POST, "/register", Some(&body), None, false).await;
        match r {
            Ok(_) => {}
            Err(e) if e.code == "email_exists" || e.status == 409 => {
                return Err(DomainError::Conflict(format!(
                    "SHC already has an account for {email}; sign in with its password instead"
                )))
            }
            Err(e) => return Err(DomainError::Upstream(e.to_string())),
        }
        let account = Account {
            email: Some(email.clone()),
            password: Some(password),
            api_key: None,
            auto: true,
        };
        self.secrets.write(ACCOUNT_SECRET, &serde_json::to_string(&account).unwrap_or_default())?;
        tracing::info!(%email, "SHC: account registered");
        self.shc_forget_quote();
        Ok(())
    }

    /// Uses the owner's own SHC account: its email and password, or a full-scope API key
    /// (needed when the account signs in with a second factor).
    pub async fn shc_connect_account(
        &self,
        email: Option<&str>,
        password: Option<&str>,
        api_key: Option<&str>,
    ) -> Result<(), DomainError> {
        let clean =
            |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let account = match (clean(email), password.filter(|p| !p.is_empty()), clean(api_key)) {
            (_, _, Some(k)) => {
                if !k.starts_with("shc_live_") {
                    return Err(DomainError::BadRequest(
                        "an SHC API key starts with shc_live_".into(),
                    ));
                }
                Account { email: clean(email), password: None, api_key: Some(k), auto: false }
            }
            (Some(e), Some(p), None) => Account {
                email: Some(e),
                password: Some(p.to_string()),
                api_key: None,
                auto: false,
            },
            _ => {
                return Err(DomainError::BadRequest(
                    "enter the account's email and password, or a full-scope API key".into(),
                ))
            }
        };
        let me = match self.shc.get(&account, "/account").await {
            Ok(v) => v,
            Err(e) if e.message.to_ascii_lowercase().contains("two-factor") => {
                return Err(DomainError::BadRequest(
                    "this account signs in with a second factor: create a full-scope API key in \
                     SHC's account settings and enter that instead"
                        .into(),
                ))
            }
            Err(e) if e.status == 401 || e.status == 403 => {
                return Err(DomainError::BadRequest(format!(
                    "SHC refused the sign-in: {}",
                    e.message
                )))
            }
            Err(e) => return Err(DomainError::Upstream(e.to_string())),
        };
        let account = Account {
            email: account.email.clone().or_else(|| me["email"].as_str().map(str::to_string)),
            ..account
        };
        self.secrets.write(ACCOUNT_SECRET, &serde_json::to_string(&account).unwrap_or_default())?;
        self.shc_forget_quote();
        Ok(())
    }

    /// Forgets the SHC account; refused while a gateway there still runs on it.
    pub async fn shc_forget_account(&self) -> Result<(), DomainError> {
        if store::list_gateways(&self.pool).await?.iter().any(|g| g.provider == PROVIDER) {
            return Err(DomainError::Conflict(
                "a gateway at SHC uses this account: remove it first".into(),
            ));
        }
        self.secrets.remove(ACCOUNT_SECRET)?;
        self.shc_forget_quote();
        Ok(())
    }

    /// Sats for `cents` of USD at the average exchange rate, when there is one.
    async fn usd_sats(&self, cents: u64) -> Option<u64> {
        let price = self.btc_price("USD").await.ok()?;
        Some((cents as f64 / 100.0 / price * 100_000_000.0).ceil() as u64)
    }

    /// What a gateway at SHC costs now, for each term it is sold for.
    pub async fn shc_quote(&self) -> Result<Value, DomainError> {
        let account = self.shc_require_account()?;
        let cached = self
            .shc_quote_cache
            .lock()
            .unwrap()
            .clone()
            .filter(|(at, _, _)| now() - at < QUOTE_CACHE_SECS);
        let (catalog, credit) = match cached {
            Some((_, catalog, credit)) => (catalog, credit),
            None => {
                let catalog = self
                    .shc
                    .catalog(&account)
                    .await
                    .map_err(|e| DomainError::Upstream(e.into()))?;
                let credit =
                    self.shc.get(&account, "/account/balance").await.ok().map(|b| credit_cents(&b));
                *self.shc_quote_cache.lock().unwrap() = Some((now(), catalog.clone(), credit));
                (catalog, credit)
            }
        };
        let mut plans = Vec::new();
        for term in TERMS {
            if let Some(plan) = pick_plan(&catalog, term) {
                let sats = self.usd_sats(plan.price_cents).await;
                plans.push(json!({
                    "term": term,
                    "plan": plan,
                    "price": {"amount": plan.price_cents, "currency": plan.currency},
                    "total_sats": sats,
                }));
            }
        }
        if plans.is_empty() {
            return Err(DomainError::Upstream(
                "SHC sells no Debian or Ubuntu server right now".into(),
            ));
        }
        Ok(json!({"plans": plans, "credit": credit, "account": self.shc_view()}))
    }

    /// The price list is asked again next time (the account or its credit changed).
    fn shc_forget_quote(&self) {
        *self.shc_quote_cache.lock().unwrap() = None;
    }

    /// An SHC gateway, its progress and its server's id.
    async fn shc_gateway(&self, id: i64) -> Result<(Gateway, Progress, u64), DomainError> {
        let g = store::gateway(&self.pool, id).await?.ok_or_else(|| super::not_found("gateway"))?;
        if g.provider != PROVIDER {
            return Err(DomainError::BadRequest("this gateway is not rented at SHC".into()));
        }
        let p: Progress = g
            .provider_data
            .as_deref()
            .and_then(|d| serde_json::from_str(d).ok())
            .ok_or_else(|| DomainError::Conflict("this gateway has no SHC purchase".into()))?;
        let service = p
            .service_id
            .ok_or_else(|| DomainError::Conflict("SHC has not made the server yet".into()))?;
        Ok((g, p, service))
    }

    async fn shc_terms_of(&self, account: &Account, service: u64) -> Result<Value, DomainError> {
        self.shc
            .get(account, &format!("/vm/{service}/term-options"))
            .await
            .map_err(|e| DomainError::Upstream(e.into()))
    }

    /// The billing terms SHC offers a gateway's server, with their prices, and the change
    /// the owner already chose.
    pub async fn shc_terms(&self, id: i64) -> Result<Value, DomainError> {
        let account = self.shc_require_account()?;
        let (_, p, service) = self.shc_gateway(id).await?;
        let v = self.shc_terms_of(&account, service).await?;
        let mut items = Vec::new();
        for (pricing_id, term, price_cents, current) in term_options(&v) {
            items.push(json!({
                "pricing_id": pricing_id, "term": term, "price_cents": price_cents,
                "current": current, "total_sats": self.usd_sats(price_cents).await,
            }));
        }
        Ok(json!({
            "allowed": v["term_change_allowed"] != false,
            "items": items,
            "pending": p.term_change,
        }))
    }

    /// What changing a gateway's term now would cost (SHC's preview; nothing is charged).
    pub async fn shc_term_preview(&self, id: i64, pricing_id: u64) -> Result<Value, DomainError> {
        let account = self.shc_require_account()?;
        let (_, _, service) = self.shc_gateway(id).await?;
        let v = self
            .shc
            .call(
                Some(&account),
                reqwest::Method::POST,
                &format!("/vm/{service}/term/preview"),
                Some(&json!({"pricing_id": pricing_id})),
                None,
                false,
            )
            .await
            .map_err(|e| DomainError::Upstream(e.into()))?;
        let due = cents(&v["due_on_change"]);
        let due_sats = match due {
            Some(c) => self.usd_sats(c).await,
            None => None,
        };
        Ok(json!({
            "allowed": v["term_change_allowed"] != false,
            "due_cents": due,
            "due_sats": due_sats,
            "term": term_of(&v["target"]),
            "price_cents": cents(&v["target"]["price"]),
        }))
    }

    /// The owner picks a gateway's billing term: from its next renewal, or `now` (SHC
    /// renews it on the new term at once, and Allod pays that within `cap`, as it pays a
    /// renewal). `cap` replaces the gateway's cap, since a longer term costs more. Picking
    /// the current term drops a change not started yet.
    pub async fn shc_change_term(
        &self,
        id: i64,
        pricing_id: u64,
        now_: bool,
        cap: FiatCap,
    ) -> Result<(), DomainError> {
        if !(cap.amount.is_finite() && cap.amount > 0.0) || cap.currency.trim().len() != 3 {
            return Err(DomainError::BadRequest(
                "the cap is an amount and a 3-letter currency".into(),
            ));
        }
        let account = self.shc_require_account()?;
        let (_, _, service) = self.shc_gateway(id).await?;
        let v = self.shc_terms_of(&account, service).await?;
        if v["term_change_allowed"] == false {
            return Err(DomainError::Conflict(
                "SHC does not let this account change a server's term".into(),
            ));
        }
        let options = term_options(&v);
        let (_, term, price_cents, current) =
            options.iter().find(|o| o.0 == pricing_id).copied().ok_or_else(|| {
                DomainError::BadRequest("SHC offers no such term for this server".into())
            })?;
        let _buying = self.buying.lock().await;
        let (g, mut p, _) = self.shc_gateway(id).await?;
        let busy = p.run.step != "done" || p.invoice_id.is_some() || p.topup.is_some();
        if busy && !(p.run.step == "renew" && p.invoice_id.is_none() && !now_) {
            return Err(DomainError::Conflict(
                "the gateway is busy (buying, setting up or renewing): try again when it is done"
                    .into(),
            ));
        }
        p.term_refused = None;
        p.cap = Some(FiatCap {
            currency: cap.currency.trim().to_ascii_uppercase(),
            amount: cap.amount,
        });
        if current {
            p.term_change = None;
        } else {
            p.term_change = Some(TermChange {
                pricing_id,
                term: term.into(),
                price_cents,
                now: now_,
                key: new_key("allod-term"),
            });
            if now_ {
                tracing::info!(gateway = id, term, "SHC: the owner changes the server's term now");
                p.run.step = "term".into();
                p.run.step_since = now();
                p.needs_funds = false;
                p.pay_externally = false;
                p.retry_at = 0;
            }
        }
        p.run.next_try_at = 0;
        sqlx::query("UPDATE gateways SET provider_data = $1, error = NULL WHERE id = $2")
            .bind(serde_json::to_string(&p).unwrap_or_default())
            .bind(g.id)
            .execute(&self.pool)
            .await?;
        self.trigger();
        Ok(())
    }

    /// Drops a term change the owner chose that has not started (a change now that has an
    /// invoice must be paid or fail first).
    pub async fn shc_cancel_term_change(&self, id: i64) -> Result<(), DomainError> {
        let _buying = self.buying.lock().await;
        let (g, mut p, _) = self.shc_gateway(id).await?;
        if p.run.step == "term" {
            if p.invoice_id.is_some() {
                return Err(DomainError::Conflict(
                    "SHC already made the invoice for this change; it is paid or fails first"
                        .into(),
                ));
            }
            p.run.step = "done".into();
        }
        p.term_change = None;
        sqlx::query("UPDATE gateways SET provider_data = $1 WHERE id = $2")
            .bind(serde_json::to_string(&p).unwrap_or_default())
            .bind(g.id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Starts buying a gateway at SHC for `term`, paying at most `max_sats` (or `cap`) for
    /// the first term.
    #[allow(clippy::too_many_arguments)]
    pub async fn shc_buy(
        &self,
        label: Option<&str>,
        term: &str,
        max_sats: u64,
        auto_renew: bool,
        renew_max_sats: Option<u64>,
        cap: Option<FiatCap>,
    ) -> Result<i64, DomainError> {
        self.wallet
            .get()
            .ok_or_else(|| DomainError::Conflict("the wallet is not running yet".into()))?;
        if !TERMS.contains(&term) {
            return Err(DomainError::BadRequest("the term is day, week, month or year".into()));
        }
        let account = self.shc_require_account()?;
        let catalog =
            self.shc.catalog(&account).await.map_err(|e| DomainError::Upstream(e.into()))?;
        let plan = pick_plan(&catalog, term).ok_or_else(|| {
            DomainError::Conflict(format!("SHC sells no Debian or Ubuntu server by the {term}"))
        })?;
        let max_sats = match &cap {
            Some(c) => self.fiat_cap_sats(c).await.map_err(DomainError::Conflict)?,
            None => max_sats,
        };
        if let Some(sats) = self.usd_sats(plan.price_cents).await {
            if sats > max_sats {
                return Err(DomainError::Conflict(format!(
                    "a server at SHC costs {} USD (about {sats} sats) a {term}, more than the {max_sats} sats allowed",
                    dollars(plan.price_cents)
                )));
            }
        }
        let index = store::free_tunnel_index(&self.pool).await?;
        let label = label.map(str::trim).filter(|l| !l.is_empty()).unwrap_or("SHC").to_string();
        let id =
            store::insert_gateway(&self.pool, &label, PROVIDER, None, "dedicated", index).await?;
        self.new_gateway_key(id).await?;
        let progress = Progress {
            run: Run { step: "order".into(), step_since: now(), ..Default::default() },
            plan,
            max_sats,
            cap,
            order_key: new_key("allod-order"),
            ..Default::default()
        };
        sqlx::query(
            "UPDATE gateways SET state = 'ordering', provider_data = $1, auto_renew = $2, \
             renew_max_sats = $3 WHERE id = $4",
        )
        .bind(serde_json::to_string(&progress).unwrap_or_default())
        .bind(auto_renew)
        .bind(renew_max_sats.map(|m| m as i64))
        .bind(id)
        .execute(&self.pool)
        .await?;
        self.shc_forget_quote();
        self.trigger();
        Ok(id)
    }

    /// Runs the steps that can run now.
    async fn shc_step(&self, g: &Gateway, p: &mut Progress) -> Result<(), String> {
        let account = self.shc_require_account().map_err(|e| e.to_string())?;
        for _ in 0..6 {
            // Every step returns or loops but `term`, `pay` and `renew` with their invoice
            // recorded, which go on to pay it below.
            match p.run.step.as_str() {
                "order" => {
                    let key = self.ssh_key().map_err(|e| e.to_string())?;
                    let public = ssh::public_openssh(&key)?;
                    let mut body = json!({
                        "package_id": p.plan.package_id, "pricing_id": p.plan.pricing_id,
                        "hostname": format!("allod-gateway-{}", g.id), "ssh_key": public,
                    });
                    if let Some(m) = p.plan.module_group_id {
                        body["module_group_id"] = json!(m);
                    }
                    if p.order_key.is_empty() {
                        p.order_key = new_key("allod-order");
                        return Ok(()); // saved before it is sent
                    }
                    tracing::info!(gateway = g.id, plan = %p.plan.name, term = %p.plan.term, "SHC: ordering the server");
                    let r = self
                        .shc
                        .call(
                            Some(&account),
                            reqwest::Method::POST,
                            "/ordering/submit",
                            Some(&body),
                            Some(&p.order_key),
                            true,
                        )
                        .await?;
                    let service = r["service_id"]
                        .as_u64()
                        .or_else(|| r["service_ids"].as_array()?.first()?.as_u64())
                        .ok_or("SHC did not return the server's id")?;
                    p.service_id = Some(service);
                    p.invoice_id = invoice_of(&r);
                    p.manual_review = r["next"]["manual_review"] == true;
                    self.set_gateway(g.id, Some(&service.to_string()), None, None, None).await;
                    tracing::info!(gateway = g.id, service, invoice = ?p.invoice_id, "SHC: server ordered, paying it next");
                    p.run.step = if r["next"]["payment_required"] == false || p.invoice_id.is_none()
                    {
                        "provision".into()
                    } else {
                        "pay".into()
                    };
                    self.trigger();
                    return Ok(());
                }
                "term" => {
                    // The owner changes the term now: SHC renews the server on it, and the
                    // invoice is paid like a renewal's.
                    let service = p.service_id.ok_or("no server id")?;
                    if p.invoice_id.is_none() {
                        let Some(c) = p.term_change.clone().filter(|c| c.now) else {
                            p.run.step = "done".into();
                            continue;
                        };
                        let body = json!({"pricing_id": c.pricing_id, "idempotency_key": c.key});
                        tracing::info!(gateway = g.id, service, term = %c.term, "SHC: changing the server's term");
                        let r = match self
                            .shc
                            .call(
                                Some(&account),
                                reqwest::Method::PATCH,
                                &format!("/vm/{service}/term"),
                                Some(&body),
                                None,
                                true,
                            )
                            .await
                        {
                            Ok(r) => r,
                            Err(e) if refused(&e) => {
                                tracing::warn!(gateway = g.id, error = %e, "SHC: term change refused");
                                p.term_refused = Some(e.message);
                                p.term_change = None;
                                p.run.step = "done".into();
                                return Ok(());
                            }
                            Err(e) => return Err(e.into()),
                        };
                        match invoice_of(&r) {
                            Some(i) => p.invoice_id = Some(i),
                            // Nothing to pay (credit covered it, or SHC charges nothing).
                            None => {
                                apply_term(p);
                                p.run.step = "done".into();
                                p.refreshed_at = 0;
                            }
                        }
                        return Ok(()); // saved before anything is paid
                    }
                }
                "pay" | "renew" => {
                    let service = p.service_id.ok_or("no server id")?;
                    if p.invoice_id.is_none() {
                        // The renewal's key follows the paid-until date: one renewal per term,
                        // whatever happens to this pass. A term the owner chose goes with it.
                        let next = p.term_change.clone().filter(|c| !c.now);
                        let mut body = json!({
                            "idempotency_key": format!("allod-renew-{service}-{}", g.expires_at.unwrap_or(0)),
                        });
                        if let Some(c) = &next {
                            body["pricing_id"] = json!(c.pricing_id);
                            body["idempotency_key"] = json!(format!(
                                "allod-renew-{service}-{}-{}",
                                g.expires_at.unwrap_or(0),
                                c.pricing_id
                            ));
                        }
                        tracing::info!(gateway = g.id, service, term = ?next.as_ref().map(|c| &c.term), "SHC: renewing the server");
                        let r = match self
                            .shc
                            .call(
                                Some(&account),
                                reqwest::Method::POST,
                                &format!("/vm/{service}/renew"),
                                Some(&body),
                                None,
                                true,
                            )
                            .await
                        {
                            Ok(r) => r,
                            // The new term is refused: the server renews on its own term on
                            // the next pass rather than not at all.
                            Err(e) if next.is_some() && refused(&e) => {
                                tracing::warn!(gateway = g.id, error = %e, "SHC: renewing on the new term refused; keeping the current term");
                                p.term_refused = Some(e.message);
                                p.term_change = None;
                                return Ok(());
                            }
                            Err(e) => return Err(e.into()),
                        };
                        p.invoice_id =
                            Some(invoice_of(&r).ok_or("SHC did not return the renewal invoice")?);
                        return Ok(()); // saved before anything is paid
                    }
                }

                "provision" => {
                    let vm = self.shc_vm(&account, p).await?;
                    if matches!(vm["service_status"].as_str(), Some("canceled")) {
                        return Err("SHC canceled the server".into());
                    }
                    let ips = vm_ips(&vm);
                    let ready = vm["provisioning_state"] == "ready";
                    let ipv4 = if ready { server_ipv4(&ips, self.cfg.lnurl_http)? } else { None };
                    if ipv4.is_none() {
                        let why = if p.manual_review && vm["service_status"] == "pending" {
                            "SHC reviews the order by hand first"
                        } else {
                            "waiting for the server to start"
                        };
                        tracing::info!(gateway = g.id, state = %vm["provisioning_state"], "SHC: {why}");
                        return Ok(());
                    }
                    tracing::info!(gateway = g.id, ipv4 = ?ipv4, "SHC: server running");
                    let ipv6 = server_ipv6(&ips);
                    self.set_gateway(g.id, None, ipv4.as_deref(), ipv6, vm_expires(&vm)).await;
                    if let Some(u) = vm["os_user"].as_str().filter(|u| !u.is_empty()) {
                        p.plan.username = u.to_string();
                    }
                    p.run.step = "setup".into();
                    return Ok(());
                }
                "setup" => {
                    p.host_key = self.run_setup(g, &p.plan.username, p.host_key.as_deref()).await?;
                    p.script_version = super::gateway::SCRIPT_VERSION;
                    p.run.step = "done".into();
                    return Ok(());
                }
                "done" => {
                    if self.needs_setup_again(g, p.script_version).await {
                        p.run.step = "setup".into();
                        continue;
                    }
                    if now() - p.refreshed_at > REFRESH_SECS {
                        let vm = self.shc_vm(&account, p).await?;
                        let ips = vm_ips(&vm);
                        // Keeps the stored address: a renewal must not wait for this.
                        let ipv4 = server_ipv4(&ips, self.cfg.lnurl_http).unwrap_or_else(|e| {
                            tracing::warn!(gateway = g.id, error = %e, "address not updated");
                            None
                        });
                        self.set_gateway(
                            g.id,
                            None,
                            ipv4.as_deref(),
                            server_ipv6(&ips),
                            vm_expires(&vm),
                        )
                        .await;
                        p.refreshed_at = now();
                        return Ok(());
                    }
                    let Some(exp) = g.expires_at else { return Ok(()) };
                    self.mark_expired(g).await;
                    let before = RENEW_BEFORE_SECS.min(term_secs(&p.plan.term) / 2);
                    if g.auto_renew && exp - now() < before {
                        p.invoice_id = None;
                        p.topup = None;
                        p.run.step = "renew".into();
                        continue;
                    }
                    return Ok(());
                }
                _ => return Ok(()),
            }
            let cap = match &p.cap {
                Some(c) => self.fiat_cap_sats(c).await?,
                None if p.run.step == "pay" => p.max_sats,
                None => g.renew_max_sats.unwrap_or(0).max(0) as u64,
            };
            if !self.shc_pay(&account, cap, p).await? {
                return Ok(());
            }
            p.invoice_id = None;
            match p.run.step.as_str() {
                "pay" => p.run.step = "provision".into(),
                // Paid on the new term: it is the server's term from now on.
                "term" => {
                    apply_term(p);
                    p.run.step = "done".into();
                }
                _ => {
                    if p.term_change.as_ref().is_some_and(|c| !c.now) {
                        apply_term(p);
                    }
                    p.run.step = "done".into();
                }
            }
            p.refreshed_at = 0;
        }
        Ok(())
    }

    async fn shc_vm(&self, account: &Account, p: &Progress) -> Result<Value, String> {
        let service = p.service_id.ok_or("no server id")?;
        Ok(self.shc.get(account, &format!("/vm/{service}")).await?)
    }

    /// Pays the recorded invoice from account credit, buying the credit missing over
    /// Lightning first (at most `cap` sats). True once SHC calls the invoice paid.
    async fn shc_pay(&self, account: &Account, cap: u64, p: &mut Progress) -> Result<bool, String> {
        let invoice_id = p.invoice_id.ok_or("no invoice")?;
        let inv = self.shc.get(account, &format!("/invoices/{invoice_id}")).await?;
        match inv["invoice_status"].as_str() {
            Some("paid") => {
                tracing::info!(invoice = invoice_id, "SHC: invoice paid");
                self.shc_forget_quote();
                p.topup = None;
                p.needs_funds = false;
                p.pay_externally = false;
                return Ok(true);
            }
            Some("voided") => {
                p.invoice_id = None;
                return Err(format!("SHC voided invoice {invoice_id}"));
            }
            _ => {}
        }
        let total = cents(&inv["total"]).ok_or("SHC sent an invoice without a total")?;
        let due = total.saturating_sub(cents(&inv["paid"]).unwrap_or(0));
        // Our side of a top-up: the payment we started, or one started before a restart.
        let mut waiting_for_credit = false;
        if let Some(top) = p.topup.clone() {
            match self.sent_state(top.tx.as_deref(), &top.invoice).await? {
                Sent::Failed(reason) => {
                    p.topup = None;
                    p.retry_at = now() + PAY_RETRY_SECS;
                    return Err(format!("paying SHC failed: {reason}"));
                }
                Sent::Yes(t) => {
                    if let Some(x) = p.topup.as_mut() {
                        x.tx = Some(t.public_id);
                    }
                    waiting_for_credit = true;
                }
                Sent::No if now() > top.expires_at => {
                    p.topup = None;
                }
                Sent::No if now() < p.retry_at => return Ok(false),
                // Paid from another wallet: the credit check below sees it arrive.
                Sent::No if p.pay_externally => waiting_for_credit = true,
                // Main cannot pay it: shown to be paid from another wallet, and the credit
                // check below sees when that happened.
                Sent::No if self.main_short(top.sats * 1000).await? => {
                    if !p.needs_funds {
                        tracing::info!(
                            sats = top.sats,
                            "SHC: Main is short; the credit invoice waits for another wallet"
                        );
                    }
                    p.needs_funds = true;
                    waiting_for_credit = true;
                }
                Sent::No => {
                    p.needs_funds = false;
                    tracing::info!(sats = top.sats, usd = %dollars(top.amount_cents), "SHC: paying for account credit from Main");
                    match self.send_invoice(&top.invoice, "SHC", "Allod gateway server (SHC)").await
                    {
                        Ok(tx) => {
                            if let Some(x) = p.topup.as_mut() {
                                x.tx = Some(tx);
                            }
                            p.paid_sats += top.sats;
                            return Ok(false);
                        }
                        // Refused before anything was sent: shown to be paid elsewhere.
                        Err(crate::wallet::WalletError::InsufficientBalance) => {
                            p.needs_funds = true;
                            return Ok(false);
                        }
                        Err(e) => {
                            // Kept: submission may have reached Lightning first.
                            p.retry_at = now() + PAY_RETRY_SECS;
                            return Err(format!("paying SHC failed: {e}"));
                        }
                    }
                }
            }
        }
        let balance = self.shc.get(account, "/account/balance").await?;
        let credit = credit_cents(&balance);
        if credit >= due {
            // The key follows the invoice and the credit seen, so a retry after a lost
            // answer replays this checkout, and more credit later makes a new one.
            let body = json!({
                "gateway": "btcpay_server",
                "idempotency_key": format!("allod-pay-invoice-{invoice_id}-credit-{credit}"),
            });
            let r = self
                .shc
                .call(
                    Some(account),
                    reqwest::Method::POST,
                    &format!("/payment/{invoice_id}/checkout"),
                    Some(&body),
                    None,
                    true,
                )
                .await?;
            if r["status"] == "paid" {
                tracing::info!(invoice = invoice_id, credit = %r["applied_credit"], "SHC: invoice paid from account credit");
                self.shc_forget_quote();
                p.topup = None;
                p.needs_funds = false;
                p.pay_externally = false;
                return Ok(true);
            }
            return Err(format!(
                "SHC did not settle invoice {invoice_id} from the account's credit; it can be paid at {}",
                r["checkout_url"].as_str().unwrap_or("SHC's client area")
            ));
        }
        if waiting_for_credit {
            tracing::info!(invoice = invoice_id, "SHC: paid, waiting for SHC to add the credit");
            return Ok(false);
        }
        if p.topup.is_some() || now() < p.retry_at {
            return Ok(false);
        }
        let need = due - credit;
        let body = json!({
            "amount": dollars(need), "currency": "USD", "idempotency_key": new_key("allod-credit"),
        });
        let r = self
            .shc
            .call(Some(account), reqwest::Method::POST, "/account/credit", Some(&body), None, true)
            .await?;
        let Some(bolt11) = r["bolt11"].as_str().filter(|s| !s.is_empty()) else {
            p.retry_at = now() + PAY_RETRY_SECS;
            return Err(format!(
                "SHC offered no Lightning invoice for the credit; it can be paid at {}",
                r["checkout_url"].as_str().unwrap_or("SHC's client area")
            ));
        };
        let wallet = self.wallet.get().cloned().ok_or("the wallet is not running yet")?;
        let d = wallet
            .decode(bolt11)
            .await
            .map_err(|e| format!("SHC sent an unreadable invoice: {e}"))?;
        let sats = d.amount_msat.unwrap_or(0).div_ceil(1000);
        if d.kind != "bolt11" || !d.network_ok || d.is_expired || sats == 0 {
            p.retry_at = now() + PAY_RETRY_SECS;
            return Err("SHC sent a Lightning invoice Allod cannot pay".into());
        }
        if sats > cap {
            p.retry_at = now() + PAY_RETRY_SECS;
            return Err(format!(
                "SHC asks {sats} sats ({} USD), more than the {cap} sats allowed",
                dollars(need)
            ));
        }
        // Against the owner's own rate: BTCPay's should not be far off it.
        if let Some(fair) = self.usd_sats(need).await {
            if sats as f64 > fair as f64 * 1.1 {
                p.retry_at = now() + PAY_RETRY_SECS;
                return Err(format!(
                    "SHC asks {sats} sats for {} USD; at the current rate that is about {fair}",
                    dollars(need)
                ));
            }
        }
        p.topup = Some(Topup {
            amount_cents: need,
            invoice: bolt11.to_string(),
            sats,
            tx: None,
            expires_at: d
                .expires_at
                .filter(|e| *e > now())
                .unwrap_or(now() + 600)
                .min(now() + 3600),
        });
        // Recorded before paying: saved by the caller, then paid on the next pass.
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_and_terms() {
        assert_eq!(cents(&json!("7.32")), Some(732));
        assert_eq!(cents(&json!("7.3")), Some(730));
        assert_eq!(cents(&json!("12")), Some(1200));
        assert_eq!(cents(&json!(5)), Some(500));
        assert_eq!(cents(&json!("0.2438")), None, "more than cents");
        assert_eq!(cents(&json!("-1.00")), None);
        assert_eq!(dollars(732), "7.32");
        assert_eq!(dollars(5), "0.05");
        assert_eq!(term_of(&json!({"term": 12, "period": "month"})), Some("year"));
        assert_eq!(term_of(&json!({"term": 3, "period": "month"})), None);
    }

    #[test]
    fn the_cheapest_debian_server_with_an_ipv4_is_picked() {
        let catalog = json!({"items": [
            {"package_id": 7, "name": "NVMe Standard", "cpu": 2, "memory_mb": 8192, "disk_gb": 16,
             "ipv4": 1, "template": "debian13-cloud", "image": {"default_user": "debian"},
             "module_groups": [{"id": 4, "name": "Katy, TX"}], "default_module_group_id": 4,
             "pricing": [{"pricing_id": 12, "term": 1, "period": "month", "price": "14.83", "setup_fee": "0.00", "currency": "USD"}]},
            {"package_id": 9, "name": "Kansas Starter", "cpu": 1, "memory_mb": 4096, "disk_gb": 8,
             "ipv4": 1, "template": "debian13-cloud", "image": {"default_user": "debian"},
             "module_groups": [{"id": 5, "name": "Cherryvale, KS"}],
             "pricing": [
                {"pricing_id": 30, "term": 1, "period": "month", "price": "7.32", "setup_fee": "0.00", "currency": "USD"},
                {"pricing_id": 31, "term": 1, "period": "year", "price": "61.45", "setup_fee": "0.00", "currency": "USD"}]},
            {"package_id": 11, "name": "Windows", "ipv4": 1, "template": "windows2022-byol",
             "pricing": [{"pricing_id": 40, "term": 1, "period": "month", "price": "1.00", "currency": "USD"}]},
            {"package_id": 12, "name": "No IP", "ipv4": 0, "template": "debian13-cloud",
             "pricing": [{"pricing_id": 41, "term": 1, "period": "month", "price": "2.00", "currency": "USD"}]},
        ]});
        let m = pick_plan(&catalog, "month").unwrap();
        assert_eq!((m.package_id, m.pricing_id, m.price_cents), (9, 30, 732));
        assert_eq!((m.module_group_id, m.region.as_str()), (Some(5), "Cherryvale, KS"));
        assert_eq!(m.username, "debian");
        assert_eq!(pick_plan(&catalog, "year").unwrap().pricing_id, 31);
        assert!(pick_plan(&catalog, "day").is_none());
    }

    #[test]
    fn vm_fields() {
        let vm = json!({"ips": [{"ip": "23.182.128.79", "cidr": "23.182.128.79/24", "type": "v4"},
                                 {"ip": "2602:fa::5", "type": "v6"}],
                        "date_renews": "2027-02-01T07:57:55+00:00"});
        assert_eq!(vm_ips(&vm), ["23.182.128.79", "2602:fa::5"]);
        assert_eq!(vm_expires(&vm), Some(1_801_468_675));
        assert_eq!(invoice_of(&json!({"invoice": {"invoice_id": 15}})), Some(15));
        assert_eq!(invoice_of(&json!({"invoice_id": 16})), Some(16));
        let bal = json!({"credit": [{"currency": "USD", "amount": "3.10"}, {"currency": "EUR", "amount": "9"}]});
        assert_eq!(credit_cents(&bal), 310);
    }

    #[test]
    fn the_account_never_shows_its_password() {
        let a = Account {
            email: Some("x@uid.ovh".into()),
            password: Some("hunter22".into()),
            api_key: None,
            auto: true,
        };
        assert!(!format!("{a:?}").contains("hunter22"));
    }
}
