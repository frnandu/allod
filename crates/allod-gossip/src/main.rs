//! Local gossip sidecar: builds the Lightning graph from P2P gossip, checks channel
//! funding outputs against bitcoind's UTXO set, and serves the result to ldk-node as
//! Rapid Gossip Sync snapshots (SPEC §2.3.2, rule 5).

mod follow;
mod peers;
mod rgs;
mod source;
mod verify;
mod walk;

use std::collections::HashMap;
use std::io::{IsTerminal, Write as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use clap::Parser;
use lightning::bitcoin::constants::ChainHash;
use lightning::bitcoin::hashes::Hash as _;
use lightning::bitcoin::secp256k1::PublicKey;
use lightning::bitcoin::{Network, Txid};
use lightning::ln::msgs::SocketAddress;
use lightning::ln::peer_handler::{
    ErroringMessageHandler, IgnoringMessageHandler, MessageHandler, PeerManager,
};
use lightning::routing::gossip::{NetworkGraph, P2PGossipSync};
use lightning::routing::utxo::{UtxoLookup, UtxoLookupError, UtxoResult};
use lightning::sign::KeysManager;
use lightning::util::logger::{Level, Logger, Record};
use lightning::util::ser::{ReadableArgs, Writeable};
use lightning_net_tokio::SocketDescriptor;
use rand::seq::SliceRandom;
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::follow::{BlockRef, Closure, Followed, FundingChecks};
use crate::peers::{Candidate, Source};
use crate::rgs::{Inclusion, SnapshotStats};
use crate::verify::{Auth, Bitcoind, ChainSync, Check, ScanResult, Verdict};
use crate::walk::Walked;

const GRAPH_FILE: &str = "network_graph.bin";
const VERDICTS_FILE: &str = "verdicts.json";
const SEED_FILE: &str = "node_seed";
/// A rebuilt snapshot is reused this long; ldk-node asks once per hour.
const SNAPSHOT_CACHE: Duration = Duration::from_secs(60);
const PERSIST_INTERVAL: Duration = Duration::from_secs(600);
const RECONNECT_INTERVAL: Duration = Duration::from_secs(15);
/// A peer that failed to connect is not retried for this long (static peers excepted).
const PEER_RETRY_AFTER: Duration = Duration::from_secs(600);
/// DNS seeds are asked at most this often.
const DNS_REQUERY: Duration = Duration::from_secs(600);
/// How many top-connected graph nodes the random peer choice is drawn from.
const GRAPH_POOL: usize = 40;
const SCAN_RETRY: Duration = Duration::from_secs(300);
/// Interval of the "still alive" summary log line.
const SUMMARY_INTERVAL: Duration = Duration::from_secs(300);
/// After a start, the first funding scan waits at most this long for live gossip from
/// peers to go quiet; a saved graph is served meanwhile, but checking it alone would leave
/// out every channel the peers are still sending.
const LIVE_SYNC_WAIT: Duration = Duration::from_secs(900);
/// How often the funding checks look for new blocks and new channels.
const FOLLOW_INTERVAL: Duration = Duration::from_secs(15);
/// Following the chain may fail this long (bitcoind restarting, or busy) before the status
/// reports it.
const FOLLOW_GRACE: Duration = Duration::from_secs(300);
/// A scan runs before its interval is up once this many channels wait for one...
const EARLY_RESCAN_PENDING: usize = 250;
/// ...and at least this long after the previous scan (each one reads the whole UTXO set).
const EARLY_RESCAN_AFTER: Duration = Duration::from_secs(300);
/// How long `ALLOD_GOSSIP_VERIFY=auto` waits for bitcoind before serving unverified.
const BITCOIND_WAIT_ATTEMPTS: u32 = 24;

/// Funding-check state; `auto` starts in `DECIDING` until bitcoind answers or gives up.
const VERIFY_DECIDING: u8 = 0;
const VERIFY_ON: u8 = 1;
const VERIFY_OFF: u8 = 2;

#[derive(Debug, Parser)]
struct Args {
    #[arg(long, env = "ALLOD_GOSSIP_LISTEN", default_value = "0.0.0.0:8090")]
    listen: SocketAddr,
    /// bitcoin | signet | testnet4 | regtest
    #[arg(long, env = "ALLOD_GOSSIP_NETWORK", default_value = "bitcoin")]
    network: String,
    #[arg(long, env = "ALLOD_GOSSIP_DATA_DIR", default_value = "/data")]
    data_dir: PathBuf,
    /// Comma-separated `pubkey@host:port` peers that are always kept connected.
    /// Optional: peers are otherwise discovered (DNS seeds, then our own graph).
    #[arg(long, env = "ALLOD_GOSSIP_PEERS", default_value = "")]
    peers: String,
    /// BOLT 10 DNS seeds. Empty: the network's default seeds; `none`: no seeding.
    #[arg(long, env = "ALLOD_GOSSIP_DNS_SEEDS", default_value = "")]
    dns_seeds: String,
    /// Number of discovered gossip peers kept connected (besides ALLOD_GOSSIP_PEERS).
    #[arg(long, env = "ALLOD_GOSSIP_TARGET_PEERS", default_value_t = 6)]
    target_peers: usize,
    /// SOCKS5 proxy (host:port) for `.onion` peers; without it they are skipped.
    #[arg(long, env = "ALLOD_GOSSIP_TOR_PROXY")]
    tor_proxy: Option<String>,
    /// Check funding outputs against bitcoind's UTXO set and only serve channels that
    /// pass: `true`, `false`, or `auto` (on when bitcoind answers at startup).
    #[arg(long, env = "ALLOD_GOSSIP_VERIFY", default_value = "auto")]
    verify: String,
    #[arg(long, env = "ALLOD_GOSSIP_BITCOIND_URL")]
    bitcoind_url: Option<String>,
    #[arg(long, env = "BITCOIND_RPC_USER", default_value = "")]
    bitcoind_user: String,
    #[arg(long, env = "BITCOIND_RPC_PASS", default_value = "", hide_env_values = true)]
    bitcoind_pass: String,
    /// File with the Bitcoin node chosen in Allod's Settings, used instead of the default
    /// above (`source.rs`). The sidecar starts again when it names another node.
    #[arg(long, env = "ALLOD_GOSSIP_BITCOIND_SOURCE")]
    bitcoind_source: Option<PathBuf>,
    /// Seconds between full UTXO scans. Each one reads the whole UTXO set (minutes). New
    /// blocks and new channels are checked as they come; a scan catches what that cannot,
    /// such as a channel whose funding block is pruned.
    #[arg(long, env = "ALLOD_GOSSIP_SCAN_INTERVAL_SECS", default_value_t = 86_400)]
    scan_interval_secs: u64,
    /// The graph counts as synced once it has not changed for this long.
    #[arg(long, env = "ALLOD_GOSSIP_SETTLE_SECS", default_value_t = 45)]
    settle_secs: u64,
}

struct Log;

impl Logger for Log {
    fn log(&self, record: Record) {
        let module = record.module_path;
        match record.level {
            Level::Gossip | Level::Trace => tracing::trace!(module, "{}", record.args),
            Level::Debug => tracing::debug!(module, "{}", record.args),
            Level::Info => tracing::info!(module, "{}", record.args),
            Level::Warn => tracing::warn!(module, "{}", record.args),
            Level::Error => tracing::error!(module, "{}", record.args),
        }
    }
}

/// P2P gossip without chain lookups, as ldk-node does with Electrum or Esplora.
/// Funding is checked separately in batches (see [`verify`]).
struct NoLookup;

impl UtxoLookup for NoLookup {
    fn get_utxo(
        &self,
        _chain_hash: &ChainHash,
        _short_channel_id: u64,
        _notifier: Arc<lightning::util::wakers::Notifier>,
    ) -> UtxoResult {
        UtxoResult::Sync(Err(UtxoLookupError::UnknownTx))
    }
}

type Graph = NetworkGraph<Arc<Log>>;
type Gossip = P2PGossipSync<Arc<Graph>, NoLookup, Arc<Log>>;
type Peers = PeerManager<
    SocketDescriptor,
    ErroringMessageHandler,
    Arc<Gossip>,
    IgnoringMessageHandler,
    Arc<Log>,
    IgnoringMessageHandler,
    Arc<KeysManager>,
    IgnoringMessageHandler,
>;

#[derive(Debug, Clone, Default, Serialize)]
struct VerifyStatus {
    enabled: bool,
    scans_completed: u64,
    scanning: bool,
    scan_progress: Option<f64>,
    last_scan_started_at: Option<u64>,
    last_scan_finished_at: Option<u64>,
    last_scan_secs: Option<u64>,
    last_scan_height: Option<u32>,
    last_scan_txouts: Option<u64>,
    /// When the checks were last brought up to bitcoind's tip, and that block's height.
    checked_at: Option<u64>,
    checked_height: Option<u32>,
    unspent_channels: usize,
    missing_channels: usize,
    pending_channels: usize,
    unspent_capacity_sats: u64,
    /// Set while the first scan waits for bitcoind to leave initial block download.
    waiting_for_chain: Option<ChainSync>,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct SnapshotStatus {
    served: u64,
    last_served_at: Option<u64>,
    last_bytes: Option<usize>,
    channels: Option<usize>,
    nodes: Option<usize>,
    updates: Option<usize>,
    channels_with_capacity: Option<usize>,
    build_ms: Option<u64>,
}

/// `GET /status`. Allod reads this for the node page.
#[derive(Debug, Clone, Default, Serialize)]
struct Status {
    /// starting | syncing | verifying | ready | degraded
    state: &'static str,
    ready: bool,
    network: String,
    started_at: u64,
    ready_at: Option<u64>,
    initial_sync_secs: Option<u64>,
    /// Wanted peer count: discovered target plus static peers.
    peers_configured: usize,
    peers_connected: usize,
    /// Connected peers by origin: static, graph, dns.
    peers_by_source: HashMap<&'static str, usize>,
    peer_list: Vec<PeerStatus>,
    dns_seeds: Vec<String>,
    dns_last_query_at: Option<u64>,
    dns_nodes_found: usize,
    dns_errors: Vec<String>,
    graph_channels: usize,
    graph_nodes: usize,
    last_graph_change_at: Option<u64>,
    verify: VerifyStatus,
    snapshot: SnapshotStatus,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct PeerStatus {
    node_id: String,
    addr: String,
    source: Source,
}

#[derive(Serialize, Deserialize, Default)]
struct StoredVerdicts {
    /// Height and time of the last full scan.
    height: Option<u32>,
    scanned_at: Option<u64>,
    /// The block the checks hold for. Absent in a file from a version that only scanned.
    #[serde(default)]
    tip: Option<BlockRef>,
    #[serde(default)]
    closures: Vec<Closure>,
    verdicts: Vec<(u64, Verdict)>,
}

#[derive(Default)]
struct ToCheck {
    checks: Vec<Check>,
    /// Left out: no signed announcement kept, or keys that are not valid points.
    unannounced: usize,
    bad_keys: usize,
}

struct App {
    network: Network,
    chain_hash: ChainHash,
    data_dir: PathBuf,
    graph: Arc<Graph>,
    peers: Arc<Peers>,
    keys: Arc<KeysManager>,
    static_peers: Vec<Candidate>,
    seeds: Vec<String>,
    target_peers: usize,
    /// Origin and address of every peer we dialed, for status and logs.
    dialed: Mutex<HashMap<PublicKey, (Source, String)>>,
    tor_proxy: Option<String>,
    /// bitcoind client when funding checks may run (`true` or `auto`).
    bitcoind: Option<Bitcoind>,
    /// `VERIFY_DECIDING`, `VERIFY_ON` or `VERIFY_OFF`.
    verify: AtomicU8,
    started: Instant,
    /// The graph may be served: a saved one right away, a new one once it stopped changing.
    settled: AtomicBool,
    /// Live gossip from peers stopped changing the graph since this start.
    live_synced: AtomicBool,
    settle: Duration,
    ready_at: AtomicU64,
    checks: RwLock<FundingChecks>,
    status: Mutex<Status>,
    /// The last snapshot built, reused for [`SNAPSHOT_CACHE`] and then dropped.
    snapshot: Mutex<Option<(Instant, Bytes)>>,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn parse_network(name: &str) -> Result<Network, String> {
    match name {
        "bitcoin" | "mainnet" => Ok(Network::Bitcoin),
        "signet" => Ok(Network::Signet),
        "testnet4" => Ok(Network::Testnet4),
        "testnet" => Ok(Network::Testnet),
        "regtest" => Ok(Network::Regtest),
        other => Err(format!("unknown network {other}")),
    }
}

/// Writes `bytes` to `path` atomically (temp file + rename).
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, |out| out.write_all(bytes))
}

/// Writes a file atomically (temp file + rename) through a buffer, so a large value is
/// streamed to disk instead of first being encoded whole in memory.
fn write_atomic_with(
    path: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    write(&mut out)?;
    let file = out.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    std::fs::rename(tmp, path)
}

fn load_seed(dir: &Path) -> std::io::Result<[u8; 32]> {
    let path = dir.join(SEED_FILE);
    if let Ok(bytes) = std::fs::read(&path) {
        if let Ok(seed) = <[u8; 32]>::try_from(bytes.as_slice()) {
            return Ok(seed);
        }
    }
    let mut seed = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut seed);
    write_atomic(&path, &seed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(seed)
}

fn load_graph(dir: &Path, network: Network, log: Arc<Log>) -> Graph {
    let path = dir.join(GRAPH_FILE);
    // Read through a buffer: holding the whole file (tens of megabytes) next to the graph
    // being built from it would double the startup peak.
    match std::fs::File::open(&path) {
        Ok(file) => match Graph::read(&mut std::io::BufReader::new(file), Arc::clone(&log)) {
            Ok(graph) if graph.get_chain_hash() == ChainHash::using_genesis_block(network) => {
                let ro = graph.read_only();
                tracing::info!(
                    channels = ro.channels().len(),
                    nodes = ro.nodes().len(),
                    "loaded saved graph"
                );
                drop(ro);
                graph
            }
            Ok(_) => {
                tracing::warn!("saved graph is for another network; starting empty");
                NetworkGraph::new(network, log)
            }
            Err(e) => {
                tracing::warn!(error = ?e, "saved graph unreadable; starting empty");
                NetworkGraph::new(network, log)
            }
        },
        Err(_) => {
            tracing::info!("no saved graph; starting empty");
            NetworkGraph::new(network, log)
        }
    }
}

impl App {
    fn verify_state(&self) -> u8 {
        self.verify.load(Ordering::Relaxed)
    }

    fn ready(&self) -> bool {
        self.settled.load(Ordering::Relaxed)
            && match self.verify_state() {
                VERIFY_ON => !self.checks.read().expect("lock").verdicts.is_empty(),
                VERIFY_OFF => true,
                _ => false,
            }
    }

    fn persist(&self) {
        // Streamed: the encoded graph is about as large as the graph itself.
        if let Err(e) = write_atomic_with(&self.data_dir.join(GRAPH_FILE), |out| {
            self.graph.write(out).map_err(Into::into)
        }) {
            tracing::warn!(error = %e, "could not save graph");
        }
        if self.bitcoind.is_some() {
            let status = self.status.lock().expect("lock").verify.clone();
            let stored = {
                let checks = self.checks.read().expect("lock");
                StoredVerdicts {
                    // Taken with the tip: a scan may finish between the two locks.
                    height: checks
                        .tip
                        .map_or(status.last_scan_height, |_| Some(checks.scan_height)),
                    scanned_at: status.last_scan_finished_at,
                    tip: checks.tip,
                    closures: checks.closures.clone(),
                    verdicts: checks.verdicts.iter().map(|(k, v)| (*k, *v)).collect(),
                }
            };
            if let Err(e) = write_atomic_with(&self.data_dir.join(VERDICTS_FILE), |out| {
                serde_json::to_writer(out, &stored).map_err(std::io::Error::other)
            }) {
                tracing::warn!(error = %e, "could not save funding checks");
            }
        }
    }

    fn load_verdicts(&self) {
        let Ok(bytes) = std::fs::read(self.data_dir.join(VERDICTS_FILE)) else { return };
        let Ok(stored) = serde_json::from_slice::<StoredVerdicts>(&bytes) else {
            tracing::warn!("saved funding checks unreadable; rescanning");
            return;
        };
        let count = stored.verdicts.len();
        *self.checks.write().expect("lock") = FundingChecks {
            verdicts: stored.verdicts.into_iter().collect(),
            tip: stored.tip,
            scan_height: stored.height.unwrap_or(0),
            closures: stored.closures,
            ..Default::default()
        };
        let mut status = self.status.lock().expect("lock");
        status.verify.last_scan_height = stored.height;
        status.verify.last_scan_finished_at = stored.scanned_at;
        status.verify.checked_height = stored.tip.map(|t| t.height);
        tracing::info!(channels = count, height = ?stored.height, "loaded saved funding checks");
    }

    /// Recomputes the counters that depend on the graph and the funding checks.
    fn refresh_counts(&self) {
        let graph = self.graph.read_only();
        let channels = graph.channels().len();
        let nodes = graph.nodes().len();
        let checks = self.checks.read().expect("lock");
        let (mut unspent, mut missing, mut pending, mut capacity) = (0, 0, 0, 0u64);
        for scid in graph.channels().unordered_iter().map(|(scid, _)| scid) {
            match checks.verdicts.get(scid) {
                Some(Verdict::Unspent { funding_sats, .. }) => {
                    unspent += 1;
                    capacity += funding_sats;
                }
                Some(Verdict::Missing) => missing += 1,
                None => pending += 1,
            }
        }
        drop(checks);
        drop(graph);
        let mut status = self.status.lock().expect("lock");
        status.graph_channels = channels;
        status.graph_nodes = nodes;
        let connected = self.peers.list_peers();
        status.peers_connected = connected.len();
        let dialed = self.dialed.lock().expect("lock");
        status.peer_list = connected
            .iter()
            .map(|p| {
                let (source, addr) = dialed
                    .get(&p.counterparty_node_id)
                    .cloned()
                    .unwrap_or((Source::Dns, String::new()));
                PeerStatus { node_id: p.counterparty_node_id.to_string(), addr, source }
            })
            .collect();
        drop(dialed);
        let mut by_source: HashMap<&'static str, usize> = HashMap::new();
        for p in &status.peer_list {
            let name = match p.source {
                Source::Static => "static",
                Source::Graph => "graph",
                Source::Dns => "dns",
            };
            *by_source.entry(name).or_default() += 1;
        }
        status.peers_by_source = by_source;
        status.verify.unspent_channels = unspent;
        status.verify.missing_channels = missing;
        status.verify.pending_channels = pending;
        status.verify.unspent_capacity_sats = capacity;
    }

    /// Channels to check, with the funding script their announcement implies: all of them,
    /// or only those without a verdict.
    fn channels_to_check(&self, only_new: bool) -> ToCheck {
        let graph = self.graph.read_only();
        let checks = self.checks.read().expect("lock");
        let mut out = ToCheck::default();
        for (scid, info) in graph.channels().unordered_iter() {
            if only_new && checks.verdicts.contains_key(scid) {
                continue;
            }
            // Channels from a loaded graph always carry their signed announcement; one
            // without it cannot be checked and is never served while checks are on.
            let Some(announcement) = info.announcement_message.as_ref() else {
                out.unannounced += 1;
                continue;
            };
            let contents = &announcement.contents;
            match verify::funding_script(&contents.bitcoin_key_1, &contents.bitcoin_key_2) {
                Some(script_pubkey) => out.checks.push(Check { scid: *scid, script_pubkey }),
                None => out.bad_keys += 1,
            }
        }
        out
    }

    /// Forgets the checks of channels that left the graph: one announced again under the
    /// same id may name other keys, so it is checked again.
    fn forget_removed_channels(&self) {
        let graph = self.graph.read_only();
        let mut checks = self.checks.write().expect("lock");
        checks.verdicts.retain(|scid, _| graph.channel(*scid).is_some());
        checks.unavailable.retain(|scid| graph.channel(*scid).is_some());
    }

    /// The graph's counts have not changed for the settle time.
    fn graph_quiet(&self) -> bool {
        let last = self.status.lock().expect("lock").last_graph_change_at;
        last.is_none_or(|t| unix_now().saturating_sub(t) >= self.settle.as_secs())
    }

    fn status(&self) -> Status {
        self.refresh_counts();
        let ready = self.ready();
        let mut status = self.status.lock().expect("lock").clone();
        status.ready = ready;
        status.verify.enabled = self.verify_state() == VERIFY_ON;
        let ready_at = self.ready_at.load(Ordering::Relaxed);
        status.ready_at = (ready_at != 0).then_some(ready_at);
        status.state = if status.last_error.is_some() || status.verify.last_error.is_some() {
            "degraded"
        } else if !self.settled.load(Ordering::Relaxed) {
            if status.graph_channels == 0 && status.peers_connected == 0 {
                "starting"
            } else {
                "syncing"
            }
        } else if !ready || status.verify.scanning {
            "verifying"
        } else {
            "ready"
        };
        status
    }

    fn mark_ready_if_needed(&self) {
        if self.ready() && self.ready_at.load(Ordering::Relaxed) == 0 {
            self.ready_at.store(unix_now(), Ordering::Relaxed);
            tracing::info!(secs = self.started.elapsed().as_secs(), "snapshots ready");
        }
    }

    fn build_snapshot(&self) -> (Bytes, SnapshotStats, u64) {
        let started = Instant::now();
        // Read under the lock rather than cloned: a build takes tens of milliseconds.
        let checks = self.checks.read().expect("lock");
        let verify = self.verify_state() == VERIFY_ON;
        let (bytes, stats) = rgs::encode(&self.graph, self.chain_hash, unix_now(), |scid| {
            if !verify {
                return Inclusion::Include { funding_sats: None };
            }
            match checks.verdicts.get(&scid) {
                Some(Verdict::Unspent { funding_sats, .. }) => {
                    Inclusion::Include { funding_sats: Some(*funding_sats) }
                }
                _ => Inclusion::Skip,
            }
        });
        drop(checks);
        (Bytes::from(bytes), stats, started.elapsed().as_millis() as u64)
    }

    /// ldk-node asks once an hour: a snapshot kept between its requests is only memory.
    fn drop_expired_snapshot(&self) {
        let mut cache = self.snapshot.lock().expect("lock");
        if cache.as_ref().is_some_and(|(at, _)| at.elapsed() >= SNAPSHOT_CACHE) {
            *cache = None;
        }
    }

    fn snapshot(&self) -> Bytes {
        let mut cache = self.snapshot.lock().expect("lock");
        if let Some((at, bytes)) = cache.as_ref() {
            if at.elapsed() < SNAPSHOT_CACHE {
                return bytes.clone();
            }
        }
        // Drop the old one first: two snapshots are never held at once.
        *cache = None;
        let (bytes, stats, build_ms) = self.build_snapshot();
        *cache = Some((Instant::now(), bytes.clone()));
        let mut status = self.status.lock().expect("lock");
        status.snapshot.last_bytes = Some(bytes.len());
        status.snapshot.channels = Some(stats.channels);
        status.snapshot.nodes = Some(stats.nodes);
        status.snapshot.updates = Some(stats.updates);
        status.snapshot.channels_with_capacity = Some(stats.channels_with_capacity);
        status.snapshot.build_ms = Some(build_ms);
        tracing::info!(
            bytes = bytes.len(),
            channels = stats.channels,
            nodes = stats.nodes,
            build_ms,
            "built snapshot"
        );
        bytes
    }
}

async fn connect(app: &Arc<App>, key: PublicKey, addr: &str) -> bool {
    let host = addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(addr);
    if host.ends_with(".onion") {
        let Some(proxy) = &app.tor_proxy else {
            tracing::warn!(peer = %key, "skipping onion peer: no tor proxy configured");
            return false;
        };
        let Ok(onion) = SocketAddress::from_str(addr) else { return false };
        let Some(proxy_addr) = tokio::net::lookup_host(proxy).await.ok().and_then(|mut a| a.next())
        else {
            tracing::warn!(proxy, "tor proxy does not resolve");
            return false;
        };
        if let Some(fut) = lightning_net_tokio::tor_connect_outbound(
            Arc::clone(&app.peers),
            key,
            onion,
            proxy_addr,
            Arc::clone(&app.keys),
        )
        .await
        {
            tracing::info!(peer = %key, addr, "connected gossip peer over tor");
            tokio::spawn(fut);
            return true;
        }
        tracing::info!(peer = %key, addr, "gossip peer connection over tor failed");
        return false;
    }
    let Some(socket) = tokio::net::lookup_host(addr).await.ok().and_then(|mut a| a.next()) else {
        tracing::info!(peer = %key, addr, "peer address does not resolve");
        return false;
    };
    match lightning_net_tokio::connect_outbound(Arc::clone(&app.peers), key, socket).await {
        Some(fut) => {
            tracing::info!(peer = %key, %socket, "connected gossip peer");
            tokio::spawn(fut);
            true
        }
        None => {
            tracing::info!(peer = %key, %socket, "gossip peer connection failed");
            false
        }
    }
}

/// Keeps static peers connected and tops discovered peers up to `target_peers`:
/// well-connected nodes from our graph first, DNS seed answers when the graph has none
/// (first start) or runs out.
async fn maintain_peers(app: Arc<App>) {
    let mut failed: HashMap<PublicKey, Instant> = HashMap::new();
    let mut dns_pool: Vec<Candidate> = Vec::new();
    let mut dns_asked: Option<Instant> = None;
    loop {
        let connected: std::collections::HashSet<PublicKey> =
            app.peers.list_peers().into_iter().map(|p| p.counterparty_node_id).collect();

        for peer in &app.static_peers {
            if !connected.contains(&peer.key) {
                app.dialed.lock().expect("lock").insert(peer.key, (peer.source, peer.addr.clone()));
                connect(&app, peer.key, &peer.addr).await;
            }
        }

        let static_keys: std::collections::HashSet<PublicKey> =
            app.static_peers.iter().map(|p| p.key).collect();
        let discovered = connected.iter().filter(|k| !static_keys.contains(k)).count();
        let missing = app.target_peers.saturating_sub(discovered);
        if missing > 0 {
            failed.retain(|_, at| at.elapsed() < PEER_RETRY_AFTER);
            let usable = |c: &Candidate| {
                !connected.contains(&c.key)
                    && !failed.contains_key(&c.key)
                    && !static_keys.contains(&c.key)
            };
            let mut candidates: Vec<Candidate> = {
                let graph = Arc::clone(&app.graph);
                let onion = app.tor_proxy.is_some();
                tokio::task::spawn_blocking(move || {
                    peers::graph_candidates(&graph, onion, GRAPH_POOL)
                })
                .await
                .unwrap_or_default()
            };
            candidates.retain(|c| usable(c));
            if candidates.len() < missing
                && !app.seeds.is_empty()
                && dns_asked.is_none_or(|at| at.elapsed() >= DNS_REQUERY)
            {
                tracing::info!(seeds = ?app.seeds, "asking BOLT 10 DNS seeds for peers");
                let (found, errors) = peers::dns_candidates(&app.seeds).await;
                dns_asked = Some(Instant::now());
                {
                    let mut status = app.status.lock().expect("lock");
                    status.dns_last_query_at = Some(unix_now());
                    status.dns_nodes_found = found.len();
                    status.dns_errors = errors;
                }
                dns_pool = found;
                dns_pool.shuffle(&mut rand::thread_rng());
            }
            candidates.extend(dns_pool.iter().filter(|c| usable(c)).cloned());
            if candidates.is_empty() {
                tracing::warn!(
                    connected = connected.len(),
                    "no gossip peer candidates: graph has no reachable nodes yet and DNS seeds gave none"
                );
            } else {
                tracing::info!(
                    wanted = missing,
                    candidates = candidates.len(),
                    from_graph = candidates.iter().filter(|c| c.source == Source::Graph).count(),
                    "connecting more gossip peers"
                );
            }
            // Dial a few extra in parallel: some announced addresses are stale.
            let mut attempts = tokio::task::JoinSet::new();
            for candidate in candidates.into_iter().take(missing + 2) {
                app.dialed
                    .lock()
                    .expect("lock")
                    .insert(candidate.key, (candidate.source, candidate.addr.clone()));
                let a = Arc::clone(&app);
                attempts.spawn(async move {
                    let ok = connect(&a, candidate.key, &candidate.addr).await;
                    (candidate.key, ok)
                });
            }
            while let Some(Ok((key, ok))) = attempts.join_next().await {
                if !ok {
                    failed.insert(key, Instant::now());
                }
            }
        }
        tokio::time::sleep(RECONNECT_INTERVAL).await;
    }
}

fn spawn_background(app: Arc<App>, scan_interval: Duration) {
    // Peer connections, kept up.
    tokio::spawn(maintain_peers(Arc::clone(&app)));

    // LDK housekeeping.
    let a = Arc::clone(&app);
    tokio::spawn(async move {
        let mut ticks = 0u64;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            a.peers.process_events();
            ticks += 1;
            if ticks % 10 == 0 {
                a.peers.timer_tick_occurred();
            }
            if ticks % 3600 == 0 {
                a.graph.remove_stale_channels_and_tracking();
            }
            if ticks % 60 == 0 {
                a.drop_expired_snapshot();
            }
        }
    });

    // Sync progress: the graph is "settled" once it stopped changing for a while.
    let a = Arc::clone(&app);
    tokio::spawn(async move {
        let mut last = (0usize, 0usize);
        let mut last_logged = (0usize, 0usize);
        let mut last_change = Instant::now();
        let mut last_peers = 0usize;
        let mut peers_since: Option<Instant> = None;
        let mut ticks = 0u64;
        let mut waiting_logged = false;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            ticks += 1;
            let counts = {
                let g = a.graph.read_only();
                (g.channels().len(), g.nodes().len())
            };
            let peers = a.peers.list_peers().len();
            if peers != last_peers {
                tracing::info!(
                    connected = peers,
                    wanted = a.target_peers + a.static_peers.len(),
                    "gossip peers changed"
                );
                last_peers = peers;
            }
            match (peers, peers_since) {
                (0, _) => peers_since = None,
                (_, None) => peers_since = Some(Instant::now()),
                _ => {}
            }
            let settled = a.settled.load(Ordering::Relaxed);
            if !settled && ticks % 2 == 0 {
                tracing::info!(
                    channels = counts.0,
                    nodes = counts.1,
                    new_channels = counts.0.saturating_sub(last_logged.0),
                    peers,
                    "syncing gossip graph"
                );
                last_logged = counts;
            }
            if settled && !a.ready() && !waiting_logged {
                waiting_logged = true;
                let reason = match a.verify_state() {
                    VERIFY_DECIDING => "waiting for bitcoind",
                    _ => "waiting for the first funding scan",
                };
                tracing::info!(reason, "graph synced; snapshots not served yet");
            }
            if settled && ticks % (SUMMARY_INTERVAL.as_secs() / 5) == 0 {
                let s = a.status();
                tracing::info!(
                    state = s.state,
                    channels = s.graph_channels,
                    nodes = s.graph_nodes,
                    peers = s.peers_connected,
                    unspent = s.verify.unspent_channels,
                    missing = s.verify.missing_channels,
                    pending = s.verify.pending_channels,
                    snapshots_served = s.snapshot.served,
                    "status"
                );
            }
            if counts != last {
                last = counts;
                last_change = Instant::now();
                a.status.lock().expect("lock").last_graph_change_at = Some(unix_now());
            }
            // Synced with peers: connected for the settle time, and no change since. A saved
            // graph counts as settled from the start, but only this says the peers are done.
            if !a.live_synced.load(Ordering::Relaxed)
                && counts.0 > 0
                && last_change.elapsed() >= a.settle
                && peers_since.is_some_and(|t| t.elapsed() >= a.settle)
            {
                let secs = a.started.elapsed().as_secs().saturating_sub(a.settle.as_secs());
                a.live_synced.store(true, Ordering::Relaxed);
                a.settled.store(true, Ordering::Relaxed);
                a.status.lock().expect("lock").initial_sync_secs = Some(secs);
                tracing::info!(
                    channels = counts.0,
                    nodes = counts.1,
                    secs,
                    "gossip graph synced with peers (no change for {}s)",
                    a.settle.as_secs()
                );
            }
            a.mark_ready_if_needed();
        }
    });

    // Persistence.
    let a = Arc::clone(&app);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(PERSIST_INTERVAL).await;
            let a = Arc::clone(&a);
            let _ = tokio::task::spawn_blocking(move || a.persist()).await;
        }
    });

    // Funding checks.
    if let Some(bitcoind) = app.bitcoind.clone() {
        let a = Arc::clone(&app);
        tokio::spawn(async move {
            if !wait_for_bitcoind(&a, &bitcoind).await {
                return;
            }
            wait_for_live_sync(&a).await;
            keep_checks_current(&a, &bitcoind, scan_interval).await;
        });
    }
}

/// Follows the chain block by block and checks new channels as they are announced; runs a
/// full scan first when there is nothing to follow from, then once per `scan_interval` and
/// whenever following cannot answer. On a node without `scantxoutset` a scan is thousands of
/// calls and sees no more than following does, so there it only runs when following cannot
/// go on.
async fn keep_checks_current(app: &Arc<App>, bitcoind: &Bitcoind, scan_interval: Duration) {
    let mut last_attempt: Option<Instant> = None;
    let mut retry = SCAN_RETRY;
    let mut failing_since: Option<Instant> = None;
    let mut known_can_scan: Option<bool> = None;
    loop {
        if known_can_scan.is_none() {
            known_can_scan = bitcoind.can_scan().await.ok();
            if known_can_scan == Some(false) {
                tracing::info!(
                    "the Bitcoin node has no scantxoutset: channels are checked one by one with gettxout"
                );
            }
        }
        let can_scan = known_can_scan.unwrap_or(true);
        let (lost, waiting) = match follow_once(app, bitcoind, can_scan).await {
            Ok((lost, waiting)) => {
                if failing_since.take().is_some_and(|t| t.elapsed() >= FOLLOW_GRACE) {
                    app.status.lock().expect("lock").verify.last_error = None;
                }
                (lost, waiting)
            }
            Err(e) => {
                let since = *failing_since.get_or_insert_with(Instant::now);
                tracing::debug!(error = %e, "funding checks could not follow the chain");
                if since.elapsed() >= FOLLOW_GRACE {
                    let mut status = app.status.lock().expect("lock");
                    if status.verify.last_error.is_none() {
                        tracing::warn!(error = %e, "funding checks cannot follow the chain");
                    }
                    status.verify.last_error = Some(e);
                }
                (None, 0)
            }
        };
        let last_scan = app.status.lock().expect("lock").verify.last_scan_finished_at;
        let since_scan = Duration::from_secs(unix_now().saturating_sub(last_scan.unwrap_or(0)));
        let reason = match lost {
            None if can_scan => rescan_due(since_scan, scan_interval, waiting, app.graph_quiet()),
            lost => lost,
        };
        if let Some(reason) = reason {
            if last_attempt.is_none_or(|t| t.elapsed() >= retry) {
                tracing::info!(reason, waiting, "full funding scan starts");
                wait_for_chain_sync(app, bitcoind).await;
                retry = SCAN_RETRY;
                if let Err(e) = run_scan(app, bitcoind, can_scan).await {
                    if e.permanent {
                        retry = scan_interval.max(SCAN_RETRY);
                    }
                    tracing::warn!(
                        error = %e.text,
                        retry_secs = retry.as_secs(),
                        "funding scan failed"
                    );
                    app.status.lock().expect("lock").verify.last_error = Some(e.text);
                }
                last_attempt = Some(Instant::now());
                app.mark_ready_if_needed();
            }
        }
        tokio::time::sleep(FOLLOW_INTERVAL).await;
    }
}

/// Brings the checks to bitcoind's tip and checks new channels. Returns why a full scan is
/// needed, if it is, and how many channels wait for one.
async fn follow_once(
    app: &Arc<App>,
    bitcoind: &Bitcoind,
    can_scan: bool,
) -> Result<(Option<&'static str>, usize), String> {
    let (blocks, closed) = match follow::follow_blocks(bitcoind, &app.checks).await? {
        Followed::Current { blocks, closed } => (blocks, closed),
        Followed::Lost(reason) => return Ok((Some(reason), 0)),
    };
    app.forget_removed_channels();
    let new = app.channels_to_check(true).checks;
    let checked = follow::check_new(bitcoind, &app.checks, new, can_scan).await?;
    let height = app.checks.read().expect("lock").tip.map(|t| t.height);
    {
        let mut status = app.status.lock().expect("lock");
        status.verify.checked_at = Some(unix_now());
        status.verify.checked_height = height;
    }
    if closed + checked.unspent + checked.missing > 0 {
        tracing::info!(
            height,
            blocks,
            closed,
            new_unspent = checked.unspent,
            new_missing = checked.missing,
            waiting_for_scan = checked.waiting,
            "funding checks updated"
        );
        // New funding data: the next request gets a fresh snapshot.
        *app.snapshot.lock().expect("lock") = None;
    }
    Ok((None, checked.waiting))
}

/// Holds the first funding scan until peers have delivered their gossip, so channels
/// missing from a saved graph are in that scan. With a saved graph (already served) it
/// waits at most [`LIVE_SYNC_WAIT`]; a new graph is not served before it syncs anyway.
async fn wait_for_live_sync(app: &Arc<App>) {
    if app.live_synced.load(Ordering::Relaxed) {
        return;
    }
    tracing::info!("funding scan starts once gossip from peers has stopped changing the graph");
    let started = Instant::now();
    while !app.live_synced.load(Ordering::Relaxed) {
        if started.elapsed() >= LIVE_SYNC_WAIT && app.settled.load(Ordering::Relaxed) {
            tracing::info!(
                waited_secs = started.elapsed().as_secs(),
                "gossip still changing: funding scan starts anyway, a later one checks the rest"
            );
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Why the next full scan is due, if it is: its interval is up, or enough channels wait for
/// one (their funding blocks are pruned), the last scan is a while ago and the graph is not
/// changing right now.
fn rescan_due(
    since_last: Duration,
    interval: Duration,
    pending: usize,
    graph_quiet: bool,
) -> Option<&'static str> {
    if since_last >= interval {
        Some("interval")
    } else if pending >= EARLY_RESCAN_PENDING && since_last >= EARLY_RESCAN_AFTER && graph_quiet {
        Some("unchecked channels")
    } else {
        None
    }
}

/// Waits until bitcoind answers. In `auto` mode, gives up after two minutes and serves
/// unverified channels; with `true`, keeps waiting. Returns whether checks are on.
async fn wait_for_bitcoind(app: &Arc<App>, bitcoind: &Bitcoind) -> bool {
    let auto = app.verify_state() == VERIFY_DECIDING;
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match bitcoind.ping().await {
            Ok(()) => {
                tracing::info!(attempt, "bitcoind reachable: funding checks on");
                app.verify.store(VERIFY_ON, Ordering::Relaxed);
                app.status.lock().expect("lock").last_error = None;
                return true;
            }
            Err(e) if auto && attempt >= BITCOIND_WAIT_ATTEMPTS => {
                tracing::warn!(
                    error = %e,
                    "bitcoind did not answer within {}s: funding checks off, serving unverified channels without capacity (set ALLOD_GOSSIP_VERIFY=true to wait for it)",
                    BITCOIND_WAIT_ATTEMPTS * 5
                );
                app.verify.store(VERIFY_OFF, Ordering::Relaxed);
                app.status.lock().expect("lock").last_error = None;
                app.mark_ready_if_needed();
                return false;
            }
            Err(e) => {
                tracing::info!(attempt, error = %e, "waiting for bitcoind RPC before funding checks");
                app.status.lock().expect("lock").last_error =
                    Some(format!("waiting for bitcoind: {e}"));
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Waits until bitcoind has left initial block download. A scan of a partial UTXO set
/// would mark most channels closed, so on a fresh node the graph syncs while bitcoind
/// does, and the first scan runs once the chain is at the tip. Saved funding checks
/// keep being served meanwhile.
async fn wait_for_chain_sync(app: &Arc<App>, bitcoind: &Bitcoind) {
    let mut logged = 0u32;
    loop {
        match bitcoind.chain_sync().await {
            Ok(sync) if sync.synced => {
                app.status.lock().expect("lock").verify.waiting_for_chain = None;
                return;
            }
            Ok(sync) => {
                if logged % 12 == 0 {
                    tracing::info!(
                        blocks = sync.blocks,
                        headers = sync.headers,
                        progress_pct = (sync.progress * 1000.0).round() / 10.0,
                        "funding scan waits for bitcoind to finish initial block download"
                    );
                }
                logged += 1;
                app.status.lock().expect("lock").verify.waiting_for_chain = Some(sync);
            }
            // Busy (RPC warmup, long call): keep the last known state and retry.
            Err(e) => tracing::debug!(error = %e, "bitcoind chain state unavailable"),
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

/// Why a full scan gave nothing; `permanent` when this node cannot do it at all.
struct ScanError {
    text: String,
    permanent: bool,
}

impl From<String> for ScanError {
    fn from(text: String) -> Self {
        Self { text, permanent: false }
    }
}

/// One pass of `scantxoutset`, with its progress in the status and the log.
async fn scan_utxo_set(
    app: &Arc<App>,
    bitcoind: &Bitcoind,
    checks: &[Check],
) -> Result<ScanResult, ScanError> {
    let progress_app = Arc::clone(app);
    let progress_btc = bitcoind.clone();
    let progress = tokio::spawn(async move {
        let started = Instant::now();
        let mut ticks = 0u32;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            ticks += 1;
            let p = progress_btc.scan_progress().await;
            if let Some(p) = p {
                progress_app.status.lock().expect("lock").verify.scan_progress = Some(p);
            }
            if ticks % 3 == 0 {
                let secs = started.elapsed().as_secs();
                match p {
                    Some(p) if p > 0.0 => {
                        let eta = (secs as f64 * (100.0 - p) / p).round() as u64;
                        tracing::info!(
                            progress_pct = p,
                            elapsed_secs = secs,
                            eta_secs = eta,
                            "UTXO scan: bitcoind is reading its chainstate"
                        );
                    }
                    _ => tracing::info!(
                        elapsed_secs = secs,
                        "UTXO scan: bitcoind is parsing the descriptors or has not reported progress yet"
                    ),
                }
            }
        }
    });
    let result = bitcoind.scan(checks).await;
    progress.abort();
    Ok(result?)
}

/// Looks every channel up on a node without `scantxoutset`.
async fn walk_channels(
    app: &Arc<App>,
    bitcoind: &Bitcoind,
    checks: &[Check],
) -> Result<ScanResult, ScanError> {
    let known: HashMap<u64, Txid> = {
        let checks = app.checks.read().expect("lock");
        let known = checks.verdicts.iter().filter_map(|(scid, v)| match v {
            // All zeros: saved by a version that did not keep it.
            Verdict::Unspent { txid, .. } if *txid != Txid::all_zeros() => Some((*scid, *txid)),
            _ => None,
        });
        known.collect()
    };
    let started = Instant::now();
    let logged = Mutex::new(started);
    let progress = |done: usize| {
        let percent = done as f64 * 100.0 / checks.len().max(1) as f64;
        app.status.lock().expect("lock").verify.scan_progress = Some(percent);
        let mut logged = logged.lock().expect("lock");
        if logged.elapsed() >= Duration::from_secs(15) {
            *logged = Instant::now();
            tracing::info!(
                checked = done,
                channels = checks.len(),
                elapsed_secs = started.elapsed().as_secs(),
                "looking up each channel's funding output"
            );
        }
    };
    match walk::walk(bitcoind, checks, &known, progress).await? {
        Walked::Done(result) => Ok(result),
        Walked::Unable(text) => Err(ScanError { text, permanent: true }),
    }
}

async fn run_scan(app: &Arc<App>, bitcoind: &Bitcoind, can_scan: bool) -> Result<(), ScanError> {
    let ToCheck { checks, unannounced, bad_keys } = app.channels_to_check(false);
    let previous_txouts = app.status.lock().expect("lock").verify.last_scan_txouts;
    let started = Instant::now();
    {
        let mut status = app.status.lock().expect("lock");
        status.verify.scanning = true;
        status.verify.scan_progress = Some(0.0);
        status.verify.last_scan_started_at = Some(unix_now());
    }
    tracing::info!(
        channels = checks.len(),
        skipped_no_announcement = unannounced,
        skipped_invalid_keys = bad_keys,
        last_utxo_count = ?previous_txouts,
        "funding scan: rebuilt each channel's 2-of-2 P2WSH script from its announced bitcoin keys"
    );

    let result = if can_scan {
        scan_utxo_set(app, bitcoind, &checks).await
    } else {
        walk_channels(app, bitcoind, &checks).await
    };

    {
        let mut status = app.status.lock().expect("lock");
        status.verify.scanning = false;
        status.verify.scan_progress = None;
    }
    let scan = result?;
    let secs = started.elapsed().as_secs();
    // Compared under the lock rather than against a copy of the previous checks.
    let (unspent, capacity, newly_missing, newly_unspent, first_seen) = {
        let checks = app.checks.read().expect("lock");
        let previous = &checks.verdicts;
        let (mut unspent, mut capacity, mut newly_missing, mut newly_unspent, mut first_seen) =
            (0usize, 0u64, 0usize, 0usize, 0usize);
        for (scid, verdict) in &scan.verdicts {
            let before = previous.get(scid);
            match verdict {
                Verdict::Unspent { funding_sats, .. } => {
                    unspent += 1;
                    capacity += funding_sats;
                    if matches!(before, Some(Verdict::Missing)) {
                        newly_unspent += 1;
                    }
                }
                Verdict::Missing => {
                    if matches!(before, Some(Verdict::Unspent { .. })) {
                        newly_missing += 1;
                    }
                }
            }
            if before.is_none() {
                first_seen += 1;
            }
        }
        (unspent, capacity, newly_missing, newly_unspent, first_seen)
    };
    let missing = scan.verdicts.len() - unspent;
    tracing::info!(
        secs,
        height = scan.height,
        utxos_scanned = ?scan.txouts,
        outputs_returned = scan.unspents,
        outputs_not_matching_a_channel = scan.unmatched,
        channels_without_block = scan.unavailable.len(),
        "UTXO scan done"
    );
    tracing::info!(
        unspent,
        missing,
        capacity_btc = format!("{:.2}", capacity as f64 / 1e8),
        closed_since_last_scan = newly_missing,
        found_since_last_scan = newly_unspent,
        checked_first_time = first_seen,
        "funding scan finished: unspent channels are served with capacity, missing ones are left out"
    );
    {
        let mut status = app.status.lock().expect("lock");
        status.verify.scans_completed += 1;
        status.verify.last_scan_finished_at = Some(unix_now());
        status.verify.last_scan_secs = Some(secs);
        status.verify.last_scan_height = Some(scan.height);
        status.verify.last_scan_txouts = scan.txouts;
        status.verify.checked_at = Some(unix_now());
        status.verify.checked_height = Some(scan.height);
        status.verify.last_error = None;
    }
    app.checks.write().expect("lock").replace(scan);
    // New funding data: the next request gets a fresh snapshot.
    *app.snapshot.lock().expect("lock") = None;
    let a = Arc::clone(app);
    let _ = tokio::task::spawn_blocking(move || a.persist()).await;
    tracing::info!("saved graph and funding checks");
    Ok(())
}

async fn status(State(app): State<Arc<App>>) -> Json<Status> {
    Json(app.status())
}

async fn health() -> &'static str {
    "ok"
}

#[derive(Deserialize)]
struct AliasQuery {
    ids: String,
}

/// Most node ids one `/aliases` request may ask for.
const MAX_ALIAS_IDS: usize = 500;

/// `GET /aliases?ids=<hex>,<hex>`: aliases from the node announcements this sidecar
/// received over P2P gossip. Rapid Gossip Sync snapshots cannot carry aliases, so
/// ldk-node's own graph has none in RGS mode; Allod asks here instead. Unknown nodes and
/// nodes without an alias are left out. Untrusted text: Allod sanitizes it.
async fn aliases(
    State(app): State<Arc<App>>,
    axum::extract::Query(q): axum::extract::Query<AliasQuery>,
) -> Json<HashMap<String, String>> {
    let graph = app.graph.read_only();
    let out = q
        .ids
        .split(',')
        .map(|id| id.trim().to_ascii_lowercase())
        .filter(|id| !id.is_empty())
        .take(MAX_ALIAS_IDS)
        .filter_map(|id| {
            let node_id = lightning::routing::gossip::NodeId::from_str(&id).ok()?;
            let alias = graph.node(&node_id)?.announcement_info.as_ref()?.alias().to_string();
            (!alias.trim().is_empty()).then_some((id, alias))
        })
        .collect();
    Json(out)
}

/// `/snapshot` answers readiness (the ldk-server entrypoint probes it with HEAD);
/// `/snapshot/<timestamp>` returns the snapshot. ldk-node builds the URL as
/// `{rgs_server_url}/{timestamp}`, so repeated slashes are tolerated.
async fn snapshot_route(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response {
    let segments: Vec<&str> = uri.path().split('/').filter(|s| !s.is_empty()).collect();
    if segments.first() != Some(&"snapshot") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !app.ready() {
        tracing::debug!(%method, path = uri.path(), "snapshot requested before ready: 503");
        return (StatusCode::SERVICE_UNAVAILABLE, "gossip graph not ready\n").into_response();
    }
    let wants_snapshot =
        segments.len() >= 2 && segments.last().is_some_and(|s| s.parse::<u32>().is_ok());
    if !wants_snapshot || method == Method::HEAD {
        return (StatusCode::OK, "ready\n").into_response();
    }
    let a = Arc::clone(&app);
    let Ok(bytes) = tokio::task::spawn_blocking(move || a.snapshot()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    {
        let mut status = app.status.lock().expect("lock");
        status.snapshot.served += 1;
        status.snapshot.last_served_at = Some(unix_now());
    }
    tracing::info!(path = uri.path(), bytes = bytes.len(), "served snapshot");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .expect("valid response")
}

fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/status", get(status))
        .route("/health", get(health))
        .route("/aliases", get(aliases))
        .fallback(snapshot_route)
        .with_state(app)
}

#[tokio::main]
async fn main() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .or_else(|_| tracing_subscriber::EnvFilter::try_new("info"))
        .expect("valid log filter");
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();

    let args = Args::parse();
    let network = parse_network(&args.network).unwrap_or_else(|e| panic!("{e}"));
    let source_file = args.bitcoind_source.clone().filter(|p| !p.as_os_str().is_empty());
    let chosen = source_file.as_deref().and_then(source::chosen);
    let source = chosen.clone().or_else(|| {
        let url = args.bitcoind_url.clone().filter(|u| !u.is_empty())?;
        let auth = Auth::Basic(args.bitcoind_user.clone(), args.bitcoind_pass.clone());
        Some(source::Source { url, auth })
    });
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        network = %args.network,
        data_dir = %args.data_dir.display(),
        verify = %args.verify,
        bitcoind = source.as_ref().map_or("none", |s| s.url.as_str()),
        chosen_in_settings = chosen.is_some(),
        scan_interval_secs = args.scan_interval_secs,
        settle_secs = args.settle_secs,
        "allod-gossip starting"
    );
    std::fs::create_dir_all(&args.data_dir).expect("create data dir");
    let client = source.as_ref().map(source::Source::client);
    let (bitcoind, verify) = match (args.verify.as_str(), client) {
        ("false" | "off" | "0", _) => (None, VERIFY_OFF),
        ("true" | "on" | "1", Some(client)) => (Some(client), VERIFY_ON),
        ("true" | "on" | "1", None) => {
            panic!("ALLOD_GOSSIP_VERIFY=true needs ALLOD_GOSSIP_BITCOIND_URL")
        }
        ("auto", Some(client)) => (Some(client), VERIFY_DECIDING),
        ("auto", None) => (None, VERIFY_OFF),
        (other, _) => panic!("ALLOD_GOSSIP_VERIFY must be true, false or auto, not {other}"),
    };
    if verify == VERIFY_OFF {
        tracing::warn!(
            "funding checks disabled: snapshots carry unverified channels without capacity"
        );
    }

    let log = Arc::new(Log);
    let graph = Arc::new(load_graph(&args.data_dir, network, Arc::clone(&log)));
    let seed = load_seed(&args.data_dir).expect("node seed");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock");
    let keys = Arc::new(KeysManager::new(&seed, now.as_secs(), now.subsec_nanos(), true));
    let gossip =
        Arc::new(P2PGossipSync::new(Arc::clone(&graph), None::<NoLookup>, Arc::clone(&log)));
    let mut ephemeral = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut ephemeral);
    let peers = Arc::new(PeerManager::new(
        MessageHandler {
            chan_handler: ErroringMessageHandler::new(),
            route_handler: gossip,
            onion_message_handler: IgnoringMessageHandler {},
            custom_message_handler: IgnoringMessageHandler {},
            send_only_message_handler: IgnoringMessageHandler {},
        },
        now.as_secs() as u32,
        &ephemeral,
        Arc::clone(&log),
        Arc::clone(&keys),
    ));

    let static_peers = peers::parse_static(&args.peers);
    let seeds = peers::parse_seeds(&args.dns_seeds, network);
    if static_peers.is_empty() && seeds.is_empty() && graph.read_only().nodes().is_empty() {
        tracing::warn!(
            "no ALLOD_GOSSIP_PEERS, no DNS seeds for this network and an empty graph: the graph cannot sync"
        );
    }
    let loaded_channels = graph.read_only().channels().len();
    let app = Arc::new(App {
        network,
        chain_hash: ChainHash::using_genesis_block(network),
        data_dir: args.data_dir.clone(),
        graph,
        peers,
        keys,
        static_peers,
        seeds,
        target_peers: args.target_peers,
        dialed: Mutex::new(HashMap::new()),
        tor_proxy: args.tor_proxy.clone().filter(|p| !p.is_empty()),
        bitcoind,
        verify: AtomicU8::new(verify),
        started: Instant::now(),
        // A saved graph is served right away; live gossip keeps it current.
        settled: AtomicBool::new(loaded_channels > 0),
        live_synced: AtomicBool::new(false),
        settle: Duration::from_secs(args.settle_secs.max(5)),
        ready_at: AtomicU64::new(0),
        checks: RwLock::new(FundingChecks::default()),
        status: Mutex::new(Status {
            network: args.network.clone(),
            started_at: unix_now(),
            ..Default::default()
        }),
        snapshot: Mutex::new(None),
    });
    {
        let mut status = app.status.lock().expect("lock");
        status.peers_configured = app.target_peers + app.static_peers.len();
        status.dns_seeds = app.seeds.clone();
    }
    app.load_verdicts();
    app.mark_ready_if_needed();
    tracing::info!(
        network = ?app.network,
        listen = %args.listen,
        static_peers = app.static_peers.len(),
        target_peers = app.target_peers,
        dns_seeds = ?app.seeds,
        verify = %args.verify,
        "gossip sidecar starting"
    );
    spawn_background(Arc::clone(&app), Duration::from_secs(args.scan_interval_secs.max(60)));

    let listener = tokio::net::TcpListener::bind(args.listen).await.expect("bind");
    let shutdown_app = Arc::clone(&app);
    let restart = Arc::new(AtomicBool::new(false));
    let restart_wanted = Arc::clone(&restart);
    // Never ends without a file to watch.
    let source_changed = async move {
        match source_file {
            Some(file) => source::changed(file, chosen).await,
            None => std::future::pending().await,
        }
    };
    axum::serve(listener, router(app))
        .with_graceful_shutdown(async move {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("signal handler");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
                () = source_changed => {
                    tracing::info!("another Bitcoin node was chosen in Settings, starting again");
                    restart_wanted.store(true, Ordering::Relaxed);
                }
            }
            tracing::info!("shutting down, saving graph");
            let _ = tokio::task::spawn_blocking(move || shutdown_app.persist()).await;
        })
        .await
        .expect("serve");
    if restart.load(Ordering::Relaxed) {
        restart_self();
    }
}

/// Replaces this process with a new one (same PID and settings), so that no platform has to
/// restart the service.
fn restart_self() -> ! {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().expect("own path");
    let error = std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec();
    panic!("cannot start again: {error}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_rescans() {
        let interval = Duration::from_secs(1800);
        let at = |secs| Duration::from_secs(secs);
        assert_eq!(rescan_due(at(1800), interval, 0, false), Some("interval"));
        assert_eq!(rescan_due(at(600), interval, 0, true), None);
        assert_eq!(rescan_due(at(600), interval, 4714, true), Some("unchecked channels"));
        // Not right after a scan, not while gossip is still arriving, not for a few.
        assert_eq!(rescan_due(at(60), interval, 4714, true), None);
        assert_eq!(rescan_due(at(600), interval, 4714, false), None);
        assert_eq!(rescan_due(at(600), interval, EARLY_RESCAN_PENDING - 1, true), None);
    }

    #[test]
    fn saved_checks_of_older_versions_load_without_a_block_to_follow_from() {
        let old = r#"{"height":900000,"scanned_at":1,
            "verdicts":[[1,{"Unspent":{"funding_sats":5}}],[2,"Missing"]]}"#;
        let stored: StoredVerdicts = serde_json::from_str(old).unwrap();
        assert_eq!(stored.tip, None);
        assert!(matches!(stored.verdicts[0].1, Verdict::Unspent { funding_sats: 5, .. }));

        let hash = "00000000000000000001215cda883305caf54fe0355d96192f64d6608a53eb8e";
        let txid = "ab".repeat(32).parse().unwrap();
        let new = StoredVerdicts {
            tip: Some(BlockRef { height: 980_912, hash: hash.parse().unwrap() }),
            verdicts: vec![(1, Verdict::Unspent { funding_sats: 5, txid })],
            ..Default::default()
        };
        let json = serde_json::to_string(&new).unwrap();
        assert!(json.contains(hash), "{json}");
        let back: StoredVerdicts = serde_json::from_str(&json).unwrap();
        assert_eq!((back.tip, back.verdicts), (new.tip, new.verdicts));
    }

    #[test]
    fn networks() {
        assert_eq!(parse_network("bitcoin").unwrap(), Network::Bitcoin);
        assert_eq!(parse_network("regtest").unwrap(), Network::Regtest);
        assert!(parse_network("nope").is_err());
    }
}
