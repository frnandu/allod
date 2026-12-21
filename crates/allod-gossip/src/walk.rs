//! Funding checks for a Bitcoin node without `scantxoutset` (rbitcoin, or a Bitcoin Core
//! whose `rpcwhitelist` leaves it out): each channel is looked up in its own funding block
//! and then with `gettxout`, instead of one pass over the UTXO set.
//!
//! That reads thousands of old blocks' transaction lists, so it only runs when there are no
//! checks to follow from ([`crate::follow`]), and an output found before is not looked for
//! in its block again. It needs a node that still has the old blocks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use lightning::bitcoin::{OutPoint, Txid};
use tokio::task::JoinSet;

use crate::follow::{check_in_block, check_output};
use crate::verify::{scid_block, scid_vout, Bitcoind, Check, ScanResult, Verdict};

/// Blocks looked up at once. Bitcoin Core serves RPC with 16 threads by default, and
/// ldk-server and Allod use the same node.
const AT_ONCE: usize = 4;
/// A walk is thousands of calls: one that fails is tried again, after 1, 2, 4... seconds.
const ATTEMPTS: u32 = 5;
/// With more than one channel in this many out of reach, the graph would be too thin to
/// serve.
const MAX_UNAVAILABLE: usize = 10;

pub enum Walked {
    Done(ScanResult),
    /// This node cannot answer, now or later; why.
    Unable(String),
}

/// What one block's channels gave.
struct Found {
    /// The verdict, and whether the block itself proved the channel's position in it.
    verdicts: Vec<(u64, Verdict, bool)>,
    unavailable: Vec<u64>,
}

/// Checks every channel. `known` has the funding transactions of outputs found earlier;
/// `progress` is told how many channels are done.
pub async fn walk(
    bitcoind: &Bitcoind,
    checks: &[Check],
    known: &HashMap<u64, Txid>,
    progress: impl Fn(usize),
) -> Result<Walked, String> {
    // The checks hold for the block the walk starts at: a channel closed while it runs is
    // closed again, or found missing already, when the blocks since are followed.
    let block = bitcoind.best_block().await?;
    let Some(header) = bitcoind.header(&block).await? else {
        return Err("bitcoind does not know its own best block".to_string());
    };
    let mut by_block: BTreeMap<u32, Vec<Check>> = BTreeMap::new();
    let mut total = 0;
    for check in checks.iter().filter(|c| scid_block(c.scid) <= header.height) {
        by_block.entry(scid_block(check.scid)).or_default().push(check.clone());
        total += 1;
    }

    let mut blocks = by_block.into_iter();
    let mut running = JoinSet::new();
    let mut found = Vec::with_capacity(total);
    let mut unavailable = HashSet::new();
    loop {
        while running.len() < AT_ONCE {
            let Some((height, channels)) = blocks.next() else { break };
            let channels: Vec<(Check, Option<Txid>)> = channels
                .into_iter()
                .map(|c| {
                    let txid = known.get(&c.scid).copied();
                    (c, txid)
                })
                .collect();
            let bitcoind = bitcoind.clone();
            running.spawn(async move { check_block_patiently(&bitcoind, height, &channels).await });
        }
        let Some(done) = running.join_next().await else { break };
        let done = done.map_err(|e| format!("funding check stopped: {e}"))??;
        found.extend(done.verdicts);
        unavailable.extend(done.unavailable);
        if unavailable.len() * MAX_UNAVAILABLE > total {
            return Ok(Walked::Unable(
                "the Bitcoin node has no scantxoutset, and no longer has the blocks that funded the channels"
                    .to_string(),
            ));
        }
        progress(found.len() + unavailable.len());
    }

    let unspents = found.iter().filter(|(_, v, _)| matches!(v, Verdict::Unspent { .. })).count();
    let verdicts = one_channel_per_output(found);
    let matched = verdicts.values().filter(|v| matches!(v, Verdict::Unspent { .. })).count();
    Ok(Walked::Done(ScanResult {
        height: header.height,
        block,
        txouts: None,
        unspents,
        unmatched: unspents - matched,
        verdicts,
        unavailable,
    }))
}

async fn check_block_patiently(
    bitcoind: &Bitcoind,
    height: u32,
    channels: &[(Check, Option<Txid>)],
) -> Result<Found, String> {
    let mut attempt = 0;
    loop {
        match check_block(bitcoind, height, channels).await {
            Err(e) if attempt + 1 < ATTEMPTS => {
                tracing::debug!(height, error = %e, "funding check of one block failed, trying again");
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                attempt += 1;
            }
            result => return result,
        }
    }
}

async fn check_block(
    bitcoind: &Bitcoind,
    height: u32,
    channels: &[(Check, Option<Txid>)],
) -> Result<Found, String> {
    let mut found = Found { verdicts: Vec::with_capacity(channels.len()), unavailable: vec![] };
    let mut unknown = Vec::new();
    for (check, txid) in channels {
        match txid {
            Some(txid) => {
                let verdict = check_output(bitcoind, check, *txid).await?;
                found.verdicts.push((check.scid, verdict, false));
            }
            None => unknown.push(check),
        }
    }
    if unknown.is_empty() {
        return Ok(found);
    }
    let hash = bitcoind.block_hash(height).await?;
    match bitcoind.block_txids(&hash).await? {
        Some(txids) => {
            for check in unknown {
                let verdict = check_in_block(bitcoind, check, &txids).await?;
                found.verdicts.push((check.scid, verdict, true));
            }
        }
        None => found.unavailable.extend(unknown.iter().map(|c| c.scid)),
    }
    Ok(found)
}

/// An output funds one channel. A scan cannot see a channel's position in its block, so an
/// id it accepted earlier may be a copy of the channel whose position the block proves; of
/// several without proof none counts (as in `verify::match_unspents`).
fn one_channel_per_output(found: Vec<(u64, Verdict, bool)>) -> HashMap<u64, Verdict> {
    let output = |scid: u64, verdict: &Verdict| match verdict {
        Verdict::Unspent { txid, .. } => Some(OutPoint { txid: *txid, vout: scid_vout(scid) }),
        Verdict::Missing => None,
    };
    let mut claims: HashMap<OutPoint, usize> = HashMap::new();
    for (scid, verdict, _) in &found {
        if let Some(output) = output(*scid, verdict) {
            *claims.entry(output).or_default() += 1;
        }
    }
    found
        .into_iter()
        .map(|(scid, verdict, proven)| {
            let copy = output(scid, &verdict).is_some_and(|o| {
                let count = claims[&o];
                count > 1 && !proven
            });
            (scid, if copy { Verdict::Missing } else { verdict })
        })
        .collect()
}
