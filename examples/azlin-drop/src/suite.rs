//! The suite table, and the ONE file of this crate that names a primitive crate. Every other file
//! and every caller names a role (`seal`, `open`) and a suite id.
//!
//! Suite 5, `hybrid-x25519-mlkem1024`: X25519 and ML-KEM-1024 together, a key from HKDF-SHA-512
//! over both shared secrets and every public value they were made over, XChaCha20-Poly1305. A
//! break of one half does not give the key. The audit's suite 3 (P-384 instead of X25519) is not
//! built here: the numbers 1 to 4 are the audit's, and 5 is this lane's until `azul-crypto`
//! adopts it. A suite is never changed once it was written: a new suite is a new id.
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

use chacha20poly1305::{
    aead::{Aead, Payload},
    Key, KeyInit, XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use ml_kem::{
    kem::Decapsulate, EncapsulateDeterministic, EncodedSizeUser, KemCore, MlKem1024, B32,
};
use sha2::{Digest, Sha256, Sha384, Sha512};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{Zeroize, Zeroizing};

use crate::{entropy::Entropy, error::DropError};

/// The suite of this crate: X25519 and ML-KEM-1024, HKDF-SHA-512, XChaCha20-Poly1305.
pub const SUITE_HYBRID_1024: u16 = 5;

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

const SALT: &[u8] = b"azlin-drop/1 salt";
const INFO: &[u8] = b"azlin-drop/1 suite=5 aead-key";

type EncapsulationKey = <MlKem1024 as KemCore>::EncapsulationKey;

/// SHA-256 of `bytes`.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(bytes));
    out
}

/// SHA-384 of `bytes`.
#[must_use]
pub fn sha384(bytes: &[u8]) -> [u8; 48] {
    let mut out = [0u8; 48];
    out.copy_from_slice(&Sha384::digest(bytes));
    out
}

/// A streaming SHA-256, for a file that is read in pieces.
#[derive(Clone, Default)]
pub struct Sha256Stream(Sha256);

impl Sha256Stream {
    #[must_use]
    pub fn new() -> Sha256Stream {
        Sha256Stream(Sha256::new())
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    #[must_use]
    pub fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out.copy_from_slice(&self.0.finalize());
        out
    }
}

/// The key id of a public bundle under `suite`: the first 16 bytes of SHA-384 over the suite id
/// (two bytes, big endian) and the bundle.
#[must_use]
pub fn key_id(suite: u16, bundle: &[u8]) -> [u8; 16] {
    let mut input = Vec::with_capacity(2 + bundle.len());
    input.extend_from_slice(&suite.to_be_bytes());
    input.extend_from_slice(bundle);
    let digest = sha384(&input);
    let mut out = [0u8; 16];
    out.copy_from_slice(digest.get(..16).unwrap_or(&[0u8; 16]));
    out
}

fn parse_encapsulation_key(bytes: &[u8]) -> Option<EncapsulationKey> {
    let encoded = <&ml_kem::Encoded<EncapsulationKey>>::try_from(bytes).ok()?;
    let key = EncapsulationKey::from_bytes(encoded);
    // FIPS 203 section 7.2: decoding and encoding again must give the same bytes; the library
    // reduces a non-canonical key silently.
    if key.as_bytes().as_slice() == bytes {
        Some(key)
    } else {
        None
    }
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
    let ek = bundle.get(X25519_LEN..).ok_or(DropError::BadPublicKey)?;
    parse_encapsulation_key(ek)
        .map(|_| ())
        .ok_or(DropError::BadPublicKey)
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

fn split_seed(seed: &[u8]) -> Option<(B32, B32)> {
    let d: [u8; 32] = seed.get(..32)?.try_into().ok()?;
    let z: [u8; 32] = seed.get(32..64)?.try_into().ok()?;
    Some((B32::from(d), B32::from(z)))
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
    let x: [u8; 32] = secret
        .get(..32)
        .and_then(|s| s.try_into().ok())
        .ok_or(DropError::BadSecretKey)?;
    let x_secret = StaticSecret::from(x);
    let x_public = PublicKey::from(&x_secret).to_bytes();
    let (mut d, mut z) = split_seed(secret.get(32..).ok_or(DropError::BadSecretKey)?)
        .ok_or(DropError::BadSecretKey)?;
    let (_dk, ek) = MlKem1024::generate_deterministic(&d, &z);
    d.as_mut_slice().zeroize();
    z.as_mut_slice().zeroize();
    let mut bundle = Vec::with_capacity(BUNDLE_LEN);
    bundle.extend_from_slice(&x_public);
    bundle.extend_from_slice(ek.as_bytes().as_slice());
    Ok(bundle)
}

fn derive_key(
    ss_mlkem: &[u8],
    ss_x25519: &[u8],
    epk: &[u8],
    kem_ct: &[u8],
    rcpt_x25519: &[u8],
    rcpt_ek: &[u8],
) -> Result<Zeroizing<[u8; 32]>, DropError> {
    let mut ikm = Zeroizing::new(Vec::with_capacity(32 + 32 + 32 + MLKEM_CT_LEN + 32 + 48));
    ikm.extend_from_slice(ss_mlkem);
    ikm.extend_from_slice(ss_x25519);
    ikm.extend_from_slice(epk);
    ikm.extend_from_slice(kem_ct);
    ikm.extend_from_slice(rcpt_x25519);
    ikm.extend_from_slice(&sha384(rcpt_ek));
    let hk = Hkdf::<Sha512>::new(Some(SALT), &ikm);
    let mut okm = Zeroizing::new([0u8; 32]);
    hk.expand(INFO, okm.as_mut_slice())
        .map_err(|_| DropError::Kdf)?;
    Ok(okm)
}

fn aad(header: &[u8], epk: &[u8], kem_ct: &[u8], ctx: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(header.len() + epk.len() + kem_ct.len() + 4 + ctx.len());
    out.extend_from_slice(header);
    out.extend_from_slice(epk);
    out.extend_from_slice(kem_ct);
    out.extend_from_slice(&u32::try_from(ctx.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(ctx);
    out
}

/// The payload (everything after the header) of `plaintext` sealed to `bundle`.
///
/// # Errors
///
/// [`DropError::BadPublicKey`], [`DropError::NonContributory`], [`DropError::Entropy`],
/// [`DropError::Kem`], [`DropError::Kdf`], [`DropError::Auth`] (the cipher refused).
pub fn seal_payload(
    bundle: &[u8],
    header: &[u8],
    ctx: &[u8],
    plaintext: &[u8],
    ent: &mut dyn Entropy,
) -> Result<Vec<u8>, DropError> {
    check_bundle(bundle)?;
    let rcpt_x: [u8; 32] = bundle
        .get(..32)
        .and_then(|s| s.try_into().ok())
        .ok_or(DropError::BadPublicKey)?;
    let rcpt_ek = bundle.get(32..).ok_or(DropError::BadPublicKey)?;
    let key = parse_encapsulation_key(rcpt_ek).ok_or(DropError::BadPublicKey)?;
    let mut eph_bytes = Zeroizing::new([0u8; 32]);
    ent.fill(eph_bytes.as_mut_slice())
        .map_err(|_| DropError::Entropy)?;
    let mut message = Zeroizing::new([0u8; 32]);
    ent.fill(message.as_mut_slice())
        .map_err(|_| DropError::Entropy)?;
    let mut nonce = [0u8; NONCE_LEN];
    ent.fill(&mut nonce).map_err(|_| DropError::Entropy)?;
    let eph = StaticSecret::from(*eph_bytes);
    let epk = PublicKey::from(&eph).to_bytes();
    let shared_x = eph.diffie_hellman(&PublicKey::from(rcpt_x));
    if !shared_x.was_contributory() {
        return Err(DropError::NonContributory);
    }
    let mut m = B32::from(*message);
    let outcome = key.encapsulate_deterministic(&m);
    m.as_mut_slice().zeroize();
    let (kem_ct, mut shared_k) = outcome.map_err(|_| DropError::Kem)?;
    let kem_ct = kem_ct.as_slice().to_vec();
    let aead_key = derive_key(
        shared_k.as_slice(),
        shared_x.as_bytes(),
        &epk,
        &kem_ct,
        &rcpt_x,
        rcpt_ek,
    );
    shared_k.as_mut_slice().zeroize();
    let aead_key = aead_key?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(aead_key.as_slice()));
    let ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad(header, &epk, &kem_ct, ctx),
            },
        )
        .map_err(|_| DropError::Auth)?;
    let mut payload = Vec::with_capacity(PAYLOAD_FIXED + ct.len());
    payload.extend_from_slice(&epk);
    payload.extend_from_slice(&kem_ct);
    payload.extend_from_slice(&nonce);
    payload.extend_from_slice(
        &u32::try_from(ct.len())
            .map_err(|_| DropError::TooLarge {
                max: u32::MAX as usize,
            })?
            .to_be_bytes(),
    );
    payload.extend_from_slice(&ct);
    Ok(payload)
}

/// The plaintext of `payload` for the secret `secret`.
///
/// # Errors
///
/// [`DropError::BadSecretKey`], [`DropError::Truncated`], [`DropError::NonContributory`],
/// [`DropError::Kem`], [`DropError::Kdf`], [`DropError::Auth`].
pub fn open_payload(
    secret: &[u8],
    header: &[u8],
    ctx: &[u8],
    payload: &[u8],
) -> Result<Zeroizing<Vec<u8>>, DropError> {
    if secret.len() != SECRET_LEN {
        return Err(DropError::BadSecretKey);
    }
    let epk: [u8; 32] = payload
        .get(..32)
        .and_then(|s| s.try_into().ok())
        .ok_or(DropError::Truncated)?;
    let kem_ct = payload
        .get(32..32 + MLKEM_CT_LEN)
        .ok_or(DropError::Truncated)?;
    let nonce_at = 32 + MLKEM_CT_LEN;
    let nonce = payload
        .get(nonce_at..nonce_at + NONCE_LEN)
        .ok_or(DropError::Truncated)?;
    let len_at = nonce_at + NONCE_LEN;
    let len_bytes: [u8; 4] = payload
        .get(len_at..len_at + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or(DropError::Truncated)?;
    let ct_len = u32::from_be_bytes(len_bytes) as usize;
    let ct = payload.get(len_at + 4..).ok_or(DropError::Truncated)?;
    if ct.len() != ct_len || ct_len < TAG_LEN {
        return Err(DropError::Truncated);
    }
    let x: [u8; 32] = secret
        .get(..32)
        .and_then(|s| s.try_into().ok())
        .ok_or(DropError::BadSecretKey)?;
    let x_secret = StaticSecret::from(x);
    let rcpt_x = PublicKey::from(&x_secret).to_bytes();
    let (mut d, mut z) = split_seed(secret.get(32..).ok_or(DropError::BadSecretKey)?)
        .ok_or(DropError::BadSecretKey)?;
    let (dk, ek) = MlKem1024::generate_deterministic(&d, &z);
    d.as_mut_slice().zeroize();
    z.as_mut_slice().zeroize();
    let shared_x = x_secret.diffie_hellman(&PublicKey::from(epk));
    if !shared_x.was_contributory() {
        return Err(DropError::NonContributory);
    }
    let ciphertext =
        <&ml_kem::Ciphertext<MlKem1024>>::try_from(kem_ct).map_err(|_| DropError::Truncated)?;
    let mut shared_k = dk.decapsulate(ciphertext).map_err(|_| DropError::Kem)?;
    let aead_key = derive_key(
        shared_k.as_slice(),
        shared_x.as_bytes(),
        &epk,
        kem_ct,
        &rcpt_x,
        ek.as_bytes().as_slice(),
    );
    shared_k.as_mut_slice().zeroize();
    let aead_key = aead_key?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(aead_key.as_slice()));
    cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ct,
                aad: &aad(header, &epk, kem_ct, ctx),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| DropError::Auth)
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
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key.as_slice()));
    let sealed = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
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
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key.as_slice()));
    cipher
        .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad })
        .map(Zeroizing::new)
        .map_err(|_| DropError::Auth)
}
