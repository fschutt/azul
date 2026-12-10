//! The escrow key: one 64-byte master seed and the suite 4 KEM key pair derived from it.
//!
//! The seed is the only secret that is split (see [`crate::shares`]). The key pair is made from it
//! in two steps: the KDF of `azlin-crypto` turns the 64 bytes into a 32-byte seed under the context
//! [`KEM_SEED_CONTEXT`], and `kem_keygen_from_seed` makes the suite 4 pair from that. The same
//! master seed gives the same pair on every machine.
//!
//! The public half is the escrow public record: the 24-byte AZX header (kind 7, key record, layout
//! version 1, suite 4, the id of the bundle) and the KEM public bundle (about 23 KB, most of it the
//! FrodoKEM key). It is stored once, not once per member.

use core::fmt;

use azul_crypto::header::{Header, Kind, HEADER_BYTES};
use azul_crypto::kdf::{kdf, Context};
use azul_crypto::kem::{kem_keygen_from_seed, kem_public_len, KemPublic, KemSecret};
use azul_crypto::limits::{cap, Limits};
use azul_crypto::registry::{self, SUITE_ROOT_1024};
use azul_crypto::{ct, KeyId, Rng, SuiteId};
use zeroize::{Zeroize, Zeroizing};

use crate::custody::SEED_BYTES;
use crate::error::EscrowError;

/// The suite of the escrow key: the root suite (P-384, ML-KEM-1024 and FrodoKEM-1344).
pub const ESCROW_SUITE: SuiteId = SUITE_ROOT_1024;

/// The layout version of the escrow public record.
pub const RECORD_FMT_VER: u8 = 1;

/// The KDF context that turns the master seed into the 32-byte seed of the KEM key pair.
pub const KEM_SEED_CONTEXT: Context = Context("azlin-escrow/v1 kem seed");

/// The master seed: 64 bytes, wiped when dropped, never printed.
pub struct MasterSeed(Zeroizing<[u8; SEED_BYTES]>);

impl fmt::Debug for MasterSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterSeed(..)")
    }
}

impl PartialEq for MasterSeed {
    fn eq(&self, other: &Self) -> bool {
        ct::ct_eq(self.0.as_slice(), other.0.as_slice())
    }
}

impl Eq for MasterSeed {}

impl MasterSeed {
    /// A fresh seed from the random source.
    ///
    /// # Errors
    ///
    /// `Crypto(Rng)` when the source fails. No seed exists then.
    pub fn generate(rng: &mut dyn Rng) -> Result<MasterSeed, EscrowError> {
        let mut bytes = Zeroizing::new([0u8; SEED_BYTES]);
        rng.fill(&mut *bytes)?;
        Ok(MasterSeed(bytes))
    }

    /// Reads a seed of exactly [`SEED_BYTES`] bytes.
    ///
    /// # Errors
    ///
    /// `Malformed("escrow-seed-length")` for any other length.
    pub fn from_bytes(bytes: &[u8]) -> Result<MasterSeed, EscrowError> {
        if bytes.len() != SEED_BYTES {
            return Err(EscrowError::Malformed("escrow-seed-length"));
        }
        let mut out = Zeroizing::new([0u8; SEED_BYTES]);
        out.copy_from_slice(bytes);
        Ok(MasterSeed(out))
    }

    /// The bytes. The caller must not keep them longer than needed.
    #[must_use]
    pub fn expose(&self) -> &[u8; SEED_BYTES] {
        &self.0
    }

    /// A second owner of the same seed (also wiped on drop).
    #[must_use]
    pub fn duplicate(&self) -> MasterSeed {
        MasterSeed(Zeroizing::new(*self.0))
    }

    /// Zeroes the bytes in place. Gives whether every byte is zero afterwards (the key agent reports
    /// it).
    pub fn wipe(&mut self) -> bool {
        self.0.zeroize();
        self.0.iter().all(|byte| *byte == 0)
    }
}

/// The 32-byte seed of the KEM key pair, derived from the master seed.
///
/// # Errors
///
/// None in practice: the KDF takes 32 bytes of output. The `Result` keeps the call free of panics.
pub fn kem_seed(seed: &MasterSeed) -> Result<Zeroizing<[u8; 32]>, EscrowError> {
    let mut out = Zeroizing::new([0u8; 32]);
    kdf(&KEM_SEED_CONTEXT, &[seed.expose()], &mut *out)?;
    Ok(out)
}

/// Whether `suite` is the escrow suite. A weaker suite is refused, an unknown suite is an error.
///
/// # Errors
///
/// `Crypto(UnknownSuite)` for a suite that does not exist, `SuiteTooWeak` for any other than the
/// escrow suite.
pub fn check_escrow_suite(suite: SuiteId) -> Result<(), EscrowError> {
    registry::suite(suite)?;
    if suite == ESCROW_SUITE {
        Ok(())
    } else {
        Err(EscrowError::SuiteTooWeak { suite: suite.0, needed: ESCROW_SUITE.0 })
    }
}

/// The public half of the escrow key: a suite 4 KEM bundle and its id. Members' keys are wrapped to
/// it ([`crate::wrap`]).
#[derive(Clone, PartialEq, Eq)]
pub struct EscrowKey {
    public: KemPublic,
}

impl fmt::Debug for EscrowKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EscrowKey({})", self.id())
    }
}

impl EscrowKey {
    /// Takes a public bundle as an escrow key. It must be a valid suite 4 bundle.
    ///
    /// # Errors
    ///
    /// `Crypto(UnknownSuite)`, `SuiteTooWeak` for a suite other than 4, `Crypto(BadKey)` or
    /// `Crypto(Malformed)` for a bundle that is not valid.
    pub fn from_public(public: KemPublic) -> Result<EscrowKey, EscrowError> {
        check_escrow_suite(public.suite)?;
        public.validate()?;
        Ok(EscrowKey { public })
    }

    /// The KEM public bundle.
    #[must_use]
    pub fn public(&self) -> &KemPublic {
        &self.public
    }

    /// The id of the bundle: `SHA-384(suite || bundle)[..16]`. Wraps, shares and audit records name
    /// the escrow key by it.
    #[must_use]
    pub fn id(&self) -> KeyId {
        self.public.key_id()
    }

    /// The escrow public record: the AZX header (kind 7, layout version 1, suite 4, the bundle's
    /// id) and the bundle.
    #[must_use]
    pub fn to_record(&self) -> Vec<u8> {
        let header = Header::new(Kind::KeyRecord, RECORD_FMT_VER, self.public.suite, self.id());
        let mut out = Vec::with_capacity(HEADER_BYTES + self.public.bytes.len());
        out.extend_from_slice(&header.to_bytes());
        out.extend_from_slice(&self.public.bytes);
        out
    }

    /// Reads an escrow public record. The check order is the header's: magic, kind, suite, layout
    /// version, then the length of the bundle from the suite table and the key id.
    ///
    /// # Errors
    ///
    /// `TooLarge` over the bundle cap, `Malformed` naming the field, `Crypto(UnknownSuite)`,
    /// `SuiteTooWeak`, or the errors of [`EscrowKey::from_public`].
    pub fn from_record(bytes: &[u8], limits: &Limits) -> Result<EscrowKey, EscrowError> {
        cap("escrow-record", bytes.len(), limits.max_key_bundle.saturating_add(HEADER_BYTES))?;
        let header = Header::from_bytes(bytes).map_err(|_| EscrowError::Malformed("escrow-record-header"))?;
        if header.kind != Kind::KeyRecord {
            return Err(EscrowError::Malformed("escrow-record-kind"));
        }
        check_escrow_suite(header.suite)?;
        if header.fmt_ver != RECORD_FMT_VER {
            return Err(EscrowError::Malformed("escrow-record-version"));
        }
        let body = bytes.get(HEADER_BYTES..).ok_or(EscrowError::Malformed("escrow-record-length"))?;
        if body.len() != kem_public_len(header.suite)? {
            return Err(EscrowError::Malformed("escrow-record-length"));
        }
        let public = KemPublic { suite: header.suite, bytes: body.to_vec() };
        if public.key_id() != header.key_id {
            return Err(EscrowError::Malformed("escrow-record-key-id"));
        }
        EscrowKey::from_public(public)
    }
}

/// The escrow key pair of a master seed: the public record and the KEM secret that opens the wraps.
/// The same seed gives the same pair.
///
/// # Errors
///
/// The errors of the key generation (none for a valid build).
pub fn derive_escrow_key(seed: &MasterSeed) -> Result<(EscrowKey, KemSecret), EscrowError> {
    let sub_seed = kem_seed(seed)?;
    let (public, secret) = kem_keygen_from_seed(ESCROW_SUITE, &sub_seed)?;
    Ok((EscrowKey::from_public(public)?, secret))
}

#[cfg(test)]
#[path = "key_test.rs"]
mod key_test;
