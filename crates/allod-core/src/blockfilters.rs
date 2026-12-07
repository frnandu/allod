//! Opt-in compact block filters (BIP158) for the stack's own bitcoind, chosen in the
//! setup wizard (SPEC §2.3.2). Allod is not a filter client itself: the owner keeps them
//! for other wallets and tools (`getblockfilter`, BIP157). A pruned node can only keep an
//! index that ran from the genesis block on, so the choice is open while the node is
//! fresh. Allod writes the request into the control directory shared with the bitcoind
//! container; the helper there (`images/bitcoind/blockfilters.sh`) restarts bitcoind with
//! the index and reports what the wizard needs in the same directory.

use std::path::{Path, PathBuf};

use allod_types::Network;
use serde::Serialize;
use serde_json::Value;

const REQUEST: &str = "blockfilters-request.json";
const STATUS: &str = "blockfilters-status.json";
const MIB: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum BlockFiltersError {
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub struct BlockFilters {
    dir: PathBuf,
}

/// Disk needed to fast-sync with block filters on a pruned node. The index runs on the
/// background chainstate, from genesis up to the snapshot, and bitcoind does not prune a
/// block the index has not seen: every block after the snapshot stays on disk until
/// background validation reaches the snapshot height.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FastSyncRoom {
    pub snapshot_height: u32,
    /// Blocks after the snapshot, kept until background validation catches up.
    pub post_snapshot_bytes: u64,
    /// Prune target, what pruning never shrinks (chainstate, filters, logs) and the
    /// blocks after the snapshot.
    pub needed_bytes: u64,
    /// Free space on bitcoind's volume plus what bitcoind already stores there.
    pub space_bytes: u64,
    pub fits: bool,
}

impl BlockFilters {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        BlockFilters { dir: dir.into() }
    }

    fn path(&self, f: &str) -> PathBuf {
        self.dir.join(f)
    }

    /// The helper's last report, as written.
    pub fn status(&self) -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(self.path(STATUS)).ok()?).ok()
    }

    /// The helper's word for the choice (see `blockfilters.sh`).
    pub fn state(&self) -> Option<String> {
        self.status()?.get("state")?.as_str().map(str::to_string)
    }

    pub fn requested(&self) -> bool {
        self.path(REQUEST).exists()
    }

    /// Asks the helper to keep block filters. Only while the node can still index from the
    /// first block (the helper reports `available`; asking again is harmless).
    pub fn request(&self) -> Result<(), BlockFiltersError> {
        match self.state().as_deref() {
            Some("available" | "restarting") => {}
            Some("active") => return Ok(()),
            Some("after_sync") => {
                return Err(BlockFiltersError::Conflict(
                    "this node keeps every block and builds block filters after the initial sync anyway"
                        .into(),
                ))
            }
            Some("too_late") => {
                return Err(BlockFiltersError::Conflict(
                    "this pruned node has already deleted its oldest blocks; block filters need a new sync from the first block"
                        .into(),
                ))
            }
            Some("disabled") => {
                return Err(BlockFiltersError::Conflict(
                    "block filters are turned off on the host (BITCOIN_BLOCKFILTERINDEX=0)".into(),
                ))
            }
            Some("host_setting") => {
                return Err(BlockFiltersError::Conflict(
                    "blockfilterindex is set in BITCOIN_EXTRA_CONF on the host".into(),
                ))
            }
            Some("failed") => {
                return Err(BlockFiltersError::Conflict(
                    "bitcoind restarted without the block filter index; see its log".into(),
                ))
            }
            _ => {
                return Err(BlockFiltersError::Conflict(
                    "the Bitcoin node has not reported yet; try again in a minute".into(),
                ))
            }
        }
        write_atomic(&self.path(REQUEST), r#"{"keep":true}"#)?;
        Ok(())
    }

    /// Withdraws the request before the index runs. A running index is kept: on a pruned
    /// node it could never start again.
    pub fn cancel(&self) -> Result<(), BlockFiltersError> {
        if self.state().as_deref() == Some("active") {
            return Err(BlockFiltersError::Conflict(
                "the block filter index is already being built".into(),
            ));
        }
        match std::fs::remove_file(self.path(REQUEST)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Whether the index would run during a fast sync (requested, or already running).
    pub fn wanted(&self) -> bool {
        self.requested() || self.state().as_deref() == Some("active")
    }

    /// Disk check for fast sync together with block filters; `None` for an unpruned
    /// node (it keeps every block anyway) or before the helper reported.
    pub fn fast_sync_room(
        &self,
        network: Network,
        headers: Option<u64>,
        snapshot_height: u32,
        now: u64,
    ) -> Option<FastSyncRoom> {
        room(&self.status()?, network, headers, snapshot_height, now)
    }
}

/// Average block size used for the estimate, rounded up from recent blocks.
fn avg_block_bytes(network: Network) -> u64 {
    match network {
        Network::Bitcoin => 1_800_000,
        Network::Testnet4 => 1_000_000,
        _ => 300_000,
    }
}

/// The chain tip: bitcoind's headers once it has them all, else (mainnet) a count from a
/// known height, one block per ten minutes. Early in a sync the headers can still be
/// below the snapshot.
fn tip_estimate(network: Network, headers: Option<u64>, now: u64) -> u64 {
    let by_clock = match network {
        // Height 974,500 on 2026-11-04 12:00 UTC.
        Network::Bitcoin => 974_500 + now.saturating_sub(1_793_793_600) / 600,
        _ => 0,
    };
    headers.unwrap_or(0).max(by_clock)
}

fn room(
    status: &Value,
    network: Network,
    headers: Option<u64>,
    snapshot_height: u32,
    now: u64,
) -> Option<FastSyncRoom> {
    let n = |k: &str| status.get(k).and_then(Value::as_u64);
    let prune_mib = n("prune_mib")?;
    if prune_mib == 0 {
        return None;
    }
    let blocks = tip_estimate(network, headers, now).saturating_sub(snapshot_height.into());
    let post_snapshot_bytes = blocks * avg_block_bytes(network);
    let needed_bytes = (prune_mib + n("reserve_mib").unwrap_or(0)) * MIB + post_snapshot_bytes;
    let space_bytes = n("free_bytes")? + n("used_bytes").unwrap_or(0);
    Some(FastSyncRoom {
        snapshot_height,
        post_snapshot_bytes,
        needed_bytes,
        space_bytes,
        fits: space_bytes >= needed_bytes,
    })
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GB: u64 = 1_000_000_000;

    fn report(dir: &Path, v: Value) {
        std::fs::write(dir.join(STATUS), v.to_string()).unwrap();
    }

    #[test]
    fn request_follows_the_helpers_report() {
        let dir = tempfile::tempdir().unwrap();
        let bf = BlockFilters::new(dir.path());
        assert!(bf.request().is_err(), "nothing reported yet");
        for state in ["too_late", "after_sync", "disabled", "host_setting", "failed"] {
            report(dir.path(), json!({ "state": state }));
            assert!(bf.request().is_err(), "{state}");
            assert!(!bf.requested());
        }
        report(dir.path(), json!({ "state": "available" }));
        bf.request().unwrap();
        assert!(bf.requested() && bf.wanted());
        bf.request().unwrap();
        bf.cancel().unwrap();
        assert!(!bf.requested() && !bf.wanted());
        bf.cancel().unwrap();
        report(dir.path(), json!({ "state": "active" }));
        assert!(bf.wanted(), "a running index counts during a fast sync");
        assert!(bf.cancel().is_err(), "a running index is kept");
    }

    #[test]
    fn fast_sync_room_counts_the_blocks_after_the_snapshot() {
        let now = 1_793_793_600;
        let st = |free: u64| json!({"prune_mib": 10_000, "reserve_mib": 24_000, "free_bytes": free, "used_bytes": GB});
        // 39,500 blocks after the snapshot at 1.8 MB: 71.1 GB on top of the 34,000 MiB.
        let r = room(&st(200 * GB), Network::Bitcoin, Some(974_500), 935_000, now).unwrap();
        assert_eq!(r.post_snapshot_bytes, 39_500 * 1_800_000);
        assert_eq!(r.needed_bytes, 34_000 * MIB + 71_100_000_000);
        assert_eq!(r.space_bytes, 201 * GB);
        assert!(r.fits);
        let r = room(&st(80 * GB), Network::Bitcoin, Some(974_500), 935_000, now).unwrap();
        assert!(!r.fits, "a 80 GB disk cannot hold them");
        // Headers still below the snapshot: the clock gives the tip.
        let later = now + 600 * 1000;
        let r = room(&st(200 * GB), Network::Bitcoin, Some(100), 935_000, later).unwrap();
        assert_eq!(r.post_snapshot_bytes, 40_500 * 1_800_000);
        let unpruned = json!({"prune_mib": 0, "free_bytes": GB});
        assert!(room(&unpruned, Network::Bitcoin, None, 935_000, now).is_none());
        assert!(room(&json!({}), Network::Bitcoin, None, 935_000, now).is_none());
        let r = room(&st(10 * GB), Network::Signet, Some(300_000), 290_000, now).unwrap();
        assert_eq!(r.post_snapshot_bytes, 10_000 * 300_000);
    }
}
