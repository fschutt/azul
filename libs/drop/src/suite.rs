//! The suite table, and the ONE file of this crate that calls the crypto crate. No primitive crate
//! is named anywhere in `azlin-drop`: `azlin-crypto` does the sealing, the hashes and the random
//! source. Every other file and every caller names a role (`seal`, `open`) and a suite id.
//!
//! Suite 5, `hybrid-x25519-mlkem1024` (`azul_crypto::registry::SUITE_DROP`): X25519 and ML-KEM-1024
//! together, a key from HKDF-SHA-512 over both shared secrets and every public value they were
//! made over, XChaCha20-Poly1305. A break of one half does not give the key. A suite is never
//! changed once it was written: a new suite is a new id. The bytes of a sealed file are the ones
//! this crate wrote before it moved to `azlin-crypto`: `vectors/suite5.kat` pins them.
//!
//! ```text
//! bundle    = X25519 public key (32) || ML-KEM-1024 encapsulation key (1568)           1600 bytes
//! secret    = X25519 secret key (32) || ML-KEM seed d || z (64)                          96 bytes
//! payload   = epk (32) || kem_ct (1568) || nonce (24) || ct_len u32 BE || ct (tag included)
//! key       = HKDF-SHA-512(salt "azlin-drop/1 salt",
//!                          ikm  ss_mlkem || ss_x25519 || epk || kem_ct || rcpt_x25519 || SHA-384(rcpt_ek),
//!                          info "azlin-drop/1 suite=5 aead-key")                        32 bytes
//! aad       = header (24) || epk || kem_ct || u32 BE len(ctx) || ctx
//! draws     = 32 (the ephemeral X25519 secret), 32 (the ML-KEM message), 24 (the nonce), in this order
//! ```

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    error::{CryptoError, RngError},
    hash::{hash, HashAlg, Hasher},
    ids::{KeyId, SuiteId},
    kem::{KemPublic, KemSecret},
    policy::Policy,
    registry::SUITE_DROP,
    rng::Rng,
    seal as crypto_seal,
};
use zeroize::Zeroizing;

use crate::{
    entropy::{Entropy, EntropyError},
    error::DropError,
};

/// The suite of this crate: X25519 and ML-KEM-1024, HKDF-SHA-512, XChaCha20-Poly1305.
pub const SUITE_HYBRID_1024: u16 = SUITE_DROP.0;

/// How good a suite is, and what it may be used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The suite a new drop is written under.
    Recommended,
    /// Opened, never written.
    OpenOnly,
}

/// One row of the table.
#[derive(Clone, Copy, Debug)]
pub struct Suite {
    pub id: u16,
    pub name: &'static str,
    /// Higher is stronger (the audit's order).
    pub strength: u8,
    pub status: Status,
    /// Bytes of a public bundle of this suite.
    pub public_len: usize,
}

/// The suites this crate knows. Ids 1 to 4 are the audit's and are not built here.
pub static SUITES: [Suite; 1] = [Suite {
    id: SUITE_HYBRID_1024,
    name: "hybrid-x25519-mlkem1024",
    strength: 3,
    status: Status::Recommended,
    public_len: BUNDLE_LEN,
}];

/// The row of `id`.
///
/// # Errors
///
/// [`DropError::UnknownSuite`].
pub fn suite(id: u16) -> Result<&'static Suite, DropError> {
    SUITES
        .iter()
        .find(|s| s.id == id)
        .ok_or(DropError::UnknownSuite(id))
}

/// Bytes of the X25519 half of a key.
pub const X25519_LEN: usize = 32;
/// Bytes of an ML-KEM-1024 encapsulation key.
pub const MLKEM_EK_LEN: usize = 1568;
/// Bytes of an ML-KEM-1024 ciphertext.
pub const MLKEM_CT_LEN: usize = 1568;
/// Bytes of a public bundle.
pub const BUNDLE_LEN: usize = X25519_LEN + MLKEM_EK_LEN;
/// Bytes of the ML-KEM seed `d || z`.
pub const SEED_LEN: usize = 64;
/// Bytes of the secret key.
pub const SECRET_LEN: usize = X25519_LEN + SEED_LEN;
/// Bytes of the XChaCha20 nonce.
pub const NONCE_LEN: usize = 24;
/// Bytes of the Poly1305 tag.
pub const TAG_LEN: usize = 16;
/// Bytes between the header and the ciphertext: epk, kem_ct, nonce, the length.
pub const PAYLOAD_FIXED: usize = X25519_LEN + MLKEM_CT_LEN + NONCE_LEN + 4;

/// The random source of this crate as the one of `azlin-crypto`.
struct EntropyRng<'a>(&'a mut dyn Entropy);

impl Rng for EntropyRng<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.0.fill(out).map_err(|EntropyError| RngError)
    }
}

/// What an error of the crypto crate is in the words of this crate.
fn drop_error(error: CryptoError) -> DropError {
    match error {
        CryptoError::UnknownSuite(id) => DropError::UnknownSuite(id),
        CryptoError::Unsupported { suite, .. } => DropError::UnknownSuite(suite.0),
        CryptoError::Refused(diagnostic) => {
            DropError::Refused(diagnostic.offered.first().map_or(0, |s| s.0))
        }
        CryptoError::AuthFailed => DropError::Auth,
        CryptoError::WrongKey => DropError::WrongKey,
        CryptoError::Malformed(_) => DropError::Truncated,
        CryptoError::TooLarge { max, .. } => DropError::TooLarge { max },
        CryptoError::Rng => DropError::Entropy,
        CryptoError::BadKey(what) => {
            if what.contains("non-contributory") {
                DropError::NonContributory
            } else if what == "mlkem-encaps" {
                DropError::Kem
            } else if what.contains("secret") || what.contains("seed") {
                DropError::BadSecretKey
            } else {
                DropError::BadPublicKey
            }
        }
        CryptoError::UnknownAlg(_) | CryptoError::CostOutOfRange { .. } => DropError::Kdf,
    }
}

/// SHA-256 of `bytes`.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(hash(HashAlg::Sha256, bytes).bytes.get(..32).unwrap_or(&[0u8; 32]));
    out
}

/// SHA-384 of `bytes`.
#[must_use]
pub fn sha384(bytes: &[u8]) -> [u8; 48] {
    azul_crypto::hash::sha384(bytes)
}

/// A streaming SHA-256, for a file that is read in pieces.
pub struct Sha256Stream(Hasher);

impl Default for Sha256Stream {
    fn default() -> Self {
        Sha256Stream::new()
    }
}

impl Sha256Stream {
    #[must_use]
    pub fn new() -> Sha256Stream {
        Sha256Stream(Hasher::new(HashAlg::Sha256))
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    #[must_use]
    pub fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out.copy_from_slice(self.0.finalize().bytes.get(..32).unwrap_or(&[0u8; 32]));
        out
    }
}

/// The key id of a public bundle under `suite`: the first 16 bytes of SHA-384 over the suite id
/// (two bytes, big endian) and the bundle.
#[must_use]
pub fn key_id(suite: u16, bundle: &[u8]) -> [u8; 16] {
    KeyId::of_bundle(SuiteId(suite), bundle).0
}

/// Whether `bundle` is a valid public bundle of suite 5 (length, canonical ML-KEM key).
///
/// # Errors
///
/// [`DropError::BadPublicKey`].
pub fn check_bundle(bundle: &[u8]) -> Result<(), DropError> {
    if bundle.len() != BUNDLE_LEN {
        return Err(DropError::BadPublicKey);
    }
    KemPublic {
        suite: SUITE_DROP,
        bytes: bundle.to_vec(),
    }
    .validate()
    .map_err(|_| DropError::BadPublicKey)
}

/// A new key pair: the secret bytes and the public bundle.
///
/// # Errors
///
/// [`DropError::Entropy`].
pub fn keygen(ent: &mut dyn Entropy) -> Result<(Zeroizing<Vec<u8>>, Vec<u8>), DropError> {
    let mut secret = Zeroizing::new(vec![0u8; SECRET_LEN]);
    ent.fill(&mut secret).map_err(|_| DropError::Entropy)?;
    let bundle = public_of(&secret)?;
    Ok((secret, bundle))
}

/// The public bundle of a secret.
///
/// # Errors
///
/// [`DropError::BadSecretKey`].
pub fn public_of(secret: &[u8]) -> Result<Vec<u8>, DropError> {
    if secret.len() != SECRET_LEN {
        return Err(DropError::BadSecretKey);
    }
    let secret = KemSecret::from_bytes(SUITE_DROP, secret).map_err(|_| DropError::BadSecretKey)?;
    secret
        .public()
        .map(|public| public.bytes)
        .map_err(|_| DropError::BadSecretKey)
}

/// The policy this crate seals and opens under: the strongest, with no clock. Suite 5 has no
/// date and no peer rule, so the clock (`now` 0, "unknown") changes nothing.
fn policy() -> Policy {
    Policy::strongest()
}

/// The whole sealed file (the header and the payload) of `plaintext` sealed to `bundle`, bound to
/// `ctx`.
///
/// # Errors
///
/// [`DropError::BadPublicKey`], [`DropError::NonContributory`], [`DropError::Entropy`],
/// [`DropError::Kem`], [`DropError::Kdf`], [`DropError::Auth`] (the cipher refused),
/// [`DropError::TooLarge`].
pub fn seal(
    bundle: &[u8],
    ctx: &[u8],
    plaintext: &[u8],
    ent: &mut dyn Entropy,
) -> Result<Vec<u8>, DropError> {
    check_bundle(bundle)?;
    let to = KemPublic {
        suite: SUITE_DROP,
        bytes: bundle.to_vec(),
    };
    crypto_seal::seal_to(&policy(), &to, ctx, plaintext, &mut EntropyRng(ent)).map_err(drop_error)
}

/// The plaintext of the whole sealed file `sealed` for the secret `secret`.
///
/// # Errors
///
/// [`DropError::BadSecretKey`], [`DropError::Truncated`], [`DropError::WrongKey`],
/// [`DropError::NonContributory`], [`DropError::Kem`], [`DropError::Kdf`], [`DropError::Auth`].
pub fn open(
    secret: &[u8],
    ctx: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, DropError> {
    if secret.len() != SECRET_LEN {
        return Err(DropError::BadSecretKey);
    }
    let secret = KemSecret::from_bytes(SUITE_DROP, secret).map_err(|_| DropError::BadSecretKey)?;
    crypto_seal::open(&policy(), &secret, ctx, sealed).map_err(drop_error)
}

/// Bytes of the key a key file is sealed under.
pub const WRAP_KEY_LEN: usize = 32;

/// `plaintext` sealed under `key` (XChaCha20-Poly1305): the nonce, drawn from `ent`, and the sealed
/// bytes with their tag. The key file of [`crate::keyfile`] is the one caller.
///
/// # Errors
///
/// [`DropError::Entropy`], [`DropError::Auth`] (the cipher refused).
pub fn wrap(
    key: &[u8; WRAP_KEY_LEN],
    aad: &[u8],
    plaintext: &[u8],
    ent: &mut dyn Entropy,
) -> Result<([u8; NONCE_LEN], Vec<u8>), DropError> {
    let mut nonce = [0u8; NONCE_LEN];
    ent.fill(&mut nonce).map_err(|_| DropError::Entropy)?;
    let sealed = aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, key, &nonce, aad, plaintext)
        .map_err(|_| DropError::Auth)?;
    Ok((nonce, sealed))
}

/// What [`wrap`] sealed.
///
/// # Errors
///
/// [`DropError::Truncated`] for a nonce of the wrong length, [`DropError::Auth`] for another key,
/// other associated data or a changed byte.
pub fn unwrap(
    key: &[u8; WRAP_KEY_LEN],
    nonce: &[u8],
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, DropError> {
    if nonce.len() != NONCE_LEN {
        return Err(DropError::Truncated);
    }
    aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, key, nonce, aad, sealed)
        .map_err(|_| DropError::Auth)
}

/// One chunk of a stream ([`crate::stream`]) sealed under the stream's key with the nonce the
/// stream counts (XChaCha20-Poly1305, the role `aead`). The caller never repeats a nonce under a key.
///
/// # Errors
///
/// [`DropError::Auth`] (the cipher refused).
pub fn chunk_seal(
    key: &[u8; WRAP_KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, DropError> {
    aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, key, nonce, aad, plaintext)
        .map_err(|_| DropError::Auth)
}

/// What [`chunk_seal`] sealed.
///
/// # Errors
///
/// [`DropError::Auth`] for another key, another nonce, other associated data or a changed byte.
pub fn chunk_open(
    key: &[u8; WRAP_KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, DropError> {
    aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, key, nonce, aad, sealed)
        .map_err(|_| DropError::Auth)
}
