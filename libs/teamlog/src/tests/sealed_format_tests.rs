//! The bytes of sealed names: `version (1) || nonce (24) || ciphertext || tag (16)` with the associated data
//! `"azlin-team-names-seal-v1" || 0x00 || account (16) || kind (1) || number (16)`. Names that were sealed by hand
//! after this layout open, and names that are sealed here are the bytes that the layout says
//! (planning/architecture.md sections 5.9 and 5.17).

use azlin_seams::{Entropy, EntropyError, Secret};
use azul_crypto::aead::{aead_seal_with_nonce, AeadAlg};

use super::kit::{account, device, group, member};
use crate::ops::{names_hash, About};
use crate::sealed::{open_names, seal_names, SealError, SealKey};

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

/// Sealed names as the layout says them, made by hand. `kind` and `number` say who they are about.
fn by_hand(key: [u8; 32], nonce: [u8; 24], kind: u8, number: [u8; 16], plain: &[u8]) -> Vec<u8> {
    let mut ad = b"azlin-team-names-seal-v1\0".to_vec();
    ad.extend_from_slice(account().as_bytes());
    ad.push(kind);
    ad.extend_from_slice(&number);
    let body =
        aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &nonce, &ad, plain).expect("seals");
    [&[1u8][..], &nonce, &body].concat()
}

fn seal_key(n: u8) -> SealKey {
    SealKey::new(Secret::from_bytes([n; 32]))
}

#[test]
fn sealed_names_are_the_bytes_of_the_layout() {
    let mut nonce = [0u8; 24];
    for (place, byte) in nonce.iter_mut().enumerate() {
        *byte = (place + 1) as u8;
    }
    for (kind, about) in [
        (0, About::Member(member(5))),
        (1, About::Device(device(5))),
        (2, About::Group(group(5))),
    ] {
        let sealed = seal_names(&seal_key(7), &account(), &about, b"Sales", &mut Counting(0));
        let sealed = sealed.expect("seals");
        let expected = by_hand([7; 32], nonce, kind, [5; 16], b"Sales");
        assert_eq!(sealed.bytes(), expected, "{about:?}");
        assert_eq!(sealed.bytes().len(), 1 + 24 + 5 + 16);
        assert_eq!(sealed.hash(), names_hash(&expected));
        assert_eq!(sealed.into_bytes(), expected);
    }
}

#[test]
fn names_that_were_sealed_by_hand_open() {
    let made = by_hand([7; 32], [9; 24], 0, [5; 16], b"Anna");
    let anna = About::Member(member(5));
    let opened = open_names(&seal_key(7), &account(), &anna, &made).expect("opens");
    assert_eq!(opened.as_slice(), b"Anna");
}

#[test]
fn names_with_a_flipped_bit_or_a_wrong_shape_are_refused() {
    let made = by_hand([7; 32], [9; 24], 0, [5; 16], b"x");
    let open = |sealed: &[u8]| {
        let anna = About::Member(member(5));
        open_names(&seal_key(7), &account(), &anna, sealed).err()
    };
    assert_eq!(open(&made), None);
    for place in 0..made.len() {
        let mut flipped = made.clone();
        flipped[place] ^= 1;
        // The first byte is the version; every other one is covered by the tag.
        let refusal = if place == 0 {
            SealError::Malformed
        } else {
            SealError::Open
        };
        assert_eq!(open(&flipped), Some(refusal), "byte {place}");
    }
    assert_eq!(open(&[]), Some(SealError::Malformed));
    assert_eq!(open(&made[..40]), Some(SealError::Malformed));
    let longer = [&made[..], &[0]].concat();
    assert_eq!(open(&longer), Some(SealError::Open));
}
