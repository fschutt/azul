//! A small secret file sealed under a key the device's keyring holds (AZ-K13): the period
//! vault's issue keys and tokens, which are bearers for months a customer paid for.
//!
//! The file starts with the 24-byte AZX header (kind Vault, suite 3, the id of the key), then a
//! random 192-bit nonce and XChaCha20-Poly1305's ciphertext. The associated data is the header, a
//! label and the CONTEXT the caller names (the drive and the file's role), so a sealed file moved
//! to another drive's name, or to the second copy's, does not open. The key is a random 256 bits
//! that lives in the keyring and nowhere else, never beside the file. Whoever can read the file
//! alone reads ciphertext. The cipher is the aead role of `azlin-crypto`.
//!
//! The files written before the header (magic `AZB1`, then the nonce) are read and never written
//! again. The new form is 20 bytes longer.

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    header::{Header as AzxHeader, Kind as AzxKind, HEADER_BYTES as AZX_LEN},
    kdf::blake3_derive_key,
    registry::SUITE_STRONG_1024,
    KeyId as AzxKeyId,
};

use super::{random_bytes, CryptoError, Zeroizing};

/// The key's length.
pub const KEY_LEN: usize = 32;

/// What a sealed file of the old form starts with. JSON starts with `{`, so a plain file is never
/// mistaken for a sealed one.
const MAGIC: &[u8; 4] = b"AZB1";
/// What a sealed file of the new form starts with: `AZX` and the kind Vault.
const AXZ_START: &[u8; 4] = b"AZX\x05";
/// The format version in the AZX header.
const AXZ_VERSION: u8 = 1;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const AAD_LABEL: &[u8] = b"azul-storage/blob/v1|";
const AXZ_AAD_LABEL: &[u8] = b"AZB1 sealed file v2|";
/// The key-derivation context of the id a file names its key by. The id says which key sealed the
/// file and tells nothing of the key.
const KEY_ID_CONTEXT: &str = "azul-storage 2026-12-10 blob: id of the sealing key";

/// Whether `bytes` is a sealed file (it starts with the magic of either form; whether it opens is
/// [`open`]'s).
#[must_use]
pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC) || bytes.starts_with(AXZ_START)
}

fn aad(context: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(AAD_LABEL.len() + context.len());
    aad.extend_from_slice(AAD_LABEL);
    aad.extend_from_slice(context.as_bytes());
    aad
}

/// The associated data of a file with the AZX header: the header, a label, the context.
fn axz_aad(header: &[u8], context: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + AXZ_AAD_LABEL.len() + context.len());
    aad.extend_from_slice(header);
    aad.extend_from_slice(AXZ_AAD_LABEL);
    aad.extend_from_slice(context.as_bytes());
    aad
}

/// The id of `key`: 16 bytes of a key derivation, as the AZX header holds it.
fn key_id(key: &[u8; KEY_LEN]) -> AzxKeyId {
    let derived = blake3_derive_key(KEY_ID_CONTEXT, key);
    let mut id = [0u8; 16];
    id.copy_from_slice(&derived[..16]);
    AzxKeyId(id)
}

/// A fresh random key.
///
/// # Errors
///
/// [`CryptoError::Random`] when the OS random source fails.
pub fn new_key() -> Result<Zeroizing<[u8; KEY_LEN]>, CryptoError> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    random_bytes(key.as_mut())?;
    Ok(key)
}

/// `plain` sealed under `key` for `context`, with a fresh random nonce.
///
/// # Errors
///
/// [`CryptoError::Random`] or [`CryptoError::Damaged`] when the cipher refuses.
pub fn seal(key: &[u8; KEY_LEN], context: &str, plain: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let mut nonce = [0u8; NONCE_LEN];
    random_bytes(&mut nonce)?;
    seal_with_nonce(key, context, plain, &nonce)
}

/// [`seal`] with the nonce given. The caller never gives one nonce twice under a key. It is for
/// [`seal`] and for the tests that pin bytes.
fn seal_with_nonce(
    key: &[u8; KEY_LEN],
    context: &str,
    plain: &[u8],
    nonce: &[u8; NONCE_LEN],
) -> Result<Vec<u8>, CryptoError> {
    let header = AzxHeader::new(AzxKind::Vault, AXZ_VERSION, SUITE_STRONG_1024, key_id(key)).to_bytes();
    let sealed = aead_seal_with_nonce(
        AeadAlg::XChaCha20Poly1305,
        key,
        nonce,
        &axz_aad(&header, context),
        plain,
    )
    .map_err(|_| CryptoError::Damaged(String::from("the cipher refused to seal a file")))?;
    let mut out = Vec::with_capacity(AZX_LEN + NONCE_LEN + sealed.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// A file of the old form (magic `AZB1`), for the tests of the reader. No program writes it.
#[cfg(test)]
fn seal_legacy(
    key: &[u8; KEY_LEN],
    context: &str,
    plain: &[u8],
    nonce: &[u8; NONCE_LEN],
) -> Result<Vec<u8>, CryptoError> {
    let sealed = aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, key, nonce, &aad(context), plain)
        .map_err(|_| CryptoError::Damaged(String::from("the cipher refused to seal a file")))?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + sealed.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// The plain bytes of `sealed`, opened with `key` for `context`. Both forms open.
///
/// # Errors
///
/// [`CryptoError::Damaged`] when `sealed` is no sealed file, is cut short, was changed, belongs to
/// another context, or another key sealed it (a failed authentication cannot tell which).
/// [`CryptoError::Unsupported`] for a header of another kind, suite or version.
pub fn open(
    key: &[u8; KEY_LEN],
    context: &str,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if sealed.starts_with(AXZ_START) {
        return open_axz(key, context, sealed);
    }
    let body = sealed
        .strip_prefix(MAGIC.as_slice())
        .ok_or_else(|| CryptoError::Damaged(String::from("it is no sealed file")))?;
    if body.len() < NONCE_LEN + TAG_LEN {
        return Err(CryptoError::Damaged(String::from(
            "the sealed file is cut short",
        )));
    }
    let (nonce, ciphertext) = body.split_at(NONCE_LEN);
    aead_open_with_nonce(
        AeadAlg::XChaCha20Poly1305,
        key,
        nonce,
        &aad(context),
        ciphertext,
    )
    .map_err(|_| {
        CryptoError::Damaged(String::from(
            "the sealed file does not authenticate for this key and place",
        ))
    })
}

/// A file with the AZX header. The header is checked first (kind, suite, format version, key id),
/// then the seal.
fn open_axz(
    key: &[u8; KEY_LEN],
    context: &str,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if sealed.len() < AZX_LEN + NONCE_LEN + TAG_LEN {
        return Err(CryptoError::Damaged(String::from(
            "the sealed file is cut short",
        )));
    }
    let (header, body) = sealed.split_at(AZX_LEN);
    let parsed = AzxHeader::from_bytes(header)
        .map_err(|e| CryptoError::Damaged(format!("the header of a sealed file: {e}")))?;
    parsed
        .accepted(AzxKind::Vault, AXZ_VERSION, &[SUITE_STRONG_1024])
        .map_err(|e| CryptoError::Unsupported(format!("sealed file: {e}")))?;
    let (nonce, ciphertext) = body.split_at(NONCE_LEN);
    let not_for_this = || {
        CryptoError::Damaged(String::from(
            "the sealed file does not authenticate for this key and place",
        ))
    };
    if parsed.key_id != key_id(key) {
        return Err(not_for_this());
    }
    aead_open_with_nonce(
        AeadAlg::XChaCha20Poly1305,
        key,
        nonce,
        &axz_aad(header, context),
        ciphertext,
    )
    .map_err(|_| not_for_this())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTEXT: &str = "azcloud-kit/period-vault|d_1";

    #[test]
    fn a_sealed_file_opens_with_its_key_and_its_place_and_only_then() {
        let key = new_key().unwrap();
        let plain = br#"{"grants":[{"issue_key":"SECRET"}]}"#;
        let sealed = seal(&key, CONTEXT, plain).unwrap();
        assert!(is_sealed(&sealed));
        assert!(
            !sealed.windows(6).any(|w| w == b"SECRET"),
            "the secret is in the clear"
        );
        assert_eq!(open(&key, CONTEXT, &sealed).unwrap().as_slice(), plain);

        let other = new_key().unwrap();
        assert!(open(&other, CONTEXT, &sealed).is_err(), "another key");
        assert!(
            open(&key, "azcloud-kit/period-vault|d_2", &sealed).is_err(),
            "another drive's name"
        );
        assert!(
            open(&key, "azcloud-kit/period-vault|d_1.copy", &sealed).is_err(),
            "the second copy's place"
        );
    }

    #[test]
    fn a_changed_or_cut_file_does_not_open() {
        let key = new_key().unwrap();
        let sealed = seal(&key, CONTEXT, b"{}").unwrap();
        for at in [4, 10, 28, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[at] ^= 1;
            assert!(open(&key, CONTEXT, &bad).is_err(), "byte {at}");
        }
        for len in [0, 3, 4, 20, 27, 43] {
            assert!(
                open(&key, CONTEXT, &sealed[..len.min(sealed.len())]).is_err(),
                "{len}"
            );
        }
        assert!(
            open(&key, CONTEXT, br#"{"grants":[]}"#).is_err(),
            "plain JSON"
        );
    }

    #[test]
    fn a_plain_json_file_is_never_taken_for_a_sealed_one() {
        assert!(!is_sealed(br#"{"format":2}"#));
        assert!(!is_sealed(b""));
        assert!(!is_sealed(b"AZB"));
        assert!(is_sealed(b"AZB1\x00"));
    }

    #[test]
    fn the_same_text_seals_differently_every_time_and_keys_differ() {
        let key = new_key().unwrap();
        let a = seal(&key, CONTEXT, b"same").unwrap();
        let b = seal(&key, CONTEXT, b"same").unwrap();
        assert_ne!(a, b, "a nonce is reused");
        assert_ne!(new_key().unwrap()[..], new_key().unwrap()[..]);
    }
}

#[cfg(test)]
#[path = "blob_axz_test.rs"]
mod blob_axz_test;
