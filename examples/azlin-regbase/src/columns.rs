//! The key columns of the registry under a suite (CRYPTO-13b and CRYPTO-40 of the crypto audit of
//! 2026-12-09; planning/architecture.md section 5.3 "Registry: accounts, members, devices"; build
//! unit S9, lane W1-S9a).
//!
//! A member or a device publishes two public key bundles: what an envelope is sealed to (`kem_pub`)
//! and what its signature sets are verified with (`sig_pub`). Under suite 3 (P-384 with ML-KEM-1024,
//! Ed25519 with ML-DSA-87) they are 1,665 and 2,624 bytes. The sizes come from the suite
//! ([`azul_crypto::kem::kem_public_len`], [`azul_crypto::sig::sig_public_len`]) and from no
//! constant of this crate, so a bundle of another suite has its own size and a bundle of the wrong
//! size is refused, never cut or padded.
//!
//! | type | what | size |
//! |---|---|---|
//! | [`KemPub`] | the `kem_pub` column: the KEM bundle of a suite | the suite's |
//! | [`SigPub`] | the `sig_pub` column: the signature key bundle of a suite | the suite's |
//! | [`KeyColumns`] | both columns of one key row, under one suite | - |
//!
//! The suite is part of every value, so a row that holds a bundle also knows how to read it. A
//! bundle is checked when it is made: a P-384 point that is on the curve, a canonical ML-KEM key,
//! an Ed25519 key of large order. A row never stores a key that a later `seal_to` or `verify` would
//! refuse. The 32-byte `PublicKey32` stays the column of the rows that were written before the
//! strong lane, and they stay readable.
//!
//! `StrongPublic` of azlin-keys carries both bundles in one value of 4,291 bytes. [`KeyColumns`]
//! converts to and from it.
//!
//! Caller: azlin-registry's key rows (`MemberRecord`, the device rows), INT-S15-1 (stores the
//! `StrongPublic` of a member), [`crate::proof`] (`verify_strong_key_proof`).

use core::fmt;

use azlin_keys::strong::StrongPublic;
use azul_crypto::compat::{ed25519_public_check, Ed25519Public};
use azul_crypto::ids::ED25519;
use azul_crypto::kem::{kem_public_len, KemPublic};
use azul_crypto::sig::{sig_public_len, VerifyKeys};
use azul_crypto::SuiteId;

use crate::error::BoundError;

/// The `kem_pub` column: the public KEM key bundle of a suite, the public keys of its KEM
/// components one after the other. It is what `seal_to` takes (see [`KemPub::to_kem_public`]).
/// `Debug` prints the suite and the length.
///
/// Caller: the key rows of azlin-registry, [`KeyColumns`].
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KemPub {
    suite: SuiteId,
    bytes: Vec<u8>,
}

impl KemPub {
    /// The bundle of `suite` with these bytes. Refused when the suite has no KEM
    /// ([`BoundError::BadKey`]), when the length is not the suite's ([`BoundError::WrongSize`]) and
    /// when a key of the bundle is not a valid public key ([`BoundError::BadKey`]).
    pub fn new(suite: SuiteId, bytes: Vec<u8>) -> Result<KemPub, BoundError> {
        const WHAT: &str = "KemPub";
        let expected = kem_public_len(suite).map_err(|_| BoundError::BadKey { what: WHAT })?;
        if bytes.len() != expected {
            return Err(BoundError::WrongSize {
                what: WHAT,
                len: bytes.len(),
                expected,
            });
        }
        let public = KemPublic { suite, bytes };
        public
            .validate()
            .map_err(|_| BoundError::BadKey { what: WHAT })?;
        Ok(KemPub {
            suite,
            bytes: public.bytes,
        })
    }

    /// The bundle with a copy of these bytes; refused as [`KemPub::new`].
    pub fn from_slice(suite: SuiteId, bytes: &[u8]) -> Result<KemPub, BoundError> {
        KemPub::new(suite, bytes.to_vec())
    }

    /// The suite of the bundle.
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The number of bytes.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Never true: a bundle has the size of its suite.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The bundle as `seal_to` takes it.
    pub fn to_kem_public(&self) -> KemPublic {
        KemPublic {
            suite: self.suite,
            bytes: self.bytes.clone(),
        }
    }
}

impl fmt::Debug for KemPub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KemPub(suite {}, len {})", self.suite, self.bytes.len())
    }
}

/// The `sig_pub` column: the public signature key bundle of a suite, the public keys of its
/// signature components one after the other (Ed25519 first and ML-DSA-87 second for suite 3). It
/// is what a signature set is verified with (see [`SigPub::to_verify_keys`]). `Debug` prints the
/// suite and the length.
///
/// Caller: the key rows of azlin-registry, [`KeyColumns`], `verify_strong_key_proof`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SigPub {
    suite: SuiteId,
    bytes: Vec<u8>,
}

impl SigPub {
    /// The bundle of `suite` with these bytes. Refused when the suite does not sign
    /// ([`BoundError::BadKey`]), when the length is not the suite's ([`BoundError::WrongSize`]) and
    /// when an Ed25519 key of the bundle is not a point of large order ([`BoundError::BadKey`]).
    pub fn new(suite: SuiteId, bytes: Vec<u8>) -> Result<SigPub, BoundError> {
        const WHAT: &str = "SigPub";
        let expected = sig_public_len(suite).map_err(|_| BoundError::BadKey { what: WHAT })?;
        if bytes.len() != expected {
            return Err(BoundError::WrongSize {
                what: WHAT,
                len: bytes.len(),
                expected,
            });
        }
        let keys =
            VerifyKeys::from_bytes(suite, &bytes).map_err(|_| BoundError::BadKey { what: WHAT })?;
        for part in keys.parts.iter().filter(|part| part.alg == ED25519) {
            let key: [u8; 32] = part
                .public
                .as_slice()
                .try_into()
                .map_err(|_| BoundError::BadKey { what: WHAT })?;
            if ed25519_public_check(&key) != Ed25519Public::Usable {
                return Err(BoundError::BadKey { what: WHAT });
            }
        }
        Ok(SigPub { suite, bytes })
    }

    /// The bundle with a copy of these bytes; refused as [`SigPub::new`].
    pub fn from_slice(suite: SuiteId, bytes: &[u8]) -> Result<SigPub, BoundError> {
        SigPub::new(suite, bytes.to_vec())
    }

    /// The suite of the bundle.
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The number of bytes.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Never true: a bundle has the size of its suite.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The bundle as the keys a signature set is verified with. The refusal cannot happen for a
    /// value made by [`SigPub::new`]; it is a refusal and not a panic all the same.
    pub fn to_verify_keys(&self) -> Result<VerifyKeys, BoundError> {
        VerifyKeys::from_bytes(self.suite, &self.bytes)
            .map_err(|_| BoundError::BadKey { what: "SigPub" })
    }
}

impl fmt::Debug for SigPub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SigPub(suite {}, len {})", self.suite, self.bytes.len())
    }
}

/// Both public key columns of one key row, under one suite.
///
/// Caller: the key rows of azlin-registry, INT-S15-1.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct KeyColumns {
    kem_pub: KemPub,
    sig_pub: SigPub,
}

impl KeyColumns {
    /// The two columns; refused ([`BoundError::BadKey`]) when they are of different suites.
    pub fn new(kem_pub: KemPub, sig_pub: SigPub) -> Result<KeyColumns, BoundError> {
        if kem_pub.suite != sig_pub.suite {
            return Err(BoundError::BadKey { what: "KeyColumns" });
        }
        Ok(KeyColumns { kem_pub, sig_pub })
    }

    /// The columns of a `StrongPublic` (suite 3): both bundles, checked once more when the columns
    /// are made.
    pub fn from_strong_public(public: &StrongPublic) -> Result<KeyColumns, BoundError> {
        let kem_pub = KemPub::new(public.kem.suite, public.kem.bytes.clone())?;
        let sig_pub = SigPub::new(public.verify.suite, public.verify.to_bytes())?;
        KeyColumns::new(kem_pub, sig_pub)
    }

    /// The `StrongPublic` of these columns. Refused ([`BoundError::BadKey`]) for a suite that is not
    /// the strong one: `StrongPublic` is the value of suite 3.
    pub fn to_strong_public(&self) -> Result<StrongPublic, BoundError> {
        let mut value = Vec::with_capacity(2 + self.kem_pub.len() + self.sig_pub.len());
        value.extend_from_slice(&self.kem_pub.suite.0.to_be_bytes());
        value.extend_from_slice(self.kem_pub.as_bytes());
        value.extend_from_slice(self.sig_pub.as_bytes());
        StrongPublic::from_bytes(&value).map_err(|_| BoundError::BadKey { what: "KeyColumns" })
    }

    /// The suite of both columns.
    pub fn suite(&self) -> SuiteId {
        self.kem_pub.suite
    }

    /// The `kem_pub` column.
    pub fn kem_pub(&self) -> &KemPub {
        &self.kem_pub
    }

    /// The `sig_pub` column.
    pub fn sig_pub(&self) -> &SigPub {
        &self.sig_pub
    }
}
