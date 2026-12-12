//! The BLAKE3 helpers of the stored formats: one shot, and in pieces with a readable state.

use super::*;

/// The BLAKE3 test vector for the empty input (the reference implementation's `test_vectors.json`).
const EMPTY: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_one_shot_hash_is_blake3_and_the_same_as_the_hash_call() {
    assert_eq!(hex(&blake3_256(b"")), EMPTY);
    assert_eq!(blake3_256(b"abc").to_vec(), hash(HashAlg::Blake3, b"abc").bytes);
}

#[test]
fn pieces_give_the_one_shot_hash_and_the_state_can_be_read_in_between() {
    let mut hasher = Blake3Hasher::new();
    assert_eq!(hex(&hasher.snapshot()), EMPTY);
    hasher.update(b"hello ");
    let half = hasher.snapshot();
    assert_eq!(half, blake3_256(b"hello "));
    hasher.update(b"world");
    assert_eq!(hasher.snapshot(), blake3_256(b"hello world"));
    assert_eq!(half, blake3_256(b"hello "), "a read changes nothing");
    let copy = hasher.clone();
    hasher.update(b"!");
    assert_eq!(copy.snapshot(), blake3_256(b"hello world"));
    assert_eq!(hasher.snapshot(), blake3_256(b"hello world!"));
    assert_eq!(Blake3Hasher::default().snapshot(), blake3_256(b""));
}
