//! The WKD hash against the example of the draft, and the X25519 keys of small order.

use super::*;
use crate::vectors::decode_hex;

fn key(text: &str) -> [u8; 32] {
    decode_hex(text).unwrap().try_into().unwrap()
}

#[test]
fn the_hash_of_the_draft_example() {
    // draft-koch-openpgp-webkey-service: Joe.Doe@Example.ORG is `iy9q119eutrkn8s1mk4r39qejnbu3n5q` in
    // z-base-32, which is the SHA-1 of `joe.doe`.
    assert_eq!(wkd_local_part_hash(b"joe.doe").to_vec(), decode_hex("a83ee94be89c48a11ed25ab44cfdc848833c8b6e").unwrap());
    assert_ne!(wkd_local_part_hash(b"joe.doe"), wkd_local_part_hash(b"Joe.Doe"), "the caller lowers the capitals");
}

#[test]
fn a_real_key_is_usable_and_a_point_of_small_order_is_not() {
    // RFC 7748 section 6.1: Bob's public key.
    assert!(x25519_public_is_usable(&key("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f")));
    let small = [
        "0000000000000000000000000000000000000000000000000000000000000000",
        "0100000000000000000000000000000000000000000000000000000000000000",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
        "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
    ];
    for point in small {
        assert!(!x25519_public_is_usable(&key(point)), "{point}");
    }
}
