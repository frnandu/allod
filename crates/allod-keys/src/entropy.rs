//! The owner's contribution to a new recovery phrase.
//!
//! The browser (or `allod setup --dice`) hashes what it gathered into 32 bytes:
//!
//! ```text
//! client = SHA-256("allod/seed-client/v1" ‖ random ‖ timings ‖ throws)
//! ```
//!
//! - `random`: 32 bytes of the client's own random number generator (zeros from the CLI,
//!   which runs on the same host as the server and adds nothing independent);
//! - `timings`: SHA-256 of the pointer, touch and key timings it recorded (zeros if none);
//! - `throws`: dice or coin throws the owner entered, canonical ([`Throws::canonical`]),
//!   empty if none.
//!
//! The server mixes `client` with its own OS bytes ([`crate::RecoveryPhrase::from_sources`]).
//! `web/src/lib/entropy.ts` must compute the same bytes.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::KeyError;

/// Domain tag of the client hash.
pub const CLIENT_MIX_TAG: &[u8] = b"allod/seed-client/v1";

/// Bits a phrase of 12 words carries; enough throws reach it.
pub const TARGET_BITS: f64 = 128.0;

/// The client's 32 bytes for the server (see the module docs).
pub fn client_entropy(random: &[u8; 32], timings: &[u8; 32], throws: &str) -> Zeroizing<[u8; 32]> {
    let mut h = Sha256::new();
    h.update(CLIENT_MIX_TAG);
    h.update(random);
    h.update(timings);
    h.update(throws.as_bytes());
    Zeroizing::new(h.finalize().into())
}

/// What the owner threw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThrowKind {
    /// Six-sided die, faces 1–6.
    D6,
    /// Coin, heads (`H`) or tails (`T`).
    Coin,
}

impl ThrowKind {
    fn faces(self) -> usize {
        match self {
            ThrowKind::D6 => 6,
            ThrowKind::Coin => 2,
        }
    }

    /// Throws needed for [`TARGET_BITS`].
    pub fn needed(self) -> usize {
        (TARGET_BITS / (self.faces() as f64).log2()).ceil() as usize
    }
}

/// Throws entered by the owner. `Debug` never prints them.
pub struct Throws {
    kind: ThrowKind,
    values: Zeroizing<String>,
}

impl std::fmt::Debug for Throws {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Throws({:?}, {} throws, redacted)", self.kind, self.len())
    }
}

impl Throws {
    /// Parses throws typed by the owner. Whitespace, commas and dashes are ignored; dice
    /// take `1`–`6`, coins `H`/`T` (any case) or `1`/`0`.
    pub fn parse(kind: ThrowKind, input: &str) -> Result<Self, KeyError> {
        let mut values = Zeroizing::new(String::with_capacity(input.len()));
        for c in input.chars() {
            if c.is_whitespace() || c == ',' || c == '-' {
                continue;
            }
            let v = match (kind, c.to_ascii_uppercase()) {
                (ThrowKind::D6, '1'..='6') => c,
                (ThrowKind::Coin, 'H' | '1') => 'H',
                (ThrowKind::Coin, 'T' | '0') => 'T',
                _ => {
                    return Err(KeyError::InvalidThrows(match kind {
                        ThrowKind::D6 => "dice throws are digits 1 to 6".into(),
                        ThrowKind::Coin => "coin throws are H or T".into(),
                    }))
                }
            };
            values.push(v);
        }
        Ok(Throws { kind, values })
    }

    /// Number of throws.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// No throws.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Bits these throws carry, if the die or coin is fair and every throw was real.
    pub fn bits(&self) -> f64 {
        self.len() as f64 * (self.kind.faces() as f64).log2()
    }

    /// The form hashed into the client bytes: `d6:` or `coin:` followed by the throws.
    pub fn canonical(&self) -> Zeroizing<String> {
        let prefix = match self.kind {
            ThrowKind::D6 => "d6:",
            ThrowKind::Coin => "coin:",
        };
        Zeroizing::new(format!("{prefix}{}", self.values.as_str()))
    }

    /// Why these throws look made up rather than thrown, if they do: one face far more
    /// often than chance, or a long run of one face. Only a hint: the server's own
    /// randomness keeps the phrase safe either way.
    pub fn warning(&self) -> Option<&'static str> {
        throws_warning(self.values.as_bytes(), self.kind.faces())
    }
}

/// Shared by [`Throws::warning`]; `web/src/lib/entropy.ts` applies the same limits. Each
/// limit is one that fair throws pass about 99% of the time or more.
fn throws_warning(values: &[u8], faces: usize) -> Option<&'static str> {
    let n = values.len();
    let f = faces as f64;
    if n >= 12 {
        let mut counts = std::collections::HashMap::new();
        for v in values {
            *counts.entry(v).or_insert(0usize) += 1;
        }
        let top = counts.values().copied().max().unwrap_or(0) as f64;
        let p = 1.0 / f;
        let expected = n as f64 * p;
        let sd = (n as f64 * p * (1.0 - p)).sqrt();
        let missing = n >= faces * 8 && counts.len() < faces;
        if missing || top > expected + 4.0 * sd {
            return Some("some faces come up far more often than chance would allow");
        }
    }
    if n >= 2 {
        // A run this long turns up in fewer than 1 in 100 fair sequences of this length.
        let limit = 1 + ((n as f64 * 100.0).ln() / f.ln()).ceil() as usize;
        let mut run = 1;
        for w in values.windows(2) {
            run = if w[0] == w[1] { run + 1 } else { 1 };
            if run >= limit {
                return Some("the same face comes up many times in a row");
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_vector() {
        // (printf 'allod/seed-client/v1'; head -c32 /dev/zero | tr '\0' '\1';
        //  head -c32 /dev/zero | tr '\0' '\2'; printf 'd6:123456') | sha256sum
        let c = client_entropy(&[1; 32], &[2; 32], "d6:123456");
        assert_eq!(
            hex::encode(&c[..]),
            "7ca1eef90c3a6cfeeeb907d15427066b9fecb9e861972ff9cd8d6ef1c6f7ed02"
        );
    }

    #[test]
    fn parses_dice_and_coins() {
        let d = Throws::parse(ThrowKind::D6, " 1 2,3-4\n5 6").unwrap();
        assert_eq!(d.canonical().as_str(), "d6:123456");
        assert!((d.bits() - 6.0 * 6f64.log2()).abs() < 1e-9);
        let c = Throws::parse(ThrowKind::Coin, "h t 1 0").unwrap();
        assert_eq!(c.canonical().as_str(), "coin:HTHT");
        assert!(Throws::parse(ThrowKind::D6, "1 7").is_err());
        assert!(Throws::parse(ThrowKind::Coin, "x").is_err());
        assert_eq!(ThrowKind::D6.needed(), 50);
        assert_eq!(ThrowKind::Coin.needed(), 128);
        assert!(!format!("{d:?}").contains("123"));
    }

    #[test]
    fn flags_made_up_throws() {
        let fair = Throws::parse(ThrowKind::D6, &"162534".repeat(9)).unwrap();
        assert_eq!(fair.warning(), None);
        let lazy = Throws::parse(ThrowKind::D6, &"1".repeat(50)).unwrap();
        assert!(lazy.warning().is_some());
        let skewed = Throws::parse(ThrowKind::D6, &"1112131415".repeat(5)).unwrap();
        assert!(skewed.warning().is_some());
        let missing_face = Throws::parse(ThrowKind::D6, &"12345".repeat(10)).unwrap();
        assert!(missing_face.warning().is_some());
        let run = Throws::parse(ThrowKind::D6, &format!("{}666666", "162534".repeat(7))).unwrap();
        assert!(run.warning().is_some());
        // Seven heads in a row is ordinary over 128 flips.
        let coins = format!("{}HHHHHHH", "HT".repeat(60));
        assert_eq!(Throws::parse(ThrowKind::Coin, &coins).unwrap().warning(), None);
    }
}
