//! The drift hash of a canonical page body: SHA-256, 64 lower-case hex digits.

use super::hash_body;

#[test]
fn the_body_hash_of_the_empty_page_is_the_sha256_of_nothing() {
    assert_eq!(hash_body(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
}

#[test]
fn the_body_hash_of_abc_is_the_fips_180_4_vector() {
    assert_eq!(hash_body("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn the_body_hash_is_64_lower_case_hex_digits_and_follows_every_byte() {
    let one = hash_body("one\n");
    assert_eq!(one.len(), 64);
    assert!(one.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_ne!(one, hash_body("one\r\n"), "a line end is part of the body");
    assert_ne!(one, hash_body("one"), "so is the last line feed");
}
