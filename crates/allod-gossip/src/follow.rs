//! Keeps the funding checks current without reading the UTXO set again.
//!
//! A full scan ([`crate::verify`]) says which channels are open at one block. From there:
//! - every new block's inputs are compared with the known funding outputs, so a channel is
//!   closed as soon as its closing transaction confirms;
//! - a newly announced channel names its block and the transaction's position in it, so that
//!   one block and one `gettxout` check it.
//!
//! What this cannot answer goes to the next full scan: a channel whose funding block is
//! pruned, or a chain that moved too far (long downtime, deep reorganization).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;
use std::sync::RwLock;

use lightning::bitcoin::{Block, BlockHash, OutPoint, Txid};
use serde::{Deserialize, Serialize};

use crate::verify::{
    btc_to_sats, hex_decode, hex_string, scid_block, scid_tx_index, scid_vout, Bitcoind, Check,
    ScanResult, Verdict,
};

/// Blocks to catch up on before one full scan is the cheaper way (about a week).
const MAX_CATCH_UP: u32 = 1_000;
/// New channels spread over more blocks than this wait for a full scan instead.
const MAX_FUNDING_BLOCKS: usize = if cfg!(test) { 20 } else { 500 };
/// Closures are remembered this many blocks, to take them back in a reorganization.
const REORG_DEPTH: u32 = 100;

/// A block by hash and height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRef {
    pub height: u32,
    #[serde(with = "hex_string")]
    pub hash: BlockHash,
}

/// A channel closed by a recent block.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Closure {
    height: u32,
    scid: u64,
    /// What the channel was before.
    open: Verdict,
}

/// The funding checks and the block they hold for.
#[derive(Default)]
pub struct FundingChecks {
    pub verdicts: HashMap<u64, Verdict>,
    /// `None` until a full scan: nothing to follow from.
    pub tip: Option<BlockRef>,
    /// Height of that scan. What happened before it is not known block by block.
    pub scan_height: u32,
    pub closures: Vec<Closure>,
    /// Channels whose funding block bitcoind does not have: only a full scan checks them.
    pub unavailable: HashSet<u64>,
}

impl FundingChecks {
    /// Takes over a full scan's result.
    pub fn replace(&mut self, scan: ScanResult) {
        self.verdicts = scan.verdicts;
        // Announced before our bitcoind had the block: not missing, just not there yet.
        self.verdicts.retain(|scid, v| *v != Verdict::Missing || scid_block(*scid) <= scan.height);
        self.tip = Some(BlockRef { height: scan.height, hash: scan.block });
        self.scan_height = scan.height;
        self.closures.clear();
        self.unavailable = scan.unavailable;
    }

    /// Moves on by one block; returns how many channels it closed.
    fn apply(&mut self, at: BlockRef, block: &Block) -> usize {
        let spent: HashSet<OutPoint> =
            block.txdata.iter().flat_map(|tx| &tx.input).map(|i| i.previous_output).collect();
        let before = self.closures.len();
        for (scid, verdict) in &mut self.verdicts {
            let Verdict::Unspent { txid, .. } = *verdict else { continue };
            if spent.contains(&OutPoint { txid, vout: scid_vout(*scid) }) {
                self.closures.push(Closure { height: at.height, scid: *scid, open: *verdict });
                *verdict = Verdict::Missing;
            }
        }
        let closed = self.closures.len() - before;
        self.closures.retain(|c| c.height + REORG_DEPTH > at.height);
        self.tip = Some(at);
        closed
    }

    /// Takes back every block after `fork`: channels they closed are open again, channels
    /// they funded are checked again.
    fn rewind(&mut self, fork: BlockRef) {
        for c in self.closures.iter().filter(|c| c.height > fork.height) {
            if let Some(verdict) = self.verdicts.get_mut(&c.scid) {
                *verdict = c.open;
            }
        }
        self.closures.retain(|c| c.height <= fork.height);
        self.verdicts.retain(|scid, _| scid_block(*scid) <= fork.height);
        self.tip = Some(fork);
    }

    /// Records a channel checked in its own block. That also proves the position in the
    /// block, which a scan cannot see: another id it accepted for this output is a copy.
    fn record(&mut self, scid: u64, verdict: Verdict) {
        if let Verdict::Unspent { txid: funding, .. } = verdict {
            for (other, v) in &mut self.verdicts {
                if matches!(v, Verdict::Unspent { txid, .. } if *txid == funding)
                    && scid_vout(*other) == scid_vout(scid)
                {
                    *v = Verdict::Missing;
                }
            }
        }
        self.verdicts.insert(scid, verdict);
    }
}

/// Where following the chain got to.
#[derive(Debug, PartialEq, Eq)]
pub enum Followed {
    /// The checks hold for bitcoind's tip.
    Current { blocks: u32, closed: usize },
    /// Only a full scan helps; why.
    Lost(&'static str),
}

/// Applies the blocks since the last call. Nothing is applied twice and nothing is lost if
/// it fails halfway: the next call goes on from the last block applied.
pub async fn follow_blocks(
    bitcoind: &Bitcoind,
    checks: &RwLock<FundingChecks>,
) -> Result<Followed, String> {
    let (tip, scan_height) = {
        let checks = checks.read().expect("lock");
        (checks.tip, checks.scan_height)
    };
    let Some(mut tip) = tip else { return Ok(Followed::Lost("no checks to follow from")) };
    let best = bitcoind.best_block().await?;
    if best == tip.hash {
        return Ok(Followed::Current { blocks: 0, closed: 0 });
    }

    // Back to the last block of ours that is still in the active chain.
    let mut fork = tip;
    let mut steps = 0;
    loop {
        let Some(header) = bitcoind.header(&fork.hash).await? else {
            return Ok(Followed::Lost("bitcoind does not know the last checked block"));
        };
        if header.confirmations >= 0 {
            break;
        }
        steps += 1;
        let parent = header.previousblockhash.as_deref().map(BlockHash::from_str);
        let (Some(Ok(hash)), Some(height)) = (parent, fork.height.checked_sub(1)) else {
            return Ok(Followed::Lost("chain reorganization back to the first block"));
        };
        fork = BlockRef { height, hash };
        if steps >= REORG_DEPTH || fork.height < scan_height {
            return Ok(Followed::Lost("chain reorganization past the last full scan"));
        }
    }
    if fork != tip {
        tracing::info!(from = tip.height, to = fork.height, "chain reorganization: going back");
        checks.write().expect("lock").rewind(fork);
        tip = fork;
    }

    let Some(best) = bitcoind.header(&best).await? else {
        return Err("bitcoind does not know its own best block".to_string());
    };
    let behind = best.height.saturating_sub(tip.height);
    if behind > MAX_CATCH_UP {
        return Ok(Followed::Lost("too many blocks since the last check"));
    }
    if behind > 10 {
        tracing::info!(blocks = behind, "funding checks: catching up with the chain");
    }
    let mut closed = 0;
    let mut blocks = 0;
    for height in tip.height + 1..=best.height {
        let hash = bitcoind.block_hash(height).await?;
        let Some(block) = bitcoind.block(&hash).await? else {
            return Ok(Followed::Lost("bitcoind no longer has the blocks since the last check"));
        };
        if block.header.prev_blockhash != tip.hash {
            return Err("the chain changed while reading its blocks".to_string());
        }
        tip = BlockRef { height, hash };
        closed += checks.write().expect("lock").apply(tip, &block);
        blocks += 1;
    }
    Ok(Followed::Current { blocks, closed })
}

/// What checking new channels gave.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub unspent: usize,
    pub missing: usize,
    /// Channels left for a full scan.
    pub waiting: usize,
}

/// Checks channels that have no verdict yet, each in its own funding block. Those from
/// blocks our bitcoind has not reached stay unchecked until it does. Without `can_scan` no
/// full scan will take over a large number of them: they are checked a part at a time.
pub async fn check_new(
    bitcoind: &Bitcoind,
    checks: &RwLock<FundingChecks>,
    new: Vec<Check>,
    can_scan: bool,
) -> Result<Checked, String> {
    let mut done = Checked::default();
    let mut by_block: BTreeMap<u32, Vec<Check>> = BTreeMap::new();
    {
        let checks = checks.read().expect("lock");
        let Some(tip) = checks.tip else {
            return Ok(Checked { waiting: new.len(), ..done });
        };
        for check in new {
            if checks.unavailable.contains(&check.scid) {
                done.waiting += 1;
            } else if scid_block(check.scid) <= tip.height {
                by_block.entry(scid_block(check.scid)).or_default().push(check);
            }
        }
    }
    if can_scan && by_block.len() > MAX_FUNDING_BLOCKS {
        done.waiting += by_block.values().map(Vec::len).sum::<usize>();
        return Ok(done);
    }
    for (height, channels) in by_block.into_iter().take(MAX_FUNDING_BLOCKS) {
        let hash = bitcoind.block_hash(height).await?;
        let Some(txids) = bitcoind.block_txids(&hash).await? else {
            done.waiting += channels.len();
            let mut checks = checks.write().expect("lock");
            checks.unavailable.extend(channels.iter().map(|c| c.scid));
            continue;
        };
        for check in channels {
            let verdict = check_in_block(bitcoind, &check, &txids).await?;
            match verdict {
                Verdict::Unspent { .. } => done.unspent += 1,
                Verdict::Missing => done.missing += 1,
            }
            checks.write().expect("lock").record(check.scid, verdict);
        }
    }
    Ok(done)
}

/// Checks a channel at its position in its funding block.
pub async fn check_in_block(
    bitcoind: &Bitcoind,
    check: &Check,
    txids: &[String],
) -> Result<Verdict, String> {
    let Some(txid) = txids.get(scid_tx_index(check.scid)) else { return Ok(Verdict::Missing) };
    let txid = Txid::from_str(txid).map_err(|e| format!("bitcoind sent a bad txid: {e}"))?;
    check_output(bitcoind, check, txid).await
}

/// Checks that a channel's output of this transaction is unspent and pays its two keys.
pub async fn check_output(
    bitcoind: &Bitcoind,
    check: &Check,
    txid: Txid,
) -> Result<Verdict, String> {
    let output = bitcoind.unspent_output(&txid, scid_vout(check.scid)).await?;
    Ok(match output {
        Some(out)
            if hex_decode(&out.script_pubkey.hex).as_deref()
                == Some(check.script_pubkey.as_bytes()) =>
        {
            Verdict::Unspent { funding_sats: btc_to_sats(out.value), txid }
        }
        _ => Verdict::Missing,
    })
}

#[cfg(test)]
mod tests;
