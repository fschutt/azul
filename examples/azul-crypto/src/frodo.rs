//! FrodoKEM-1344-SHAKE (alg 20): the third KEM of the root suite (4). A plain-LWE KEM from another
//! family than ML-KEM, so a break of module lattices alone does not open a root envelope.
//!
//! Backend: `frodo-kem` 0.1 of the RustCrypto/KEMs repository (pure Rust, tested against the
//! FrodoKEM team's known-answer vectors, never audited). It is the standardised FrodoKEM with a
//! salt (ISO/IEC 18033-2 Amd 2), the variant with SHAKE as the matrix generator.
//!
//! A secret is a 64-byte seed, as for ML-KEM. The key pair comes from a SHAKE256 stream of the seed
//! (label, length, seed), so the secret stays small and rebuilds the key. Decapsulation therefore
//! rebuilds the key first. That takes tens of milliseconds in a release build; a root envelope is
//! opened rarely. Encapsulation draws 64 bytes from the caller's source and stretches them the same
//! way, so a fixed stream gives a fixed ciphertext.

use frodo_kem::{Algorithm, Ciphertext, DecryptionKey, EncryptionKey};
use rand_core::{TryCryptoRng, TryRng};
use sha3::digest::{ExtendableOutput, Update, XofReader};
use sha3::{Shake256, Shake256Reader};
use zeroize::{Zeroize, Zeroizing};

use crate::error::CryptoError;
use crate::ids::{AlgId, FRODO_KEM_1344_SHAKE};
use crate::kem::{CompInfo, Role};
use crate::rng::Rng;

const ALG: Algorithm = Algorithm::FrodoKem1344Shake;
/// The seed of a secret, and the bytes an encapsulation draws.
const SEED_LEN: usize = 64;
const KEYGEN_LABEL: &[u8] = b"azul-crypto frodokem-1344-shake key v1";
const ENCAPS_LABEL: &[u8] = b"azul-crypto frodokem-1344-shake encaps v1";

/// A deterministic byte stream: SHAKE256 over a label, the seed's length and the seed.
struct Stream(Shake256Reader);

impl Stream {
    fn new(label: &[u8], seed: &[u8]) -> Stream {
        let mut xof = Shake256::default();
        xof.update(label);
        xof.update(&(seed.len() as u64).to_be_bytes());
        xof.update(seed);
        Stream(xof.finalize_xof())
    }
}

impl TryRng for Stream {
    type Error = core::convert::Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let mut bytes = [0u8; 4];
        self.0.read(&mut bytes);
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut bytes = [0u8; 8];
        self.0.read(&mut bytes);
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        self.0.read(dst);
        Ok(())
    }
}

impl TryCryptoRng for Stream {}

fn check(alg: AlgId) -> Result<(), CryptoError> {
    if alg == FRODO_KEM_1344_SHAKE {
        Ok(())
    } else {
        Err(CryptoError::UnknownAlg(alg.0))
    }
}

/// The key pair of a seed.
fn pair(seed: &[u8]) -> Result<(EncryptionKey, DecryptionKey), CryptoError> {
    if seed.len() != SEED_LEN {
        return Err(CryptoError::BadKey("frodo-seed-length"));
    }
    let mut stream = Stream::new(KEYGEN_LABEL, seed);
    Ok(ALG.generate_keypair(&mut stream))
}

pub(crate) fn comp_info(alg: AlgId) -> Option<CompInfo> {
    if alg != FRODO_KEM_1344_SHAKE {
        return None;
    }
    let p = ALG.params();
    Some(CompInfo { role: Role::Third, public_len: p.encryption_key_length, ct_len: p.ciphertext_length, secret_len: SEED_LEN, ss_len: p.shared_secret_length })
}

pub(crate) fn keygen(alg: AlgId, rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
    check(alg)?;
    let mut seed = Zeroizing::new(vec![0u8; SEED_LEN]);
    rng.fill(&mut seed)?;
    let (ek, _dk) = pair(&seed)?;
    Ok((ek.value().to_vec(), seed))
}

pub(crate) fn public(alg: AlgId, secret: &[u8]) -> Result<Vec<u8>, CryptoError> {
    check(alg)?;
    let (ek, _dk) = pair(secret)?;
    Ok(ek.value().to_vec())
}

pub(crate) fn check_public(alg: AlgId, public: &[u8]) -> Result<(), CryptoError> {
    check(alg)?;
    if public.len() != ALG.params().encryption_key_length {
        return Err(CryptoError::BadKey("frodo-public-length"));
    }
    EncryptionKey::from_bytes(ALG, public).map(|_| ()).map_err(|_| CryptoError::BadKey("frodo-public"))
}

pub(crate) fn encaps(alg: AlgId, public: &[u8], rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
    check(alg)?;
    check_public(alg, public)?;
    let ek = EncryptionKey::from_bytes(ALG, public).map_err(|_| CryptoError::BadKey("frodo-public"))?;
    let mut seed = Zeroizing::new(vec![0u8; SEED_LEN]);
    rng.fill(&mut seed)?;
    let mut stream = Stream::new(ENCAPS_LABEL, &seed);
    let (ct, ss) = ek.encapsulate_with_rng(&mut stream).map_err(|_| CryptoError::BadKey("frodo-encaps"))?;
    Ok((ct.value().to_vec(), Zeroizing::new(ss.value().to_vec())))
}

pub(crate) fn decaps(alg: AlgId, secret: &[u8], ct: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    check(alg)?;
    let (_ek, dk) = pair(secret)?;
    if ct.len() != ALG.params().ciphertext_length {
        return Err(CryptoError::Malformed("frodo-ciphertext-length"));
    }
    let ct = Ciphertext::from_bytes(ALG, ct).map_err(|_| CryptoError::Malformed("frodo-ciphertext"))?;
    let (ss, mut message) = ALG.decapsulate(&dk, &ct).map_err(|_| CryptoError::Malformed("frodo-decaps"))?;
    message.zeroize();
    Ok(Zeroizing::new(ss.value().to_vec()))
}

/// The shared secret of a KAT secret key (the full 43,088 bytes of the reference, not a seed):
/// the known-answer test calls this.
#[cfg(test)]
pub(crate) fn decaps_reference_key(secret_key: &[u8], ct: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let dk = DecryptionKey::from_bytes(ALG, secret_key).map_err(|_| CryptoError::BadKey("frodo-secret"))?;
    let ct = Ciphertext::from_bytes(ALG, ct).map_err(|_| CryptoError::Malformed("frodo-ciphertext"))?;
    let (ss, _message) = ALG.decapsulate(&dk, &ct).map_err(|_| CryptoError::Malformed("frodo-decaps"))?;
    Ok(ss.value().to_vec())
}

/// The public key a KAT secret key carries.
#[cfg(test)]
pub(crate) fn public_of_reference_key(secret_key: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let dk = DecryptionKey::from_bytes(ALG, secret_key).map_err(|_| CryptoError::BadKey("frodo-secret"))?;
    Ok(EncryptionKey::from(&dk).value().to_vec())
}

#[cfg(test)]
#[path = "frodo_test.rs"]
mod frodo_test;
