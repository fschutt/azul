//! The member wrap of file version 2 (suite 3) and the member key that opens it, and the reading
//! of file version 1. Every key in this file is a test key: made here, thrown away, used nowhere.

use super::*;
use crate::meta::MemoryBucket;
use azul_crypto::{
    header::HEADER_BYTES,
    kem::kem_public_len,
    registry::{SUITE_CLASSIC, SUITE_HYBRID_768},
    seal::suite_of,
};

const DRIVE: &str = "d_member_wrap_v2";

/// 32 bytes counting up from `from`.
fn counting(from: u8) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = from.wrapping_add(i as u8);
    }
    out
}

fn drive_key(from: u8) -> DriveKey {
    DriveKey::from_bytes(counting(from))
}

/// The text of a key file as `serde_json` reads it, changed by `edit`, written again.
fn edited(file: &[u8], edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) -> Vec<u8> {
    let mut value: serde_json::Value = serde_json::from_slice(file).unwrap();
    edit(value.as_object_mut().unwrap());
    serde_json::to_vec_pretty(&value).unwrap()
}

fn unsupported(error: &CryptoError) -> &str {
    match error {
        CryptoError::Unsupported(why) => why,
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

fn damaged_text(error: &CryptoError) -> &str {
    match error {
        CryptoError::Damaged(why) => why,
        other => panic!("expected Damaged, got {other:?}"),
    }
}

// ---- the files the program that wrote version 1 made -------------------------------------------

/// Two key files of version 1 as `MemberWrap::to_bytes` wrote them on 2026-12-09 (before the member
/// wrap moved to suite 3), with the test secrets and drive keys they were made from: the secret
/// counts up from 0x20 (and from 0x60), the drive key from 0x40 (and from 0x80).
const GOLDEN_ONE: &str = r##"{
  "format": "azlin-drive-key",
  "version": 1,
  "kind": "member",
  "member": "8767fb297986819be5e0246d1e429b07",
  "drive_key_id": "7e61dc619afae7573a8f5950ba1e6842",
  "ephemeral": "c05e88c6943baf8e7409b032eb7e5eb23c37bc3a5364f1c0f598dd877c151564",
  "nonce": "fed3d29af4ccb6357b34d913daa1d1dcaed6b9246d4f7bce",
  "sealed": "cc284c6b7bf2791f9d776246b5c69b0edc24573c413cba9e36b41e15a10c8ba023e1e45e030d1e1d706898f19557c634"
}
"##;

const GOLDEN_TWO: &str = r##"{
  "format": "azlin-drive-key",
  "version": 1,
  "kind": "member",
  "member": "laptop-1",
  "drive_key_id": "10367fa54cde94bacdcc7221a860b842",
  "ephemeral": "df54140b5e6f4e7885419b69611ec250c324a3c1d27fa598600bc1f77c8e256e",
  "nonce": "6457c31563add1442fe62f6e212d8e086624430b8c9d36a5",
  "sealed": "29fa19cb8c0f60533ec240aebd58f9bd576eddd1f40f2dbcd6a1cd65141e2990b8cc12d4d57b397f0e2b95722a030a38"
}
"##;

/// `(file, secret starts at, drive key starts at, drive, member)`.
const GOLDENS: [(&str, u8, u8, &str, &str); 2] = [
    (GOLDEN_ONE, 0x20, 0x40, "drive-golden-1", "8767fb297986819be5e0246d1e429b07"),
    (GOLDEN_TWO, 0x60, 0x80, "drive-golden-2", "laptop-1"),
];

#[test]
fn the_files_of_the_old_program_parse_open_and_write_back_byte_for_byte() {
    for (file, secret_from, key_from, drive, member) in GOLDENS {
        let wrap = MemberWrap::parse(file.as_bytes()).unwrap();
        assert_eq!(wrap.version(), 1, "{drive}");
        assert_eq!(wrap.member, member);
        assert!(wrap.envelope.is_none());
        let secret = MemberSecret::from_bytes(counting(secret_from));
        assert_eq!(wrap.open(drive, &secret).unwrap(), drive_key(key_from), "{drive}");
        // A device that has the key of before opens it with the key it keeps in the keyring.
        let key = MemberKey::from_legacy(MemberSecret::from_bytes(counting(secret_from)));
        assert_eq!(wrap.open(drive, &key).unwrap(), drive_key(key_from), "{drive}");
        assert_eq!(wrap.open("another-drive", &secret), Err(CryptoError::WrongKey));
        assert_eq!(wrap.to_bytes(), file.as_bytes(), "{drive}: written back as it was");
    }
}

#[test]
fn the_member_id_of_the_old_program_is_the_id_a_key_of_before_keeps() {
    let key = MemberKey::from_legacy(MemberSecret::from_bytes(counting(0x20)));
    assert_eq!(key.id(), "8767fb297986819be5e0246d1e429b07");
    assert!(key.has_legacy_key());
    assert!(!key.has_strong_key());
}

#[test]
fn a_key_with_no_x25519_part_does_not_open_a_file_of_version_1_and_says_why() {
    let wrap = MemberWrap::parse(GOLDEN_ONE.as_bytes()).unwrap();
    let key = MemberKey::generate().unwrap();
    assert!(unsupported(&wrap.open(DRIVE, &key).unwrap_err()).contains("version 1"));
}

// ---- file version 2 ----------------------------------------------------------------------------

#[test]
fn a_new_member_key_is_a_suite_3_key_of_the_sizes_the_suite_table_gives() {
    let key = MemberKey::generate().unwrap();
    assert!(key.has_strong_key());
    assert!(!key.has_legacy_key());
    let public = key.public();
    let strong = public.strong_key().unwrap();
    assert_eq!(strong.suite, SUITE_STRONG_1024);
    assert_eq!(strong.bytes.len(), kem_public_len(SUITE_STRONG_1024).unwrap());
    assert_eq!(strong.bytes.len(), 1665, "P-384 (97) and ML-KEM-1024 (1568)");
    assert_eq!(kem_secret_len(SUITE_STRONG_1024).unwrap(), 48 + 64);
    // The keyring's bytes: the suite's id, then the seeds.
    let bytes = key.to_bytes();
    assert_eq!(bytes.len(), 2 + 48 + 64);
    assert_eq!(&bytes[..2], &[0x00, 0x03]);
    // The id is the public key's id (32 hex digits), and nothing but a hash of the public key.
    assert_eq!(key.id(), strong.key_id().to_hex());
    assert_eq!(key.id().len(), 32);
    assert_eq!(public.id(), key.id());
    assert_eq!(format!("{key:?}"), "MemberKey(***)");
    assert_ne!(MemberKey::generate().unwrap().id(), key.id());
}

#[test]
fn a_member_wrap_of_version_2_is_an_envelope_of_suite_3_in_a_small_json_file() {
    let key = MemberKey::generate().unwrap();
    let drive_key = drive_key(7);
    let wrap = MemberWrap::seal(&drive_key, DRIVE, key.id(), &key.public()).unwrap();
    assert_eq!(wrap.version(), 2);
    assert_eq!(wrap.drive_key_id, drive_key.id());
    let envelope = wrap.envelope.clone().unwrap();
    // 24 (header) + 97 + 1568 (the two encapsulations) + 24 (nonce) + 4 (length) + 32 + 16 (key and tag).
    assert_eq!(envelope.len(), 1765);
    assert_eq!(suite_of(&envelope).unwrap().0, SUITE_STRONG_1024);
    let bytes = wrap.to_bytes();
    assert!((3_600..4_096).contains(&bytes.len()), "the file has {} bytes", bytes.len());
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.contains("\"format\": \"azlin-drive-key\""), "{text}");
    assert!(text.contains("\"version\": 2"), "{text}");
    assert!(text.contains("\"suite\": 3"), "{text}");
    for old in ["\"ephemeral\"", "\"nonce\"", "\"sealed\""] {
        assert!(!text.contains(old), "a file of version 2 has no {old}");
    }
    assert!(!text.contains(&to_hex(drive_key.as_bytes())), "the drive key is not in the file");
    let parsed = MemberWrap::parse(&bytes).unwrap();
    assert_eq!(parsed, wrap);
    assert_eq!(parsed.open(DRIVE, &key).unwrap(), drive_key);
    // A second wrap of the same key is another envelope.
    let second = MemberWrap::seal(&drive_key, DRIVE, key.id(), &key.public()).unwrap();
    assert_ne!(second.envelope, wrap.envelope);
}

#[test]
fn a_wrap_of_version_2_opens_for_nothing_but_its_key_drive_member_and_key_id() {
    let key = MemberKey::generate().unwrap();
    let other = MemberKey::generate().unwrap();
    let drive_key = drive_key(9);
    let wrap = MemberWrap::seal(&drive_key, DRIVE, key.id(), &key.public()).unwrap();
    assert_eq!(wrap.open(DRIVE, &other), Err(CryptoError::WrongKey));
    assert_eq!(wrap.open("another-drive", &key), Err(CryptoError::WrongKey));
    let mut renamed = wrap.clone();
    renamed.member = String::from("mallory");
    assert_eq!(renamed.open(DRIVE, &key), Err(CryptoError::WrongKey));
    let mut relabelled = wrap.clone();
    relabelled.drive_key_id = self::drive_key(10).id();
    assert_eq!(relabelled.open(DRIVE, &key), Err(CryptoError::WrongKey));
    // A join code's secret is no member key either.
    assert_eq!(wrap.open(DRIVE, &MemberSecret::generate().unwrap()), Err(CryptoError::WrongKey));
}

#[test]
fn a_changed_byte_anywhere_in_the_envelope_is_refused() {
    let key = MemberKey::generate().unwrap();
    let wrap = MemberWrap::seal(&drive_key(9), DRIVE, key.id(), &key.public()).unwrap();
    let envelope = wrap.envelope.clone().unwrap();
    assert!(wrap.open(DRIVE, &key).is_ok());
    for at in (0..envelope.len()).step_by(37).chain([envelope.len() - 1]) {
        let mut flipped = wrap.clone();
        let mut bytes = envelope.clone();
        bytes[at] ^= 0x01;
        flipped.envelope = Some(bytes);
        assert!(flipped.open(DRIVE, &key).is_err(), "byte {at}");
    }
    let mut cut = wrap.clone();
    cut.envelope = Some(envelope[..envelope.len() - 1].to_vec());
    assert!(cut.open(DRIVE, &key).is_err());
}

#[test]
fn a_wrap_to_a_key_with_no_suite_3_part_is_refused_and_says_so() {
    let before = MemberKey::from_legacy(MemberSecret::generate().unwrap());
    let error = MemberWrap::seal(&drive_key(1), DRIVE, before.id(), &before.public()).unwrap_err();
    assert!(unsupported(&error).contains("no suite 3 key yet"), "{error:?}");
    // With a suite 3 key made, it seals, under the id it had.
    let id = before.id().to_string();
    let after = before.with_strong_key().unwrap();
    assert_eq!(after.id(), id);
    let wrap = MemberWrap::seal(&drive_key(1), DRIVE, &id, &after.public()).unwrap();
    assert_eq!(wrap.open(DRIVE, &after).unwrap(), drive_key(1));
    // And the key of before is dropped when nothing needs it.
    let strong_only = after.without_legacy_key();
    assert!(!strong_only.has_legacy_key());
    assert_eq!(strong_only.id(), id);
    assert_eq!(wrap.open(DRIVE, &strong_only).unwrap(), drive_key(1));
}

#[test]
fn a_member_id_that_is_no_file_name_is_refused_before_anything_is_sealed() {
    let key = MemberKey::generate().unwrap();
    let long = "a".repeat(65);
    for bad in ["", "Alice", "../x", "a/b", "recovery", long.as_str()] {
        assert!(MemberWrap::seal(&drive_key(1), DRIVE, bad, &key.public()).is_err(), "{bad}");
    }
}

// ---- the key as the keyring keeps it -----------------------------------------------------------

#[test]
fn a_member_key_comes_back_from_the_keyring_as_it_was_stored() {
    let strong = MemberKey::generate().unwrap();
    let back = MemberKey::from_bytes(&strong.to_bytes(), None).unwrap();
    assert_eq!(back.id(), strong.id());
    assert_eq!(back.public(), strong.public());
    assert!(!back.has_legacy_key());
    // With the key of before beside it: 2 + 112 + 32 bytes, and the id the device had.
    let legacy = MemberSecret::generate().unwrap();
    let legacy_id = legacy.public().id();
    let both = MemberKey::from_legacy(legacy).with_strong_key().unwrap();
    let bytes = both.to_bytes();
    assert_eq!(bytes.len(), 2 + 112 + 32);
    let back = MemberKey::from_bytes(&bytes, None).unwrap();
    assert!(back.has_legacy_key() && back.has_strong_key());
    assert_eq!(back.id(), legacy_id, "the id of the key of before is the one a key with both keeps");
    assert_eq!(back.public(), both.public());
    // The keyring's own word for the id wins (the device kept it when the key of before was dropped).
    let dropped = both.without_legacy_key();
    let kept = MemberKey::from_bytes(&dropped.to_bytes(), Some(&legacy_id)).unwrap();
    assert_eq!(kept.id(), legacy_id);
    assert!(!kept.has_legacy_key());
    assert_ne!(MemberKey::from_bytes(&dropped.to_bytes(), None).unwrap().id(), legacy_id);
}

#[test]
fn an_old_entry_of_32_bytes_is_the_x25519_key_of_before_and_is_written_back_as_it_was() {
    let secret = MemberSecret::generate().unwrap();
    let old = *secret.to_bytes();
    let key = MemberKey::from_bytes(&old, None).unwrap();
    assert!(key.has_legacy_key());
    assert!(!key.has_strong_key());
    assert_eq!(key.id(), secret.public().id());
    assert_eq!(key.to_bytes().as_slice(), &old[..], "no program rewrites it before it has a suite 3 key");
}

#[test]
fn a_keyring_entry_of_a_length_no_suite_gives_is_damaged_not_a_key() {
    let good = MemberKey::from_legacy(MemberSecret::generate().unwrap()).with_strong_key().unwrap().to_bytes();
    assert_eq!(good.len(), 2 + 112 + 32);
    for len in [0usize, 1, 2, 3, 31, 33, 100, 113, 115, 145, 147, 400] {
        let bytes: Vec<u8> = good.iter().copied().cycle().take(len).collect();
        let error = MemberKey::from_bytes(&bytes, None).err().unwrap_or_else(|| panic!("{len} bytes were read as a key"));
        assert!(matches!(error, CryptoError::Damaged(_)), "{len}: {error:?}");
    }
    // The right length, a secret that is no key (P-384 has no zero scalar).
    let mut zero = vec![0x00, 0x03];
    zero.extend_from_slice(&[0u8; 112]);
    let error = MemberKey::from_bytes(&zero, None).err().unwrap();
    assert!(damaged_text(&error).contains("crypto-bad-key"), "{error:?}");
}

#[test]
fn a_keyring_entry_of_a_suite_this_build_does_not_use_names_the_suite() {
    let mut other = vec![0x00, 0x63];
    other.extend_from_slice(&[7u8; 112]);
    let error = MemberKey::from_bytes(&other, None).err().unwrap();
    assert!(unsupported(&error).contains("99"), "{error:?}");
    // Another suite of the registry is no member suite either.
    for suite in [SUITE_CLASSIC, SUITE_HYBRID_768] {
        let mut bytes = suite.0.to_be_bytes().to_vec();
        bytes.extend_from_slice(&[7u8; 112]);
        assert!(matches!(MemberKey::from_bytes(&bytes, None), Err(CryptoError::Unsupported(_))), "suite {suite}");
    }
    // An id that is no member id is refused with the entry.
    let key = MemberKey::generate().unwrap();
    assert!(MemberKey::from_bytes(&key.to_bytes(), Some("Not A Member")).is_err());
}

// ---- a join code's secret ----------------------------------------------------------------------

#[test]
fn the_32_bytes_of_a_join_code_name_one_suite_3_key_and_open_both_versions() {
    let invite = MemberSecret::generate().unwrap();
    let again = MemberSecret::from_bytes(*invite.to_bytes());
    let key = MemberKey::of_invite(&invite).unwrap();
    assert_eq!(key.public(), MemberKey::of_invite(&again).unwrap().public(), "the same bytes, the same key");
    assert_ne!(key.public(), MemberKey::of_invite(&MemberSecret::generate().unwrap()).unwrap().public());
    assert_eq!(key.id(), invite.public().id(), "the invite keeps the name it had");
    let drive_key = drive_key(3);
    let name = format!("{INVITE_PREFIX}{}", key.id());
    // Version 2: sealed to the key the code names, opened with the code's secret or with the key.
    let wrap = MemberWrap::seal(&drive_key, DRIVE, &name, &key.public()).unwrap();
    assert_eq!(wrap.version(), 2);
    assert_eq!(wrap.open(DRIVE, &invite).unwrap(), drive_key);
    assert_eq!(wrap.open(DRIVE, &key).unwrap(), drive_key);
    assert_eq!(wrap.open(DRIVE, &MemberSecret::generate().unwrap()), Err(CryptoError::WrongKey));
    // Version 1, from a program of before: the same code opens it.
    let old = MemberWrap::seal(&drive_key, DRIVE, &name, &invite.public()).unwrap();
    assert_eq!(old.version(), 1);
    assert_eq!(old.open(DRIVE, &invite).unwrap(), drive_key);
    assert_eq!(old.open(DRIVE, &key).unwrap(), drive_key);
}

// ---- the key file ------------------------------------------------------------------------------

fn a_file_of_version_2() -> Vec<u8> {
    let key = MemberKey::generate().unwrap();
    MemberWrap::seal(&drive_key(5), DRIVE, key.id(), &key.public()).unwrap().to_bytes()
}

#[test]
fn a_key_file_is_read_by_its_version_and_every_other_version_is_unsupported() {
    let file = a_file_of_version_2();
    assert_eq!(MemberWrap::parse(&file).unwrap().version(), 2);
    for version in [0, 3, 4, 99] {
        let changed = edited(&file, |f| {
            f.insert("version".into(), serde_json::json!(version));
        });
        let error = MemberWrap::parse(&changed).unwrap_err();
        assert!(unsupported(&error).contains(&format!("version {version}")), "{error:?}");
    }
}

#[test]
fn the_fields_of_one_version_in_a_file_of_the_other_make_it_damaged() {
    let file = a_file_of_version_2();
    for field in ["ephemeral", "nonce", "sealed"] {
        let mixed = edited(&file, |f| {
            f.insert(field.into(), "00".into());
        });
        assert!(matches!(MemberWrap::parse(&mixed), Err(CryptoError::Damaged(_))), "{field}");
    }
    let without = edited(&file, |f| {
        f.remove("envelope");
    });
    assert!(damaged_text(&MemberWrap::parse(&without).unwrap_err()).contains("envelope"));
    for field in ["envelope", "suite"] {
        let value = if field == "suite" { serde_json::json!(3) } else { serde_json::json!("00") };
        let mixed = edited(GOLDEN_ONE.as_bytes(), |f| {
            f.insert(field.into(), value);
        });
        assert!(matches!(MemberWrap::parse(&mixed), Err(CryptoError::Damaged(_))), "{field}");
    }
    let wrong_suite = edited(&file, |f| {
        f.insert("suite".into(), serde_json::json!(2));
    });
    assert!(damaged_text(&MemberWrap::parse(&wrong_suite).unwrap_err()).contains("suite"));
    let bad_hex = edited(&file, |f| {
        f.insert("envelope".into(), "zz".into());
    });
    assert!(matches!(MemberWrap::parse(&bad_hex), Err(CryptoError::Damaged(_))));
    for (field, value) in [("kind", "recovery"), ("format", "something else"), ("drive_key_id", "12")] {
        let changed = edited(&file, |f| {
            f.insert(field.into(), value.into());
        });
        assert!(matches!(MemberWrap::parse(&changed), Err(CryptoError::Damaged(_))), "{field}");
    }
    let upper = edited(&file, |f| {
        f.insert("member".into(), "UPPER".into());
    });
    assert!(MemberWrap::parse(&upper).is_err());
}

#[test]
fn a_file_cut_anywhere_is_refused_and_never_panics() {
    let file = a_file_of_version_2();
    // Without its last line break the file is still whole JSON, so the cuts stop one byte short.
    for len in 0..file.len() - 1 {
        assert!(MemberWrap::parse(&file[..len]).is_err(), "{len} bytes");
    }
    assert!(MemberWrap::parse(&file).is_ok());
    for len in 0..GOLDEN_ONE.len() - 1 {
        assert!(MemberWrap::parse(&GOLDEN_ONE.as_bytes()[..len]).is_err(), "{len} bytes");
    }
}

#[test]
fn an_envelope_over_its_cap_is_refused_with_the_numbers_before_it_is_decoded() {
    let file = |bytes: usize| {
        format!(
            "{{\"format\":\"azlin-drive-key\",\"version\":2,\"kind\":\"member\",\"member\":\"m1\",\
             \"drive_key_id\":\"{}\",\"envelope\":\"{}\"}}",
            "00".repeat(16),
            "ab".repeat(bytes)
        )
        .into_bytes()
    };
    let error = MemberWrap::parse(&file(MEMBER_ENVELOPE_MAX + 1)).unwrap_err();
    let text = damaged_text(&error);
    assert!(text.contains(&format!("{} bytes", MEMBER_ENVELOPE_MAX + 1)), "{text}");
    assert!(text.contains(&format!("over the cap of {MEMBER_ENVELOPE_MAX}")), "{text}");
    // At the cap it is the header that fails, not the cap.
    let error = MemberWrap::parse(&file(MEMBER_ENVELOPE_MAX)).unwrap_err();
    assert!(!damaged_text(&error).contains("over the cap"), "{error:?}");
    assert!(damaged_text(&error).contains("envelope-magic"), "{error:?}");
    // The cap holds a wrap of suite 3 with room for the ones of the strongest suites.
    let max = std::hint::black_box(MEMBER_ENVELOPE_MAX);
    assert!(max > 10 * 1765);
    assert!(2 * max + 1024 <= 64 * 1024, "the key file's own cap (64 KiB) holds the biggest envelope");
}

#[test]
fn a_context_over_its_cap_is_an_error_with_the_numbers_not_a_panic() {
    let key = MemberKey::generate().unwrap();
    let error = MemberWrap::seal(&drive_key(1), &"d".repeat(5_000), "m1", &key.public()).unwrap_err();
    let text = damaged_text(&error);
    assert!(text.contains("crypto-too-large"), "{text}");
    assert!(text.contains("context"), "{text}");
}

#[test]
fn a_key_file_over_the_key_file_cap_is_refused_by_the_read() {
    let bucket = MemoryBucket::new();
    let file = member_key_file("m1").unwrap();
    bucket.put(&file, &vec![b' '; (64 << 10) + 1]).unwrap();
    assert!(load_member_wrap(&bucket, "m1").is_err());
    // A key file of suite 3 is a small part of the cap.
    let bytes = a_file_of_version_2();
    assert!(bytes.len() * 10 < 64 << 10, "{} bytes", bytes.len());
}

#[test]
fn a_file_of_a_suite_this_build_does_not_know_parses_and_is_refused_at_the_open_with_the_number() {
    let key = MemberKey::generate().unwrap();
    let wrap = MemberWrap::seal(&drive_key(5), DRIVE, key.id(), &key.public()).unwrap();
    let mut bytes = wrap.envelope.clone().unwrap();
    assert!(bytes.len() > HEADER_BYTES);
    // The suite is bytes 5 and 6 of the header (big endian).
    bytes[5] = 0x00;
    bytes[6] = 0x63;
    let unknown = MemberWrap { envelope: Some(bytes), ..wrap };
    let reread = MemberWrap::parse(&unknown.to_bytes()).unwrap();
    assert_eq!(reread, unknown);
    let error = reread.open(DRIVE, &key).unwrap_err();
    let text = unsupported(&error);
    assert!(text.contains("crypto-unknown-suite"), "{text}");
    assert!(text.contains("99"), "{text}");
}

#[test]
fn the_errors_of_azul_crypto_keep_their_meaning_in_this_module() {
    assert_eq!(suite_error(SuiteError::AuthFailed), CryptoError::WrongKey);
    assert_eq!(suite_error(SuiteError::WrongKey), CryptoError::WrongKey);
    assert_eq!(suite_error(SuiteError::Rng), CryptoError::Random);
    assert!(unsupported(&suite_error(SuiteError::UnknownSuite(9))).contains("crypto-unknown-suite suite=9"));
    assert!(matches!(suite_error(SuiteError::Malformed("envelope-short")), CryptoError::Damaged(_)));
    assert!(matches!(suite_error(SuiteError::BadKey("p384-public")), CryptoError::Damaged(_)));
    assert!(matches!(
        suite_error(SuiteError::TooLarge { what: "context", len: 5, max: 4 }),
        CryptoError::Damaged(_)
    ));
}

// ---- the files in a bucket ---------------------------------------------------------------------

#[test]
fn a_wrap_of_version_2_goes_through_the_bucket_and_load_member_wraps_lists_both_versions() {
    let bucket = MemoryBucket::new();
    let key = MemberKey::generate().unwrap();
    let wrap = MemberWrap::seal(&drive_key(5), DRIVE, key.id(), &key.public()).unwrap();
    store_member_wrap(&bucket, &wrap).unwrap();
    assert_eq!(load_member_wrap(&bucket, key.id()).unwrap(), wrap);
    // And a file of version 1 beside it, as an old program left it.
    let old = MemberWrap::parse(GOLDEN_ONE.as_bytes()).unwrap();
    store_member_wrap(&bucket, &old).unwrap();
    let all = load_member_wraps(&bucket).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[&old.member], GOLDEN_ONE.as_bytes());
    assert_eq!(all[key.id()], wrap.to_bytes());
}
