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
