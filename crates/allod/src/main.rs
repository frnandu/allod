//! `allod` binary: daemon and CLI.

mod config;

use std::future::IntoFuture;
use std::time::Duration;

use allod_api::{AppState, AuthState, LdkSource};
use allod_types::DeploymentInfo;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use config::{Config, ConfigArgs, LogFormat};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "allod", version, about = "Allod Lightning wallet service")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the daemon.
    Serve(Box<ConfigArgs>),
    /// Headless first-run setup (SPEC §3.2). The owner key becomes the first owner.
    Setup {
        /// Owner key (hex or npub) that will log in to the web UI.
        #[arg(long)]
        owner: String,
        /// Restore from this recovery phrase file instead of creating a new phrase.
        #[arg(long)]
        restore_file: Option<std::path::PathBuf>,
        /// With --restore-file: block height of the wallet's first transaction.
        #[arg(long)]
        birthday_height: Option<u32>,
        /// New phrase: also mix in six-sided dice throws typed on stdin (50 for 128 bits).
        #[arg(long, conflicts_with_all = ["restore_file", "coins"])]
        dice: bool,
        /// New phrase: also mix in coin throws (H/T) typed on stdin (128 for 128 bits).
        #[arg(long, conflicts_with = "restore_file")]
        coins: bool,
        /// New phrase: also mix in this file (for example bytes from another machine's
        /// random number generator); its SHA-256 is the client's random part.
        #[arg(long, conflicts_with = "restore_file")]
        entropy_file: Option<std::path::PathBuf>,
        /// Standalone mode: ldk-server TLS certificate (PEM) file.
        #[arg(long)]
        ldk_cert: Option<std::path::PathBuf>,
        /// Standalone mode: ldk-server macaroon file.
        #[arg(long)]
        ldk_macaroon: Option<std::path::PathBuf>,
        #[command(flatten)]
        config: Box<ConfigArgs>,
    },
    /// Print one-click browser link authorized to initialize this instance.
    SetupLink {
        /// Public base URL. Defaults to ALLOD_PUBLIC_URL or local listen address.
        #[arg(long)]
        base_url: Option<String>,
        /// Invalidate every previously printed setup link.
        #[arg(long)]
        rotate: bool,
        #[command(flatten)]
        config: Box<ConfigArgs>,
    },
    /// Manage the Nostr keys that may log in to the web UI. Run on the host; this is
    /// also the recovery path when an owner key is lost (SPEC §11.1).
    Owner {
        #[command(subcommand)]
        action: OwnerAction,
        #[command(flatten)]
        config: Box<ConfigArgs>,
    },
    /// Exit 0 when a local Allod answers /api/health with a status other than
    /// "down". Used by container health checks.
    Healthcheck {
        /// Address of the Allod HTTP server.
        #[arg(long, env = "ALLOD_LISTEN", default_value = config::DEFAULT_LISTEN)]
        listen: std::net::SocketAddr,
    },
    /// Allod releases published on Nostr (used by the VPS installer).
    Release {
        #[command(subcommand)]
        action: ReleaseAction,
    },
    /// Updates installed from the web UI (used by the Archipelago image).
    SelfUpdate {
        #[command(subcommand)]
        action: SelfUpdateAction,
    },
}

#[derive(Debug, Subcommand)]
enum ReleaseAction {
    /// Find the newest signed release (or --version) on the relays and download its
    /// files from any Blossom server that has them, each checked against its signed
    /// sha256. Prints the version on stdout.
    Fetch {
        /// Directory to write the files to.
        #[arg(long)]
        out: std::path::PathBuf,
        /// Key that signs the releases (hex or npub).
        #[arg(long, default_value = allod_core::release::ALLOD_PUBLISHER)]
        publisher: String,
        /// Application identifier.
        #[arg(long, default_value = allod_core::release::ALLOD_APP)]
        app: String,
        /// Release channel: main or nightly.
        #[arg(long, default_value = "main")]
        channel: String,
        /// An exact version instead of the newest.
        #[arg(long)]
        version: Option<String>,
        /// File to download: exact name, or a prefix ending in `*` (repeatable; default all).
        #[arg(long = "file")]
        files: Vec<String>,
        /// Relay to read (repeatable; replaces the defaults).
        #[arg(long = "relay")]
        relays: Vec<String>,
        /// Blossom server to try after the publisher's own list (repeatable; replaces
        /// the defaults).
        #[arg(long = "blossom")]
        blossom: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum SelfUpdateAction {
    /// Start the services: those of an update installed from the web UI after checking it
    /// again, else the image's own. Replaces this process.
    Exec,
}

#[derive(Debug, Subcommand)]
enum OwnerAction {
    /// Add an owner (hex pubkey or npub).
    Add {
        pubkey: String,
        #[arg(long, default_value = "")]
        label: String,
    },
    /// List owners.
    List,
    /// Remove an owner (never the last one).
    Remove { pubkey: String },
}

fn main() -> Result<()> {
    drop_empty_env();
    let cli = Cli::parse();
    let runtime = tokio::runtime::Runtime::new()?;
    match cli.command {
        Command::Serve(args) => {
            let config = Config::load(*args)?;
            init_tracing(&config);
            runtime.block_on(serve(config))
        }
        Command::Setup {
            owner,
            restore_file,
            birthday_height,
            dice,
            coins,
            entropy_file,
            ldk_cert,
            ldk_macaroon,
            config,
        } => {
            let config = Config::load(*config)?;
            let throws = if dice {
                Some(allod_keys::entropy::ThrowKind::D6)
            } else if coins {
                Some(allod_keys::entropy::ThrowKind::Coin)
            } else {
                None
            };
            let client_entropy = cli_client_entropy(throws, entropy_file.as_deref())?;
            runtime.block_on(setup_cli(
                config,
                owner,
                restore_file,
                birthday_height,
                client_entropy,
                ldk_cert,
                ldk_macaroon,
            ))
        }
        Command::SetupLink { base_url, rotate, config } => {
            let config = Config::load(*config)?;
            runtime.block_on(setup_link(config, base_url, rotate))
        }
        Command::Owner { action, config } => {
            let config = Config::load(*config)?;
            runtime.block_on(owner(config, action))
        }
        Command::Healthcheck { listen } => runtime.block_on(healthcheck(listen)),
        Command::Release { action } => runtime.block_on(release(action)),
        Command::SelfUpdate { action: SelfUpdateAction::Exec } => {
            let command = runtime.block_on(self_update_command());
            drop(runtime);
            use std::os::unix::process::CommandExt;
            let mut command = command;
            Err(command.exec()).context("start the services")
        }
    }
}

async fn self_update_command() -> std::process::Command {
    use allod_core::self_update::{environment, prepare, Config, RUN_SCRIPT};
    cli_tracing();
    let image = std::path::Path::new("/");
    let launch = match Config::from_env() {
        Some(cfg) => prepare(&cfg).await.map(|launch| (cfg, launch)),
        None => None,
    };
    let Some((cfg, launch)) = launch else {
        return std::process::Command::new(image.join(RUN_SCRIPT));
    };
    tracing::info!("starting version {} (image {})", launch.version, cfg.image_version);
    let mut command = std::process::Command::new(launch.root.join(RUN_SCRIPT));
    for (name, value) in environment(&cfg, &launch, image, &std::env::vars().collect()) {
        match value {
            Some(v) => command.env(name, v),
            None => command.env_remove(name),
        };
    }
    command
}

/// Progress on stderr; stdout stays free for results.
fn cli_tracing() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("ALLOD_LOG")
                .unwrap_or_else(|_| EnvFilter::new("info,nostr_relay_pool=warn,nostr_sdk=warn")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .without_time()
        .with_target(false)
        .init();
}

async fn release(action: ReleaseAction) -> Result<()> {
    use allod_core::release::{fetch_to_dir, FetchOptions, DEFAULT_BLOSSOM, DEFAULT_RELAYS};
    let ReleaseAction::Fetch { out, publisher, app, channel, version, files, relays, blossom } =
        action;
    cli_tracing(); // stdout carries only the version, for scripts
    let or_defaults = |given: Vec<String>, defaults: &[&str]| {
        if given.is_empty() {
            defaults.iter().map(|s| s.to_string()).collect()
        } else {
            given
        }
    };
    let opts = FetchOptions {
        publisher,
        app,
        channel,
        version,
        relays: or_defaults(relays, DEFAULT_RELAYS),
        blossom: or_defaults(blossom, DEFAULT_BLOSSOM),
        files,
        out,
    };
    let release = fetch_to_dir(&opts).await.map_err(anyhow::Error::msg)?;
    println!("{}", release.version);
    Ok(())
}

async fn setup_link(config: Config, base_url: Option<String>, rotate: bool) -> Result<()> {
    if config.database_url.starts_with("sqlite:") {
        std::fs::create_dir_all(&config.data_dir)?;
    }
    let db = allod_db::Db::connect(&config.database_url).await.context("open database")?;
    let setup = setup_service(&config, db.clone()).await?;
    let token = if rotate { setup.rotate_bootstrap_token()? } else { setup.bootstrap_token()? };
    let local = if config.listen.ip().is_unspecified() {
        format!("http://127.0.0.1:{}", config.listen.port())
    } else {
        format!("http://{}", config.listen)
    };
    let base = base_url
        .or_else(|| config.public_url.clone())
        .unwrap_or(local)
        .trim_end_matches('/')
        .to_string();
    let url = format!("{base}/#setup={}", token.as_str());
    println!("Open this one-time setup link:\n\n{url}\n");
    println!(
        "Link is invalidated after restored setup or generated recovery-phrase verification. \
         Use --rotate before setup to replace it."
    );
    db.close().await;
    Ok(())
}

/// What `GET /api/info` reports as the running version: the image's release tag or
/// nightly name (`ALLOD_BUILD_VERSION`, set when CI builds the image), else the crate
/// version (local and development builds).
fn build_version() -> String {
    std::env::var("ALLOD_BUILD_VERSION")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// Compose and platform templates pass optional settings as empty strings
/// (`ALLOD_PUBLIC_URL=`). Treat those as unset instead of as invalid values.
/// Runs before any thread is spawned.
fn drop_empty_env() {
    let empty: Vec<_> = std::env::vars_os()
        .filter(|(k, v)| k.to_string_lossy().starts_with("ALLOD_") && v.is_empty())
        .map(|(k, _)| k)
        .collect();
    for key in empty {
        std::env::remove_var(key);
    }
}

fn init_tracing(config: &Config) {
    let filter = EnvFilter::try_new(&config.log).unwrap_or_else(|_| EnvFilter::new("info"));
    use std::io::IsTerminal;
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr);
    match config.log_format {
        LogFormat::Json => builder.json().init(),
        LogFormat::Text => builder.init(),
    }
}

async fn serve(config: Config) -> Result<()> {
    if config.database_url.starts_with("sqlite:") {
        std::fs::create_dir_all(&config.data_dir)
            .with_context(|| format!("create data dir {}", config.data_dir.display()))?;
    }
    let instance_lock = allod_db::Db::instance_lock(&config.database_url)
        .await
        .context("acquire database instance lock")?;
    let db = allod_db::Db::connect(&config.database_url).await.context("open database")?;
    tracing::info!(backend = db.backend_name(), "database ready");
    let audit_pruner = spawn_audit_pruner(db.clone());

    let setup = std::sync::Arc::new(setup_service(&config, db.clone()).await?);
    if config.dev_auto_setup && !setup.is_complete() {
        let owner = config.dev_owner_pubkey.as_deref().unwrap_or_default();
        let owner = allod_api::normalize_pubkey(owner).map_err(|e| anyhow::anyhow!(e.message))?;
        setup
            .run(allod_core::SetupRequest::Create, &owner, unix_now())
            .await
            .context("dev auto-setup")?;
        tracing::warn!(%owner, "ALLOD_DEV_AUTO_SETUP: setup completed with a new recovery phrase");
    }
    spawn_provisioning(setup.clone());
    spawn_sync_sampler(setup.clone());

    // Explicit credential files (ALLOD_LDK_SERVER_*) override what setup stored.
    let overrides = match (
        &config.ldk_server_address,
        &config.ldk_server_cert_file,
        &config.ldk_server_macaroon_file,
    ) {
        (Some(a), Some(c), Some(m)) => Some((a.clone(), c.clone(), m.clone())),
        _ => None,
    };
    let ldk = LdkSource::new(overrides, Some(setup.clone()), config.lsps2_lsp.clone())
        .with_lsps2_active_file(
            (config.mode == allod_types::DeploymentMode::Managed)
                .then(|| config.handoff_dir.join(allod_core::domains::lsps2::ACTIVE_FILE)),
        );
    check_network(&config, &ldk).await?;
    if config.skip_backup_check {
        tracing::warn!(
            "ALLOD_SKIP_BACKUP_CHECK: setup lets the owner skip the recovery phrase check"
        );
    }

    let mut state = AppState {
        version: build_version(),
        db: db.clone(),
        ldk,
        deployment: DeploymentInfo {
            mode: config.mode,
            platform: config.platform,
            chain_mode: config.chain,
            node_explorer_url: config.node_explorer_url.clone(),
            skip_backup_check: config.skip_backup_check,
            archipelago_signer_setup: !config.archipelago_setup_pubkeys.is_empty(),
            archipelago_phrase: None,
        },
        auth: std::sync::Arc::new(AuthState::new()),
        public_url: config.public_url.clone(),
        setup,
        trusted_setup_proxy: config
            .trusted_setup_proxy
            .clone()
            .map(|host| std::sync::Arc::new(allod_api::TrustedSetupProxy::new(host))),
        archipelago_setup_pubkeys: config.archipelago_setup_pubkeys.clone(),
        fiat: std::sync::Arc::new(allod_core::FiatService::new()),
        wallet: Default::default(),
        apps: Default::default(),
        contacts: Default::default(),
        push: Default::default(),
        // For the stack's own bitcoind, which runs the helper: the bundled one, or the
        // standby one (the fast sync routes offer it once the node uses it).
        fast_sync: config
            .control_dir
            .clone()
            .filter(|_| {
                matches!(
                    config.chain,
                    Some(allod_types::ChainMode::Bundled)
                        | Some(allod_types::ChainMode::BundledRest)
                ) || config.standby_bitcoind.is_some()
            })
            .map(|d| {
                std::sync::Arc::new(
                    allod_core::fastsync::FastSync::new(d)
                        .with_local_url(config.fastsync_url.clone()),
                )
            }),
        host_network: config
            .host_network_socket
            .clone()
            .map(|s| std::sync::Arc::new(allod_core::hostnet::HostNetwork::new(s))),
        updates: Some(allod_core::self_update::Updates::new(
            allod_core::self_update::Installer::from_env(),
            allod_core::self_update::Source::from_env(),
            build_version(),
        )),
        chain_source: (config.mode == allod_types::DeploymentMode::Managed).then(|| {
            std::sync::Arc::new(allod_core::chain_source::ChainSourceStore::new(
                config.handoff_dir.clone(),
            ))
        }),
        public_name: None,
        domains: None,
        gossip: std::sync::Arc::new(allod_api::GossipMonitor::new(
            config.gossip_sidecar_url.clone(),
        )),
    };
    if let (Some(store), Some(dir)) = (state.chain_source.clone(), config.gossip_dir.clone()) {
        tokio::spawn(async move { store.keep_gossip_copy(&dir).await });
    }
    // Domains first: they take over an older single public name before the public
    // name service rewrites its settings.
    state.domains = Some(domain_service(&config, &state).await?);
    state.public_name = Some(public_name_service(&config, &state).await?);
    let contacts = allod_nwc::contacts::Contacts::new(config.profile_relays.clone());
    let contacts = if config.network == Some(allod_types::Network::Regtest) {
        contacts.allow_private_relays()
    } else {
        contacts
    };
    let _ = state.contacts.set(std::sync::Arc::new(contacts));
    spawn_contacts_prefetch(&state);
    spawn_account_pictures_refresh(&state);
    spawn_standby_probe(&state);
    spawn_wallet(&config, &state).await?;
    allod_api::note_first_version(&state).await.context("note the first version")?;

    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("bind {}", config.listen))?;
    tracing::info!(
        listen = %config.listen,
        mode = %config.mode,
        handoff_dir = %config.handoff_dir.display(),
        public_url = config.public_url.as_deref().unwrap_or("-"),
        "allod listening"
    );
    let updates = state.updates.clone();
    let restart = async move {
        match updates {
            Some(u) => u.restart_requested().await,
            None => std::future::pending().await,
        }
    };
    let (stopping, stopped) = tokio::sync::oneshot::channel();
    let mut restarting = false;
    let server = axum::serve(
        listener,
        allod_api::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        let _ = stopped.await;
    });
    let mut server = std::pin::pin!(server.into_future());
    tokio::select! {
        result = &mut server => result?,
        _ = shutdown_signal() => {
            let _ = stopping.send(());
            server.await?;
        }
        _ = restart => {
            restarting = true;
            tracing::info!("restarting into the update");
            let _ = stopping.send(());
            // Open pages hold event streams that would never end.
            let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
        }
    }
    audit_pruner.abort();
    db.close().await;
    drop(instance_lock);
    tracing::info!("allod stopped");
    if restarting {
        std::process::exit(allod_core::self_update::RESTART_EXIT);
    }
    Ok(())
}

/// Public name for Lightning addresses (SPEC §12.1): reconciles DNS in the background.
async fn public_name_service(
    config: &Config,
    state: &AppState,
) -> Result<std::sync::Arc<allod_core::PublicNameService>> {
    let svc = allod_core::PublicNameService::load(
        state.db.clone(),
        allod_keys::SecretStore::new(config.data_dir.join("secrets")),
        allod_core::PublicNameConfig {
            twelve_cash_url: config.twelve_cash_url.clone(),
            clank_url: config.clank_url.clone(),
            zeus_url: config.zeus_url.clone(),
            // Local test services on regtest speak plain http (and any network is fine there).
            lnurl_http: config.network == Some(allod_types::Network::Regtest),
        },
        state.wallet.clone(),
        state.apps.clone(),
    )
    .await
    .context("load public name settings")?;
    svc.start();
    Ok(svc)
}

/// Domains, DNS providers, gateways and addresses (SPEC §12.1, §12.7, §12.8).
async fn domain_service(
    config: &Config,
    state: &AppState,
) -> Result<std::sync::Arc<allod_core::DomainService>> {
    let pool = allod_db::Db::any_pool(&config.database_url).await.context("open database")?;
    let svc = allod_core::DomainService::load(
        state.db.clone(),
        pool,
        allod_keys::SecretStore::new(config.data_dir.join("secrets")),
        allod_core::DomainConfig {
            env_public_url: config.public_url.clone(),
            tls_check_addr: config.tls_check_addr.clone(),
            njalla_url: None,
            desec_url: None,
            lnurl_http: config.network == Some(allod_types::Network::Regtest),
            tunnel_dir: config.tunnel_dir.clone(),
            handoff_dir: (config.mode == allod_types::DeploymentMode::Managed)
                .then(|| config.handoff_dir.clone()),
            tor_dir: config.tor_dir.clone(),
            tor_proxy: config.tor_proxy.clone(),
            lightning_host_port: config.lightning_host_port,
            env_announce: config.announce_addresses.clone(),
            ip_echo_urls: Vec::new(),
            lnvps_url: config.lnvps_url.clone(),
            shc_url: config.shc_url.clone(),
            magma_url: config.magma_url.clone(),
            amboss_account_url: config.amboss_account_url.clone(),
            dns_resolver: Some(config.dns_resolver),
            env_lsps2: config.lsps2_lsp.clone(),
        },
        state.wallet.clone(),
        state.apps.clone(),
    )
    .await
    .context("load domains")?;
    svc.set_fiat(state.fiat.clone());
    svc.set_zap_publisher(if config.network == Some(allod_types::Network::Regtest) {
        allod_nwc::zaps::RelayZapPublisher::allow_private_relays()
    } else {
        allod_nwc::zaps::RelayZapPublisher::new()
    });
    svc.start();
    Ok(svc)
}

fn spawn_audit_pruner(db: allod_db::Db) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            match db.prune_audit_log(unix_now()).await {
                Ok((before, deleted)) => {
                    if before.rows >= allod_db::AUDIT_MAX_ROWS * 4 / 5
                        || before.data_bytes >= allod_db::AUDIT_MAX_DATA_BYTES * 4 / 5
                    {
                        tracing::warn!(
                            rows = before.rows,
                            data_bytes = before.data_bytes,
                            deleted,
                            "audit log approached storage budget"
                        );
                    }
                }
                Err(error) => tracing::warn!(%error, "audit log pruning failed"),
            }
        }
    })
}

/// If ldk-server is reachable now and reports a network other than the expected
/// one, refuse to start (SPEC §3.1). An unreachable server is not fatal: in
/// managed mode it starts after Allod.
async fn check_network(config: &Config, ldk: &LdkSource) -> Result<()> {
    let Some(expected) = config.network else { return Ok(()) };
    let Ok(backend) = ldk.backend().await else { return Ok(()) };
    match backend.node_info().await {
        Ok(info) if info.network.is_some_and(|n| n != expected) => anyhow::bail!(
            "ldk-server runs on {:?} but ALLOD_NETWORK is {expected}",
            info.network.map(|n| n.to_string())
        ),
        Ok(_) => Ok(()),
        Err(e) => {
            tracing::warn!(error = %e, "ldk-server not reachable yet");
            Ok(())
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

async fn setup_service(config: &Config, db: allod_db::Db) -> Result<allod_core::SetupService> {
    let bitcoind = config.bitcoind_rpc_url.clone().map(|url| allod_core::BitcoindRpc {
        url,
        user: config.bitcoind_rpc_user.clone().unwrap_or_default(),
        pass: config.bitcoind_rpc_pass.clone().unwrap_or_default(),
        bearer: false,
    });
    let cfg = allod_core::SetupConfig {
        mode: config.mode,
        secrets_dir: config.data_dir.join("secrets"),
        handoff_dir: config.handoff_dir.clone(),
        managed_ldk_address: config
            .ldk_server_address
            .clone()
            .unwrap_or_else(|| config::MANAGED_LDK_ADDRESS.to_string()),
        network: config.network,
        bitcoind,
    };
    // Needs the control directory: the standby bitcoind waits for a file there.
    let standby = match (&config.standby_bitcoind, &config.control_dir) {
        (Some((address, user, pass)), Some(control)) => {
            Some(std::sync::Arc::new(allod_core::standby_bitcoind::StandbyBitcoind::new(
                control.clone(),
                address.clone(),
                user.clone(),
                pass.clone(),
            )))
        }
        (Some(_), None) => {
            tracing::warn!("ALLOD_STANDBY_BITCOIND_* is set but no control directory exists");
            None
        }
        _ => None,
    };
    Ok(allod_core::SetupService::new(db, cfg)
        .await?
        .with_standby(standby)
        // Written by the bundled bitcoind's image (images/bitcoind/sync-status.sh).
        .with_sync_status_file(config.control_dir.as_ref().map(|d| d.join("sync-status.json"))))
}

/// Checks the stack's external bitcoind every 30 s while the node runs on it, so Allod
/// can suggest the standby bitcoind when that node goes away (SPEC §2.3.2).
fn spawn_standby_probe(state: &AppState) {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(30);
    let Some(standby) = state.setup.standby().cloned() else { return };
    let state = state.clone();
    tokio::spawn(async move {
        let mut warned = false;
        loop {
            let watching = state.deployment.chain_mode
                == Some(allod_types::ChainMode::ExternalBitcoind)
                && state.chain_source.as_deref().is_some_and(|s| s.default_in_use());
            match watching {
                true => match state.setup.probe_default_bitcoind().await {
                    Some(result) => standby.record_probe(result, unix_now()),
                    None => standby.reset_probe(),
                },
                false => standby.reset_probe(),
            }
            let suggested = allod_api::standby_suggested(&state, unix_now());
            if suggested && !warned {
                let error = standby.outage().map(|o| o.1).unwrap_or_default();
                tracing::warn!(%error, "the Bitcoin node is unreachable; the built-in node is offered in the UI");
            }
            warned = suggested;
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Fetches again, once a day, the profile pictures of accounts linked to a Nostr
/// identity, so a changed profile picture shows. Starts ten minutes after launch.
fn spawn_account_pictures_refresh(state: &AppState) {
    const FIRST_RUN: std::time::Duration = std::time::Duration::from_secs(10 * 60);
    const EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_RUN).await;
        loop {
            allod_api::refresh_nostr_pictures(&state).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Starts the wallet (SPEC §6–7) as soon as the Lightning backend is reachable.
/// Keeps every owner's Nostr contacts and profiles cached, so searching a contact in
/// Send answers from memory instead of waiting on relays. Starts shortly after launch and
/// refreshes a minute before the contacts cache (10 min) would expire. An owner added
/// later is picked up on the next round.
fn spawn_contacts_prefetch(state: &AppState) {
    const FIRST_RUN: std::time::Duration = std::time::Duration::from_secs(5);
    const EVERY: std::time::Duration = std::time::Duration::from_secs(9 * 60);
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_RUN).await;
        let mut first = true;
        loop {
            if let Some(svc) = state.contacts.get().cloned() {
                match state.db.owners().await {
                    Ok(owners) => {
                        for owner in owners {
                            let started = std::time::Instant::now();
                            // The first round fills the cache; later rounds replace it before
                            // it expires.
                            match svc.contacts(&owner.pubkey, !first).await {
                                Ok(list) => tracing::info!(
                                    owner = %owner.pubkey,
                                    contacts = list.len(),
                                    payable = list.iter().filter(|p| p.pay_target.is_some()).count(),
                                    ms = started.elapsed().as_millis() as u64,
                                    "prefetched nostr contacts"
                                ),
                                Err(e) => {
                                    tracing::warn!(owner = %owner.pubkey, error = %e, "contacts prefetch failed")
                                }
                            }
                        }
                        first = false;
                    }
                    Err(e) => tracing::warn!(error = %e, "contacts prefetch: cannot list owners"),
                }
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

async fn spawn_wallet(config: &Config, state: &AppState) -> Result<()> {
    let pool =
        allod_db::Db::any_pool(&config.database_url).await.context("open wallet database")?;
    let ldk = state.ldk.clone();
    let cell = state.wallet.clone();
    let apps_cell = state.apps.clone();
    let push_cell = state.push.clone();
    let public_url = config.public_url.clone();
    let setup = state.setup.clone();
    let relays = (config.relays.clone(), config.client_relays.clone());
    let avatar_dir = config.data_dir.join("avatars");
    let regtest = config.network == Some(allod_types::Network::Regtest);
    let dns_resolver = config.dns_resolver;
    let domains = state.domains.clone();
    tokio::spawn(async move {
        let mut last = String::new();
        loop {
            match ldk.backend().await {
                Ok(backend) => match backend.node_info().await {
                    Ok(_) => {
                        let wallet = allod_core::Wallet::new(
                            pool.clone(),
                            backend.clone(),
                            allod_core::WalletConfig::default(),
                        );
                        wallet.set_bip353_resolver(
                            allod_core::wallet::bip353::Bip353Resolver::Dnssec(dns_resolver),
                        );
                        if regtest {
                            // Local LNURL test services speak plain http.
                            wallet.allow_http_lnurl();
                        }
                        // Invoices open a just-in-time channel on their own when the node's
                        // channels cannot take them (Settings → Lightning → Liquidity).
                        if let Some(d) = &domains {
                            wallet.set_jit_advisor(d.clone());
                        }
                        wallet.start();
                        // Stay connected to the LSPs: a node without channels is reached
                        // through them (offers, JIT invoices).
                        if domains.is_some() {
                            let w = wallet.clone();
                            tokio::spawn(async move {
                                let mut tick = tokio::time::interval(Duration::from_secs(30));
                                loop {
                                    tick.tick().await;
                                    if let Err(e) = w.keep_lsps_connected().await {
                                        tracing::debug!(error = %e, "LSP connections not checked");
                                    }
                                }
                            });
                        }
                        let _ = cell.set(wallet.clone());
                        tracing::info!("wallet started");
                        match start_nwc(
                            &setup,
                            pool,
                            wallet,
                            backend,
                            relays,
                            public_url.as_deref(),
                            regtest,
                        ) {
                            Ok((apps, push)) => {
                                apps.set_avatar_dir(avatar_dir);
                                let _ = apps_cell.set(apps);
                                let _ = push_cell.set(push);
                            }
                            Err(e) => tracing::error!(error = %e, "NWC service not started"),
                        }
                        return;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if msg != last {
                            tracing::info!(reason = %msg, "waiting for the Lightning node before starting the wallet");
                            last = msg;
                        }
                    }
                },
                Err(e) => {
                    if e != last {
                        tracing::info!(reason = %e, "waiting for the Lightning node before starting the wallet");
                        last = e;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    Ok(())
}

/// Starts the connections service, the NWC wallet service (SPEC §8) and device
/// notifications (§8.9). The Nostr wallet keys and the VAPID key derive from the
/// recovery phrase (§4.2).
fn start_nwc(
    setup: &allod_core::SetupService,
    pool: sqlx::AnyPool,
    wallet: std::sync::Arc<allod_core::Wallet>,
    backend: std::sync::Arc<dyn allod_ln::LightningBackend>,
    (relays, client_relays): (Vec<String>, Vec<String>),
    public_url: Option<&str>,
    allow_private_relays: bool,
) -> Result<(std::sync::Arc<allod_core::AppService>, std::sync::Arc<allod_core::PushService>)> {
    let words = setup.recovery_phrase()?.context("no recovery phrase")?;
    let phrase = allod_keys::RecoveryPhrase::parse(&words)?;
    let keys = allod_keys::NostrKeys::from_phrase(&phrase)?;
    let push_key = keys.push_key()?.expose_secret_bytes();
    let push = allod_core::PushService::new(pool.clone(), &push_key, wallet.clone(), public_url);
    push.start();
    let apps = allod_core::AppService::new(pool, std::sync::Arc::new(keys), relays, client_relays);
    // Regtest: app icons may come from local servers, like relays.
    apps.allow_local_icons(allow_private_relays);
    let nwc = if allow_private_relays {
        allod_nwc::NwcService::new_allow_private_relays(apps.clone(), wallet, backend)
    } else {
        allod_nwc::NwcService::new(apps.clone(), wallet, backend)
    };
    nwc.set_push(push.clone());
    nwc.start();
    tracing::info!("NWC service and device notifications started");
    Ok((apps, push))
}

/// Managed mode: keep trying to obtain Allod' own ldk-server macaroon until it exists
/// (ldk-server only starts once bitcoind has synced; SPEC §2.3.3).
/// Samples bitcoind's sync state every 15 s (every 2 min once synced), so the UI can
/// estimate the time left from its first look instead of measuring from scratch.
fn spawn_sync_sampler(setup: std::sync::Arc<allod_core::SetupService>) {
    tokio::spawn(async move {
        loop {
            let syncing = setup.sample_bitcoind();
            tokio::time::sleep(Duration::from_secs(if syncing { 15 } else { 120 })).await;
        }
    });
}

fn spawn_provisioning(setup: std::sync::Arc<allod_core::SetupService>) {
    if setup.mode() != allod_types::DeploymentMode::Managed {
        return;
    }
    tokio::spawn(async move {
        let mut last = String::new();
        loop {
            match setup.provision_managed(unix_now()).await {
                Ok(allod_core::ProvisionState::Done) => break,
                Ok(state) => {
                    let now = format!("{state:?}");
                    if now != last {
                        tracing::info!(?state, "ldk-server credentials");
                        last = now;
                    }
                }
                Err(e) => tracing::warn!(error = %e, "ldk-server credential provisioning failed"),
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

/// Reads the owner's dice or coin throws from stdin and the optional entropy file into
/// the client bytes mixed into a new phrase (`allod_keys::entropy`).
fn cli_client_entropy(
    throws: Option<allod_keys::entropy::ThrowKind>,
    entropy_file: Option<&std::path::Path>,
) -> Result<Option<zeroize::Zeroizing<[u8; 32]>>> {
    use allod_keys::entropy::{client_entropy, ThrowKind, Throws};
    use sha2::{Digest, Sha256};
    use std::io::BufRead;
    if throws.is_none() && entropy_file.is_none() {
        return Ok(None);
    }
    let mut random = zeroize::Zeroizing::new([0u8; 32]);
    if let Some(path) = entropy_file {
        let bytes = zeroize::Zeroizing::new(
            std::fs::read(path).with_context(|| format!("read {}", path.display()))?,
        );
        anyhow::ensure!(!bytes.is_empty(), "{} is empty", path.display());
        random.copy_from_slice(&Sha256::digest(&bytes[..]));
    }
    let mut canonical = zeroize::Zeroizing::new(String::new());
    if let Some(kind) = throws {
        let needed = kind.needed();
        let what = match kind {
            ThrowKind::D6 => {
                format!("Throw a six-sided die {needed} times and type each face (1-6)")
            }
            ThrowKind::Coin => format!("Flip a coin {needed} times and type H or T for each"),
        };
        eprintln!("{what}, in any spacing. An empty line ends.");
        let mut input = zeroize::Zeroizing::new(String::new());
        let mut parsed = Throws::parse(kind, "")?;
        for line in std::io::stdin().lock().lines() {
            let line = zeroize::Zeroizing::new(line.context("read throws")?);
            if line.trim().is_empty() {
                break;
            }
            if let Err(e) = Throws::parse(kind, &line) {
                eprintln!("{e}; that line was ignored, type it again");
                continue;
            }
            input.push_str(&line);
            input.push(' ');
            parsed = Throws::parse(kind, &input)?;
            eprintln!("{} of {needed} ({:.0} bits)", parsed.len(), parsed.bits());
            if parsed.len() >= needed {
                break;
            }
        }
        anyhow::ensure!(
            parsed.len() >= needed,
            "{} throws given; {needed} are needed for 128 bits",
            parsed.len()
        );
        if let Some(warning) = parsed.warning() {
            eprintln!(
                "warning: {warning}. Throw for real; the server's own randomness still \
                 keeps the phrase safe."
            );
        }
        canonical = parsed.canonical();
    }
    Ok(Some(client_entropy(&random, &[0u8; 32], &canonical)))
}

async fn setup_cli(
    config: Config,
    owner: String,
    restore_file: Option<std::path::PathBuf>,
    birthday_height: Option<u32>,
    client_entropy: Option<zeroize::Zeroizing<[u8; 32]>>,
    ldk_cert: Option<std::path::PathBuf>,
    ldk_macaroon: Option<std::path::PathBuf>,
) -> Result<()> {
    if config.database_url.starts_with("sqlite:") {
        std::fs::create_dir_all(&config.data_dir)?;
    }
    let db = allod_db::Db::connect(&config.database_url).await.context("open database")?;
    let setup = setup_service(&config, db.clone()).await?;
    let owner = allod_api::normalize_pubkey(&owner).map_err(|e| anyhow::anyhow!(e.message))?;
    let phrase = match &restore_file {
        Some(path) => Some(zeroize::Zeroizing::new(
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?,
        )),
        None => None,
    };
    let req = match config.mode {
        allod_types::DeploymentMode::Managed => match phrase {
            Some(phrase) => allod_core::SetupRequest::Restore { phrase, birthday_height },
            None => allod_core::SetupRequest::Create,
        },
        allod_types::DeploymentMode::Standalone => {
            let (Some(address), Some(cert), Some(mac)) =
                (config.ldk_server_address.clone(), ldk_cert, ldk_macaroon)
            else {
                anyhow::bail!(
                    "standalone setup needs --ldk-server-address, --ldk-cert and --ldk-macaroon"
                );
            };
            let raw = std::fs::read(&mac)?;
            let text = String::from_utf8_lossy(&raw).trim().to_string();
            let macaroon_hex = if text.chars().all(|c| c.is_ascii_hexdigit()) {
                text
            } else {
                raw.iter().map(|b| format!("{b:02x}")).collect()
            };
            allod_core::SetupRequest::Standalone {
                address,
                tls_cert_pem: std::fs::read_to_string(&cert)?,
                macaroon_hex: zeroize::Zeroizing::new(macaroon_hex),
                phrase,
            }
        }
    };
    let outcome = setup.run_with_entropy(req, client_entropy, &owner, unix_now()).await?;
    println!("setup complete; owner {owner}");
    if let Some(words) = outcome.generated_phrase {
        println!(
            "\nRecovery phrase (write it down now; it is also in {}):\n\n{}\n",
            config.data_dir.join("secrets/recovery_phrase").display(),
            words.as_str()
        );
    }
    db.close().await;
    Ok(())
}

async fn owner(config: Config, action: OwnerAction) -> Result<()> {
    if config.database_url.starts_with("sqlite:") {
        std::fs::create_dir_all(&config.data_dir)?;
    }
    let db = allod_db::Db::connect(&config.database_url).await.context("open database")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    match action {
        OwnerAction::Add { pubkey, label } => {
            let hex =
                allod_api::normalize_pubkey(&pubkey).map_err(|e| anyhow::anyhow!(e.message))?;
            if db.add_owner(&hex, &label, now).await? {
                db.audit("owner_added", None, &format!(r#"{{"pubkey":"{hex}","by":"cli"}}"#), now)
                    .await?;
                println!("added owner {hex}");
            } else {
                println!("{hex} is already an owner");
            }
        }
        OwnerAction::List => {
            for o in db.owners().await? {
                println!("{}  {}", o.pubkey, o.label);
            }
        }
        OwnerAction::Remove { pubkey } => {
            let hex =
                allod_api::normalize_pubkey(&pubkey).map_err(|e| anyhow::anyhow!(e.message))?;
            if db.remove_owner(&hex).await? {
                db.audit(
                    "owner_removed",
                    None,
                    &format!(r#"{{"pubkey":"{hex}","by":"cli"}}"#),
                    now,
                )
                .await?;
                println!("removed owner {hex}");
            } else {
                println!("{hex} is not an owner");
            }
        }
    }
    db.close().await;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = terminate => {} }
    tracing::info!("shutdown requested");
}

/// Minimal HTTP/1.1 GET without extra dependencies, so distroless images can
/// run their own health check.
async fn healthcheck(listen: std::net::SocketAddr) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let addr = if listen.ip().is_unspecified() {
        std::net::SocketAddr::new([127, 0, 0, 1].into(), listen.port())
    } else {
        listen
    };
    let mut stream =
        tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(addr))
            .await
            .context("connect timeout")??;
    stream
        .write_all(b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await?;
    let mut buf = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut buf))
        .await
        .context("read timeout")??;
    let text = String::from_utf8_lossy(&buf);
    let body = text.split("\r\n\r\n").nth(1).unwrap_or_default();
    // Chunked encoding may wrap the JSON; find the object.
    let json = body.find('{').map(|i| &body[i..]).unwrap_or(body);
    let json = json.rfind('}').map(|i| &json[..=i]).unwrap_or(json);
    let health: allod_types::HealthResponse =
        serde_json::from_str(json).context("parse /api/health")?;
    println!("{}", serde_json::to_string(&health)?);
    if health.status == allod_types::HealthStatus::Down {
        anyhow::bail!("allod is down");
    }
    Ok(())
}
