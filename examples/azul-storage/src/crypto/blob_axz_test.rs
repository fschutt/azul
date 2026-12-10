//! The sealed file with the AZX header: the bytes it starts with, what it does to the size, what
//! refuses it, and that the files of the form before it (magic `AZB1`) still open.

use super::*;

const CONTEXT: &str = "azcloud-kit/period-vault|d_1";
const PLAIN: &[u8] = br#"{"grants":[{"issue_key":"SECRET"}]}"#;
/// A throw-away key of these tests.
const KEY: [u8; KEY_LEN] = [0x42; KEY_LEN];
const NONCE: [u8; NONCE_LEN] = [0x24; NONCE_LEN];

#[test]
fn a_new_file_starts_with_the_azx_header_of_its_key() {
    let sealed = seal(&KEY, CONTEXT, PLAIN).unwrap();
    assert_eq!(&sealed[..3], b"AZX");
    assert_eq!(sealed[3], 5, "the kind Vault");
    assert_eq!(sealed[4], 1, "the format version");
    assert_eq!(&sealed[5..7], &[0, 3], "the suite 3, big endian");
    assert_eq!(&sealed[7..23], &key_id(&KEY).0, "the id of the key");
    assert_eq!(sealed[23], 0, "no flag");
    assert_ne!(key_id(&KEY).0, KEY[..16], "the id tells nothing of the key");
    assert!(is_sealed(&sealed));
}

#[test]
fn the_header_makes_a_file_20_bytes_longer_than_the_old_form() {
    let new = seal_with_nonce(&KEY, CONTEXT, PLAIN, &NONCE).unwrap();
    let old = seal_legacy(&KEY, CONTEXT, PLAIN, &NONCE).unwrap();
    assert_eq!(old.len(), 4 + NONCE_LEN + PLAIN.len() + TAG_LEN);
    assert_eq!(new.len(), AZX_LEN + NONCE_LEN + PLAIN.len() + TAG_LEN);
    assert_eq!(new.len(), old.len() + 20);
}

#[test]
fn a_file_of_the_old_form_still_opens_and_only_with_its_key_and_place() {
    let old = seal_legacy(&KEY, CONTEXT, PLAIN, &NONCE).unwrap();
    assert_eq!(&old[..4], b"AZB1");
    assert!(is_sealed(&old));
    assert_eq!(open(&KEY, CONTEXT, &old).unwrap().as_slice(), PLAIN);
    assert!(open(&[0x43; KEY_LEN], CONTEXT, &old).is_err());
    assert!(open(&KEY, "azcloud-kit/period-vault|d_2", &old).is_err());
}

#[test]
fn a_new_file_opens_only_with_its_key_and_place_and_is_not_an_old_one() {
    let new = seal(&KEY, CONTEXT, PLAIN).unwrap();
    assert_eq!(open(&KEY, CONTEXT, &new).unwrap().as_slice(), PLAIN);
    assert!(open(&[0x43; KEY_LEN], CONTEXT, &new).is_err(), "another key");
    assert!(open(&KEY, "azcloud-kit/period-vault|d_2", &new).is_err(), "another place");
    // The header is bound into the associated data: the body of a new file under the magic of the
    // old form does not open as one.
    let mut dressed = b"AZB1".to_vec();
    dressed.extend_from_slice(&new[AZX_LEN..]);
    assert!(open(&KEY, CONTEXT, &dressed).is_err());
}

#[test]
fn a_header_of_another_kind_suite_or_version_is_named_and_not_guessed() {
    let new = seal(&KEY, CONTEXT, PLAIN).unwrap();
    let wrong = |at: usize, value: u8| {
        let mut bytes = new.clone();
        bytes[at] = value;
        open(&KEY, CONTEXT, &bytes)
    };
    // The kind is part of what starts the file: another kind is no sealed file at all.
    assert!(!is_sealed(&{
        let mut bytes = new.clone();
        bytes[3] = 3;
        bytes
    }));
    assert!(matches!(wrong(3, 3), Err(CryptoError::Damaged(_))));
    assert!(matches!(wrong(6, 9), Err(CryptoError::Unsupported(_))), "a suite this build does not know");
    assert!(matches!(wrong(4, 2), Err(CryptoError::Unsupported(_))), "a newer layout");
    assert!(matches!(wrong(4, 0), Err(CryptoError::Unsupported(_))), "version 0");
    assert!(matches!(wrong(23, 1), Err(CryptoError::Damaged(_))), "a flag");
}

#[test]
fn a_changed_or_cut_new_file_does_not_open() {
    let new = seal(&KEY, CONTEXT, PLAIN).unwrap();
    for at in 0..new.len() {
        let mut bad = new.clone();
        bad[at] ^= 1;
        assert!(open(&KEY, CONTEXT, &bad).is_err(), "byte {at}");
    }
    for len in [0, 3, 4, 23, 24, 47, 63, 71] {
        assert!(open(&KEY, CONTEXT, &new[..len.min(new.len())]).is_err(), "{len}");
    }
}

// TEMPORARY: prints the vectors. Removed once they are in the tests.
fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
#[ignore]
fn print_vectors() {
    let plain = br#"{"grants":[],"tokens":["t1"]}"#;
    let old = seal_legacy(&KEY, "azcloud-kit/period-vault|d_1", plain, &NONCE).unwrap();
    let new = seal_with_nonce(&KEY, "azcloud-kit/period-vault|d_1", plain, &NONCE).unwrap();
    println!("VEC blob.legacy {}", hex_of(&old));
    println!("VEC blob.axz {}", hex_of(&new));
}
