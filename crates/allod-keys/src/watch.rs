//! The node's on-chain wallet as a watch-only export, for wallet apps such as Sparrow or
//! Dove that follow it without the phrase.
//!
//! ldk-node builds its BDK wallet from the same phrase Allod keeps: the BIP39 seed with
//! no passphrase (ldk-server passes none), `Xpriv::new_master(network, seed)`, then
//! `Bip84(xprv, External)` and `Bip84(xprv, Internal)`. So the account key is
//! `m/84'/0'/0'` on mainnet and `m/84'/1'/0'` on every test network, receive addresses
//! on `/0/*` and change on `/1/*`. Only on-chain coins: channel funds need the node.

use bitcoin::base58;
use bitcoin::bip32::{ChildNumber, Xpriv, Xpub};
use bitcoin::secp256k1::Secp256k1;
use bitcoin::{Address, CompressedPublicKey, Network, NetworkKind};

use crate::{KeyError, RecoveryPhrase};

/// What a watch-only wallet app needs. Public data: it cannot spend, but anyone holding
/// it can see every address and balance of the on-chain wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchOnly {
    /// Master key fingerprint, 8 lowercase hex digits (what signing devices show).
    pub fingerprint: String,
    /// Account path, `m/84'/0'/0'` (mainnet) or `m/84'/1'/0'`.
    pub path: String,
    /// Account key as `xpub…` (mainnet) or `tpub…`.
    pub xpub: String,
    /// The same key under its SLIP-132 version: `zpub…` or `vpub…`.
    pub zpub: String,
    /// `[fingerprint/84h/0h/0h]zpub…`: the key with its origin, as Goldfish exports it and
    /// Dove and Sparrow import it.
    pub key_origin: String,
    /// `wpkh([fingerprint/84h/0h/0h]xpub…/<0;1>/*)#checksum`: receive and change in one
    /// descriptor (Sparrow, Bitcoin Core).
    pub descriptor: String,
    /// The wallet's first receive address (`…/0/0`), to check an import against.
    pub first_address: String,
}

/// SLIP-132 version bytes for BIP84 (P2WPKH) account keys.
const ZPUB: [u8; 4] = [0x04, 0xB2, 0x47, 0x46];
const VPUB: [u8; 4] = [0x04, 0x5F, 0x1C, 0xF6];

pub fn watch_only(phrase: &RecoveryPhrase, network: Network) -> Result<WatchOnly, KeyError> {
    let secp = Secp256k1::new();
    let kind = NetworkKind::from(network);
    let master = Xpriv::new_master(kind, &phrase.seed()[..])
        .map_err(|e| KeyError::Derivation(e.to_string()))?;
    let coin = u32::from(kind == NetworkKind::Test);
    let hardened =
        |i| ChildNumber::from_hardened_idx(i).map_err(|e| KeyError::Derivation(e.to_string()));
    let account_path = [hardened(84)?, hardened(coin)?, hardened(0)?];
    let account = master
        .derive_priv(&secp, &account_path)
        .map_err(|e| KeyError::Derivation(e.to_string()))?;
    let xpub = Xpub::from_priv(&secp, &account);

    let fingerprint = master.fingerprint(&secp).to_string();
    let mut raw = xpub.encode();
    raw[..4].copy_from_slice(if kind == NetworkKind::Main { &ZPUB } else { &VPUB });
    let zpub = base58::encode_check(&raw);

    let first = xpub
        .derive_pub(&secp, &[ChildNumber::Normal { index: 0 }, ChildNumber::Normal { index: 0 }])
        .map_err(|e| KeyError::Derivation(e.to_string()))?;
    let first_address =
        Address::p2wpkh(&CompressedPublicKey(first.public_key), network).to_string();

    let origin = format!("[{fingerprint}/84h/{coin}h/0h]");
    let body = format!("wpkh({origin}{xpub}/<0;1>/*)");
    Ok(WatchOnly {
        path: format!("m/84'/{coin}'/0'"),
        key_origin: format!("{origin}{zpub}"),
        descriptor: format!("{body}#{}", descriptor_checksum(&body)?),
        xpub: xpub.to_string(),
        zpub,
        fingerprint,
        first_address,
    })
}

/// Output descriptor checksum (BIP 380).
fn descriptor_checksum(desc: &str) -> Result<String, KeyError> {
    const INPUT: &str = "0123456789()[],'/*abcdefgh@:$%{}IJKLMNOPQRSTUVWXYZ&+-.;<=>?!^_|~ijklmnopqrstuvwxyzABCDEFGH`#\"\\ ";
    const CHECKSUM: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    fn polymod(c: u64, val: u64) -> u64 {
        let c0 = c >> 35;
        let mut c = ((c & 0x7_ffff_ffff) << 5) ^ val;
        for (bit, gen) in [0xf5dee51989, 0xa9fdca3312, 0x1bab10e32d, 0x3706b1677a, 0x644d626ffd]
            .into_iter()
            .enumerate()
        {
            if c0 & (1 << bit) != 0 {
                c ^= gen;
            }
        }
        c
    }
    let (mut c, mut cls, mut count) = (1u64, 0u64, 0);
    for ch in desc.chars() {
        let pos = INPUT
            .find(ch)
            .ok_or_else(|| KeyError::Derivation(format!("descriptor character {ch:?}")))?
            as u64;
        c = polymod(c, pos & 31);
        cls = cls * 3 + (pos >> 5);
        count += 1;
        if count == 3 {
            c = polymod(c, cls);
            (cls, count) = (0, 0);
        }
    }
    if count > 0 {
        c = polymod(c, cls);
    }
    for _ in 0..8 {
        c = polymod(c, 0);
    }
    c ^= 1;
    Ok((0..8).map(|j| CHECKSUM[((c >> (5 * (7 - j))) & 31) as usize] as char).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    // BIP 84's test vector.
    const ABANDON: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                           abandon abandon abandon about";

    #[test]
    fn matches_bip84_test_vector() {
        let w = watch_only(&RecoveryPhrase::parse(ABANDON).unwrap(), Network::Bitcoin).unwrap();
        assert_eq!(w.fingerprint, "73c5da0a");
        assert_eq!(w.path, "m/84'/0'/0'");
        assert_eq!(
            w.zpub,
            "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs"
        );
        assert!(w.xpub.starts_with("xpub"));
        assert_eq!(w.first_address, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
        assert_eq!(w.key_origin, format!("[73c5da0a/84h/0h/0h]{}", w.zpub));
        assert!(w
            .descriptor
            .starts_with(&format!("wpkh([73c5da0a/84h/0h/0h]{}/<0;1>/*)#", w.xpub)));
    }

    #[test]
    fn test_networks_use_coin_type_1() {
        let p = RecoveryPhrase::parse(ABANDON).unwrap();
        for (network, hrp) in
            [(Network::Signet, "tb1q"), (Network::Testnet4, "tb1q"), (Network::Regtest, "bcrt1q")]
        {
            let w = watch_only(&p, network).unwrap();
            assert_eq!(w.path, "m/84'/1'/0'");
            assert!(w.xpub.starts_with("tpub") && w.zpub.starts_with("vpub"), "{w:?}");
            assert!(w.first_address.starts_with(hrp), "{w:?}");
            assert!(w.key_origin.starts_with("[73c5da0a/84h/1h/0h]vpub"));
        }
        // BIP 84's first testnet receive address for this phrase.
        assert_eq!(
            watch_only(&p, Network::Signet).unwrap().first_address,
            "tb1q6rz28mcfaxtmd6v789l9rrlrusdprr9pqcpvkl"
        );
    }

    #[test]
    fn descriptor_checksum_matches_bip380() {
        assert_eq!(descriptor_checksum("raw(deadbeef)").unwrap(), "89f8spxm");
    }
}
