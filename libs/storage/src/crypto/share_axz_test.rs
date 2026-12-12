//! The share manifest with the AZX header: the bytes it starts with, what it does to the size,
//! what refuses it, and that the manifests of the legacy form (magic `AZS1`) still open.

use super::*;

fn manifest() -> ShareManifest {
    ShareManifest {
        created: 1_791_619_200,
        expires: Some(1_791_619_200 + 3 * 24 * 3600),
        title: Some(String::from("For the accountant")),
        entries: Vec::new(),
    }
}

#[test]
fn a_manifest_starts_with_the_azx_header_of_its_share() {
    let key = ShareKey::generate().unwrap();
    let sealed = manifest().seal(&key).unwrap();
    assert_eq!(&sealed[..3], b"AZX");
    assert_eq!(sealed[3], 3, "kind: a file");
    assert_eq!(sealed[4], AXZ_VERSION);
    assert_eq!(u16::from_be_bytes([sealed[5], sealed[6]]), 3, "the strong suite");
    assert_eq!(sealed[7..23], key.id().0, "the share's id");
    assert_eq!(sealed[23], 0, "no flags");
    assert_eq!(ShareManifest::open(&sealed, &key).unwrap(), manifest());
}

#[test]
fn the_header_makes_a_manifest_19_bytes_longer_than_the_legacy_form() {
    let key = ShareKey::generate().unwrap();
    let new = manifest().seal(&key).unwrap();
    let legacy = manifest().seal_legacy(&key).unwrap();
    assert_eq!(&legacy[..4], MAGIC);
    assert_eq!(new.len(), legacy.len() + AXZ_HEADER_LEN - HEADER_LEN);
    assert_eq!(AXZ_HEADER_LEN - HEADER_LEN, 19);
}

#[test]
fn a_manifest_of_the_legacy_form_still_opens_and_only_with_its_key() {
    let key = ShareKey::generate().unwrap();
    let legacy = manifest().seal_legacy(&key).unwrap();
    assert_eq!(ShareManifest::open(&legacy, &key).unwrap(), manifest());
    assert!(matches!(
        ShareManifest::open(&legacy, &ShareKey::generate().unwrap()),
        Err(CryptoError::WrongKey)
    ));
    let mut newer = legacy.clone();
    newer[4] = 2;
    assert!(matches!(ShareManifest::open(&newer, &key), Err(CryptoError::Unsupported(_))));
}

#[test]
fn a_manifest_with_the_header_opens_only_with_its_key_and_unchanged() {
    let key = ShareKey::generate().unwrap();
    let sealed = manifest().seal(&key).unwrap();
    assert!(matches!(
        ShareManifest::open(&sealed, &ShareKey::generate().unwrap()),
        Err(CryptoError::WrongKey)
    ));
    // A byte of the nonce, of the sealed JSON and of the tag.
    for at in [AZX_LEN + 3, AZX_LEN + NONCE_LEN + 2, sealed.len() - 1] {
        let mut changed = sealed.clone();
        changed[at] ^= 1;
        assert!(ShareManifest::open(&changed, &key).is_err(), "byte {at}");
    }
    assert!(ShareManifest::open(&sealed[..AXZ_HEADER_LEN + 3], &key).is_err());
    assert!(ShareManifest::open(b"", &key).is_err());
}

#[test]
fn a_header_of_another_kind_suite_or_version_is_named_and_not_guessed() {
    let key = ShareKey::generate().unwrap();
    let sealed = manifest().seal(&key).unwrap();
    for (at, value, what) in [
        (3usize, 4u8, "a pack's kind"),
        (6, 2, "the hybrid-768 suite"),
        (4, 2, "a format version from the future"),
        (4, 0, "format version 0"),
    ] {
        let mut changed = sealed.clone();
        changed[at] = value;
        assert!(
            matches!(ShareManifest::open(&changed, &key), Err(CryptoError::Unsupported(_))),
            "{what}"
        );
    }
    let mut flag = sealed.clone();
    flag[23] = 1;
    assert!(matches!(ShareManifest::open(&flag, &key), Err(CryptoError::Damaged(_))));
}

#[test]
fn the_share_a_header_names_is_the_one_that_opens_it() {
    let key = ShareKey::generate().unwrap();
    let sealed = manifest().seal(&key).unwrap();
    let mut other_id = sealed.clone();
    other_id[7] ^= 1;
    assert!(matches!(ShareManifest::open(&other_id, &key), Err(CryptoError::WrongKey)));
    // The header is part of what is authenticated: a manifest of another share, with its own
    // header put over this one's, does not open either.
    let other = ShareKey::generate().unwrap();
    let theirs = manifest().seal(&other).unwrap();
    let mut mixed = sealed.clone();
    mixed[..AZX_LEN].copy_from_slice(&theirs[..AZX_LEN]);
    assert!(ShareManifest::open(&mixed, &key).is_err());
    assert!(ShareManifest::open(&mixed, &other).is_err());
}
