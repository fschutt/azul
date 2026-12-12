//! The MAC of the rotation journal: the BLAKE3 keyed hash of the journal's fields, each field
//! behind its length, under a key derived from the new drive key. Every key in this file is a
//! test key: made here, thrown away, used nowhere.

use azul_crypto::kdf::blake3_keyed;

use super::*;

const DRIVE: &str = "d_rotation_mac";

fn drive_key(from: u8) -> DriveKey {
    let mut bytes = [0u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = from.wrapping_add(i as u8);
    }
    DriveKey::from_bytes(bytes)
}

/// The MAC as the format fixes it, made here without the code under test.
fn expected_mac(journal: &Journal, drive: &str, new: &DriveKey) -> String {
    let key = new.derive(JOURNAL_MAC_CONTEXT);
    let mut joined = Vec::new();
    for part in [
        journal.format.as_str(),
        journal.kind.as_str(),
        drive,
        journal.old.as_str(),
        journal.new.as_str(),
        journal.phase.name(),
    ] {
        joined.extend_from_slice(&(part.len() as u64).to_le_bytes());
        joined.extend_from_slice(part.as_bytes());
    }
    to_hex(&blake3_keyed(&key, &joined))
}

#[test]
fn the_mac_is_the_keyed_hash_of_the_length_prefixed_fields_in_hex() {
    let (old, new) = (drive_key(1), drive_key(100));
    let mut journal = Journal::new(DRIVE, &old, &new);
    assert_eq!(journal.mac.len(), 64);
    assert_eq!(journal.mac, expected_mac(&journal, DRIVE, &new));
    for phase in [Phase::Started, Phase::Rekeyed, Phase::Rewrapped, Phase::Members] {
        journal.phase = phase;
        journal.seal(DRIVE, &new);
        assert_eq!(journal.mac, expected_mac(&journal, DRIVE, &new), "{phase:?}");
        assert!(journal.authentic(DRIVE, &new), "{phase:?}");
    }
}

#[test]
fn a_journal_is_authentic_only_for_its_drive_its_key_and_its_fields() {
    let (old, new) = (drive_key(1), drive_key(100));
    let journal = Journal::new(DRIVE, &old, &new);
    assert!(journal.authentic(DRIVE, &new));
    assert!(!journal.authentic("d_another", &new), "another drive");
    assert!(!journal.authentic(DRIVE, &drive_key(101)), "another key");
    let mut moved = journal.clone();
    moved.phase = Phase::Members;
    assert!(!moved.authentic(DRIVE, &new), "a phase the MAC does not cover");
    let mut renamed = journal.clone();
    renamed.old = renamed.new.clone();
    assert!(!renamed.authentic(DRIVE, &new), "another old key");
}

#[test]
fn a_mac_that_is_edited_cut_or_absent_is_not_authentic_and_never_panics() {
    let (old, new) = (drive_key(1), drive_key(100));
    let journal = Journal::new(DRIVE, &old, &new);
    let mut flipped = journal.clone();
    let first = if flipped.mac.starts_with('0') { "1" } else { "0" };
    flipped.mac.replace_range(..1, first);
    assert!(!flipped.authentic(DRIVE, &new));
    let longer = format!("{}00", journal.mac);
    for text in ["", "0", "zz", &journal.mac[..62], longer.as_str()] {
        let mut broken = journal.clone();
        broken.mac = text.to_string();
        assert!(!broken.authentic(DRIVE, &new), "{text:?}");
    }
}

#[test]
fn a_mac_in_capitals_is_the_same_mac() {
    let (old, new) = (drive_key(1), drive_key(100));
    let mut journal = Journal::new(DRIVE, &old, &new);
    journal.mac = journal.mac.to_uppercase();
    assert!(journal.authentic(DRIVE, &new));
}
