//! The claim seal of a paid checkout, claim contract version 1: the sign-up that the token server
//! seals to the X25519 key an app made for its checkout. The format is fixed by the token server
//! of today and by the checkouts that are open. A reader is here by name. The token server of
//! today is the only writer. The new seal is a suite 3 envelope of [`crate::seal::seal_to`].
//!
//! The layout is `ephemeral public key (32) || nonce (12) || ciphertext || tag (16)`. The key is
//! HKDF-SHA-256 over the X25519 shared secret, with the salt `ephemeral || claim public key` and
//! the info `azlin-claim-v1`. The cipher is ChaCha20-Poly1305 with a 12-byte nonce. The
//! associated data is the checkout id.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use zeroize::Zeroizing;

use crate::compat::{hkdf_sha256, x25519_dh, x25519_public_of};
use crate::error::CryptoError;

/// Bytes of an X25519 key and of the derived key.
const KEY_BYTES: usize = 32;
/// Bytes of the ChaCha20-Poly1305 nonce of a claim.
pub const AZLIN_CLAIM_V1_NONCE_BYTES: usize = 12;
/// Bytes of the tag.
const TAG_BYTES: usize = 16;
/// The shortest sealed claim: the ephemeral key, the nonce and the tag of an empty plaintext.
pub const AZLIN_CLAIM_V1_MIN_BYTES: usize = KEY_BYTES + AZLIN_CLAIM_V1_NONCE_BYTES + TAG_BYTES;
/// The HKDF info of the claim seal.
const AZLIN_CLAIM_V1_INFO: &[u8] = b"azlin-claim-v1";

/// The ChaCha20-Poly1305 key of a claim.
fn azlin_claim_v1_key(
    shared: &[u8; KEY_BYTES],
    ephemeral: &[u8; KEY_BYTES],
    claim_public: &[u8; KEY_BYTES],
) -> Result<Zeroizing<[u8; KEY_BYTES]>, CryptoError> {
    let mut salt = [0u8; 2 * KEY_BYTES];
    salt[..KEY_BYTES].copy_from_slice(ephemeral);
    salt[KEY_BYTES..].copy_from_slice(claim_public);
    let mut key = Zeroizing::new([0u8; KEY_BYTES]);
    hkdf_sha256(&salt, shared, AZLIN_CLAIM_V1_INFO, &mut key[..])?;
    Ok(key)
}

/// Opens a sealed claim of version 1 with the claim `secret` (the X25519 secret of the checkout).
/// `sealed` is the layout above, `checkout_id` its associated data. A reader only: the token
/// server writes version 1, and only a test writes it from Rust (see
/// [`legacy_seal_azlin_claim_v1`]).
///
/// # Errors
///
/// `Malformed` for bytes that are too short to be a sealed claim, `BadKey` for an ephemeral key of
/// low order, `AuthFailed` for another key, another checkout id, or changed bytes.
pub fn open_azlin_claim_v1(secret: &[u8; KEY_BYTES], checkout_id: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if sealed.len() < AZLIN_CLAIM_V1_MIN_BYTES {
        return Err(CryptoError::Malformed("azlin-claim-v1-length"));
    }
    let (ephemeral, rest) = sealed.split_at(KEY_BYTES);
    let (nonce, body) = rest.split_at(AZLIN_CLAIM_V1_NONCE_BYTES);
    let ephemeral: [u8; KEY_BYTES] = ephemeral.try_into().map_err(|_| CryptoError::Malformed("azlin-claim-v1-length"))?;
    let shared = x25519_dh(secret, &ephemeral).ok_or(CryptoError::BadKey("x25519-non-contributory"))?;
    let key = azlin_claim_v1_key(&shared, &ephemeral, &x25519_public_of(secret))?;
    let plain = ChaCha20Poly1305::new_from_slice(&key[..])
        .map_err(|_| CryptoError::BadKey("aead-key-length"))?
        .decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: checkout_id })
        .map_err(|_| CryptoError::AuthFailed)?;
    Ok(Zeroizing::new(plain))
}

/// Seals a claim the way the token server of today does. NOT for production: the new seal is a
/// suite 3 envelope. The tests of a reader use it to make the sealed claims an old token server
/// made. The caller gives `ephemeral_secret` and `nonce`, and never reuses them for a real claim.
///
/// # Errors
///
/// `BadKey` for a claim public key of low order.
pub fn legacy_seal_azlin_claim_v1(
    ephemeral_secret: &[u8; KEY_BYTES],
    to: &[u8; KEY_BYTES],
    nonce: &[u8; AZLIN_CLAIM_V1_NONCE_BYTES],
    checkout_id: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    let ephemeral = x25519_public_of(ephemeral_secret);
    let shared = x25519_dh(ephemeral_secret, to).ok_or(CryptoError::BadKey("x25519-non-contributory"))?;
    let key = azlin_claim_v1_key(&shared, &ephemeral, to)?;
    let sealed = ChaCha20Poly1305::new_from_slice(&key[..])
        .map_err(|_| CryptoError::BadKey("aead-key-length"))?
        .encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad: checkout_id })
        .map_err(|_| CryptoError::AuthFailed)?;
    let mut out = Vec::with_capacity(KEY_BYTES + AZLIN_CLAIM_V1_NONCE_BYTES + sealed.len());
    out.extend_from_slice(&ephemeral);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

#[cfg(test)]
#[path = "compat_azlin_claim_test.rs"]
mod compat_azlin_claim_test;
