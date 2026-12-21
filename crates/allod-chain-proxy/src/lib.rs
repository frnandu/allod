//! Bitcoin Core's RPC (and REST) for ldk-server, answering while bitcoind holds its chain
//! lock (`cs_main`) for long stretches.
//!
//! After a fast (assumeutxo) sync, Bitcoin Core validates the chain again in the background
//! and keeps `cs_main` for most of that time; large cache flushes do the same. Every call
//! that reads the chain then waits seconds to minutes (measured 5–100 s), while mempool and
//! fee calls stay instant. ldk-node gives up on the chain tip after 10 s at startup (it
//! exits) and on every poll after that, so the node never starts, or lags the chain.
//!
//! This proxy sits between ldk-server and bitcoind:
//! - A follower asks bitcoind for its tip with all the patience needed, fetches the new
//!   headers and blocks, and only then shows the new tip. ldk-node's chain calls
//!   (`getblockchaininfo`, `getbestblockhash`, `getblockcount`, `getblockheader`,
//!   `getblock … 0`, `getblockhash`, `getnetworkinfo`) are answered from what it fetched.
//!   The tip shown is bitcoind's own, only as late as bitcoind's answers.
//! - Anything not cached is asked of bitcoind once, however many ask, and the asking goes on
//!   when the caller gives up: the next ask finds the answer. A broadcast still reaches
//!   bitcoind when ldk-node stopped waiting for it.
//! - Every other call (fees, mempool, broadcasts) goes to bitcoind unchanged.
//!
//! Nothing is invented: every answer is one bitcoind gave.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use base64::Engine;
use futures_util::future::{BoxFuture, FutureExt, Shared};
use serde_json::{json, Value};

/// Headers kept (a header is under 1 KB of JSON).
const HEADERS_KEPT: usize = 4_096;
/// Hex of blocks kept, in bytes (a block is up to ~8 MB of hex; usually ~3–4 MB).
const BLOCK_BYTES_KEPT: usize = 96 << 20;
/// Heights of the best chain kept, for `getblockhash`.
const HEIGHTS_KEPT: usize = 4_096;
/// New blocks fetched before the new tip is shown (the rest are fetched when asked).
const PREFETCH_BLOCKS: usize = 6;
/// Headers walked back from a new tip to one already known.
const MAX_WALK: usize = 144;
/// Headers one REST call returns at most (Bitcoin Core's `MAX_REST_HEADERS_RESULTS`).
const REST_HEADERS: usize = 2_000;
/// How often `getnetworkinfo` is asked again (ldk-node only reads the version).
const NETWORKINFO_TTL: Duration = Duration::from_secs(600);
/// A bitcoind answer slower than this is worth a line in the log (at most every 5 min).
const SLOW: Duration = Duration::from_secs(10);
const SLOW_LOG_EVERY: Duration = Duration::from_secs(300);
/// A tip not confirmed by bitcoind for this long is not shown: chain calls go to bitcoind
/// as if there were no proxy. A stuck follower must never freeze ldk-node's view while
/// bitcoind moves on (its syncs would still look current).
pub const STALE_AFTER: Duration = Duration::from_secs(20 * 60);

/// Adds bitcoind's credentials to a request: Basic, or Bearer for a token node.
fn upstream_auth(cfg: &Config, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    if cfg.bearer {
        req.bearer_auth(&cfg.pass)
    } else {
        req.basic_auth(&cfg.user, Some(&cfg.pass))
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Bitcoin Core's RPC, `http://host:port/`.
    pub upstream: String,
    /// Bitcoin Core's REST base, `http://host:port` (by default the RPC's).
    pub rest_upstream: Option<String>,
    pub user: String,
    pub pass: String,
    /// Towards bitcoind, send `pass` as `Authorization: Bearer` (a node that takes a token
    /// instead of a user and password). ldk-server still uses `user:pass` towards the proxy.
    pub bearer: bool,
    /// How often the follower asks for the tip once bitcoind answered.
    pub poll: Duration,
    /// How long one call to bitcoind may take before it counts as failed.
    pub timeout: Duration,
    /// How long a tip bitcoind has not confirmed again is still shown ([`STALE_AFTER`]).
    pub stale_after: Duration,
}

/// bitcoind's answer other than a result: the HTTP status and its `error` object (an RPC
/// error), or why it could not be asked.
#[derive(Debug, Clone)]
pub struct Failure {
    pub status: StatusCode,
    pub error: Value,
}

impl Failure {
    fn down(why: impl std::fmt::Display) -> Self {
        Failure {
            status: StatusCode::SERVICE_UNAVAILABLE,
            error: json!({"code": -1, "message": format!("bitcoind did not answer: {why}")}),
        }
    }

    fn bad(why: &str) -> Self {
        Failure {
            status: StatusCode::BAD_GATEWAY,
            error: json!({"code": -1, "message": format!("bitcoind's answer is unusable: {why}")}),
        }
    }

    /// Bitcoin Core's "block not found" and the like.
    fn not_found(&self) -> bool {
        self.error["code"].as_i64() == Some(-5)
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.error["message"].as_str() {
            Some(m) => write!(f, "{m} ({})", self.status),
            None => write!(f, "{} ({})", self.error, self.status),
        }
    }
}

/// Insertion-ordered, bounded by a total weight.
struct Kept<V> {
    map: HashMap<String, V>,
    order: VecDeque<String>,
    weight: usize,
    cap: usize,
    weigh: fn(&V) -> usize,
}

impl<V: Clone> Kept<V> {
    fn new(cap: usize, weigh: fn(&V) -> usize) -> Self {
        Kept { map: HashMap::new(), order: VecDeque::new(), weight: 0, cap, weigh }
    }

    fn get(&self, k: &str) -> Option<V> {
        self.map.get(k).cloned()
    }

    fn insert(&mut self, k: String, v: V) {
        self.weight += (self.weigh)(&v);
        match self.map.insert(k.clone(), v) {
            Some(old) => self.weight -= (self.weigh)(&old),
            None => self.order.push_back(k),
        }
        while self.weight > self.cap && self.order.len() > 1 {
            if let Some(old) = self.order.pop_front().and_then(|k| self.map.remove(&k)) {
                self.weight -= (self.weigh)(&old);
            }
        }
    }
}

#[derive(Default)]
struct Chain {
    /// bitcoind's best block (hash, height), once its header and block are here.
    tip: Option<(String, u64)>,
    chaininfo: Option<Value>,
    networkinfo: Option<(Value, Instant)>,
    /// The best chain's hashes by height, as last walked.
    heights: BTreeMap<u64, String>,
    /// When bitcoind last confirmed the tip.
    confirmed: Option<Instant>,
}

impl Chain {
    fn fresh(&self, max: Duration) -> bool {
        self.confirmed.is_some_and(|at| at.elapsed() < max)
    }
}

type Pending = Shared<BoxFuture<'static, Result<Value, Failure>>>;

pub struct Proxy {
    cfg: Config,
    http: reqwest::Client,
    auth: String,
    chain: Mutex<Chain>,
    headers: Mutex<Kept<Value>>,
    blocks: Mutex<Kept<Arc<String>>>,
    inflight: Mutex<HashMap<String, Pending>>,
    /// bitcoind serves REST (`rest=1`): many headers for one wait on its lock.
    rest: AtomicBool,
    slow_logged: Mutex<Option<Instant>>,
}

impl Proxy {
    pub fn new(cfg: Config) -> Arc<Self> {
        let auth = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", cfg.user, cfg.pass))
        );
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("an HTTP client");
        Arc::new(Proxy {
            cfg,
            http,
            auth,
            chain: Mutex::new(Chain::default()),
            headers: Mutex::new(Kept::new(HEADERS_KEPT, |_| 1)),
            blocks: Mutex::new(Kept::new(BLOCK_BYTES_KEPT, |b: &Arc<String>| b.len())),
            inflight: Mutex::new(HashMap::new()),
            rest: AtomicBool::new(true),
            slow_logged: Mutex::new(None),
        })
    }

    fn rest_base(&self) -> String {
        let base = self.cfg.rest_upstream.as_deref().unwrap_or(&self.cfg.upstream);
        base.trim_end_matches('/').to_string()
    }

    /// The tip ldk-server is shown, once the follower has one and bitcoind's version.
    pub fn ready(&self) -> Option<u64> {
        let c = self.chain.lock().unwrap();
        c.networkinfo.as_ref()?;
        if !c.fresh(self.cfg.stale_after) {
            return None;
        }
        c.tip.as_ref().map(|t| t.1)
    }

    // --- bitcoind ------------------------------------------------------------------------

    /// One RPC call; its result or its error.
    async fn call(&self, method: &str, params: Value) -> Result<Value, Failure> {
        let body =
            json!({"jsonrpc": "1.0", "id": "chain-proxy", "method": method, "params": params});
        let started = Instant::now();
        let res = upstream_auth(&self.cfg, self.http.post(&self.cfg.upstream))
            .timeout(self.cfg.timeout)
            .json(&body)
            .send()
            .await
            .map_err(Failure::down)?;
        let status = res.status();
        let bytes = res.bytes().await.map_err(Failure::down)?;
        self.note_slow(method, started.elapsed());
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            return Err(Failure {
                status: if status.is_success() { StatusCode::BAD_GATEWAY } else { status },
                error: json!({"code": -1, "message": format!("bitcoind answered {status}")}),
            });
        };
        if !v["error"].is_null() || !status.is_success() {
            return Err(Failure {
                status: if status.is_success() {
                    StatusCode::INTERNAL_SERVER_ERROR
                } else {
                    status
                },
                error: v["error"].clone(),
            });
        }
        Ok(v["result"].clone())
    }

    fn note_slow(&self, method: &str, took: Duration) {
        if took < SLOW {
            return;
        }
        let mut last = self.slow_logged.lock().unwrap();
        if last.is_some_and(|at| at.elapsed() < SLOW_LOG_EVERY) {
            return;
        }
        *last = Some(Instant::now());
        tracing::info!(
            "bitcoind took {}s to answer {method}: its chain lock is busy (background validation \
             after a fast sync, or a cache flush); ldk-server gets the latest answers meanwhile",
            took.as_secs()
        );
    }

    /// Runs `f` once for `key`, however many ask meanwhile, and to the end even when every
    /// asker gave up: the next one finds the answer in the cache `f` fills.
    async fn once<F, Fut>(self: &Arc<Self>, key: String, f: F) -> Result<Value, Failure>
    where
        F: FnOnce(Arc<Self>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Value, Failure>> + Send + 'static,
    {
        let pending = {
            let mut inflight = self.inflight.lock().unwrap();
            match inflight.get(&key) {
                Some(p) => p.clone(),
                None => {
                    let this = Arc::clone(self);
                    let k = key.clone();
                    // The task takes `inflight`'s lock to leave, so it is listed before then.
                    let task = tokio::spawn(async move {
                        let r = f(Arc::clone(&this)).await;
                        this.inflight.lock().unwrap().remove(&k);
                        r
                    });
                    let p: Pending =
                        async move { task.await.unwrap_or_else(|e| Err(Failure::down(e))) }
                            .boxed()
                            .shared();
                    inflight.insert(key, p.clone());
                    p
                }
            }
        };
        pending.await
    }

    /// A block's header (`getblockheader <hash> true`).
    pub async fn header(self: &Arc<Self>, hash: &str) -> Result<Value, Failure> {
        if let Some(h) = self.headers.lock().unwrap().get(hash) {
            return Ok(h);
        }
        let hash = hash.to_string();
        self.once(format!("header:{hash}"), move |p| async move {
            if let Some(h) = p.rest_headers_from(&hash).await {
                return Ok(h);
            }
            let h = p.call("getblockheader", json!([hash, true])).await?;
            p.headers.lock().unwrap().insert(hash, h.clone());
            Ok(h)
        })
        .await
    }

    /// With REST: the header of `hash` and those after it on the best chain, all for one
    /// wait on bitcoind's lock (catching up after a restart asks for them one by one).
    async fn rest_headers_from(&self, hash: &str) -> Option<Value> {
        if !self.rest.load(Ordering::Relaxed) {
            return None;
        }
        let url = format!("{}/rest/headers/{hash}.json?count={REST_HEADERS}", self.rest_base());
        let started = Instant::now();
        let res = self.http.get(url).timeout(self.cfg.timeout).send().await.ok()?;
        self.note_slow("REST headers", started.elapsed());
        if matches!(res.status(), StatusCode::NOT_FOUND | StatusCode::FORBIDDEN) {
            tracing::debug!("bitcoind serves no REST: headers come one by one");
            self.rest.store(false, Ordering::Relaxed);
            return None;
        }
        let list: Vec<Value> = res.json().await.ok()?;
        let mut found = None;
        let mut headers = self.headers.lock().unwrap();
        let mut chain = self.chain.lock().unwrap();
        for h in list {
            let (Some(x), Some(height)) = (h["hash"].as_str(), h["height"].as_u64()) else {
                continue;
            };
            // REST lists the best chain only.
            chain.heights.insert(height, x.to_string());
            if x == hash {
                found = Some(h.clone());
            }
            headers.insert(x.to_string(), h);
        }
        trim_heights(&mut chain.heights);
        found
    }

    /// A block, serialized as hex (`getblock <hash> 0`).
    pub async fn block(self: &Arc<Self>, hash: &str) -> Result<Value, Failure> {
        if let Some(b) = self.blocks.lock().unwrap().get(hash) {
            return Ok(Value::String(b.as_str().to_string()));
        }
        let hash = hash.to_string();
        self.once(format!("block:{hash}"), move |p| async move {
            let b = p.call("getblock", json!([hash, 0])).await?;
            if let Some(hex) = b.as_str() {
                p.blocks.lock().unwrap().insert(hash, Arc::new(hex.to_string()));
            }
            Ok(b)
        })
        .await
    }

    async fn networkinfo(self: &Arc<Self>) -> Result<Value, Failure> {
        if let Some((v, _)) = &self.chain.lock().unwrap().networkinfo {
            return Ok(v.clone());
        }
        self.once("networkinfo".into(), |p| async move {
            let v = p.call("getnetworkinfo", json!([])).await?;
            p.chain.lock().unwrap().networkinfo = Some((v.clone(), Instant::now()));
            Ok(v)
        })
        .await
    }

    // --- the follower --------------------------------------------------------------------

    /// Follows bitcoind's tip for good.
    pub async fn follow(self: Arc<Self>) {
        let mut failures: u32 = 0;
        loop {
            let wait = match self.refresh().await {
                Ok(()) => {
                    if failures > 0 {
                        tracing::info!("bitcoind answers again");
                    }
                    failures = 0;
                    self.cfg.poll
                }
                Err(e) => {
                    failures += 1;
                    if failures <= 3 || failures % 20 == 0 {
                        tracing::warn!("asking bitcoind for its tip: {e}");
                    }
                    Duration::from_secs(2u64.saturating_pow(failures).min(30))
                }
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// One look at bitcoind's tip. A new one is shown once its header and the new blocks
    /// are here, so ldk-node's next questions are answered at once.
    pub async fn refresh(self: &Arc<Self>) -> Result<(), Failure> {
        let info = self.call("getblockchaininfo", json!([])).await?;
        let hash = info["bestblockhash"].as_str().ok_or(Failure::bad("no bestblockhash"))?;
        let height = info["blocks"].as_u64().ok_or(Failure::bad("no blocks"))?;
        let shown = self.chain.lock().unwrap().tip.clone();
        if shown.as_ref().map(|t| t.0.as_str()) != Some(hash) {
            self.advance(hash, height).await?;
        }
        {
            let mut c = self.chain.lock().unwrap();
            c.tip = Some((hash.to_string(), height));
            c.chaininfo = Some(info.clone());
            c.confirmed = Some(Instant::now());
        }
        let stale = self
            .chain
            .lock()
            .unwrap()
            .networkinfo
            .as_ref()
            .is_none_or(|(_, at)| at.elapsed() > NETWORKINFO_TTL);
        if stale {
            match self.call("getnetworkinfo", json!([])).await {
                Ok(v) => self.chain.lock().unwrap().networkinfo = Some((v, Instant::now())),
                Err(e) => tracing::debug!("getnetworkinfo: {e}"),
            }
        }
        Ok(())
    }

    /// Headers from the new tip down to one already on the known chain, then its new blocks.
    async fn advance(self: &Arc<Self>, tip: &str, height: u64) -> Result<(), Failure> {
        let first = self.chain.lock().unwrap().tip.is_none();
        let mut walked: Vec<(u64, String)> = Vec::new();
        let mut hash = tip.to_string();
        let mut h = height;
        while walked.len() < if first { 1 } else { MAX_WALK } {
            if self.chain.lock().unwrap().heights.get(&h) == Some(&hash) && !walked.is_empty() {
                break;
            }
            let header = self.header(&hash).await?;
            h = header["height"].as_u64().unwrap_or(h);
            walked.push((h, hash.clone()));
            match header["previousblockhash"].as_str() {
                Some(prev) if h > 0 => {
                    hash = prev.to_string();
                    h -= 1;
                }
                _ => break,
            }
        }
        {
            let mut c = self.chain.lock().unwrap();
            // A reorganization to a shorter chain leaves heights above the tip.
            let _ = c.heights.split_off(&(height + 1));
            for (h, x) in &walked {
                c.heights.insert(*h, x.clone());
            }
            trim_heights(&mut c.heights);
        }
        // Oldest first: ldk-node connects them in that order.
        let n = walked.len().min(PREFETCH_BLOCKS);
        for (_, x) in walked[..n].iter().rev() {
            if let Err(e) = self.block(x).await {
                // Shown anyway: ldk-node asks for it, and gets it once bitcoind answers.
                tracing::warn!("fetching block {x}: {e}");
            }
        }
        Ok(())
    }

    // --- answers -------------------------------------------------------------------------

    fn authorized(&self, headers: &HeaderMap) -> bool {
        headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(self.auth.as_str())
    }

    /// The call as bitcoind would answer it, if it is one answered here.
    async fn answer(
        self: &Arc<Self>,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, Failure>> {
        let arg = |i: usize| params.get(i);
        // What depends on the tip being current: only while bitcoind confirms it. Headers
        // and blocks are fixed by their hash, so they never go stale.
        let fresh = self.chain.lock().unwrap().fresh(self.cfg.stale_after);
        match method {
            "getblockchaininfo" if fresh => self.chain.lock().unwrap().chaininfo.clone().map(Ok),
            "getbestblockhash" if fresh => {
                self.chain.lock().unwrap().tip.clone().map(|t| Ok(json!(t.0)))
            }
            "getblockcount" if fresh => {
                self.chain.lock().unwrap().tip.clone().map(|t| Ok(json!(t.1)))
            }
            "getnetworkinfo" if params.as_array().is_none_or(|a| a.is_empty()) => {
                Some(self.networkinfo().await)
            }
            // Verbose (the default) only; the hex form goes to bitcoind.
            "getblockheader" if arg(1).is_none_or(|v| v.as_bool() == Some(true)) => {
                let hash = arg(0)?.as_str()?;
                Some(self.header(hash).await)
            }
            // Serialized blocks only (verbosity 0); bitcoind's default is 1.
            "getblock"
                if arg(1).is_some_and(|v| v.as_u64() == Some(0) || v.as_bool() == Some(false)) =>
            {
                let hash = arg(0)?.as_str()?;
                Some(self.block(hash).await)
            }
            "getblockhash" if fresh => {
                let height = arg(0)?.as_u64()?;
                self.chain.lock().unwrap().heights.get(&height).cloned().map(|h| Ok(json!(h)))
            }
            _ => None,
        }
    }

    /// The request to bitcoind unchanged. It runs to the end even when the caller left: a
    /// broadcast still reaches bitcoind.
    async fn forward(self: &Arc<Self>, body: Bytes, id: Value) -> Response {
        let this = Arc::clone(self);
        let task = tokio::spawn(async move {
            let started = Instant::now();
            let res = upstream_auth(&this.cfg, this.http.post(&this.cfg.upstream))
                .header(header::CONTENT_TYPE, "application/json")
                .timeout(this.cfg.timeout)
                .body(body)
                .send()
                .await
                .map_err(Failure::down)?;
            let status = res.status();
            let bytes = res.bytes().await.map_err(Failure::down)?;
            this.note_slow("a call", started.elapsed());
            Ok::<_, Failure>((status, bytes))
        });
        match task.await {
            Ok(Ok((status, bytes))) => (
                status,
                [(header::CONTENT_TYPE, HeaderValue::from_static("application/json"))],
                bytes,
            )
                .into_response(),
            Ok(Err(f)) => failed(&id, f),
            Err(e) => failed(&id, Failure::down(e)),
        }
    }

    async fn forward_rest(&self, path: &str, query: Option<String>) -> Response {
        let url = match query {
            Some(q) => format!("{}/rest/{path}?{q}", self.rest_base()),
            None => format!("{}/rest/{path}", self.rest_base()),
        };
        match self.http.get(url).timeout(self.cfg.timeout).send().await {
            Ok(res) => {
                let status = res.status();
                let ct = res.headers().get(header::CONTENT_TYPE).cloned();
                let bytes = res.bytes().await.unwrap_or_default();
                let mut r = (status, bytes).into_response();
                if let Some(ct) = ct {
                    r.headers_mut().insert(header::CONTENT_TYPE, ct);
                }
                r
            }
            Err(e) => {
                (StatusCode::SERVICE_UNAVAILABLE, format!("bitcoind did not answer: {e}\r\n"))
                    .into_response()
            }
        }
    }
}

fn trim_heights(heights: &mut BTreeMap<u64, String>) {
    while heights.len() > HEIGHTS_KEPT {
        heights.pop_first();
    }
}

fn replied(id: &Value, result: Value) -> Response {
    let body = json!({"result": result, "error": null, "id": id});
    (StatusCode::OK, axum::Json(body)).into_response()
}

fn failed(id: &Value, f: Failure) -> Response {
    let body = json!({"result": null, "error": f.error, "id": id});
    (f.status, axum::Json(body)).into_response()
}

pub fn router(p: Arc<Proxy>) -> Router {
    Router::new()
        .route("/", post(rpc))
        .route("/rest/{*path}", get(rest))
        .route("/ready", get(ready))
        .with_state(p)
}

async fn rpc(State(p): State<Arc<Proxy>>, headers: HeaderMap, body: Bytes) -> Response {
    if !p.authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic realm=\"jsonrpc\"")])
            .into_response();
    }
    // Batches, named parameters and anything unexpected: as they are, to bitcoind.
    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = req.get("params").cloned().unwrap_or(json!([]));
    if req.is_object() && params.is_array() {
        match p.answer(method, &params).await {
            Some(Ok(v)) => return replied(&id, v),
            Some(Err(f)) => return failed(&id, f),
            None => {}
        }
    }
    p.forward(body, id).await
}

/// Bitcoin Core's REST, as ldk-node's REST client asks it (`bundled-rest`).
async fn rest(
    State(p): State<Arc<Proxy>>,
    Path(path): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let parts: Vec<&str> = path.split('/').collect();
    let rest_failed = |f: Failure| {
        let status = if f.not_found() { StatusCode::NOT_FOUND } else { f.status };
        (status, format!("{}\r\n", f.error["message"].as_str().unwrap_or("bitcoind failed")))
            .into_response()
    };
    match parts.as_slice() {
        ["chaininfo.json"] => {
            let c = p.chain.lock().unwrap();
            let info = if c.fresh(p.cfg.stale_after) { c.chaininfo.clone() } else { None };
            drop(c);
            if let Some(info) = info {
                return axum::Json(info).into_response();
            }
        }
        ["headers", "1", file] if file.ends_with(".json") => {
            return match p.header(file.trim_end_matches(".json")).await {
                Ok(h) => axum::Json(json!([h])).into_response(),
                Err(f) => rest_failed(f),
            };
        }
        ["block", file] if file.ends_with(".bin") => {
            return match p.block(file.trim_end_matches(".bin")).await {
                Ok(b) => match hex::decode(b.as_str().unwrap_or_default()) {
                    Ok(bytes) => ([(header::CONTENT_TYPE, "application/octet-stream")], bytes)
                        .into_response(),
                    Err(_) => rest_failed(Failure::bad("block is not hex")),
                },
                Err(f) => rest_failed(f),
            };
        }
        ["blockhashbyheight", file] if file.ends_with(".bin") => {
            let known = file.trim_end_matches(".bin").parse::<u64>().ok().and_then(|h| {
                let c = p.chain.lock().unwrap();
                if c.fresh(p.cfg.stale_after) {
                    c.heights.get(&h).cloned()
                } else {
                    None
                }
            });
            // Serialized: the hash's bytes in internal order, the reverse of its hex.
            if let Some(mut bytes) = known.and_then(|h| hex::decode(h).ok()) {
                bytes.reverse();
                return ([(header::CONTENT_TYPE, "application/octet-stream")], bytes)
                    .into_response();
            }
        }
        _ => {}
    }
    p.forward_rest(&path, query).await
}

async fn ready(State(p): State<Arc<Proxy>>) -> Response {
    match p.ready() {
        Some(height) => axum::Json(json!({"height": height})).into_response(),
        None => {
            (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"height": null}))).into_response()
        }
    }
}

#[cfg(test)]
mod tests;
