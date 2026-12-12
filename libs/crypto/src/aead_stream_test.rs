//! The nonce of a segmented object: its layout, and the same bytes as the STREAM construction of
//! the `aead` crate (the one the AZL1 objects were written with before they used this role).

use chacha20poly1305::{
    aead::{
        stream::{NewStream, Nonce as StreamNonce, StreamBE32, StreamPrimitive},
        KeyInit,
    },
    Key, XChaCha20Poly1305,
};

use super::*;

const PREFIX: [u8; STREAM_PREFIX_BYTES] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13,
];

#[test]
fn the_nonce_is_the_prefix_the_counter_big_endian_and_the_last_flag() {
    let first = stream_nonce(&PREFIX, 0, false);
    assert_eq!(&first[..19], &PREFIX);
    assert_eq!(&first[19..], &[0, 0, 0, 0, 0]);
    let fifth = stream_nonce(&PREFIX, 5, true);
    assert_eq!(&fifth[19..], &[0, 0, 0, 5, 1]);
    let big = stream_nonce(&PREFIX, 0x0102_0304, false);
    assert_eq!(&big[19..], &[1, 2, 3, 4, 0]);
    assert_eq!(stream_nonce(&PREFIX, u32::MAX, true)[19..], [255, 255, 255, 255, 1]);
}

#[test]
fn no_two_segments_and_not_the_last_with_a_middle_one_share_a_nonce() {
    let mut seen = std::collections::BTreeSet::new();
    for index in 0..64u32 {
        for last in [false, true] {
            assert!(seen.insert(stream_nonce(&PREFIX, index, last)), "{index} {last}");
        }
    }
}

#[test]
fn a_segment_sealed_under_the_role_nonce_is_the_segment_the_stream_construction_makes() {
    let key = [7u8; 32];
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key));
    let stream = StreamBE32::<XChaCha20Poly1305>::from_aead(cipher, StreamNonce::<XChaCha20Poly1305, StreamBE32<XChaCha20Poly1305>>::from_slice(&PREFIX));
    for (index, last) in [(0u32, false), (1, false), (2, true), (70_000, false)] {
        let plain = vec![index as u8; 100 + index as usize % 7];
        let mut expected = plain.clone();
        stream.encrypt_in_place(index, last, b"context", &mut expected).unwrap();
        let nonce = stream_nonce(&PREFIX, index, last);
        let sealed = aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &nonce, b"context", &plain).unwrap();
        assert_eq!(sealed, expected, "segment {index} last {last}");
        let mut opened = expected.clone();
        stream.decrypt_in_place(index, last, b"context", &mut opened).unwrap();
        assert_eq!(opened, plain);
        assert_eq!(*aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &nonce, b"context", &sealed).unwrap(), plain);
    }
}

#[test]
fn a_segment_opens_only_at_its_own_place() {
    let key = [9u8; 32];
    let sealed = aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &stream_nonce(&PREFIX, 3, false), b"a", b"data").unwrap();
    assert!(aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &stream_nonce(&PREFIX, 4, false), b"a", &sealed).is_err());
    assert!(aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &stream_nonce(&PREFIX, 3, true), b"a", &sealed).is_err());
    assert!(aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &stream_nonce(&PREFIX, 3, false), b"a", &sealed).is_ok());
}
