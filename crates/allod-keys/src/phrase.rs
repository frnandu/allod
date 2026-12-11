use std::fmt;

use bip39::{Language, Mnemonic};
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::KeyError;

/// Length of each entropy source mixed into a new phrase.
pub const ENTROPY_SOURCE_LEN: usize = 32;

/// Domain tag of the seed mixing hash ([`RecoveryPhrase::from_sources`]).
pub const SEED_MIX_TAG: &[u8] = b"allod/seed/v1";

/// A BIP39 recovery phrase (12 or 24 English words, no BIP39 passphrase).
///
/// `Debug` never prints the words.
#[derive(Clone)]
pub struct RecoveryPhrase {
    mnemonic: Mnemonic,
}

impl RecoveryPhrase {
    /// Generates a new 12-word phrase from the OS random number generator alone.
    pub fn generate() -> Result<Self, KeyError> {
        Ok(Self::generate_mixed(None)?.0)
    }

    /// Generates a new 12-word phrase from 32 bytes of the OS random number generator,
    /// hashed together with `client` (32 bytes the owner's browser or CLI gathered: its
    /// own random number generator, input timings, dice or coin throws).
    ///
    /// The hash is at least as unpredictable as its strongest input, so the phrase stays
    /// safe when either side's generator is broken, and a weak or hostile `client` cannot
    /// make it weaker than the OS bytes alone. Returns the OS bytes too, so the owner can
    /// check the derivation ([`Self::from_sources`]); they are as secret as the phrase.
    pub fn generate_mixed(
        client: Option<&[u8; 32]>,
    ) -> Result<(Self, Zeroizing<[u8; 32]>), KeyError> {
        let mut os = Zeroizing::new([0u8; ENTROPY_SOURCE_LEN]);
        // The OS generator directly (getrandom), not a user-space generator seeded from it.
        rand::rngs::OsRng
            .try_fill_bytes(&mut os[..])
            .map_err(|e| KeyError::Entropy(e.to_string()))?;
        if os.iter().all(|b| *b == 0) {
            return Err(KeyError::Entropy("the OS random number generator returned zeros".into()));
        }
        Ok((Self::from_sources(&os, client)?, os))
    }

    /// The phrase for given sources (deterministic):
    /// `entropy = SHA-256("allod/seed/v1" ‖ os ‖ client)[..16]`, then BIP39 (12 words).
    /// Without `client` the hash covers the tag and `os` only.
    pub fn from_sources(
        os: &[u8; ENTROPY_SOURCE_LEN],
        client: Option<&[u8; ENTROPY_SOURCE_LEN]>,
    ) -> Result<Self, KeyError> {
        let mut hasher = Sha256::new();
        hasher.update(SEED_MIX_TAG);
        hasher.update(os);
        if let Some(client) = client {
            hasher.update(client);
        }
        let digest = Zeroizing::new(<[u8; 32]>::from(hasher.finalize()));
        let mnemonic = Mnemonic::from_entropy_in(Language::English, &digest[..16])
            .map_err(|e| KeyError::InvalidPhrase(e.to_string()))?;
        Ok(RecoveryPhrase { mnemonic })
    }

    /// Parses a phrase typed by a user: case and extra whitespace are ignored.
    pub fn parse(words: &str) -> Result<Self, KeyError> {
        let normalized = Zeroizing::new(words.split_whitespace().collect::<Vec<_>>().join(" "));
        let normalized = Zeroizing::new(normalized.to_lowercase());
        let mnemonic = Mnemonic::parse_in_normalized(Language::English, &normalized)
            .map_err(|e| KeyError::InvalidPhrase(e.to_string()))?;
        match mnemonic.word_count() {
            12 | 24 => Ok(RecoveryPhrase { mnemonic }),
            n => Err(KeyError::InvalidPhrase(format!("expected 12 or 24 words, got {n}"))),
        }
    }

    /// Number of words.
    pub fn word_count(&self) -> usize {
        self.mnemonic.word_count()
    }

    /// The words, space-separated. Handle with care: this is the wallet secret.
    pub fn expose_words(&self) -> Zeroizing<String> {
        Zeroizing::new(self.mnemonic.to_string())
    }

    /// The 64-byte BIP39 seed (empty passphrase).
    pub fn seed(&self) -> Zeroizing<[u8; 64]> {
        Zeroizing::new(self.mnemonic.to_seed(""))
    }
}

impl fmt::Debug for RecoveryPhrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RecoveryPhrase({} words, redacted)", self.word_count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTOR: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                          abandon abandon abandon about";

    #[test]
    fn generates_12_words() {
        let p = RecoveryPhrase::generate().unwrap();
        assert_eq!(p.word_count(), 12);
        assert_ne!(
            p.expose_words().as_str(),
            RecoveryPhrase::generate().unwrap().expose_words().as_str()
        );
    }

    #[test]
    fn mixing_vector() {
        // `(printf 'allod/seed/v1'; head -c32 /dev/zero | tr '\0' '\1';
        //   head -c32 /dev/zero | tr '\0' '\2') | sha256sum`
        // = b99fc99ea62abe0081aa62ee859a47bb3f2105…; its first 16 bytes are the BIP39 entropy.
        let p = RecoveryPhrase::from_sources(&[1; 32], Some(&[2; 32])).unwrap();
        let entropy = hex::decode("b99fc99ea62abe0081aa62ee859a47bb").unwrap();
        let expected = Mnemonic::from_entropy(&entropy).unwrap();
        assert_eq!(p.expose_words().as_str(), expected.to_string());
        // Pinned in web/src/lib/entropy.test.ts too.
        assert_eq!(
            p.expose_words().as_str(),
            "ridge wrestle guilt era program able allow era update coast music jar"
        );
        assert_eq!(p.word_count(), 12);
    }

    #[test]
    fn every_source_changes_the_phrase() {
        let base = RecoveryPhrase::from_sources(&[1; 32], Some(&[2; 32])).unwrap();
        let other_client = RecoveryPhrase::from_sources(&[1; 32], Some(&[3; 32])).unwrap();
        let other_os = RecoveryPhrase::from_sources(&[4; 32], Some(&[2; 32])).unwrap();
        let no_client = RecoveryPhrase::from_sources(&[1; 32], None).unwrap();
        let zero_client = RecoveryPhrase::from_sources(&[1; 32], Some(&[0; 32])).unwrap();
        let words = |p: &RecoveryPhrase| p.expose_words().to_string();
        let all = [&base, &other_client, &other_os, &no_client, &zero_client].map(words);
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn generate_mixed_uses_fresh_os_bytes() {
        let client = [7u8; 32];
        let (a, os_a) = RecoveryPhrase::generate_mixed(Some(&client)).unwrap();
        let (b, os_b) = RecoveryPhrase::generate_mixed(Some(&client)).unwrap();
        assert_ne!(*os_a, *os_b);
        assert_ne!(a.expose_words().as_str(), b.expose_words().as_str());
        let again = RecoveryPhrase::from_sources(&os_a, Some(&client)).unwrap();
        assert_eq!(a.expose_words().as_str(), again.expose_words().as_str());
    }

    #[test]
    fn parses_messy_input() {
        let p = RecoveryPhrase::parse("  ABANDON abandon\nabandon abandon abandon abandon abandon abandon abandon abandon abandon About ").unwrap();
        assert_eq!(p.word_count(), 12);
        assert_eq!(
            p.expose_words().as_str(),
            VECTOR.split_whitespace().collect::<Vec<_>>().join(" ")
        );
    }

    #[test]
    fn bip39_seed_vector() {
        // BIP39 reference vector (empty passphrase).
        let seed = RecoveryPhrase::parse(VECTOR).unwrap().seed();
        assert_eq!(
            hex::encode(&seed[..]),
            "5eb00bbddcf069084889a8ab9155568165f5c453ccb85e70811aaed6f6da5fc1\
             9a5ac40b389cd370d086206dec8aa6c43daea6690f20ad3d8d48b2d2ce9e38e4"
        );
    }

    #[test]
    fn rejects_bad_checksum_and_lengths() {
        assert!(RecoveryPhrase::parse("abandon abandon abandon").is_err());
        assert!(RecoveryPhrase::parse(&VECTOR.replace("about", "abandon")).is_err());
        let fifteen = "abandon ".repeat(14) + "address";
        assert!(RecoveryPhrase::parse(&fifteen).is_err());
    }

    #[test]
    fn debug_is_redacted() {
        let p = RecoveryPhrase::parse(VECTOR).unwrap();
        let shown = format!("{p:?}");
        assert!(!shown.contains("abandon"));
        assert!(shown.contains("12 words"));
    }
}
