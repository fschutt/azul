//! The sealed metadata object with the AZX header: the bytes it starts with, what it does to the
//! size, what refuses it, and that the objects of the form before it (magic `AZM1`) still open,
//! also through a rotation's window.

use super::*;
use crate::crypto::DriveKey;

const CONTEXT: &[u8] = b".azlin/meta/manifest";
const NONCE: [u8; 24] = [0x24; 24];

/// A throw-away key of these tests.
fn key() -> DriveKey {
    DriveKey::from_bytes([0x42; 32])
}

#[test]
fn a_new_object_starts_with_the_azx_header_of_the_drive_key() {
    let key = key();
    let sealed = key.seal(CONTEXT, b"Holiday photos").unwrap();
    assert_eq!(&sealed[..3], b"AZX");
    assert_eq!(sealed[3], 4, "the kind Pack");
    assert_eq!(sealed[4], 1, "the format version");
    assert_eq!(&sealed[5..7], &[0, 3], "the suite 3, big endian");
    assert_eq!(&sealed[7..23], &key.id().0, "the drive key's id");
    assert_eq!(sealed[23], 0, "no flag");
}

#[test]
fn the_header_makes_an_object_4_bytes_longer_than_the_old_form() {
    let key = key();
    let new = seal_with_nonce(&key, CONTEXT, b"Holiday photos", &NONCE).unwrap();
    let old = seal_legacy(&key, CONTEXT, b"Holiday photos", &NONCE).unwrap();
    assert_eq!(old.len(), 4 + 16 + 24 + 14 + 16);
    assert_eq!(new.len(), 24 + 24 + 14 + 16);
    assert_eq!(new.len(), old.len() + 4);
}

#[test]
fn an_object_of_the_old_form_still_opens_and_only_in_its_place() {
    let key = key();
    let old = seal_legacy(&key, CONTEXT, b"Holiday photos", &NONCE).unwrap();
    assert_eq!(&old[..4], b"AZM1");
    assert_eq!(&old[4..20], &key.id().0);
    assert_eq!(key.open(CONTEXT, &old).unwrap(), b"Holiday photos");
    assert!(key.open(b".azlin/meta/log/1", &old).is_err());
    let other = DriveKey::from_bytes([0x43; 32]);
    assert!(other.open(CONTEXT, &old).unwrap_err().other_key, "another drive key is told as one");
}

#[test]
fn an_object_of_another_drive_key_is_told_as_one_in_the_new_form_too() {
    let sealed = key().seal(CONTEXT, b"x").unwrap();
    let other = DriveKey::from_bytes([0x43; 32]);
    assert!(other.open(CONTEXT, &sealed).unwrap_err().other_key);
}

#[test]
fn a_rotations_window_opens_both_forms_by_the_key_id_in_either_header() {
    let (old, new) = (key(), DriveKey::from_bytes([0x43; 32]));
    let window = KeyWindow::new(new.clone(), Some(old.clone()));
    let before_old_form = seal_legacy(&old, CONTEXT, b"before, old form", &NONCE).unwrap();
    let before_new_form = old.seal(CONTEXT, b"before, new form").unwrap();
    assert_eq!(window.open(CONTEXT, &before_old_form).unwrap(), b"before, old form");
    assert_eq!(window.open(CONTEXT, &before_new_form).unwrap(), b"before, new form");
    let after = window.seal(CONTEXT, b"after").unwrap();
    assert_eq!(&after[7..23], &new.id().0, "sealed with the key after the rotation");
    let closed = KeyWindow::new(new, None);
    assert!(closed.open(CONTEXT, &before_old_form).is_err());
    assert!(closed.open(CONTEXT, &before_new_form).is_err());
}

#[test]
fn a_header_of_another_kind_suite_or_version_is_named_and_not_guessed() {
    let key = key();
    let sealed = key.seal(CONTEXT, b"x").unwrap();
    let wrong = |at: usize, value: u8| {
        let mut bytes = sealed.clone();
        bytes[at] = value;
        key.open(CONTEXT, &bytes)
    };
    assert!(wrong(3, 3).is_err(), "another kind is no sealed metadata object");
    let suite = wrong(6, 9).unwrap_err();
    assert!(suite.reason.contains("suite"), "{suite}");
    let newer = wrong(4, 2).unwrap_err();
    assert!(newer.reason.contains("too-new"), "{newer}");
    assert!(!newer.other_key);
    assert!(wrong(23, 1).is_err(), "a flag");
}

#[test]
fn the_header_is_part_of_what_is_authenticated() {
    let key = key();
    let sealed = key.seal(CONTEXT, b"Holiday photos").unwrap();
    for at in 0..sealed.len() {
        let mut bad = sealed.clone();
        bad[at] ^= 1;
        assert!(key.open(CONTEXT, &bad).is_err(), "byte {at}");
    }
    assert!(key.open(CONTEXT, &sealed[..sealed.len() - 1]).is_err());
    assert!(key.open(CONTEXT, &sealed[..40]).is_err());
}

/// What the drive key `[0x42; 32]`, the nonce `[0x24; 24]` and the context `.azlin/meta/manifest`
/// seal `Holiday photos` to: the old form (magic `AZM1`), as the code before the AZX header wrote it.
const GOLDEN_LEGACY: &str = concat!(
    "415a4d3107ee00a58fd249cc8f0a03616e0f424324242424242424242424242424242424242424242424242425b842fd",
    "c3f98d9f12cf8d897f2bcaa264fdf89393d92c94f5a2d7256569",
);

/// The same with the AZX header: the new form.
const GOLDEN_AXZ: &str = concat!(
    "415a580401000307ee00a58fd249cc8f0a03616e0f424300242424242424242424242424242424242424242424242424",
    "25b842fdc3f98d9f12cf8d897f2b4ceafd21a117b0594d9b1b442eedba86",
);

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

#[test]
fn the_golden_object_of_the_old_form_opens_and_is_what_the_old_writer_wrote() {
    let key = key();
    let old = unhex(GOLDEN_LEGACY);
    assert_eq!(&old[..4], b"AZM1");
    assert_eq!(key.open(CONTEXT, &old).unwrap().as_slice(), b"Holiday photos");
    assert_eq!(seal_legacy(&key, CONTEXT, b"Holiday photos", &NONCE).unwrap(), old);
}

#[test]
fn the_golden_object_of_the_new_form_opens_and_is_what_the_writer_writes() {
    let key = key();
    let new = unhex(GOLDEN_AXZ);
    assert_eq!(&new[..4], b"AZX\x04");
    assert_eq!(key.open(CONTEXT, &new).unwrap().as_slice(), b"Holiday photos");
    assert_eq!(seal_with_nonce(&key, CONTEXT, b"Holiday photos", &NONCE).unwrap(), new);
    assert_eq!(new.len(), unhex(GOLDEN_LEGACY).len() + 4);
}
