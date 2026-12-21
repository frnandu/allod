use super::*;

use axum::extract::Query;
use std::collections::HashMap as Map;

/// A bitcoind stand-in: a chain of blocks, calls that need the chain lock slowed down by
/// `lock_delay`, and a count of every call.
#[derive(Default)]
struct Mock {
    /// The best chain: (hash, block hex), genesis first.
    chain: Vec<(String, String)>,
    lock_delay: Duration,
    calls: Map<String, usize>,
    rest: bool,
}

type Shared_ = Arc<Mutex<Mock>>;

fn hash(n: u64, fork: u64) -> String {
    format!("{:056x}{fork:08x}", n + 1)
}

impl Mock {
    fn grow(&mut self, n: usize, fork: u64) {
        for _ in 0..n {
            let h = self.chain.len() as u64;
            self.chain.push((hash(h, fork), format!("00ab{h:04x}{fork:04x}")));
        }
    }

    fn header(&self, i: usize) -> Value {
        let mut h = json!({
            "hash": self.chain[i].0,
            "height": i,
            "confirmations": self.chain.len() - i,
            "time": 1_700_000_000 + i,
        });
        if i > 0 {
            h["previousblockhash"] = json!(self.chain[i - 1].0);
        }
        h
    }

    fn find(&self, hash: &str) -> Option<usize> {
        self.chain.iter().position(|(h, _)| h == hash)
    }
}

async fn mock_bitcoind(m: Shared_) -> String {
    let mm = m.clone();
    let app = Router::new()
        .route(
            "/",
            post(move |headers: HeaderMap, body: Bytes| {
                let m = mm.clone();
                async move {
                    let ok = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
                        == Some("Basic dTpw"); // u:p
                    if !ok {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    let req: Value = serde_json::from_slice(&body).unwrap();
                    let method = req["method"].as_str().unwrap().to_string();
                    let id = req["id"].clone();
                    let delay = {
                        let mut m = m.lock().unwrap();
                        *m.calls.entry(method.clone()).or_default() += 1;
                        m.lock_delay
                    };
                    // Mempool and fees do not wait for the chain lock.
                    if !matches!(method.as_str(), "estimatesmartfee" | "getrawmempool") {
                        tokio::time::sleep(delay).await;
                    }
                    let m = m.lock().unwrap();
                    let p = &req["params"];
                    let result = match method.as_str() {
                        "getblockchaininfo" => json!({
                            "chain": "main",
                            "bestblockhash": m.chain.last().unwrap().0,
                            "blocks": m.chain.len() - 1,
                            "initialblockdownload": false,
                            "pruned": true,
                        }),
                        "getnetworkinfo" => json!({"version": 310100}),
                        "getblockheader" => match m.find(p[0].as_str().unwrap()) {
                            Some(i) => m.header(i),
                            None => return not_found(id),
                        },
                        "getblock" => match m.find(p[0].as_str().unwrap()) {
                            Some(i) => json!(m.chain[i].1),
                            None => return not_found(id),
                        },
                        "getblockhash" => json!(m.chain[p[0].as_u64().unwrap() as usize].0),
                        "estimatesmartfee" => json!({"feerate": 0.0001, "blocks": p[0]}),
                        "sendrawtransaction" => json!("txid"),
                        _ => {
                            return (StatusCode::NOT_FOUND, axum::Json(json!({"result": null,
                                "error": {"code": -32601, "message": "Method not found"}, "id": id})))
                                .into_response()
                        }
                    };
                    axum::Json(json!({"result": result, "error": null, "id": id})).into_response()
                }
            }),
        )
        .route(
            "/rest/headers/{file}",
            get(move |Path(file): Path<String>, Query(q): Query<Map<String, String>>| {
                let m = m.clone();
                async move {
                    let delay = {
                        let mut m = m.lock().unwrap();
                        if !m.rest {
                            return StatusCode::NOT_FOUND.into_response();
                        }
                        *m.calls.entry("rest headers".into()).or_default() += 1;
                        m.lock_delay
                    };
                    tokio::time::sleep(delay).await;
                    let m = m.lock().unwrap();
                    let count: usize = q["count"].parse().unwrap();
                    let list: Vec<Value> = match m.find(file.trim_end_matches(".json")) {
                        Some(i) => (i..m.chain.len()).take(count).map(|i| m.header(i)).collect(),
                        None => vec![],
                    };
                    axum::Json(list).into_response()
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/")
}

fn not_found(id: Value) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(
            json!({"result": null, "error": {"code": -5, "message": "Block not found"}, "id": id}),
        ),
    )
        .into_response()
}

struct T {
    mock: Shared_,
    proxy: Arc<Proxy>,
    url: String,
    http: reqwest::Client,
}

async fn setup(blocks: usize, rest: bool) -> T {
    setup_with(blocks, rest, STALE_AFTER).await
}

async fn setup_with(blocks: usize, rest: bool, stale_after: Duration) -> T {
    let mock = Arc::new(Mutex::new(Mock { rest, ..Default::default() }));
    mock.lock().unwrap().grow(blocks, 0);
    let upstream = mock_bitcoind(mock.clone()).await;
    let proxy = Proxy::new(Config {
        upstream,
        rest_upstream: None,
        user: "u".into(),
        pass: "p".into(),
        bearer: false,
        poll: Duration::from_millis(20),
        timeout: Duration::from_secs(30),
        stale_after,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(proxy.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    T { mock, proxy, url: format!("http://{addr}"), http: reqwest::Client::new() }
}

impl T {
    async fn rpc_with(
        &self,
        method: &str,
        params: Value,
        wait: Duration,
    ) -> Result<(StatusCode, Value), String> {
        let res = self
            .http
            .post(format!("{}/", self.url))
            .basic_auth("u", Some("p"))
            .timeout(wait)
            .json(&json!({"jsonrpc": "1.0", "id": "ldk", "method": method, "params": params}))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = res.status();
        Ok((status, res.json().await.map_err(|e| e.to_string())?))
    }

    /// The result, which must come within 300 ms.
    async fn quick(&self, method: &str, params: Value) -> Value {
        let (status, body) =
            self.rpc_with(method, params, Duration::from_millis(300)).await.unwrap();
        assert_eq!(status, StatusCode::OK, "{method}: {body}");
        assert_eq!(body["id"], "ldk");
        body["result"].clone()
    }

    fn calls(&self, method: &str) -> usize {
        self.mock.lock().unwrap().calls.get(method).copied().unwrap_or(0)
    }

    fn slow(&self, ms: u64) {
        self.mock.lock().unwrap().lock_delay = Duration::from_millis(ms);
    }

    fn tip(&self) -> (String, String) {
        self.mock.lock().unwrap().chain.last().unwrap().clone()
    }
}

/// While bitcoind holds its chain lock, ldk-node's chain calls are answered at once from
/// what bitcoind said last; fees and the mempool still go to bitcoind.
#[tokio::test]
async fn answers_from_what_bitcoind_said_while_its_chain_lock_is_busy() {
    let t = setup(5, false).await;
    // Not ready before bitcoind answered.
    let r = t.http.get(format!("{}/ready", t.url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    t.proxy.refresh().await.unwrap();
    let r: Value =
        t.http.get(format!("{}/ready", t.url)).send().await.unwrap().json().await.unwrap();
    assert_eq!(r["height"], 4);

    t.slow(2_000);
    let (tip, hex) = t.tip();
    let info = t.quick("getblockchaininfo", json!([])).await;
    assert_eq!(info["bestblockhash"], tip.as_str());
    assert_eq!(info["blocks"], 4);
    assert_eq!(t.quick("getbestblockhash", json!([])).await, tip.as_str());
    assert_eq!(t.quick("getblockcount", json!([])).await, 4);
    assert_eq!(t.quick("getblockheader", json!([tip])).await["height"], 4);
    assert_eq!(t.quick("getblock", json!([tip, 0])).await, hex.as_str());
    assert_eq!(t.quick("getblockhash", json!([4])).await, tip.as_str());
    assert_eq!(t.quick("getnetworkinfo", json!([])).await["version"], 310100);
    // Not in the chain lock: straight to bitcoind, with the caller's id.
    assert_eq!(t.quick("estimatesmartfee", json!([6])).await["blocks"], 6);
    assert_eq!(t.calls("estimatesmartfee"), 1);
    // Other forms go to bitcoind (and wait for it).
    let (status, body) =
        t.rpc_with("getblock", json!([tip]), Duration::from_secs(5)).await.unwrap();
    assert_eq!((status, &body["id"]), (StatusCode::OK, &json!("ldk")));
    assert_eq!(t.calls("getblock"), 2, "the tip's block once, then verbosity 1 forwarded");
}

/// A new block is shown once its header and block are here; a reorganization replaces the
/// heights it changed.
#[tokio::test]
async fn follows_new_blocks_and_reorganizations() {
    let t = setup(3, false).await;
    t.proxy.refresh().await.unwrap();
    t.mock.lock().unwrap().grow(2, 0);
    t.proxy.refresh().await.unwrap();
    assert_eq!(t.calls("getblock"), 3, "the first tip, then both new blocks");
    t.slow(2_000);
    let (tip, _) = t.tip();
    assert_eq!(t.quick("getblockcount", json!([])).await, 4);
    let new3 = t.mock.lock().unwrap().chain[3].clone();
    assert_eq!(t.quick("getblock", json!([new3.0, 0])).await, new3.1.as_str());
    assert_eq!(t.quick("getblockhash", json!([4])).await, tip.as_str());
    assert_eq!(t.calls("getblock"), 3, "answered from what was fetched");

    // Blocks 3 and 4 replaced by a longer fork.
    t.slow(0);
    {
        let mut m = t.mock.lock().unwrap();
        m.chain.truncate(3);
        m.grow(3, 7);
    }
    t.proxy.refresh().await.unwrap();
    let chain = t.mock.lock().unwrap().chain.clone();
    for (h, (x, _)) in chain.iter().enumerate().skip(2) {
        assert_eq!(t.quick("getblockhash", json!([h])).await, x.as_str(), "height {h}");
    }
    // The old blocks are still answered by their hash: a hash never changes its block.
    assert_eq!(t.quick("getblock", json!([new3.0, 0])).await, new3.1.as_str());
}

/// A slow answer is fetched once, however many ask, and kept when the asker gave up.
#[tokio::test]
async fn a_slow_answer_is_fetched_once_and_kept_for_the_next_ask() {
    let t = setup(4, false).await;
    t.proxy.refresh().await.unwrap();
    t.slow(400);
    let old = t.mock.lock().unwrap().chain[1].0.clone();
    // ldk-node gives up (here after 100 ms); the proxy keeps asking.
    assert!(t.rpc_with("getblockheader", json!([old]), Duration::from_millis(100)).await.is_err());
    let again = t.rpc_with("getblockheader", json!([old]), Duration::from_secs(5));
    let (r, _) = tokio::join!(again, async {});
    assert_eq!(r.unwrap().1["result"]["height"], 1);
    assert_eq!(t.calls("getblockheader"), 2, "the tip's at start, then this one once");
    // Many at once: one call.
    let old2 = t.mock.lock().unwrap().chain[2].0.clone();
    let asks: Vec<_> =
        (0..5).map(|_| t.rpc_with("getblock", json!([old2, 0]), Duration::from_secs(5))).collect();
    for r in futures_util::future::join_all(asks).await {
        assert_eq!(r.unwrap().0, StatusCode::OK);
    }
    assert_eq!(t.calls("getblock"), 2);
    // A broadcast reaches bitcoind even when ldk-node stopped waiting for it.
    assert!(t
        .rpc_with("sendrawtransaction", json!(["00"]), Duration::from_millis(50))
        .await
        .is_err());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(t.calls("sendrawtransaction"), 1);
}

/// bitcoind's errors reach ldk-node as bitcoind gave them, with ldk-node's id; a wrong
/// password is refused.
#[tokio::test]
async fn errors_and_credentials() {
    let t = setup(2, false).await;
    t.proxy.refresh().await.unwrap();
    let (status, body) =
        t.rpc_with("getblock", json!(["ff".repeat(32), 0]), Duration::from_secs(5)).await.unwrap();
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["error"]["code"], -5);
    assert_eq!(body["id"], "ldk");
    let r = t
        .http
        .post(format!("{}/", t.url))
        .basic_auth("u", Some("wrong"))
        .json(&json!({"method": "getblockcount", "params": [], "id": 1}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
}

/// A tip bitcoind has not confirmed for too long is not shown: the calls go to bitcoind
/// as if there were no proxy.
#[tokio::test]
async fn a_tip_bitcoind_no_longer_confirms_is_not_shown() {
    let t = setup_with(3, false, Duration::from_millis(200)).await;
    t.proxy.refresh().await.unwrap();
    assert_eq!(t.quick("getblockcount", json!([])).await, 2);
    // bitcoind moves on; the follower does not run here.
    t.mock.lock().unwrap().grow(1, 0);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let before = t.calls("getblockchaininfo");
    let info = t.quick("getblockchaininfo", json!([])).await;
    assert_eq!(info["blocks"], 3, "bitcoind's own answer");
    assert_eq!(t.calls("getblockchaininfo"), before + 1);
    let r = t.http.get(format!("{}/ready", t.url)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
}

/// With bitcoind's REST, one wait on its lock brings a header and every one after it.
#[tokio::test]
async fn headers_after_a_restart_come_in_one_rest_call() {
    let t = setup(10, true).await;
    t.proxy.refresh().await.unwrap();
    let rest = t.calls("rest headers");
    t.slow(100);
    let old = t.mock.lock().unwrap().chain[2].0.clone();
    assert_eq!(
        t.rpc_with("getblockheader", json!([old]), Duration::from_secs(5)).await.unwrap().1
            ["result"]["height"],
        2
    );
    assert_eq!(t.calls("rest headers"), rest + 1);
    for i in 3..10 {
        let x = t.mock.lock().unwrap().chain[i].0.clone();
        assert_eq!(t.quick("getblockheader", json!([x])).await["height"], i);
    }
    assert_eq!(t.calls("rest headers"), rest + 1);
    assert_eq!(t.calls("getblockheader"), 0, "no header asked one by one");
}

/// ldk-node's REST client (`bundled-rest`) gets the same answers.
#[tokio::test]
async fn rest_answers_like_bitcoind() {
    let t = setup(3, false).await;
    t.proxy.refresh().await.unwrap();
    t.slow(2_000);
    let (tip, hex) = t.tip();
    let get = |path: String| {
        let http = t.http.clone();
        let url = format!("{}/rest/{path}", t.url);
        async move { http.get(url).timeout(Duration::from_millis(300)).send().await.unwrap() }
    };
    let info: Value = get("chaininfo.json".into()).await.json().await.unwrap();
    assert_eq!(info["blocks"], 2);
    let headers: Value = get(format!("headers/1/{tip}.json")).await.json().await.unwrap();
    assert_eq!(headers[0]["hash"], tip.as_str());
    let block = get(format!("block/{tip}.bin")).await.bytes().await.unwrap();
    assert_eq!(hex::encode(&block), hex);
    let mut by_height = get("blockhashbyheight/2.bin".into()).await.bytes().await.unwrap().to_vec();
    by_height.reverse();
    assert_eq!(hex::encode(by_height), tip);
}
