//! ES256 verification: the known answers of RFC 6979 appendix A.2.5 (NIST P-256 with SHA-256, the
//! signatures of the messages "sample" and "test"), the DER form, and the refusals.

use super::*;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

/// `0x04 || Ux || Uy` of the key pair of RFC 6979 A.2.5.
fn public() -> Vec<u8> {
    let mut key = vec![0x04];
    key.extend(hex("60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB6"));
    key.extend(hex("7903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299"));
    key
}

const SAMPLE_R: &str = "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716";
const SAMPLE_S: &str = "F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8";
const TEST_R: &str = "F1ABB023518351CD71D881567B1EA663ED3EFCF6C5132B354F28D3B0B7D38367";
const TEST_S: &str = "019F4113742A2B14BD25926B49C649155F267E60D3814B4C0CC84250E46F0083";

fn raw(r: &str, s: &str) -> Vec<u8> {
    let mut out = hex(r);
    out.extend(hex(s));
    out
}

/// The DER integer of a 32-byte number: leading zeros dropped, one zero added when the high bit is set.
fn der_integer(number: &[u8]) -> Vec<u8> {
    let mut digits: Vec<u8> = number.iter().copied().skip_while(|b| *b == 0).collect();
    if digits.first().is_none_or(|b| b & 0x80 != 0) {
        digits.insert(0, 0);
    }
    let mut out = vec![0x02, digits.len() as u8];
    out.extend(digits);
    out
}

fn der(r: &str, s: &str) -> Vec<u8> {
    let mut body = der_integer(&hex(r));
    body.extend(der_integer(&hex(s)));
    let mut out = vec![0x30, body.len() as u8];
    out.extend(body);
    out
}

#[test]
fn the_signatures_of_rfc_6979_a_2_5_verify() {
    assert!(es256_verify(&public(), b"sample", &raw(SAMPLE_R, SAMPLE_S)));
    assert!(es256_verify(&public(), b"test", &raw(TEST_R, TEST_S)));
}

#[test]
fn the_der_form_of_the_same_signatures_verifies() {
    let sample = der(SAMPLE_R, SAMPLE_S);
    assert_eq!(sample.len(), 2 + 2 + 33 + 2 + 33);
    assert!(es256_verify_der(&public(), b"sample", &sample));
    // "test" has an `s` that starts with 0x01: its integer needs no padding byte, so the form is 1 byte shorter.
    let test = der(TEST_R, TEST_S);
    assert_eq!(test.len(), 2 + 2 + 33 + 2 + 32);
    assert!(es256_verify_der(&public(), b"test", &test));
}

#[test]
fn another_message_or_a_changed_signature_does_not_verify() {
    let signature = raw(SAMPLE_R, SAMPLE_S);
    assert!(!es256_verify(&public(), b"sample!", &signature));
    assert!(!es256_verify(&public(), b"test", &signature));
    for position in [0, 31, 32, 63] {
        let mut changed = signature.clone();
        changed[position] ^= 1;
        assert!(!es256_verify(&public(), b"sample", &changed), "byte {position}");
    }
    let mut der_changed = der(SAMPLE_R, SAMPLE_S);
    let last = der_changed.len() - 1;
    der_changed[last] ^= 1;
    assert!(!es256_verify_der(&public(), b"sample", &der_changed));
}

#[test]
fn another_key_does_not_verify() {
    let mut other = public();
    other[1] ^= 1; // x changes: the point is almost surely not on the curve, and the key is refused
    assert!(!es256_verify(&other, b"sample", &raw(SAMPLE_R, SAMPLE_S)));
    let mut y = public();
    y[64] ^= 1;
    assert!(!es256_verify(&y, b"sample", &raw(SAMPLE_R, SAMPLE_S)));
}

#[test]
fn a_key_that_is_not_an_uncompressed_point_is_refused() {
    let signature = raw(SAMPLE_R, SAMPLE_S);
    let key = public();
    assert!(!es256_verify(&key[..64], b"sample", &signature));
    assert!(!es256_verify(&key[1..], b"sample", &signature));
    assert!(!es256_verify(&[], b"sample", &signature));
    let mut long = key.clone();
    long.push(0);
    assert!(!es256_verify(&long, b"sample", &signature));
    // The compressed form of the same point: 0x03 for an odd y, then x. One key has one form.
    let mut compressed = vec![0x03];
    compressed.extend_from_slice(&key[1..33]);
    assert!(!es256_verify(&compressed, b"sample", &signature));
    let mut wrong_tag = key.clone();
    wrong_tag[0] = 0x06;
    assert!(!es256_verify(&wrong_tag, b"sample", &signature));
    // The point at infinity and an all-zero point are no keys.
    assert!(!es256_verify(&[0u8; ES256_PUBLIC_LEN], b"sample", &signature));
}

#[test]
fn a_signature_of_the_wrong_shape_is_refused() {
    let signature = raw(SAMPLE_R, SAMPLE_S);
    assert!(!es256_verify(&public(), b"sample", &signature[..63]));
    let mut long = signature.clone();
    long.push(0);
    assert!(!es256_verify(&public(), b"sample", &long));
    assert!(!es256_verify(&public(), b"sample", &[]));
    // r = 0 and s = 0 are out of range.
    assert!(!es256_verify(&public(), b"sample", &[0u8; 64]));
    let mut zero_r = signature.clone();
    zero_r[..32].fill(0);
    assert!(!es256_verify(&public(), b"sample", &zero_r));
    // r equal to the order of the curve is out of range.
    let mut order_r = signature.clone();
    order_r[..32].copy_from_slice(&hex("FFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551"));
    assert!(!es256_verify(&public(), b"sample", &order_r));
}

#[test]
fn a_der_signature_of_the_wrong_shape_is_refused() {
    let good = der(SAMPLE_R, SAMPLE_S);
    assert!(es256_verify_der(&public(), b"sample", &good));
    // trailing bytes after the sequence
    let mut trailing = good.clone();
    trailing.push(0);
    assert!(!es256_verify_der(&public(), b"sample", &trailing));
    // a truncated sequence
    assert!(!es256_verify_der(&public(), b"sample", &good[..good.len() - 1]));
    assert!(!es256_verify_der(&public(), b"sample", &[]));
    // longer than any DER signature of this curve
    assert!(!es256_verify_der(&public(), b"sample", &[0x30; ES256_DER_SIGNATURE_MAX_LEN + 1]));
    // the raw form is no DER form
    assert!(!es256_verify_der(&public(), b"sample", &raw(SAMPLE_R, SAMPLE_S)));
    // a non-minimal integer: an extra zero in front of `r` that does not need one
    let mut padded = vec![0x30, 0x47, 0x02, 0x22, 0x00, 0x00];
    padded.extend(hex(SAMPLE_R));
    padded.extend(der_integer(&hex(SAMPLE_S)));
    assert!(!es256_verify_der(&public(), b"sample", &padded));
}

/// The private key of RFC 6979 A.2.5.
const SECRET: &str = "C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721";
const ORDER: &str = "FFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551";

/// `n - s` for 32-byte big-endian numbers: the other form of a signature (the low-S form of a high `s`, and back).
fn other_s(s: &[u8]) -> Vec<u8> {
    let order = hex(ORDER);
    let mut out = vec![0u8; 32];
    let mut borrow = 0i16;
    for i in (0..32).rev() {
        let mut digit = i16::from(order[i]) - i16::from(s[i]) - borrow;
        borrow = i16::from(digit < 0);
        if digit < 0 {
            digit += 256;
        }
        out[i] = digit as u8;
    }
    out
}

fn same_signature(found: &[u8], r: &str, s: &str) -> bool {
    found[..32] == hex(r)[..] && (found[32..] == hex(s)[..] || found[32..] == other_s(&hex(s))[..])
}

#[test]
fn the_key_of_rfc_6979_a_2_5_has_its_public_key_and_signs_the_known_answers() {
    let key = Es256Key::from_secret(&hex(SECRET)).unwrap();
    assert_eq!(key.public_sec1().as_slice(), public().as_slice());
    assert_eq!(key.secret().expose().as_slice(), hex(SECRET).as_slice());
    let sample = key.sign(b"sample").unwrap();
    let test = key.sign(b"test").unwrap();
    assert!(same_signature(&sample, SAMPLE_R, SAMPLE_S), "{sample:02x?}");
    assert!(same_signature(&test, TEST_R, TEST_S), "{test:02x?}");
    assert!(es256_verify(&public(), b"sample", &sample));
    assert!(es256_verify(&public(), b"test", &test));
    assert_eq!(key.sign(b"sample").unwrap(), sample, "the same key and message give the same signature");
    assert_ne!(sample, test);
}

#[test]
fn a_key_is_made_from_the_random_source_and_its_signatures_verify() {
    use crate::rng::testing::SeqRng;
    let key = Es256Key::generate(&mut SeqRng::counting(1, 64)).unwrap();
    let again = Es256Key::from_secret(key.secret().expose()).unwrap();
    assert_eq!(key.public_sec1(), again.public_sec1());
    let signature = key.sign(b"a message").unwrap();
    assert!(es256_verify(key.public_sec1(), b"a message", &signature));
    assert!(!es256_verify(key.public_sec1(), b"another message", &signature));
    let other = Es256Key::generate(&mut SeqRng::counting(100, 64)).unwrap();
    assert_ne!(key.public_sec1(), other.public_sec1());
    assert!(!es256_verify(other.public_sec1(), b"a message", &signature));
    assert_eq!(format!("{key:?}"), "Es256Key(..)");
}

#[test]
fn a_failing_random_source_makes_no_key_and_a_scalar_out_of_range_is_drawn_again() {
    use crate::{error::CryptoError, rng::testing::SeqRng};
    assert_eq!(Es256Key::generate(&mut SeqRng::new(&[])).unwrap_err(), CryptoError::Rng);
    // The first 32 bytes are zero (no key), the next 32 are the key of RFC 6979.
    let mut stream = vec![0u8; 32];
    stream.extend(hex(SECRET));
    let key = Es256Key::generate(&mut SeqRng::new(&stream)).unwrap();
    assert_eq!(key.public_sec1().as_slice(), public().as_slice());
    // Eight scalars in a row that are no keys.
    let mut zeros = Vec::new();
    for _ in 0..8 {
        zeros.extend(vec![0u8; 32]);
    }
    assert_eq!(Es256Key::generate(&mut SeqRng::new(&zeros)).unwrap_err(), CryptoError::Rng);
}

#[test]
fn a_secret_that_is_no_scalar_is_refused() {
    use crate::error::CryptoError;
    assert_eq!(Es256Key::from_secret(&[]).unwrap_err(), CryptoError::BadKey("es256-secret-length"));
    assert_eq!(Es256Key::from_secret(&[1u8; 31]).unwrap_err(), CryptoError::BadKey("es256-secret-length"));
    assert_eq!(Es256Key::from_secret(&[1u8; 33]).unwrap_err(), CryptoError::BadKey("es256-secret-length"));
    assert_eq!(Es256Key::from_secret(&[0u8; 32]).unwrap_err(), CryptoError::BadKey("es256-secret"));
    assert_eq!(Es256Key::from_secret(&hex(ORDER)).unwrap_err(), CryptoError::BadKey("es256-secret"));
    assert_eq!(Es256Key::from_secret(&[0xff; 32]).unwrap_err(), CryptoError::BadKey("es256-secret"));
}

#[test]
fn a_signature_as_der_is_what_the_verifier_of_the_der_form_reads() {
    let key = Es256Key::from_secret(&hex(SECRET)).unwrap();
    for message in [&b"sample"[..], b"test", b"another", b""] {
        let signature = key.sign(message).unwrap();
        let der = es256_signature_to_der(&signature).unwrap();
        assert!(es256_verify_der(&public(), message, &der), "{message:?}");
        assert!(der.len() <= ES256_DER_SIGNATURE_MAX_LEN);
    }
    assert_eq!(es256_signature_to_der(&raw(SAMPLE_R, SAMPLE_S)).unwrap(), der(SAMPLE_R, SAMPLE_S));
    assert_eq!(es256_signature_to_der(&raw(TEST_R, TEST_S)).unwrap(), der(TEST_R, TEST_S));
    assert_eq!(es256_signature_to_der(&[0u8; 63]), None);
    assert_eq!(es256_signature_to_der(&[0u8; 65]), None);
}

#[test]
fn the_signing_key_of_p256_is_wiped_when_it_is_dropped_with_the_features_of_the_lock() {
    // Compiles only when `SigningKey` is `ZeroizeOnDrop`: a key that stays in memory after its drop is a build that does not run.
    fn needs<T: zeroize::ZeroizeOnDrop>() {}
    needs::<p256::ecdsa::SigningKey>();
    // `Secret` wipes too, and `Es256Key::secret` is one.
    needs::<Secret<ES256_SECRET_LEN>>();
}

#[test]
fn a_public_key_is_an_uncompressed_point_on_the_curve() {
    let key = Es256Key::from_secret(&[7u8; ES256_SECRET_LEN]).unwrap();
    let public = key.public_sec1();
    assert!(es256_public_check(public));
    let mut off_the_curve = *public;
    off_the_curve[64] ^= 1;
    let mut compressed = public[..33].to_vec();
    compressed[0] = 0x02 | (public[64] & 1);
    for bad in [&off_the_curve[..], &compressed, &public[..64], &[], &[0u8; 65], &[4u8; 65]] {
        assert!(!es256_public_check(bad), "{} bytes", bad.len());
    }
}
