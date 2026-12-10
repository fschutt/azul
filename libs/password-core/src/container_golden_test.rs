//! The files an earlier build wrote, kept as they were written, and what this build does with
//! them. They are made by the code that was on master before the container moved to the roles of
//! `azlin-crypto` (`golden/`): the container of version 1 (magic `AZVAULT\0`, no AZX header, the
//! Argon2id output as the key of a slot), a whole vault file of that layout, and the earlier JSON
//! vault file (`.azkv`). A vault of today must open them, and the first unlock must make them new.

use crate::container::{Container, SlotKind, BINDING, BINDING_V1, LEGACY_BINDING, VERSION};
use crate::crypto::{Envelope, SecretKey, VaultError};
use crate::file::{self, Unlock, UpgradeBy};
use crate::migrate::{self, is_legacy, LegacyUnlock};
use crate::testkit::{cheap, limits, sample_vault, ID, NOW};

/// 1054 bytes: one password slot (64 KiB, 2 passes), the device slot "Pixel 8", a small body.
const CONTAINER_V1: &[u8] = include_bytes!("../golden/container_v1.azvault");
/// 99314 bytes: the sample vault, password "master", the device slot "Laptop".
const SAMPLE_V1: &[u8] = include_bytes!("../golden/sample_v1.azvault");
/// 2351 bytes: the sample vault as the earlier JSON file, password "master".
const EARLIER_JSON: &[u8] = include_bytes!("../golden/earlier.azkv");

const PASSWORD: &str = "correct horse battery staple";
const IMAGE: &[u8] = b"golden image of a vault container, version 1: only bytes, no database";
const DATA_KEY: &str = "fa49489cd2840cc10141f7c5d40063f26826bbd35843a62898748f1842c3fe2c";
const DEVICE_KEY: &str = "7bbc82a2ea78258efa1619011de2aae1dbb8bc3794c52c36885ac17f32ca3b09";
const DEVICE_SLOT: &str = "974dcbfab6db9ba9";
/// The device key and the slot of the device "Laptop" of `sample_v1.azvault`.
const SAMPLE_DEVICE_KEY: &str = "e865e385cb014cae5a0a347cf588583fcd8d23ff13c4f052c67e6a46a45d6728";
const SAMPLE_DEVICE_SLOT: &str = "0518414bcbe575ea";
const SAMPLE_DATA_KEY: &str = "4a810405f336c1eafbcdb26b45044b2bb70e1e702b6d94777996d5f25208fe81";

/// The key with these 64 hex digits.
fn key_of(hex: &str) -> SecretKey {
    let bytes: Vec<u8> = (0..hex.len() / 2)
        .map(|n| u8::from_str_radix(&hex[2 * n..2 * n + 2], 16).expect("hex"))
        .collect();
    SecretKey::from_bytes(&bytes).expect("32 bytes")
}

fn golden() -> Container {
    Container::parse(CONTAINER_V1, &limits()).expect("the container of version 1 parses")
}

#[test]
fn the_container_of_version_1_is_read_as_what_it_was() {
    let container = golden();
    let header = &container.header;
    assert_eq!((header.id.as_str(), header.name.as_str()), ("golden-vault-id", "Golden"));
    assert_eq!((header.schema, header.revision.n, header.image_len), (3, 0, IMAGE.len() as u64));
    // It counts as the version of this build, its parts keep how they were bound.
    assert_eq!(header.version, VERSION);
    assert_eq!(header.body_binding, BINDING_V1);
    assert_eq!(header.slots.len(), 2);
    assert!(header.slots.iter().all(|s| s.binding == BINDING_V1));
    assert!(header.needs_upgrade());
    assert!(header.kdf_is_weak());
}

#[test]
fn the_container_of_version_1_opens_with_its_password_and_its_device_key() {
    let container = golden();
    let data_key = key_of(DATA_KEY);
    assert_eq!(container.data_key_with_password(PASSWORD).expect("password"), data_key);
    assert_eq!(
        container.data_key_with_password("correct horse battery stapler"),
        Err(VaultError::WrongPassword)
    );
    let (key, slot) = container
        .data_key_with_device(&key_of(DEVICE_KEY))
        .expect("device key");
    assert_eq!((key, slot.as_str()), (data_key.clone(), DEVICE_SLOT));
    assert_eq!(
        container.data_key_with_device(&data_key),
        Err(VaultError::WrongKey)
    );
    assert_eq!(container.open_image(&data_key).expect("body").as_slice(), IMAGE);
}

#[test]
fn a_container_of_version_1_is_written_in_the_layout_of_version_2_with_its_parts_as_they_were() {
    let container = golden();
    let bytes = container.to_bytes();
    assert_eq!(&bytes[..5], b"AZX\x05\x02");
    let read = Container::parse(&bytes, &limits()).expect("the new layout");
    assert_eq!(read.header, container.header);
    assert_eq!(read.body, container.body);
    // Nothing was sealed again: it opens as before.
    let data_key = read.data_key_with_password(PASSWORD).expect("password");
    assert_eq!(read.open_image(&data_key).expect("body").as_slice(), IMAGE);
}

#[test]
fn the_first_unlock_with_the_password_makes_the_password_slot_and_the_body_new() {
    let container = golden();
    let data_key = key_of(DATA_KEY);
    let next = container
        .upgraded_by_password(&data_key, PASSWORD, cheap(), NOW + 10, &limits())
        .expect("upgrades")
        .expect("something to upgrade");
    assert_eq!(next.header.body_binding, BINDING);
    let password = next.header.password_slot().expect("password slot");
    assert_eq!((password.binding.as_str(), password.changed), (BINDING, NOW + 10));
    assert_eq!(next.header.revision.n, 1);
    // The device slot is the device's to make new.
    let devices: Vec<_> = next.header.device_slots().collect();
    assert_eq!(devices.len(), 1);
    assert_eq!((devices[0].binding.as_str(), devices[0].id.as_str()), (BINDING_V1, DEVICE_SLOT));
    assert!(next.header.needs_upgrade());
    // What opened it before opens it now.
    let bytes = next.to_bytes();
    let read = Container::parse(&bytes, &limits()).expect("parses");
    assert_eq!(read.data_key_with_password(PASSWORD).expect("password"), data_key);
    assert_eq!(read.data_key_with_device(&key_of(DEVICE_KEY)).expect("device").0, data_key);
    assert_eq!(read.open_image(&data_key).expect("body").as_slice(), IMAGE);
    // A second unlock with the password has nothing left to make new.
    assert!(read
        .upgraded_by_password(&data_key, PASSWORD, cheap(), NOW + 20, &limits())
        .expect("checks")
        .is_none());
}

#[test]
fn the_first_unlock_with_the_device_key_makes_its_slot_and_the_body_new() {
    let container = golden();
    let data_key = key_of(DATA_KEY);
    let device_key = key_of(DEVICE_KEY);
    let next = container
        .upgraded_by_device(&data_key, &device_key, NOW + 10, &limits())
        .expect("upgrades")
        .expect("something to upgrade");
    assert_eq!(next.header.body_binding, BINDING);
    let slot = next.header.device_slots().next().expect("device slot");
    assert_eq!(
        (slot.binding.as_str(), slot.id.as_str(), slot.label.as_str(), slot.kind),
        (BINDING, DEVICE_SLOT, "Pixel 8", SlotKind::Device)
    );
    assert_eq!((slot.created, slot.changed), (1_790_000_100, NOW + 10));
    // The password slot is the password's to make new.
    assert_eq!(next.header.password_slot().map(|s| s.binding.as_str()), Some(BINDING_V1));
    let read = Container::parse(&next.to_bytes(), &limits()).expect("parses");
    assert_eq!(read.data_key_with_device(&device_key).expect("device").0, data_key);
    assert_eq!(read.data_key_with_password(PASSWORD).expect("password"), data_key);
    assert_eq!(read.open_image(&data_key).expect("body").as_slice(), IMAGE);
    assert!(read
        .upgraded_by_device(&data_key, &device_key, NOW + 20, &limits())
        .expect("checks")
        .is_none());
    // Both unlocks done: nothing in the file is bound the earlier way.
    let both = read
        .upgraded_by_password(&data_key, PASSWORD, cheap(), NOW + 30, &limits())
        .expect("upgrades")
        .expect("the password slot");
    assert!(!both.header.needs_upgrade());
    // Another key is no device of this vault.
    let other = SecretKey::random().expect("random");
    assert_eq!(
        container.upgraded_by_device(&data_key, &other, NOW, &limits()),
        Err(VaultError::WrongKey)
    );
}

#[test]
fn a_save_of_a_container_of_version_1_seals_the_body_as_this_build_does() {
    let container = golden();
    let data_key = key_of(DATA_KEY);
    let saved = container
        .reseal(&data_key, "Golden", IMAGE, 3, NOW, &limits())
        .expect("sealed");
    assert_eq!(saved.header.body_binding, BINDING);
    // The slots are the file's, and stay as they are.
    assert_eq!(saved.header.slots, container.header.slots);
    assert_eq!(saved.open_image(&data_key).expect("body").as_slice(), IMAGE);
    assert_eq!(saved.data_key_with_password(PASSWORD).expect("password"), data_key);
}

#[test]
fn a_whole_vault_file_of_version_1_opens_and_the_unlock_makes_it_new() {
    let (state, vault) =
        file::unlock(SAMPLE_V1, Unlock::Password("master"), &limits()).expect("opens");
    assert_eq!(vault.items, sample_vault().items);
    assert_eq!(state.id, ID);
    assert_eq!(state.data_key, key_of(SAMPLE_DATA_KEY));
    let (bytes, next) = file::upgrade(
        SAMPLE_V1,
        &state,
        UpgradeBy::Password("master"),
        cheap(),
        NOW + 10,
        &limits(),
    )
    .expect("upgrades")
    .expect("something to upgrade");
    assert_eq!(&bytes[..5], b"AZX\x05\x02");
    assert_eq!(next.header.body_binding, BINDING);
    assert_eq!(next.header.password_slot().map(|s| s.binding.as_str()), Some(BINDING));
    assert_eq!(next.data_key, state.data_key);
    // The file opens as it did, and the device slot of the earlier build is still there.
    let (_, again) = file::unlock(&bytes, Unlock::Password("master"), &limits()).expect("opens");
    assert_eq!(again.items, sample_vault().items);
    let header = Container::peek(&bytes, &limits()).expect("header");
    assert_eq!(header.device_slots().count(), 1);
    assert!(header.device_slots().all(|s| s.binding == BINDING_V1));
    assert!(file::upgrade(
        &bytes,
        &next,
        UpgradeBy::Password("master"),
        cheap(),
        NOW + 20,
        &limits()
    )
    .expect("checks")
    .is_none());
    // A save of the upgraded file works from its state.
    let saved = file::save(Some(&bytes), &next, &again, NOW + 30, &limits()).expect("saved");
    let (_, after) = file::unlock(&saved.bytes, Unlock::Password("master"), &limits()).expect("opens");
    assert_eq!(after.items, sample_vault().items);
}

#[test]
fn a_save_of_a_whole_file_of_version_1_writes_the_new_layout_and_keeps_the_slots() {
    let (state, mut vault) =
        file::unlock(SAMPLE_V1, Unlock::Password("master"), &limits()).expect("opens");
    let id = vault.items[0].id.clone();
    vault.items[0].notes = "changed after the unlock".to_string();
    let saved = file::save(Some(SAMPLE_V1), &state, &vault, NOW + 10, &limits()).expect("saved");
    assert_eq!(&saved.bytes[..5], b"AZX\x05\x02");
    let header = Container::peek(&saved.bytes, &limits()).expect("header");
    assert_eq!(header.body_binding, BINDING);
    // The slots are the file's: a save does not make them new.
    assert!(header.slots.iter().all(|s| s.binding == BINDING_V1));
    let (_, read) = file::unlock(&saved.bytes, Unlock::Password("master"), &limits()).expect("opens");
    assert_eq!(read.get(&id).map(|i| i.notes.as_str()), Some("changed after the unlock"));
    let device_key = key_of(SAMPLE_DEVICE_KEY);
    assert!(file::unlock(&saved.bytes, Unlock::Device(&device_key), &limits()).is_ok());
}

#[test]
fn a_new_master_password_on_a_file_of_version_1_makes_the_password_slot_new_and_copies_the_body() {
    let (state, _) = file::unlock(SAMPLE_V1, Unlock::Password("master"), &limits()).expect("opens");
    let (bytes, next) =
        file::change_password(SAMPLE_V1, &state, "a new master password", cheap(), NOW + 10, &limits())
            .expect("changed");
    let before = Container::parse(SAMPLE_V1, &limits()).expect("parses");
    let after = Container::parse(&bytes, &limits()).expect("parses");
    assert_eq!(after.body, before.body, "nothing is sealed again");
    assert_eq!(after.header.body_binding, BINDING_V1);
    assert_eq!(after.header.password_slot().map(|s| s.binding.as_str()), Some(BINDING));
    assert_eq!(next.data_key, state.data_key);
    assert!(file::unlock(&bytes, Unlock::Password("a new master password"), &limits()).is_ok());
    assert_eq!(
        file::unlock(&bytes, Unlock::Password("master"), &limits()).err(),
        Some(VaultError::WrongPassword)
    );
    // The device of the earlier build still opens it.
    assert!(file::unlock(&bytes, Unlock::Device(&key_of(SAMPLE_DEVICE_KEY)), &limits()).is_ok());
}

#[test]
fn the_device_unlock_of_a_whole_file_of_version_1_makes_its_slot_new() {
    let device_key = key_of(SAMPLE_DEVICE_KEY);
    let (state, vault) =
        file::unlock(SAMPLE_V1, Unlock::Device(&device_key), &limits()).expect("opens");
    assert_eq!(vault.items, sample_vault().items);
    let (bytes, next) = file::upgrade(
        SAMPLE_V1,
        &state,
        UpgradeBy::Device(&device_key),
        cheap(),
        NOW + 10,
        &limits(),
    )
    .expect("upgrades")
    .expect("something to upgrade");
    let header = Container::peek(&bytes, &limits()).expect("header");
    let slot = header.device_slots().next().expect("the device slot");
    assert_eq!((slot.id.as_str(), slot.label.as_str(), slot.binding.as_str()), (SAMPLE_DEVICE_SLOT, "Laptop", BINDING));
    assert_eq!(header.body_binding, BINDING);
    // The password slot waits for the password.
    assert_eq!(header.password_slot().map(|s| s.binding.as_str()), Some(BINDING_V1));
    assert_eq!(next.data_key, state.data_key);
    let (_, again) = file::unlock(&bytes, Unlock::Device(&device_key), &limits()).expect("opens");
    assert_eq!(again.items, sample_vault().items);
    let (_, by_password) = file::unlock(&bytes, Unlock::Password("master"), &limits()).expect("opens");
    assert_eq!(by_password.items, sample_vault().items);
}

#[test]
fn the_earlier_json_file_opens_and_is_made_new_in_two_steps() {
    assert!(is_legacy(EARLIER_JSON));
    assert!(Envelope::parse(EARLIER_JSON).is_ok());
    assert!(matches!(
        Container::parse(EARLIER_JSON, &limits()),
        Err(VaultError::Unsupported(m)) if m.contains("earlier JSON")
    ));
    let (bytes, state, vault) = migrate::upgrade(
        EARLIER_JSON,
        LegacyUnlock::Password("master"),
        NOW,
        &limits(),
    )
    .expect("the first step");
    assert_eq!(vault.items, sample_vault().items);
    let header = Container::peek(&bytes, &limits()).expect("header");
    assert_eq!(header.password_slot().map(|s| s.binding.as_str()), Some(LEGACY_BINDING));
    // The second step is the unlock of the container.
    let (bytes2, next) = file::upgrade(
        &bytes,
        &state,
        UpgradeBy::Password("master"),
        cheap(),
        NOW + 10,
        &limits(),
    )
    .expect("the second step")
    .expect("something to upgrade");
    assert_eq!(next.data_key, state.data_key);
    let header = Container::peek(&bytes2, &limits()).expect("header");
    assert_eq!(header.password_slot().map(|s| s.binding.as_str()), Some(BINDING));
    assert!(!header.needs_upgrade());
    let (_, read) = file::unlock(&bytes2, Unlock::Password("master"), &limits()).expect("opens");
    assert_eq!(read.items, sample_vault().items);
    // The key the earlier build kept in the keychain still opens the vault.
    assert!(file::unlock(&bytes2, Unlock::DataKey(&state.data_key), &limits()).is_ok());
}
