//! Optional fast sync (AssumeUTXO) for the bundled bitcoind. Allod only writes the
//! owner's choice into the control directory shared with the bitcoind container; the
//! helper there (`images/bitcoind/assumeutxo.sh`) downloads the snapshot, waits for the
//! headers and calls `loadtxoutset`, and reports progress back in the same directory.
//! bitcoind accepts only snapshots whose hash is built into its release.

use std::path::{Path, PathBuf};

use allod_types::Network;
use serde::Serialize;
use serde_json::Value;

const REQUEST: &str = "fastsync-request.json";
const STATUS: &str = "fastsync-status.json";

/// A snapshot the bundled Bitcoin Core release (31.x) accepts, from a public mirror or a
/// copy on this device.
#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    pub height: u32,
    pub url: String,
    pub source: String,
}

/// Snapshots for the bundled bitcoind's network, newest first.
pub fn suggestion(network: Network) -> Option<Suggestion> {
    let (height, url) = match network {
        Network::Bitcoin => (935_000, "https://files-vps02.jaonoctus.dev/utxo-935000.dat"),
        Network::Signet => (290_000, "https://files-vps02.jaonoctus.dev/utxo-signet-290000.dat"),
        Network::Testnet4 => {
            (120_000, "https://files-vps02.jaonoctus.dev/utxo-testnet4-120000.dat")
        }
        _ => return None,
    };
    Some(Suggestion {
        height,
        url: url.to_string(),
        source: "bitcoin-snapshots.jaonoctus.dev".to_string(),
    })
}

/// Snapshot height from a file name such as `utxo-935000.dat` or `utxo-signet-290000.dat`.
pub fn height_from_url(url: &str) -> Option<u32> {
    let name = url.rsplit('/').next()?.strip_suffix(".dat")?;
    name.rsplit('-').next()?.parse().ok()
}

#[derive(Debug, thiserror::Error)]
pub enum FastSyncError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub struct FastSync {
    dir: PathBuf,
    /// A snapshot shipped with this device (`ALLOD_FASTSYNC_URL`, e.g. the appliance image
    /// serving it from its USB stick). Suggested instead of the public mirror.
    local_url: Option<String>,
}

impl FastSync {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        FastSync { dir: dir.into(), local_url: None }
    }

    pub fn with_local_url(mut self, url: Option<String>) -> Self {
        self.local_url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
        self
    }

    /// The snapshot to suggest: the device's own copy when configured, else the mirror's.
    pub fn suggestion(&self, network: Option<Network>) -> Option<Suggestion> {
        let mirror = network.and_then(suggestion);
        match &self.local_url {
            Some(url) => Some(Suggestion {
                height: height_from_url(url).or(mirror.map(|m| m.height))?,
                url: url.clone(),
                source: "this device".to_string(),
            }),
            None => mirror,
        }
    }

    fn path(&self, f: &str) -> PathBuf {
        self.dir.join(f)
    }

    /// The opt-in block filters of the same bitcoind (one control directory).
    pub fn block_filters(&self) -> crate::blockfilters::BlockFilters {
        crate::blockfilters::BlockFilters::new(&self.dir)
    }

    /// Height of the snapshot a fast sync would load: the requested one, else the
    /// suggestion.
    pub fn snapshot_height(&self, network: Option<Network>) -> Option<u32> {
        self.requested_url()
            .as_deref()
            .and_then(height_from_url)
            .or_else(|| self.suggestion(network).map(|s| s.height))
    }

    /// Whether a snapshot is requested or being fetched or loaded.
    pub fn under_way(&self) -> bool {
        self.requested_url().is_some()
            || matches!(
                self.state().as_deref(),
                Some(
                    "downloading"
                        | "download_error"
                        | "waiting_for_headers"
                        | "loading"
                        | "load_interrupted"
                )
            )
    }

    /// Whether the snapshot is being loaded or was loaded.
    pub fn loaded(&self) -> bool {
        matches!(self.state().as_deref(), Some("loading" | "loaded"))
    }

    /// Asks bitcoind's helper to fast-sync from `url`.
    pub fn request(&self, url: &str) -> Result<(), FastSyncError> {
        let url = url.trim();
        let ok = (url.starts_with("https://") || url.starts_with("http://"))
            && url.len() < 2000
            && !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\');
        if !ok {
            return Err(FastSyncError::BadRequest(
                "enter an https:// URL of a UTXO snapshot".into(),
            ));
        }
        if matches!(
            self.state().as_deref(),
            Some(
                "downloading"
                    | "download_error"
                    | "waiting_for_headers"
                    | "loading"
                    | "load_interrupted"
                    | "loaded"
            )
        ) {
            return Err(FastSyncError::BadRequest("fast sync is already under way".into()));
        }
        let _ = std::fs::remove_file(self.path(STATUS));
        write_atomic(&self.path(REQUEST), &serde_json::json!({ "url": url }).to_string())?;
        Ok(())
    }

    /// Cancels a request that has not been loaded yet (the helper stops downloading).
    pub fn cancel(&self) -> Result<(), FastSyncError> {
        if matches!(self.state().as_deref(), Some("loading" | "loaded")) {
            return Err(FastSyncError::BadRequest("the snapshot is already being loaded".into()));
        }
        match std::fs::remove_file(self.path(REQUEST)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn requested_url(&self) -> Option<String> {
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(self.path(REQUEST)).ok()?).ok()?;
        v.get("url")?.as_str().map(str::to_string)
    }

    /// The helper's last report, as written.
    pub fn status(&self) -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(self.path(STATUS)).ok()?).ok()
    }

    fn state(&self) -> Option<String> {
        self.status()?.get("state")?.as_str().map(str::to_string)
    }
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_status_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let fs = FastSync::new(dir.path());
        assert!(fs.request("ftp://x").is_err());
        assert!(fs.request("https://x/a\"b").is_err());
        fs.request("https://example.com/utxo-935000.dat").unwrap();
        assert_eq!(fs.requested_url().as_deref(), Some("https://example.com/utxo-935000.dat"));
        std::fs::write(
            dir.path().join(STATUS),
            r#"{"state":"downloading","bytes":10,"total":100}"#,
        )
        .unwrap();
        assert_eq!(fs.status().unwrap()["bytes"], 10);
        assert!(fs.request("https://other").is_err(), "already under way");
        fs.cancel().unwrap();
        assert!(fs.requested_url().is_none());
        std::fs::write(dir.path().join(STATUS), r#"{"state":"loading"}"#).unwrap();
        assert!(fs.cancel().is_err());
        assert_eq!(suggestion(Network::Bitcoin).unwrap().height, 935_000);
        assert!(suggestion(Network::Regtest).is_none());
    }

    #[test]
    fn local_snapshot_is_suggested_first() {
        let dir = tempfile::tempdir().unwrap();
        let fs = FastSync::new(dir.path());
        assert_eq!(
            fs.suggestion(Some(Network::Bitcoin)).unwrap().source,
            "bitcoin-snapshots.jaonoctus.dev"
        );
        let fs = fs.with_local_url(Some("http://allod-usb:8088/utxo-935000.dat".into()));
        let s = fs.suggestion(Some(Network::Bitcoin)).unwrap();
        assert_eq!(
            (s.height, s.url.as_str(), s.source.as_str()),
            (935_000, "http://allod-usb:8088/utxo-935000.dat", "this device")
        );
        let fs = FastSync::new(dir.path()).with_local_url(Some("http://h/snapshot.dat".into()));
        assert_eq!(
            fs.suggestion(Some(Network::Bitcoin)).unwrap().height,
            935_000,
            "height from the mirror's entry"
        );
        assert!(FastSync::new(dir.path())
            .with_local_url(Some(" ".into()))
            .suggestion(Some(Network::Regtest))
            .is_none());
    }
}
