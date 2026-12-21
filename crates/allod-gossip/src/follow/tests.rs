use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use lightning::bitcoin::absolute::LockTime;
use lightning::bitcoin::block::{Header as BlockHeader, Version};
use lightning::bitcoin::consensus::encode::serialize_hex;
use lightning::bitcoin::hashes::Hash as _;
use lightning::bitcoin::{
    transaction, Amount, CompactTarget, ScriptBuf, Sequence, Transaction, TxIn, TxMerkleNode,
    TxOut, Witness,
};
use serde_json::{json, Value};

use super::*;
use crate::verify::hex_encode;
use crate::walk::{walk, Walked};

fn script(i: u8) -> ScriptBuf {
    let mut bytes = vec![0x00, 0x20];
    bytes.extend([i; 32]);
    ScriptBuf::from_bytes(bytes)
}

/// A transaction spending `inputs` into outputs of 50,000 sats. `salt` keeps ids apart.
fn tx(salt: u32, inputs: &[OutPoint], outputs: &[ScriptBuf]) -> Transaction {
    Transaction {
        version: transaction::Version::TWO,
        lock_time: LockTime::from_consensus(salt),
        input: inputs
            .iter()
            .map(|o| TxIn {
                previous_output: *o,
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            })
            .collect(),
        output: outputs
            .iter()
            .map(|s| TxOut { value: Amount::from_sat(50_000), script_pubkey: s.clone() })
            .collect(),
    }
}

fn coinbase(salt: u32) -> Transaction {
    tx(salt, &[OutPoint::null()], &[ScriptBuf::new()])
}

fn scid(height: u64, tx: u64, vout: u64) -> u64 {
    (height << 40) | (tx << 16) | vout
}

/// A bitcoind that knows the blocks it is given; the active chain starts at height 0.
#[derive(Default)]
struct Chain {
    active: Vec<Block>,
    stale: Vec<(u32, Block)>,
    pruned_below: usize,
    /// `scantxoutset` is there.
    scans: bool,
    /// This many more `getblock` calls fail as if bitcoind were busy.
    busy: usize,
    calls: Vec<String>,
}

impl Chain {
    fn mine(&mut self, txdata: Vec<Transaction>) -> BlockRef {
        let prev_blockhash =
            self.active.last().map_or_else(BlockHash::all_zeros, |b| b.block_hash());
        let height = self.active.len() as u32;
        let nonce = height + 1_000 * self.stale.len() as u32;
        let header = BlockHeader {
            version: Version::TWO,
            prev_blockhash,
            merkle_root: TxMerkleNode::all_zeros(),
            time: 0,
            bits: CompactTarget::from_consensus(0),
            nonce,
        };
        let mut all = vec![coinbase(nonce)];
        all.extend(txdata);
        let block = Block { header, txdata: all };
        let hash = block.block_hash();
        self.active.push(block);
        BlockRef { height, hash }
    }

    /// Takes the blocks above `height` out of the active chain.
    fn reorg_to(&mut self, height: u32) {
        while self.active.len() as u32 > height + 1 {
            let at = self.active.len() as u32 - 1;
            let block = self.active.pop().unwrap();
            self.stale.push((at, block));
        }
    }

    fn answer(&self, method: &str, p: &Value) -> Result<Value, i64> {
        let by_hash = |v: &Value| {
            let hash = v.as_str().unwrap();
            let found = self.active.iter().position(|b| b.block_hash().to_string() == hash);
            found.ok_or(-5)
        };
        match method {
            "getbestblockhash" => Ok(json!(self.active.last().unwrap().block_hash().to_string())),
            "getblockhash" => {
                let block = self.active.get(p[0].as_u64().unwrap() as usize).ok_or(-8)?;
                Ok(json!(block.block_hash().to_string()))
            }
            "getblockheader" => {
                if let Ok(i) = by_hash(&p[0]) {
                    let prev = self.active[i].header.prev_blockhash.to_string();
                    let confirmations = self.active.len() - i;
                    return Ok(json!({"height": i, "confirmations": confirmations,
                        "previousblockhash": prev}));
                }
                let hash = p[0].as_str().unwrap();
                let (height, block) = self
                    .stale
                    .iter()
                    .find(|(_, b)| b.block_hash().to_string() == hash)
                    .ok_or(-5)?;
                Ok(json!({"height": height, "confirmations": -1,
                    "previousblockhash": block.header.prev_blockhash.to_string()}))
            }
            "getblock" => {
                let i = by_hash(&p[0])?;
                if i < self.pruned_below {
                    return Err(-1);
                }
                let block = &self.active[i];
                Ok(match p[1].as_u64() {
                    Some(0) => json!(serialize_hex(block)),
                    _ => json!({"tx": block.txdata.iter()
                        .map(|t| t.compute_txid().to_string()).collect::<Vec<_>>()}),
                })
            }
            "gettxout" => {
                let (txid, vout) = (p[0].as_str().unwrap(), p[1].as_u64().unwrap() as u32);
                assert_eq!(p[2], json!(false), "the mempool does not count");
                let txs = || self.active.iter().flat_map(|b| &b.txdata);
                let spent = txs().flat_map(|t| &t.input).any(|i| {
                    i.previous_output.txid.to_string() == txid && i.previous_output.vout == vout
                });
                let out = txs()
                    .find(|t| t.compute_txid().to_string() == txid)
                    .and_then(|t| t.output.get(vout as usize));
                Ok(match out {
                    Some(out) if !spent => json!({"value": out.value.to_btc(),
                        "scriptPubKey": {"hex": hex_encode(out.script_pubkey.as_bytes())}}),
                    _ => Value::Null,
                })
            }
            "scantxoutset" if self.scans => Ok(Value::Null),
            "scantxoutset" => Err(-32601),
            other => panic!("unexpected call {other}"),
        }
    }
}

type Shared = Arc<Mutex<Chain>>;

async fn rpc(State(chain): State<Shared>, Json(call): Json<Value>) -> (StatusCode, Json<Value>) {
    let method = call["method"].as_str().unwrap();
    let mut chain = chain.lock().unwrap();
    chain.calls.push(method.to_string());
    if method == "getblock" && chain.busy > 0 {
        chain.busy -= 1;
        return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
    }
    match chain.answer(method, &call["params"]) {
        Ok(result) => (StatusCode::OK, Json(json!({"result": result, "error": null}))),
        Err(code) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"result": null, "error": {"code": code, "message": "refused"}})),
        ),
    }
}

async fn serve(chain: Chain) -> (Shared, Bitcoind) {
    let chain = Arc::new(Mutex::new(chain));
    let app = Router::new().route("/", post(rpc)).with_state(Arc::clone(&chain));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (chain, Bitcoind::new(url, crate::verify::Auth::Basic("u".into(), "p".into())))
}

fn scanned(at: BlockRef, verdicts: &[(u64, Verdict)]) -> RwLock<FundingChecks> {
    let mut checks = FundingChecks::default();
    checks.replace(ScanResult {
        height: at.height,
        block: at.hash,
        txouts: None,
        unspents: 0,
        unmatched: 0,
        verdicts: verdicts.iter().copied().collect(),
        unavailable: HashSet::new(),
    });
    RwLock::new(checks)
}

fn open(tx: &Transaction) -> Verdict {
    Verdict::Unspent { funding_sats: 50_000, txid: tx.compute_txid() }
}

fn verdict(checks: &RwLock<FundingChecks>, scid: u64) -> Option<Verdict> {
    checks.read().unwrap().verdicts.get(&scid).copied()
}

fn outpoint(tx: &Transaction, vout: u32) -> OutPoint {
    OutPoint { txid: tx.compute_txid(), vout }
}

#[tokio::test]
async fn a_block_closes_the_channels_it_spends() {
    let funding = tx(1, &[], &[script(1), script(2)]);
    let mut chain = Chain::default();
    let tip = chain.mine(vec![funding.clone()]);
    let (a, b) = (scid(0, 1, 0), scid(0, 1, 1));
    let checks = scanned(tip, &[(a, open(&funding)), (b, open(&funding))]);
    let (chain, bitcoind) = serve(chain).await;

    // No new block: one cheap call.
    let idle = follow_blocks(&bitcoind, &checks).await.unwrap();
    assert_eq!(idle, Followed::Current { blocks: 0, closed: 0 });
    assert_eq!(chain.lock().unwrap().calls, ["getbestblockhash"]);

    // Only the spent output's channel closes, not its neighbour in the same transaction.
    chain.lock().unwrap().mine(vec![]);
    chain.lock().unwrap().mine(vec![tx(2, &[outpoint(&funding, 1)], &[])]);
    let moved = follow_blocks(&bitcoind, &checks).await.unwrap();
    assert_eq!(moved, Followed::Current { blocks: 2, closed: 1 });
    assert_eq!(verdict(&checks, a), Some(open(&funding)));
    assert_eq!(verdict(&checks, b), Some(Verdict::Missing));
    assert_eq!(checks.read().unwrap().tip.unwrap().height, 2);
}

#[tokio::test]
async fn new_channels_are_checked_in_their_own_block() {
    let funding = tx(1, &[], &[script(1), script(2), script(3)]);
    let mut chain = Chain::default();
    let start = chain.mine(vec![]);
    chain.mine(vec![funding.clone()]);
    chain.mine(vec![tx(2, &[outpoint(&funding, 2)], &[])]);
    let checks = scanned(start, &[]);
    let (_chain, bitcoind) = serve(chain).await;
    follow_blocks(&bitcoind, &checks).await.unwrap();

    let check = |scid, i| Check { scid, script_pubkey: script(i) };
    let new = vec![
        check(scid(1, 1, 0), 1),
        // Keys of another output, already spent, no such output, no such transaction.
        check(scid(1, 1, 1), 1),
        check(scid(1, 1, 2), 3),
        check(scid(1, 1, 9), 1),
        check(scid(1, 7, 0), 1),
        // A block bitcoind has not seen yet: neither missing nor waiting for a scan.
        check(scid(3, 1, 0), 1),
    ];
    let done = check_new(&bitcoind, &checks, new, true).await.unwrap();
    assert_eq!(done, Checked { unspent: 1, missing: 4, waiting: 0 });
    assert_eq!(verdict(&checks, scid(1, 1, 0)), Some(open(&funding)));
    for missing in [scid(1, 1, 1), scid(1, 1, 2), scid(1, 1, 9), scid(1, 7, 0)] {
        assert_eq!(verdict(&checks, missing), Some(Verdict::Missing));
    }
    assert_eq!(verdict(&checks, scid(3, 1, 0)), None);
}

#[tokio::test]
async fn the_real_position_beats_a_copy_the_scan_accepted() {
    let funding = tx(1, &[], &[script(1)]);
    let mut chain = Chain::default();
    let tip = chain.mine(vec![funding.clone()]);
    let copy = scid(0, 5, 0);
    let checks = scanned(tip, &[(copy, open(&funding))]);
    let (_chain, bitcoind) = serve(chain).await;
    let real = Check { scid: scid(0, 1, 0), script_pubkey: script(1) };
    check_new(&bitcoind, &checks, vec![real], true).await.unwrap();
    assert_eq!(verdict(&checks, scid(0, 1, 0)), Some(open(&funding)));
    assert_eq!(verdict(&checks, copy), Some(Verdict::Missing));
}

#[tokio::test]
async fn a_pruned_funding_block_waits_for_a_scan_and_is_asked_once() {
    let mut chain = Chain::default();
    chain.mine(vec![tx(1, &[], &[script(1)])]);
    let tip = chain.mine(vec![]);
    chain.pruned_below = 1;
    let checks = scanned(tip, &[]);
    let (chain, bitcoind) = serve(chain).await;
    let new = vec![Check { scid: scid(0, 1, 0), script_pubkey: script(1) }];
    for _ in 0..2 {
        let done = check_new(&bitcoind, &checks, new.clone(), true).await.unwrap();
        assert_eq!(done, Checked { waiting: 1, ..Default::default() });
    }
    assert_eq!(verdict(&checks, scid(0, 1, 0)), None);
    assert_eq!(chain.lock().unwrap().calls, ["getblockhash", "getblock"]);
}

#[tokio::test]
async fn a_reorganization_takes_closures_and_new_channels_back() {
    let old = tx(1, &[], &[script(1)]);
    let young = tx(2, &[], &[script(2)]);
    let mut chain = Chain::default();
    let start = chain.mine(vec![old.clone()]);
    chain.mine(vec![]);
    chain.mine(vec![tx(3, &[outpoint(&old, 0)], &[]), young.clone()]);
    let checks = scanned(start, &[(scid(0, 1, 0), open(&old))]);
    let (chain, bitcoind) = serve(chain).await;
    follow_blocks(&bitcoind, &checks).await.unwrap();
    let new = Check { scid: scid(2, 2, 0), script_pubkey: script(2) };
    check_new(&bitcoind, &checks, vec![new], true).await.unwrap();
    assert_eq!(verdict(&checks, scid(0, 1, 0)), Some(Verdict::Missing));
    assert_eq!(verdict(&checks, scid(2, 2, 0)), Some(open(&young)));

    {
        let mut chain = chain.lock().unwrap();
        chain.reorg_to(1);
        chain.mine(vec![]);
        chain.mine(vec![]);
    }
    let moved = follow_blocks(&bitcoind, &checks).await.unwrap();
    assert_eq!(moved, Followed::Current { blocks: 2, closed: 0 });
    assert_eq!(verdict(&checks, scid(0, 1, 0)), Some(open(&old)));
    assert_eq!(verdict(&checks, scid(2, 2, 0)), None);
    assert!(checks.read().unwrap().closures.is_empty());
}

#[tokio::test]
async fn asks_for_a_scan_when_it_cannot_follow() {
    let mut chain = Chain::default();
    chain.mine(vec![]);
    let scan = chain.mine(vec![]);
    let (chain, bitcoind) = serve(chain).await;
    let lost = |f: Followed| matches!(f, Followed::Lost(_));

    // Never scanned, or checks saved by a version that kept no block.
    let empty = RwLock::new(FundingChecks::default());
    assert!(lost(follow_blocks(&bitcoind, &empty).await.unwrap()));
    // Another chain's data.
    let foreign = scanned(BlockRef { height: 1, hash: BlockHash::all_zeros() }, &[]);
    assert!(lost(follow_blocks(&bitcoind, &foreign).await.unwrap()));
    // The blocks since the last check are pruned.
    let checks = scanned(scan, &[]);
    {
        let mut chain = chain.lock().unwrap();
        chain.mine(vec![]);
        chain.pruned_below = 3;
    }
    assert!(lost(follow_blocks(&bitcoind, &checks).await.unwrap()));
    // The scanned block itself was reorganized away: closures before it are not known.
    {
        let mut chain = chain.lock().unwrap();
        chain.pruned_below = 0;
        chain.reorg_to(0);
        chain.mine(vec![]);
    }
    assert!(lost(follow_blocks(&bitcoind, &checks).await.unwrap()));
}

#[test]
fn a_scan_leaves_channels_above_its_block_unchecked() {
    let at = BlockRef { height: 10, hash: BlockHash::all_zeros() };
    let (known, ahead) = (scid(10, 1, 0), scid(11, 1, 0));
    let checks = scanned(at, &[(known, Verdict::Missing), (ahead, Verdict::Missing)]);
    assert_eq!(verdict(&checks, known), Some(Verdict::Missing));
    assert_eq!(verdict(&checks, ahead), None);
}

#[tokio::test]
async fn knows_whether_the_node_has_scantxoutset() {
    for scans in [true, false] {
        let (_chain, bitcoind) = serve(Chain { scans, ..Default::default() }).await;
        assert_eq!(bitcoind.can_scan().await, Ok(scans));
    }
    // Not an answer: a node that is down says nothing about it.
    let auth = crate::verify::Auth::Token("ab".into());
    assert!(Bitcoind::new("http://127.0.0.1:1".into(), auth).can_scan().await.is_err());
}

async fn walked(bitcoind: &Bitcoind, checks: &[Check], known: &[(u64, Txid)]) -> Walked {
    walk(bitcoind, checks, &known.iter().copied().collect(), |_| {}).await.unwrap()
}

#[tokio::test]
async fn a_walk_checks_every_channel_without_a_scan() {
    let funding = tx(1, &[], &[script(1), script(2)]);
    let later = tx(2, &[], &[script(3)]);
    let mut chain = Chain { busy: 1, ..Default::default() };
    chain.mine(vec![funding.clone()]);
    chain.mine(vec![later.clone()]);
    let tip = chain.mine(vec![tx(3, &[outpoint(&funding, 1)], &[])]);
    let (chain, bitcoind) = serve(chain).await;
    let check = |scid, i| Check { scid, script_pubkey: script(i) };
    let (open_a, closed, open_b) = (scid(0, 1, 0), scid(0, 1, 1), scid(1, 1, 0));
    let (copy, ahead) = (scid(1, 9, 0), scid(3, 1, 0));
    let list =
        [check(open_a, 1), check(closed, 2), check(open_b, 3), check(copy, 3), check(ahead, 1)];

    // `copy` was accepted by a scan, which cannot see positions; block 1 shows the real one.
    let Walked::Done(result) = walked(&bitcoind, &list, &[(copy, later.compute_txid())]).await
    else {
        panic!("this node has every block")
    };
    assert_eq!((result.height, result.block), (tip.height, tip.hash));
    assert!(result.unavailable.is_empty());
    let checks = RwLock::new(FundingChecks::default());
    checks.write().unwrap().replace(result);
    assert_eq!(verdict(&checks, open_a), Some(open(&funding)));
    assert_eq!(verdict(&checks, open_b), Some(open(&later)));
    assert_eq!(verdict(&checks, closed), Some(Verdict::Missing));
    assert_eq!(verdict(&checks, copy), Some(Verdict::Missing));
    // Its block is not there yet, so it is checked once following reaches it.
    assert_eq!(verdict(&checks, ahead), None);
    let current = follow_blocks(&bitcoind, &checks).await.unwrap();
    assert_eq!(current, Followed::Current { blocks: 0, closed: 0 });

    // An output found before needs no block, only whether it is still unspent.
    chain.lock().unwrap().calls.clear();
    walked(&bitcoind, &list[..1], &[(open_a, funding.compute_txid())]).await;
    let calls = chain.lock().unwrap().calls.clone();
    assert_eq!(calls, ["getbestblockhash", "getblockheader", "gettxout"]);
}

#[tokio::test]
async fn a_walk_gives_up_on_a_node_without_the_old_blocks() {
    let mut chain = Chain { pruned_below: 1, ..Default::default() };
    chain.mine(vec![tx(1, &[], &[script(1)])]);
    let txs: Vec<_> = (2..32).map(|i| tx(i, &[], &[script(i as u8)])).collect();
    chain.mine(txs);
    let (_chain, bitcoind) = serve(chain).await;
    let pruned = Check { scid: scid(0, 1, 0), script_pubkey: script(1) };
    assert!(matches!(
        walked(&bitcoind, std::slice::from_ref(&pruned), &[]).await,
        Walked::Unable(_)
    ));
    // A few out of reach are left unchecked.
    let mut list = vec![pruned.clone()];
    list.extend((2..32).map(|i| Check { scid: scid(1, i - 1, 0), script_pubkey: script(i as u8) }));
    let Walked::Done(result) = walked(&bitcoind, &list, &[]).await else { panic!("one of 31") };
    assert_eq!(result.unavailable, HashSet::from([pruned.scid]));
    assert_eq!(result.verdicts.len(), 30);
}

#[tokio::test]
async fn many_new_channels_are_checked_in_parts_where_no_scan_will() {
    let mut chain = Chain::default();
    for i in 0..=MAX_FUNDING_BLOCKS as u32 {
        chain.mine(vec![tx(i + 1, &[], &[script(1)])]);
    }
    let tip = BlockRef {
        height: MAX_FUNDING_BLOCKS as u32,
        hash: chain.active.last().unwrap().block_hash(),
    };
    let new: Vec<Check> = (0..=MAX_FUNDING_BLOCKS as u64)
        .map(|h| Check { scid: scid(h, 1, 0), script_pubkey: script(1) })
        .collect();
    let checks = scanned(tip, &[]);
    let (_chain, bitcoind) = serve(chain).await;
    let scan = check_new(&bitcoind, &checks, new.clone(), true).await.unwrap();
    assert_eq!(scan, Checked { waiting: new.len(), ..Default::default() });
    let part = check_new(&bitcoind, &checks, new, false).await.unwrap();
    assert_eq!(part, Checked { unspent: MAX_FUNDING_BLOCKS, ..Default::default() });
}
