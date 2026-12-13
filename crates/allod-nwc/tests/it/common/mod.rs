//! Shared harness: a real Nostr client talks to the NWC service through an in-process
//! relay; the Lightning node is the mock backend.
#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use allod_core::apps::NewApp;
use allod_core::{AppService, Wallet, WalletConfig};
use allod_keys::{NostrKeys, RecoveryPhrase};
use allod_ln::mock::MockBackend;
use allod_ln::LightningBackend;
use allod_nwc::NwcService;
use futures_util::StreamExt;
use nostr::nips::{nip04, nip44};
use nostr::prelude::*;
use nostr_sdk::client::{Client, ClientNotification};
use nostr_sdk::local_relay::{LocalRelay, LocalRelayBuilder, RateLimit};
use serde_json::{json, Value};

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

pub struct H {
    pub relay_url: String,
    pub apps: Arc<AppService>,
    pub node: Arc<MockBackend>,
    pub wallet: Arc<Wallet>,
    pub pool: sqlx::AnyPool,
    pub nwc: Arc<NwcService>,
    pub push: Arc<allod_core::PushService>,
    _relay: LocalRelay,
    _dir: tempfile::TempDir,
}

pub async fn harness() -> H {
    // Public relays allow ~60 events a minute; the tests send far more than one wallet
    // normally would, so the test relay allows more.
    let relay = LocalRelayBuilder::default()
        .rate_limit(RateLimit { max_reqs: 500, notes_per_minute: 10_000 })
        .build();
    let relay_url = serve_relay(relay.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/n.db", dir.path().display());
    allod_db::Db::connect(&url).await.unwrap();
    let pool = allod_db::Db::any_pool(&url).await.unwrap();
    let node = Arc::new(MockBackend::new());
    let backend = node.clone() as Arc<dyn LightningBackend>;
    let wallet = Wallet::new(
        pool.clone(),
        backend.clone(),
        WalletConfig {
            settle_safety_blocks: 3,
            sync_timeout: Duration::from_millis(300),
            reconcile_interval: Duration::from_secs(3600),
            poll_interval: Duration::from_millis(20),
        },
    );
    wallet.reconcile().await.unwrap();
    wallet.start();
    let keys = Arc::new(NostrKeys::from_phrase(&RecoveryPhrase::parse(PHRASE).unwrap()).unwrap());
    let pool_copy = pool.clone();
    let apps = AppService::new(pool, keys, vec![relay_url.clone()], vec![]);
    apps.set_avatar_dir(dir.path().join("avatars"));
    apps.allow_local_icons(true);
    let nwc = NwcService::new_allow_private_relays(apps.clone(), wallet.clone(), backend);
    // Device notifications, with a local test push service allowed.
    let push = allod_core::PushService::new(pool_copy.clone(), &[4; 32], wallet.clone(), None);
    push.allow_local_endpoints();
    push.start();
    nwc.set_push(push.clone());
    nwc.start();
    H {
        relay_url,
        apps,
        node,
        wallet,
        pool: pool_copy,
        nwc: nwc.clone(),
        push,
        _relay: relay,
        _dir: dir,
    }
}

/// Serves `relay` on a loopback port with Nagle's algorithm off. `LocalRelay::run` leaves
/// it on, and every small frame written while an earlier one is unacknowledged then waits
/// for the peer's delayed ACK (40 ms on Linux): a request and its answer took ~45 ms
/// instead of ~2 ms. The WebSocket handshake is done here; the relay takes the stream after.
async fn serve_relay(relay: LocalRelay) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, peer)) = listener.accept().await {
            stream.set_nodelay(true).unwrap();
            let relay = relay.clone();
            tokio::spawn(async move {
                // The client sends nothing after its request until it has the answer, so
                // reading up to the blank line never takes WebSocket frames.
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read_exact(&mut byte).await.is_err() || head.len() > 16 * 1024 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head);
                let Some(key) = head.lines().find_map(|l| {
                    let (name, value) = l.split_once(':')?;
                    name.trim().eq_ignore_ascii_case("sec-websocket-key").then(|| value.trim())
                }) else {
                    return;
                };
                let reply = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                    derive_accept_key(key.as_bytes())
                );
                if stream.write_all(reply.as_bytes()).await.is_ok() {
                    let _ = relay.take_connection(stream, peer).await;
                }
            });
        }
    });
    format!("ws://{addr}")
}

/// A NWC client for one connection.
pub struct C {
    pub client: Client,
    pub keys: Keys,
    pub wallet: PublicKey,
    pub inbox: std::sync::Arc<std::sync::Mutex<Vec<(u16, Value)>>>,
    pub all_kinds: std::sync::Arc<std::sync::Mutex<Vec<u16>>>,
}

impl C {
    pub fn new(client: Client, keys: Keys, wallet: PublicKey) -> C {
        let c =
            C { client, keys, wallet, inbox: Default::default(), all_kinds: Default::default() };
        let (mut n, inbox, kinds, keys, wallet) = (
            c.client.notifications(),
            c.inbox.clone(),
            c.all_kinds.clone(),
            c.keys.clone(),
            c.wallet,
        );
        tokio::spawn(async move {
            while let Some(msg) = n.next().await {
                if let ClientNotification::Event { event, .. } = msg {
                    let plain = match event.kind.as_u16() {
                        23197 => nip44::decrypt(keys.secret_key(), &wallet, &event.content).ok(),
                        23196 => nip04::decrypt(keys.secret_key(), &wallet, &event.content).ok(),
                        _ => None,
                    };
                    if let Some(p) = plain {
                        kinds.lock().unwrap().push(event.kind.as_u16());
                        if let Ok(v) = serde_json::from_str(&p) {
                            inbox.lock().unwrap().push((event.kind.as_u16(), v));
                        }
                    }
                }
            }
        });
        c
    }
}

impl H {
    /// A connection on Main, or with `isolated` one inside a new, empty account.
    pub async fn connect(&self, scopes: &[&str], budget: Option<i64>, isolated: bool) -> (C, i64) {
        self.connect_with(NewApp {
            name: "test".into(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            max_amount_msat: budget,
            budget_renewal: Some("monthly".into()),
            new_account: isolated.then(|| allod_core::apps::NewAccountRef { name: "test".into() }),
            ..Default::default()
        })
        .await
    }

    /// An account (SPEC §10) and a client for its connection.
    pub async fn account(&self, name: &str) -> (C, i64) {
        let (c, id) = self
            .connect_idle(NewApp {
                name: name.into(),
                kind: Some("account".into()),
                ..Default::default()
            })
            .await;
        c.wait_until_served().await;
        (c, id)
    }

    pub async fn connect_with(&self, req: NewApp) -> (C, i64) {
        let (c, id) = self.connect_idle(req).await;
        // Let the service resubscribe after the change (1 s debounce).
        tokio::time::sleep(Duration::from_millis(1600)).await;
        (c, id)
    }

    /// A connection whose client is subscribed, without waiting for the service to listen.
    pub async fn connect_idle(&self, req: NewApp) -> (C, i64) {
        let (app, uri) =
            self.apps.create(req, None, Timestamp::now().as_secs() as i64).await.unwrap();
        let uri = uri.unwrap();
        let secret = uri.split("secret=").nth(1).unwrap();
        let keys = Keys::parse(secret).unwrap();
        assert_eq!(keys.public_key().to_hex(), app.app_pubkey);
        let client = Client::builder().build();
        client.add_relay(self.relay_url.as_str()).await.unwrap();
        client.connect().await;
        let wallet = PublicKey::from_hex(app.wallet_pubkey.as_deref().unwrap()).unwrap();
        client
            .subscribe(
                Filter::new()
                    .kinds([
                        Kind::WalletConnectResponse,
                        Kind::Custom(23197),
                        Kind::WalletConnectNotification,
                    ])
                    .pubkey(keys.public_key()),
            )
            .await
            .unwrap();
        (C::new(client, keys, wallet), app.id)
    }
}

impl C {
    /// Waits until the service answers this connection. It resubscribes after a change
    /// (1 s debounce, then a refresh of machine-dependent length); a request sent before
    /// that is never answered. Sends a request, so it is for connections whose tests do
    /// not depend on having sent none (the service answers NIP-44 once one was sent).
    pub async fn wait_until_served(&self) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let n = self.client.notifications();
            let e = self.send_raw(json!({"method": "get_info", "params": {}}), false, vec![]).await;
            if self.wait_response_on(n, e.id, false, Duration::from_secs(2)).await.is_some() {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the NWC service never subscribed for this connection"
            );
        }
    }

    pub async fn send_raw(&self, body: Value, nip04_mode: bool, extra: Vec<Tag>) -> Event {
        let text = body.to_string();
        let mut tags = vec![Tag::public_key(self.wallet)];
        let content = if nip04_mode {
            nip04::encrypt(self.keys.secret_key(), &self.wallet, &text).unwrap()
        } else {
            tags.push(Tag::custom("encryption", ["nip44_v2"]));
            nip44::encrypt(self.keys.secret_key(), &self.wallet, &text, nip44::Version::V2).unwrap()
        };
        tags.extend(extra);
        let event = EventBuilder::new(Kind::WalletConnectRequest, content)
            .tags(tags)
            .finalize(&self.keys)
            .unwrap();
        self.client.send_event(&event).await.unwrap();
        event
    }

    pub async fn wait_response(
        &self,
        request: EventId,
        nip04_mode: bool,
        timeout: Duration,
    ) -> Option<Value> {
        let n = self.client.notifications();
        self.wait_response_on(n, request, nip04_mode, timeout).await
    }

    /// Like `wait_response`, on a receiver made before the request was sent.
    pub async fn wait_response_on(
        &self,
        mut n: std::pin::Pin<Box<dyn futures_util::Stream<Item = ClientNotification> + Send>>,
        request: EventId,
        nip04_mode: bool,
        timeout: Duration,
    ) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(tokio::time::Instant::now())?;
            match tokio::time::timeout(left, n.next()).await {
                Ok(Some(ClientNotification::Event { event, .. }))
                    if event.kind == Kind::WalletConnectResponse
                        && event.tags.event_ids().any(|e| e == request) =>
                {
                    let plain = if nip04_mode {
                        nip04::decrypt(self.keys.secret_key(), &self.wallet, &event.content)
                            .unwrap()
                    } else {
                        nip44::decrypt(self.keys.secret_key(), &self.wallet, &event.content)
                            .unwrap()
                    };
                    return Some(serde_json::from_str(&plain).unwrap());
                }
                Ok(Some(_)) => continue,
                _ => return None,
            }
        }
    }

    /// Sends a request and waits for the answer; backs off and retries on `RATE_LIMITED`,
    /// like a well-behaved client.
    pub async fn call(&self, method: &str, params: Value) -> Value {
        for _ in 0..20 {
            let tags = if method == "create_connection" {
                vec![Tag::expiration(Timestamp::from(Timestamp::now().as_secs() + 600))]
            } else {
                vec![]
            };
            // Listen before sending: a fast answer must not slip past the receiver.
            let n = self.client.notifications();
            let e = self.send_raw(json!({"method": method, "params": params}), false, tags).await;
            let r = self
                .wait_response_on(n, e.id, false, Duration::from_secs(10))
                .await
                .unwrap_or_else(|| panic!("no response to {method}"));
            if r["error"]["code"] != "RATE_LIMITED" {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        panic!("{method}: still rate limited")
    }
}

impl C {
    /// Waits for a new kind 23197 (NIP-44) notification of `kind`. Notifications are
    /// ephemeral events, so they are collected live from connect time.
    pub async fn wait_notification(&self, kind: &str, timeout: Duration) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let mut inbox = self.inbox.lock().unwrap();
                if let Some(i) =
                    inbox.iter().position(|(k, v)| *k == 23197 && v["notification_type"] == kind)
                {
                    return Some(inbox.remove(i).1["notification"].clone());
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Kinds of every notification received so far (23196 = NIP-04, 23197 = NIP-44).
    pub fn notification_kinds(&self) -> Vec<u16> {
        self.all_kinds.lock().unwrap().clone()
    }
}

/// A local web server with pictures for app icons: `/icon.png` (a PNG), `/page.svg`
/// (an SVG, refused), `/big.png` (over 512 KiB) and `/moved` (redirect to the PNG).
#[allow(dead_code)]
pub async fn image_server() -> String {
    use axum::http::header;
    use axum::response::{IntoResponse, Redirect};
    use axum::routing::get;
    let app = axum::Router::new()
        .route(
            "/icon.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], ICON_PNG.to_vec()) }),
        )
        .route(
            "/page.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    "<svg xmlns='http://www.w3.org/2000/svg'/>",
                )
            }),
        )
        .route(
            "/big.png",
            get(|| async {
                let mut b = ICON_PNG.to_vec();
                b.resize(600 * 1024, 0);
                ([(header::CONTENT_TYPE, "image/png")], b).into_response()
            }),
        )
        .route("/moved", get(|| async { Redirect::temporary("/icon.png") }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// The bytes `image_server` serves at `/icon.png`.
#[allow(dead_code)]
pub const ICON_PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really a picture";
