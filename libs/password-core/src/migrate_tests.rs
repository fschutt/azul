//! The upgrade of the earlier JSON vault file: the same vault, the same keys, one way.

use crate::container::{Container, SlotKind, LEGACY_BINDING};
use crate::crypto::{Envelope, SecretKey, VaultError};
use crate::file::{self, Unlock};
use crate::keychain::{unlock_with_device, FakeKeychain, Protection};
use crate::migrate::{self, is_legacy, LegacyUnlock};
use crate::testkit::{cheap, limits, sample_vault, ID, NOW};

fn legacy(password: &str) -> (Vec<u8>, SecretKey) {
    let vault = sample_vault();
    let (envelope, key) =
        Envelope::create(ID, &vault.name, password, cheap(), &vault.to_json()).expect("sealed");
    (envelope.to_bytes(), key)
}

#[test]
fn the_earlier_file_becomes_a_container_with_the_same_content_and_the_same_password() {
    let (old, _) = legacy("master");
    assert!(is_legacy(&old));
    let (bytes, state, vault) =
        migrate::upgrade(&old, LegacyUnlock::Password("master"), NOW, &limits()).expect("upgraded");
    assert!(!is_legacy(&bytes));
    assert_eq!(vault.items, sample_vault().items);
    assert_eq!(state.id, ID);
    // The password opens the new file without having been asked for twice.
    let (_, read) = file::unlock(&bytes, Unlock::Password("master"), &limits()).expect("password");
    assert_eq!(read.items, sample_vault().items);
    assert_eq!(
        file::unlock(&bytes, Unlock::Password("nope"), &limits()).err(),
        Some(VaultError::WrongPassword)
    );
    let header = Container::peek(&bytes, &limits()).expect("header");
    assert_eq!(header.password_slot().map(|s| s.binding.as_str()), Some(LEGACY_BINDING));
    assert_eq!(header.password_slot().map(|s| s.kind), Some(SlotKind::Password));
}

#[test]
fn the_vault_key_of_the_earlier_file_is_the_data_key_so_a_device_unlock_still_opens() {
    let (old, key) = legacy("master");
    let (bytes, state, _) =
        migrate::upgrade(&old, LegacyUnlock::VaultKey(&key), NOW, &limits()).expect("upgraded");
    assert_eq!(state.data_key, key);
    let (_, vault) = file::unlock(&bytes, Unlock::DataKey(&key), &limits()).expect("the old key opens");
    assert_eq!(vault.items.len(), 3);
    // And the password of the earlier file opens it as well: the slot was carried over.
    assert!(file::unlock(&bytes, Unlock::Password("master"), &limits()).is_ok());
    // A key of another vault is no key.
    let other = SecretKey::random().expect("random");
    assert_eq!(
        migrate::upgrade(&old, LegacyUnlock::VaultKey(&other), NOW, &limits()).err(),
        Some(VaultError::WrongKey)
    );
}

#[test]
fn a_wrong_password_upgrades_nothing() {
    let (old, _) = legacy("master");
    let Err(e) = migrate::upgrade(&old, LegacyUnlock::Password("master "), NOW, &limits()) else {
        panic!("expected an error: wrong");
    };
    assert_eq!(e, VaultError::WrongPassword);
}

#[test]
fn the_upgraded_file_saves_changes_the_password_and_takes_a_device() {
    let (old, _) = legacy("master");
    let (bytes, state, mut vault) =
        migrate::upgrade(&old, LegacyUnlock::Password("master"), NOW, &limits()).expect("upgraded");
    vault.items[0].notes = "after the upgrade".to_string();
    vault.items[0].modified = NOW + 1;
    let saved = file::save(Some(&bytes), &state, &vault, NOW + 1, &limits()).expect("saved");
    let (changed, state2) =
        file::change_password(&saved.bytes, &saved.state, "new master", cheap(), NOW + 2, &limits())
            .expect("changed");
    assert!(file::unlock(&changed, Unlock::Password("master"), &limits()).is_err());
    let (_, read) = file::unlock(&changed, Unlock::Password("new master"), &limits()).expect("new");
    assert!(read.items.iter().any(|i| i.notes == "after the upgrade"));
    let keychain = FakeKeychain::new();
    let (with_device, _) = crate::keychain::enable_device_unlock(
        &keychain, &changed, &state2, "d", Protection::DeviceUnlocked, NOW + 3, &limits(),
    )
    .expect("device");
    assert!(unlock_with_device(&keychain, &with_device, ID, &limits()).is_ok());
}

#[test]
fn a_file_that_is_not_an_earlier_vault_file_is_not_upgraded() {
    assert!(!is_legacy(b"{ not a vault"));
    assert!(!is_legacy(b"AZVAULT\0 something"));
    assert!(!is_legacy(br#"{"format":"keepass"}"#));
    let Err(e) = migrate::upgrade(b"{ nope", LegacyUnlock::Password("x"), NOW, &limits()) else {
        panic!("expected an error: refused");
    };
    assert!(matches!(e, VaultError::Corrupt(_)), "{e}");
}
