//! One MD5 (REVIEW-AZCTL-2026-10 D21, RS3D17's O3): azlin-proto's, on the `md-5` crate, used by
//! the node's streaming ETag and by `DeleteObjects`' Content-MD5 alike. RFC 1321's test suite,
//! whole and streamed in pieces.

use crate::s3req::{md5_digest, md5_hex, Md5};

const RFC1321: [(&str, &str); 7] = [
    ("", "d41d8cd98f00b204e9800998ecf8427e"),
    ("a", "0cc175b9c0f1b6a831c399e269772661"),
    ("abc", "900150983cd24fb0d6963f7d28e17f72"),
    ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
    (
        "abcdefghijklmnopqrstuvwxyz",
        "c3fcd3d76192e4007dfb496cca67e13b",
    ),
    (
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
        "d174ab98d277d9f5a5611c2c9f419d9f",
    ),
    (
        "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
        "57edf4a22be3c955ac49da2e2107b67a",
    ),
];

#[test]
fn the_one_md5_answers_rfc_1321s_test_suite_whole_and_streamed() {
    for (input, want) in RFC1321 {
        assert_eq!(crate::hex(&md5_digest(input.as_bytes())), want, "{input:?}");
        assert_eq!(md5_hex(input.as_bytes()), want, "{input:?}");
        let mut m = Md5::default();
        for piece in input.as_bytes().chunks(7) {
            m.update(piece);
        }
        assert_eq!(crate::hex(&m.finish()), want, "{input:?} in pieces of 7");
    }
}

#[test]
fn a_large_body_streamed_in_odd_pieces_has_the_whole_bodys_md5() {
    let body: Vec<u8> = (0..300_001u32).map(|i| (i % 251) as u8).collect();
    let mut m = Md5::default();
    for piece in body.chunks(65_537) {
        m.update(piece);
    }
    assert_eq!(m.finish(), md5_digest(&body));
}
