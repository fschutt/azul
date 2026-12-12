//! The device key and the keychain: enable, unlock, disable, and what the system can say.

use crate::container::Container;
use crate::crypto::{SecretKey, VaultError};
use crate::file::{self, Unlock};
use crate::keychain::{
    device_key_name, disable_device_unlock, enable_device_unlock, unlock_with_device, DeviceSecret, FakeKeychain, Keychain, KeychainError, Protection,
};
use crate::testkit::{cheap, create_file, limits, sample_vault, unlock_password, ID, NOW};

#[test]
fn device_unlock_is_enabled_used_and_disabled() {
    let keychain = FakeKeychain::new();
    let (bytes, state) = create_file("master", &sample_vault());
    let (bytes, state) =
        enable_device_unlock(&keychain, &bytes, &state, "Test device", Protection::Biometric, NOW + 1, &limits())
            .expect("enabled");
    assert_eq!(keychain.len(), 1);
    assert_eq!(Container::peek(&bytes, &limits()).expect("header").device_slots().count(), 1);
    let (opened, vault) = unlock_with_device(&keychain, &bytes, ID, &limits()).expect("device unlock");
    assert_eq!(vault.items.len(), 3);
    assert_eq!(opened.data_key, state.data_key);
    let (bytes, _) =
        disable_device_unlock(&keychain, &bytes, &state, None, &limits()).expect("disabled");
    assert!(keychain.is_empty());
    assert_eq!(Container::peek(&bytes, &limits()).expect("header").device_slots().count(), 0);
    assert_eq!(
        unlock_with_device(&keychain, &bytes, ID, &limits()).err(),
        Some(VaultError::WrongKey)
    );
}

#[test]
fn a_user_who_does_not_pass_the_system_check_does_not_open_the_vault() {
    let keychain = FakeKeychain::new();
    let (bytes, state) = create_file("master", &sample_vault());
    let (bytes, _) =
        enable_device_unlock(&keychain, &bytes, &state, "d", Protection::UserPresence, NOW, &limits())
            .expect("enabled");
    keychain.set_user_present(false);
    let Err(e) = unlock_with_device(&keychain, &bytes, ID, &limits()) else {
        panic!("expected an error: cancelled");
    };
    assert!(matches!(&e, VaultError::Corrupt(m) if m.contains("cancelled")), "{e}");
    keychain.set_user_present(true);
    assert!(unlock_with_device(&keychain, &bytes, ID, &limits()).is_ok());
    // The password always works.
    keychain.set_user_present(false);
    assert!(file::unlock(&bytes, Unlock::Password("master"), &limits()).is_ok());
}

#[test]
fn changed_biometrics_remove_the_key_and_the_vault_opens_with_the_password_only() {
    let keychain = FakeKeychain::new();
    let (bytes, state) = create_file("master", &sample_vault());
    let (bytes, _) =
        enable_device_unlock(&keychain, &bytes, &state, "d", Protection::Biometric, NOW, &limits())
            .expect("enabled");
    keychain.invalidate_biometric_entries();
    assert_eq!(
        unlock_with_device(&keychain, &bytes, ID, &limits()).err(),
        Some(VaultError::WrongKey)
    );
    let (_, vault) = unlock_password(&bytes, "master");
    assert_eq!(vault.items.len(), 3);
}

#[test]
fn a_keychain_that_refuses_leaves_the_file_as_it_was() {
    let keychain = FakeKeychain::new();
    let (bytes, state) = create_file("master", &sample_vault());
    keychain.fail_next(KeychainError::Denied);
    let Err(e) = enable_device_unlock(&keychain, &bytes, &state, "d", Protection::DeviceUnlocked, NOW, &limits()) else {
        panic!("expected an error: refused");
    };
    assert!(matches!(e, VaultError::Corrupt(_)));
    assert!(keychain.is_empty());
}

#[test]
fn the_device_unlock_survives_a_new_master_password() {
    let keychain = FakeKeychain::new();
    let (bytes, state) = create_file("old", &sample_vault());
    let (bytes, state) =
        enable_device_unlock(&keychain, &bytes, &state, "d", Protection::DeviceUnlocked, NOW, &limits())
            .expect("enabled");
    let (bytes, _) = file::change_password(&bytes, &state, "new", cheap(), NOW + 1, &limits())
        .expect("changed");
    assert!(unlock_with_device(&keychain, &bytes, ID, &limits()).is_ok());
    assert!(file::unlock(&bytes, Unlock::Password("old"), &limits()).is_err());
}

#[test]
fn a_secret_that_is_no_device_key_is_none() {
    assert!(DeviceSecret::decode("").is_none());
    assert!(DeviceSecret::decode("azvd1.").is_none());
    assert!(DeviceSecret::decode("azvd1.slot.not base64!").is_none());
    assert!(DeviceSecret::decode("azvd1..AAAA").is_none());
    // The earlier build's entry: the bare base64 of the vault key.
    let old = SecretKey::random().expect("random");
    assert!(DeviceSecret::decode(&old.to_base64()).is_none());
    assert_eq!(DeviceSecret::decode_legacy(&old.to_base64()), Some(old));
    assert!(DeviceSecret::decode_legacy("azvd1.slot.AAAA").is_none());
    assert_eq!(device_key_name("abc"), "azkeys.vault.abc");
}

#[test]
fn the_fake_keychain_keeps_entries_apart_and_forgets_on_delete() {
    let keychain = FakeKeychain::new();
    keychain.store("a", "1", Protection::DeviceUnlocked).expect("stored");
    keychain.store("b", "2", Protection::DeviceUnlocked).expect("stored");
    assert_eq!(keychain.load("a").expect("a").as_str(), "1");
    keychain.delete("a").expect("deleted");
    keychain.delete("a").expect("deleting twice is no error");
    assert_eq!(keychain.load("a").err(), Some(KeychainError::NotFound));
    assert_eq!(keychain.load("b").expect("b").as_str(), "2");
    assert_eq!(keychain.loads(), 3);
}
