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

use x25519_dalek::{PublicKey as XPublic, StaticSecret as XSecret};
use zeroize::Zeroizing;

use crate::error::{CryptoError, RngError};
use crate::hash::sha384;
use crate::ids::{AlgId, KeyId, SuiteId, ML_KEM_1024, ML_KEM_768, P384_ECDH, X25519};
use crate::kdf::{kdf, Context};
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

/// The bytes of a secret under `suite` (the components' seeds). The sizes come from the component
/// table, so a caller that stores a secret never writes the number down.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported`.
pub fn kem_secret_len(suite: SuiteId) -> Result<usize, CryptoError> {
    component_total(suite, |info| info.secret_len)
}

/// The bytes of a public bundle under `suite`.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported`.
pub fn kem_public_len(suite: SuiteId) -> Result<usize, CryptoError> {
    component_total(suite, |info| info.public_len)
}

fn component_total(suite: SuiteId, size: impl Fn(&CompInfo) -> usize) -> Result<usize, CryptoError> {
    let s = sealing_suite(suite)?;
    let mut total = 0usize;
    for component in s.kem {
        let info = comp_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?;
        total += size(&info);
    }
    Ok(total)
}

/// The KDF context of the stream that [`kem_keygen_from_seed`] draws its randomness from.
const SEED_STREAM_CONTEXT: Context = Context("azul-crypto 2026-12-09 kem key pair from a 32-byte seed");

/// The bytes a seed gives, in the order the key generation asks for them: block `n` of the stream
/// is the KDF of the seed and `n`, so two asks never share bytes.
struct SeedStream<'a> {
    seed: &'a [u8; 32],
    block: u32,
}

impl Rng for SeedStream<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        let index = self.block.to_be_bytes();
        self.block = self.block.checked_add(1).ok_or(RngError)?;
        kdf(&SEED_STREAM_CONTEXT, &[self.seed, &index], out).map_err(|_| RngError)
    }
}

/// Makes the key pair that a 32-byte seed names under `suite`: the same seed gives the same pair
/// on every machine. For a key that has to be written down short, a join code. A seed is a
/// secret of 256 bits; keep it as secret as the key. A key kept in a keyring is made with
/// [`kem_keygen`] and the operating system's random source instead.
///
/// # Errors
///
/// As [`kem_keygen`].
pub fn kem_keygen_from_seed(suite: SuiteId, seed: &[u8; 32]) -> Result<(KemPublic, KemSecret), CryptoError> {
    kem_keygen(suite, &mut SeedStream { seed, block: 0 })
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
        ML_KEM_768 => k768::public_of_seed(secret),
        ML_KEM_1024 => k1024::public_of_seed(secret),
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
        ML_KEM_768 => k768::check_public(public),
        ML_KEM_1024 => k1024::check_public(public),
        other => crate::frodo::check_public(other, public),
    }
}

/// The shared secret must have the length its component says; a backend that returns another one
/// is refused here and never reaches the combiner.
fn checked_secret(alg: AlgId, secret: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let info = comp_info(alg).ok_or(CryptoError::UnknownAlg(alg.0))?;
    if secret.len() == info.ss_len {
        Ok(secret)
    } else {
        Err(CryptoError::Malformed("kem-shared-secret-length"))
    }
}

/// Encapsulates to `public`. Returns the ciphertext (for a classical component the ephemeral
/// public key) and the shared secret.
pub(crate) fn comp_encaps(alg: AlgId, public: &[u8], rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
    let (ct, secret) = encaps_inner(alg, public, rng)?;
    Ok((ct, checked_secret(alg, secret)?))
}

/// Decapsulates `ct` with `secret`.
pub(crate) fn comp_decaps(alg: AlgId, secret: &[u8], ct: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    checked_secret(alg, decaps_inner(alg, secret, ct)?)
}

fn encaps_inner(alg: AlgId, public: &[u8], rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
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
            let mut m = Zeroizing::new([0u8; 32]);
            rng.fill(&mut *m)?;
            let (ct, ss) = k768::encaps(public, &m)?;
            Ok((ct, Zeroizing::new(ss)))
        }
        ML_KEM_1024 => {
            let mut m = Zeroizing::new([0u8; 32]);
            rng.fill(&mut *m)?;
            let (ct, ss) = k1024::encaps(public, &m)?;
            Ok((ct, Zeroizing::new(ss)))
        }
        other => crate::frodo::encaps(other, public, rng),
    }
}

fn decaps_inner(alg: AlgId, secret: &[u8], ct: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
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
        ML_KEM_768 => Ok(Zeroizing::new(k768::decaps(secret, ct)?)),
        ML_KEM_1024 => Ok(Zeroizing::new(k1024::decaps(secret, ct)?)),
        other => crate::frodo::decaps(other, secret, ct),
    }
}

// ---- ML-KEM ---------------------------------------------------------------------------------

/// The ML-KEM calls of one parameter set, on the `ml-kem` 0.2 line. The line is the one `azlin-keys`
/// builds on: a workspace holds one `kem` crate, and 0.2.3 pins `kem =0.3.0-pre.0`. Moving both to
/// 0.3 changes only this macro. A seed is the 64 bytes `d || z` of FIPS 203. Encapsulation takes
/// its 32 message bytes from the caller's source, so a fixed stream gives a fixed ciphertext.
macro_rules! mlkem_module {
    ($name:ident, $kem:ty) => {
        mod $name {
            use ml_kem::kem::Decapsulate;
            use ml_kem::{EncapsulateDeterministic, EncodedSizeUser, KemCore, B32};
            use zeroize::Zeroize;

            use crate::error::CryptoError;

            type Ek = <$kem as KemCore>::EncapsulationKey;

            fn halves(seed: &[u8]) -> Result<(B32, B32), CryptoError> {
                let bad = || CryptoError::BadKey("mlkem-seed-length");
                let (d, rest) = seed.split_first_chunk::<32>().ok_or_else(bad)?;
                let (z, rest) = rest.split_first_chunk::<32>().ok_or_else(bad)?;
                if !rest.is_empty() {
                    return Err(bad());
                }
                Ok((B32::from(*d), B32::from(*z)))
            }

            /// The public key of a seed.
            pub(super) fn public_of_seed(seed: &[u8]) -> Result<Vec<u8>, CryptoError> {
                let (mut d, mut z) = halves(seed)?;
                let (_dk, ek) = <$kem as KemCore>::generate_deterministic(&d, &z);
                d.as_mut_slice().zeroize();
                z.as_mut_slice().zeroize();
                Ok(ek.as_bytes().as_slice().to_vec())
            }

            /// The key of these bytes when they are exactly its canonical encoding (FIPS 203
            /// section 7.2: the type check and the modulus check).
            fn parse_public(public: &[u8]) -> Result<Ek, CryptoError> {
                let encoded = <&ml_kem::Encoded<Ek>>::try_from(public).map_err(|_| CryptoError::BadKey("mlkem-public-length"))?;
                let key = Ek::from_bytes(encoded);
                if key.as_bytes().as_slice() == public {
                    Ok(key)
                } else {
                    Err(CryptoError::BadKey("mlkem-public"))
                }
            }

            pub(super) fn check_public(public: &[u8]) -> Result<(), CryptoError> {
                parse_public(public).map(|_| ())
            }

            /// The ciphertext and the shared secret of encapsulating the message `m` to `public`.
            pub(super) fn encaps(public: &[u8], m: &[u8; 32]) -> Result<(Vec<u8>, Vec<u8>), CryptoError> {
                let key = parse_public(public)?;
                let mut message = B32::from(*m);
                let outcome = key.encapsulate_deterministic(&message);
                message.as_mut_slice().zeroize();
                let (ct, mut shared) = outcome.map_err(|_| CryptoError::BadKey("mlkem-encaps"))?;
                let out = (ct.as_slice().to_vec(), shared.as_slice().to_vec());
                shared.as_mut_slice().zeroize();
                Ok(out)
            }

            /// The shared secret of `ct` under the key of `seed`. ML-KEM rejects implicitly: a
            /// damaged ciphertext of the right length gives a pseudorandom secret.
            pub(super) fn decaps(seed: &[u8], ct: &[u8]) -> Result<Vec<u8>, CryptoError> {
                let (mut d, mut z) = halves(seed)?;
                let (dk, _ek) = <$kem as KemCore>::generate_deterministic(&d, &z);
                d.as_mut_slice().zeroize();
                z.as_mut_slice().zeroize();
                let ct = <&ml_kem::Ciphertext<$kem>>::try_from(ct).map_err(|_| CryptoError::Malformed("mlkem-ciphertext-length"))?;
                let mut shared = dk.decapsulate(ct).map_err(|_| CryptoError::Malformed("mlkem-decaps"))?;
                let out = shared.as_slice().to_vec();
                shared.as_mut_slice().zeroize();
                Ok(out)
            }
        }
    };
}

mlkem_module!(k768, ml_kem::MlKem768);
mlkem_module!(k1024, ml_kem::MlKem1024);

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

#[cfg(test)]
#[path = "kem_test.rs"]
mod kem_test;

#[cfg(test)]
#[path = "kem_seed_test.rs"]
mod kem_seed_test;
