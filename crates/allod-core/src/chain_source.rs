//! Chain source chosen in Settings (SPEC §2.3.2). The owner can switch ldk-server
//! between the stack's default (`ALLOD_CHAIN` and the `.env` settings), an external
//! Bitcoin Core node over RPC, and an external Esplora server (Alby, mempool.space,
//! Blockstream or their own). Allod never runs an Esplora server itself.
//!
//! ldk-node no longer has an Electrum client, so Electrum cannot be chosen any more. A
//! stack or an earlier choice that names one moves to the same provider's Esplora server
//! (ldk-server's entrypoint, `ldk-electrum.sh`); the active file then says `esplora`.
//!
//! Allod writes the choice into the handoff directory; ldk-server's entrypoint applies
//! it, restarts the node when it changes, and reports the source the node started with
//! in a second file. Each request carries an id that the entrypoint echoes back, so
//! Allod knows when the node has restarted with it.

use std::path::PathBuf;

use allod_types::Network;
use serde::{Deserialize, Serialize};

/// Written by Allod: the owner's choice (may hold an RPC password, mode 0600).
pub const REQUEST: &str = "chain-source.json";
/// Written by ldk-server's entrypoint: the source the node started with (no secrets).
pub const ACTIVE: &str = "chain-source.active.json";

/// Written by ldk-server's entrypoint while the node cannot start with a source: why.
pub const PROBLEM: &str = "chain-source.problem.json";
/// Written by Allod for the gossip sidecar, in a directory of its own (`gossip_copy`).
pub const GOSSIP_COPY: &str = "bitcoind.json";

/// What the node reads the chain from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// The stack's configuration (`ALLOD_CHAIN` and `.env`).
    Default,
    /// A Bitcoin Core node over JSON-RPC.
    Bitcoind,
    /// Read from an earlier choice only: ldk-server moves it to Esplora.
    Electrum,
    Esplora,
}

/// The owner's choice as stored for ldk-server's entrypoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainSource {
    pub kind: SourceKind,
    /// Electrum or Esplora server URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Bitcoin Core RPC `host:port`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_password: Option<String>,
    /// Hex token for a node that takes `Authorization: Bearer` instead of a user and
    /// password (rbitcoin). Used instead of both; ldk-server reaches it through
    /// allod-chain-proxy, which sends the header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_token: Option<String>,
    /// The stack's standby bitcoind (`standby_bitcoind`), which Allod watches like the
    /// default one. ldk-server's entrypoint ignores it: to the node it is a `bitcoind`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub standby: bool,
    /// Echoed back by the entrypoint in the active file.
    #[serde(default)]
    pub id: String,
}

/// A chain source without its secret, for the API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceView {
    pub kind: SourceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpc_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpc_user: Option<String>,
    /// `token` when the node is reached with a token, else `password`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpc_auth: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub standby: bool,
}

impl ChainSource {
    pub fn view(&self) -> SourceView {
        SourceView {
            kind: self.kind,
            url: self.url.clone(),
            rpc_address: self.rpc_address.clone(),
            rpc_user: self.rpc_user.clone(),
            rpc_auth: (self.kind == SourceKind::Bitcoind).then_some(if self.rpc_token.is_some() {
                "token"
            } else {
                "password"
            }),
            standby: self.standby,
        }
    }
}

/// What ldk-server's entrypoint reports after a start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSource {
    /// Effective `LDK_CHAIN` (bundled, bundled-rest, external-bitcoind, electrum, esplora).
    pub mode: String,
    /// bitcoind, electrum or esplora.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_address: Option<String>,
    /// Id of the request it applied; empty when it ran on the `.env` settings alone.
    #[serde(default, skip_serializing)]
    pub request_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Problem {
    #[serde(default)]
    request_id: String,
    message: String,
}

/// A public server offered in Settings.
#[derive(Debug, Clone, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: SourceKind,
    pub url: &'static str,
}

/// Public servers for `network`. Regtest has none: point it at your own server.
pub fn presets(network: Network) -> Vec<Preset> {
    use SourceKind::*;
    let p = |id, name, kind, url| Preset { id, name, kind, url };
    match network {
        Network::Bitcoin => vec![
            p("alby-esplora", "Alby", Esplora, "https://electrs.getalbypro.com"),
            p("mempool-esplora", "mempool.space", Esplora, "https://mempool.space/api"),
            p("blockstream-esplora", "Blockstream", Esplora, "https://blockstream.info/api"),
        ],
        Network::Signet => {
            vec![p("mempool-esplora", "mempool.space", Esplora, "https://mempool.space/signet/api")]
        }
        Network::Testnet4 => vec![p(
            "mempool-esplora",
            "mempool.space",
            Esplora,
            "https://mempool.space/testnet4/api",
        )],
        Network::Testnet => vec![
            p("mempool-esplora", "mempool.space", Esplora, "https://mempool.space/testnet/api"),
            p(
                "blockstream-esplora",
                "Blockstream",
                Esplora,
                "https://blockstream.info/testnet/api",
            ),
        ],
        Network::Regtest => Vec::new(),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ChainSourceError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

fn bad<T>(m: &str) -> Result<T, ChainSourceError> {
    Err(ChainSourceError::BadRequest(m.into()))
}

/// No characters that could break the generated config or a shell argument.
fn plain(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\' | '\''))
}

fn host_port(s: &str) -> bool {
    s.rsplit_once(':').is_some_and(|(host, port)| {
        !host.is_empty() && !host.contains('/') && port.parse::<u16>().is_ok_and(|p| p > 0)
    })
}

/// Checks and normalises an Electrum or Esplora URL.
pub fn validate_url(kind: SourceKind, url: &str) -> Result<String, ChainSourceError> {
    let url = url.trim().trim_end_matches('/');
    if url.is_empty() {
        return bad("enter the server URL");
    }
    if !plain(url, 500) {
        return bad("the URL contains characters that are not allowed");
    }
    match kind {
        SourceKind::Electrum => {
            let rest = url.strip_prefix("ssl://").or_else(|| url.strip_prefix("tcp://"));
            let Some(rest) = rest else {
                return bad("an Electrum URL starts with ssl:// or tcp://, e.g. ssl://host:50002");
            };
            if !host_port(rest) {
                return bad("an Electrum URL needs a host and port, e.g. ssl://host:50002");
            }
        }
        SourceKind::Esplora => {
            let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
            if !rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/')) {
                return bad("an Esplora URL starts with https://, e.g. https://mempool.space/api");
            }
        }
        _ => return bad("not a server URL kind"),
    }
    Ok(url.to_string())
}

/// What the owner submits in Settings.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceRequest {
    pub kind: Option<SourceKind>,
    pub url: Option<String>,
    pub rpc_address: Option<String>,
    pub rpc_user: Option<String>,
    /// Empty keeps the stored password when address and user are unchanged.
    pub rpc_password: Option<String>,
    /// `token` to use `rpc_token` (hex) instead of a user and password.
    pub rpc_auth: Option<String>,
    /// Empty keeps the stored token when the address is unchanged.
    pub rpc_token: Option<String>,
}

/// Reads and writes the chain source files in the handoff directory.
pub struct ChainSourceStore {
    dir: PathBuf,
}

impl ChainSourceStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ChainSourceStore { dir: dir.into() }
    }

    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_str(&std::fs::read_to_string(self.dir.join(name)).ok()?).ok()
    }

    /// The owner's choice, if any.
    pub fn requested(&self) -> Option<ChainSource> {
        self.read(REQUEST)
    }

    /// The source the node runs with, as its entrypoint reported it.
    pub fn active(&self) -> Option<ActiveSource> {
        self.read(ACTIVE)
    }

    /// Whether the node still has to restart to apply the owner's choice.
    pub fn restart_pending(&self) -> bool {
        match self.requested() {
            None => false,
            Some(r) => self.active().and_then(|a| a.request_id).as_deref() != Some(r.id.as_str()),
        }
    }

    /// Why the node cannot start with the owner's choice, as its entrypoint reported it.
    pub fn problem(&self) -> Option<String> {
        let problem: Problem = self.read(PROBLEM)?;
        let current = self.requested().map(|r| r.id).unwrap_or_default();
        (problem.request_id == current).then_some(problem.message)
    }

    /// Whether the node reads the chain from the stack's default bitcoind, the one
    /// Allod watches for sync progress and fee estimates. Unknown counts as yes.
    pub fn uses_default_bitcoind(&self) -> bool {
        let Some(active) = self.active() else { return true };
        let custom = self.requested().is_some_and(|r| {
            r.kind == SourceKind::Bitcoind
                && !r.standby
                && active.request_id.as_deref() == Some(r.id.as_str())
        });
        active.kind == "bitcoind" && !custom
    }

    /// Whether the node is meant to run on the stack's default source (`ALLOD_CHAIN`):
    /// the owner never picked another one in Settings, or picked the default again.
    pub fn default_in_use(&self) -> bool {
        self.requested().is_none_or(|r| r.kind == SourceKind::Default)
    }

    /// Whether the owner chose the standby bitcoind (applied or still restarting).
    pub fn wants_standby(&self) -> bool {
        self.requested().is_some_and(|r| r.standby)
    }

    /// Points ldk-server at the standby bitcoind (`standby_bitcoind`).
    pub fn request_standby(
        &self,
        standby: &crate::standby_bitcoind::StandbyBitcoind,
    ) -> Result<ChainSource, ChainSourceError> {
        let source = ChainSource {
            kind: SourceKind::Bitcoind,
            url: None,
            rpc_address: Some(standby.rpc_address().to_string()),
            rpc_user: Some(standby.rpc_user().to_string()),
            rpc_password: Some(standby.rpc_pass().to_string()),
            rpc_token: None,
            standby: true,
            id: new_id(),
        };
        self.write(&source)?;
        Ok(source)
    }

    /// What the gossip sidecar may know of the owner's choice: a bitcoind and its sign-in,
    /// else only that the default applies. It talks to unknown peers, so it gets this copy
    /// and not the handoff directory, which has the node's macaroon.
    fn gossip_copy(&self) -> String {
        let copy = match self.requested() {
            Some(r) if r.kind == SourceKind::Bitcoind => serde_json::json!({
                "kind": "bitcoind",
                "rpc_address": r.rpc_address,
                "rpc_user": r.rpc_user,
                "rpc_password": r.rpc_password,
                "rpc_token": r.rpc_token,
            }),
            _ => serde_json::json!({ "kind": "default" }),
        };
        copy.to_string()
    }

    /// Brings the gossip sidecar's copy in `dir` up to date. Returns whether it changed.
    pub fn sync_gossip_copy(&self, dir: &std::path::Path) -> std::io::Result<bool> {
        let file = dir.join(GOSSIP_COPY);
        let copy = self.gossip_copy();
        if std::fs::read_to_string(&file).is_ok_and(|have| have.trim_end() == copy) {
            return Ok(false);
        }
        allod_keys::write_file_with_mode(&file, &copy, 0o600)?;
        Ok(true)
    }

    /// Keeps that copy current, whoever writes the choice (Settings, setup, the standby
    /// bitcoind).
    pub async fn keep_gossip_copy(&self, dir: &std::path::Path) {
        let mut failing = false;
        loop {
            match self.sync_gossip_copy(dir) {
                Ok(_) => failing = false,
                Err(e) if !failing => {
                    failing = true;
                    tracing::warn!(dir = %dir.display(), error = %e,
                        "cannot tell the gossip sidecar which Bitcoin node to use");
                }
                Err(_) => {}
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    }

    fn write(&self, source: &ChainSource) -> Result<(), ChainSourceError> {
        std::fs::create_dir_all(&self.dir)?;
        let text = serde_json::to_string(source).expect("serializable");
        allod_keys::write_file_with_mode(&self.dir.join(REQUEST), &text, 0o600)?;
        Ok(())
    }

    /// Checks and saves the owner's choice. ldk-server's entrypoint notices it and
    /// restarts the node with the new source.
    pub fn request(&self, req: SourceRequest) -> Result<ChainSource, ChainSourceError> {
        let source = self.prepare(req)?;
        self.write(&source)?;
        Ok(source)
    }

    /// Like [`Self::request`], but a Bitcoin node has to answer first: a node that cannot
    /// be used is refused with the reason, and the Lightning node keeps its source.
    pub async fn request_tested(
        &self,
        req: SourceRequest,
        network: Network,
    ) -> Result<ChainSource, ChainSourceError> {
        let source = self.prepare(req)?;
        if source.kind == SourceKind::Bitcoind {
            test_bitcoind(&source, network).await.map_err(ChainSourceError::BadRequest)?;
        }
        self.write(&source)?;
        Ok(source)
    }

    /// Checks the owner's choice and fills in the stored secret.
    fn prepare(&self, req: SourceRequest) -> Result<ChainSource, ChainSourceError> {
        let Some(kind) = req.kind else { return bad("choose a chain source") };
        let mut source = ChainSource {
            kind,
            url: None,
            rpc_address: None,
            rpc_user: None,
            rpc_password: None,
            rpc_token: None,
            standby: false,
            id: new_id(),
        };
        match kind {
            SourceKind::Default => {}
            SourceKind::Electrum => {
                return bad(
                    "the Lightning node no longer supports Electrum servers: choose an Esplora server or a Bitcoin Core node",
                );
            }
            SourceKind::Esplora => {
                source.url = Some(validate_url(kind, req.url.as_deref().unwrap_or(""))?);
            }
            SourceKind::Bitcoind => {
                let address = req.rpc_address.as_deref().unwrap_or("").trim();
                let address =
                    address.strip_prefix("http://").unwrap_or(address).trim_end_matches('/');
                if !plain(address, 300) || !host_port(address) {
                    return bad(
                        "enter the node's RPC address as host:port, e.g. 192.168.1.10:8332",
                    );
                }
                if req.rpc_auth.as_deref() == Some("token") {
                    let mut token = req.rpc_token.unwrap_or_default().trim().to_string();
                    if token.len() > 7 && token[..7].eq_ignore_ascii_case("bearer ") {
                        token = token[7..].trim().to_string();
                    }
                    if token.is_empty() {
                        // Keep the stored token when only re-saving the same node.
                        token = self
                            .requested()
                            .filter(|r| {
                                r.kind == SourceKind::Bitcoind
                                    && r.rpc_address.as_deref() == Some(address)
                            })
                            .and_then(|r| r.rpc_token)
                            .unwrap_or_default();
                    }
                    if token.is_empty()
                        || token.len() > 500
                        || !token.chars().all(|c| c.is_ascii_hexdigit())
                    {
                        return bad("enter the RPC token as hexadecimal characters");
                    }
                    source.rpc_address = Some(address.to_string());
                    source.rpc_token = Some(token);
                    return Ok(source);
                }
                let user = req.rpc_user.as_deref().unwrap_or("").trim();
                if !plain(user, 200) || user.contains(':') {
                    return bad("enter the RPC user name (no spaces, quotes or colons)");
                }
                let mut password = req.rpc_password.unwrap_or_default();
                if password.is_empty() {
                    // Keep the stored password when only re-saving the same node.
                    password = self
                        .requested()
                        .filter(|r| {
                            r.kind == SourceKind::Bitcoind
                                && r.rpc_address.as_deref() == Some(address)
                                && r.rpc_user.as_deref() == Some(user)
                        })
                        .and_then(|r| r.rpc_password)
                        .unwrap_or_default();
                }
                if !plain(&password, 500) {
                    return bad("enter the RPC password (no spaces or quotes)");
                }
                source.rpc_address = Some(address.to_string());
                source.rpc_user = Some(user.to_string());
                source.rpc_password = Some(password);
            }
        }
        Ok(source)
    }
}

/// Asks a Bitcoin node for its chain. Fails with what the owner should know: not reachable,
/// sign-in refused, not a Bitcoin node, another network. One that takes the connection but
/// answers slowly passes: a busy node can take minutes.
async fn test_bitcoind(source: &ChainSource, network: Network) -> Result<(), String> {
    use std::time::Duration;
    let address = source.rpc_address.as_deref().unwrap_or_default();
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    let request = http.post(format!("http://{address}/")).json(&serde_json::json!({
        "jsonrpc": "1.0", "id": "allod", "method": "getblockchaininfo", "params": [],
    }));
    let (request, sign_in) = match &source.rpc_token {
        Some(token) => (request.bearer_auth(token), "token"),
        None => (
            request.basic_auth(
                source.rpc_user.as_deref().unwrap_or_default(),
                source.rpc_password.as_deref(),
            ),
            "user and password",
        ),
    };
    let not_a_node = || format!("{address} does not answer like a Bitcoin node");
    let response = match request.send().await {
        Ok(r) => r,
        Err(e) if e.is_connect() => {
            return Err(format!(
                "cannot connect to a Bitcoin node at {address}: check the address, and that the node accepts RPC connections from this machine"
            ));
        }
        Err(e) if e.is_timeout() => return Ok(()),
        Err(_) => return Err(not_a_node()),
    };
    match response.status().as_u16() {
        401 | 403 => {
            return Err(format!("the Bitcoin node at {address} refused the RPC {sign_in}"))
        }
        // Bitcoin Core answers RPC errors with 500 (still starting, for one).
        200 | 500 | 503 => {}
        status => return Err(format!("{} (HTTP {status})", not_a_node())),
    }
    let body = match allod_lnurl::bounded_response_bytes(response, 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => return Ok(()),
    };
    let reply: serde_json::Value = serde_json::from_slice(&body).map_err(|_| not_a_node())?;
    let expected = match network {
        Network::Bitcoin => "main",
        Network::Testnet => "test",
        Network::Testnet4 => "testnet4",
        Network::Signet => "signet",
        Network::Regtest => "regtest",
    };
    match reply["result"]["chain"].as_str() {
        Some(chain) if chain != expected => Err(format!(
            "the Bitcoin node at {address} is on another network ({chain}, this wallet needs {expected})"
        )),
        _ => Ok(()),
    }
}

fn new_id() -> String {
    let mut b = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut b);
    hex::encode(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(kind: SourceKind) -> SourceRequest {
        SourceRequest { kind: Some(kind), ..Default::default() }
    }

    #[test]
    fn validates_urls() {
        use SourceKind::*;
        assert_eq!(
            validate_url(Electrum, " ssl://h.example:50002 ").unwrap(),
            "ssl://h.example:50002"
        );
        assert!(validate_url(Electrum, "tcp://10.0.0.2:50001").is_ok());
        assert!(validate_url(Electrum, "https://h.example").is_err());
        assert!(validate_url(Electrum, "ssl://h.example").is_err());
        assert!(validate_url(Electrum, "ssl://:50002").is_err());
        assert_eq!(
            validate_url(Esplora, "https://mempool.space/api/").unwrap(),
            "https://mempool.space/api"
        );
        assert!(validate_url(Esplora, "http://abc.onion/api").is_ok());
        assert!(validate_url(Esplora, "ssl://h:1").is_err());
        assert!(validate_url(Esplora, "https://").is_err());
        assert!(validate_url(Esplora, "https://a\"b").is_err());
        assert!(validate_url(Esplora, "").is_err());
    }

    #[test]
    fn the_gossip_copy_follows_the_choice_and_holds_nothing_else() {
        let (handoff, gossip) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let store = ChainSourceStore::new(handoff.path());
        let copy = || -> serde_json::Value {
            let text = std::fs::read_to_string(gossip.path().join(GOSSIP_COPY)).unwrap();
            serde_json::from_str(&text).unwrap()
        };
        assert!(store.sync_gossip_copy(gossip.path()).unwrap());
        assert_eq!(copy(), serde_json::json!({ "kind": "default" }));

        let node = SourceRequest {
            rpc_address: Some("10.0.0.2:8332".into()),
            rpc_user: Some("u".into()),
            rpc_password: Some("p".into()),
            ..req(SourceKind::Bitcoind)
        };
        store.request(node.clone()).unwrap();
        assert!(store.sync_gossip_copy(gossip.path()).unwrap());
        assert_eq!(copy()["rpc_address"], "10.0.0.2:8332");
        assert_eq!(copy()["rpc_password"], "p");
        // The same node saved again (a new id) is no change for the sidecar.
        store.request(node).unwrap();
        assert!(!store.sync_gossip_copy(gossip.path()).unwrap());

        store
            .request(SourceRequest {
                url: Some("https://mempool.space/api".into()),
                ..req(SourceKind::Esplora)
            })
            .unwrap();
        assert!(store.sync_gossip_copy(gossip.path()).unwrap());
        assert_eq!(copy(), serde_json::json!({ "kind": "default" }));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = std::fs::metadata(gossip.path().join(GOSSIP_COPY)).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn electrum_cannot_be_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChainSourceStore::new(dir.path());
        let err = store
            .request(SourceRequest {
                url: Some("ssl://electrum.getalbypro.com:50002".into()),
                ..req(SourceKind::Electrum)
            })
            .unwrap_err();
        assert!(err.to_string().contains("Esplora"), "{err}");
    }

    #[test]
    fn presets_are_valid() {
        for n in [Network::Bitcoin, Network::Signet, Network::Testnet4, Network::Testnet] {
            for p in presets(n) {
                assert_eq!(validate_url(p.kind, p.url).unwrap(), p.url, "{}", p.id);
            }
        }
        assert!(presets(Network::Regtest).is_empty());
    }

    #[test]
    fn bitcoind_request_keeps_password() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChainSourceStore::new(dir.path());
        let mut r = req(SourceKind::Bitcoind);
        r.rpc_address = Some("10.0.0.5:8332".into());
        r.rpc_user = Some("ldk".into());
        assert!(store.request(r.clone()).is_err(), "password required");
        r.rpc_password = Some("secret".into());
        store.request(r.clone()).unwrap();
        r.rpc_password = Some(String::new());
        let s = store.request(r.clone()).unwrap();
        assert_eq!(s.rpc_password.as_deref(), Some("secret"));
        assert!(serde_json::to_string(&s.view()).unwrap().find("secret").is_none());
        r.rpc_user = Some("other".into());
        assert!(store.request(r.clone()).is_err(), "new user needs a password");
        r.rpc_address = Some("10.0.0.5".into());
        r.rpc_password = Some("x".into());
        assert!(store.request(r).is_err(), "port required");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(REQUEST)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn bitcoind_request_with_token() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChainSourceStore::new(dir.path());
        let mut r = req(SourceKind::Bitcoind);
        r.rpc_address = Some("10.0.0.5:8332".into());
        r.rpc_auth = Some("token".into());
        assert!(store.request(r.clone()).is_err(), "token required");
        r.rpc_token = Some("not hex".into());
        assert!(store.request(r.clone()).is_err(), "hex only");
        r.rpc_token = Some("Bearer ab01CD\n".into());
        let s = store.request(r.clone()).unwrap();
        assert_eq!(s.rpc_token.as_deref(), Some("ab01CD"));
        assert!(s.rpc_user.is_none() && s.rpc_password.is_none());
        let v = serde_json::to_string(&s.view()).unwrap();
        assert!(v.contains(r#""rpc_auth":"token""#) && !v.contains("ab01"), "{v}");
        r.rpc_token = Some(String::new());
        assert_eq!(store.request(r.clone()).unwrap().rpc_token.as_deref(), Some("ab01CD"));
        r.rpc_address = Some("10.0.0.6:8332".into());
        assert!(store.request(r).is_err(), "new address needs a token");
    }

    #[test]
    fn request_and_active() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChainSourceStore::new(dir.path());
        assert!(store.requested().is_none());
        assert!(!store.restart_pending());
        assert!(store.request(SourceRequest::default()).is_err());
        let mut r = req(SourceKind::Esplora);
        r.url = Some("ftp://x".into());
        assert!(store.request(r.clone()).is_err());
        r.url = Some("https://mempool.space/api".into());
        let s = store.request(r).unwrap();
        assert_eq!(store.requested(), Some(s.clone()));
        assert!(store.restart_pending());
        std::fs::write(
            dir.path().join(ACTIVE),
            format!(
                r#"{{"mode":"esplora","kind":"esplora","url":"https://mempool.space/api","request_id":"{}"}}"#,
                s.id
            ),
        )
        .unwrap();
        assert!(!store.restart_pending());
        assert_eq!(store.active().unwrap().mode, "esplora");
        assert!(!store.uses_default_bitcoind());
        std::fs::write(dir.path().join(ACTIVE), r#"{"mode":"bundled","kind":"bitcoind"}"#).unwrap();
        assert!(store.uses_default_bitcoind());
        let d = store.request(req(SourceKind::Default)).unwrap();
        assert_ne!(d.id, s.id);
        assert!(store.restart_pending());
    }

    #[test]
    fn standby_counts_as_watched_bitcoind() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChainSourceStore::new(dir.path());
        let standby = crate::standby_bitcoind::StandbyBitcoind::new(
            dir.path(),
            "allod_bitcoind_1:8332",
            "ldk",
            "pw",
        );
        assert!(!store.wants_standby());
        let s = store.request_standby(&standby).unwrap();
        assert!(store.wants_standby());
        let raw = std::fs::read_to_string(dir.path().join(REQUEST)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        // ldk-server's entrypoint reads it as an ordinary Bitcoin Core source.
        assert_eq!(v["kind"], "bitcoind");
        assert_eq!(v["rpc_address"], "allod_bitcoind_1:8332");
        assert_eq!(v["rpc_password"], "pw");
        assert!(s.view().standby);
        std::fs::write(
            dir.path().join(ACTIVE),
            format!(
                r#"{{"mode":"external-bitcoind","kind":"bitcoind","rpc_address":"allod_bitcoind_1:8332","request_id":"{}"}}"#,
                s.id
            ),
        )
        .unwrap();
        assert!(store.uses_default_bitcoind(), "Allod watches the standby node itself");
        // Re-saving the same node from the Settings form is a custom node again.
        let mut r = req(SourceKind::Bitcoind);
        r.rpc_address = Some("allod_bitcoind_1:8332".into());
        r.rpc_user = Some("ldk".into());
        r.rpc_password = Some("pw".into());
        store.request(r).unwrap();
        assert!(!store.wants_standby());
    }
}
