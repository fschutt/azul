//! `sha256_parts`: SHA-256 of pieces, the one the Merkle tree of RFC 9162 hashes with.

use super::*;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// FIPS 180-4 and the NIST example values: SHA-256 of "" and of "abc".
const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[test]
fn the_known_answers_hold_for_no_piece_one_piece_and_many_pieces() {
    assert_eq!(hex(&sha256_parts(&[])), EMPTY);
    assert_eq!(hex(&sha256_parts(&[b""])), EMPTY);
    assert_eq!(hex(&sha256_parts(&[b"abc"])), ABC);
    assert_eq!(hex(&sha256_parts(&[b"a", b"", b"bc"])), ABC);
}

#[test]
fn the_pieces_give_the_digest_of_the_whole_and_the_same_bytes_as_the_hash_call() {
    let whole: Vec<u8> = (0u8..=255).collect();
    let (left, right) = whole.split_at(100);
    assert_eq!(sha256_parts(&[left, right]).to_vec(), hash(HashAlg::Sha256, &whole).bytes);
    assert_eq!(sha256_parts(&[&whole]), sha256_parts(&[left, right]));
}

#[test]
fn the_framing_of_the_merkle_tree_changes_the_digest() {
    // RFC 9162 2.1.1: a leaf is SHA-256(0x00 || data) and a node SHA-256(0x01 || left || right).
    assert_ne!(sha256_parts(&[&[0x00], b"x"]), sha256_parts(&[b"x"]));
    assert_ne!(sha256_parts(&[&[0x00], b"x"]), sha256_parts(&[&[0x01], b"x"]));
    // The empty leaf of the CT reference tests: SHA-256 of the single byte 0x00.
    assert_eq!(hex(&sha256_parts(&[&[0x00]])), "6e340b9cffb37a989ca544e6bb780a2c78901d3fb33738768511a30617afa01d");
}
