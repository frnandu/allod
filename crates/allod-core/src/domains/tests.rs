use std::sync::{Arc, Mutex};

use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use super::*;
use crate::apps::NewApp;
use crate::wallet::Tx;

/// The mock Njalla wallet and registrations: (balance €, owned domains, top-ups asked).
static NJALLA_ACCOUNT: Mutex<(u64, Vec<String>, u32)> = Mutex::new((0, Vec::new(), 0));

/// A stand-in Njalla API keeping records in memory; checks the token.
async fn njalla_mock() -> (Arc<Mutex<Vec<Value>>>, String) {
    let recs: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![
        // A record the owner made: the A record Allod sets replaces it.
        json!({"id": 1, "name": "pay", "type": "A", "content": "198.51.100.1", "ttl": 3600}),
        json!({"id": 2, "name": "@", "type": "MX", "content": "mail.example", "ttl": 3600}),
    ]));
    let r2 = recs.clone();
    let app = Router::new().route(
        "/api/1/",
        post(move |headers: HeaderMap, Json(b): Json<Value>| {
            let recs = r2.clone();
            async move {
                if b["method"] != "add-token"
                    && headers.get("authorization").and_then(|v| v.to_str().ok())
                        != Some("Njalla good-token")
                {
                    return Json(json!({"error": {"code": 403, "message": "Permission denied"}}));
                }
                let p = &b["params"];
                // The website's own call: a logged-in session and its CSRF header.
                if b["method"] == "add-token" {
                    let cookie = headers.get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("");
                    let csrf = headers.get("x-csrftoken").and_then(|v| v.to_str().ok());
                    if !cookie.contains("sessionid=ok") || csrf != Some("csrf-1") {
                        return Json(json!({"error": {"code": 403, "message": "Permission denied"}}));
                    }
                    assert_eq!(p["comment"], "Allod");
                    return Json(json!({"result": {"comment": "Allod", "key": "good-token"}}));
                }
                // Search, wallet and registration.
                {
                    let mut acct = NJALLA_ACCOUNT.lock().unwrap();
                    let result = match b["method"].as_str() {
                        Some("get-tlds") => Some(json!({".com": {"price": 15, "max_years": 10, "dnssec": true}})),
                        Some("find-domains") => {
                            let q = p["query"].as_str().unwrap_or_default().to_string();
                            let status = if q == "taken.com" { "taken" } else { "available" };
                            Some(json!({"domains": [{"name": q, "status": status, "price": 15},
                                {"name": "other.org", "status": "available", "price": 15}]}))
                        }
                        Some("get-balance") => Some(json!({"balance": acct.0})),
                        Some("add-payment") => {
                            acct.2 += 1;
                            assert_eq!(p["via"], "bitcoin");
                            Some(json!({"id": "PAY1", "amount": p["amount"], "amount_btc": "0.000250",
                                "address": "bc1qtest", "uri": "bitcoin:bc1qtest?amount=0.000250",
                                "status": "Waiting for transaction"}))
                        }
                        Some("get-payment") => Some(json!({"id": "PAY1", "status": "Waiting for transaction"})),
                        Some("register-domain") => {
                            let d = p["domain"].as_str().unwrap().to_string();
                            assert!(acct.0 >= 15, "registered only when funded");
                            acct.0 -= 15;
                            acct.1.push(d);
                            Some(json!({"task": "T1"}))
                        }
                        Some("check-task") => Some(json!({"id": "T1", "status": {"status": "done"}})),
                        Some("get-domain") => {
                            let d = p["domain"].as_str().unwrap_or_default();
                            if !acct.1.iter().any(|x| x == d) {
                                return Json(json!({"error": {"code": 404, "message": "not found"}}));
                            }
                            Some(json!({"name": d}))
                        }
                        Some("edit-domain") => Some(json!({"name": p["domain"], "dnssec": p["dnssec"]})),
                        _ => None,
                    };
                    if let Some(r) = result {
                        return Json(json!({"result": r}));
                    }
                }
                let mut recs = recs.lock().unwrap();
                match b["method"].as_str() {
                    Some("list-domains") => {
                        Json(json!({"result": {"domains": [{"name": "example.net"}]}}))
                    }
                    Some("list-records") => {
                        assert_eq!(p["domain"], "example.net");
                        Json(json!({"result": {"records": *recs}}))
                    }
                    Some("add-record") => {
                        let id = 100 + recs.len();
                        recs.push(json!({"id": id, "name": p["name"], "type": p["type"], "content": p["content"]}));
                        Json(json!({"result": {"id": id}}))
                    }
                    Some("remove-record") => {
                        let id = p["id"].as_str().unwrap_or_default().to_string();
                        recs.retain(|r| {
                            r["id"].as_u64().map(|n| n.to_string()).as_deref() != Some(id.as_str())
                        });
                        Json(json!({"result": {}}))
                    }
                    _ => Json(json!({"error": {"code": 400, "message": "bad method"}})),
                }
            }
        }),
    );
    // The website: sign-up form, confirmation link (logs the session in), settings page.
    let form = r#"<form method="post"><input type="hidden" name="csrfmiddlewaretoken" value="csrf-1"></form>"#;
    let app = app
        .route(
            "/signup/",
            axum::routing::get(move || async move {
                (
                    [("set-cookie", "csrftoken=csrf-1; Path=/")],
                    axum::response::Html(format!(r#"{form}<input name="password_confirm">"#)),
                )
            })
            .post(|headers: HeaderMap, body: String| async move {
                assert!(body.contains("csrfmiddlewaretoken=csrf-1"), "{body}");
                assert!(body.contains("%40uid.ovh"), "{body}");
                assert!(headers.get("referer").is_some());
                axum::response::Html("Please confirm your account to login to Njalla.".to_string())
            }),
        )
        .route(
            "/signin/",
            post(|body: String| async move {
                assert!(body.contains("cnonce="), "{body}");
                ([("set-cookie", "sessionid=ok; Path=/; HttpOnly")], "")
            }),
        )
        .route(
            "/a/{code}",
            axum::routing::get(
                |axum::extract::Path(code): axum::extract::Path<String>| async move {
                    assert_eq!(code, "ImVtYWls:1xQ:sig");
                    ([("set-cookie", "sessionid=ok; Path=/; HttpOnly")], "")
                },
            ),
        )
        .route(
            "/settings/api/",
            axum::routing::get(move |headers: HeaderMap| async move {
                let cookie = headers.get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("");
                // Like the real page: no CSRF field, only the `csrftoken` cookie.
                if cookie.contains("sessionid=ok") {
                    return (
                        [("set-cookie", "csrftoken=csrf-1; Path=/")],
                        axum::response::Html("<div class=\"tokenlist\"></div>".to_string()),
                    );
                }
                ([("set-cookie", "csrftoken=csrf-1; Path=/")], axum::response::Html(if false {
                    form.to_string()
                } else {
                    r#"<form id="login"><input type="hidden" name="csrfmiddlewaretoken" value="csrf-1"><input type="hidden" name="cnonce" value=""><input type="hidden" name="nonce" value="0"></form>"#.into()
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (recs, format!("http://{addr}/api/1/"))
}

/// A stand-in deSEC API keeping record sets in memory; checks the token.
async fn desec_mock() -> (Arc<Mutex<Vec<Value>>>, String) {
    use axum::extract::{Path, State};
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    type Sets = Arc<Mutex<Vec<Value>>>;
    let sets: Sets = Arc::new(Mutex::new(vec![
        // The owner's own records: Allod's A record replaces this one, the MX stays.
        json!({"subname": "pay", "type": "A", "ttl": 3600, "records": ["198.51.100.1"]}),
        json!({"subname": "", "type": "MX", "ttl": 3600, "records": ["10 mail.example."]}),
    ]));
    fn authed(h: &HeaderMap) -> bool {
        h.get("authorization").and_then(|v| v.to_str().ok()) == Some("Token good-token")
    }
    fn denied() -> axum::response::Response {
        (StatusCode::UNAUTHORIZED, Json(json!({"detail": "Invalid token."}))).into_response()
    }
    let app = Router::new()
        .route(
            "/api/v1/domains/",
            get(|h: HeaderMap| async move {
                if !authed(&h) {
                    return denied();
                }
                Json(json!([{"name": "example.org"}, {"name": "other.net"}])).into_response()
            }),
        )
        .route(
            "/api/v1/domains/{zone}/",
            get(|h: HeaderMap, Path(zone): Path<String>| async move {
                if !authed(&h) {
                    return denied();
                }
                assert_eq!(zone, "example.org");
                Json(json!({"name": zone, "keys": [{"dnskey": "257 3 13 abc", "managed": true,
                    "ds": ["13746 13 4 aaaa", "13746 13 2 5802e9a6"]}]}))
                .into_response()
            }),
        )
        .route(
            "/api/v1/domains/{zone}/rrsets/",
            get(|h: HeaderMap, State(sets): State<Sets>| async move {
                if !authed(&h) {
                    return denied();
                }
                Json(Value::Array(sets.lock().unwrap().clone())).into_response()
            })
            .patch(
                |h: HeaderMap, State(sets): State<Sets>, Json(body): Json<Value>| async move {
                    if !authed(&h) {
                        return denied();
                    }
                    let mut sets = sets.lock().unwrap();
                    for new in body.as_array().unwrap() {
                        sets.retain(|s| {
                            !(s["subname"] == new["subname"] && s["type"] == new["type"])
                        });
                        if !new["records"].as_array().unwrap().is_empty() {
                            sets.push(new.clone());
                        }
                    }
                    Json(body).into_response()
                },
            ),
        )
        .route(
            "/api/v1/domains/{zone}/rrsets/{sub}/{kind}/",
            get(
                |h: HeaderMap,
                 State(sets): State<Sets>,
                 Path((_zone, sub, kind)): Path<(String, String, String)>| async move {
                    if !authed(&h) {
                        return denied();
                    }
                    let sub = if sub == "@" { String::new() } else { sub };
                    match sets
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|s| s["subname"] == sub && s["type"] == kind)
                    {
                        Some(s) => Json(s.clone()).into_response(),
                        None => (StatusCode::NOT_FOUND, Json(json!({"detail": "Not found."})))
                            .into_response(),
                    }
                },
            ),
        )
        .with_state(sets.clone())
        // Account: captcha "ABCDE", activation code "code12345", then login and tokens.
        .route(
            "/api/v1/captcha/",
            post(|| async { Json(json!({"id": "cap-1", "challenge": "iVBORw0KGgo="})) }),
        )
        .route(
            "/api/v1/auth/",
            post(|Json(b): Json<Value>| async move {
                assert!(b["email"].as_str().unwrap().ends_with("@uid.ovh"));
                assert_eq!(b["outreach_preference"], false);
                if b["captcha"]["solution"] != "ABCDE" {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"captcha": ["Solution wrong."]})),
                    )
                        .into_response();
                }
                StatusCode::ACCEPTED.into_response()
            }),
        )
        .route(
            "/api/v1/v/activate-account/{code}/",
            post(|Path(code): Path<String>| async move {
                if code == "code12345" {
                    Json(json!({"detail": "Success!"})).into_response()
                } else {
                    (StatusCode::NOT_FOUND, Json(json!({"detail": "Not found."}))).into_response()
                }
            }),
        )
        .route(
            "/api/v1/auth/login/",
            post(|Json(b): Json<Value>| async move {
                assert_eq!(b["password"].as_str().unwrap().len(), 48);
                Json(json!({"id": "l1", "token": "login-token"}))
            }),
        )
        .route(
            "/api/v1/auth/tokens/",
            post(|h: HeaderMap, Json(b): Json<Value>| async move {
                assert_eq!(h.get("authorization").unwrap(), "Token login-token");
                assert_eq!(b["perm_create_domain"], true);
                (StatusCode::CREATED, Json(json!({"id": "t1", "token": "good-token"})))
            }),
        )
        .route("/api/v1/auth/logout/", post(|| async { StatusCode::NO_CONTENT }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (sets, format!("http://{addr}/api/v1/"))
}

struct T {
    svc: Arc<DomainService>,
    apps: Arc<AppService>,
    wallet: Arc<Wallet>,
    node: Arc<allod_ln::mock::MockBackend>,
    db: Db,
    _dir: tempfile::TempDir,
}

/// The service on a fresh database; `before` runs first (legacy state to migrate).
async fn harness<F>(cfg: DomainConfig, before: F) -> T
where
    F: AsyncFnOnce(&Db, &SecretStore, &Arc<AppService>),
{
    harness_with(cfg, allod_ln::mock::MockBackend::new(), Default::default(), before).await
}

/// [`harness`] on a given mock node and wallet settings.
async fn harness_with<F>(
    cfg: DomainConfig,
    node: allod_ln::mock::MockBackend,
    wallet_cfg: crate::wallet::WalletConfig,
    before: F,
) -> T
where
    F: AsyncFnOnce(&Db, &SecretStore, &Arc<AppService>),
{
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/d.db", dir.path().display());
    let db = Db::connect(&url).await.unwrap();
    let pool = Db::any_pool(&url).await.unwrap();
    let node = Arc::new(node);
    let backend: Arc<dyn allod_ln::LightningBackend> = node.clone();
    let wallet = Wallet::new(pool.clone(), backend, wallet_cfg);
    let phrase = allod_keys::RecoveryPhrase::generate().unwrap();
    let keys = allod_keys::NostrKeys::from_phrase(&phrase).unwrap();
    let apps =
        AppService::new(pool.clone(), Arc::new(keys), vec!["wss://relay.example".into()], vec![]);
    let secrets = SecretStore::new(dir.path().join("secrets"));
    before(&db, &secrets, &apps).await;
    let (wc, ac) = (Arc::new(OnceCell::new()), Arc::new(OnceCell::new()));
    let _ = wc.set(wallet.clone());
    let _ = ac.set(apps.clone());
    let cfg = DomainConfig {
        // Nothing listens here, so the reachability check fails fast.
        tls_check_addr: Some("127.0.0.1:9".into()),
        ..cfg
    };
    let svc = DomainService::load(db.clone(), pool, secrets, cfg, wc, ac).await.unwrap();
    T { svc, apps, wallet, node, db, _dir: dir }
}

/// Marks a gateway's tunnel as just connected, so it can be chosen for domains and Lightning.
async fn connect(svc: &DomainService, id: i64) {
    sqlx::query("UPDATE gateways SET state = 'active', last_handshake_at = $1 WHERE id = $2")
        .bind(now())
        .bind(id)
        .execute(&svc.pool)
        .await
        .unwrap();
}

async fn account(apps: &AppService, name: &str, user: Option<&str>) -> i64 {
    let (a, _) = apps
        .create(
            NewApp {
                name: name.into(),
                kind: Some("account".into()),
                lud16_username: user.map(str::to_string),
                ..Default::default()
            },
            None,
            now(),
        )
        .await
        .unwrap();
    a.id
}

#[tokio::test]
async fn nip05_is_scoped_to_served_own_domains() {
    use nostr::prelude::*;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let served = t.svc.add_domain("id.example.org", None, None, true).await.unwrap();
    let unserved = t.svc.add_domain("dns.example.org", None, None, false).await.unwrap();
    let key = Keys::generate().public_key();
    let npub = key.to_bech32().unwrap();

    assert!(t.svc.nip05_add(unserved, "alice", &npub).await.is_err());
    assert!(t.svc.nip05_add(served, "alice", "bad").await.is_err());
    assert!(t.svc.nip05_add(served, "admin", &npub).await.is_err());
    t.svc.nip05_add(served, "Alice", &npub).await.unwrap();
    t.svc.nip05_add(served, "_", &npub).await.unwrap();
    let kid = account(&t.apps, "Kid", None).await;
    let names = t.svc.nip05_list().await.unwrap();
    let alice = names.iter().find(|n| n.username == "alice").unwrap().id;
    let root = names.iter().find(|n| n.username == "_").unwrap().id;
    t.svc.nip05_set_account(alice, Some(kid)).await.unwrap();
    assert_eq!(
        t.svc.nip05_list().await.unwrap().iter().find(|n| n.id == alice).unwrap().account_id,
        Some(kid)
    );
    assert!(matches!(
        t.svc.nip05_set_account(root, Some(kid)).await,
        Err(DomainError::Conflict(_))
    ));
    t.svc.nip05_set_account(alice, None).await.unwrap();
    assert!(matches!(t.svc.nip05_add(served, "alice", &npub).await, Err(DomainError::Conflict(_))));
    assert_eq!(
        t.svc.nip05_names("ID.Example.org:443", "alice").await.unwrap().unwrap(),
        json!({"names": {"alice": key.to_hex()}})
    );
    assert_eq!(
        t.svc.nip05_names("id.example.org", "unknown").await.unwrap().unwrap(),
        json!({"names": {}})
    );
    assert!(t.svc.nip05_names("dns.example.org", "alice").await.unwrap().is_none());
    assert!(t.svc.nip05_names("evil.example.org", "alice").await.unwrap().is_none());
    let names = t.svc.nip05_list().await.unwrap();
    for name in names {
        t.svc.nip05_remove(name.id).await.unwrap();
    }
    assert_eq!(t.svc.nip05_list().await.unwrap().len(), 0);
    t.svc.nip05_add(served, "alice", &npub).await.unwrap();
    t.svc.remove_domain(served).await.unwrap();
    assert!(t.svc.nip05_list().await.unwrap().is_empty(), "domain deletion cascades");
}

#[tokio::test]
async fn the_single_public_name_moves_into_the_tables() {
    let t = harness(Default::default(), async |db: &Db, secrets: &SecretStore, apps: &Arc<AppService>| {
        account(apps, "Alice", Some("alice")).await;
        let old = json!({
            "mode": "own", "name": "pay.example.net", "exposure": "private",
            "main_username": "sats", "main_offer": "o1", "offers": {"1": "o2"}, "changed_at": 5,
            "dns": {"provider": "njalla", "a_record": "203.0.113.10", "managed": {
                "A pay@example.net": {"id": "7", "zone": "example.net", "kind": "A", "name": "pay", "content": "203.0.113.10"}
            }},
            "twelve": {"main": {"user_name": "brave.penguin", "domain": "twelve.cash",
                "offer_id": "o9", "custom": false, "verified": true, "created_at": 1}},
        });
        db.config_set(crate::public_name::CONFIG_KEY, &old.to_string(), false).await.unwrap();
        secrets.write("dns_token", "good-token").unwrap();
    })
    .await;
    let pool = &t.svc.pool;
    let domains = store::list_domains(pool).await.unwrap();
    assert_eq!(domains.len(), 1);
    let d = &domains[0];
    assert_eq!(d.name, "pay.example.net");
    assert!(!d.direct && d.served(), "served through the relay's gateway");
    assert_eq!(d.managed.len(), 1);
    let p = store::list_providers(pool).await.unwrap();
    assert_eq!((p.len(), p[0].kind.as_str()), (1, "njalla"));
    assert_eq!(d.dns_provider_id, Some(p[0].id));
    let token = t.svc.secrets.read(&provider_secret(p[0].id)).unwrap().unwrap();
    assert_eq!(token.as_str(), "good-token");
    assert!(t.svc.secrets.read("dns_token").unwrap().is_none());
    let g = store::list_gateways(pool).await.unwrap();
    assert_eq!((g[0].ipv4.as_deref(), g[0].mode.as_str()), (Some("203.0.113.10"), "shared"));
    let mut users: Vec<_> = store::addresses(pool, None)
        .await
        .unwrap()
        .into_iter()
        .map(|a| (a.username, a.app_id.is_some()))
        .collect();
    users.sort();
    assert_eq!(users, vec![("alice".into(), true), ("sats".into(), false)]);
    // The legacy fields are gone; the registry names stay.
    let entry = t.db.config_get(crate::public_name::CONFIG_KEY).await.unwrap().unwrap();
    let cfg: Value = serde_json::from_str(&entry.value).unwrap();
    assert!(cfg.get("mode").is_none() && cfg.get("dns").is_none());
    assert!(cfg.get("main_username").is_none());
    assert_eq!(cfg["twelve"]["main"]["user_name"], "brave.penguin");
    let lud16: Vec<(Option<String>,)> =
        sqlx::query_as("SELECT lud16_username FROM apps").fetch_all(pool).await.unwrap();
    assert!(lud16.iter().all(|(u,)| u.is_none()));
}

#[tokio::test]
async fn addresses_are_per_domain_and_follow_the_accounts() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let a = t.svc.add_domain("https://A.Example.com/", None, None, false).await.unwrap();
    let b = t.svc.add_domain("b.example.com", None, None, true).await.unwrap();
    assert!(matches!(
        t.svc.add_domain("a.example.com", None, None, false).await,
        Err(DomainError::Conflict(_))
    ));
    assert!(t.svc.add_domain("c.example.com", None, Some(1), true).await.is_err(), "both ways");
    let kid = account(&t.apps, "Kid", None).await;
    let main = t.svc.add_address(a, "sats", None).await.unwrap();
    assert!(main.offer_id.is_some(), "its offer at once");
    // The same username on another domain, for another account.
    t.svc.add_address(b, "sats", Some(kid)).await.unwrap();
    assert!(matches!(t.svc.add_address(a, "sats", Some(kid)).await, Err(DomainError::Conflict(_))));
    assert!(t.svc.add_address(a, "admin", None).await.is_err(), "reserved");
    t.svc.reconcile().await;
    let v = t.svc.view().await.unwrap();
    let da = &v["domains"][0];
    assert_eq!(da["name"], "a.example.com");
    assert_eq!(da["served"], false);
    assert_eq!(da["addresses"][0]["address"], "sats@a.example.com");
    assert_eq!(da["addresses"][0]["record_name"], "sats.user._bitcoin-payment.a.example.com.");
    assert!(da["addresses"][0]["txt"].as_str().unwrap().starts_with("bitcoin:?lno=lno1"));
    assert_eq!(da["records"].as_array().unwrap().len(), 1, "no A record without a gateway");
    let db_ = &v["domains"][1];
    assert_eq!(db_["addresses"][0]["target"], kid.to_string());
    assert_eq!(db_["addresses"][0]["account_name"], "Kid");
    assert_eq!(db_["reach"]["state"], "waiting_for_certificate");
    // Each address has its own offer, described with the address.
    let offers = t.wallet.offers(None).await.unwrap();
    let o = offers.iter().find(|o| Some(&o.offer_id) == main.offer_id.as_ref()).unwrap();
    assert_eq!(o.description.as_deref(), Some("₿sats@a.example.com"));

    // Certificates and LNURL only for served domains.
    assert!(!t.svc.allows_certificate("a.example.com").await);
    assert!(t.svc.allows_certificate("B.example.com.").await);
    assert!(t.svc.lnurl_target("a.example.com", "sats").await.is_none());
    let tgt = t.svc.lnurl_target("b.example.com:443", "SATS").await.unwrap();
    assert_eq!(tgt.app_id, Some(kid));
    // BIP-353 only: LNURL stops answering for it, and comes back when switched on.
    let kid_addr = store::addresses(&t.svc.pool, Some(b)).await.unwrap()[0].id;
    t.svc.set_address_lnurl(kid_addr, false).await.unwrap();
    assert!(t.svc.lnurl_target("b.example.com", "sats").await.is_none());
    assert_eq!(t.svc.view().await.unwrap()["domains"][1]["addresses"][0]["lnurl_enabled"], false);
    t.svc.set_address_lnurl(kid_addr, true).await.unwrap();
    assert!(t.svc.lnurl_target("b.example.com", "sats").await.is_some());
    // Pointed at Main: its old offer is disabled and a new one, owned by Main, replaces it.
    let before = store::address(&t.svc.pool, kid_addr).await.unwrap().unwrap();
    t.svc.set_address_target(kid_addr, None).await.unwrap();
    let after = store::address(&t.svc.pool, kid_addr).await.unwrap().unwrap();
    assert_eq!(after.app_id, None);
    assert!(after.offer_id.is_some() && after.offer_id != before.offer_id);
    let offers = t.wallet.offers(None).await.unwrap();
    let old = offers.iter().find(|o| Some(&o.offer_id) == before.offer_id.as_ref()).unwrap();
    assert_eq!(old.state, "disabled");
    assert_eq!(t.svc.lnurl_target("b.example.com", "sats").await.unwrap().app_id, None);
    assert!(t.svc.set_address_target(kid_addr, Some(9_999)).await.is_err(), "no such account");
    t.svc.set_address_target(kid_addr, Some(kid)).await.unwrap();
    // LNURL only: no TXT record listed; neither kind is refused.
    t.svc.set_address_kinds(kid_addr, Some(true), Some(false)).await.unwrap();
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["domains"][1]["addresses"][0]["bip353"], false);
    assert!(v["domains"][1]["records"].as_array().unwrap().iter().all(|r| r["type"] != "TXT"));
    assert!(t.svc.set_address_kinds(kid_addr, Some(false), Some(false)).await.is_err());
    t.svc.set_address_kinds(kid_addr, None, Some(true)).await.unwrap();

    // Editing name/domain rotates offer; a taken name leaves the old address intact.
    let old = store::address(&t.svc.pool, kid_addr).await.unwrap().unwrap();
    assert!(matches!(
        t.svc.rename_address(kid_addr, a, "sats").await,
        Err(DomainError::Conflict(_))
    ));
    assert_eq!(
        store::address(&t.svc.pool, kid_addr).await.unwrap().unwrap().offer_id,
        old.offer_id
    );
    t.svc.rename_address(kid_addr, a, "child").await.unwrap();
    let renamed = store::address(&t.svc.pool, kid_addr).await.unwrap().unwrap();
    assert_eq!(renamed.domain_id, a);
    assert_eq!(renamed.username, "child");
    assert_ne!(renamed.offer_id, old.offer_id);
    let offers = t.wallet.offers(None).await.unwrap();
    assert_eq!(
        offers.iter().find(|o| Some(&o.offer_id) == old.offer_id.as_ref()).unwrap().state,
        "disabled"
    );
    assert_eq!(
        offers
            .iter()
            .find(|o| Some(&o.offer_id) == renamed.offer_id.as_ref())
            .unwrap()
            .description
            .as_deref(),
        Some("₿child@a.example.com")
    );
    t.svc.reconcile().await;
    let view = t.svc.view().await.unwrap();
    assert!(view["domains"][0]["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["name"] == "child.user._bitcoin-payment.a.example.com."));

    // Closing the account removes its address.
    t.wallet.close_account(kid, false).await.unwrap();
    t.svc.reconcile().await;
    assert!(store::addresses(&t.svc.pool, Some(b)).await.unwrap().is_empty());
    // Removing a domain removes its addresses and disables their offers.
    t.svc.remove_domain(a).await.unwrap();
    assert!(store::addresses(&t.svc.pool, None).await.unwrap().is_empty());
    let o = t.wallet.offers(None).await.unwrap();
    let o = o.iter().find(|o| Some(&o.offer_id) == main.offer_id.as_ref()).unwrap();
    assert_eq!(o.state, "disabled");
}

#[tokio::test]
async fn lnurl_callbacks_bound_unpaid_invoices_and_prune_only_old_expired_rows() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let domain = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let address = t.svc.add_address(domain, "sats", None).await.unwrap();
    let query = std::collections::HashMap::from([("amount".to_string(), "1000".to_string())]);

    for _ in 0..32 {
        t.svc.lnurl_callback("pay.example.com", "sats", &query).await.unwrap();
    }
    let full = t.svc.lnurl_callback("pay.example.com", "sats", &query).await.unwrap_err();
    assert_eq!(full.status, 429);
    let pending: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE ln_address_id = $1 AND state = 'PENDING'",
    )
    .bind(address.id)
    .fetch_one(&t.svc.pool)
    .await
    .unwrap();
    assert_eq!(pending, 32);

    // Simulate reconciled expiry beyond pruning grace. Settled history survives; old unpaid
    // rows are removed before one replacement invoice is admitted.
    let settled_id: i64 =
        sqlx::query_scalar("SELECT MIN(id) FROM transactions WHERE ln_address_id = $1")
            .bind(address.id)
            .fetch_one(&t.svc.pool)
            .await
            .unwrap();
    sqlx::query(
        "UPDATE transactions SET state = CASE WHEN id = $1 THEN 'SETTLED' ELSE 'EXPIRED' END, \
         expires_at = 1, updated_at = 1 WHERE ln_address_id = $2",
    )
    .bind(settled_id)
    .bind(address.id)
    .execute(&t.svc.pool)
    .await
    .unwrap();
    t.svc.lnurl_callback("pay.example.com", "sats", &query).await.unwrap();

    let states: Vec<(String, i64)> = sqlx::query_as(
        "SELECT state, COUNT(*) FROM transactions WHERE ln_address_id = $1 GROUP BY state \
         ORDER BY state",
    )
    .bind(address.id)
    .fetch_all(&t.svc.pool)
    .await
    .unwrap();
    assert_eq!(states, vec![("PENDING".into(), 1), ("SETTLED".into(), 1)]);
}

#[tokio::test]
async fn lnurl_verification_ignores_newer_cross_account_hash_collision() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let domain = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let address = t.svc.add_address(domain, "sats", None).await.unwrap();
    let attacker = account(&t.apps, "lnurl-collision-attacker", None).await;
    let invoice = t
        .wallet
        .create_invoice(crate::wallet::InvoiceRequest {
            ln_address_id: Some(address.id),
            amount_msat: Some(21_000),
            ..Default::default()
        })
        .await
        .unwrap();
    let hash = invoice.payment_hash.clone().unwrap();
    sqlx::query(
        "INSERT INTO transactions (public_id, app_id, direction, payment_type, state, \
         amount_msat, payment_hash, payment_secret, hold, created_at, updated_at) \
         VALUES ('lnurl-colliding-hold', $1, 'incoming', 'bolt11', 'PENDING', 99000, \
         $2, $3, TRUE, 1, 1)",
    )
    .bind(attacker)
    .bind(&hash)
    .bind("ee".repeat(32))
    .execute(&t.svc.pool)
    .await
    .unwrap();
    let payment = t.node.pay_invoice(&hash, 21_000);
    t.wallet.reconcile().await.unwrap();

    let verified = t.svc.lnurl_verify("pay.example.com", "sats", &hash).await.unwrap();

    assert_eq!(verified["settled"], true);
    assert_eq!(verified["pr"], invoice.payment_request.unwrap());
    assert_eq!(verified["preimage"], payment.kind.preimage().unwrap());
    assert_eq!(t.wallet.balance(Some(attacker)).await.unwrap(), 0);
}

#[tokio::test]
async fn the_env_domain_is_fixed() {
    let cfg = DomainConfig {
        env_public_url: Some("https://wallet.example.org".into()),
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let d = t.svc.first_domain().await.unwrap();
    assert!(d.env && d.direct);
    assert!(t.svc.remove_domain(d.id).await.is_err());
    assert!(t.svc.update_domain(d.id, None, None, Some(false)).await.is_err());
    assert!(t.svc.allows_certificate("wallet.example.org").await);
}

/// A record that was already at the provider with the value Allod wants is used, not
/// duplicated, and stays when the domain goes: the owner made it (their website may need it).
#[tokio::test]
async fn removing_a_domain_keeps_the_records_that_were_there_before() {
    let (recs, url) = njalla_mock().await;
    let cfg = DomainConfig { njalla_url: Some(url), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let p = t.svc.add_provider("njalla", None, "good-token").await.unwrap();
    // The gateway is the server the owner's A record already points at.
    let g = t.svc.add_gateway(None, "198.51.100.1", "shared").await.unwrap();
    connect(&t.svc, g).await;
    let a = |recs: &Arc<Mutex<Vec<Value>>>| -> Vec<(u64, String)> {
        recs.lock()
            .unwrap()
            .iter()
            .filter(|r| r["type"] == "A" && r["name"] == "pay")
            .map(|r| (r["id"].as_u64().unwrap(), r["content"].as_str().unwrap().to_string()))
            .collect()
    };
    let d = t.svc.add_domain("pay.example.net", Some(p), Some(g), false).await.unwrap();
    t.svc.reconcile().await;
    assert_eq!(a(&recs), vec![(1, "198.51.100.1".to_string())], "the owner's record is used");
    assert_eq!(t.svc.view().await.unwrap()["domains"][0]["error"], json!(null));

    // Off the gateway: Allod needs no A record any more, and the owner's stays.
    t.svc.update_domain(d, None, Some(None), None).await.unwrap();
    t.svc.reconcile().await;
    assert_eq!(a(&recs), vec![(1, "198.51.100.1".to_string())]);

    // Back on it, then removed: still there.
    t.svc.update_domain(d, None, Some(Some(g)), None).await.unwrap();
    t.svc.reconcile().await;
    t.svc.remove_domain(d).await.unwrap();
    assert_eq!(a(&recs), vec![(1, "198.51.100.1".to_string())]);

    // A record Allod made itself does go with the domain.
    let g2 = t.svc.add_gateway(None, "203.0.113.20", "dedicated").await.unwrap();
    connect(&t.svc, g2).await;
    let d = t.svc.add_domain("pay.example.net", Some(p), Some(g2), false).await.unwrap();
    t.svc.reconcile().await;
    let made = a(&recs);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].1, "203.0.113.20", "Allod's A record replaces the owner's");
    t.svc.remove_domain(d).await.unwrap();
    assert!(a(&recs).is_empty());
}

#[tokio::test]
async fn njalla_keeps_the_records_of_a_domain_behind_a_gateway() {
    let (recs, url) = njalla_mock().await;
    let cfg = DomainConfig { njalla_url: Some(url), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    assert!(t.svc.add_provider("njalla", None, "bad-token").await.is_err(), "token checked");
    assert!(t.svc.add_provider("cloudflare", None, "good-token").await.is_err());
    let p = t.svc.add_provider("njalla", Some("Mine"), "good-token").await.unwrap();
    let g = t.svc.add_gateway(Some("Dublin"), "203.0.113.10", "dedicated").await.unwrap();
    assert!(t.svc.add_gateway(None, "not-an-ip", "dedicated").await.is_err());
    assert!(
        t.svc.add_domain("pay.example.net", Some(p), Some(g), false).await.is_err(),
        "a gateway without a tunnel connection yet cannot be chosen"
    );
    connect(&t.svc, g).await;
    let d = t.svc.add_domain("pay.example.net", Some(p), Some(g), false).await.unwrap();
    t.svc.add_address(d, "sats", None).await.unwrap();
    t.svc.reconcile().await;

    let names = |recs: &Arc<Mutex<Vec<Value>>>| -> Vec<(String, String, String)> {
        let mut v: Vec<_> = recs
            .lock()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["type"].as_str().unwrap().to_string(),
                    r["name"].as_str().unwrap().to_string(),
                    r["content"].as_str().unwrap().chars().take(12).collect(),
                )
            })
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        names(&recs),
        vec![
            ("A".into(), "pay".into(), "203.0.113.10".into()),
            ("MX".into(), "@".into(), "mail.example".into()),
            ("TXT".into(), "sats.user._bitcoin-payment.pay".into(), "bitcoin:?lno".into()),
        ],
        "TXT added, the owner's old A replaced, MX untouched"
    );
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["domains"][0]["error"], json!(null));
    assert_eq!(v["dns_providers"][0]["domains"], json!(["pay.example.net"]));
    assert_eq!(v["gateways"][0]["domains"], json!(["pay.example.net"]));
    let records = v["domains"][0]["records"].as_array().unwrap();
    assert_eq!(records.iter().find(|r| r["type"] == "A").unwrap()["value"], "203.0.113.10");

    // Nothing changed: nothing written again.
    let before = recs.lock().unwrap().clone();
    t.svc.reconcile().await;
    assert_eq!(*recs.lock().unwrap(), before);

    // Moved to a gateway still being bought (no IP yet): the A record stays.
    let pending =
        store::insert_gateway(&t.svc.pool, "LNVPS", "lnvps", None, "dedicated", 9).await.unwrap();
    assert!(
        t.svc.update_domain(d, None, Some(Some(pending)), None).await.is_err(),
        "a gateway being bought cannot be chosen"
    );
    sqlx::query("UPDATE domains SET gateway_id = $1 WHERE id = $2")
        .bind(pending)
        .bind(d)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    t.svc.reconcile().await;
    assert!(
        names(&recs).iter().any(|r| r.0 == "A" && r.2 == "203.0.113.10"),
        "kept until replaced"
    );
    t.svc.update_domain(d, None, Some(Some(g)), None).await.unwrap();
    sqlx::query("DELETE FROM gateways WHERE id = $1")
        .bind(pending)
        .execute(&t.svc.pool)
        .await
        .unwrap();

    // In use: neither the provider nor the gateway can go.
    assert!(matches!(t.svc.remove_provider(p).await, Err(DomainError::Conflict(_))));
    assert!(matches!(t.svc.remove_gateway(g).await, Err(DomainError::Conflict(_))));
    // Not served any more: the A record goes.
    t.svc.update_domain(d, None, Some(None), None).await.unwrap();
    t.svc.reconcile().await;
    assert!(names(&recs).iter().all(|r| r.0 != "A"));
    assert!(!t.svc.allows_certificate("pay.example.net").await);
    // Back to manual: Allod's records are removed from Njalla.
    t.svc.update_domain(d, Some(None), None, None).await.unwrap();
    assert_eq!(names(&recs), vec![("MX".into(), "@".into(), "mail.example".into())]);
    t.svc.remove_provider(p).await.unwrap();
    t.svc.remove_gateway(g).await.unwrap();
}

#[tokio::test]
async fn desec_keeps_the_records_of_a_domain_delegated_to_it() {
    let (sets, url) = desec_mock().await;
    let cfg = DomainConfig { desec_url: Some(url), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    assert!(t.svc.add_provider("desec", None, "bad-token").await.is_err(), "token checked");
    let p = t.svc.add_provider("desec", None, "good-token").await.unwrap();
    let g = t.svc.add_gateway(None, "203.0.113.10", "dedicated").await.unwrap();
    connect(&t.svc, g).await;
    let d = t.svc.add_domain("pay.example.org", Some(p), Some(g), false).await.unwrap();
    t.svc.add_address(d, "sats", None).await.unwrap();
    t.svc.reconcile().await;

    let find = |sub: &str, kind: &str| -> Option<Vec<String>> {
        sets.lock().unwrap().iter().find(|s| s["subname"] == sub && s["type"] == kind).map(|s| {
            s["records"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap().to_string())
                .collect()
        })
    };
    assert_eq!(find("pay", "A"), Some(vec!["203.0.113.10".to_string()]), "the owner's A replaced");
    let txt = find("sats.user._bitcoin-payment.pay", "TXT").expect("BIP-353 record");
    assert_eq!(txt.len(), 1);
    assert!(txt[0].starts_with("\"bitcoin:?lno=lno1"), "quoted: {}", txt[0]);
    assert!(txt[0].split("\" \"").all(|p| p.trim_matches('"').len() <= 255), "255-byte strings");
    assert_eq!(find("", "MX"), Some(vec!["10 mail.example.".to_string()]), "untouched");
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["domains"][0]["error"], json!(null));
    assert_eq!(v["dns_providers"][0]["kind"], "desec");
    assert_eq!(v["dns_providers"][0]["label"], "deSEC");
    assert_eq!(v["domains"][0]["checks"]["provider"], true);
    assert_eq!(v["domains"][0]["ds"][0], "13746 13 2 5802e9a6", "SHA-256 first");

    // Nothing changed: nothing written again.
    let before = sets.lock().unwrap().clone();
    t.svc.reconcile().await;
    assert_eq!(*sets.lock().unwrap(), before);

    // Back to manual: Allod's records are removed, the owner's stay.
    t.svc.update_domain(d, Some(None), None, None).await.unwrap();
    assert_eq!(find("pay", "A"), None);
    assert_eq!(find("sats.user._bitcoin-payment.pay", "TXT"), None);
    assert!(find("", "MX").is_some());
    // A domain outside the account cannot sync.
    let other = t.svc.add_domain("pay.elsewhere.com", Some(p), None, false).await.unwrap();
    t.svc.add_address(other, "sats", None).await.unwrap();
    t.svc.reconcile().await;
    let v = t.svc.view().await.unwrap();
    let e =
        v["domains"].as_array().unwrap().iter().find(|x| x["name"] == "pay.elsewhere.com").unwrap();
    assert!(
        e["error"].as_str().unwrap_or_default().contains("not a domain of this deSEC account"),
        "{e}"
    );
}

#[tokio::test]
async fn allod_makes_its_own_desec_account() {
    let (_sets, url) = desec_mock().await;
    let cfg = DomainConfig { desec_url: Some(url), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    *t.svc.test_mail.lock().unwrap() = Some(Vec::new());
    let c = t.svc.desec_captcha().await.unwrap();
    assert_eq!(c["id"], "cap-1");
    let e = t.svc.desec_signup("cap-1", "WRONG").await.unwrap_err();
    assert!(e.to_string().contains("captcha"), "{e}");
    t.svc.desec_signup("cap-1", "ABCDE").await.unwrap();
    assert!(t.svc.desec_signup("cap-1", "ABCDE").await.is_err(), "one at a time");
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["desec_signup"]["state"], "activating");
    let email = v["desec_signup"]["email"].as_str().unwrap().to_string();
    assert!(email.starts_with("npub1") && email.ends_with("@uid.ovh"));
    // No mail yet: still waiting.
    t.svc.desec_signup_upkeep().await;
    assert!(t.svc.desec_signup_active().await);
    // The activation mail arrives (quoted-printable, as deSEC sends it).
    *t.svc.test_mail.lock().unwrap() = Some(vec![
        "Subject: Activate your account\r\n\r\nhttps://desec.io/api/v1/v/activate-account/code=\r\n12345/\r\n".into(),
    ]);
    t.svc.desec_signup_upkeep().await;
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["desec_signup"]["state"], "done", "{}", v["desec_signup"]);
    assert_eq!(v["dns_providers"][0]["kind"], "desec");
    let p = v["dns_providers"][0]["id"].as_i64().unwrap();
    assert_eq!(v["desec_signup"]["provider_id"], p);
    let creds = t.svc.desec_credentials().await.unwrap();
    assert_eq!(creds["email"], email.as_str());
    assert_eq!(creds["password"].as_str().unwrap().len(), 48);
    // The provider works with the token Allod made.
    let d = t.svc.add_domain("pay.example.org", Some(p), None, false).await.unwrap();
    t.svc.add_address(d, "sats", None).await.unwrap();
    t.svc.reconcile().await;
    assert_eq!(t.svc.view().await.unwrap()["domains"][0]["error"], json!(null));

    // Provider removed: the account stays; a new sign-up logs in for a new token.
    t.svc.remove_domain(d).await.unwrap();
    t.svc.remove_provider(p).await.unwrap();
    assert_eq!(t.svc.view().await.unwrap()["desec_signup"]["state"], "removed");
    t.svc.desec_signup("cap-1", "ABCDE").await.unwrap();
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["desec_signup"]["state"], "done", "reconnected at once");
    assert_eq!(v["dns_providers"][0]["kind"], "desec");
}

#[tokio::test]
async fn allod_makes_its_own_njalla_account() {
    let (_recs, url) = njalla_mock().await;
    let cfg = DomainConfig { njalla_url: Some(url), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    *t.svc.test_mail.lock().unwrap() = Some(Vec::new());
    t.svc.njalla_signup().await.unwrap();
    assert!(t.svc.njalla_signup().await.is_err(), "one at a time");
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["njalla_signup"]["state"], "activating");
    t.svc.njalla_signup_upkeep().await;
    assert!(t.svc.njalla_signup_active().await, "no mail yet");
    // The confirmation mail, quoted-printable, with a password-reset mail beside it.
    *t.svc.test_mail.lock().unwrap() = Some(vec![
        "Subject: Njalla Password reset\r\n\r\nhttps://njal.la/r/notthisone12345\r\n".into(),
        "Subject: Njalla: email confirmation\r\n\r\nhttps://njal.la/a/ImVtYWls:1x=\r\nQ:sig\r\n"
            .into(),
    ]);
    t.svc.njalla_signup_upkeep().await;
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["njalla_signup"]["state"], "done", "{}", v["njalla_signup"]);
    assert_eq!(v["dns_providers"][0]["kind"], "njalla");
    assert_eq!(v["njalla_signup"]["provider_id"], v["dns_providers"][0]["id"]);
    let creds = t.svc.njalla_credentials().await.unwrap();
    assert!(creds["email"].as_str().unwrap().ends_with("@uid.ovh"));
    assert_eq!(creds["password"].as_str().unwrap().len(), 48);

    // Provider removed: the account stays; signing up again logs in for a new token.
    let p = v["dns_providers"][0]["id"].as_i64().unwrap();
    t.svc.remove_provider(p).await.unwrap();
    assert_eq!(t.svc.view().await.unwrap()["njalla_signup"]["state"], "removed");
    t.svc.njalla_signup().await.unwrap();
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["njalla_signup"]["state"], "done", "reconnected at once");
    assert_eq!(v["dns_providers"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_domain_is_bought_at_njalla_once_the_wallet_is_topped_up() {
    let (_recs, url) = njalla_mock().await;
    *NJALLA_ACCOUNT.lock().unwrap() = (0, Vec::new(), 0);
    let cfg = DomainConfig { njalla_url: Some(url), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let p = t.svc.add_provider("njalla", None, "good-token").await.unwrap();
    let g = t.svc.add_gateway(None, "203.0.113.10", "dedicated").await.unwrap();
    assert!(t.svc.njalla_buy(p, "mynode.com", 1, Some(g), false).await.is_err(), "not active yet");
    connect(&t.svc, g).await;

    let found = t.svc.njalla_search(p, "mynode.com").await.unwrap();
    assert_eq!(found["domains"][0]["name"], "mynode.com", "the exact name first");
    assert!(t.svc.njalla_buy(p, "taken.com", 1, None, false).await.is_err());
    assert!(
        t.svc.njalla_buy(p, "pay.mynode.com", 1, None, false).await.is_err(),
        "registered names only"
    );
    assert!(t.svc.njalla_buy(p, "mynode.xyz", 1, None, false).await.is_err(), "not sold");

    // Short of 15 €: a 15 € bitcoin top-up to pay; nothing registered yet.
    let b = t.svc.njalla_buy(p, "mynode.com", 1, Some(g), false).await.unwrap();
    assert_eq!(b.state, "topup");
    let top = b.topup.unwrap();
    assert_eq!((top.amount_eur, top.sats, top.address.as_str()), (15, 25_000, "bc1qtest"));
    assert!(t.svc.njalla_buy(p, "mynode.com", 1, None, false).await.is_err(), "one at a time");
    t.svc.njalla_buy_upkeep().await;
    assert!(NJALLA_ACCOUNT.lock().unwrap().1.is_empty());
    assert!(t.svc.njalla_purchase_active().await);

    // The top-up arrives: registered, DNSSEC on, added to Allod behind the gateway.
    NJALLA_ACCOUNT.lock().unwrap().0 = 15;
    t.svc.njalla_buy_upkeep().await;
    assert_eq!(t.svc.view().await.unwrap()["njalla_purchase"]["state"], "registering");
    t.svc.njalla_buy_upkeep().await;
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["njalla_purchase"]["state"], "done", "{}", v["njalla_purchase"]);
    let d = v["domains"].as_array().unwrap().iter().find(|d| d["name"] == "mynode.com").unwrap();
    assert_eq!(d["dns_provider_id"], p);
    assert_eq!(d["gateway_id"], g);
    assert_eq!(NJALLA_ACCOUNT.lock().unwrap().2, 1, "one top-up");
    // Closing a finished purchase forgets it.
    t.svc.njalla_buy_cancel().await.unwrap();
    assert_eq!(t.svc.view().await.unwrap()["njalla_purchase"], json!(null));
}

#[tokio::test]
async fn an_expiring_gateway_alerts_the_owner_once_per_stage() {
    let t =
        harness(DomainConfig::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {})
            .await;
    let g =
        store::insert_gateway(&t.svc.pool, "Dublin", "lnvps", Some("203.0.113.10"), "dedicated", 9)
            .await
            .unwrap();
    connect(&t.svc, g).await;
    t.svc.add_domain("pay.example.com", None, Some(g), false).await.unwrap();
    let set_exp = |exp: i64| {
        let pool = t.svc.pool.clone();
        async move {
            sqlx::query("UPDATE gateways SET expires_at = $1 WHERE id = $2")
                .bind(exp)
                .bind(g)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    let active = || crate::alerts::active(&t.svc.pool);
    // Far away: nothing.
    set_exp(now() + 30 * 86_400).await;
    t.svc.gateway_alerts(g, "LNVPS", "done", None).await;
    assert!(active().await.unwrap().is_empty());
    // Within a week: one alert, raised once.
    let exp = now() + 5 * 86_400;
    set_exp(exp).await;
    t.svc.gateway_alerts(g, "LNVPS", "done", None).await;
    t.svc.gateway_alerts(g, "LNVPS", "done", None).await;
    let a = active().await.unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].title, "Gateway Dublin expires in 5 days");
    assert!(a[0].body.contains("pay.example.com"), "{}", a[0].body);
    // Two days left: a second one.
    set_exp(now() + 86_400).await;
    t.svc.gateway_alerts(g, "LNVPS", "done", None).await;
    assert!(active().await.unwrap().iter().any(|a| a.title == "Gateway Dublin expires in 1 day"));
    // Renewed: the old alerts go.
    set_exp(now() + 60 * 86_400).await;
    t.svc.gateway_alerts(g, "LNVPS", "done", None).await;
    assert!(active().await.unwrap().is_empty(), "renewal clears them");
    // Ended: an alert, also with automatic renewal on.
    sqlx::query("UPDATE gateways SET auto_renew = TRUE WHERE id = $1")
        .bind(g)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    set_exp(now() - 60).await;
    t.svc
        .gateway_alerts(
            g,
            "LNVPS",
            "renew",
            Some("LNVPS asks 20000 sats, more than the 15000 allowed"),
        )
        .await;
    let a = active().await.unwrap();
    assert!(a.iter().any(|a| a.title == "Gateway Dublin has expired"));
    assert!(a.iter().any(|a| a.title.contains("automatic renewal failed")));
    // Dismissed: gone from the list, not raised again.
    for x in &a {
        assert!(crate::alerts::dismiss(&t.svc.pool, x.id).await.unwrap());
    }
    t.svc.gateway_alerts(g, "LNVPS", "renew", Some("again")).await;
    assert!(active().await.unwrap().is_empty());

    // Removed: its alerts go with it.
    set_exp(now() + 86_400 - 123).await;
    sqlx::query("UPDATE gateways SET auto_renew = FALSE WHERE id = $1")
        .bind(g)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    t.svc.gateway_alerts(g, "LNVPS", "done", None).await;
    assert_eq!(active().await.unwrap().len(), 1);
    let d = store::list_domains(&t.svc.pool).await.unwrap();
    t.svc.remove_domain(d.iter().find(|d| d.gateway_id == Some(g)).unwrap().id).await.unwrap();
    t.svc.remove_gateway(g).await.unwrap();
    assert!(active().await.unwrap().is_empty(), "a removed gateway's alerts go");

    // Left behind by an older version: cleared at the next reconcile.
    crate::alerts::raise(&t.svc.pool, "gateway:999:1:2d", "gateway", "Gateway X expires", "", None)
        .await
        .unwrap();
    crate::alerts::raise(&t.svc.pool, "other:1", "other", "Something else", "", None)
        .await
        .unwrap();
    super::sync::orphan_gateway_alerts(&t.svc.pool, &[]).await;
    let left = active().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].key, "other:1");
}

#[tokio::test]
async fn gateways_get_a_tunnel_and_a_setup_script() {
    let tunnel = tempfile::tempdir().unwrap();
    let cfg = DomainConfig { tunnel_dir: Some(tunnel.path().to_path_buf()), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let g1 = t.svc.add_gateway(None, "203.0.113.10", "dedicated").await.unwrap();
    let g2 = t.svc.add_gateway(Some("Shared"), "198.51.100.4", "shared").await.unwrap();
    assert!(t.svc.add_gateway(None, "198.51.100.4", "weird").await.is_err());
    connect(&t.svc, g2).await;
    t.svc.add_domain("pay.example.com", None, Some(g2), false).await.unwrap();
    t.svc.reconcile().await;

    let conf = std::fs::read_to_string(tunnel.path().join("wg0.conf")).unwrap();
    let (t1, t2) = (t.svc.tunnel(g1).unwrap(), t.svc.tunnel(g2).unwrap());
    assert_ne!((t1.port, &t1.home_ip), (t2.port, &t2.home_ip), "distinct tunnels");
    assert!(conf.contains(&format!("Address = {}/24, {}/24", t1.home_ip, t2.home_ip)), "{conf}");
    assert!(conf.contains(&format!("Endpoint = 203.0.113.10:{}", t1.port)));
    assert!(conf.contains(&format!("AllowedIPs = {}/32", t2.gateway_ip)));
    // The route list of each gateway, by its tunnel id.
    let routes = std::fs::read_to_string(tunnel.path().join("routes").join(&t2.id)).unwrap();
    assert_eq!(routes.trim_end(), "pay.example.com");
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["gateways"][0]["state"], "setup");
    assert_eq!(v["gateways"][0]["label"], "203.0.113.10");

    let script = t.svc.setup_script(g2).await.unwrap();
    assert!(script.contains(&format!("route add \"$d\" {}:443", t2.home_ip)));
    assert!(script.contains(r#"WANT="pay.example.com""#));
    let home_key = t.svc.secrets.read("wireguard_home").unwrap().unwrap();
    let home = gateway::public_key(&home_key).unwrap();
    assert!(script.contains(&format!("PublicKey = {home}")));
    // The gateway's key in the script matches the peer at home.
    let gw_key = t.svc.secrets.read(&format!("gateway_{g2}_wg")).unwrap().unwrap();
    assert!(script.contains(&format!("PrivateKey = {}", gw_key.as_str())));
    let gw_pub = gateway::public_key(&gw_key).unwrap();
    assert!(conf.contains(&format!("PublicKey = {gw_pub}")));

    // A recent handshake makes it active.
    std::fs::write(
        tunnel.path().join("status.json"),
        json!({"peers": [{"public_key": gw_pub, "latest_handshake": now() - 5}]}).to_string(),
    )
    .unwrap();
    t.svc.reconcile().await;
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["gateways"][1]["state"], "active");
    assert_eq!(v["gateways"][0]["state"], "setup");

    t.svc
        .update_gateway(g1, Some("Home relay"), Some("192.0.2.1"), Some("shared"), None, None)
        .await
        .unwrap();
    let g = store::gateway(&t.svc.pool, g1).await.unwrap().unwrap();
    assert_eq!(
        (g.label.as_str(), g.ipv4.as_deref(), g.mode.as_str()),
        ("Home relay", Some("192.0.2.1"), "shared")
    );
    t.svc.remove_gateway(g1).await.unwrap();
    assert!(t.svc.secrets.read(&format!("gateway_{g1}_wg")).unwrap().is_none());
}

#[tokio::test]
async fn lightning_connectivity() {
    use lightning::{Clearnet, Connectivity};
    let (tunnel, handoff, tor) =
        (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let cfg = DomainConfig {
        tunnel_dir: Some(tunnel.path().to_path_buf()),
        handoff_dir: Some(handoff.path().to_path_buf()),
        tor_dir: Some(tor.path().to_path_buf()),
        lightning_host_port: Some(9736),
        ..Default::default()
    };
    let t = harness(cfg, async |db: &Db, _: &SecretStore, _: &Arc<AppService>| {
        // Saved by the earlier release (a gateway only); no such gateway any more.
        db.config_set(lightning::LEGACY_CONFIG_KEY, r#"{"gateway_id":77,"port":9735}"#, false)
            .await
            .unwrap();
    })
    .await;
    {
        // As a volume first created by an image without a group-writable mount point.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tor.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let g1 = t.svc.add_gateway(Some("A"), "203.0.113.10", "dedicated").await.unwrap();
    let g2 = t.svc.add_gateway(Some("B"), "198.51.100.4", "shared").await.unwrap();
    let (t1, t2) = (t.svc.tunnel(g1).unwrap(), t.svc.tunnel(g2).unwrap());
    let routes = tunnel.path().join("routes");
    let announce = handoff.path().join(lightning::ANNOUNCE_FILE);
    let marker = tunnel.path().join(lightning::TUNNEL_FILE);
    let tor_marker = tor.path().join(lightning::TOR_FILE);
    let read =
        |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default().trim().to_string();
    let announced = || -> Value { serde_json::from_str(&read(&announce)).unwrap() };
    let gateway = |id: i64, port: Option<u16>| Connectivity {
        clearnet: Clearnet::Gateway,
        gateway_id: Some(id),
        gateway_port: port,
        ..Default::default()
    };

    // The earlier setting reads as "through that gateway", which is gone: no address.
    t.svc.reconcile().await;
    assert_eq!(t.svc.connectivity().await.unwrap(), Some(gateway(77, Some(9735))));
    assert!(t.db.config_get(lightning::LEGACY_CONFIG_KEY).await.unwrap().is_none(), "saved anew");
    assert_eq!(read(&routes.join(format!("{}.lightning", t1.id))), "");
    assert_eq!(announced(), json!({"addresses": [], "listen": "internal"}));
    assert!(!marker.exists() && !tor_marker.exists());

    // Private: nothing announced, the node listens on loopback only.
    t.svc.set_connectivity(Connectivity::default()).await.unwrap();
    assert_eq!(announced(), json!({"addresses": [], "listen": "loopback"}));

    // Through a gateway, once its tunnel is up.
    assert!(t.svc.set_connectivity(gateway(g1, None)).await.is_err(), "not active yet");
    connect(&t.svc, g1).await;
    connect(&t.svc, g2).await;
    assert!(t.svc.set_connectivity(gateway(g1, Some(443))).await.is_err(), "HTTPS port");
    assert!(t.svc.set_connectivity(gateway(999, None)).await.is_err(), "no such gateway");
    t.svc.set_connectivity(gateway(g1, None)).await.unwrap();
    assert_eq!(read(&routes.join(format!("{}.lightning", t1.id))), "9735");
    assert_eq!(read(&routes.join(format!("{}.lightning", t2.id))), "");
    assert_eq!(read(&marker), "9735");
    assert_eq!(announced(), json!({"addresses": ["203.0.113.10:9735"], "listen": "internal"}));
    let v = t.svc.lightning_view().await.unwrap();
    assert_eq!(
        (v["gateway_id"].as_i64(), v["address"].as_str(), v["clearnet"].as_str()),
        (Some(g1), Some("203.0.113.10:9735"), Some("gateway"))
    );
    assert_eq!(t.svc.view().await.unwrap()["gateways"][0]["lightning_port"], 9735);
    // Its routes survive the cleanup of stale route files.
    t.svc.reconcile().await;
    assert_eq!(read(&routes.join(format!("{}.lightning", t1.id))), "9735");
    // The gateway carries Lightning: it cannot go.
    assert!(t.svc.remove_gateway(g1).await.is_err());

    // Another gateway and port, plus Tor: the first gateway stops; the onion is announced
    // once tor-proxy has published it.
    let mut both = gateway(g2, Some(19735));
    both.tor = true;
    t.svc.set_connectivity(both).await.unwrap();
    assert_eq!(read(&routes.join(format!("{}.lightning", t1.id))), "");
    assert_eq!(read(&routes.join(format!("{}.lightning", t2.id))), "19735");
    assert_eq!(read(&tor_marker), "9735");
    // tor-proxy (group 1000) can write the onion host name back.
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(tor.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o070, 0o070, "{mode:o}");
    }
    assert_eq!(announced()["addresses"], json!(["198.51.100.4:19735"]));
    let onion = "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion";
    std::fs::write(tor.path().join(lightning::ONION_FILE), format!("{onion}\n")).unwrap();
    t.svc.reconcile().await;
    assert_eq!(
        announced(),
        json!({"addresses": ["198.51.100.4:19735", format!("{onion}:9735")], "listen": "internal"})
    );
    assert_eq!(t.svc.lightning_view().await.unwrap()["onion_address"], format!("{onion}:9735"));

    // The host's own address: checked, published, and both listeners open. The gateway
    // is remembered for later.
    let host = |h: &str| Connectivity {
        tor: true,
        clearnet: Clearnet::Host,
        host: Some(h.into()),
        ..Default::default()
    };
    assert!(t.svc.set_connectivity(host("192.168.1.20")).await.is_err(), "local IP");
    t.svc.set_connectivity(host("2001:db8::7")).await.unwrap();
    assert_eq!(
        announced(),
        json!({"addresses": ["[2001:db8::7]:9736", format!("{onion}:9735")], "listen": "all"})
    );
    assert!(!marker.exists());
    assert_eq!(read(&routes.join(format!("{}.lightning", t2.id))), "");
    let c = t.svc.connectivity().await.unwrap().unwrap();
    assert_eq!((c.gateway_id, c.gateway_port), (Some(g2), Some(19735)));

    // Tor only.
    t.svc.set_connectivity(Connectivity { tor: true, ..Default::default() }).await.unwrap();
    assert_eq!(announced(), json!({"addresses": [format!("{onion}:9735")], "listen": "internal"}));
    t.svc.set_connectivity(Connectivity::default()).await.unwrap();
    assert!(!tor_marker.exists());
    assert_eq!(announced(), json!({"addresses": [], "listen": "loopback"}));
    t.svc.remove_gateway(g1).await.unwrap();
}

#[tokio::test]
async fn lightning_connectivity_starts_from_the_stack() {
    use lightning::{Clearnet, Connectivity};
    let handoff = tempfile::tempdir().unwrap();
    let announce = handoff.path().join(lightning::ANNOUNCE_FILE);
    let read =
        || -> Value { serde_json::from_str(&std::fs::read_to_string(&announce).unwrap()).unwrap() };

    // Nothing announced so far: private.
    let cfg =
        DomainConfig { handoff_dir: Some(handoff.path().to_path_buf()), ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    assert_eq!(t.svc.lightning_view().await.unwrap()["clearnet"], "none");
    assert_eq!(t.svc.connectivity().await.unwrap(), Some(Connectivity::default()));
    t.svc.reconcile().await;
    assert_eq!(read(), json!({"addresses": [], "listen": "loopback"}));

    // A port forward announced through ALLOD_ANNOUNCE_ADDRESSES: the home IP, with Tor for
    // the onion next to it.
    let tor = tempfile::tempdir().unwrap();
    let cfg = DomainConfig {
        tor_dir: Some(tor.path().to_path_buf()),
        env_announce: vec![
            "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion:9735".into(),
            "203.0.113.7:9735".into(),
        ],
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    assert_eq!(
        t.svc.ensure_connectivity().await.unwrap(),
        Connectivity {
            tor: true,
            clearnet: Clearnet::Host,
            host: Some("203.0.113.7".into()),
            host_port: Some(9735),
            ..Default::default()
        }
    );
}

/// What the mock LNVPS saw.
#[derive(Default)]
struct LnvpsMock {
    signed: usize,
    unsigned_private: usize,
    vms: usize,
    invoices: usize,
    payment_checks: usize,
    /// The server's IPv4 (empty: the loopback).
    ipv4: String,
}

async fn lnvps_mock() -> (Arc<Mutex<LnvpsMock>>, String) {
    use axum::extract::{Path, State};
    use axum::routing::get;
    type S = Arc<Mutex<LnvpsMock>>;
    let m: S = Arc::default();
    fn auth(m: &S, h: &HeaderMap) -> bool {
        let ok = h
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Nostr "));
        let mut m = m.lock().unwrap();
        if ok {
            m.signed += 1
        } else {
            m.unsigned_private += 1
        }
        ok
    }
    let app = Router::new()
        .route(
            "/api/v1/vm/templates",
            get(|| async {
                Json(json!({"data": {
                    "templates": [{"id": 16, "cost_plan": {"interval_type": "year", "currency": "EUR",
                        "amount": 15000, "other_price": [{"currency": "BTC", "amount": 220_000_000}]},
                        "region": {"name": "Dublin"}}],
                    "custom_template": [{"id": 7, "interval_type": "month", "min_cpu": 1,
                        "min_memory": 1073741824u64, "region": {"name": "Dublin", "company_id": 1},
                        "disks": [{"min_disk": 10737418240u64, "disk_type": "ssd", "disk_interface": "pcie"}]}],
                }}))
            }),
        )
        .route(
            "/api/v1/vm/custom-template/price",
            post(|Json(b): Json<Value>| async move {
                assert_eq!(b["pricing_id"], 7);
                assert_eq!(b["cpu"], 1);
                Json(json!({"data": {"currency": "EUR", "amount": 500, "interval_type": "month",
                    "other_price": [{"currency": "BTC", "amount": 7_348_000}]}}))
            }),
        )
        .route(
            "/api/v1/image",
            get(|| async {
                Json(json!({"data": [
                    {"id": 1, "distribution": "ubuntu", "version": "24.04", "default_username": "ubuntu"},
                    {"id": 15, "distribution": "ubuntu", "version": "26.04", "default_username": "ubuntu"},
                ]}))
            }),
        )
        .route(
            "/api/v1/account",
            get(|State(m): State<S>, h: HeaderMap| async move {
                assert!(auth(&m, &h));
                Json(json!({"data": {"email_verified": true, "contact_nip17": false,
                    "tax": [{"company_id": 1, "rate": 23.0, "country_code": "IRL"}]}}))
            }),
        )
        .route(
            "/api/v1/payment/methods",
            get(|| async { Json(json!({"data": [{"name": "lightning", "currencies": ["BTC"]}]})) }),
        )
        .route(
            "/api/v1/ssh-key",
            post(|State(m): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
                assert!(auth(&m, &h));
                assert!(b["key_data"].as_str().unwrap().starts_with("ssh-ed25519 "));
                Json(json!({"data": {"id": 5, "name": "allod"}}))
            }),
        )
        .route(
            "/api/v1/vm/custom-template",
            post(|State(m): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
                assert!(auth(&m, &h));
                assert_eq!((b["image_id"].as_u64(), b["ssh_key_id"].as_u64()), (Some(15), Some(5)));
                m.lock().unwrap().vms += 1;
                Json(json!({"data": {"id": 42}}))
            }),
        )
        .route(
            "/api/v1/vm/42/renew",
            get(|State(m): State<S>, h: HeaderMap| async move {
                assert!(auth(&m, &h));
                let n = {
                    let mut m = m.lock().unwrap();
                    m.invoices += 1;
                    m.invoices
                };
                // 23 % VAT on top of the price.
                // Rounded up to a whole sat, as LNVPS does.
                let inv = allod_ln::mock::MockBackend::make_invoice(Some(9_039_000), &format!("{n:064x}"));
                Json(json!({"data": {"id": format!("p{n}"), "amount": 7_348_000, "tax": 1_690_040,
                    "processing_fee": 0, "currency": "BTC",
                    "time": 2_592_000, "data": {"lightning": inv}}}))
            }),
        )
        .route(
            "/api/v1/payment/{id}",
            get(|State(m): State<S>, h: HeaderMap, Path(_id): Path<String>| async move {
                assert!(auth(&m, &h));
                let mut m = m.lock().unwrap();
                m.payment_checks += 1;
                // Recorded on the second look (after Allod paid).
                Json(json!({"data": {"is_paid": m.payment_checks >= 2}}))
            }),
        )
        .route(
            "/api/v1/vm/42",
            get(|State(m): State<S>, h: HeaderMap| async move {
                assert!(auth(&m, &h));
                let ip = Some(m.lock().unwrap().ipv4.clone()).filter(|ip| !ip.is_empty());
                let ip = ip.unwrap_or_else(|| "127.0.0.1".into());
                Json(json!({"data": {"id": 42, "status": {"state": "running"},
                    "expires": "2030-01-01T00:00:00Z", "image": {"default_username": "ubuntu"},
                    "ip_assignments": [{"ip": format!("{ip}/24")}, {"ip": "::1/128"}]}}))
            }),
        )
        .with_state(m.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (m, format!("http://{addr}"))
}

#[tokio::test]
async fn an_lnvps_gateway_is_bought_paid_once_and_set_up() {
    let (m, url) = lnvps_mock().await;
    let tunnel = tempfile::tempdir().unwrap();
    let cfg = DomainConfig {
        lnvps_url: Some(url),
        tunnel_dir: Some(tunnel.path().to_path_buf()),
        // The mock VM's addresses are loopbacks: admit them as the regtest flag does.
        lnurl_http: true,
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.reconcile().await.unwrap();
    // €10 is 11,111 sats at 90,000 EUR/BTC.
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("EUR".to_string(), 90_000.0)].into()).await;
    t.svc.set_fiat(fiat);
    let q = t.svc.lnvps_quote().await.unwrap();
    assert_eq!(q["price_sats"], 7_348);
    assert_eq!(q["total_sats"], 9_039, "with 23 % VAT");
    assert_eq!(q["total_fiat"], json!({"amount": 615, "currency": "EUR"}));
    assert_eq!(q["plan"]["kind"], "custom");
    assert_eq!(q["plan"]["image"], "ubuntu 26.04");

    // Over the cap: nothing is ordered.
    let e = t.svc.lnvps_buy(None, 8_000, true, Some(8_000), None).await.unwrap_err();
    assert!(e.to_string().contains("9039 sats"), "{e}");
    let five = Some(lnvps::FiatCap { currency: "EUR".into(), amount: 5.0 });
    assert!(t.svc.lnvps_buy(None, 0, true, None, five).await.is_err(), "€5 < €6.15");
    assert_eq!(m.lock().unwrap().vms, 0);

    let before = t.wallet.balance(None).await.unwrap();
    let ten = Some(lnvps::FiatCap { currency: "EUR".into(), amount: 10.0 });
    let g = t.svc.lnvps_buy(Some("Dublin"), 0, true, None, ten).await.unwrap();
    let state = |t: &T| {
        let pool = t.svc.pool.clone();
        async move { store::gateway(&pool, g).await.unwrap().unwrap() }
    };
    assert_eq!(state(&t).await.state, "ordering");
    // Order, then record the invoice, then pay it, then see LNVPS has it.
    for _ in 0..8 {
        t.svc.rented_upkeep().await;
        let row = state(&t).await;
        if row.ipv4.is_some() && row.error.is_some() {
            break;
        }
    }
    let row = state(&t).await;
    {
        let lm = m.lock().unwrap();
        assert_eq!(lm.vms, 1, "ordered once");
        assert_eq!(lm.invoices, 1, "one invoice");
        assert_eq!(lm.unsigned_private, 0, "every private call is NIP-98 signed");
    }
    let spent = before - t.wallet.balance(None).await.unwrap();
    assert!((9_039_000..=9_200_000).contains(&spent), "paid once, VAT included: {spent}");
    assert_eq!(row.provider_ref.as_deref(), Some("42"));
    assert_eq!(row.ipv4.as_deref(), Some("127.0.0.1"));
    assert_eq!(row.ipv6.as_deref(), Some("::1"));
    assert!(row.expires_at.unwrap() > now());
    // The setup step tried SSH (nothing to log in to here) and keeps the error.
    let progress: Value = serde_json::from_str(row.provider_data.as_deref().unwrap()).unwrap();
    assert_eq!(progress["step"], "setup", "{row:?}");
    assert!(row.error.as_deref().unwrap().contains("SSH"), "{row:?}");
    // Its key pair exists; the gateway is a peer of the home tunnel.
    assert!(t.svc.secrets.read("gateway_ssh").unwrap().is_some());
    t.svc.reconcile().await;
    let conf = std::fs::read_to_string(tunnel.path().join("wg0.conf")).unwrap();
    let port = t.svc.tunnel(g).unwrap().port;
    assert!(conf.contains(&format!("Endpoint = 127.0.0.1:{port}")), "{conf}");
    // More passes do not pay again.
    t.svc.rented_upkeep().await;
    assert_eq!(m.lock().unwrap().invoices, 1);
    assert_eq!(before - t.wallet.balance(None).await.unwrap(), spent);
}

/// A provider that names a private address gets no SSH session (the setup script carries
/// the tunnel's key); the purchase goes on once it names a public one.
#[tokio::test]
async fn a_gateway_waits_until_the_provider_names_a_public_ipv4() {
    let (m, url) = lnvps_mock().await;
    m.lock().unwrap().ipv4 = "10.0.0.5".into();
    let t = harness(
        DomainConfig { lnvps_url: Some(url), ..Default::default() },
        async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
    )
    .await;
    t.wallet.reconcile().await.unwrap();
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("EUR".to_string(), 90_000.0)].into()).await;
    t.svc.set_fiat(fiat);
    let cap = Some(lnvps::FiatCap { currency: "EUR".into(), amount: 10.0 });
    let g = t.svc.lnvps_buy(None, 0, true, None, cap).await.unwrap();
    let load = async || {
        let row = store::gateway(&t.svc.pool, g).await.unwrap().unwrap();
        let p: Value = serde_json::from_str(row.provider_data.as_deref().unwrap()).unwrap();
        (row, p)
    };
    for _ in 0..8 {
        t.svc.rented_upkeep().await;
        if load().await.0.error.is_some() {
            break;
        }
    }
    let (row, mut p) = load().await;
    assert_eq!(p["step"], "provision", "{row:?}");
    assert_eq!(row.ipv4, None);
    assert!(row.error.as_deref().unwrap().contains("no public IPv4"), "{row:?}");

    // One pass only: the next would log in to that address.
    m.lock().unwrap().ipv4 = "64.23.159.177".into();
    p["next_try_at"] = json!(0);
    sqlx::query("UPDATE gateways SET provider_data = $1 WHERE id = $2")
        .bind(p.to_string())
        .bind(g)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    t.svc.rented_upkeep().await;
    let (row, p) = load().await;
    assert_eq!(p["step"], "setup", "{row:?}");
    assert_eq!(row.ipv4.as_deref(), Some("64.23.159.177"));
    assert_eq!(row.error, None);
    assert_eq!(m.lock().unwrap().invoices, 1);
}

#[tokio::test]
async fn lnvps_keeps_invoice_when_wallet_fails_after_submission() {
    use allod_ln::mock::{BalanceGate, SendBehaviour};
    use allod_ln::LightningBackend;

    let (m, url) = lnvps_mock().await;
    let t = harness(
        DomainConfig { lnvps_url: Some(url), ..Default::default() },
        async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
    )
    .await;
    t.wallet.reconcile().await.unwrap();
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("EUR".to_string(), 90_000.0)].into()).await;
    t.svc.set_fiat(fiat);
    let cap = Some(lnvps::FiatCap { currency: "EUR".into(), amount: 10.0 });
    let gateway = t.svc.lnvps_buy(None, 0, true, None, cap).await.unwrap();

    // First pass orders VM; second records invoice without paying it.
    t.svc.rented_upkeep().await;
    t.svc.rented_upkeep().await;
    let before = store::gateway(&t.svc.pool, gateway).await.unwrap().unwrap();
    let before: Value = serde_json::from_str(before.provider_data.as_deref().unwrap()).unwrap();
    let payment_before = before["payment"].clone();
    assert!(!payment_before.is_null());
    assert_eq!(m.lock().unwrap().invoices, 1);

    // Break only wallet persistence after reserve and backend submission. Old behavior
    // discarded payment identity here, allowing next pass to order another invoice.
    *t.node.send.lock().unwrap() = SendBehaviour::SubmitThenTimeout;
    let gate = Arc::new(BalanceGate::default());
    *t.node.bolt11_send_gate.lock().unwrap() = Some(gate.clone());
    let service = t.svc.clone();
    let upkeep = tokio::spawn(async move { service.rented_upkeep().await });
    gate.entered.notified().await;
    sqlx::query("ALTER TABLE transactions RENAME TO transactions_unavailable")
        .execute(&t.svc.pool)
        .await
        .unwrap();
    gate.release.notify_one();
    upkeep.await.unwrap();
    sqlx::query("ALTER TABLE transactions_unavailable RENAME TO transactions")
        .execute(&t.svc.pool)
        .await
        .unwrap();

    let after = store::gateway(&t.svc.pool, gateway).await.unwrap().unwrap();
    let progress: Value = serde_json::from_str(after.provider_data.as_deref().unwrap()).unwrap();
    assert_eq!(progress["payment"], payment_before, "exact invoice identity must survive");
    assert!(after.error.is_some());
    assert_eq!(m.lock().unwrap().invoices, 1);
    let hash = progress["payment"]["invoice"].as_str().unwrap().rsplit_once('h').unwrap().1;
    assert!(t.node.payment(hash).await.unwrap().is_some(), "backend accepted payment");
}

/// A prism address forwards its percentages and keeps the rest; a destination that cannot
/// be paid keeps its amount visible, is retried later, and is never paid twice.
#[tokio::test]
async fn prism_splits_forward_their_share() {
    use crate::wallet::bip353::Bip353Resolver;
    use allod_ln::mock::MockBackend;
    use std::collections::HashMap;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    // Both splits resolve through BIP-353: a 40 sat invoice, and one that will be gone by
    // the time it is paid (the owner removes the record in between).
    let invoice = MockBackend::make_invoice(Some(40_000), &"11".repeat(32));
    let gone = MockBackend::make_invoice(Some(25_000), &"33".repeat(32));
    let working = Bip353Resolver::Fixed(Arc::new(HashMap::from([(
        "split@example.com".to_string(),
        vec![format!("bitcoin:?lightning={invoice}")],
    )])));
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::from([
        ("split@example.com".to_string(), vec![format!("bitcoin:?lightning={invoice}")]),
        ("missing@example.com".to_string(), vec![format!("bitcoin:?lightning={gone}")]),
    ]))));

    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    let splits = t
        .svc
        .set_prism_splits(
            a.id,
            &[
                ("₿split@example.com".to_string(), 4_000),
                ("₿missing@example.com".to_string(), 2_500),
            ],
        )
        .await
        .unwrap();
    assert_eq!(splits.len(), 2);
    assert_eq!(splits[0].kind, "bip353");
    assert_eq!(splits.iter().map(|s| s.percent_bps).sum::<i64>(), 6_500);

    // Wallet startup reconciles mock node funds asynchronously.
    let mut main_before = t.wallet.balance(None).await.unwrap();
    for _ in 0..200 {
        if main_before > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        main_before = t.wallet.balance(None).await.unwrap();
    }
    assert!(main_before > 0);
    // A 100 sat payment through the address's LNURL callback.
    let q = HashMap::from([("amount".to_string(), "100000".to_string())]);
    let callback = t.svc.lnurl_callback("pay.example.com", "sats", &q).await.unwrap();
    let pr = callback["pr"].as_str().unwrap().to_string();
    let incoming = t.wallet.incoming_by_invoice(&pr).await.unwrap().unwrap();
    assert_eq!(incoming.ln_address_id, Some(a.id));
    assert!(
        incoming.metadata.as_deref().unwrap().contains(&format!("\"ln_address_id\":{}", a.id)),
        "{:?}",
        incoming.metadata
    );
    t.node.pay_invoice(incoming.payment_hash.as_deref().unwrap(), 100_000);
    let mut settled = incoming;
    for _ in 0..200 {
        settled = t.wallet.transaction(&settled.public_id).await.unwrap();
        if settled.state == "SETTLED" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(settled.state, "SETTLED");

    // Splitting and paying happen outside the wallet's own event loop.
    assert!(t.svc.prism_payment(&t.wallet, &settled.public_id).await);
    // The second record is gone now: that payout fails and stays visible for a retry.
    t.wallet.set_bip353_resolver(working);
    t.svc.prism_sweep(&t.wallet).await;

    let per_split = t.svc.prism_split_stats(a.id).await.unwrap();
    assert_eq!(per_split["₿split@example.com"].forwarded_msat, 40_000);
    assert_eq!(per_split["₿missing@example.com"].failed_msat, 25_000);
    assert_eq!(per_split["₿missing@example.com"].failed_count, 1);
    assert!(
        per_split["₿missing@example.com"].last_error.as_deref().unwrap().contains("BIP-353"),
        "{:?}",
        per_split["₿missing@example.com"].last_error
    );
    let totals = t.svc.prism_stats(a.id).await.unwrap();
    assert_eq!((totals.forwarded_msat, totals.failed_msat), (40_000, 25_000));
    assert_eq!(totals.payments, 1);
    // The menus can warn about it without loading every domain and address.
    let failures = t.svc.prism_failures().await.unwrap();
    assert_eq!(failures["failed_count"], 1);
    assert_eq!(failures["failed_msat"], 25_000);
    assert_eq!(failures["addresses"][0]["address"], "sats@pay.example.com");
    assert_eq!(failures["addresses"][0]["failed_count"], 1);
    // The remainder stays in Main, minus the forwarded split and its routing fee.
    let fee: i64 = {
        use sqlx::Row;
        sqlx::query("SELECT fee_msat FROM prism_payouts WHERE state = 'PAID'")
            .fetch_one(&t.svc.pool)
            .await
            .unwrap()
            .try_get(0)
            .unwrap()
    };
    assert!(fee >= 0);
    assert_eq!(t.wallet.balance(None).await.unwrap(), main_before + 100_000 - 40_000 - fee);

    // Payout stores the outgoing transaction id before submission.
    let outgoing =
        t.wallet.transaction_by_id(t.svc.payout_out_tx(1).await.unwrap().unwrap()).await.unwrap();
    assert_eq!(outgoing.amount_msat, 40_000);

    // The owner sees it in the domains view.
    let v = t.svc.view().await.unwrap();
    let prism = &v["domains"][0]["addresses"][0]["prism"];
    assert_eq!(prism["split_bps"], 6_500);
    assert_eq!(prism["stats"]["failed_msat"], 25_000);
    assert_eq!(prism["splits"][0]["percent_bps"], 4_000);

    // Every payout is readable, newest first, with the split's note for context.
    sqlx::query("UPDATE prism_splits SET note = 'Alice''s node' WHERE destination = $1")
        .bind("₿split@example.com")
        .execute(&t.svc.pool)
        .await
        .unwrap();
    let history = t.svc.prism_payout_history(a.id, None, 20).await.unwrap();
    assert_eq!(history["payouts"].as_array().unwrap().len(), 2);
    assert_eq!(history["payouts"][1]["state"], "PAID");
    assert_eq!(history["payouts"][1]["amount_msat"], 40_000);
    assert_eq!(history["payouts"][1]["note"], "Alice's node");
    assert_eq!(history["payouts"][0]["state"], "FAILED");
    assert_eq!(history["payouts"][0]["destination"], "₿missing@example.com");
    assert!(history["payouts"][0]["last_error"].as_str().unwrap().contains("BIP-353"));
    assert_eq!(history["next_before_id"], serde_json::json!(null));

    // One at a time, with the oldest id as the cursor for the next page.
    let page = t.svc.prism_payout_history(a.id, None, 1).await.unwrap();
    assert_eq!(page["payouts"].as_array().unwrap().len(), 1);
    let before = page["next_before_id"].as_i64().unwrap();
    let page = t.svc.prism_payout_history(a.id, Some(before), 1).await.unwrap();
    assert_eq!(page["payouts"][0]["state"], "PAID");
    assert_eq!(page["next_before_id"], serde_json::json!(null));

    // "Retry now": the same payout is attempted again, not a second one.
    assert_eq!(t.svc.prism_retry(a.id).await.unwrap(), 1);
    t.svc.prism_sweep(&t.wallet).await;
    let per_split = t.svc.prism_split_stats(a.id).await.unwrap();
    assert_eq!(per_split["₿missing@example.com"].failed_msat, 25_000);
    let totals = t.svc.prism_stats(a.id).await.unwrap();
    assert_eq!((totals.failed_count, totals.payments), (1, 1));

    // A destination that is not a target is refused, and so is more than 100%.
    assert!(t.svc.set_prism_splits(a.id, &[("not a target".to_string(), 1_000)]).await.is_err());
    assert!(t
        .svc
        .set_prism_splits(
            a.id,
            &[("₿split@example.com".to_string(), 6_000), ("₿other@example.com".to_string(), 5_000)],
        )
        .await
        .is_err());
    // Clearing them stops forwarding. A removed split is never paid behind the owner's back:
    // what never went out is canceled, while the paid payout stays as history.
    assert!(t.svc.set_prism_splits(a.id, &[]).await.unwrap().is_empty());
    let totals = t.svc.prism_stats(a.id).await.unwrap();
    assert_eq!((totals.forwarded_msat, totals.failed_msat), (40_000, 0));
    assert_eq!(t.svc.prism_retry(a.id).await.unwrap(), 0);
    let states: Vec<String> = {
        use sqlx::Row;
        sqlx::query("SELECT state FROM prism_payouts ORDER BY id")
            .fetch_all(&t.svc.pool)
            .await
            .unwrap()
            .iter()
            .map(|r| r.try_get("state").unwrap())
            .collect()
    };
    assert_eq!(states, ["PAID", "CANCELED"]);
}

/// `(user, comment)` of every invoice asked for.
type LnurlCalls = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// LNURL-pay services on one port, by user name: each takes whole sats only; `short` takes
/// comments of 50 characters, `closed` none, `picky` says it takes them and then fails, and
/// the others take 255.
async fn lnurl_services() -> (u16, LnurlCalls) {
    use allod_ln::mock::MockBackend;
    use axum::extract::{Path, Query};
    use std::collections::HashMap;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let calls: LnurlCalls = Default::default();
    let seen = calls.clone();
    let pay = move |Path(user): Path<String>| async move {
        let comment_allowed = match user.as_str() {
            "short" => 50,
            "closed" => 0,
            _ => 255,
        };
        Json(json!({
            "tag": "payRequest",
            "callback": format!("http://127.0.0.1:{port}/cb/{user}"),
            "minSendable": 1_000,
            "maxSendable": 100_000_000,
            "metadata": "[]",
            "commentAllowed": comment_allowed,
        }))
    };
    let callback = move |Path(user): Path<String>, Query(q): Query<HashMap<String, String>>| {
        let seen = seen.clone();
        async move {
            let amount: u64 = q["amount"].parse().unwrap();
            let comment = q.get("comment").cloned();
            let mut seen = seen.lock().unwrap();
            seen.push((user.clone(), comment.clone()));
            if amount % 1_000 != 0 {
                return Json(json!({
                    "status": "ERROR",
                    "reason": "the amount must be a whole number of satoshis",
                }));
            }
            if user == "picky" && comment.is_some() {
                return Json(json!({"status": "ERROR", "reason": "comment too long"}));
            }
            let hash = format!("{:064x}", 0xabc000 + seen.len());
            Json(json!({"pr": MockBackend::make_invoice(Some(amount), &hash)}))
        }
    };
    let app = Router::new()
        .route("/.well-known/lnurlp/{user}", axum::routing::get(pay))
        .route("/cb/{user}", axum::routing::get(callback));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (port, calls)
}

/// Wallet startup reconciles mock node funds asynchronously.
async fn wait_for_funds(wallet: &Wallet) {
    for _ in 0..200 {
        if wallet.balance(None).await.unwrap() > 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the mock node's funds never showed up");
}

/// LNURL services that only take whole sats ("the amount must be a whole number of
/// satoshis"): a share is rounded down to one, and so is a payout recorded with a fraction
/// by an older version when it is retried.
#[tokio::test]
async fn prism_payouts_are_whole_sats() {
    use crate::wallet::bip353::Bip353Resolver;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    t.wallet.allow_http_lnurl();
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Default::default()));
    let (port, _) = lnurl_services().await;
    wait_for_funds(&t.wallet).await;

    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    let destination = format!("someone@127.0.0.1:{port}");
    t.svc.set_prism_splits(a.id, &[(destination.clone(), 1_000)]).await.unwrap();

    // 10% of 21 sats is 2.1 sats.
    t.svc.split_payment(a.id, 700, 21_000, now()).await.unwrap();
    // An older version recorded 3.4 sats and gave up on it.
    sqlx::query(
        "INSERT INTO prism_payouts (address_id, incoming_tx_id, destination, kind, \
         amount_msat, percent_bps, state, attempts, created_at, updated_at) \
         VALUES ($1, 701, $2, 'lnurl', 3_400, 1_000, 'FAILED', 8, $3, $3)",
    )
    .bind(a.id)
    .bind(&destination)
    .bind(now())
    .execute(&t.svc.pool)
    .await
    .unwrap();
    assert_eq!(t.svc.prism_retry(a.id).await.unwrap(), 1);
    t.svc.prism_sweep(&t.wallet).await;

    let payouts: Vec<(String, i64, Option<String>)> =
        sqlx::query_as("SELECT state, amount_msat, last_error FROM prism_payouts ORDER BY id")
            .fetch_all(&t.svc.pool)
            .await
            .unwrap();
    assert_eq!(payouts, [("PAID".into(), 2_000, None), ("PAID".into(), 3_000, None)]);
}

/// The recipient of a split is told which address it comes from, and what the payer wrote
/// only where the owner passes it on. A note that does not fit never stops the payout.
#[tokio::test]
async fn prism_recipients_are_told_where_a_split_comes_from() {
    use crate::domains::prism::SplitInput;
    use crate::wallet::bip353::Bip353Resolver;
    use allod_ln::mock::MockBackend;
    use std::collections::HashMap;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    t.wallet.allow_http_lnurl();
    let invoice = MockBackend::make_invoice(Some(10_000), &"77".repeat(32));
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::from([
        ("offer@example.com".to_string(), vec!["bitcoin:?lno=lno1mocksplit".to_string()]),
        ("invoice@example.com".to_string(), vec![format!("bitcoin:?lightning={invoice}")]),
    ]))));
    let (port, calls) = lnurl_services().await;
    wait_for_funds(&t.wallet).await;

    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    let split = |destination: String, include_message: Option<bool>| SplitInput {
        destination,
        percent_bps: 1_000,
        include_message,
        ..Default::default()
    };
    let lnurl = |user: &str| format!("{user}@127.0.0.1:{port}");
    let splits = t
        .svc
        .set_prism_splits_inputs(
            a.id,
            &[
                split(lnurl("open"), Some(true)),
                split(lnurl("quiet"), None),
                split(lnurl("short"), Some(true)),
                split(lnurl("closed"), Some(true)),
                split(lnurl("picky"), Some(true)),
                split("₿offer@example.com".into(), Some(true)),
                split("₿invoice@example.com".into(), Some(true)),
            ],
        )
        .await
        .unwrap();
    assert!(splits[0].include_message);
    assert!(!splits[1].include_message, "payers' messages stay here unless the owner says so");

    let q = HashMap::from([
        ("amount".to_string(), "100000".to_string()),
        ("comment".to_string(), "Great episode, loved it!".to_string()),
        ("payerdata".to_string(), r#"{"name":"Satoshi","email":"s@x.org"}"#.to_string()),
    ]);
    let callback = t.svc.lnurl_callback("pay.example.com", "sats", &q).await.unwrap();
    let incoming =
        t.wallet.incoming_by_invoice(callback["pr"].as_str().unwrap()).await.unwrap().unwrap();
    t.node.pay_invoice(incoming.payment_hash.as_deref().unwrap(), 100_000);
    for _ in 0..200 {
        if t.wallet.transaction(&incoming.public_id).await.unwrap().state == "SETTLED" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(t.svc.prism_payment(&t.wallet, &incoming.public_id).await);
    t.svc.prism_sweep(&t.wallet).await;

    let payouts: Vec<(String, String, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT destination, state, out_tx_id, last_error FROM prism_payouts ORDER BY id",
    )
    .fetch_all(&t.svc.pool)
    .await
    .unwrap();
    assert_eq!(payouts.len(), 7);
    assert!(payouts.iter().all(|p| p.1 == "PAID"), "{payouts:?}");

    let full = "Split from sats@pay.example.com: \"Great episode, loved it!\"";
    let calls = calls.lock().unwrap().clone();
    let calls: Vec<(&str, Option<&str>)> =
        calls.iter().map(|(u, c)| (u.as_str(), c.as_deref())).collect();
    assert_eq!(
        calls,
        [
            ("open", Some(full)),
            ("quiet", Some("Split from sats@pay.example.com")),
            ("short", Some("Split from sats@pay.example.com: \"Great episode,…\"")),
            ("closed", None),
            ("picky", Some(full)),
            ("picky", None),
        ]
    );
    // What was sent is kept on the outgoing payment, so Activity shows it.
    let sent = |i: usize| t.wallet.transaction_by_id(payouts[i].2.unwrap());
    assert_eq!(sent(0).await.unwrap().counterparty.unwrap().comment.as_deref(), Some(full));
    assert_eq!(sent(4).await.unwrap().counterparty.unwrap().comment, None);
    assert_eq!(sent(5).await.unwrap().payer_note.as_deref(), Some(full));
    assert_eq!(sent(6).await.unwrap().payer_note, None, "an invoice carries no note");

    // Saved by a client that does not know the choice, it stays; pointed at somebody else,
    // it is asked again.
    let kept = t.svc.set_prism_splits(a.id, &[(lnurl("open"), 2_000)]).await.unwrap();
    assert_eq!((kept[0].id, kept[0].include_message), (splits[0].id, true));
    let moved = t
        .svc
        .set_prism_splits_inputs(
            a.id,
            &[SplitInput { id: Some(splits[0].id), ..split(lnurl("other"), None) }],
        )
        .await
        .unwrap();
    assert_eq!((moved[0].id, moved[0].include_message), (splits[0].id, false));
}

#[tokio::test]
async fn forged_invoice_metadata_cannot_trigger_another_accounts_prism() {
    use crate::wallet::{bip353::Bip353Resolver, InvoiceRequest};
    use allod_ln::mock::MockBackend;
    use std::collections::HashMap;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    let attacker = account(&t.apps, "attacker", None).await;
    let victim = account(&t.apps, "victim", None).await;
    assert!(t
        .apps
        .create(
            NewApp {
                name: "forged child".into(),
                metadata: Some(json!({"account": victim})),
                ..Default::default()
            },
            Some(attacker),
            now()
        )
        .await
        .is_err());
    let dest = MockBackend::make_invoice(Some(10_000), &"a1".repeat(32));
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::from([(
        "attacker@example.com".to_string(),
        vec![format!("bitcoin:?lightning={dest}")],
    )]))));
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let main_address = t.svc.add_address(d, "alice", None).await.unwrap();
    let victim_address = t.svc.add_address(d, "victim", Some(victim)).await.unwrap();
    for address in [&main_address, &victim_address] {
        t.svc
            .set_prism_splits(address.id, &[("₿attacker@example.com".to_string(), 5_000)])
            .await
            .unwrap();
        let forged = json!({"ln_address_id": address.id,
            "lightning_address": format!("{}@pay.example.com", address.username),
            "bip353": format!("{}@pay.example.com", address.username)});
        let invoice = t
            .wallet
            .create_invoice(InvoiceRequest {
                app_id: Some(attacker),
                amount_msat: Some(100_000),
                metadata: Some(forged.to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        t.node.pay_invoice(invoice.payment_hash.as_deref().unwrap(), 100_000);
        let mut settled = invoice;
        for _ in 0..200 {
            settled = t.wallet.transaction(&settled.public_id).await.unwrap();
            if settled.state == "SETTLED" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(settled.state, "SETTLED");
        assert!(!t.svc.prism_payment(&t.wallet, &settled.public_id).await);
    }
    assert!(t.svc.unsettled_splits(now()).await.unwrap().is_empty());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prism_payouts")
        .fetch_one(&t.svc.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn forged_outgoing_metadata_cannot_complete_a_prism_payout() {
    use crate::wallet::bip353::Bip353Resolver;
    use allod_ln::mock::MockBackend;
    use std::collections::HashMap;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let attacker = account(&t.apps, "attacker", None).await;
    let dest = MockBackend::make_invoice(Some(10_000), &"a2".repeat(32));
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::from([(
        "attacker@example.com".to_string(),
        vec![format!("bitcoin:?lightning={dest}")],
    )]))));
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "alice", None).await.unwrap();
    t.svc.set_prism_splits(a.id, &[("₿attacker@example.com".to_string(), 5_000)]).await.unwrap();
    let time = now() - 121;
    sqlx::query(
        "INSERT INTO prism_payouts (address_id, incoming_tx_id, destination, kind, \
        amount_msat, percent_bps, state, attempts, created_at, updated_at) \
        VALUES ($1, 1, $2, 'bip353', 10_000, 5_000, 'PAYING', 1, $3, $3)",
    )
    .bind(a.id)
    .bind("₿attacker@example.com")
    .bind(time)
    .execute(&t.svc.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO transactions (public_id, app_id, direction, payment_type, state, \
        amount_msat, metadata, created_at, updated_at) \
        VALUES ('forged-prism-payment', $1, 'outgoing', 'bolt11', 'SETTLED', 10_000, \
        '{\"prism_payout\":\"1\"}', $2, $2)",
    )
    .bind(attacker)
    .bind(time)
    .execute(&t.svc.pool)
    .await
    .unwrap();

    t.svc.prism_sweep(&t.wallet).await;
    let (state, out_tx_id): (String, Option<i64>) =
        sqlx::query_as("SELECT state, out_tx_id FROM prism_payouts WHERE id = 1")
            .fetch_one(&t.svc.pool)
            .await
            .unwrap();
    assert_eq!(state, "FAILED");
    assert_eq!(out_tx_id, None);
}

/// A split can carry a note for the owner: it stays with its destination when the splits
/// are saved again, and an empty note clears it.
#[tokio::test]
async fn prism_split_notes_stay_with_their_destination() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    t.svc.add_address(d, "bob", None).await.unwrap();

    let splits = t
        .svc
        .set_prism_splits_with_notes(
            a.id,
            &[("bob@pay.example.com".to_string(), 1_000, Some("  Bob's\n node ".to_string()))],
        )
        .await
        .unwrap();
    assert_eq!(splits[0].note.as_deref(), Some("Bob's node"));
    assert_eq!(t.svc.prism_view(a.id).await.unwrap()["splits"][0]["note"], "Bob's node");

    // A caller that does not know about notes keeps the stored one.
    t.svc.set_prism_splits(a.id, &[("bob@pay.example.com".to_string(), 2_000)]).await.unwrap();
    let splits = t.svc.prism_splits(a.id).await.unwrap();
    assert_eq!(splits[0].percent_bps, 2_000);
    assert_eq!(splits[0].note.as_deref(), Some("Bob's node"));

    // An empty note clears it; a note that is too long is refused.
    t.svc
        .set_prism_splits_with_notes(
            a.id,
            &[("bob@pay.example.com".to_string(), 2_000, Some("   ".to_string()))],
        )
        .await
        .unwrap();
    assert_eq!(t.svc.prism_splits(a.id).await.unwrap()[0].note, None);
    let e = t
        .svc
        .set_prism_splits_with_notes(
            a.id,
            &[("bob@pay.example.com".to_string(), 2_000, Some("x".repeat(201)))],
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("at most 200 characters"), "{e}");
}

/// A split keeps its id and its payouts when its destination is edited: what failed to
/// arrive follows the split to the new destination and is retried there, while what was
/// already paid stays as history under the old one. The owner can clear a split's failed
/// total without paying it.
#[tokio::test]
async fn prism_failed_sats_follow_an_edited_split() {
    use crate::domains::prism::SplitInput;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    t.svc.add_address(d, "bob", None).await.unwrap();
    t.svc.add_address(d, "carol", None).await.unwrap();

    let splits = t
        .svc
        .set_prism_splits_with_notes(
            a.id,
            &[("bob@pay.example.com".to_string(), 2_500, Some("Bob's node".to_string()))],
        )
        .await
        .unwrap();
    let split_id = splits[0].id;

    // Two received payments: one could not be sent, one went out.
    t.svc.split_payment(a.id, 700, 100_000, now()).await.unwrap();
    t.svc.split_payment(a.id, 701, 100_000, now()).await.unwrap();
    sqlx::query(
        "UPDATE prism_payouts SET state = 'FAILED', attempts = 8, next_retry_at = NULL, \
         last_error = 'no route to the destination' WHERE incoming_tx_id = 700",
    )
    .execute(&t.svc.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE prism_payouts SET state = 'PAID', paid_at = $1 WHERE incoming_tx_id = 701")
        .bind(now())
        .execute(&t.svc.pool)
        .await
        .unwrap();
    let stats = t.svc.prism_split_stats(a.id).await.unwrap();
    assert_eq!(stats["bob@pay.example.com"].failed_msat, 25_000);

    // The same split now points at Carol: its id, its failed sats and its pending payout
    // go with it. The note described Bob, so it is not carried over to Carol.
    let renamed = t
        .svc
        .set_prism_splits_inputs(
            a.id,
            &[SplitInput {
                id: Some(split_id),
                destination: "carol@pay.example.com".into(),
                percent_bps: 2_500,
                ..Default::default()
            }],
        )
        .await
        .unwrap();
    assert_eq!(renamed.len(), 1);
    assert_eq!(renamed[0].id, split_id, "the split is edited in place");
    assert_eq!(renamed[0].note, None);

    let stats = t.svc.prism_split_stats(a.id).await.unwrap();
    assert_eq!(stats["carol@pay.example.com"].failed_msat, 25_000);
    assert_eq!(stats["carol@pay.example.com"].failed_count, 1);
    assert_eq!(
        stats["bob@pay.example.com"].forwarded_msat, 25_000,
        "what was already paid keeps the destination it went to"
    );
    assert_eq!(stats["bob@pay.example.com"].failed_count, 0);

    let history = t.svc.prism_payout_history(a.id, None, 20).await.unwrap();
    let payouts = history["payouts"].as_array().unwrap();
    let failed =
        payouts.iter().find(|p| p["destination"] == "carol@pay.example.com").expect("moved");
    assert_eq!(failed["state"], "FAILED");
    assert_eq!(failed["amount_msat"], 25_000);
    let paid = payouts.iter().find(|p| p["destination"] == "bob@pay.example.com").expect("kept");
    assert_eq!(paid["state"], "PAID");

    // Clearing the failed total cancels it without sending anything.
    assert_eq!(t.svc.prism_reset_failed(a.id, split_id).await.unwrap(), 1);
    let totals = t.svc.prism_stats(a.id).await.unwrap();
    assert_eq!((totals.failed_count, totals.failed_msat), (0, 0));
    assert_eq!(totals.forwarded_msat, 25_000, "the paid payout is untouched");
    let history = t.svc.prism_payout_history(a.id, None, 20).await.unwrap();
    let cleared = history["payouts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["destination"] == "carol@pay.example.com")
        .unwrap();
    assert_eq!(cleared["state"], "CANCELED");
    assert!(cleared["last_error"].as_str().unwrap().contains("cleared"));
    // Nothing left to clear, and a split of another address is refused.
    assert_eq!(t.svc.prism_reset_failed(a.id, split_id).await.unwrap(), 0);
    assert!(t.svc.prism_reset_failed(a.id, split_id + 999).await.is_err());
}

/// A BOLT12 payment to the address's offer is split too: the offer's metadata names the
/// address, and its row records a payout like an LNURL payment does.
#[tokio::test]
async fn prism_splits_a_bolt12_payment_to_the_address() {
    use crate::wallet::bip353::Bip353Resolver;
    use allod_ln::mock::MockBackend;
    use std::collections::HashMap;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    let invoice = MockBackend::make_invoice(Some(10_000), &"22".repeat(32));
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::from([(
        "split@example.com".to_string(),
        vec![format!("bitcoin:?lightning={invoice}")],
    )]))));

    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    let offer_id = a.offer_id.clone().expect("the address has an offer");
    t.svc.set_prism_splits(a.id, &[("₿split@example.com".to_string(), 1_000)]).await.unwrap();

    // Nothing was paid yet, so catching up finds nothing.
    assert!(t.svc.unsettled_splits(now()).await.unwrap().is_empty());

    t.node.pay_offer(&offer_id, 100_000, None);
    let mut recorded = false;
    for _ in 0..200 {
        if !t.svc.unsettled_splits(now()).await.unwrap().is_empty() {
            recorded = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(recorded, "the offer payment is in the wallet's ledger");

    // What the worker does on a restart: split what was missed, then pay it.
    t.svc.catch_up().await;
    t.svc.prism_sweep(&t.wallet).await;

    let stats = t.svc.prism_split_stats(a.id).await.unwrap();
    assert_eq!(stats["₿split@example.com"].forwarded_msat, 10_000);
    assert_eq!(t.svc.prism_stats(a.id).await.unwrap().payments, 1);

    // One payout for the one split; the payment itself is not split twice.
    let payouts = sqlx::query("SELECT destination, incoming_tx_id FROM prism_payouts")
        .fetch_all(&t.svc.pool)
        .await
        .unwrap();
    assert_eq!(payouts.len(), 1);
}

/// A plain `user@domain` of ours is a BIP-353 name when it publishes a record (the wallet
/// resolves BIP-353 before LNURL); an external plain address stays an LNURL target.
#[tokio::test]
async fn a_plain_address_of_ours_keeps_its_bip353_kind() {
    use crate::wallet::bip353::Bip353Resolver;
    use std::collections::HashMap;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    let b = t.svc.add_address(d, "bob", None).await.unwrap();

    // Our own address, both names on: it answers BIP-353, so it is a BIP-353 name.
    let splits =
        t.svc.set_prism_splits(a.id, &[("bob@pay.example.com".to_string(), 1_000)]).await.unwrap();
    assert_eq!(splits[0].kind, "bip353");
    assert_eq!(t.svc.prism_splits(a.id).await.unwrap()[0].kind, "bip353");

    // Rows saved before this fix say "address" (migration 0021); reading them shows what
    // our own address is now.
    sqlx::query("UPDATE prism_splits SET kind = 'address' WHERE address_id = $1")
        .bind(a.id)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    assert_eq!(t.svc.prism_splits(a.id).await.unwrap()[0].kind, "bip353");

    // A BIP-353-off address of ours is only an LNURL address, and naming it with ₿ is
    // refused because no record is published.
    t.svc.set_address_kinds(b.id, None, Some(false)).await.unwrap();
    let splits =
        t.svc.set_prism_splits(a.id, &[("bob@pay.example.com".to_string(), 1_000)]).await.unwrap();
    assert_eq!(splits[0].kind, "lnurl");
    let e = t
        .svc
        .set_prism_splits(a.id, &[("₿bob@pay.example.com".to_string(), 1_000)])
        .await
        .unwrap_err();
    assert!(e.to_string().contains("does not publish a BIP-353 record"), "{e}");

    // Someone else's plain address: the save asks it. A local LNURL service answers, so
    // it is stored as LNURL; one that answers nothing is refused instead of accepted.
    t.wallet.allow_http_lnurl();
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::new())));
    let app = Router::new().route(
        "/.well-known/lnurlp/{user}",
        axum::routing::get(|| async {
            Json(json!({
                "tag": "payRequest",
                "callback": "https://example.com/cb",
                "minSendable": 1_000,
                "maxSendable": 100_000_000,
                "metadata": "[]",
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let splits = t
        .svc
        .set_prism_splits(a.id, &[(format!("someone@127.0.0.1:{port}"), 1_000)])
        .await
        .unwrap();
    assert_eq!(splits[0].kind, "lnurl");
    let e = t
        .svc
        .set_prism_splits(a.id, &[("nobody@127.0.0.1:1".to_string(), 1_000)])
        .await
        .unwrap_err();
    assert!(e.to_string().contains("cannot receive a Lightning payment"), "{e}");

    // A BIP-353 record that only names an on-chain address is not a Lightning target.
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::from([(
        "chain@example.org".to_string(),
        vec!["bitcoin:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4".to_string()],
    )]))));
    let e = t
        .svc
        .set_prism_splits(a.id, &[("chain@example.org".to_string(), 1_000)])
        .await
        .unwrap_err();
    assert!(e.to_string().contains("on-chain"), "{e}");
}

/// A split that would pay one of our own addresses and come back is refused when saved, in
/// every way of naming the address, and a loop of any length is seen.
#[tokio::test]
async fn prism_splits_refuse_loops() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    let b = t.svc.add_address(d, "bob", None).await.unwrap();
    let c = t.svc.add_address(d, "carol", None).await.unwrap();
    // Offers are bech32 without a checksum, like the node writes them.
    let offer = bech32::encode::<bech32::NoChecksum>(
        bech32::Hrp::parse("lno").unwrap(),
        b"prism-loop-test",
    )
    .unwrap();
    let a_offer = a.offer_id.clone().expect("the address has an offer");

    // Every way of naming this address is refused as a split of itself.
    let lnurl = bech32::encode::<bech32::Bech32>(
        bech32::Hrp::parse("lnurl").unwrap(),
        b"https://pay.example.com/.well-known/lnurlp/sats",
    )
    .unwrap();
    for destination in [
        "sats@pay.example.com",
        "₿sats@pay.example.com",
        "lnurlp://pay.example.com/.well-known/lnurlp/sats",
        lnurl.as_str(),
    ] {
        let e =
            t.svc.set_prism_splits(a.id, &[(destination.to_string(), 1_000)]).await.unwrap_err();
        assert!(e.to_string().contains("itself"), "{destination}: {e}");
    }
    // Its own BOLT12 offer is it too.
    sqlx::query("UPDATE offers SET offer = $1 WHERE offer_id = $2")
        .bind(&offer)
        .bind(&a_offer)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    let e = t.svc.set_prism_splits(a.id, &[(offer.clone(), 1_000)]).await.unwrap_err();
    assert!(e.to_string().contains("itself"), "{e}");

    // One way between two of our addresses is fine; the way back would loop.
    t.svc.set_prism_splits(b.id, &[("sats@pay.example.com".to_string(), 1_000)]).await.unwrap();
    let e = t
        .svc
        .set_prism_splits(a.id, &[("bob@pay.example.com".to_string(), 1_000)])
        .await
        .unwrap_err();
    assert!(e.to_string().contains("through another prism"), "{e}");

    // A third address closes the longer cycle too: carol → bob → sats → carol.
    t.svc.set_prism_splits(a.id, &[("carol@pay.example.com".to_string(), 1_000)]).await.unwrap();
    let e = t
        .svc
        .set_prism_splits(c.id, &[("bob@pay.example.com".to_string(), 1_000)])
        .await
        .unwrap_err();
    assert!(e.to_string().contains("through another prism"), "{e}");

    // Pointing at one of ours that does not lead back here is allowed.
    let splits = t
        .svc
        .set_prism_splits(b.id, &[("carol@pay.example.com".to_string(), 1_000)])
        .await
        .unwrap();
    assert_eq!(splits[0].kind, "bip353");
}

/// A loop that reaches the database anyway (an older configuration, or a save racing
/// another) is not paid: the worker cancels the payout and nothing leaves.
#[tokio::test]
async fn prism_payouts_do_not_loop() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let a = t.svc.add_address(d, "sats", None).await.unwrap();
    let b = t.svc.add_address(d, "bob", None).await.unwrap();
    // sats → bob was fine when saved.
    t.svc.set_prism_splits(a.id, &[("bob@pay.example.com".to_string(), 1_000)]).await.unwrap();
    // Now bob also forwards back to sats, stored directly as an older version could have.
    let t0 = now();
    sqlx::query(
        "INSERT INTO prism_splits (address_id, position, destination, kind, percent_bps, \
         created_at) VALUES ($1, 0, $2, 'bip353', 1_000, $3)",
    )
    .bind(b.id)
    .bind("sats@pay.example.com")
    .bind(t0)
    .execute(&t.svc.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO prism_payouts (address_id, incoming_tx_id, destination, kind, amount_msat, \
         percent_bps, state, next_retry_at, created_at, updated_at) \
         VALUES ($1, 1, $2, 'bip353', 10_000, 1_000, 'PENDING', $3, $3, $3)",
    )
    .bind(a.id)
    .bind("bob@pay.example.com")
    .bind(t0)
    .execute(&t.svc.pool)
    .await
    .unwrap();

    t.svc.prism_sweep(&t.wallet).await;

    let (state, error): (String, Option<String>) = {
        use sqlx::Row;
        let r = sqlx::query("SELECT state, last_error FROM prism_payouts WHERE id = 1")
            .fetch_one(&t.svc.pool)
            .await
            .unwrap();
        (r.try_get(0).unwrap(), r.try_get(1).unwrap())
    };
    assert_eq!(state, "CANCELED");
    assert!(error.unwrap().contains("avoid a loop"));
    // Not even an outgoing transaction was written.
    assert!(t.svc.payout_out_tx(1).await.unwrap().is_none());
    let outgoing: i64 = {
        use sqlx::Row;
        sqlx::query("SELECT COUNT(*) FROM transactions WHERE direction = 'outgoing'")
            .fetch_one(&t.svc.pool)
            .await
            .unwrap()
            .try_get(0)
            .unwrap()
    };
    assert_eq!(outgoing, 0);
}

/// Pays `amount_msat` to one of our addresses through its LNURL callback, from outside.
async fn pay_address(t: &T, username: &str, amount_msat: u64, comment: Option<&str>) -> Tx {
    let mut q = std::collections::HashMap::from([("amount".to_string(), amount_msat.to_string())]);
    if let Some(c) = comment {
        q.insert("comment".into(), c.into());
    }
    let callback = t.svc.lnurl_callback("pay.example.com", username, &q).await.unwrap();
    let pr = callback["pr"].as_str().unwrap();
    let tx = t.wallet.incoming_by_invoice(pr).await.unwrap().unwrap();
    t.node.pay_invoice(tx.payment_hash.as_deref().unwrap(), amount_msat);
    for _ in 0..200 {
        let tx = t.wallet.transaction(&tx.public_id).await.unwrap();
        if tx.state == "SETTLED" {
            return tx;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the payment to {username} did not settle");
}

/// What the payouts of one received payment did, in the order of the splits.
async fn payouts_of(t: &T, incoming: &Tx) -> Vec<(String, i64, Option<i64>, Option<String>)> {
    sqlx::query_as(
        "SELECT state, fee_msat, out_tx_id, last_error FROM prism_payouts \
         WHERE incoming_tx_id = $1 ORDER BY id",
    )
    .bind(incoming.id)
    .fetch_all(&t.svc.pool)
    .await
    .unwrap()
}

/// The receiving side of a payment made inside this node.
async fn received_side(t: &T, out_tx_id: Option<i64>) -> Tx {
    let out = t.wallet.transaction_by_id(out_tx_id.unwrap()).await.unwrap();
    t.wallet.transaction_by_id(out.counterpart_tx_id.unwrap()).await.unwrap()
}

/// A split to another address of this node moves between balances: nothing is looked up, no
/// invoice is made and no fee is paid, and a prism there splits what it got in turn.
#[tokio::test]
async fn prism_pays_own_addresses_internally() {
    use crate::domains::prism::SplitInput;
    use crate::wallet::bip353::Bip353Resolver;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    // No name resolves and no LNURL service answers: the payouts must not need them.
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Default::default()));
    wait_for_funds(&t.wallet).await;
    let bob = account(&t.apps, "bob", None).await;
    let dave = account(&t.apps, "dave", None).await;
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let sats = t.svc.add_address(d, "sats", None).await.unwrap();
    let shop = t.svc.add_address(d, "shop", None).await.unwrap();
    let bobs = t.svc.add_address(d, "bob", Some(bob)).await.unwrap();
    t.svc.add_address(d, "dave", Some(dave)).await.unwrap();
    t.svc
        .set_prism_splits_inputs(
            sats.id,
            &[
                SplitInput {
                    destination: "bob@pay.example.com".into(),
                    percent_bps: 5_000,
                    include_message: Some(true),
                    ..Default::default()
                },
                // Main as well: the same balance on both sides.
                SplitInput {
                    destination: "₿shop@pay.example.com".into(),
                    percent_bps: 1_000,
                    ..Default::default()
                },
            ],
        )
        .await
        .unwrap();
    t.svc.set_prism_splits(bobs.id, &[("dave@pay.example.com".into(), 5_000)]).await.unwrap();

    let main = t.wallet.balance(None).await.unwrap();
    let incoming = pay_address(&t, "sats", 100_000, Some("Great episode!")).await;
    assert!(t.svc.prism_payment(&t.wallet, &incoming.public_id).await);
    t.svc.prism_sweep(&t.wallet).await;

    let payouts = payouts_of(&t, &incoming).await;
    assert_eq!(payouts.len(), 2);
    for (state, fee, _, error) in &payouts {
        assert_eq!((state.as_str(), *fee, error), ("PAID", 0, &None));
    }
    assert_eq!(t.wallet.balance(Some(bob)).await.unwrap(), 50_000);
    assert_eq!(t.wallet.balance(None).await.unwrap(), main + 50_000);
    // Both sides say what it was.
    let out = t.wallet.transaction_by_id(payouts[0].2.unwrap()).await.unwrap();
    assert_eq!(out.description, "Payment to bob@pay.example.com");
    assert_eq!(out.counterparty.unwrap().identifier.as_deref(), Some("bob@pay.example.com"));
    let at_bob = received_side(&t, payouts[0].2).await;
    assert_eq!((at_bob.payment_type.as_str(), at_bob.self_payment), ("internal", true));
    assert_eq!((at_bob.app_id, at_bob.ln_address_id), (Some(bob), Some(bobs.id)));
    let note = "Split from sats@pay.example.com: \"Great episode!\"";
    assert_eq!(at_bob.counterparty.as_ref().unwrap().comment.as_deref(), Some(note));
    assert_eq!(at_bob.description, note, "wallet apps show the description");
    let at_shop = received_side(&t, payouts[1].2).await;
    assert_eq!((at_shop.app_id, at_shop.ln_address_id), (None, Some(shop.id)));
    assert_eq!(at_shop.description, "Split from sats@pay.example.com");
    assert!(!t.svc.prism_payment(&t.wallet, &at_shop.public_id).await, "shop splits nothing");

    // Bob's own prism splits what he got, once.
    assert!(t.svc.prism_payment(&t.wallet, &at_bob.public_id).await);
    assert!(!t.svc.prism_payment(&t.wallet, &at_bob.public_id).await);
    t.svc.prism_sweep(&t.wallet).await;
    assert_eq!(t.wallet.balance(Some(bob)).await.unwrap(), 25_000);
    assert_eq!(t.wallet.balance(Some(dave)).await.unwrap(), 25_000);

    let on_network: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE direction = 'outgoing' AND self_payment = FALSE",
    )
    .fetch_one(&t.svc.pool)
    .await
    .unwrap();
    assert_eq!(on_network, 0);
    let problems = t.wallet.ledger_check().await.unwrap();
    assert!(problems.is_empty(), "ledger problems: {problems:?}");
}

/// An external name may stand for one of our own offers or invoices, also one that changed
/// after it was saved. It is paid inside this node too, but the money never comes back to an
/// address it already passed through: names that hide a loop would split it forever.
#[tokio::test]
async fn prism_loops_through_external_names_stop() {
    use crate::wallet::bip353::Bip353Resolver;
    use std::collections::HashMap;

    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.start();
    wait_for_funds(&t.wallet).await;
    let account = account(&t.apps, "receiver", None).await;
    let d = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let source = t.svc.add_address(d, "source", None).await.unwrap();
    let receiver = t.svc.add_address(d, "receiver", Some(account)).await.unwrap();
    let offer = async |a: &store::Address| -> String {
        sqlx::query_scalar("SELECT offer FROM offers WHERE offer_id = $1")
            .bind(a.offer_id.as_deref().unwrap())
            .fetch_one(&t.svc.pool)
            .await
            .unwrap()
    };
    let q = HashMap::from([("amount".to_string(), "10000".to_string())]);
    let callback = t.svc.lnurl_callback("pay.example.com", "receiver", &q).await.unwrap();
    let invoice = callback["pr"].as_str().unwrap().to_string();
    t.wallet.set_bip353_resolver(Bip353Resolver::Fixed(Arc::new(HashMap::from([
        (
            "offer@example.com".into(),
            vec![format!("bitcoin:?lightning={}", offer(&receiver).await)],
        ),
        ("invoice@example.com".into(), vec![format!("bitcoin:?lightning={invoice}")]),
        ("back@example.com".into(), vec![format!("bitcoin:?lightning={}", offer(&source).await)]),
    ]))));
    // Neither list names one of our addresses, so saving them cannot see the loop.
    t.svc
        .set_prism_splits(
            source.id,
            &[("₿offer@example.com".into(), 5_000), ("₿invoice@example.com".into(), 1_000)],
        )
        .await
        .unwrap();
    t.svc.set_prism_splits(receiver.id, &[("₿back@example.com".into(), 10_000)]).await.unwrap();

    let main = t.wallet.balance(None).await.unwrap();
    let incoming = pay_address(&t, "source", 100_000, None).await;
    assert!(t.svc.prism_payment(&t.wallet, &incoming.public_id).await);
    t.svc.prism_sweep(&t.wallet).await;
    let payouts = payouts_of(&t, &incoming).await;
    assert_eq!(payouts.len(), 2);
    assert!(payouts.iter().all(|p| p.0 == "PAID" && p.1 == 0), "{payouts:?}");
    assert_eq!(t.wallet.balance(Some(account)).await.unwrap(), 60_000);
    let by_offer = received_side(&t, payouts[0].2).await;
    assert_eq!(by_offer.payer_note.as_deref(), Some("Split from source@pay.example.com"));
    let by_invoice = received_side(&t, payouts[1].2).await;
    assert_eq!(by_invoice.payment_request.as_deref(), Some(invoice.as_str()));

    // The receiver's prism leads back to the source: refused, and nothing moves.
    for tx in [&by_offer, &by_invoice] {
        assert!(t.svc.prism_payment(&t.wallet, &tx.public_id).await);
    }
    t.svc.prism_sweep(&t.wallet).await;
    for tx in [&by_offer, &by_invoice] {
        let payouts = payouts_of(&t, tx).await;
        assert_eq!((payouts.len(), payouts[0].0.as_str(), payouts[0].2), (1, "FAILED", None));
        assert!(payouts[0].3.as_deref().unwrap().contains("already passed through"), "{payouts:?}");
    }
    assert_eq!(t.wallet.balance(Some(account)).await.unwrap(), 60_000);
    assert_eq!(t.wallet.balance(None).await.unwrap(), main + 40_000);

    // Entered from the other side, the source is paid once and the way on is refused there.
    let incoming = pay_address(&t, "receiver", 20_000, None).await;
    assert!(t.svc.prism_payment(&t.wallet, &incoming.public_id).await);
    t.svc.prism_sweep(&t.wallet).await;
    let payouts = payouts_of(&t, &incoming).await;
    assert_eq!((payouts.len(), payouts[0].0.as_str()), (1, "PAID"));
    let at_source = received_side(&t, payouts[0].2).await;
    assert!(t.svc.prism_payment(&t.wallet, &at_source.public_id).await);
    t.svc.prism_sweep(&t.wallet).await;
    let payouts = payouts_of(&t, &at_source).await;
    assert_eq!(payouts[0].0, "FAILED");
    assert!(payouts[0].3.as_deref().unwrap().contains("already passed through"), "{payouts:?}");
    assert_eq!(t.wallet.balance(None).await.unwrap(), main + 60_000);
    let problems = t.wallet.ledger_check().await.unwrap();
    assert!(problems.is_empty(), "ledger problems: {problems:?}");
}

#[tokio::test]
async fn detects_the_public_ip() {
    use axum::routing::get;
    let app = axum::Router::new()
        .route("/down", get(|| async { (axum::http::StatusCode::SERVICE_UNAVAILABLE, "busy") }))
        .route("/local", get(|| async { "192.168.1.4\n" }))
        .route("/trace", get(|| async { "fl=1\nip=203.0.113.9\nts=2\n" }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

    // The first answer that is a public address wins.
    let cfg = DomainConfig {
        ip_echo_urls: vec![
            format!("{base}/down"),
            format!("{base}/local"),
            format!("{base}/trace"),
        ],
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    assert_eq!(
        t.svc.detect_public_ip().await.unwrap(),
        json!({"ip": "203.0.113.9", "source": "127.0.0.1"})
    );

    // None does: an error naming each.
    let cfg = DomainConfig { ip_echo_urls: vec![format!("{base}/local")], ..Default::default() };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let e = t.svc.detect_public_ip().await.unwrap_err().to_string();
    assert!(e.contains("local network address") && e.contains("enter it yourself"), "{e}");
}

#[tokio::test]
async fn several_stack_lsps_are_all_suggested() {
    let a = format!("02{}@203.0.113.9:9735", "ab".repeat(32));
    let b = format!("03{}@lsp.example:9735", "cd".repeat(32));
    let handoff = tempfile::tempdir().unwrap();
    let cfg = DomainConfig {
        handoff_dir: Some(handoff.path().to_path_buf()),
        // Comma-separated, with spaces, a repeat and an empty entry.
        env_lsps2: Some(format!("{a}, {b},,{a}")),
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let v = t.svc.lsps2_view().await.unwrap();
    assert_eq!((v["enabled"].clone(), v["lsps"].clone()), (json!(true), json!([a, b])));
    let sources = v["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert!(sources.iter().all(|s| s["suggested"] == true));
    assert_eq!(
        (sources[0]["id"].clone(), sources[1]["id"].clone()),
        (json!("default"), json!("default-2"))
    );
}

/// A BIP-353 name's offer that goes through a node which is no longer a peer (an LSP the
/// owner left, a peer from before) is retired, so the next pass gives the name a new one
/// through a peer that lasts; offers through an LSP in use stay.
#[tokio::test]
async fn offers_through_a_departed_peer_are_replaced() {
    let lsp_id = format!("02{}", "ab".repeat(32));
    let old_id = format!("03{}", "cd".repeat(32));
    let cfg = DomainConfig {
        env_lsps2: Some(format!("{lsp_id}@203.0.113.9:9735")),
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let offer = |intro: &str| {
        *t.node.offer_intro.lock().unwrap() = Some(intro.to_string());
        crate::public_name::name_offer(
            &t.wallet,
            None,
            "satoshi@example.com",
            "₿satoshi@example.com".into(),
        )
    };
    let old = offer(&old_id).await.unwrap();

    // The LSP is not connected yet: nothing better to move to, nothing retired.
    assert_eq!(t.svc.retire_unreachable_offers().await, 0);
    allod_ln::LightningBackend::connect_peer(&*t.node, &lsp_id, "203.0.113.9:9735", false)
        .await
        .unwrap();
    assert_eq!(t.svc.retire_unreachable_offers().await, 1);
    let rows = t.wallet.offers(None).await.unwrap();
    assert_eq!(rows.iter().find(|o| o.offer_id == old.offer_id).unwrap().state, "disabled");

    // The name's new offer goes through the LSP, and stays.
    let new = offer(&lsp_id).await.unwrap();
    assert_ne!(new.offer_id, old.offer_id);
    assert_eq!(t.svc.retire_unreachable_offers().await, 0);
    // Offers that are not a name's are left alone.
    *t.node.offer_intro.lock().unwrap() = Some(old_id.clone());
    t.wallet.create_offer(Default::default()).await.unwrap();
    assert_eq!(t.svc.retire_unreachable_offers().await, 0);
}

/// Automatic channels (SPEC §7.4): on by default with a 5% / 10,000-sat limit; the owner's
/// limit reaches the wallet's policy, and the cap in sats reaches ldk-server too.
#[tokio::test]
async fn lsps2_automatic_channel_policy() {
    use crate::wallet::{JitAdvisor, JitPolicy};
    use lsps2::Lsps2Request;
    let stack = format!("02{}@203.0.113.9:9735", "ab".repeat(32));
    let handoff = tempfile::tempdir().unwrap();
    let request = handoff.path().join(lsps2::REQUEST_FILE);
    let cfg = DomainConfig {
        handoff_dir: Some(handoff.path().to_path_buf()),
        env_lsps2: Some(stack.clone()),
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;

    let v = t.svc.lsps2_view().await.unwrap();
    assert_eq!(v["auto"], true);
    assert_eq!(
        (v["auto_max_fee_ppm"].clone(), v["auto_max_fee_msat"].clone()),
        (json!(50_000), json!(10_000_000))
    );
    assert_eq!(
        t.svc.policy().await,
        Some(JitPolicy { max_fee_ppm: 50_000, max_fee_msat: 10_000_000 })
    );

    // Saving the LSPs keeps the defaults; the request file is written once.
    let base = Lsps2Request { enabled: true, lsps: vec![stack.clone()], ..Default::default() };
    t.svc.set_lsps2(base.clone()).await.unwrap();
    let written = std::fs::read_to_string(&request).unwrap();
    let saved_at = t.svc.lsps2_choice().await.unwrap().saved_at;

    // A higher share: Allod's own check, ldk-server is not handed anything new.
    t.svc
        .set_lsps2(Lsps2Request { auto_max_fee_ppm: Some(100_000), ..base.clone() })
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&request).unwrap(), written);
    assert_eq!(t.svc.lsps2_choice().await.unwrap().saved_at, saved_at);
    // A higher cap: ldk-server applies it to every channel (BOLT12 offers too), so it gets
    // it and restarts.
    let v = t
        .svc
        .set_lsps2(Lsps2Request { auto_max_fee_msat: Some(25_000_000), ..base.clone() })
        .await
        .unwrap();
    assert_eq!(
        (v["auto_max_fee_ppm"].clone(), v["auto_max_fee_msat"].clone()),
        (json!(100_000), json!(25_000_000))
    );
    assert_eq!(
        t.svc.policy().await,
        Some(JitPolicy { max_fee_ppm: 100_000, max_fee_msat: 25_000_000 })
    );
    let handed: Value = serde_json::from_str(&std::fs::read_to_string(&request).unwrap()).unwrap();
    assert_eq!(handed["max_fee_msat"], 25_000_000);
    assert!(t.svc.lsps2_choice().await.unwrap().saved_at.is_some());

    // Left out on the next save: kept. Turned off: no policy.
    t.svc.set_lsps2(base.clone()).await.unwrap();
    assert_eq!(t.svc.lsps2_choice().await.unwrap().auto_max_fee_msat, 25_000_000);
    t.svc.set_lsps2(Lsps2Request { auto: Some(false), ..base.clone() }).await.unwrap();
    assert_eq!(t.svc.policy().await, None);
    // No LSP in use: no policy either.
    t.svc.set_lsps2(Lsps2Request { auto: Some(true), ..base }).await.unwrap();
    t.svc.set_lsps2(Lsps2Request { enabled: false, ..Default::default() }).await.unwrap();
    assert_eq!(t.svc.policy().await, None);

    // More than 100% of the payment is refused.
    let err = t
        .svc
        .set_lsps2(Lsps2Request { auto_max_fee_ppm: Some(1_000_001), ..Default::default() })
        .await;
    assert!(matches!(err, Err(DomainError::BadRequest(_))));
}

#[tokio::test]
async fn lsps2_choice_reaches_ldk_server() {
    use lsps2::{CustomLspRequest, Lsps2Request};
    let stack = format!("02{}@203.0.113.9:9735", "ab".repeat(32));
    let mine = format!("03{}@lsp.example:9735", "cd".repeat(32));
    let handoff = tempfile::tempdir().unwrap();
    let request = handoff.path().join(lsps2::REQUEST_FILE);
    let active = handoff.path().join(lsps2::ACTIVE_FILE);
    let read =
        || -> Value { serde_json::from_str(&std::fs::read_to_string(&request).unwrap()).unwrap() };
    let cfg = DomainConfig {
        handoff_dir: Some(handoff.path().to_path_buf()),
        env_lsps2: Some(stack.clone()),
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;

    // Before a choice: the stack's LSP, suggested, with the 0-conf setting ldk-server
    // reports; nothing handed over yet.
    std::fs::write(&active, format!(r#"{{"lsps":["{stack}"],"trust_0conf":true}}"#)).unwrap();
    let v = t.svc.lsps2_view().await.unwrap();
    assert_eq!((v["enabled"].clone(), v["lsps"].clone()), (json!(true), json!([stack])));
    assert_eq!((v["trust_0conf"].clone(), v["applied"].clone()), (json!(true), json!(true)));
    assert_eq!(v["sources"].as_array().unwrap().len(), 1);
    assert_eq!(v["sources"][0]["suggested"], true);
    assert!(!request.exists());

    // Both LSPs (ldk-node takes the cheaper offer), one with a token, no 0-conf: the token
    // is in the secret store, the stack's LSP goes without one (ldk-server has its own).
    let custom = |token: Option<&str>| {
        vec![CustomLspRequest {
            name: "Mine".into(),
            lsp: mine.clone(),
            token: token.map(Into::into),
        }]
    };
    let both = vec![stack.clone(), mine.clone()];
    let v = t
        .svc
        .set_lsps2(Lsps2Request {
            enabled: true,
            lsps: both.clone(),
            trust_0conf: false,
            custom: custom(Some("t0k")),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        read(),
        json!({"enabled": true, "trust_0conf": false, "lsps": [{"lsp": stack}, {"lsp": mine, "token": "t0k"}], "max_fee_msat": 10_000_000})
    );
    assert_eq!(
        (v["sources"][1]["has_token"].clone(), v["applied"].clone()),
        (json!(true), json!(false))
    );
    let stored = t.svc.db.config_get(lsps2::CONFIG_KEY).await.unwrap().unwrap().value;
    assert!(!stored.contains("t0k"), "the token stays out of the database");

    // The change is dated, for the page to follow the restart.
    let saved_at = v["saved_at"].as_i64().expect("saved_at");
    // ldk-server reports it started with them, after the change: applied, whatever the order.
    std::fs::write(
        &active,
        format!(
            r#"{{"lsps":["{mine}","{stack}"],"trust_0conf":false,"started_at":{},"request":"applied"}}"#,
            saved_at + 5
        ),
    )
    .unwrap();
    let v = t.svc.lsps2_view().await.unwrap();
    assert_eq!(v["applied"], true);
    assert_eq!(
        (v["active"]["started_at"].clone(), v["active"]["request"].clone()),
        (json!(saved_at + 5), json!("applied"))
    );
    // Saving the same choice again hands nothing over: no restart, same date.
    let again = t
        .svc
        .set_lsps2(Lsps2Request {
            enabled: true,
            lsps: both.clone(),
            trust_0conf: false,
            custom: custom(None),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(again["saved_at"], json!(saved_at));

    // Token left out: kept.
    t.svc
        .set_lsps2(Lsps2Request {
            enabled: true,
            lsps: vec![mine.clone()],
            trust_0conf: true,
            custom: custom(None),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        read(),
        json!({"enabled": true, "trust_0conf": true, "lsps": [{"lsp": mine, "token": "t0k"}], "max_fee_msat": 10_000_000})
    );

    // Off; removing the custom LSP drops its token.
    let v = t
        .svc
        .set_lsps2(Lsps2Request {
            enabled: false,
            lsps: vec![],
            trust_0conf: false,
            custom: vec![],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(read(), json!({"enabled": false}));
    assert_eq!(v["sources"].as_array().unwrap().len(), 1);

    // A choice an earlier version saved with one `lsp` carries over.
    t.svc
        .db
        .config_set(
            lsps2::CONFIG_KEY,
            &json!({"enabled": true, "lsp": stack, "custom": []}).to_string(),
            false,
        )
        .await
        .unwrap();
    assert_eq!(t.svc.lsps2_view().await.unwrap()["lsps"], json!([stack]));

    // Refused: an LSP not in the list, a bad form, the same node again, nothing picked.
    let same_node = format!("02{}@other.example:9735", "ab".repeat(32));
    for req in [
        Lsps2Request {
            enabled: true,
            lsps: vec![mine.clone()],
            trust_0conf: false,
            custom: vec![],
            ..Default::default()
        },
        Lsps2Request {
            enabled: true,
            lsps: vec![stack.clone()],
            trust_0conf: false,
            custom: vec![CustomLspRequest { name: "x".into(), lsp: "nope".into(), token: None }],
            ..Default::default()
        },
        Lsps2Request {
            enabled: true,
            lsps: vec![stack.clone()],
            trust_0conf: false,
            custom: vec![CustomLspRequest { name: "dup".into(), lsp: same_node, token: None }],
            ..Default::default()
        },
        Lsps2Request {
            enabled: true,
            lsps: vec![],
            trust_0conf: false,
            custom: vec![],
            ..Default::default()
        },
    ] {
        assert!(matches!(t.svc.set_lsps2(req).await, Err(DomainError::BadRequest(_))));
    }
}

#[tokio::test]
async fn live_addresses_are_verified_ones_of_the_right_wallet() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let d = t.svc.add_domain("pay.example.com", None, None, false).await.unwrap();
    let kid = account(&t.apps, "Kid", None).await;
    let sats = t.svc.add_address(d, "sats", None).await.unwrap();
    let tips = t.svc.add_address(d, "tips", None).await.unwrap();
    let kids = t.svc.add_address(d, "kid", Some(kid)).await.unwrap();
    let pool = &t.svc.pool;
    // Nothing is live before DNS checks confirm it.
    assert!(live_addresses(pool, None).await.is_empty());
    assert_eq!(t.svc.lud16_of(None).await, None);
    for a in [&sats, &tips, &kids] {
        store::set_verified(pool, a.id, true).await.unwrap();
    }
    // tips@ answers only BIP-353: listed, but never the link's lud16.
    t.svc.set_address_lnurl(tips.id, false).await.unwrap();
    store::set_verified(pool, tips.id, true).await.unwrap();
    let main = live_addresses(pool, None).await;
    assert_eq!(
        main,
        vec![
            LiveAddress { address: "sats@pay.example.com".into(), lnurl: true, bip353: true },
            LiveAddress { address: "tips@pay.example.com".into(), lnurl: false, bip353: true },
        ]
    );
    assert_eq!(t.svc.lud16_of(None).await.as_deref(), Some("sats@pay.example.com"));
    let k = live_addresses(pool, Some(kid)).await;
    assert_eq!(k.len(), 1);
    assert_eq!(k[0].address, "kid@pay.example.com");
}

/// What the mock SHC saw.
#[derive(Default)]
struct ShcMock {
    registered: usize,
    unconfirmed_spends: usize,
    orders: usize,
    order_keys: Vec<String>,
    topups: usize,
    checkouts: usize,
    /// Cents of USD credit on the account.
    credit: u64,
    /// Credit bought, added at the next look (as BTCPay's webhook would).
    pending_credit: u64,
    /// Credit bought stays pending (its invoice is not paid yet).
    hold_credit: bool,
    /// What a credit invoice asks, in msat (0: 7.32 USD at 100,000 USD/BTC).
    topup_msat: u64,
    /// Catalog requests.
    catalogs: usize,
    invoice_paid: bool,
    /// Renewal invoices made, and the renewal invoice paid.
    renewals: usize,
    renew_keys: Vec<String>,
    renewal_paid: bool,
    unauthenticated: usize,
    /// The `pricing_id` of each renewal (None: the current term).
    renew_pricing: Vec<Option<u64>>,
    /// Term changes made now (`PATCH /vm/{id}/term`).
    term_changes: usize,
    /// SHC refuses term changes (as for an account not allowed them).
    refuse_terms: bool,
}

async fn shc_mock() -> (Arc<Mutex<ShcMock>>, String) {
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    type S = Arc<Mutex<ShcMock>>;
    let m: S = Arc::default();
    fn basic(m: &S, h: &HeaderMap) -> bool {
        let ok = h
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Basic "));
        if !ok {
            m.lock().unwrap().unauthenticated += 1;
        }
        ok
    }
    fn refuse_term() -> Response {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": {"code": "term_change_not_allowed", "message": "Term changes are not enabled for this account"}})),
        )
            .into_response()
    }
    /// A spend: refused until it carries the confirmation id the first answer gave.
    fn confirmed(m: &S, h: &HeaderMap) -> Option<Response> {
        if h.get("x-user-api-confirm").and_then(|v| v.to_str().ok()) == Some("cnf_ok") {
            return None;
        }
        m.lock().unwrap().unconfirmed_spends += 1;
        Some(
            (
                StatusCode::CONFLICT,
                Json(json!({"error": {"code": "confirmation_required", "message": "approve it",
                    "details": []}, "confirmation": {"confirmation_id": "cnf_ok"}})),
            )
                .into_response(),
        )
    }
    let app = Router::new()
        .route(
            "/register",
            post(|State(m): State<S>, Json(b): Json<Value>| async move {
                assert_eq!(b["tos_accepted"], true);
                assert!(b["email"].as_str().unwrap().ends_with("@uid.ovh"));
                assert!(b["password"].as_str().unwrap().len() >= 16);
                m.lock().unwrap().registered += 1;
                (StatusCode::CREATED, Json(json!({"data": {"api_key": "shc_live_operate"}})))
            }),
        )
        .route(
            "/ordering/catalog",
            get(|State(m): State<S>, h: HeaderMap| async move {
                assert!(basic(&m, &h));
                m.lock().unwrap().catalogs += 1;
                Json(json!({"data": {"items": [
                    {"package_id": 9, "name": "Kansas Starter", "cpu": 1, "memory_mb": 4096, "disk_gb": 8,
                     "ipv4": 1, "template": "debian13-cloud", "image": {"default_user": "debian"},
                     "module_groups": [{"id": 5, "name": "Cherryvale, KS"}], "default_module_group_id": 5,
                     "pricing": [
                        {"pricing_id": 30, "term": 1, "period": "month", "price": "7.32", "setup_fee": "0.00", "currency": "USD"},
                        {"pricing_id": 31, "term": 1, "period": "year", "price": "61.45", "setup_fee": "0.00", "currency": "USD"}]}
                ], "pagination": {}}}))
            }),
        )
        .route(
            "/account/balance",
            get(|State(m): State<S>, h: HeaderMap| async move {
                assert!(basic(&m, &h));
                let c = {
                    let mut m = m.lock().unwrap();
                    if !m.hold_credit {
                        m.credit += std::mem::take(&mut m.pending_credit);
                    }
                    m.credit
                };
                Json(json!({"data": {"due": [], "credit": [{"currency": "USD",
                    "amount": format!("{}.{:02}", c / 100, c % 100)}]}}))
            }),
        )
        .route(
            "/ordering/submit",
            post(|State(m): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
                assert!(basic(&m, &h));
                if let Some(r) = confirmed(&m, &h) {
                    return r;
                }
                assert_eq!((b["package_id"].as_u64(), b["pricing_id"].as_u64()), (Some(9), Some(30)));
                assert_eq!(b["module_group_id"], 5);
                assert!(b["ssh_key"].as_str().unwrap().starts_with("ssh-ed25519 "));
                let key = h.get("idempotency-key").unwrap().to_str().unwrap().to_string();
                let mut m = m.lock().unwrap();
                m.orders += 1;
                m.order_keys.push(key);
                (StatusCode::CREATED, Json(json!({"data": {"service_id": 353,
                    "invoice": {"invoice_id": 1550, "total": "7.32", "balance_due": "7.32"},
                    "next": {"payment_required": true, "manual_review": false}}})))
                    .into_response()
            }),
        )
        .route(
            "/invoices/{id}",
            get(|State(m): State<S>, h: HeaderMap, axum::extract::Path(id): axum::extract::Path<u64>| async move {
                assert!(basic(&m, &h));
                let m = m.lock().unwrap();
                let paid = if id == 1550 { m.invoice_paid } else { m.renewal_paid };
                Json(json!({"data": {"id": id, "total": "7.32",
                    "paid": if paid { "7.32" } else { "0.00" },
                    "invoice_status": if paid { "paid" } else { "open" }}}))
            }),
        )
        .route(
            "/vm/353/renew",
            post(|State(m): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
                assert!(basic(&m, &h));
                if let Some(r) = confirmed(&m, &h) {
                    return r;
                }
                let mut m = m.lock().unwrap();
                m.renew_pricing.push(b["pricing_id"].as_u64());
                if b["pricing_id"].is_u64() && m.refuse_terms {
                    return refuse_term();
                }
                m.renewals += 1;
                m.renew_keys.push(b["idempotency_key"].as_str().unwrap().to_string());
                Json(json!({"data": {"service_id": 353, "invoice_id": 1551}})).into_response()
            }),
        )
        .route(
            "/vm/353/term-options",
            get(|State(m): State<S>, h: HeaderMap| async move {
                assert!(basic(&m, &h));
                Json(json!({"data": {"service_id": 353, "term_change_allowed": true, "items": [
                    {"pricing_id": 30, "term": 1, "period": "month", "price": "7.32", "price_renews": null, "currency": "USD", "is_current": true},
                    {"pricing_id": 31, "term": 1, "period": "year", "price": "73.20", "price_renews": null, "currency": "USD", "is_current": false},
                    {"pricing_id": 32, "term": 3, "period": "month", "price": "20.00", "price_renews": null, "currency": "USD", "is_current": false}]}}))
            }),
        )
        .route(
            "/vm/353/term/preview",
            post(|State(m): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
                assert!(basic(&m, &h));
                assert_eq!(b["pricing_id"], 31);
                Json(json!({"data": {"service_id": 353, "term_change_allowed": true, "due_on_change": "7.32",
                    "current": {"pricing_id": 30, "term": 1, "period": "month", "price": "7.32"},
                    "target": {"pricing_id": 31, "term": 1, "period": "year", "price": "73.20", "currency": "USD"}}}))
            }),
        )
        .route(
            "/vm/353/term",
            axum::routing::patch(|State(m): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
                assert!(basic(&m, &h));
                if let Some(r) = confirmed(&m, &h) {
                    return r;
                }
                assert_eq!(b["pricing_id"], 31);
                assert!(b["idempotency_key"].as_str().unwrap().starts_with("allod-term-"));
                let mut m = m.lock().unwrap();
                if m.refuse_terms {
                    return refuse_term();
                }
                m.term_changes += 1;
                Json(json!({"data": {"service_id": 353, "invoice_id": 1551}})).into_response()
            }),
        )
        .route(
            "/account/credit",
            post(|State(m): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
                assert!(basic(&m, &h));
                if let Some(r) = confirmed(&m, &h) {
                    return r;
                }
                assert_eq!((b["amount"].as_str(), b["currency"].as_str()), (Some("7.32"), Some("USD")));
                let (n, msat) = {
                    let mut m = m.lock().unwrap();
                    m.topups += 1;
                    m.pending_credit += 732;
                    (m.topups, if m.topup_msat == 0 { 7_320_000 } else { m.topup_msat })
                };
                let inv = allod_ln::mock::MockBackend::make_invoice(Some(msat), &format!("{:064x}", n + 900));
                Json(json!({"data": {"status": "checkout_required", "type": "account_credit",
                    "amount": "7.32", "currency": "USD", "bolt11": inv,
                    "checkout_url": "https://btcpay.example/i/x"}}))
                    .into_response()
            }),
        )
        .route(
            "/payment/{id}/checkout",
            post(|State(m): State<S>, h: HeaderMap, axum::extract::Path(id): axum::extract::Path<u64>, Json(b): Json<Value>| async move {
                assert!(basic(&m, &h));
                if let Some(r) = confirmed(&m, &h) {
                    return r;
                }
                assert_eq!(b["gateway"], "btcpay_server");
                let mut m = m.lock().unwrap();
                m.checkouts += 1;
                assert!(m.credit >= 732, "checkout only once the credit is there");
                m.credit -= 732;
                if id == 1550 {
                    m.invoice_paid = true;
                } else {
                    m.renewal_paid = true;
                }
                Json(json!({"data": {"status": "paid", "invoice_id": id, "applied_credit": "7.32"}}))
                    .into_response()
            }),
        )
        .route(
            "/vm/353",
            get(|State(m): State<S>, h: HeaderMap| async move {
                assert!(basic(&m, &h));
                let (paid, renewed) = {
                    let m = m.lock().unwrap();
                    (m.invoice_paid, m.renewal_paid)
                };
                Json(json!({"data": {"id": 353, "os_user": "debian", "service_status": "active",
                    "provisioning_state": if paid { "ready" } else { "pending" },
                    "ips": [{"ip": "127.0.0.1", "type": "v4"}, {"ip": "::1", "type": "v6"}],
                    "date_renews": if renewed { "2030-02-01T00:00:00+00:00" } else { "2030-01-01T00:00:00+00:00" }}}))
            }),
        )
        .with_state(m.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (m, format!("http://{addr}"))
}

#[tokio::test]
async fn an_shc_gateway_is_bought_through_account_credit_and_set_up() {
    let (m, url) = shc_mock().await;
    let tunnel = tempfile::tempdir().unwrap();
    let cfg = DomainConfig {
        shc_url: Some(url),
        tunnel_dir: Some(tunnel.path().to_path_buf()),
        // The mock server's addresses are loopbacks: admit them as the regtest flag does.
        lnurl_http: true,
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    t.wallet.reconcile().await.unwrap();
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("USD".to_string(), 100_000.0)].into()).await;
    t.svc.set_fiat(fiat);

    // No account yet: nothing to quote; the owner must accept SHC's terms.
    assert!(t.svc.shc_quote().await.is_err());
    assert!(t.svc.shc_create_account(false, None).await.is_err());
    t.svc.shc_create_account(true, Some("de")).await.unwrap();
    assert!(t.svc.shc_create_account(true, None).await.is_err(), "one account");
    assert_eq!(m.lock().unwrap().registered, 1);
    let secret = t.svc.secrets.read("shc_account").unwrap().unwrap();
    assert!(secret.contains("password"));
    let view = t.svc.shc_view();
    assert_eq!((view["connected"].as_bool(), view["auto"].as_bool()), (Some(true), Some(true)));
    assert!(!view.to_string().contains("password\":"), "{view}");

    let q = t.svc.shc_quote().await.unwrap();
    let month = q["plans"].as_array().unwrap().iter().find(|p| p["term"] == "month").unwrap();
    assert_eq!(month["price"], json!({"amount": 732, "currency": "USD"}));
    assert_eq!(month["total_sats"], 7_320);
    assert_eq!(q["plans"].as_array().unwrap().len(), 2, "month and year");
    // Asked once an hour: opening the dialog again uses the same list.
    assert_eq!(t.svc.shc_quote().await.unwrap()["plans"], q["plans"]);
    assert_eq!(m.lock().unwrap().catalogs, 1);

    // Over the cap: nothing is ordered.
    let e = t.svc.shc_buy(None, "month", 5_000, true, Some(8_000), None).await.unwrap_err();
    assert!(e.to_string().contains("7320 sats"), "{e}");
    assert!(t.svc.shc_buy(None, "fortnight", 9_000, false, None, None).await.is_err());
    assert_eq!(m.lock().unwrap().orders, 0);

    let g = t.svc.shc_buy(Some("Kansas"), "month", 8_000, true, Some(8_000), None).await.unwrap();
    let state = |t: &T| {
        let pool = t.svc.pool.clone();
        async move { store::gateway(&pool, g).await.unwrap().unwrap() }
    };
    assert_eq!(state(&t).await.state, "ordering");
    for _ in 0..12 {
        t.svc.rented_upkeep().await;
        let row = state(&t).await;
        if row.ipv4.is_some() && row.error.is_some() {
            break;
        }
    }
    let row = state(&t).await;
    {
        let sm = m.lock().unwrap();
        assert_eq!(sm.orders, 1, "ordered once");
        assert_eq!(sm.topups, 1, "one top-up");
        assert_eq!(sm.checkouts, 1, "settled once from credit");
        assert_eq!(sm.credit, 0);
        assert_eq!(sm.unconfirmed_spends, 3, "order, top-up and checkout each confirmed once");
        assert_eq!(sm.unauthenticated, 0);
    }
    // Exactly one payment left Main: the credit for the invoice.
    let paid = |t: &T| {
        let w = t.wallet.clone();
        async move {
            let (txs, _) = w.transactions(&Default::default()).await.unwrap();
            txs.iter()
                .filter(|x| x.direction == "outgoing")
                .map(|x| (x.state.clone(), x.amount_msat))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(paid(&t).await, [("SETTLED".to_string(), 7_320_000)]);
    assert_eq!(row.provider_ref.as_deref(), Some("353"));
    assert_eq!(row.ipv4.as_deref(), Some("127.0.0.1"));
    assert_eq!(row.ipv6.as_deref(), Some("::1"));
    assert!(row.expires_at.unwrap() > now());
    let progress: Value = serde_json::from_str(row.provider_data.as_deref().unwrap()).unwrap();
    assert_eq!(progress["step"], "setup", "{row:?}");
    assert!(row.error.as_deref().unwrap().contains("SSH"), "{row:?}");
    // More passes do not pay or order again; the account cannot be forgotten meanwhile.
    t.svc.rented_upkeep().await;
    assert_eq!(m.lock().unwrap().topups, 1);
    assert_eq!(m.lock().unwrap().orders, 1);
    assert_eq!(paid(&t).await.len(), 1);
    assert!(t.svc.shc_forget_account().await.is_err());
}

/// Shortly before the paid term ends, an SHC gateway with automatic renewal renews once,
/// buys the credit for it within the renewal cap and picks up the new paid-until date.
#[tokio::test]
async fn an_shc_gateway_renews_itself_once_within_its_cap() {
    let (m, url) = shc_mock().await;
    let t = harness(
        DomainConfig { shc_url: Some(url), ..Default::default() },
        async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
    )
    .await;
    t.wallet.reconcile().await.unwrap();
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("USD".to_string(), 100_000.0)].into()).await;
    t.svc.set_fiat(fiat);
    t.svc.shc_create_account(true, None).await.unwrap();
    let g = t.svc.shc_buy(None, "month", 8_000, true, Some(7_000), None).await.unwrap();
    // As if bought, set up and running: one day left.
    m.lock().unwrap().invoice_paid = true;
    let soon = now() + 86_400;
    let progress = json!({"step": "done", "plan": {"package_id": 9, "pricing_id": 30, "name": "x",
        "term": "month", "price_cents": 732, "currency": "USD", "template": "debian13-cloud",
        "username": "debian"}, "service_id": 353, "refreshed_at": now(), "script_version": 99});
    sqlx::query("UPDATE gateways SET provider_data = $1, expires_at = $2, provider_ref = '353', ipv4 = '127.0.0.1', state = 'setup' WHERE id = $3")
        .bind(progress.to_string())
        .bind(soon)
        .bind(g)
        .execute(&t.svc.pool)
        .await
        .unwrap();

    // The renewal cap (7,000 sats) is below the price (7,320): it renews, but pays nothing.
    for _ in 0..4 {
        t.svc.rented_upkeep().await;
    }
    let row = store::gateway(&t.svc.pool, g).await.unwrap().unwrap();
    assert!(row.error.as_deref().unwrap_or_default().contains("7000 sats allowed"), "{row:?}");
    assert_eq!(m.lock().unwrap().renewals, 1);
    assert!(!m.lock().unwrap().renewal_paid);

    // A higher cap: paid once, from credit bought for it.
    t.svc.update_gateway(g, None, None, None, None, Some(8_000)).await.unwrap();
    sqlx::query("UPDATE gateways SET provider_data = json_set(provider_data, '$.retry_at', 0, '$.next_try_at', 0) WHERE id = $1")
        .bind(g)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    for _ in 0..8 {
        t.svc.rented_upkeep().await;
    }
    let row = store::gateway(&t.svc.pool, g).await.unwrap().unwrap();
    let sm = m.lock().unwrap();
    assert!(sm.renewal_paid, "{row:?}");
    assert_eq!(sm.renewals, 1, "one renewal invoice for the term");
    assert_eq!(sm.topups, 1);
    assert_eq!(
        row.expires_at,
        crate::public_name::zeus::parse_time(&json!("2030-02-01T00:00:00+00:00"))
    );
    let progress: Value = serde_json::from_str(row.provider_data.as_deref().unwrap()).unwrap();
    assert_eq!(progress["step"], "done");
}

/// Main cannot pay: the credit invoice waits, shown to be paid from another wallet, and
/// nothing leaves Main. Once it is paid elsewhere, Allod settles SHC's invoice with it.
#[tokio::test]
async fn an_shc_invoice_main_cannot_pay_waits_for_another_wallet() {
    let (m, url) = shc_mock().await;
    let t = harness(
        DomainConfig { shc_url: Some(url), ..Default::default() },
        async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
    )
    .await;
    t.wallet.reconcile().await.unwrap();
    // 7.32 USD at 500 USD/BTC is 1,464,000 sats: more than Main's 1,000,000.
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("USD".to_string(), 500.0)].into()).await;
    t.svc.set_fiat(fiat);
    {
        let mut sm = m.lock().unwrap();
        sm.hold_credit = true;
        sm.topup_msat = 1_464_000_000;
    }
    t.svc.shc_create_account(true, None).await.unwrap();
    let g = t.svc.shc_buy(None, "month", 2_000_000, false, None, None).await.unwrap();
    for _ in 0..6 {
        t.svc.rented_upkeep().await;
    }
    let row = store::gateway(&t.svc.pool, g).await.unwrap().unwrap();
    let progress: Value = serde_json::from_str(row.provider_data.as_deref().unwrap()).unwrap();
    assert_eq!(progress["step"], "pay", "{row:?}");
    assert_eq!(progress["needs_funds"], true, "{row:?}");
    assert!(row.error.is_none(), "waiting for funds is no error: {row:?}");
    let invoice = progress["topup"]["invoice"].as_str().unwrap();
    assert!(invoice.starts_with("lnbcrtmock1464000000"));
    assert_eq!(m.lock().unwrap().topups, 1, "the same invoice stays shown");
    let (txs, _) = t.wallet.transactions(&Default::default()).await.unwrap();
    assert!(txs.iter().all(|x| x.direction != "outgoing"), "nothing left Main");

    // Paid from another wallet: the credit lands, the invoice is settled with it.
    m.lock().unwrap().hold_credit = false;
    for _ in 0..3 {
        t.svc.rented_upkeep().await;
    }
    let row = store::gateway(&t.svc.pool, g).await.unwrap().unwrap();
    let progress: Value = serde_json::from_str(row.provider_data.as_deref().unwrap()).unwrap();
    assert!(m.lock().unwrap().invoice_paid);
    assert_eq!(progress["needs_funds"], false);
    assert_ne!(progress["step"], "pay");
    let (txs, _) = t.wallet.transactions(&Default::default()).await.unwrap();
    assert!(txs.iter().all(|x| x.direction != "outgoing"), "still nothing from Main");
}

/// The owner says the waiting invoice was paid from another wallet: Main pays nothing of
/// the step, even with funds, and the purchase goes on once SHC sees the payment.
#[tokio::test]
async fn an_shc_invoice_marked_paid_elsewhere_is_never_paid_from_main() {
    let (m, url) = shc_mock().await;
    let t = harness(
        DomainConfig { shc_url: Some(url), ..Default::default() },
        async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
    )
    .await;
    t.wallet.reconcile().await.unwrap();
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("USD".to_string(), 100_000.0)].into()).await;
    t.svc.set_fiat(fiat);
    m.lock().unwrap().hold_credit = true;
    t.svc.shc_create_account(true, None).await.unwrap();
    let g = t.svc.shc_buy(None, "month", 8_000, false, None, None).await.unwrap();
    // Order, then record the credit invoice (paid from Main on the pass after).
    let progress = |t: &T| {
        let pool = t.svc.pool.clone();
        async move {
            let row = store::gateway(&pool, g).await.unwrap().unwrap();
            serde_json::from_str::<Value>(row.provider_data.as_deref().unwrap()).unwrap()
        }
    };
    for _ in 0..4 {
        if !progress(&t).await["topup"].is_null() {
            break;
        }
        t.svc.rented_upkeep().await;
    }
    assert!(progress(&t).await["topup"]["invoice"].is_string());
    t.svc.gateway_pay_externally(g, true).await.unwrap();
    for _ in 0..4 {
        t.svc.rented_upkeep().await;
    }
    let (txs, _) = t.wallet.transactions(&Default::default()).await.unwrap();
    assert!(txs.iter().all(|x| x.direction != "outgoing"), "Main paid nothing");
    assert_eq!(progress(&t).await["step"], "pay");
    assert_eq!(m.lock().unwrap().topups, 1);

    // SHC sees the payment: settled from the credit; the flag ends with the step.
    m.lock().unwrap().hold_credit = false;
    for _ in 0..3 {
        t.svc.rented_upkeep().await;
    }
    let p = progress(&t).await;
    assert!(m.lock().unwrap().invoice_paid);
    assert_eq!(p["pay_externally"], false);
    assert_ne!(p["step"], "pay");
    let (txs, _) = t.wallet.transactions(&Default::default()).await.unwrap();
    assert!(txs.iter().all(|x| x.direction != "outgoing"));
}

/// An SHC gateway bought and running (month term), paid until `expires_at`.
async fn shc_running(t: &T, m: &Arc<Mutex<ShcMock>>, auto_renew: bool, expires_at: i64) -> i64 {
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("USD".to_string(), 100_000.0)].into()).await;
    t.svc.set_fiat(fiat);
    t.svc.shc_create_account(true, None).await.unwrap();
    let g = t.svc.shc_buy(None, "month", 8_000, auto_renew, Some(8_000), None).await.unwrap();
    m.lock().unwrap().invoice_paid = true;
    let progress = json!({"step": "done", "plan": {"package_id": 9, "pricing_id": 30, "name": "x",
        "term": "month", "price_cents": 732, "currency": "USD", "template": "debian13-cloud",
        "username": "debian"}, "service_id": 353, "refreshed_at": now(), "script_version": 99});
    sqlx::query("UPDATE gateways SET provider_data = $1, expires_at = $2, provider_ref = '353', ipv4 = '127.0.0.1', state = 'setup' WHERE id = $3")
        .bind(progress.to_string())
        .bind(expires_at)
        .bind(g)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    g
}

async fn shc_progress(t: &T, g: i64) -> (Value, store::Gateway) {
    let row = store::gateway(&t.svc.pool, g).await.unwrap().unwrap();
    (serde_json::from_str(row.provider_data.as_deref().unwrap()).unwrap(), row)
}

fn usd(amount: f64) -> crate::domains::lnvps::FiatCap {
    crate::domains::lnvps::FiatCap { currency: "usd".into(), amount }
}

/// The owner moves a running server to the yearly term now: SHC's preview first, then the
/// change, paid within the new cap; the plan follows.
#[tokio::test]
async fn an_shc_server_changes_its_term_now() {
    let (m, url) = shc_mock().await;
    let t = harness(
        DomainConfig { shc_url: Some(url), ..Default::default() },
        async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
    )
    .await;
    t.wallet.reconcile().await.unwrap();
    let g = shc_running(&t, &m, false, now() + 20 * 86_400).await;

    let terms = t.svc.shc_terms(g).await.unwrap();
    assert_eq!(terms["allowed"], true);
    let items = terms["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "three months is no term Allod offers: {terms}");
    assert_eq!(
        (items[1]["term"].as_str(), items[1]["price_cents"].as_u64()),
        (Some("year"), Some(7320))
    );
    let preview = t.svc.shc_term_preview(g, 31).await.unwrap();
    assert_eq!(
        (preview["due_cents"].as_u64(), preview["due_sats"].as_u64()),
        (Some(732), Some(7_320))
    );
    assert_eq!(m.lock().unwrap().term_changes, 0, "a preview changes nothing");

    t.svc.shc_change_term(g, 31, true, usd(80.0)).await.unwrap();
    for _ in 0..8 {
        t.svc.rented_upkeep().await;
    }
    let (p, row) = shc_progress(&t, g).await;
    let sm = m.lock().unwrap();
    assert_eq!(sm.term_changes, 1, "{row:?}");
    assert!(sm.renewal_paid, "{row:?}");
    assert_eq!(sm.renewals, 0, "the change is no extra renewal");
    assert_eq!(p["step"], "done");
    assert_eq!(
        (p["plan"]["term"].as_str(), p["plan"]["pricing_id"].as_u64()),
        (Some("year"), Some(31))
    );
    assert!(p["term_change"].is_null());
    assert_eq!(p["cap"]["currency"], "USD");
}

/// A term chosen for the next renewal goes with it; when SHC refuses it, the server
/// renews on its own term instead of not at all, and the owner sees why.
#[tokio::test]
async fn an_shc_term_for_the_next_renewal_goes_with_it_or_falls_back() {
    for refuse in [false, true] {
        let (m, url) = shc_mock().await;
        let t = harness(
            DomainConfig { shc_url: Some(url), ..Default::default() },
            async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
        )
        .await;
        t.wallet.reconcile().await.unwrap();
        let g = shc_running(&t, &m, true, now() + 20 * 86_400).await;
        t.svc.shc_change_term(g, 31, false, usd(80.0)).await.unwrap();
        for _ in 0..3 {
            t.svc.rented_upkeep().await;
        }
        let (p, _) = shc_progress(&t, g).await;
        assert_eq!(p["term_change"]["term"], "year", "waits for the renewal");
        assert_eq!(m.lock().unwrap().renew_pricing, Vec::<Option<u64>>::new());

        m.lock().unwrap().refuse_terms = refuse;
        sqlx::query("UPDATE gateways SET expires_at = $1 WHERE id = $2")
            .bind(now() + 86_400)
            .bind(g)
            .execute(&t.svc.pool)
            .await
            .unwrap();
        for _ in 0..10 {
            t.svc.rented_upkeep().await;
            sqlx::query("UPDATE gateways SET provider_data = json_set(provider_data, '$.next_try_at', 0) WHERE id = $1")
                .bind(g)
                .execute(&t.svc.pool)
                .await
                .unwrap();
        }
        let (p, row) = shc_progress(&t, g).await;
        let sm = m.lock().unwrap();
        assert!(sm.renewal_paid, "{row:?}");
        assert_eq!(sm.renewals, 1, "{row:?}");
        assert!(p["term_change"].is_null());
        if refuse {
            assert_eq!(sm.renew_pricing, vec![Some(31), None]);
            assert_eq!(p["plan"]["term"], "month");
            assert_eq!(p["term_refused"], "Term changes are not enabled for this account");
        } else {
            assert_eq!(sm.renew_pricing, vec![Some(31)]);
            assert_eq!(
                (p["plan"]["term"].as_str(), p["plan"]["price_cents"].as_u64()),
                (Some("year"), Some(7320))
            );
        }
    }
}

/// No HTTPS server in the stack (its address does not resolve): a served domain says so
/// instead of waiting for a certificate nothing will get.
#[tokio::test]
async fn a_stack_without_caddy_says_so_instead_of_waiting_for_a_certificate() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let t = T {
        svc: DomainService::load(
            t.db.clone(),
            t.svc.pool.clone(),
            t.svc.secrets.clone(),
            DomainConfig { tls_check_addr: Some("caddy.invalid:443".into()), ..Default::default() },
            Arc::new(OnceCell::from(t.wallet.clone())),
            Arc::new(OnceCell::from(t.apps.clone())),
        )
        .await
        .unwrap(),
        ..t
    };
    t.svc.add_domain("b.example.com", None, None, true).await.unwrap();
    t.svc.reconcile().await;
    let v = t.svc.view().await.unwrap();
    assert_eq!(v["domains"][0]["reach"]["state"], "no_https", "{v}");
}

/// Zap receipts, instead of relays.
struct Capture(Mutex<Vec<(Vec<String>, ::nostr::prelude::Event)>>);
impl external_nwc::ZapPublisher for Capture {
    fn publish<'a>(
        &'a self,
        relays: Vec<String>,
        event: ::nostr::prelude::Event,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        self.0.lock().unwrap().push((relays, event));
        Box::pin(async { true })
    }
}

/// A stand-in NWC wallet on a local relay: answers `get_info` (with `methods` and
/// `notifications`), `make_invoice` and `lookup_invoice`, and keeps the requests it saw.
/// A payment hash sent on the returned channel becomes a `payment_received` notification.
/// With `hashes_description` it ignores `description_hash` and commits to the hash of the
/// `description` it got (as coinos does).
async fn fake_nwc_wallet(
    methods: &[&str],
    notifications: &[&str],
    hashes_description: bool,
) -> (String, Arc<Mutex<Vec<Value>>>, tokio::sync::mpsc::UnboundedSender<String>, impl Drop) {
    use futures_util::StreamExt;
    use nostr::nips::nip44;
    use nostr_sdk::prelude::*;

    let relay = nostr_sdk::local_relay::MockRelay::run().await.unwrap();
    let url = relay.url().await.to_string();
    let wallet = Keys::generate();
    let app = Keys::generate();
    let seen: Arc<Mutex<Vec<Value>>> = Default::default();
    let client = Client::builder().build();
    client.add_relay(url.as_str()).await.unwrap();
    client.connect().and_wait(std::time::Duration::from_secs(5)).await;
    client
        .subscribe(Filter::new().kind(Kind::WalletConnectRequest).pubkey(wallet.public_key()))
        .await
        .unwrap();
    let methods: Vec<String> = methods.iter().map(|m| m.to_string()).collect();
    let notifications: Vec<String> = notifications.iter().map(|m| m.to_string()).collect();
    let (paid_tx, mut paid_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let (log, c, w, app_pk) = (seen.clone(), client.clone(), wallet.clone(), app.public_key());
    let task = tokio::spawn(async move {
        let mut n = c.notifications();
        let mut hashes: Vec<String> = Vec::new();
        loop {
            let msg = tokio::select! {
                m = n.next() => match m { Some(m) => m, None => return },
                Some(hash) = paid_rx.recv() => {
                    let body = json!({
                        "notification_type": "payment_received",
                        "notification": {"type": "incoming", "payment_hash": hash, "preimage": "ef".repeat(32)},
                    })
                    .to_string();
                    let content =
                        nip44::encrypt(w.secret_key(), &app_pk, body, nip44::Version::V2).unwrap();
                    let note = EventBuilder::new(Kind::Custom(23197), content)
                        .tags([Tag::public_key(app_pk)])
                        .finalize(&w)
                        .unwrap();
                    c.send_event(&note).await.unwrap();
                    continue;
                }
            };
            let ClientNotification::Event { event, .. } = msg else { continue };
            if event.kind != Kind::WalletConnectRequest {
                continue;
            }
            let plain = nip44::decrypt(w.secret_key(), &event.pubkey, &event.content).unwrap();
            let req: Value = serde_json::from_str(&plain).unwrap();
            log.lock().unwrap().push(req.clone());
            let result = match req["method"].as_str().unwrap() {
                "get_info" => json!({"methods": methods, "notifications": notifications}),
                // Invoices this node's mock backend can decode: `lnbcrtmock<amount>h<hash>`.
                "make_invoice" => {
                    let p = &req["params"];
                    let committed = if hashes_description {
                        let d = p["description"].as_str().unwrap();
                        hex::encode(<sha2::Sha256 as sha2::Digest>::digest(d.as_bytes()))
                    } else {
                        p["description_hash"].as_str().unwrap().to_string()
                    };
                    hashes.push(committed.clone());
                    let hash = format!("{:064x}", hashes.len());
                    let amount = p["amount"].as_u64().unwrap();
                    json!({"type": "incoming", "invoice": format!("lnbcrtmock{amount}h{hash}_{committed}"), "payment_hash": hash})
                }
                "lookup_invoice" => {
                    let hash = req["params"]["payment_hash"].as_str().unwrap();
                    let n = usize::from_str_radix(hash, 16).unwrap();
                    json!({
                        "type": "incoming", "state": "settled", "preimage": "cd".repeat(32),
                        "payment_hash": hash, "description_hash": hashes[n - 1],
                    })
                }
                _ => json!(null),
            };
            let body = json!({"result_type": req["method"], "result": result}).to_string();
            let content =
                nip44::encrypt(w.secret_key(), &event.pubkey, body, nip44::Version::V2).unwrap();
            let resp = EventBuilder::new(Kind::WalletConnectResponse, content)
                .tags([Tag::public_key(event.pubkey), Tag::event(event.id)])
                .finalize(&w)
                .unwrap();
            c.send_event(&resp).await.unwrap();
        }
    });
    struct Guard(
        tokio::task::JoinHandle<()>,
        #[allow(dead_code)] nostr_sdk::local_relay::MockRelay,
    );
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let uri = format!(
        "nostr+walletconnect://{}?relay={}&secret={}",
        wallet.public_key().to_hex(),
        url,
        app.secret_key().to_secret_hex()
    );
    (uri, seen, paid_tx, Guard(task, relay))
}

#[tokio::test]
async fn an_address_can_pay_into_another_wallet_over_nwc() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let domain = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();

    // A connection that may not make invoices is refused before the name is taken.
    let (no_invoices, _, _, _g1) = fake_nwc_wallet(&["get_balance"], &[], false).await;
    let e = t.svc.add_external_nwc_address(domain, "ext", &no_invoices).await.unwrap_err();
    assert!(e.to_string().contains("make_invoice"), "{e}");
    assert!(store::addresses(&t.svc.pool, None).await.unwrap().is_empty());

    let (uri, seen, _, _g2) =
        fake_nwc_wallet(&["make_invoice", "lookup_invoice"], &[], false).await;
    let a = t.svc.add_external_nwc_address(domain, "ext", &uri).await.unwrap();
    assert!(a.external_nwc && a.lnurl && !a.bip353);
    assert_eq!((a.app_id, a.offer_id.as_deref()), (None, None));
    // The link is a secret file, never a database value.
    assert!(t.svc.secrets.exists(&external_nwc::secret_name(a.id)));
    // It is not one of Main's addresses.
    assert!(t.svc.addresses_of(None).await.is_empty());

    let view = t.svc.view().await.unwrap();
    let row = &view["domains"][0]["addresses"][0];
    assert_eq!(row["target"], "nwc");
    assert!(!row["external_nwc"]["relays"].as_array().unwrap().is_empty());
    assert!(!view.to_string().contains("secret="), "the link stays out of the view");

    // Zaps: Allod announces its own zap key, as for its own addresses.
    let pr = t.svc.lnurl_pay_request("pay.example.com", "ext").await.unwrap();
    assert_eq!(pr["allowsNostr"], true, "{pr}");
    let zap_pubkey = pr["nostrPubkey"].as_str().unwrap().to_string();

    let q = std::collections::HashMap::from([("amount".to_string(), "1000".to_string())]);
    let cb = t.svc.lnurl_callback("pay.example.com", "ext", &q).await.unwrap();
    let hash1 = format!("{:064x}", 1);
    assert!(cb["pr"].as_str().unwrap().starts_with(&format!("lnbcrtmock1000h{hash1}_")));
    let metadata =
        allod_lnurl::server::metadata("ext@pay.example.com", "Sats for ext@pay.example.com");
    let want_hash = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(metadata.as_bytes()));
    let make =
        seen.lock().unwrap().iter().find(|r| r["method"] == "make_invoice").cloned().unwrap();
    assert_eq!(make["params"]["amount"], 1000);
    assert_eq!(make["params"]["description_hash"], want_hash);
    // Nothing was booked on this node.
    let local: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM transactions")
        .fetch_one(&t.svc.pool)
        .await
        .unwrap();
    assert_eq!(local, 0);

    // LUD-21 answers for invoices this address handed out, and only those.
    let v = t.svc.lnurl_verify("pay.example.com", "ext", &hash1).await.unwrap();
    assert_eq!(
        (v["settled"].clone(), v["preimage"].clone()),
        (json!(true), json!("cd".repeat(32)))
    );
    assert!(t.svc.lnurl_verify("pay.example.com", "ext", &"ee".repeat(32)).await.is_err());

    // A zap: the invoice commits to the zap request, and once the other wallet says it is
    // paid, Allod signs the receipt with its zap key and sends it to the request's relays.
    let capture = Arc::new(Capture(Mutex::new(Vec::new())));
    t.svc.set_zap_publisher(capture.clone());
    let zapper = ::nostr::prelude::Keys::generate();
    // `p` is the zapped person's key (NIP-57), not the `nostrPubkey` that signs receipts.
    let recipient = ::nostr::prelude::Keys::generate().public_key().to_hex();
    let zap = allod_lnurl::zap::request_template(
        &recipient,
        21_000,
        "gm",
        &["wss://zap.example".to_string()],
        false,
        now() as u64,
    )
    .sign(&zapper)
    .unwrap();
    let raw = zap.as_json();
    let q = std::collections::HashMap::from([
        ("amount".to_string(), "21000".to_string()),
        ("nostr".to_string(), raw.clone()),
    ]);
    let cb = t.svc.lnurl_callback("pay.example.com", "ext", &q).await.unwrap();
    let hash2 = format!("{:064x}", 2);
    let make = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["method"] == "make_invoice")
        .nth(1)
        .cloned()
        .unwrap();
    assert_eq!(
        make["params"]["description_hash"],
        hex::encode(<sha2::Sha256 as sha2::Digest>::digest(raw.as_bytes()))
    );
    assert_eq!(make["params"]["description"], "gm");
    // Not asked about before its first check is due.
    t.svc.external_zaps_tick().await;
    assert!(capture.0.lock().unwrap().is_empty());
    sqlx::query("UPDATE external_invoices SET next_check_at = 0")
        .execute(&t.svc.pool)
        .await
        .unwrap();
    t.svc.external_zaps_tick().await;
    let sent = capture.0.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let (relays, receipt) = &sent[0];
    assert_eq!(relays, &["wss://zap.example"]);
    assert_eq!(receipt.kind, ::nostr::prelude::Kind::ZapReceipt);
    assert_eq!(receipt.pubkey.to_hex(), zap_pubkey);
    let tag = |n: &str| {
        receipt.tags.iter().find(|t| t.as_slice()[0] == n).map(|t| t.as_slice()[1].clone())
    };
    assert_eq!(tag("bolt11").as_deref(), cb["pr"].as_str());
    assert_eq!(tag("description"), Some(raw));
    assert_eq!(tag("preimage"), Some("cd".repeat(32)));
    let row = t.svc.external_invoice(a.id, &hash2).await.unwrap().unwrap();
    assert_eq!(row.zap_receipt, Some(receipt.id.to_hex()));
    // Published once.
    t.svc.external_zaps_tick().await;
    assert_eq!(capture.0.lock().unwrap().len(), 1);

    // LNURL only, and no prism.
    assert!(t.svc.set_address_kinds(a.id, None, Some(true)).await.is_err());
    assert!(t.svc.set_prism_splits(a.id, &[("bob@example.com".into(), 1_000)]).await.is_err());

    // Back to Main: an offer and a BIP-353 record again, and the link is forgotten.
    t.svc.set_address_target(a.id, None).await.unwrap();
    let a = t.svc.address_by_id(a.id).await.unwrap();
    assert!(!a.external_nwc && a.bip353 && a.offer_id.is_some());
    assert!(!t.svc.secrets.exists(&external_nwc::secret_name(a.id)));
    assert_eq!(t.svc.addresses_of(None).await.len(), 1);
}

#[tokio::test]
async fn zaps_follow_the_other_wallets_notifications() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let domain = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let (uri, seen, paid, _g) =
        fake_nwc_wallet(&["make_invoice", "lookup_invoice"], &["payment_received"], false).await;
    let a = t.svc.add_external_nwc_address(domain, "ext", &uri).await.unwrap();
    let capture = Arc::new(Capture(Mutex::new(Vec::new())));
    t.svc.set_zap_publisher(capture.clone());

    // The wallet sends notifications: Allod subscribes to them.
    t.svc.sync_external_listeners().await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !t.svc.external_notified(a.id).await {
        assert!(std::time::Instant::now() < deadline, "never subscribed");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let zap = allod_lnurl::zap::request_template(
        &::nostr::prelude::Keys::generate().public_key().to_hex(),
        21_000,
        "gm",
        &["wss://zap.example".to_string()],
        false,
        now() as u64,
    )
    .sign(&::nostr::prelude::Keys::generate())
    .unwrap()
    .as_json();
    let q = std::collections::HashMap::from([
        ("amount".to_string(), "21000".to_string()),
        ("nostr".to_string(), zap),
    ]);
    t.svc.lnurl_callback("pay.example.com", "ext", &q).await.unwrap();
    let hash = format!("{:064x}", 1);
    // With notifications, the next backup check is minutes away.
    let row = t.svc.external_invoice(a.id, &hash).await.unwrap().unwrap();
    let next: i64 = sqlx::query_scalar("SELECT next_check_at FROM external_invoices WHERE id = $1")
        .bind(row.id)
        .fetch_one(&t.svc.pool)
        .await
        .unwrap();
    assert!(next >= row.created_at + 300, "{next} vs {}", row.created_at);

    // A payment to another of the wallet's invoices is ignored; this one is recorded.
    paid.send("ee".repeat(32)).unwrap();
    paid.send(hash.clone()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let row = t.svc.external_invoice(a.id, &hash).await.unwrap().unwrap();
        if row.settled_at.is_some() {
            assert_eq!(row.preimage, Some("ef".repeat(32)));
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the notification never arrived");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    t.svc.external_zaps_tick().await;
    assert_eq!(capture.0.lock().unwrap().len(), 1);
    // Learned from the notification: the wallet was never asked.
    assert!(!seen.lock().unwrap().iter().any(|r| r["method"] == "lookup_invoice"));

    // Back to Main: the subscription ends.
    t.svc.set_address_target(a.id, None).await.unwrap();
    t.svc.sync_external_listeners().await;
    assert!(t.svc.external_listeners.lock().await.is_empty());
}

#[tokio::test]
async fn a_wallet_that_hashes_the_description_gets_the_committed_text() {
    let t =
        harness(Default::default(), async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    let domain = t.svc.add_domain("pay.example.com", None, None, true).await.unwrap();
    let (uri, seen, _, _g) = fake_nwc_wallet(&["make_invoice"], &[], true).await;
    t.svc.add_external_nwc_address(domain, "ext", &uri).await.unwrap();
    let metadata =
        allod_lnurl::server::metadata("ext@pay.example.com", "Sats for ext@pay.example.com");
    let want = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(metadata.as_bytes()));
    let q = std::collections::HashMap::from([("amount".to_string(), "1000".to_string())]);

    // First the note; its hash is wrong, so once more with the metadata itself.
    let cb = t.svc.lnurl_callback("pay.example.com", "ext", &q).await.unwrap();
    assert!(cb["pr"].as_str().unwrap().ends_with(&format!("_{want}")), "{cb}");
    let descriptions = || -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == "make_invoice")
            .map(|r| r["params"]["description"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(descriptions(), ["Payment to ext@pay.example.com".to_string(), metadata.clone()]);

    // Learned: the next invoice takes one request.
    t.svc.lnurl_callback("pay.example.com", "ext", &q).await.unwrap();
    assert_eq!(descriptions().len(), 3);
    assert_eq!(descriptions()[2], metadata);
}

// ---------------------------------------------------------------- Magma

const SELLER: &str = "03aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// The Amboss stand-in: what was asked of it, and what it answers.
#[derive(Default)]
struct MagmaMock {
    /// Node logins (one per key made).
    logins: u32,
    /// The node has no public channel: Amboss refuses its login.
    node_invisible: bool,
    /// Anonymous accounts made, and logins to them.
    sessions_made: u32,
    session_logins: u32,
    /// Keys handed out; the ones in `revoked` are refused.
    keys: Vec<String>,
    revoked: Vec<String>,
    terms: bool,
    /// `buy` inputs.
    orders: Vec<Value>,
    /// Sats the invoice asks; 0: the order's dollars at $100,000 per bitcoin.
    invoice_sats: u64,
    status: String,
    payment_status: String,
    /// The account sees only the order's transaction, not the marketplace order.
    market_hidden: bool,
    tx_status: String,
}

/// Amboss's account API at `/account`, Magma's at `/magma`.
async fn magma_mock() -> (Arc<Mutex<MagmaMock>>, String) {
    use axum::http::HeaderMap;
    let m = Arc::new(Mutex::new(MagmaMock {
        status: "WAITING_FOR_BUYER_PAYMENT".into(),
        payment_status: "PENDING_PAYMENT".into(),
        ..Default::default()
    }));
    let err = |msg: &str| Json(json!({ "data": null, "errors": [{ "message": msg }] }));
    let (ma, mm) = (m.clone(), m.clone());
    let app = Router::new()
        .route(
            "/account",
            post(move |h: HeaderMap, Json(b): Json<Value>| {
                let m = ma.clone();
                async move {
                    use axum::response::IntoResponse;
                    let q = b["query"].as_str().unwrap_or_default();
                    let mut m = m.lock().unwrap();
                    if q.contains("session_login { create") {
                        m.sessions_made += 1;
                        return Json(json!({"data": {"public": {"session_login": {"create": {
                            "account_id": "acc-1", "session_key": "sk1"}}}}}))
                        .into_response();
                    }
                    if q.contains("session_login { login") {
                        if b["variables"]["input"]["session_key"] != "sk1" {
                            return err("invalid session").into_response();
                        }
                        m.session_logins += 1;
                        return (
                            [(
                                axum::http::header::SET_COOKIE,
                                "amboss-platform-auth=jwt-session; Max-Age=2592000; Path=/; HttpOnly; Secure",
                            )],
                            Json(json!({"data": {"public": {"session_login": {"login": {"success": true}}}}})),
                        )
                            .into_response();
                    }
                    let reply = (|| {
                    if q.contains("login { node_login") {
                        return Json(json!({"data": {"login": {"node_login": {
                            "identifier": "id1", "message": "amboss-id1"}}}}));
                    }
                    if q.contains("public { node_login") {
                        let input = &b["variables"]["input"];
                        // The mock node signs `m` as "sig<len>".
                        if input["identifier"] != "id1" || input["signature"] != "sig10" {
                            return err("invalid signature");
                        }
                        if m.node_invisible {
                            return err("Authentication requires at least one visible channel from your node in the network graph!");
                        }
                        m.logins += 1;
                        return Json(json!({"data": {"public": {"node_login": {"jwt": "jwt-1"}}}}));
                    }
                    if q.contains("api_keys") {
                        let auth = h.get("authorization").and_then(|v| v.to_str().ok());
                        let input = &b["variables"]["input"];
                        match auth {
                            Some("Bearer jwt-1") => {
                                assert_eq!(input["pubkey"], format!("02{}", "11".repeat(32)))
                            }
                            // The anonymous account has no node.
                            Some("Bearer jwt-session") => assert!(input.get("pubkey").is_none()),
                            _ => return err("Unauthorized token"),
                        }
                        assert_eq!(input["details"], "Allod");
                        let key = format!("amboss_k{}", m.keys.len() + 1);
                        m.keys.push(key.clone());
                        return Json(json!({"data": {"api_keys": {"create": {"token": key}}}}));
                    }
                    err("unknown query")
                    })();
                    reply.into_response()
                }
            }),
        )
        .route(
            "/magma",
            post(move |h: HeaderMap, Json(b): Json<Value>| {
                let m = mm.clone();
                async move {
                    let q = b["query"].as_str().unwrap_or_default();
                    let mut m = m.lock().unwrap();
                    if q.contains("liquidity_per_usd") {
                        return Json(json!({"data": {"market": {"liquidity": {
                            "liquidity_per_usd": {"sats": "675063"}}}}}));
                    }
                    let key = h
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("Bearer "))
                        .unwrap_or_default()
                        .to_string();
                    if !m.keys.contains(&key) || m.revoked.contains(&key) {
                        return err("Unauthorized token");
                    }
                    if q.contains("legal") {
                        m.terms = true;
                        return Json(json!({"data": {"legal": {"accept": {"terms_of_service": true}}}}));
                    }
                    if q.contains("buy(") {
                        if !m.terms {
                            return err("Accept the Amboss Terms of Service (https://amboss.tech/terms) before ordering");
                        }
                        let input = b["variables"]["input"].clone();
                        let cents: u64 = input["usd_cents"].as_str().unwrap().parse().unwrap();
                        let sats = if m.invoice_sats > 0 { m.invoice_sats } else { cents * 10 };
                        m.orders.push(input);
                        let id = format!("tx-{}", m.orders.len());
                        let invoice = format!("lnbcmock{}h{:064x}", sats * 1000, m.orders.len());
                        return Json(json!({"data": {"account": {"liquidity": {"buy": {
                            "order": {"transaction_id": id, "usd_cents": cents.to_string()},
                            "payment": {"lightning_invoice": invoice, "amount": {"sats": sats.to_string()}},
                        }}}}}));
                    }
                    if q.contains("transactions { get_one") {
                        return Json(json!({"data": {"user": {"transactions": {"get_one": {
                            "status": m.tx_status}}}}}));
                    }
                    if q.contains("get_order") && m.market_hidden {
                        return err("Order not found!");
                    }
                    if q.contains("get_order") {
                        return Json(json!({"data": {"user": {"market": {"orders": {"get_order": {
                            "status": m.status,
                            "payment_status": m.payment_status,
                            "channel_id": null,
                            "amount": {"satoshi": {"sats": "5002216"}},
                            "promises": {
                                "locked_min_block_length": 4320.0,
                                "locked_fee_rate_cap": {"sats": "1000"},
                                "locked_base_fee_cap": {"sats": "1"},
                            },
                            "source": {"pubkey": SELLER, "alias": "Seller\u{7}", "sockets": "198.51.100.9:9735"},
                        }}}}}}));
                    }
                    err("unknown query")
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (m, format!("http://{addr}"))
}

/// A mainnet node with Magma's stand-in, $100,000 a bitcoin, an address at the home IP.
async fn magma_harness() -> (T, Arc<Mutex<MagmaMock>>) {
    use lightning::{Clearnet, Connectivity};
    let (m, url) = magma_mock().await;
    let mut node = allod_ln::mock::MockBackend::new();
    node.network = allod_types::Network::Bitcoin;
    let cfg = DomainConfig {
        magma_url: Some(format!("{url}/magma")),
        amboss_account_url: Some(format!("{url}/account")),
        ..Default::default()
    };
    let wallet_cfg = crate::wallet::WalletConfig {
        sync_timeout: std::time::Duration::from_millis(300),
        poll_interval: std::time::Duration::from_millis(20),
        ..Default::default()
    };
    let t = harness_with(
        cfg,
        node,
        wallet_cfg,
        async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {},
    )
    .await;
    t.wallet.reconcile().await.unwrap();
    let fiat = Arc::new(crate::FiatService::new());
    fiat.preload(crate::RateSource::Yadio, [("USD".to_string(), 100_000.0)].into()).await;
    t.svc.set_fiat(fiat);
    t.svc
        .set_connectivity(Connectivity {
            clearnet: Clearnet::Host,
            host: Some("203.0.113.7".into()),
            host_port: Some(9735),
            ..Default::default()
        })
        .await
        .unwrap();
    (t, m)
}

/// The order's state after one follow-up pass that runs now.
async fn follow(t: &T, id: i64) -> Value {
    sqlx::query("UPDATE liquidity_orders SET next_check_at = 0 WHERE id = $1")
        .bind(id)
        .execute(&t.svc.pool)
        .await
        .unwrap();
    t.svc.liquidity_upkeep().await;
    t.svc.liquidity_order_view(id).await.unwrap()
}

async fn wait_state(t: &T, id: i64, state: &str) -> Value {
    for _ in 0..100 {
        let v = t.svc.liquidity_order_view(id).await.unwrap();
        if v["state"] == state {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("order {id} never became {state}: {}", t.svc.liquidity_order_view(id).await.unwrap());
}

/// Magma may not show the account the marketplace order behind `account.liquidity.buy`
/// ("Order not found!"): the order's transaction tells it is paid, and the node's new
/// inbound channel of about its size that it is open.
#[tokio::test]
async fn a_magma_order_followed_by_its_transaction() {
    let (t, m) = magma_harness().await;
    {
        let mut mm = m.lock().unwrap();
        mm.market_hidden = true;
        mm.tx_status = "PENDING".into();
    }
    let o = t.svc.magma_buy(5_000_000, None, true).await.unwrap();
    let id = o["id"].as_i64().unwrap();
    assert_eq!(o["state"], "awaiting_payment");
    assert_eq!(follow(&t, id).await["state"], "awaiting_payment");
    // Paid from another wallet: Magma confirms the transaction.
    m.lock().unwrap().tx_status = "CONFIRMED".into();
    let o = follow(&t, id).await;
    assert_eq!((&o["state"], &o["paid_from"]), (&json!("paid"), &json!("external")));
    assert_eq!(follow(&t, id).await["state"], "paid", "no channel yet");
    let channel = |id: &str, cap: u64| allod_ln::types::Channel {
        channel_id: id.into(),
        user_channel_id: id.into(),
        counterparty_node_id: SELLER.into(),
        short_channel_id: None,
        funding_txid: Some("ab".repeat(32)),
        capacity_sat: cap,
        outbound_capacity_msat: 0,
        inbound_capacity_msat: cap * 1000,
        is_outbound: false,
        is_channel_ready: true,
        is_usable: true,
        is_announced: false,
        confirmations: Some(3),
        confirmations_required: Some(3),
        fee_base_msat: None,
        fee_ppm: None,
        cltv_expiry_delta: None,
        force_close_spend_delay: None,
        reserve_sat: 0,
        counterparty_reserve_sat: 0,
        counterparty_supports_splicing: false,
        counterparty_fee_base_msat: None,
        counterparty_fee_ppm: None,
        counterparty_cltv_expiry_delta: None,
    };
    // An old small channel is not it.
    t.node.add_channel(channel("old", 9_999));
    assert_eq!(follow(&t, id).await["state"], "paid");
    // The seller's size, below Magma's estimate (as seen: 2,585,656 sats for 3,505,826).
    t.node.add_channel(channel("magma", 3_700_000));
    let o = follow(&t, id).await;
    assert_eq!((&o["state"], &o["user_channel_id"]), (&json!("open"), &json!("magma")));

    // An earlier Allod called a paid order expired (Magma could not be asked, the invoice
    // expired): asked once more, it is followed again; an unpaid one is asked only once.
    let expire = |id: i64| {
        sqlx::query(
            "UPDATE liquidity_orders SET state = 'expired', paid_from = NULL, \
             error = 'the invoice expired before it was paid', next_check_at = 0 WHERE id = $1",
        )
        .bind(id)
        .execute(&t.svc.pool)
    };
    let paid = t.svc.magma_buy(5_000_000, None, true).await.unwrap()["id"].as_i64().unwrap();
    let unpaid = t.svc.magma_buy(5_000_000, None, true).await.unwrap()["id"].as_i64().unwrap();
    expire(paid).await.unwrap();
    expire(unpaid).await.unwrap();
    m.lock().unwrap().tx_status = "PENDING".into();
    t.svc.liquidity_upkeep().await;
    assert_eq!(t.svc.liquidity_order_view(unpaid).await.unwrap()["state"], "expired");
    assert_eq!(t.svc.liquidity_order_view(paid).await.unwrap()["state"], "expired");
    // Both were asked once; a later payment report finds neither asked again.
    m.lock().unwrap().tx_status = "CONFIRMED".into();
    t.svc.liquidity_upkeep().await;
    assert_eq!(t.svc.liquidity_order_view(paid).await.unwrap()["state"], "expired");
    // The case seen: paid, and the first look after the update finds it so.
    let revived = t.svc.magma_buy(5_000_000, None, true).await.unwrap()["id"].as_i64().unwrap();
    expire(revived).await.unwrap();
    t.svc.liquidity_upkeep().await;
    let o = t.svc.liquidity_order_view(revived).await.unwrap();
    assert_eq!(
        (&o["state"], &o["paid_from"], &o["error"]),
        (&json!("paid"), &json!("external"), &json!(null))
    );

    // A transaction Magma cancels ends the order, and says whom to ask.
    let o = t.svc.magma_buy(5_000_000, None, true).await.unwrap();
    let id = o["id"].as_i64().unwrap();
    m.lock().unwrap().tx_status = "CANCELLED".into();
    let o = follow(&t, id).await;
    assert_eq!(o["state"], "failed");
    assert!(o["error"].as_str().unwrap().contains("Magma canceled the order"), "{o}");
}

/// A node without a public channel (buying its first) cannot sign in to Amboss with its
/// key: Allod makes an anonymous Amboss account, keeps its session key, and orders for the
/// node by its address all the same. That account stays in use once made.
#[tokio::test]
async fn a_node_amboss_cannot_see_buys_through_an_anonymous_account() {
    let (t, m) = magma_harness().await;
    m.lock().unwrap().node_invisible = true;
    let o = t.svc.magma_buy(5_000_000, None, true).await.unwrap();
    assert_eq!(o["state"], "awaiting_payment");
    {
        let mm = m.lock().unwrap();
        assert_eq!((mm.logins, mm.sessions_made, mm.session_logins), (0, 1, 1));
        assert!(mm.terms, "accepted on the anonymous account");
        let uri = format!("02{}@203.0.113.7:9735", "11".repeat(32));
        assert_eq!(mm.orders[0]["connection_uri"], uri.as_str(), "still this node's channel");
    }
    assert_eq!(t.svc.secrets.read("amboss_session").unwrap().unwrap().as_str(), "sk1");
    assert_eq!(t.svc.secrets.read("amboss_api_key").unwrap().unwrap().as_str(), "amboss_k1");

    // A refused key: a new one from the same account, even once the node could sign in
    // (its orders are that account's).
    {
        let mut mm = m.lock().unwrap();
        mm.node_invisible = false;
        mm.revoked.push("amboss_k1".into());
    }
    t.svc.magma_buy(5_000_000, None, true).await.unwrap();
    let mm = m.lock().unwrap();
    assert_eq!((mm.logins, mm.sessions_made, mm.session_logins), (0, 1, 2));
    assert_eq!(mm.orders.len(), 2);
}

/// Allod signs in to Amboss with the node key, orders with the node's address, pays only
/// the confirmed amount from Main, follows the order and links it to the channel.
#[tokio::test]
async fn a_magma_channel_is_ordered_paid_and_linked() {
    use allod_ln::mock::SendBehaviour;
    let (t, m) = magma_harness().await;
    let v = t.svc.magma_view().await.unwrap();
    assert_eq!(v["mainnet"], true);
    let uri = format!("02{}@203.0.113.7:9735", "11".repeat(32));
    assert_eq!(v["connection_uri"], uri.as_str());
    assert_eq!(v["terms_accepted"], false);
    assert_eq!(v["sats_per_usd"], 675_063);
    assert_eq!(v["min_size_sat"], 3_375_315, "$5 at the price");

    // The terms first; nothing is asked of Amboss before (no login, no key).
    let e = t.svc.magma_buy(5_000_000, None, false).await.unwrap_err();
    assert!(matches!(e, DomainError::Conflict(_)), "{e}");
    assert_eq!(m.lock().unwrap().logins, 0);
    // Above what the node takes.
    let e = t.svc.magma_buy(20_000_000, None, true).await.unwrap_err();
    assert!(e.to_string().contains("at most"), "{e}");

    let before = t.wallet.balance(None).await.unwrap();
    let o = t.svc.magma_buy(5_000_000, None, true).await.unwrap();
    assert_eq!(o["state"], "awaiting_payment");
    assert_eq!(o["usd_cents"], 741, "enough cents for the size, rounded up");
    assert_eq!(o["invoice_sat"], 7_410);
    // What the seller promised, and how long the invoice may be paid, before paying.
    assert_eq!(o["lease_blocks"], 4320);
    assert_eq!(o["fee_rate_cap_ppm"], 1000);
    assert_eq!(o["base_fee_cap_sat"], 1);
    assert!(o["invoice_expires_at"].as_i64().unwrap() > 0);
    let id = o["id"].as_i64().unwrap();
    {
        let mm = m.lock().unwrap();
        assert_eq!(mm.logins, 1);
        assert!(mm.terms);
        let input = &mm.orders[0];
        assert_eq!(input["connection_uri"], uri.as_str(), "the seller connects to this address");
        assert_eq!(input["usd_cents"], "741");
        assert_eq!(input["options"]["private"], false, "the node announces itself");
        assert_eq!(input["idempotency_key"].as_str().unwrap().len(), 32);
    }
    assert_eq!(t.svc.secrets.read("amboss_api_key").unwrap().unwrap().as_str(), "amboss_k1");
    assert_eq!(t.svc.magma_view().await.unwrap()["terms_accepted"], true);

    // Main pays only the amount the owner confirmed; the hold invoice stays pending.
    assert!(t.svc.liquidity_pay(id, 7_000).await.is_err());
    *t.node.send.lock().unwrap() = SendBehaviour::Hang;
    let o = t.svc.liquidity_pay(id, 7_410).await.unwrap();
    assert_eq!(o["state"], "paying");
    let o = wait_state(&t, id, "paid").await;
    assert_eq!(o["paid_from"], "main");
    let tx = t.wallet.transaction(o["payment_tx"].as_str().unwrap()).await.unwrap();
    assert_eq!(tx.state, "PENDING");
    assert_eq!(tx.amount_msat, 7_410_000);
    assert!(before - t.wallet.balance(None).await.unwrap() >= 7_410_000);
    // Never twice.
    assert!(t.svc.liquidity_pay(id, 7_410).await.is_err());

    // The seller opens: Allod connects to it meanwhile.
    m.lock().unwrap().status = "WAITING_FOR_CHANNEL_OPEN".into();
    let o = follow(&t, id).await;
    assert_eq!(o["state"], "paid");
    assert_eq!(o["provider_status"], "WAITING_FOR_CHANNEL_OPEN");
    assert_eq!(o["seller_alias"], "Seller", "control characters dropped");
    use allod_ln::LightningBackend;
    let peers = t.node.list_peers().await.unwrap();
    assert!(peers.iter().any(|p| p.node_id == SELLER && p.address == "198.51.100.9:9735"));

    // Open at Magma, but the node has no channel and the payment is pending: wait.
    m.lock().unwrap().status = "VALID_CHANNEL_OPENING".into();
    assert_eq!(follow(&t, id).await["state"], "paid");
    let channel = |id: &str, peer: &str, cap: u64| allod_ln::types::Channel {
        channel_id: id.into(),
        user_channel_id: id.into(),
        counterparty_node_id: peer.into(),
        short_channel_id: None,
        funding_txid: Some("ab".repeat(32)),
        capacity_sat: cap,
        outbound_capacity_msat: 0,
        inbound_capacity_msat: cap * 1000,
        is_outbound: false,
        is_channel_ready: true,
        is_usable: true,
        is_announced: true,
        confirmations: Some(3),
        confirmations_required: Some(3),
        fee_base_msat: None,
        fee_ppm: None,
        cltv_expiry_delta: None,
        force_close_spend_delay: None,
        reserve_sat: 0,
        counterparty_reserve_sat: 0,
        counterparty_supports_splicing: false,
        counterparty_fee_base_msat: None,
        counterparty_fee_ppm: None,
        counterparty_cltv_expiry_delta: None,
    };
    t.node.add_channel(channel(
        "other",
        "03bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        5_000_000,
    ));
    t.node.add_channel(channel("magma", SELLER, 5_002_216));
    // Magma cannot make the purchase successful while Main's hold payment is still pending.
    // The channel is visible, but payment settlement remains the source of truth.
    let o = follow(&t, id).await;
    assert_eq!(o["state"], "paid");
    assert!(o["user_channel_id"].is_null());
    assert_eq!(o["lease_blocks"], 4320);
    // The payment is the node's to settle: still pending here.
    let tx = t.wallet.transaction(o["payment_tx"].as_str().unwrap()).await.unwrap();
    assert_eq!(tx.state, "PENDING");
    assert_eq!(m.lock().unwrap().orders.len(), 1, "ordered once");
}

/// A seller that never opens: the order ends, and Main's payment comes back only when the
/// node says it failed. A refused key is made anew.
#[tokio::test]
async fn a_failed_magma_order_leaves_the_payment_to_the_node() {
    use allod_ln::mock::SendBehaviour;
    let (t, m) = magma_harness().await;
    let o = t.svc.magma_buy(4_000_000, Some(true), true).await.unwrap();
    let id = o["id"].as_i64().unwrap();
    assert_eq!(m.lock().unwrap().orders[0]["options"]["private"], true);
    *t.node.send.lock().unwrap() = SendBehaviour::Hang;
    let balance = t.wallet.balance(None).await.unwrap();
    let sats = o["invoice_sat"].as_u64().unwrap();
    t.svc.liquidity_pay(id, sats).await.unwrap();
    let o = wait_state(&t, id, "paid").await;

    // Amboss refuses the key: Allod signs in again and goes on.
    {
        let mut mm = m.lock().unwrap();
        mm.revoked.push("amboss_k1".into());
        mm.status = "SELLER_FAILED_TO_OPEN_CHANNEL".into();
    }
    let o2 = follow(&t, id).await;
    assert_eq!(o2["state"], "failed");
    assert!(o2["error"].as_str().unwrap().contains("did not open"), "{o2}");
    assert_eq!(m.lock().unwrap().keys.len(), 2);
    assert_eq!(t.svc.secrets.read("amboss_api_key").unwrap().unwrap().as_str(), "amboss_k2");

    // The sats stay reserved until the node fails the payment (the hold invoice canceled).
    let tx = t.wallet.transaction(o["payment_tx"].as_str().unwrap()).await.unwrap();
    assert_eq!(tx.state, "PENDING");
    assert!(t.wallet.balance(None).await.unwrap() < balance);
    t.node.complete(tx.ln_payment_id.as_deref().unwrap(), false, 0);
    t.wallet.reconcile().await.unwrap();
    assert_eq!(t.wallet.balance(None).await.unwrap(), balance);
}

/// A node buying its first channel cannot pay from Main: the owner pays the invoice from
/// another wallet, Allod learns it from Magma and follows the order without touching Main.
#[tokio::test]
async fn a_magma_order_paid_from_another_wallet() {
    let (t, m) = magma_harness().await;
    let v = t.svc.magma_view().await.unwrap();
    assert_eq!(v["outbound_sat"], 0, "no channels yet");
    assert_eq!(v["dollar_sat"], 1_000, "$1 at $100,000 a bitcoin");
    assert!(v["main_balance_sat"].as_i64().is_some());
    let balance = t.wallet.balance(None).await.unwrap();
    let o = t.svc.magma_buy(5_000_000, None, true).await.unwrap();
    let id = o["id"].as_i64().unwrap();
    // Still unpaid at Magma: nothing changes.
    let o = follow(&t, id).await;
    assert_eq!(o["state"], "awaiting_payment");
    assert!(o["paid_from"].is_null());

    // The other wallet's payment is held: paid, and Main pays nothing.
    m.lock().unwrap().status = "WAITING_FOR_CHANNEL_OPEN".into();
    let o = follow(&t, id).await;
    assert_eq!(o["state"], "paid");
    assert_eq!(o["paid_from"], "external");
    assert!(o["payment_tx"].is_null());
    assert!(t.svc.liquidity_pay(id, o["invoice_sat"].as_u64().unwrap()).await.is_err());
    assert_eq!(t.wallet.balance(None).await.unwrap(), balance);

    // Open at Magma: no Main payment to wait for, Magma's word stands.
    m.lock().unwrap().status = "VALID_CHANNEL_OPENING".into();
    let o = follow(&t, id).await;
    assert_eq!(o["state"], "open");
    assert_eq!(t.wallet.balance(None).await.unwrap(), balance);

    // Paid elsewhere just before the owner pressed "Pay from Main": Main sends nothing.
    m.lock().unwrap().status = "WAITING_FOR_BUYER_PAYMENT".into();
    let o = t.svc.magma_buy(4_000_000, None, true).await.unwrap();
    let id = o["id"].as_i64().unwrap();
    m.lock().unwrap().status = "WAITING_FOR_CHANNEL_OPEN".into();
    let o = t.svc.liquidity_pay(id, o["invoice_sat"].as_u64().unwrap()).await.unwrap();
    assert_eq!(o["state"], "paid");
    assert_eq!(o["paid_from"], "external");
    assert_eq!(t.wallet.balance(None).await.unwrap(), balance);

    // A seller that fails: the order ends; the other wallet's hold invoice is canceled.
    m.lock().unwrap().status = "SELLER_FAILED_TO_OPEN_CHANNEL".into();
    let o = follow(&t, id).await;
    assert_eq!(o["state"], "failed");
    assert!(o["error"].as_str().unwrap().contains("the wallet that paid"), "{o}");
}

/// An invoice that asks more than the order's dollars is never paid; a private node
/// cannot order (the seller could not connect).
#[tokio::test]
async fn magma_refuses_a_dear_invoice_and_a_private_node() {
    use lightning::Connectivity;
    let (t, m) = magma_harness().await;
    m.lock().unwrap().invoice_sats = 50_000;
    let e = t.svc.magma_buy(4_000_000, None, true).await.unwrap_err();
    assert!(e.to_string().contains("more than the exchange rate allows"), "{e}");
    let orders = t.svc.liquidity_orders().await.unwrap();
    assert_eq!(orders[0]["state"], "failed");
    assert!(t.svc.liquidity_pay(orders[0]["id"].as_i64().unwrap(), 50_000).await.is_err());

    t.svc.set_connectivity(Connectivity::default()).await.unwrap();
    let v = t.svc.magma_view().await.unwrap();
    assert!(v["connection_uri"].is_null());
    assert!(v["connection_error"].as_str().unwrap().contains("private"));
    let e = t.svc.magma_buy(4_000_000, None, true).await.unwrap_err();
    assert!(e.to_string().contains("Connectivity"), "{e}");
    assert_eq!(m.lock().unwrap().orders.len(), 1);
}

/// Off mainnet there is nothing to buy.
#[tokio::test]
async fn magma_is_mainnet_only() {
    let (m, url) = magma_mock().await;
    let cfg = DomainConfig {
        magma_url: Some(format!("{url}/magma")),
        amboss_account_url: Some(format!("{url}/account")),
        ..Default::default()
    };
    let t = harness(cfg, async |_: &Db, _: &SecretStore, _: &Arc<AppService>| {}).await;
    assert_eq!(t.svc.magma_view().await.unwrap()["mainnet"], false);
    let e = t.svc.magma_buy(4_000_000, None, true).await.unwrap_err();
    assert!(e.to_string().contains("mainnet"), "{e}");
    assert_eq!(m.lock().unwrap().logins, 0);
}
