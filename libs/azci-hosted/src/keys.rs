//! A key that signs for the hosted network, and the check of what it signed: suite 3 of azlin-crypto (Ed25519 and ML-DSA-87,
//! both must verify).

use azlin_credits::server::{hex, request::signed_by, unhex};
use azul_crypto::{
    policy::Policy,
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{self, SigningKeys},
    SuiteId,
};

/// The largest key text that is read, in bytes.
const MAX_KEY_BYTES: usize = 16 << 10;

/// A public key as a list spells it: the suite's number and the keys in hex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Public {
    pub suite: u16,
    pub keys: String,
}

impl Public {
    /// Whether this key signed `message` in `domain`. `signature` is hex.
    #[must_use]
    pub fn signed(&self, domain: &str, message: &[u8], signature: &str, now_s: u64) -> bool {
        unhex(signature, azlin_credits::server::request::MAX_SIG_BYTES)
            .is_some_and(|set| signed_by(self.suite, &self.keys, domain, message, &set, now_s))
    }
}

/// A key that signs. `Debug` shows nothing of it.
pub struct Key(SigningKeys);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(<hidden>)")
    }
}

impl Key {
    /// A new key of the strongest suite.
    ///
    /// # Errors
    /// The system gave no randomness.
    pub fn generate() -> Result<Key, String> {
        sig::sig_keygen(SUITE_STRONG_1024, &mut OsRng).map(|(_, keys)| Key(keys)).map_err(|e| e.to_string())
    }

    /// From the text of its file: `<suite>:<hex of the seeds>`.
    ///
    /// # Errors
    /// What is wrong with it, without a character of it.
    pub fn parse(text: &str) -> Result<Key, String> {
        let (suite, seeds) = text.trim().split_once(':').ok_or("a signing key reads <suite>:<hex>")?;
        let suite: u16 = suite.parse().map_err(|_| "the suite of the signing key is no number")?;
        let bytes = unhex(seeds, MAX_KEY_BYTES).ok_or("the seeds of the signing key are no hex")?;
        SigningKeys::from_bytes(SuiteId(suite), &bytes).map(Key).map_err(|e| format!("the signing key does not read: {e}"))
    }

    /// The text of its file: secret.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{}:{}", self.0.suite().0, hex(&self.0.to_bytes()))
    }

    #[must_use]
    pub fn public(&self) -> Public {
        let keys = self.0.verify_keys();
        Public { suite: keys.suite.0, keys: hex(&keys.to_bytes()) }
    }

    /// The signature over `message` in `domain`, hex.
    ///
    /// # Errors
    /// The key or the randomness failed.
    pub fn sign(&self, domain: &str, message: &[u8], now_s: u64) -> Result<String, String> {
        let policy = Policy::strongest().at(now_s);
        let set = sig::sign(&policy, &self.0, domain, message, &mut OsRng).map_err(|e| e.to_string())?;
        Ok(hex(&set.to_bytes()))
    }
}
