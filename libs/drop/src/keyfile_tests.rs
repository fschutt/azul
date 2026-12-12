//! The key file: sealed under a key the caller names, opened only by that key in that place.

use crate::{
    entropy::Seeded,
    error::DropError,
    keyfile::{KeyFile, MAX_FILE_BYTES},
    keys::DropSecret,
};

const WRAP: [u8; 32] = [7; 32];
const OTHER: [u8; 32] = [8; 32];
const BY: [u8; 16] = [3; 16];

fn secret() -> DropSecret {
    DropSecret::generate(&mut Seeded::new(b"keyfile-secret"))
        .unwrap()
        .0
}

fn file() -> KeyFile {
    KeyFile::seal(
        &secret(),
        &BY,
        &WRAP,
        b"drive-1",
        &mut Seeded::new(b"keyfile-nonce"),
    )
    .unwrap()
}

fn tamper(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.contains(from), "{from} is not in the file");
    text.replacen(from, to, 1).into_bytes()
}

#[test]
fn a_sealed_secret_comes_back_through_the_bytes() {
    let sealed = file();
    let parsed = KeyFile::parse(&sealed.to_bytes()).unwrap();
    assert_eq!(parsed, sealed);
    let opened = parsed.open(&WRAP, b"drive-1").unwrap();
    assert_eq!(opened.expose(), secret().expose());
    assert_eq!(parsed.public().unwrap(), secret().public().unwrap());
    assert_eq!(parsed.key_id(), secret().public().unwrap().key_id());
    assert_eq!(parsed.wrapped_by(), BY);
    assert_eq!(parsed.suite(), 5);
}

#[test]
fn the_same_seeds_give_the_same_bytes_and_other_nonces_other_bytes() {
    assert_eq!(file().to_bytes(), file().to_bytes());
    let other = KeyFile::seal(
        &secret(),
        &BY,
        &WRAP,
        b"drive-1",
        &mut Seeded::new(b"keyfile-nonce-2"),
    )
    .unwrap();
    assert_ne!(other.to_bytes(), file().to_bytes());
}

#[test]
fn another_key_another_drive_or_another_holder_does_not_open_it() {
    let sealed = file();
    assert_eq!(
        sealed.open(&OTHER, b"drive-1").err(),
        Some(DropError::WrongKey)
    );
    assert_eq!(
        sealed.open(&WRAP, b"drive-2").err(),
        Some(DropError::WrongKey)
    );
    assert_eq!(sealed.open(&WRAP, b"").err(), Some(DropError::WrongKey));
    // The name of the sealing key is part of what is authenticated: a file that claims another one
    // does not open with the right key.
    let claimed = KeyFile::parse(&tamper(&sealed.to_bytes(), "03030303", "04040404")).unwrap();
    assert_eq!(
        claimed.open(&WRAP, b"drive-1").err(),
        Some(DropError::WrongKey)
    );
}

#[test]
fn a_changed_byte_of_the_sealed_secret_or_the_nonce_does_not_open() {
    let bytes = file().to_bytes();
    let text = String::from_utf8(bytes.clone()).unwrap();
    let sealed_at = text.find("\"sealed\": \"").unwrap() + "\"sealed\": \"".len();
    let mut changed = text.clone().into_bytes();
    changed[sealed_at] = if changed[sealed_at] == b'A' {
        b'B'
    } else {
        b'A'
    };
    assert_eq!(
        KeyFile::parse(&changed)
            .unwrap()
            .open(&WRAP, b"drive-1")
            .err(),
        Some(DropError::WrongKey)
    );
    let nonce_at = text.find("\"nonce\": \"").unwrap() + "\"nonce\": \"".len();
    let mut changed = text.into_bytes();
    changed[nonce_at] = if changed[nonce_at] == b'A' {
        b'B'
    } else {
        b'A'
    };
    assert_eq!(
        KeyFile::parse(&changed)
            .unwrap()
            .open(&WRAP, b"drive-1")
            .err(),
        Some(DropError::WrongKey)
    );
}

#[test]
fn a_file_that_is_none_is_refused_with_its_reason() {
    let bytes = file().to_bytes();
    assert_eq!(
        KeyFile::parse(b"not json").err(),
        Some(DropError::BadRecord("key file json"))
    );
    assert_eq!(
        KeyFile::parse(b"{}").err(),
        Some(DropError::BadRecord("key file json"))
    );
    assert_eq!(
        KeyFile::parse(&tamper(&bytes, "azlin-drop-key", "azlin-drive-key")).err(),
        Some(DropError::BadRecord("key file format"))
    );
    assert_eq!(
        KeyFile::parse(&tamper(&bytes, "\"version\": 1", "\"version\": 2")).err(),
        Some(DropError::BadRecord("key file version"))
    );
    assert_eq!(
        KeyFile::parse(&tamper(&bytes, "\"suite\": 5", "\"suite\": 3")).err(),
        Some(DropError::UnknownSuite(3))
    );
    let text = String::from_utf8(bytes.clone()).unwrap();
    let id_at = text.find("\"key_id\": \"").unwrap() + "\"key_id\": \"".len();
    let mut other_id = text.into_bytes();
    other_id[id_at] = if other_id[id_at] == b'a' { b'b' } else { b'a' };
    assert_eq!(
        KeyFile::parse(&other_id).err(),
        Some(DropError::BadRecord("key file key_id"))
    );
    assert_eq!(
        KeyFile::parse(&vec![b' '; MAX_FILE_BYTES + 1]).err(),
        Some(DropError::TooLarge {
            max: MAX_FILE_BYTES
        })
    );
}

#[test]
fn a_nonce_of_the_wrong_length_is_refused() {
    let bytes = file().to_bytes();
    let text = String::from_utf8(bytes).unwrap();
    let at = text.find("\"nonce\": \"").unwrap() + "\"nonce\": \"".len();
    let end = at + text[at..].find('"').unwrap();
    let short = format!("{}AAAA{}", &text[..at], &text[end..]);
    assert_eq!(
        KeyFile::parse(short.as_bytes()).err(),
        Some(DropError::BadRecord("key file nonce"))
    );
}

#[test]
fn a_random_source_that_fails_seals_nothing() {
    let failed = KeyFile::seal(
        &secret(),
        &BY,
        &WRAP,
        b"drive-1",
        &mut Seeded::failing_after(b"x", 10),
    );
    assert_eq!(failed.err(), Some(DropError::Entropy));
}
