//! `sha384_parts`: SHA-384 of pieces, the one the Merkle tree of algorithm 2 hashes with.

use super::*;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// FIPS 180-4 and the NIST example values: SHA-384 of "" and of "abc".
const EMPTY: &str = "38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b";
const ABC: &str = "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7";

#[test]
fn the_known_answers_hold_for_no_piece_one_piece_and_many_pieces() {
    assert_eq!(hex(&sha384_parts(&[])), EMPTY);
    assert_eq!(hex(&sha384_parts(&[b""])), EMPTY);
    assert_eq!(hex(&sha384_parts(&[b"abc"])), ABC);
    assert_eq!(hex(&sha384_parts(&[b"a", b"", b"bc"])), ABC);
}

#[test]
fn the_pieces_give_the_digest_of_the_whole_and_the_same_bytes_as_the_other_calls() {
    let whole: Vec<u8> = (0u8..=255).collect();
    let (left, right) = whole.split_at(100);
    assert_eq!(sha384_parts(&[left, right]).to_vec(), hash(HashAlg::Sha384, &whole).bytes);
    assert_eq!(sha384_parts(&[&whole]), sha384(&whole));
    assert_eq!(sha384_parts(&[&whole]), sha384_parts(&[left, right]));
}

#[test]
fn the_framing_of_the_merkle_tree_changes_the_digest() {
    // The prefixes of RFC 9162 2.1.1 stay: a leaf is 0x00 and data, a node is 0x01 and two hashes.
    assert_ne!(sha384_parts(&[&[0x00], b"x"]), sha384_parts(&[b"x"]));
    assert_ne!(sha384_parts(&[&[0x00], b"x"]), sha384_parts(&[&[0x01], b"x"]));
    // The empty leaf: SHA-384 of the single byte 0x00 (computed with an independent implementation).
    assert_eq!(
        hex(&sha384_parts(&[&[0x00]])),
        "bec021b4f368e3069134e012c2b4307083d3a9bdd206e24e5f0d86e13d6636655933ec2b413465966817a9c208a11717"
    );
    assert_eq!(
        hex(&sha384_parts(&[&[0x01], b"x"])),
        "4815b975755ee16d8476dc04424cce09f0208fc80d39e9c50558ff46bffb323e94f400838282d18e175a267214cf6426"
    );
}
