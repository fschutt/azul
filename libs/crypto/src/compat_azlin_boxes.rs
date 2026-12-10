//! The two X25519 boxes of azlin-storage from before suite 3. One is the AZD1 drop that the
//! customer's Email Worker seals. The other is the AZC1 contact box: a share of the recovery code,
//! sealed to a trusted contact. Each has a named reader here. The files and mails that exist stay
//! readable through it.
//!
//! The Worker writes AZD1 until its WebCrypto has a post-quantum KEM. Rust writes it only in
//! tests. The drive writes AZC1 through [`legacy_seal_azlin_contact_box_v1`] until the contact flow
//! moves to a suite 3 key.
//!
//! The functions take the bytes of the box without its framing. The caller keeps the framing (the
//! magic, the version, the key id, the layout of the header) and passes the associated data.

use zeroize::Zeroizing;

use crate::aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg};
use crate::compat::{hkdf_sha256, sha256, x25519_public_of};
use crate::error::CryptoError;
use crate::kdf::blake3_derive_key;

/// Bytes of a key, a public key and a shared secret of X25519.
const KEY_BYTES: usize = 32;
/// Bytes of the AES-GCM nonce of an AZD1 drop.
pub const AZLIN_DROP_V1_NONCE_BYTES: usize = 12;
/// Bytes of the id of a drop key.
pub const AZLIN_DROP_V1_KEY_ID_BYTES: usize = 16;
/// Bytes of the XChaCha20-Poly1305 nonce of an AZC1 box.
pub const AZLIN_CONTACT_BOX_V1_NONCE_BYTES: usize = 24;

/// What the id of a drop key is the SHA-256 of, before the public key.
const AZLIN_DROP_V1_KEY_ID_LABEL: &[u8] = b"Azlin AZD1 drop key id";
/// The HKDF info of a drop's AES key.
const AZLIN_DROP_V1_HKDF_INFO: &[u8] = b"Azlin AZD1 drop v1";

/// The shared secret of two X25519 keys. `BadKey` when it comes out as the all-zero value (a public
/// key of low order).
fn x25519_shared(secret: &[u8; KEY_BYTES], public: &[u8; KEY_BYTES]) -> Result<Zeroizing<[u8; KEY_BYTES]>, CryptoError> {
    let mine = x25519_dalek::StaticSecret::from(*secret);
    let shared = mine.diffie_hellman(&x25519_dalek::PublicKey::from(*public));
    if !shared.was_contributory() {
        return Err(CryptoError::BadKey("x25519-non-contributory"));
    }
    Ok(Zeroizing::new(*shared.as_bytes()))
}

/// The id of the drop key whose public key is `public`: the first 16 bytes of SHA-256 over a
/// label and the key. Every AZD1 drop names its key by it.
#[must_use]
pub fn azlin_drop_v1_key_id(public: &[u8; KEY_BYTES]) -> [u8; AZLIN_DROP_V1_KEY_ID_BYTES] {
    let mut input = Vec::with_capacity(AZLIN_DROP_V1_KEY_ID_LABEL.len() + KEY_BYTES);
    input.extend_from_slice(AZLIN_DROP_V1_KEY_ID_LABEL);
    input.extend_from_slice(public);
    let digest = sha256(&input);
    let mut id = [0u8; AZLIN_DROP_V1_KEY_ID_BYTES];
    id.copy_from_slice(&digest[..AZLIN_DROP_V1_KEY_ID_BYTES]);
    id
}

/// The AES-256-GCM key of a drop: HKDF-SHA-256 over the X25519 shared secret, with the salt
/// `ephemeral || drop public key`.
fn azlin_drop_v1_key(
    shared: &[u8; KEY_BYTES],
    ephemeral: &[u8; KEY_BYTES],
    drop_public: &[u8; KEY_BYTES],
) -> Result<Zeroizing<[u8; KEY_BYTES]>, CryptoError> {
    let mut salt = [0u8; 2 * KEY_BYTES];
    salt[..KEY_BYTES].copy_from_slice(ephemeral);
    salt[KEY_BYTES..].copy_from_slice(drop_public);
    let mut key = Zeroizing::new([0u8; KEY_BYTES]);
    hkdf_sha256(&salt, shared, AZLIN_DROP_V1_HKDF_INFO, &mut key[..])?;
    Ok(key)
}

/// Opens the sealed part of an AZD1 drop with the drop key's `secret`. `ephemeral` is the
/// sender's public key from the header, `nonce` the 12 bytes after it, `aad` the header and the
/// drive and the object key as the format lays them out, `sealed` the bytes after the header
/// (`ciphertext || tag`). A reader only: the Worker writes AZD1, and only a test writes it from
/// Rust (see [`legacy_seal_azlin_drop_v1`]).
///
/// # Errors
///
/// `BadKey` for an ephemeral key of low order, `AuthFailed` for another key, changed bytes, or
/// another drive or object key in the associated data.
pub fn open_azlin_drop_v1(
    secret: &[u8; KEY_BYTES],
    ephemeral: &[u8; KEY_BYTES],
    nonce: &[u8; AZLIN_DROP_V1_NONCE_BYTES],
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let public = x25519_public_of(secret);
    let shared = x25519_shared(secret, ephemeral)?;
    let key = azlin_drop_v1_key(&shared, ephemeral, &public)?;
    aead_open_with_nonce(AeadAlg::Aes256Gcm, &*key, nonce, aad, sealed)
}

/// Seals the part of an AZD1 drop that follows the header, as the Worker does. The caller gives
/// `ephemeral_secret` and `nonce`, and never reuses them for real mail. NOT for production: the
/// tests of the reader use it to make the drops the Worker makes.
///
/// # Errors
///
/// `BadKey` for a public key of low order.
pub fn legacy_seal_azlin_drop_v1(
    ephemeral_secret: &[u8; KEY_BYTES],
    to: &[u8; KEY_BYTES],
    nonce: &[u8; AZLIN_DROP_V1_NONCE_BYTES],
    aad: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    let ephemeral = x25519_public_of(ephemeral_secret);
    let shared = x25519_shared(ephemeral_secret, to)?;
    let key = azlin_drop_v1_key(&shared, &ephemeral, to)?;
    aead_seal_with_nonce(AeadAlg::Aes256Gcm, &*key, nonce, aad, plain)
}

/// The key of an AZC1 contact box: BLAKE3 `derive_key` over the shared secret, the ephemeral
/// public key and the recipient's public key, under the context of the box's kind.
fn azlin_contact_box_v1_key(
    context: &str,
    shared: &[u8; KEY_BYTES],
    ephemeral: &[u8; KEY_BYTES],
    recipient: &[u8; KEY_BYTES],
) -> Zeroizing<[u8; KEY_BYTES]> {
    let mut ikm = Zeroizing::new(Vec::with_capacity(3 * KEY_BYTES));
    ikm.extend_from_slice(shared);
    ikm.extend_from_slice(ephemeral);
    ikm.extend_from_slice(recipient);
    blake3_derive_key(context, &ikm)
}

/// Opens the sealed part of an AZC1 contact box with the recipient's `secret`. `context` is the
/// key-derivation context of the box's kind (a share, or a reply), `ephemeral` the sender's
/// public key from the header, `nonce` the 24 bytes after it, `aad` the bytes the format binds,
/// `sealed` the bytes after the header (`ciphertext || tag`). A reader only (see
/// [`legacy_seal_azlin_contact_box_v1`]).
///
/// # Errors
///
/// `BadKey` for an ephemeral key of low order, `AuthFailed` for another key, changed bytes or
/// another context.
pub fn open_azlin_contact_box_v1(
    context: &str,
    secret: &[u8; KEY_BYTES],
    ephemeral: &[u8; KEY_BYTES],
    nonce: &[u8; AZLIN_CONTACT_BOX_V1_NONCE_BYTES],
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let recipient = x25519_public_of(secret);
    let shared = x25519_shared(secret, ephemeral)?;
    let key = azlin_contact_box_v1_key(context, &shared, ephemeral, &recipient);
    aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, &*key, nonce, aad, sealed)
}

/// Seals the part of an AZC1 contact box that follows the header, as version 1 did. The drive's
/// contact flow calls it until that flow moves to a suite 3 key (`seal_to`). The tests of the
/// reader use it to make the boxes an old program made.
///
/// # Errors
///
/// `BadKey` for a public key of low order.
pub fn legacy_seal_azlin_contact_box_v1(
    context: &str,
    ephemeral_secret: &[u8; KEY_BYTES],
    to: &[u8; KEY_BYTES],
    nonce: &[u8; AZLIN_CONTACT_BOX_V1_NONCE_BYTES],
    aad: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    let ephemeral = x25519_public_of(ephemeral_secret);
    let shared = x25519_shared(ephemeral_secret, to)?;
    let key = azlin_contact_box_v1_key(context, &shared, &ephemeral, to);
    aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, &*key, nonce, aad, plain)
}

#[cfg(test)]
#[path = "compat_azlin_boxes_test.rs"]
mod compat_azlin_boxes_test;
