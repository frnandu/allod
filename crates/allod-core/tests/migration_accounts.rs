//! Migration 0035 (connections belong to an account): a database with an account,
//! isolated connections holding funds and budgets, and a plain connection keeps every
//! balance, budget, scope, key and name, and the ledger check passes before and after.

use std::sync::Arc;

use allod_core::apps::{AppService, Visibility};
use allod_core::wallet::{ledger, WalletConfig};
use allod_core::Wallet;
use allod_keys::NostrKeys;
use allod_ln::mock::MockBackend;
use allod_ln::LightningBackend;
use sqlx::migrate::Migrator;
use sqlx::{AnyPool, Row};

static MIGRATOR: Migrator = sqlx::migrate!("../allod-db/migrations/sqlite");

/// The new migration's version: everything before it is the old schema.
const VERSION: i64 = 35;

async fn insert_app(
    pool: &AnyPool,
    name: &str,
    kind: &str,
    isolated: bool,
    scopes: &[&str],
    budget: i64,
) -> i64 {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO apps (name, kind, app_pubkey, isolated, max_amount_msat, budget_renewal, \
         relay_urls, expires_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 'monthly', '[\"wss://relay.example\"]', 4000000000, 1, 1) \
         RETURNING id",
    )
    .bind(name)
    .bind(kind)
    .bind(format!("{:0>64}", name.len().to_string() + name))
    .bind(isolated)
    .bind(budget)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE apps SET wallet_pubkey = $1 WHERE id = $2")
        .bind(format!("w{id:0>63}"))
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    for s in scopes {
        sqlx::query("INSERT INTO app_permissions (app_id, scope, created_at) VALUES ($1, $2, 1)")
            .bind(id)
            .bind(s)
            .execute(pool)
            .await
            .unwrap();
    }
    id
}

/// Funds `id`'s wallet from Main and records a settled payment of `spent` by it, the way
/// the wallet books them.
async fn fund_and_spend(pool: &AnyPool, id: i64, funds: i64, spent: i64, now: i64) {
    let mut c = pool.acquire().await.unwrap();
    let code = ledger::app_wallet(id);
    ledger::post(&mut c, "transfer", None, "fund", &[(ledger::MAIN, -funds), (&code, funds)], 1)
        .await
        .unwrap();
    let tx: i64 = sqlx::query_scalar(
        "INSERT INTO transactions (public_id, app_id, direction, payment_type, state, amount_msat, \
         created_at, updated_at, settled_at) \
         VALUES ($1, $2, 'outgoing', 'bolt11', 'SETTLED', $3, $4, $4, $4) RETURNING id",
    )
    .bind(format!("tx-{id}"))
    .bind(id)
    .bind(spent)
    .bind(now)
    .fetch_one(&mut *c)
    .await
    .unwrap();
    ledger::post(
        &mut c,
        "payment_settle",
        Some(tx),
        "paid",
        &[(&code, -spent), (ledger::EXTERNAL, spent)],
        now,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn isolated_connections_become_accounts_and_nothing_moves() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("allod.db").display());
    let sqlite = sqlx::SqlitePool::connect(&url).await.unwrap();
    let old = Migrator {
        migrations: MIGRATOR
            .iter()
            .filter(|m| m.version < VERSION)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..Migrator::DEFAULT
    };
    old.run(&sqlite).await.unwrap();

    let pool = allod_db::Db::any_pool(&url).await.unwrap();
    let now = allod_core::wallet::now();
    let account = insert_app(&pool, "kid", "account", true, &["get_balance"], 0).await;
    sqlx::query("UPDATE apps SET lud16_username = 'kid' WHERE id = $1")
        .bind(account)
        .execute(&pool)
        .await
        .unwrap();
    let iso = insert_app(&pool, "iso", "connection", true, &["pay_invoice"], 50_000).await;
    let plain = insert_app(&pool, "plain", "connection", false, &["sign_message"], 30_000).await;
    // An isolated connection made by another one, through `create_connection`.
    let child = insert_app(&pool, "child", "connection", true, &["get_balance"], 0).await;
    sqlx::query("UPDATE apps SET created_by_app_id = $1 WHERE id = $2")
        .bind(plain)
        .bind(child)
        .execute(&pool)
        .await
        .unwrap();
    fund_and_spend(&pool, account, 100_000, 1_000, now).await;
    fund_and_spend(&pool, iso, 80_000, 20_000, now).await;
    let mut c = pool.acquire().await.unwrap();
    assert!(ledger::check(&mut c).await.unwrap().is_empty());
    let kinds_before = ledger::kind_total(&mut c, "wallet", None).await.unwrap();
    drop(c);

    MIGRATOR.run(&sqlite).await.unwrap();

    let node = Arc::new(MockBackend::new());
    let wallet =
        Wallet::new(pool.clone(), node as Arc<dyn LightningBackend>, WalletConfig::default());
    let phrase = allod_keys::RecoveryPhrase::generate().unwrap();
    let keys = Arc::new(NostrKeys::from_phrase(&phrase).unwrap());
    let apps = AppService::new(pool.clone(), keys, vec!["wss://relay.example".into()], vec![]);
    assert!(wallet.ledger_check().await.unwrap().is_empty(), "ledger check after");
    let mut c = pool.acquire().await.unwrap();
    assert_eq!(ledger::kind_total(&mut c, "wallet", None).await.unwrap(), kinds_before);
    drop(c);

    // The account keeps its row, key, name and balance; it is its own wallet.
    let a = apps.get(account).await.unwrap();
    assert!(a.is_account() && a.has_key());
    assert_eq!((a.account_id, a.lud16_username.as_deref()), (Some(account), Some("kid")));
    assert_eq!(wallet.app_balance(Some(account)).await.unwrap(), 99_000);

    // The isolated connections are accounts now, same id and ledger wallet, holding their
    // one connection unchanged.
    for (id, balance, budget, scope) in
        [(iso, 60_000, Some((50_000, 20_000)), "pay_invoice"), (child, 0, None, "get_balance")]
    {
        let app = apps.get(id).await.unwrap();
        assert!(app.is_account(), "{} became an account", app.name);
        assert_eq!(app.account_id, Some(id));
        assert_eq!(app.visibility(), Visibility::Account(id));
        assert_eq!(app.scopes, [scope]);
        assert_eq!(app.wallet_pubkey, Some(format!("w{id:0>63}")), "the client keeps working");
        assert_eq!(app.expires_at, Some(4_000_000_000));
        assert_eq!(app.relay_urls.as_deref(), Some(&["wss://relay.example".to_string()][..]));
        assert_eq!(wallet.app_balance(Some(id)).await.unwrap(), balance);
        let b = wallet.budget(id).await.unwrap().map(|b| (b.total_budget, b.used_budget));
        assert_eq!(b, budget);
    }
    // Made by `plain`: listed under it on the Accounts page.
    assert_eq!(apps.get(child).await.unwrap().created_by_app_id, Some(plain));
    let accounts: Vec<i64> = apps.list_accounts().await.unwrap().iter().map(|a| a.id).collect();
    assert_eq!(accounts, [account, iso, child]);

    // The plain connection belongs to Main and keeps its budget and scopes.
    let p = apps.get(plain).await.unwrap();
    assert_eq!((p.kind.as_str(), p.account_id), ("connection", None));
    assert_eq!(p.scopes, ["sign_message"]);
    assert_eq!(p.max_amount_msat, 30_000);

    // Nothing reads the old column any more: it is gone.
    let cols: Vec<String> = sqlx::query("SELECT name FROM pragma_table_info('apps')")
        .fetch_all(&pool)
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert!(!cols.iter().any(|c| c == "isolated") && cols.iter().any(|c| c == "account_id"));
}
