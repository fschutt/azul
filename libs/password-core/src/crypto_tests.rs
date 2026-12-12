//! The vault file's keys and the legacy JSON envelope (`crypto.rs`): seal and open, the password
//! key, a changed master password, hostile or damaged input.

use crate::crypto::*;

/// A tiny Argon2id cost: the tests run in debug builds.
fn cheap() -> KdfParams {
    KdfParams::with_cost(64, 1, 1).expect("random salt")
}

const PLAIN: &[u8] = br#"{"items":[{"title":"CodeHost","password":"q7#Rt!vW2m"}]}"#;
const ID: &str = "5d0f8d4e-6b8e-4c1e-9a43-1f4c2b7e9a10";

fn vault(password: &str) -> (Envelope, SecretKey) {
    Envelope::create(ID, "Personal", password, cheap(), PLAIN).expect("sealed")
}

#[test]
fn a_vault_sealed_with_a_password_opens_with_the_same_password_after_a_round_trip() {
    let (envelope, key) = vault("correct horse battery staple");
    let bytes = envelope.to_bytes();
    let read = Envelope::parse(&bytes).expect("a vault file");
    assert_eq!(read, envelope);
    assert_eq!(read.name, "Personal");
    assert_eq!(read.id, ID);
    let unwrapped = read
        .unwrap_key("correct horse battery staple")
        .expect("the right password");
    assert_eq!(unwrapped, key);
    assert_eq!(read.open_data(&unwrapped).expect("opens").as_slice(), PLAIN);
}

#[test]
fn a_wrong_password_is_told_apart_from_a_damaged_file() {
    let (envelope, _) = vault("right");
    assert_eq!(envelope.unwrap_key("wrong"), Err(VaultError::WrongPassword));
    assert_eq!(envelope.unwrap_key(""), Err(VaultError::WrongPassword));
    assert_eq!(envelope.unwrap_key("Right"), Err(VaultError::WrongPassword));
    let mut damaged = envelope.clone();
    damaged.data.sealed = flip_last_char(&damaged.data.sealed);
    let key = damaged.unwrap_key("right").expect("the key part is intact");
    assert!(matches!(
        damaged.open_data(&key),
        Err(VaultError::Corrupt(_))
    ));
}

#[test]
fn the_key_kept_in_the_keyring_opens_the_data_without_the_password() {
    let (envelope, key) = vault("pw");
    let stored = key.to_base64();
    let back = SecretKey::from_base64(&stored).expect("base64 of 32 bytes");
    assert_eq!(envelope.open_data(&back).expect("opens").as_slice(), PLAIN);
    let other = SecretKey::random().expect("random");
    assert_eq!(envelope.open_data(&other), Err(VaultError::WrongKey));
    assert!(
        SecretKey::from_base64("c2hvcnQ=").is_none(),
        "5 bytes are no key"
    );
    assert!(SecretKey::from_base64("not base64 at all!").is_none());
}

#[test]
fn a_renamed_vault_or_a_lowered_cost_does_not_open() {
    let (envelope, key) = vault("pw");
    let mut renamed = envelope.clone();
    renamed.name = "Team".to_string();
    assert!(
        renamed.open_data(&key).is_err(),
        "the name is authenticated"
    );
    let mut cheaper = envelope.clone();
    cheaper.kdf.memory_kib = 32;
    assert!(
        cheaper.unwrap_key("pw").is_err(),
        "the cost is authenticated"
    );
    let mut moved = envelope.clone();
    moved.id = "another-id".to_string();
    assert!(moved.unwrap_key("pw").is_err(), "the id is authenticated");
}

#[test]
fn every_save_seals_with_a_fresh_nonce_and_keeps_the_sealed_key() {
    let (envelope, key) = vault("pw");
    let next: &[u8] = br#"{"items":[]}"#;
    let a = envelope.reseal(&key, "Personal", next).expect("sealed");
    let b = envelope.reseal(&key, "Personal", next).expect("sealed");
    assert_ne!(a.data.nonce, b.data.nonce);
    assert_ne!(a.data.sealed, b.data.sealed);
    assert_eq!(a.key, envelope.key, "a save needs no password");
    assert_eq!(a.open_data(&key).expect("opens").as_slice(), next);
    let renamed = envelope.reseal(&key, "Private", next).expect("sealed");
    assert_eq!(renamed.name, "Private");
    assert_eq!(renamed.open_data(&key).expect("opens").as_slice(), next);
}

#[test]
fn a_new_master_password_keeps_the_vault_key() {
    let (envelope, key) = vault("old");
    let changed = envelope.rewrap(&key, "new", cheap()).expect("rewrapped");
    assert_ne!(changed.kdf.salt, envelope.kdf.salt, "a fresh salt");
    assert_eq!(changed.unwrap_key("old"), Err(VaultError::WrongPassword));
    assert_eq!(changed.unwrap_key("new").expect("the new password"), key);
    assert_eq!(changed.data, envelope.data);
}

#[test]
fn the_file_holds_neither_the_password_nor_the_plaintext() {
    let (envelope, key) = vault("hunter2-master");
    let text = String::from_utf8(envelope.to_bytes()).expect("JSON");
    assert!(!text.contains("hunter2-master"));
    assert!(!text.contains("q7#Rt!vW2m"));
    assert!(!text.contains("CodeHost"));
    assert!(!text.contains(key.to_base64().as_str()));
    assert!(text.contains("\"format\": \"azkeys-vault\""), "{text}");
    assert!(text.contains("\"name\": \"Personal\""));
}

#[test]
fn a_key_never_prints() {
    let key = SecretKey::from_bytes(&[7u8; KEY_LEN]).expect("32 bytes");
    assert_eq!(format!("{key:?}"), "SecretKey(***)");
    assert!(SecretKey::from_bytes(&[1u8; 31]).is_none());
}

#[test]
fn the_same_password_and_salt_derive_the_same_key_and_another_salt_another() {
    let kdf = cheap();
    assert_eq!(
        kdf.derive("pw").expect("derives"),
        kdf.derive("pw").expect("derives")
    );
    assert_ne!(
        kdf.derive("pw").expect("derives"),
        kdf.derive("pW").expect("derives")
    );
    let other = cheap();
    assert_ne!(kdf.salt, other.salt);
    assert_ne!(
        kdf.derive("pw").expect("derives"),
        other.derive("pw").expect("derives")
    );
}

#[test]
fn another_format_version_or_an_absurd_cost_is_refused() {
    let (envelope, _) = vault("pw");
    let mut other = envelope.clone();
    other.format = "keepass".to_string();
    assert!(matches!(
        Envelope::parse(&other.to_bytes()),
        Err(VaultError::Unsupported(_))
    ));
    let mut newer = envelope.clone();
    newer.version = 2;
    assert!(matches!(
        Envelope::parse(&newer.to_bytes()),
        Err(VaultError::Unsupported(_))
    ));
    let mut greedy = envelope.clone();
    greedy.kdf.memory_kib = MAX_MEMORY_KIB + 1;
    assert!(matches!(
        greedy.unwrap_key("pw"),
        Err(VaultError::Unsupported(_))
    ));
    let mut scrypt = envelope.clone();
    scrypt.kdf.algorithm = "scrypt".to_string();
    assert!(matches!(
        scrypt.unwrap_key("pw"),
        Err(VaultError::Unsupported(_))
    ));
    assert!(matches!(
        Envelope::parse(b"PK\x03\x04 a zip"),
        Err(VaultError::Corrupt(_))
    ));
}

#[test]
fn the_default_cost_is_argon2id_512_mib_3_passes_4_lanes() {
    let kdf = KdfParams::fresh().expect("random salt");
    assert_eq!(kdf.algorithm, KDF_ALGORITHM);
    assert_eq!(kdf.version, ARGON2_VERSION);
    assert_eq!(
        (kdf.memory_kib, kdf.iterations, kdf.parallelism),
        (524_288, 3, 4)
    );
    assert_eq!(
        azul_pim::data_uri::decode_base64(&kdf.salt).map(|s| s.len()),
        Some(SALT_LEN)
    );
    assert!(kdf.check().is_ok());
}

/// The text with its last base64 character changed (still base64, other bytes).
fn flip_last_char(text: &str) -> String {
    let mut chars: Vec<char> = text.trim_end_matches('=').chars().collect();
    let pad = text.len() - chars.len();
    let last = chars.pop().expect("not empty");
    // Change a bit the padding does not hide: the first base64 character of the last group.
    chars.push(if last == 'A' { 'B' } else { 'A' });
    let mut out: String = chars.into_iter().collect();
    out.push_str(&"=".repeat(pad));
    // Flip an earlier character too, so a change confined to padding bits cannot slip by.
    let mut bytes = out.into_bytes();
    bytes[0] = if bytes[0] == b'A' { b'B' } else { b'A' };
    String::from_utf8(bytes).expect("ascii")
}
