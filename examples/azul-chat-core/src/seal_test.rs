use super::*;

fn key(secret: &[u8]) -> SealKey {
    SealKey::derive(secret, "azchat/test/v1").unwrap()
}

#[test]
fn a_blob_opens_with_its_key_and_its_place_and_nowhere_else() {
    let k = key(b"device secret");
    let blob = seal(&k, "chat/room/dev/00000001.seg", b"hello").unwrap();
    assert_eq!(&blob[..3], b"AZX");
    assert!(!blob.windows(5).any(|w| w == b"hello"), "the text is not in the blob");
    assert_eq!(open(&k, "chat/room/dev/00000001.seg", &blob).unwrap(), b"hello");
    assert!(open(&k, "chat/room/dev/00000002.seg", &blob).is_err(), "moved to another place");
    assert!(matches!(open(&key(b"another device"), "chat/room/dev/00000001.seg", &blob), Err(SealError::OtherKey)));
}

#[test]
fn a_changed_byte_a_short_blob_and_a_newer_format_are_refused() {
    let k = key(b"s");
    let blob = seal(&k, "c", b"data").unwrap();
    let mut changed = blob.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert!(open(&k, "c", &changed).is_err());
    assert!(open(&k, "c", &blob[..10]).is_err());
    let mut newer = blob.clone();
    newer[4] = FORMAT + 1;
    assert!(matches!(open(&k, "c", &newer), Err(SealError::Header(_))));
    let mut unknown_suite = blob;
    unknown_suite[5] = 0xff;
    unknown_suite[6] = 0xff;
    assert!(open(&k, "c", &unknown_suite).is_err(), "an unknown suite is never guessed");
}

#[test]
fn two_seals_of_the_same_text_differ() {
    let k = key(b"s");
    assert_ne!(seal(&k, "c", b"same").unwrap(), seal(&k, "c", b"same").unwrap());
}

#[test]
fn the_purpose_separates_the_keys() {
    let a = SealKey::derive(b"s", "azchat/test/a").unwrap();
    let b = SealKey::derive(b"s", "azchat/test/b").unwrap();
    assert_ne!(a.id(), b.id());
}

#[test]
fn derived_bytes_depend_on_the_secret_and_the_purpose_and_nothing_else() {
    let a = derive_bytes(b"s", "azchat/test/a").unwrap();
    assert_eq!(a, derive_bytes(b"s", "azchat/test/a").unwrap());
    assert_ne!(a, derive_bytes(b"s", "azchat/test/b").unwrap());
    assert_ne!(a, derive_bytes(b"t", "azchat/test/a").unwrap());
}

#[test]
fn a_copy_of_a_key_opens_what_the_key_sealed_and_names_the_same_id() {
    let k = key(b"device secret");
    let copy = k.duplicate();
    assert_eq!(copy.id(), k.id());
    let blob = seal(&k, "c", b"text").unwrap();
    assert_eq!(open(&copy, "c", &blob).unwrap(), b"text");
}
