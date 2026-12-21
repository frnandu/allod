//! `allod-chain-proxy`: see the library. Runs inside the ldk-server container, between
//! ldk-server and bitcoind. Configured by environment only, so the RPC password never
//! appears in the process list:
//!
//! - `CHAIN_PROXY_UPSTREAM`: bitcoind's RPC, `host:port` or `http://host:port/`
//! - `CHAIN_PROXY_RPC_USER`, `CHAIN_PROXY_RPC_PASS`: its credentials, which ldk-server
//!   also uses towards the proxy
//! - `CHAIN_PROXY_RPC_BEARER=1`: send the password as `Authorization: Bearer` to bitcoind
//!   (a node that takes a hex token instead of a user and password)
//! - `CHAIN_PROXY_REST_UPSTREAM`: bitcoind's REST, when not on the RPC's address
//! - `CHAIN_PROXY_LISTEN` (`127.0.0.1:8331`), `CHAIN_PROXY_POLL_MS` (1000),
//!   `CHAIN_PROXY_TIMEOUT_SECS` (900), `CHAIN_PROXY_LOG` (`info`)

use std::time::Duration;

use allod_chain_proxy::{router, Config, Proxy};

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn url(addr: String) -> String {
    if addr.starts_with("http://") || addr.starts_with("https://") {
        addr
    } else {
        format!("http://{addr}/")
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("CHAIN_PROXY_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .init();
    let (Some(upstream), Some(user), Some(pass)) =
        (var("CHAIN_PROXY_UPSTREAM"), var("CHAIN_PROXY_RPC_USER"), var("CHAIN_PROXY_RPC_PASS"))
    else {
        eprintln!(
            "CHAIN_PROXY_UPSTREAM, CHAIN_PROXY_RPC_USER and CHAIN_PROXY_RPC_PASS are required"
        );
        std::process::exit(2);
    };
    let number =
        |name: &str, default: u64| var(name).and_then(|v| v.parse().ok()).unwrap_or(default);
    let cfg = Config {
        upstream: url(upstream),
        rest_upstream: var("CHAIN_PROXY_REST_UPSTREAM")
            .map(|a| url(a).trim_end_matches('/').to_string()),
        user,
        pass,
        bearer: var("CHAIN_PROXY_RPC_BEARER").is_some_and(|v| v == "1" || v == "true"),
        poll: Duration::from_millis(number("CHAIN_PROXY_POLL_MS", 1_000)),
        timeout: Duration::from_secs(number("CHAIN_PROXY_TIMEOUT_SECS", 900)),
        stale_after: allod_chain_proxy::STALE_AFTER,
    };
    let listen = var("CHAIN_PROXY_LISTEN").unwrap_or_else(|| "127.0.0.1:8331".into());
    let listener = match tokio::net::TcpListener::bind(&listen).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("cannot listen on {listen}: {e}");
            std::process::exit(1);
        }
    };
    let proxy = Proxy::new(cfg);
    tokio::spawn(proxy.clone().follow());
    tracing::info!("answering bitcoind's chain calls for ldk-server on {listen}");
    if let Err(e) = axum::serve(listener, router(proxy)).await {
        eprintln!("serving: {e}");
        std::process::exit(1);
    }
}
