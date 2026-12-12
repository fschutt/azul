//! The password record: made, written, read, checked; a wrong password is false, a damaged text is refused.

use super::*;
use crate::rng::testing::SeqRng;

fn light_policy() -> Policy {
    let mut policy = Policy::strongest();
    policy.limits.min_new_kdf_memory_kib = 8;
    policy
}

const LIGHT: KdfCost = KdfCost { memory_kib: 64, passes: 1, lanes: 1 };

#[test]
fn a_record_checks_its_own_password_and_no_other() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(1, 64);
    let record = password_record_new(&policy, b"correct horse battery", &LIGHT, &mut rng).unwrap();
    assert!(password_record_verify(&policy, &record, b"correct horse battery").unwrap());
    assert!(!password_record_verify(&policy, &record, b"correct horse batterz").unwrap());
    assert!(!password_record_verify(&policy, &record, b"").unwrap());
}

#[test]
fn the_text_round_trips_and_names_suite_cost_salt_and_tag() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(7, 64);
    let record = password_record_new(&policy, b"a long enough password", &LIGHT, &mut rng).unwrap();
    let text = record.to_text();
    assert!(text.starts_with("azp1.3.64.1.1."), "{text}");
    assert_eq!(text.split('.').count(), 7);
    let back = PasswordRecord::parse(&text).unwrap();
    assert_eq!(back, record);
    assert_eq!(back.cost(), LIGHT);
    assert_eq!(back.suite(), crate::registry::SUITE_STRONG_1024);
    assert!(password_record_verify(&policy, &back, b"a long enough password").unwrap());
}

#[test]
fn the_stored_tag_is_neither_the_derived_key_nor_its_bare_hash() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(9, 64);
    let record = password_record_new(&policy, b"another password here", &LIGHT, &mut rng).unwrap();
    let key = password_hash(&policy, b"another password here", &record.salt, &LIGHT).unwrap();
    assert_ne!(&record.tag, key.expose());
    let bare = crate::hash::hash_role(crate::hash::HashRole::Keyed, key.expose());
    assert_ne!(record.tag.as_slice(), bare.bytes.as_slice(), "the tag has its own context");
    let other = crate::kdf::blake3_derive_key("another context", key.expose());
    assert_ne!(record.tag, *other);
    assert_eq!(record.tag, *crate::kdf::blake3_derive_key(RECORD_CONTEXT, key.expose()));
}

/// The text of a fixed salt, a fixed password and a light cost. A change of the format, the context
/// or the derivation changes it: that is a new version (`azp2`), not an edit of this string.
const GOLDEN: &str = "azp1.3.64.1.1.0102030405060708090a0b0c0d0e0f10.d38908b76d30c07856bc69d7fb7f72963f9e70eb3d8ee871ff6382934311dbcb";

#[test]
fn the_text_format_is_pinned_by_a_golden_string() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(1, 64);
    let record = password_record_new(&policy, b"correct horse battery", &LIGHT, &mut rng).unwrap();
    assert!(record.to_text().starts_with("azp1.3.64.1.1.0102030405060708090a0b0c0d0e0f10."), "{}", record.to_text());
    assert_eq!(record.to_text(), GOLDEN, "the text is {}", record.to_text());
}

#[test]
fn two_records_of_one_password_differ_by_their_salt() {
    let policy = light_policy();
    let mut a = SeqRng::counting(1, 64);
    let mut b = SeqRng::counting(2, 64);
    let first = password_record_new(&policy, b"same password twice", &LIGHT, &mut a).unwrap();
    let second = password_record_new(&policy, b"same password twice", &LIGHT, &mut b).unwrap();
    assert_ne!(first.to_text(), second.to_text());
}

#[test]
fn a_new_record_needs_the_floor_and_an_old_one_still_opens() {
    let strict = Policy::strongest();
    let mut rng = SeqRng::counting(3, 64);
    let err = password_record_new(&strict, b"a password long enough", &LIGHT, &mut rng).unwrap_err();
    assert!(matches!(err, CryptoError::CostOutOfRange { what: "kdf-memory-kib", .. }), "{err:?}");
    let light = light_policy();
    let mut rng = SeqRng::counting(3, 64);
    let record = password_record_new(&light, b"a password long enough", &LIGHT, &mut rng).unwrap();
    assert!(password_record_verify(&strict, &record, b"a password long enough").unwrap());
}

#[test]
fn an_unknown_suite_is_refused_when_the_text_is_read() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(5, 64);
    let text = password_record_new(&policy, b"a password long enough", &LIGHT, &mut rng).unwrap().to_text();
    assert_eq!(PasswordRecord::parse(&text.replacen(".3.", ".999.", 1)).unwrap_err(), CryptoError::UnknownSuite(999));
}

#[test]
fn the_reader_is_strict_about_shape() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(5, 64);
    let text = password_record_new(&policy, b"a password long enough", &LIGHT, &mut rng).unwrap().to_text();
    let bad = CryptoError::Malformed("password-record");
    assert_eq!(PasswordRecord::parse(&format!(" {text}")).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&format!("{text} ")).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.to_uppercase()).unwrap_err(), bad);
    let salt = text.split('.').nth(5).unwrap().to_string();
    assert_eq!(PasswordRecord::parse(&text.replacen(&salt, &salt.to_uppercase(), 1)).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.replacen(".64.", ".+64.", 1)).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.replacen(".64.", ".064.", 1)).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.replacen(".64.", ". 64.", 1)).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.replacen(".64.", "..", 1)).unwrap_err(), bad);
    let long = format!("{text}.{}", "0".repeat(RECORD_MAX_TEXT));
    assert_eq!(PasswordRecord::parse(&long).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&"a".repeat(RECORD_MAX_TEXT + 1)).unwrap_err(), bad);
}

#[test]
fn a_damaged_text_is_refused() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(5, 64);
    let text = password_record_new(&policy, b"a password long enough", &LIGHT, &mut rng).unwrap().to_text();
    let bad = CryptoError::Malformed("password-record");
    assert_eq!(PasswordRecord::parse("").unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.replacen("azp1", "azp2", 1)).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text[..text.len() - 2]).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&format!("{text}.00")).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.replacen(".3.", ".x.", 1)).unwrap_err(), bad);
    assert_eq!(PasswordRecord::parse(&text.replacen(".3.", ".70000.", 1)).unwrap_err(), bad);
}

#[test]
fn a_record_over_the_caps_and_a_huge_password_are_refused() {
    let policy = light_policy();
    let mut rng = SeqRng::counting(5, 64);
    let record = password_record_new(&policy, b"a password long enough", &LIGHT, &mut rng).unwrap();
    let hostile = PasswordRecord { cost: KdfCost { memory_kib: u32::MAX, passes: 1, lanes: 1 }, ..record.clone() };
    assert!(matches!(password_record_verify(&policy, &hostile, b"x").unwrap_err(), CryptoError::CostOutOfRange { .. }));
    let at_cap = vec![b'x'; RECORD_MAX_PASSWORD];
    assert!(password_record_verify(&policy, &record, &at_cap).is_ok());
    let long = vec![b'x'; RECORD_MAX_PASSWORD + 1];
    assert_eq!(
        password_record_verify(&policy, &record, &long).unwrap_err(),
        CryptoError::TooLarge { what: "password", len: RECORD_MAX_PASSWORD + 1, max: RECORD_MAX_PASSWORD }
    );
    let mut rng = SeqRng::counting(5, 64);
    assert!(matches!(password_record_new(&policy, &long, &LIGHT, &mut rng).unwrap_err(), CryptoError::TooLarge { .. }));
}
