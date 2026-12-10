//! Who holds a secret and how many must act: the threshold `k`, the officer count `n`, and the
//! suites of the share seals and of the signatures.
//!
//! Two custodies exist:
//!
//! * The owner's own root: an offline root bundle, 2 of 3, and it stays 2 of 3. The share seals
//!   and the signatures use suite 4. [`owner_root_custody`] gives it. No parameter changes it.
//! * The escrow of managed members: a k of n of the customer's choice, `n` at most 255 and
//!   `2 <= k <= n`. The share seals and the signatures use suite 3 at least ([`Custody::member`]).
//!
//! Nothing here weakens a suite: a share is sealed at the strongest suite the officer's bundle
//! has, and a bundle below the custody's suite is refused.

use azul_crypto::registry::{self, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::SuiteId;

use crate::error::EscrowError;

/// The bytes of the master seed. The escrow key pair is derived from it.
pub const SEED_BYTES: usize = 64;

/// The bytes of a share of the seed: the index byte and one byte for each byte of the seed.
pub const SHARE_BYTES: usize = 1 + SEED_BYTES;

/// The most officers of one custody: a share index is a byte other than 0.
pub const MAX_OFFICERS: usize = 255;

/// The fewest officers that must act: one share alone would be the seed.
pub const MIN_THRESHOLD: usize = 2;

/// The threshold of the owner's own root. It stays 2.
pub const OWNER_ROOT_K: u8 = 2;

/// The officer count of the owner's own root. It stays 3.
pub const OWNER_ROOT_N: u8 = 3;

/// How a secret is held: `k` of `n`, and the suites of the share seals and the signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Custody {
    k: u8,
    n: u8,
    share_suite: SuiteId,
    sig_suite: SuiteId,
}

impl Custody {
    /// A custody of `k` of `n` with the given suites. The suites must be known, must run in this
    /// build (the share suite seals, the signature suite signs) and must be suite 3 or stronger.
    ///
    /// # Errors
    ///
    /// `Custody` naming `n` (outside 2 to 255) or `k` (outside 2 to `n`), `SuiteTooWeak` for a
    /// suite below suite 3, `Crypto(UnknownSuite)` or `Crypto(Unsupported)` for a suite that does
    /// not exist or cannot seal or sign.
    pub fn new(k: usize, n: usize, share_suite: SuiteId, sig_suite: SuiteId) -> Result<Custody, EscrowError> {
        if !(MIN_THRESHOLD..=MAX_OFFICERS).contains(&n) {
            return Err(EscrowError::Custody { field: "n", value: n, min: MIN_THRESHOLD, max: MAX_OFFICERS });
        }
        if !(MIN_THRESHOLD..=n).contains(&k) {
            return Err(EscrowError::Custody { field: "k", value: k, min: MIN_THRESHOLD, max: n });
        }
        check_strong(share_suite, true)?;
        check_strong(sig_suite, false)?;
        let (Ok(k), Ok(n)) = (u8::try_from(k), u8::try_from(n)) else {
            return Err(EscrowError::Custody { field: "n", value: n, min: MIN_THRESHOLD, max: MAX_OFFICERS });
        };
        Ok(Custody { k, n, share_suite, sig_suite })
    }

    /// The escrow of a managed member: `k` of `n`, share seals and signatures at suite 3 at least.
    ///
    /// # Errors
    ///
    /// As [`Custody::new`].
    pub fn member(k: usize, n: usize) -> Result<Custody, EscrowError> {
        Custody::new(k, n, SUITE_STRONG_1024, SUITE_STRONG_1024)
    }

    /// How many shares give the seed back.
    #[must_use]
    pub fn k(&self) -> u8 {
        self.k
    }

    /// How many shares exist.
    #[must_use]
    pub fn n(&self) -> u8 {
        self.n
    }

    /// The suite a share seal needs at least. The officer's bundle must have a key of this strength.
    #[must_use]
    pub fn share_suite(&self) -> SuiteId {
        self.share_suite
    }

    /// The suite of the signature sets of the officers' releases and of the audit record.
    #[must_use]
    pub fn sig_suite(&self) -> SuiteId {
        self.sig_suite
    }
}

/// The custody of the owner's own root: an offline root bundle of suite 4 keys, split 2 of 3.
/// Both numbers are fixed.
#[must_use]
pub fn owner_root_custody() -> Custody {
    Custody { k: OWNER_ROOT_K, n: OWNER_ROOT_N, share_suite: SUITE_ROOT_1024, sig_suite: SUITE_ROOT_1024 }
}

/// Whether `suite` is known, runs in this build and is at least as strong as suite 3.
fn check_strong(suite: SuiteId, seals: bool) -> Result<(), EscrowError> {
    let found = registry::suite(suite)?;
    let floor = registry::suite(SUITE_STRONG_1024)?.strength;
    if found.strength < floor {
        return Err(EscrowError::SuiteTooWeak { suite: suite.0, needed: SUITE_STRONG_1024.0 });
    }
    if seals && !found.can_seal() {
        return Err(azul_crypto::CryptoError::Unsupported { suite, what: "kem" }.into());
    }
    if !seals && !found.can_sign() {
        return Err(azul_crypto::CryptoError::Unsupported { suite, what: "signature" }.into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "custody_test.rs"]
mod custody_test;
