//! The key columns of suite 3 of a member or a device (planning/architecture.md section 5.3
//! "Registry: accounts, members, devices" `kem_pub`, `sig_pub`; section 1.4 rule 4 "Everything has a
//! limit, stated up front"; crypto audit 2026-12-09, CRYPTO-13b and CRYPTO-40).
//!
//! What is sealed to a member or a device is sealed to its KEM bundle (`kem_pub`, 1,665 bytes: P-384
//! and ML-KEM-1024). What it signs is checked with its signing bundle (`sig_pub`, 2,624 bytes: Ed25519
//! and ML-DSA-87). [`StrongColumns`] is
//! the value of both columns with the suite that says how long each must be, so a row never holds a
//! bundle of a suite it does not name. The lengths come from azlin-crypto, never from a constant of
//! this crate, so a suite that is added to the registry needs no change here.
//!
//! The bytes of [`StrongColumns::to_bytes`] are the bytes of `azlin_keys::strong::StrongPublic::to_bytes`:
//! the suite as two bytes (big endian), the KEM bundle, the signing bundle. A registry that stores the
//! value reads it back with [`StrongColumns::from_bytes`] and hands it to `StrongPublic::from_bytes`
//! where a key is used, which checks that the keys are points and canonical keys. This crate checks
//! the shape of a column and no more: no clock, no randomness, no check of a key.
//!
//! | item | what |
//! |---|---|
//! | [`StrongColumns`] | the suite, `kem_pub` and `sig_pub` of a row; refuses a length the suite does not give |
//! | [`SealPublic`] | a KEM bundle that stands alone: the audit key and the escrow key of a team |
//! | [`bundle_lens`] | the bytes of the two bundles of a suite |
//! | [`strong_columns_len`] | the bytes of the stored value of a suite |
//! | [`strong_columns_len_max`] | the longest stored value over the suites a row may name |

use core::fmt;

use azul_crypto::kem::kem_public_len;
use azul_crypto::registry::suites;
use azul_crypto::sig::sig_public_len;
use azul_crypto::SuiteId;

use crate::document::{document_suite, SignerPublic};
use crate::error::BoundError;

/// The bytes of the suite id at the start of the stored value.
const SUITE_ID_LEN: usize = 2;

/// The lengths of the two bundles of `suite`: (`kem_pub`, `sig_pub`), 1,665 and 2,624 bytes for suite 3.
/// A suite that no document may be signed under has none, and no row can name it: a weaker one than suite 3, one for root
/// keys only, one that cannot both seal and sign. *Example:* a device that comes in with the keys of suite 2 is refused,
/// so no key of a team is ever sealed to it.
///
/// # Errors
///
/// [`BoundError::UnknownSuite`].
///
/// Caller: this module, the testkit of azlin-registry.
pub fn bundle_lens(suite: SuiteId) -> Result<(usize, usize), BoundError> {
    let unknown = BoundError::UnknownSuite {
        what: "StrongColumns",
        suite: suite.0,
    };
    if document_suite(suite).is_none() {
        return Err(unknown);
    }
    match (kem_public_len(suite), sig_public_len(suite)) {
        (Ok(kem), Ok(sig)) => Ok((kem, sig)),
        (Err(_), _) | (_, Err(_)) => Err(unknown),
    }
}

/// The bytes of the stored value of a row of `suite`: the suite, `kem_pub` and `sig_pub` (4,291 for
/// suite 3).
///
/// # Errors
///
/// [`BoundError::UnknownSuite`] for a suite no row may name ([`bundle_lens`]).
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.3 (`kem_pub`, `sig_pub`).
///
/// Caller: the rows of azlin-registry (S9a), the tests.
pub fn strong_columns_len(suite: SuiteId) -> Result<usize, BoundError> {
    let (kem, sig) = bundle_lens(suite)?;
    Ok(SUITE_ID_LEN.saturating_add(kem).saturating_add(sig))
}

/// The longest stored value over the suites that a row may name (4,291 today). A column that is capped by it
/// follows the registry.
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.3.
///
/// Caller: the columns of azlin-registry (the limit of the `kem_pub` and `sig_pub` blobs), the tests.
pub fn strong_columns_len_max() -> usize {
    let mut longest = 0;
    for suite in suites() {
        if let Ok(len) = strong_columns_len(suite.id) {
            longest = longest.max(len);
        }
    }
    longest
}

/// The `kem_pub` and `sig_pub` columns of a member or a device, with the suite they are of. Public
/// data. Both bundles have exactly the length of the suite: a value that is longer or shorter is
/// refused, never cut or padded. `Debug` prints the suite and the lengths and no byte.
///
/// Implements planning/architecture.md section 5.3 (`kem_pub`, `sig_pub`) and section 1.4 rule 4.
///
/// Caller: `MemberRow` and `DeviceRow` of azlin-registry (INT-S15-1), `PublicKeys` of azlin-teamlog
/// (the same two bundles), the tests.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StrongColumns {
    suite: SuiteId,
    kem_pub: Vec<u8>,
    sig_pub: Vec<u8>,
}

impl StrongColumns {
    /// The columns of `suite` from its two bundles.
    ///
    /// # Errors
    ///
    /// [`BoundError::UnknownSuite`] for a suite no row may name ([`bundle_lens`]), [`BoundError::WrongLength`] for a bundle that is not the suite's length.
    ///
    /// Implements planning/architecture.md section 5.3 and section 1.4 rule 4.
    ///
    /// Caller: azlin-registry (a device's enrollment), the tests.
    pub fn new(
        suite: SuiteId,
        kem_pub: Vec<u8>,
        sig_pub: Vec<u8>,
    ) -> Result<StrongColumns, BoundError> {
        let (kem_len, sig_len) = bundle_lens(suite)?;
        if kem_pub.len() != kem_len {
            return Err(BoundError::WrongLength {
                what: "kem_pub",
                len: kem_pub.len(),
                want: kem_len,
            });
        }
        if sig_pub.len() != sig_len {
            return Err(BoundError::WrongLength {
                what: "sig_pub",
                len: sig_pub.len(),
                want: sig_len,
            });
        }
        Ok(StrongColumns {
            suite,
            kem_pub,
            sig_pub,
        })
    }

    /// Reads the stored value: the suite (two bytes, big endian), `kem_pub`, `sig_pub`. The total
    /// length is the suite's, and nothing may follow.
    ///
    /// # Errors
    ///
    /// The refusals of [`StrongColumns::new`]; a value shorter than the suite id is
    /// [`BoundError::WrongLength`] of the whole value.
    ///
    /// Implements planning/architecture.md section 5.3.
    ///
    /// Caller: azlin-registry (a row read from the log), the tests.
    pub fn from_bytes(bytes: &[u8]) -> Result<StrongColumns, BoundError> {
        let Some((suite, rest)) = bytes.split_first_chunk::<SUITE_ID_LEN>() else {
            return Err(BoundError::WrongLength {
                what: "StrongColumns",
                len: bytes.len(),
                want: SUITE_ID_LEN,
            });
        };
        let suite = SuiteId(u16::from_be_bytes(*suite));
        let (kem_len, sig_len) = bundle_lens(suite)?;
        if rest.len() != kem_len.saturating_add(sig_len) {
            return Err(BoundError::WrongLength {
                what: "StrongColumns",
                len: bytes.len(),
                want: SUITE_ID_LEN.saturating_add(kem_len).saturating_add(sig_len),
            });
        }
        let (kem_pub, sig_pub) = rest.split_at(kem_len);
        StrongColumns::new(suite, kem_pub.to_vec(), sig_pub.to_vec())
    }

    /// The stored value: the suite (two bytes, big endian), `kem_pub`, `sig_pub`.
    ///
    /// Implements planning/architecture.md section 5.3.
    ///
    /// Caller: azlin-registry (the column), the tests.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            SUITE_ID_LEN
                .saturating_add(self.kem_pub.len())
                .saturating_add(self.sig_pub.len()),
        );
        out.extend_from_slice(&self.suite.0.to_be_bytes());
        out.extend_from_slice(&self.kem_pub);
        out.extend_from_slice(&self.sig_pub);
        out
    }

    /// The suite of both bundles.
    ///
    /// Implements planning/architecture.md section 5.3.
    ///
    /// Caller: azlin-registry, the tests.
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The `kem_pub` bundle: what an envelope is sealed to.
    ///
    /// Implements planning/architecture.md section 5.3.
    ///
    /// Caller: azlin-registry, the tests.
    pub fn kem_pub(&self) -> &[u8] {
        &self.kem_pub
    }

    /// The `sig_pub` bundle: what a signature set is verified with (`VerifyKeys::to_bytes`).
    ///
    /// Implements planning/architecture.md section 5.3.
    ///
    /// Caller: azlin-registry, the tests.
    pub fn sig_pub(&self) -> &[u8] {
        &self.sig_pub
    }

    /// The signing key of the row, for a proof of the device ([`crate::proof::ProofKeys`]).
    ///
    /// # Errors
    ///
    /// The refusals of [`SignerPublic::new`]. The columns have a suite that documents are signed under and a bundle
    /// of its length, so there is none today.
    ///
    /// Caller: azlin-registry (a refresh with the device key, the end of an enrollment), the connection
    /// handler.
    pub fn signer(&self) -> Result<SignerPublic, BoundError> {
        SignerPublic::new(self.suite, &self.sig_pub)
    }
}

impl fmt::Debug for StrongColumns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "StrongColumns(suite {}, kem_pub {} bytes, sig_pub {} bytes)",
            self.suite.0,
            self.kem_pub.len(),
            self.sig_pub.len()
        )
    }
}

/// The public half of a key that things are SEALED to and that signs nothing: a team's audit key
/// (its events are sealed to it) and its escrow key. It is the KEM bundle of one suite with the
/// suite's number, exactly as long as the suite says (1,665 bytes for suite 3: P-384 and ML-KEM-1024
/// together). It is a type of its own, so nobody can hand it to a function that checks a signature.
///
/// Like [`StrongColumns`] it checks the shape and no more: that the keys are points and canonical
/// keys is checked where something is sealed to them. `Debug` prints the suite and the length.
///
/// Implements planning/architecture.md section 5.3 (`audit_pub`, `escrow_pub`).
///
/// Caller: `AccountRow` of azlin-registry, the tests.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SealPublic {
    suite: SuiteId,
    keys: Vec<u8>,
}

impl SealPublic {
    /// The key of `suite` from its KEM bundle.
    ///
    /// # Errors
    ///
    /// [`BoundError::UnknownSuite`] for a suite no row may name ([`bundle_lens`]), [`BoundError::WrongLength`] for a
    /// bundle that is not the suite's length.
    ///
    /// Caller: azlin-registry (the row of an account), the tests.
    pub fn new(suite: SuiteId, keys: Vec<u8>) -> Result<SealPublic, BoundError> {
        let (want, _) = bundle_lens(suite)?;
        if keys.len() != want {
            return Err(BoundError::WrongLength {
                what: "SealPublic",
                len: keys.len(),
                want,
            });
        }
        Ok(SealPublic { suite, keys })
    }

    /// Reads the stored value: the suite (two bytes, big endian) and the bundle, nothing after it.
    ///
    /// # Errors
    ///
    /// The refusals of [`SealPublic::new`]; a value shorter than the suite id is
    /// [`BoundError::WrongLength`].
    ///
    /// Caller: azlin-registry (a row read from the log), the tests.
    pub fn from_bytes(bytes: &[u8]) -> Result<SealPublic, BoundError> {
        let Some((suite, keys)) = bytes.split_first_chunk::<SUITE_ID_LEN>() else {
            return Err(BoundError::WrongLength {
                what: "SealPublic",
                len: bytes.len(),
                want: SUITE_ID_LEN,
            });
        };
        SealPublic::new(SuiteId(u16::from_be_bytes(*suite)), keys.to_vec())
    }

    /// The stored value: the suite (two bytes, big endian) and the bundle.
    ///
    /// Caller: azlin-registry (the column), the tests.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(SUITE_ID_LEN.saturating_add(self.keys.len()));
        out.extend_from_slice(&self.suite.0.to_be_bytes());
        out.extend_from_slice(&self.keys);
        out
    }

    /// The suite of the bundle.
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The KEM bundle: what an envelope is sealed to.
    pub fn keys(&self) -> &[u8] {
        &self.keys
    }
}

impl fmt::Debug for SealPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SealPublic(suite {}, {} bytes)",
            self.suite.0,
            self.keys.len()
        )
    }
}
