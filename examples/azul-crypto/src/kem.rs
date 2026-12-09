//! Key encapsulation: the public and secret key types of a suite, and the component operations the
//! sealing code runs (X25519, P-384 ECDH, ML-KEM-768, ML-KEM-1024).
//!
//! A suite's KEM is a bundle of components in a fixed order: the classical half, then ML-KEM, then
//! a third KEM from another family if the suite has one. The PUBLIC bundle is the components'
//! public keys concatenated. The SECRET is the components' seeds concatenated (X25519: the 32-byte
//! secret; P-384: the 48-byte scalar; ML-KEM: the 64-byte seed `d || z`), so a secret is small and
//! rebuilds the keys deterministically. Sizes come from the component table, never from constants
//! at a call site.
//!
//! Randomness is drawn component by component in suite order, so a fixed byte stream gives fixed
//! keys: X25519 32 bytes, ML-KEM 64 bytes (key pair) or 32 bytes (encapsulation).

use core::fmt;

use ml_kem::kem::{Decapsulate, KeyExport};
use x25519_dalek::{PublicKey as XPublic, StaticSecret as XSecret};
use zeroize::{Zeroize, Zeroizing};

use crate::error::CryptoError;
use crate::hash::sha384;
use crate::ids::{AlgId, KeyId, SuiteId, ML_KEM_1024, ML_KEM_768, P384_ECDH, X25519};
use crate::registry::{self, Suite};
use crate::rng::Rng;

/// What a component does in a hybrid. The order of the roles is the order of the key derivation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// X25519 or P-384: a Diffie-Hellman whose "ciphertext" is the ephemeral public key.
    Classical,
    /// ML-KEM.
    Lattice,
    /// A third KEM from another family (FrodoKEM).
    Third,
}

/// The sizes of a component.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CompInfo {
    pub role: Role,
    pub public_len: usize,
    pub ct_len: usize,
    pub secret_len: usize,
    pub ss_len: usize,
}

pub(crate) fn comp_info(alg: AlgId) -> Option<CompInfo> {
    match alg {
        X25519 => Some(CompInfo { role: Role::Classical, public_len: 32, ct_len: 32, secret_len: 32, ss_len: 32 }),
        P384_ECDH => Some(CompInfo { role: Role::Classical, public_len: 97, ct_len: 97, secret_len: 48, ss_len: 48 }),
        ML_KEM_768 => Some(CompInfo { role: Role::Lattice, public_len: 1184, ct_len: 1088, secret_len: 64, ss_len: 32 }),
        ML_KEM_1024 => Some(CompInfo { role: Role::Lattice, public_len: 1568, ct_len: 1568, secret_len: 64, ss_len: 32 }),
        _ => crate::frodo::comp_info(alg),
    }
}

/// Whether this build can run the KEM component `alg`.
#[must_use]
pub fn kem_implemented(alg: AlgId) -> bool {
    comp_info(alg).is_some()
}

/// A recipient's public key bundle under a suite. It is what a drive, a device or a member
/// publishes. The suite is part of it: the sender reads the suite from the key record.
#[derive(Clone, PartialEq, Eq)]
pub struct KemPublic {
    pub suite: SuiteId,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for KemPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KemPublic(suite {}, {} bytes, {})", self.suite, self.bytes.len(), self.key_id())
    }
}

impl KemPublic {
    /// The key id: `SHA-384(suite u16 BE || bundle)[..16]`.
    #[must_use]
    pub fn key_id(&self) -> KeyId {
        KeyId::of_bundle(self.suite, &self.bytes)
    }

    /// Checks the bundle: the suite is known and can seal in this build, the length is the sum of
    /// the components', every component's public key is valid (on the curve, canonical).
    ///
    /// # Errors
    ///
    /// `UnknownSuite`, `Unsupported`, `BadKey`.
    pub fn validate(&self) -> Result<(), CryptoError> {
        let suite = sealing_suite(self.suite)?;
        for (component, bytes) in suite.kem.iter().zip(split_exact(suite, &self.bytes, |i| i.public_len, "kem-public-length")?) {
            check_public(component.alg, bytes)?;
        }
        Ok(())
    }
}

/// A recipient's secret key: a suite and the components' seeds. Wiped on drop, never printed.
pub struct KemSecret {
    suite: SuiteId,
    seeds: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for KemSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KemSecret(suite {}, ..)", self.suite)
    }
}

impl KemSecret {
    /// Reads a secret from the seeds' concatenation (what [`KemSecret::to_bytes`] gives).
    ///
    /// # Errors
    ///
    /// `UnknownSuite`, `Unsupported`, `Malformed("kem-secret-length")`.
    pub fn from_bytes(suite: SuiteId, bytes: &[u8]) -> Result<KemSecret, CryptoError> {
        let s = sealing_suite(suite)?;
        split_exact(s, bytes, |i| i.secret_len, "kem-secret-length")?;
        Ok(KemSecret { suite, seeds: Zeroizing::new(bytes.to_vec()) })
    }

    /// The suite.
    #[must_use]
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The seeds' concatenation. Store it only sealed.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        self.seeds.clone()
    }

    /// The public bundle that belongs to this secret.
    ///
    /// # Errors
    ///
    /// `UnknownSuite`, `Unsupported`, `BadKey`.
    pub fn public(&self) -> Result<KemPublic, CryptoError> {
        let suite = sealing_suite(self.suite)?;
        let seeds = split_exact(suite, &self.seeds, |i| i.secret_len, "kem-secret-length")?;
        let mut bundle = Vec::new();
        for (component, seed) in suite.kem.iter().zip(seeds) {
            bundle.extend_from_slice(&comp_public(component.alg, seed)?);
        }
        Ok(KemPublic { suite: self.suite, bytes: bundle })
    }

    pub(crate) fn seeds(&self) -> &[u8] {
        &self.seeds
    }
}

/// The suite `id` when it exists and this build can seal under it.
pub(crate) fn sealing_suite(id: SuiteId) -> Result<&'static Suite, CryptoError> {
    let suite = registry::suite(id)?;
    if suite.can_seal() {
        Ok(suite)
    } else {
        Err(CryptoError::Unsupported { suite: id, what: "kem" })
    }
}

/// Splits `bytes` into the components' pieces; the total must match exactly.
pub(crate) fn split_exact<'a>(
    suite: &Suite,
    bytes: &'a [u8],
    size: impl Fn(&CompInfo) -> usize,
    field: &'static str,
) -> Result<Vec<&'a [u8]>, CryptoError> {
    let mut rest = bytes;
    let mut out = Vec::with_capacity(suite.kem.len());
    for component in suite.kem {
        let info = comp_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?;
        let len = size(&info);
        let (head, tail) = rest.split_at_checked(len).ok_or(CryptoError::Malformed(field))?;
        out.push(head);
        rest = tail;
    }
    if rest.is_empty() {
        Ok(out)
    } else {
        Err(CryptoError::Malformed(field))
    }
}

/// Makes a key pair under `suite`, drawing the randomness component by component.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported` (a suite that is only reserved here), `Rng`.
pub fn kem_keygen(suite: SuiteId, rng: &mut dyn Rng) -> Result<(KemPublic, KemSecret), CryptoError> {
    let s = sealing_suite(suite)?;
    let mut bundle = Vec::new();
    let mut seeds = Zeroizing::new(Vec::new());
    for component in s.kem {
        let (public, seed) = comp_keygen(component.alg, rng)?;
        bundle.extend_from_slice(&public);
        seeds.extend_from_slice(&seed);
    }
    Ok((KemPublic { suite, bytes: bundle }, KemSecret { suite, seeds }))
}

// ---- component operations -------------------------------------------------------------------

pub(crate) fn comp_keygen(alg: AlgId, rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
    match alg {
        X25519 => {
            let mut secret = Zeroizing::new([0u8; 32]);
            rng.fill(&mut *secret)?;
            let public = XPublic::from(&XSecret::from(*secret)).to_bytes().to_vec();
            Ok((public, Zeroizing::new(secret.to_vec())))
        }
        P384_ECDH => {
            let key = p384_random_key(rng)?;
            let secret = Zeroizing::new(p384_secret_bytes(&key));
            Ok((p384_public_bytes(&key)?, secret))
        }
        ML_KEM_768 | ML_KEM_1024 => {
            let mut seed = Zeroizing::new(vec![0u8; 64]);
            rng.fill(&mut seed)?;
            let public = comp_public(alg, &seed)?;
            Ok((public, seed))
        }
        other => crate::frodo::keygen(other, rng),
    }
}

pub(crate) fn comp_public(alg: AlgId, secret: &[u8]) -> Result<Vec<u8>, CryptoError> {
    match alg {
        X25519 => {
            let array: [u8; 32] = secret.try_into().map_err(|_| CryptoError::BadKey("x25519-secret-length"))?;
            Ok(XPublic::from(&XSecret::from(array)).to_bytes().to_vec())
        }
        P384_ECDH => {
            let key = p384::SecretKey::from_slice(secret).map_err(|_| CryptoError::BadKey("p384-secret"))?;
            p384_public_bytes(&key)
        }
        ML_KEM_768 => {
            let seed = ml_kem::Seed::try_from(secret).map_err(|_| CryptoError::BadKey("mlkem-seed-length"))?;
            let dk = ml_kem::DecapsulationKey768::from_seed(seed);
            Ok(dk.encapsulation_key().to_bytes().as_slice().to_vec())
        }
        ML_KEM_1024 => {
            let seed = ml_kem::Seed::try_from(secret).map_err(|_| CryptoError::BadKey("mlkem-seed-length"))?;
            let dk = ml_kem::DecapsulationKey1024::from_seed(seed);
            Ok(dk.encapsulation_key().to_bytes().as_slice().to_vec())
        }
        other => crate::frodo::public(other, secret),
    }
}

/// Checks one component's public key.
pub(crate) fn check_public(alg: AlgId, public: &[u8]) -> Result<(), CryptoError> {
    match alg {
        X25519 => {
            if public.len() == 32 {
                Ok(())
            } else {
                Err(CryptoError::BadKey("x25519-public-length"))
            }
        }
        P384_ECDH => p384::PublicKey::from_sec1_bytes(public).map(|_| ()).map_err(|_| CryptoError::BadKey("p384-public")),
        ML_KEM_768 => {
            let key = ml_kem::Key::<ml_kem::EncapsulationKey768>::try_from(public).map_err(|_| CryptoError::BadKey("mlkem-public-length"))?;
            ml_kem::EncapsulationKey768::new(&key).map(|_| ()).map_err(|_| CryptoError::BadKey("mlkem-public"))
        }
        ML_KEM_1024 => {
            let key = ml_kem::Key::<ml_kem::EncapsulationKey1024>::try_from(public).map_err(|_| CryptoError::BadKey("mlkem-public-length"))?;
            ml_kem::EncapsulationKey1024::new(&key).map(|_| ()).map_err(|_| CryptoError::BadKey("mlkem-public"))
        }
        other => crate::frodo::check_public(other, public),
    }
}

/// Encapsulates to `public`. Returns the ciphertext (for a classical component the ephemeral
/// public key) and the shared secret.
pub(crate) fn comp_encaps(alg: AlgId, public: &[u8], rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
    match alg {
        X25519 => {
            let their: [u8; 32] = public.try_into().map_err(|_| CryptoError::BadKey("x25519-public-length"))?;
            let mut secret = Zeroizing::new([0u8; 32]);
            rng.fill(&mut *secret)?;
            let eph = XSecret::from(*secret);
            let epk = XPublic::from(&eph).to_bytes().to_vec();
            let shared = eph.diffie_hellman(&XPublic::from(their));
            if !shared.was_contributory() {
                return Err(CryptoError::BadKey("x25519-non-contributory"));
            }
            Ok((epk, Zeroizing::new(shared.as_bytes().to_vec())))
        }
        P384_ECDH => {
            let their = p384::PublicKey::from_sec1_bytes(public).map_err(|_| CryptoError::BadKey("p384-public"))?;
            let eph = p384_random_key(rng)?;
            let epk = p384_public_bytes(&eph)?;
            let shared = eph.diffie_hellman(&their);
            let raw: &[u8] = shared.raw_secret_bytes().as_ref();
            Ok((epk, Zeroizing::new(raw.to_vec())))
        }
        ML_KEM_768 => {
            let key = ml_kem::Key::<ml_kem::EncapsulationKey768>::try_from(public).map_err(|_| CryptoError::BadKey("mlkem-public-length"))?;
            let ek = ml_kem::EncapsulationKey768::new(&key).map_err(|_| CryptoError::BadKey("mlkem-public"))?;
            let mut m = Zeroizing::new([0u8; 32]);
            rng.fill(&mut *m)?;
            let m_array = ml_kem::B32::from(*m);
            let (ct, ss) = ek.encapsulate_deterministic(&m_array);
            Ok((ct.as_slice().to_vec(), Zeroizing::new(ss.as_slice().to_vec())))
        }
        ML_KEM_1024 => {
            let key = ml_kem::Key::<ml_kem::EncapsulationKey1024>::try_from(public).map_err(|_| CryptoError::BadKey("mlkem-public-length"))?;
            let ek = ml_kem::EncapsulationKey1024::new(&key).map_err(|_| CryptoError::BadKey("mlkem-public"))?;
            let mut m = Zeroizing::new([0u8; 32]);
            rng.fill(&mut *m)?;
            let m_array = ml_kem::B32::from(*m);
            let (ct, ss) = ek.encapsulate_deterministic(&m_array);
            Ok((ct.as_slice().to_vec(), Zeroizing::new(ss.as_slice().to_vec())))
        }
        other => crate::frodo::encaps(other, public, rng),
    }
}

/// Decapsulates `ct` with `secret`.
pub(crate) fn comp_decaps(alg: AlgId, secret: &[u8], ct: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    match alg {
        X25519 => {
            let array: [u8; 32] = secret.try_into().map_err(|_| CryptoError::BadKey("x25519-secret-length"))?;
            let their: [u8; 32] = ct.try_into().map_err(|_| CryptoError::Malformed("x25519-ephemeral-length"))?;
            let shared = XSecret::from(array).diffie_hellman(&XPublic::from(their));
            if !shared.was_contributory() {
                return Err(CryptoError::BadKey("x25519-non-contributory"));
            }
            Ok(Zeroizing::new(shared.as_bytes().to_vec()))
        }
        P384_ECDH => {
            let key = p384::SecretKey::from_slice(secret).map_err(|_| CryptoError::BadKey("p384-secret"))?;
            let their = p384::PublicKey::from_sec1_bytes(ct).map_err(|_| CryptoError::Malformed("p384-ephemeral"))?;
            let shared = key.diffie_hellman(&their);
            let raw: &[u8] = shared.raw_secret_bytes().as_ref();
            Ok(Zeroizing::new(raw.to_vec()))
        }
        ML_KEM_768 => {
            let seed = ml_kem::Seed::try_from(secret).map_err(|_| CryptoError::BadKey("mlkem-seed-length"))?;
            let dk = ml_kem::DecapsulationKey768::from_seed(seed);
            let ct = ml_kem::ml_kem_768::Ciphertext::try_from(ct).map_err(|_| CryptoError::Malformed("mlkem-ciphertext-length"))?;
            Ok(Zeroizing::new(dk.decapsulate(&ct).as_slice().to_vec()))
        }
        ML_KEM_1024 => {
            let seed = ml_kem::Seed::try_from(secret).map_err(|_| CryptoError::BadKey("mlkem-seed-length"))?;
            let dk = ml_kem::DecapsulationKey1024::from_seed(seed);
            let ct = ml_kem::ml_kem_1024::Ciphertext::try_from(ct).map_err(|_| CryptoError::Malformed("mlkem-ciphertext-length"))?;
            Ok(Zeroizing::new(dk.decapsulate(&ct).as_slice().to_vec()))
        }
        other => crate::frodo::decaps(other, secret, ct),
    }
}

// ---- P-384 helpers --------------------------------------------------------------------------

/// A random P-384 scalar: 48 bytes from the source, redrawn (at most 64 times) in the rare case
/// they are not a valid non-zero scalar below the group order.
fn p384_random_key(rng: &mut dyn Rng) -> Result<p384::SecretKey, CryptoError> {
    for _ in 0..64 {
        let mut bytes = Zeroizing::new([0u8; 48]);
        rng.fill(&mut *bytes)?;
        if let Ok(key) = p384::SecretKey::from_slice(&*bytes) {
            return Ok(key);
        }
    }
    Err(CryptoError::Rng)
}

fn p384_secret_bytes(key: &p384::SecretKey) -> Vec<u8> {
    let bytes = key.to_bytes();
    let slice: &[u8] = bytes.as_ref();
    slice.to_vec()
}

fn p384_public_bytes(key: &p384::SecretKey) -> Result<Vec<u8>, CryptoError> {
    let public = key.public_key().to_sec1_bytes();
    if public.len() == 97 && public.first() == Some(&4) {
        Ok(public.to_vec())
    } else {
        Err(CryptoError::BadKey("p384-public-encoding"))
    }
}

/// The SHA-384 of a component's public key (bound into the sealing key).
pub(crate) fn public_digest(public: &[u8]) -> [u8; 48] {
    sha384(public)
}

/// Wipes a temporary buffer.
pub(crate) fn wipe(buffer: &mut [u8]) {
    buffer.zeroize();
}

#[cfg(test)]
#[path = "kem_test.rs"]
mod kem_test;
