//! The BLAKE3 streams: the bytes are the ones the BLAKE3 crate gives, however the input and the
//! output are cut. The crate is named here on purpose: it is the independent check.

use super::*;

const CONTEXT: &str = "azul-crypto test 2026-12-10 blake3 derive stream";

#[test]
fn the_incremental_derive_matches_the_one_shot_form_of_the_crate() {
    let parts: [&[u8]; 4] = [b"", b"a", b"the shared secret", &[7u8; 300]];
    let mut stream = Blake3Derive::new(CONTEXT);
    let mut joined = Vec::new();
    for part in parts {
        stream.update(part);
        joined.extend_from_slice(part);
    }
    assert_eq!(*stream.finish(), blake3::derive_key(CONTEXT, &joined));
    assert_eq!(*stream.finish(), *blake3_derive_key(CONTEXT, &joined));
}

#[test]
fn the_output_can_be_longer_and_starts_with_the_short_output() {
    let mut stream = Blake3Derive::new(CONTEXT);
    stream.update(b"seed");
    let mut long = [0u8; 96];
    stream.finish_into(&mut long);
    let mut reference = [0u8; 96];
    let mut hasher = blake3::Hasher::new_derive_key(CONTEXT);
    hasher.update(b"seed");
    hasher.finalize_xof().fill(&mut reference);
    assert_eq!(long, reference);
    assert_eq!(long[..32], stream.finish()[..]);
}

#[test]
fn two_contexts_give_two_keys() {
    let mut a = Blake3Derive::new("azul-crypto test a");
    let mut b = Blake3Derive::new("azul-crypto test b");
    a.update(b"same");
    b.update(b"same");
    assert_ne!(*a.finish(), *b.finish());
}

#[test]
fn the_keyed_stream_is_the_same_however_the_reads_are_cut() {
    let key = [9u8; 32];
    let mut whole = Blake3Stream::keyed(&key, b"label of the test");
    let mut all = [0u8; 100];
    whole.fill(&mut all);
    let mut pieces = Blake3Stream::keyed(&key, b"label of the test");
    let mut first = [0u8; 7];
    let mut second = [0u8; 64];
    let mut third = [0u8; 29];
    pieces.fill(&mut first);
    pieces.fill(&mut second);
    pieces.fill(&mut third);
    assert_eq!(all[..7], first);
    assert_eq!(all[7..71], second);
    assert_eq!(all[71..], third);

    let mut hasher = blake3::Hasher::new_keyed(&key);
    hasher.update(b"label of the test");
    let mut reference = [0u8; 100];
    hasher.finalize_xof().fill(&mut reference);
    assert_eq!(all, reference);
}

#[test]
fn the_incremental_keyed_hash_matches_the_one_shot_form_and_the_crate() {
    let key = [9u8; 32];
    let parts: [&[u8]; 4] = [b"", b"a", b"the plaintext of a chunk", &[7u8; 300]];
    let mut hasher = Blake3Keyed::new(&key);
    let mut joined = Vec::new();
    for part in parts {
        hasher.update(part);
        joined.extend_from_slice(part);
    }
    let mut out = [0u8; 32];
    hasher.finish_into(&mut out);
    assert_eq!(out, *blake3::keyed_hash(&key, &joined).as_bytes());
    assert_eq!(out, blake3_keyed(&key, &joined));
}

#[test]
fn the_keyed_output_can_be_shorter_or_longer_and_starts_with_the_hash() {
    let key = [3u8; 32];
    let mut hasher = Blake3Keyed::new(&key);
    hasher.update(b"codec and stored bytes");
    let mut nonce = [0u8; 24];
    hasher.finish_into(&mut nonce);
    let mut long = [0u8; 96];
    hasher.finish_into(&mut long);
    assert_eq!(nonce[..], long[..24], "a short read is the start of a long one");
    let mut reference = [0u8; 96];
    let mut crate_hasher = blake3::Hasher::new_keyed(&key);
    crate_hasher.update(b"codec and stored bytes");
    crate_hasher.finalize_xof().fill(&mut reference);
    assert_eq!(long, reference);
    assert_eq!(long[..32], blake3_keyed(&key, b"codec and stored bytes"));
}

#[test]
fn another_key_is_another_keyed_hash() {
    let mut a = Blake3Keyed::new(&[1u8; 32]);
    let mut b = Blake3Keyed::new(&[2u8; 32]);
    a.update(b"same");
    b.update(b"same");
    let (mut out_a, mut out_b) = ([0u8; 32], [0u8; 32]);
    a.finish_into(&mut out_a);
    b.finish_into(&mut out_b);
    assert_ne!(out_a, out_b);
}
