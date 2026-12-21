use azul_storage::keyring::{GatedKeyring, KeyringGate, MemoryKeyring};
use azul_storage::testing::TempDir;

use super::*;

fn with_key() -> (Stored, String) {
    let mut stored = Stored::default();
    stored.enabled = true;
    stored.set_key([0xAB; KEY_BYTES]);
    (stored, to_hex(&[0xAB; KEY_BYTES]))
}

/// The file of an earlier version holds the key: it moves into the keyring, the app still gets it, and what goes back to the disk has
/// everything but the key.
#[test]
fn the_key_of_an_earlier_version_moves_into_the_keyring() {
    let dir = TempDir::new("companion-key");
    let store = dir.path().join("review.json");
    let ring = MemoryKeyring::new();
    let (stored, hex) = with_key();
    let (seen, back) = fill_in(&ring, &store, &stored.to_json()).unwrap();
    assert_eq!(Stored::parse(&seen).0, stored);
    let back = back.expect("the file is written without the key");
    assert!(!back.contains(&hex));
    assert!(Stored::parse(&back).0.enabled, "the rest stays");
    assert!(!std::fs::read_to_string(key_path(&store)).unwrap().contains(&hex));
    // the next start reads it from the keyring
    let (seen, back) = fill_in(&ring, &store, &back).unwrap();
    assert_eq!(Stored::parse(&seen).0.key(), stored.key());
    assert_eq!(back, None);
}

#[test]
fn what_is_written_has_no_key_and_the_keyring_has_it() {
    let dir = TempDir::new("companion-key-write");
    let store = dir.path().join("review.json");
    let ring = MemoryKeyring::new();
    let (stored, hex) = with_key();
    let (text, kept) = take_out(&ring, &store, &stored.to_json());
    assert_eq!(kept, Ok(()));
    assert!(!text.contains(&hex));
    assert_eq!(take_out(&ring, &store, &stored.to_json()).1, Ok(()), "the same key again is no error");
    assert_eq!(Stored::parse(&fill_in(&ring, &store, &text).unwrap().0).0.key(), stored.key());
}

/// The keyring is locked: the companion stays off and says why. It does not make a new key.
#[test]
fn a_locked_keyring_keeps_the_companion_off() {
    let dir = TempDir::new("companion-key-locked");
    let store = dir.path().join("review.json");
    let (stored, _) = with_key();
    let ring = MemoryKeyring::new();
    let (text, _) = take_out(&ring, &store, &stored.to_json());
    let locked = GatedKeyring::new(ring, KeyringGate::closed());
    let (seen, why) = fill_in(&locked, &store, &text).unwrap_err();
    let seen = Stored::parse(&seen).0;
    assert!(!seen.enabled && seen.key().is_none());
    assert!(why.contains("No new key was made"), "{why}");
}

#[test]
fn a_computer_that_never_had_the_companion_asks_the_keyring_nothing() {
    let dir = TempDir::new("companion-key-none");
    let gate = KeyringGate::closed();
    let ring = GatedKeyring::new(MemoryKeyring::new(), gate.clone());
    let text = Stored::default().to_json();
    assert_eq!(fill_in(&ring, &dir.path().join("review.json"), &text).unwrap(), (text, None));
    assert_eq!((gate.refused(), gate.admitted()), (0, 0));
}
