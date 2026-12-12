//! The bytes of a sealed field: `version (1) || nonce (24) || ciphertext || tag (16)` with the
//! associated data `"azlin-teamlog-sealed-v1" || 0x00 || entry hash || field name`. A field that was
//! sealed before the AEAD role of azlin-crypto took over opens, and a field sealed now is the bytes the
//! layout says (planning/architecture.md section 5.9 "`sealed`" and section 5.17).

use azlin_seams::{Entropy, EntropyError, Secret};
use azul_crypto::aead::{aead_seal_with_nonce, AeadAlg};

use super::kit::hash;
use crate::sealed::{open_field, seal_field, SealError, SealKey};

/// A source of bytes that counts, so the nonce of a test is known.
struct Counting(u8);

impl Entropy for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out {
            self.0 = self.0.wrapping_add(1);
            *byte = self.0;
        }
        Ok(())
    }
}

/// The field as the layout of the module says it, made by hand.
fn by_hand(
    key: &[u8; 32],
    nonce: &[u8; 24],
    entry: &[u8; 32],
    field: &str,
    plain: &[u8],
) -> Vec<u8> {
    let mut ad = b"azlin-teamlog-sealed-v1\0".to_vec();
    ad.extend_from_slice(entry);
    ad.extend_from_slice(field.as_bytes());
    let body =
        aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, key, nonce, &ad, plain).expect("seals");
    let mut out = vec![1u8];
    out.extend_from_slice(nonce);
    out.extend_from_slice(&body);
    out
}

#[test]
fn a_sealed_field_is_the_bytes_of_the_layout() {
    let key = SealKey::new(Secret::from_bytes([7; 32]));
    let entry = hash(3);
    let sealed = seal_field(&key, &entry, "name", b"Engineering", &mut Counting(0)).expect("seals");
    let mut nonce = [0u8; 24];
    for (i, byte) in nonce.iter_mut().enumerate() {
        *byte = (i + 1) as u8;
    }
    assert_eq!(
        sealed,
        by_hand(&[7; 32], &nonce, entry.as_bytes(), "name", b"Engineering")
    );
    assert_eq!(sealed.len(), 1 + 24 + 11 + 16);
}

#[test]
fn a_field_made_by_hand_opens_and_another_name_or_entry_does_not() {
    let key = SealKey::new(Secret::from_bytes([7; 32]));
    let entry = hash(3);
    let made = by_hand(
        &[7; 32],
        &[9; 24],
        entry.as_bytes(),
        "email",
        b"a@example.org",
    );
    let opened = open_field(&key, &entry, "email", &made).expect("opens");
    assert_eq!(opened.as_slice(), b"a@example.org");
    assert!(matches!(
        open_field(&key, &entry, "name", &made),
        Err(SealError::Open)
    ));
    assert!(matches!(
        open_field(&key, &hash(4), "email", &made),
        Err(SealError::Open)
    ));
    let other = SealKey::new(Secret::from_bytes([8; 32]));
    assert!(matches!(
        open_field(&other, &entry, "email", &made),
        Err(SealError::Open)
    ));
}

#[test]
fn a_field_with_a_flipped_bit_or_a_wrong_shape_is_refused() {
    let key = SealKey::new(Secret::from_bytes([7; 32]));
    let entry = hash(3);
    let made = by_hand(&[7; 32], &[9; 24], entry.as_bytes(), "name", b"x");
    for at in 0..made.len() {
        let mut flipped = made.clone();
        if let Some(byte) = flipped.get_mut(at) {
            *byte ^= 1;
        }
        let verdict = open_field(&key, &entry, "name", &flipped);
        // The version byte is a shape error; every other byte fails the tag.
        if at == 0 {
            assert!(matches!(verdict, Err(SealError::Malformed)), "version byte");
        } else {
            assert!(
                matches!(verdict, Err(SealError::Open)),
                "bit flipped in byte {at}"
            );
        }
    }
    assert!(matches!(
        open_field(&key, &entry, "name", &[]),
        Err(SealError::Malformed)
    ));
    assert!(matches!(
        open_field(&key, &entry, "name", &made[..40]),
        Err(SealError::Malformed)
    ));
}
