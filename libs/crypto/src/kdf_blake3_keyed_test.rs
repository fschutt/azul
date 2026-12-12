//! The incremental BLAKE3 keyed hash: the bytes are the ones the BLAKE3 crate gives, however the
//! input is cut. The crate is named here on purpose: it is the independent check.

use super::*;

const KEY: [u8; 32] = [0x5e; 32];

#[test]
fn the_incremental_keyed_hash_matches_the_one_shot_form_of_the_crate() {
    let parts: [&[u8]; 4] = [b"", b"a", b"the codec and the stored bytes", &[7u8; 300]];
    let mut hasher = Blake3Keyed::new(&KEY);
    let mut joined = Vec::new();
    for part in parts {
        hasher.update(part);
        joined.extend_from_slice(part);
    }
    assert_eq!(*hasher.finish(), *blake3::keyed_hash(&KEY, &joined).as_bytes());
    assert_eq!(*hasher.finish(), blake3_keyed(&KEY, &joined));
}

#[test]
fn the_output_can_be_longer_and_starts_with_the_short_output() {
    let mut hasher = Blake3Keyed::new(&KEY);
    hasher.update(b"a chunk of a file");
    let mut long = [0u8; 80];
    hasher.finish_into(&mut long);
    let mut reference = [0u8; 80];
    let mut other = blake3::Hasher::new_keyed(&KEY);
    other.update(b"a chunk of a file");
    other.finalize_xof().fill(&mut reference);
    assert_eq!(long, reference);
    assert_eq!(long[..32], hasher.finish()[..]);
    // The nonce of an AZL2 chunk is the first 24 bytes.
    let mut nonce = [0u8; 24];
    hasher.finish_into(&mut nonce);
    assert_eq!(nonce[..], long[..24]);
}

#[test]
fn a_read_changes_nothing_and_the_hasher_goes_on() {
    let mut hasher = Blake3Keyed::new(&KEY);
    hasher.update(b"first ");
    let half = hasher.finish();
    assert_eq!(*half, blake3_keyed(&KEY, b"first "));
    assert_eq!(*half, *hasher.finish(), "a read changes nothing");
    hasher.update(b"second");
    assert_eq!(*hasher.finish(), blake3_keyed(&KEY, b"first second"));
}

#[test]
fn another_key_gives_another_hash_and_the_plain_hash_differs_from_both() {
    let mut a = Blake3Keyed::new(&[1u8; 32]);
    let mut b = Blake3Keyed::new(&[2u8; 32]);
    a.update(b"same");
    b.update(b"same");
    assert_ne!(*a.finish(), *b.finish());
    assert_ne!(*a.finish(), *blake3::hash(b"same").as_bytes());
}
