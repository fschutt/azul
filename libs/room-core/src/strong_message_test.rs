//! The signed text of a message, version 3 (CRYPTO-D1-7): the SHA-384 of the body, the same
//! fields as version 2, which stays what it was.

use super::*;

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const ID: &str = "00112233445566778899aabbccddeeff";
const KEY: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn the_text_of_version_3_names_the_sha384_of_the_body_and_version_2_is_as_it_was() {
    // Both computed with Python's hashlib, not with this code.
    assert_eq!(
        message_input_v3(ROOM, ID, KEY, "Ym9keQ=="),
        "azmeet/v3/msg\na2h859hyqkfaa11nhzxfh3gd7f\n00112233445566778899aabbccddeeff\n0123456789abcdef0123456789abcdef\n\
         8729f64420674ce0d941d3403739f8d60b10c987e4e997727cd8b1b2622648b3e86048749d7d8e0cbeca2b507de64b7a"
    );
    assert_eq!(
        message_input(ROOM, ID, KEY, "Ym9keQ=="),
        "azmeet/v2/msg\na2h859hyqkfaa11nhzxfh3gd7f\n00112233445566778899aabbccddeeff\n0123456789abcdef0123456789abcdef\n\
         d943bbfe609968a98980bec7c8172bddff70be2a19d185dad68636a1d1421856"
    );
}

#[test]
fn the_text_of_version_3_is_bound_to_every_field() {
    let base = message_input_v3(ROOM, ID, KEY, "Ym9keQ==");
    assert_ne!(base, message_input(ROOM, ID, KEY, "Ym9keQ=="), "not the text of version 2");
    assert_ne!(base, message_input_v3("b2h859hyqkfaa11nhzxfh3gd7f", ID, KEY, "Ym9keQ=="));
    assert_ne!(base, message_input_v3(ROOM, "10112233445566778899aabbccddeeff", KEY, "Ym9keQ=="));
    assert_ne!(base, message_input_v3(ROOM, ID, "1123456789abcdef0123456789abcdef", "Ym9keQ=="));
    assert_ne!(base, message_input_v3(ROOM, ID, KEY, "Ym9keQ=a"));
    // 48 bytes of digest, 96 hex characters, after the four fields.
    assert_eq!(base.rsplit('\n').next().map(str::len), Some(96));
}
