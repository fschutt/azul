//! The flows of the app's end-to-end files, run against the vault file itself on a drive in a
//! temporary folder: unlock with the password, unlock with the device key, change the master
//! password, import, and a vault that two devices edit at once. Each leaves what a user's sync
//! sees: exactly one file.

use std::path::Path;

use azul_pim::testing::TempDir;
use azul_storage::{Drive, LocalDrive};

use crate::container::{Container, SUFFIX};
use crate::file::{self, FileState, Unlock};
use crate::keychain::{
    disable_device_unlock, enable_device_unlock, unlock_with_device, FakeKeychain, Protection,
};
use crate::model::{Item, Kind, Vault};
use crate::testkit::{cheap, create_file, limits, sample_vault, ID, NOW};

fn key() -> String {
    format!("keys/vaults/{ID}{SUFFIX}")
}

fn files_under(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).expect("a folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(
                    path.strip_prefix(root)
                        .expect("under the root")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    out.sort();
    out
}

/// Makes the vault on `drive` the way the app does.
fn made(drive: &LocalDrive, password: &str) -> FileState {
    let (bytes, state) = create_file(password, &sample_vault());
    drive.put(&key(), &bytes).expect("written");
    state
}

fn unlock_on(drive: &LocalDrive, how: Unlock<'_>) -> Result<(FileState, Vault), crate::crypto::VaultError> {
    file::unlock(&drive.get(&key()).expect("read"), how, &limits())
}

fn save_on(drive: &LocalDrive, state: &FileState, vault: &Vault, now: u64) -> file::Saved {
    let disk = drive.get(&key()).ok();
    let saved = file::save(disk.as_deref(), state, vault, now, &limits()).expect("saved");
    drive.put(&key(), &saved.bytes).expect("written");
    saved
}

#[test]
fn scenario_unlock_with_the_password() {
    let dir = TempDir::create();
    let drive = LocalDrive::without_manifest(&dir.0);
    made(&drive, "correct horse");
    assert!(unlock_on(&drive, Unlock::Password("wrong")).is_err());
    let (_, vault) = unlock_on(&drive, Unlock::Password("correct horse")).expect("unlocks");
    assert_eq!(vault.items.len(), 3);
    assert_eq!(files_under(&dir.0), vec![key()], "one file, nothing next to it");
}

#[test]
fn scenario_unlock_with_the_device_key() {
    let dir = TempDir::create();
    let drive = LocalDrive::without_manifest(&dir.0);
    let state = made(&drive, "correct horse");
    let keychain = FakeKeychain::new();
    let disk = drive.get(&key()).expect("read");
    let (bytes, state) =
        enable_device_unlock(&keychain, &disk, &state, "This computer", Protection::Biometric, NOW + 1, &limits())
            .expect("enabled");
    drive.put(&key(), &bytes).expect("written");
    // The next launch: no password typed.
    let (_, vault) =
        unlock_with_device(&keychain, &drive.get(&key()).expect("read"), ID, &limits()).expect("device unlock");
    assert_eq!(vault.items.len(), 3);
    // Touch ID is cancelled: the password is the way in.
    keychain.set_user_present(false);
    assert!(unlock_with_device(&keychain, &drive.get(&key()).expect("read"), ID, &limits()).is_err());
    assert!(unlock_on(&drive, Unlock::Password("correct horse")).is_ok());
    // Turned off: the key and the slot are gone.
    keychain.set_user_present(true);
    let (bytes, _) =
        disable_device_unlock(&keychain, &drive.get(&key()).expect("read"), &state, None, &limits())
            .expect("disabled");
    drive.put(&key(), &bytes).expect("written");
    assert!(unlock_with_device(&keychain, &bytes, ID, &limits()).is_err());
    assert_eq!(Container::peek(&bytes, &limits()).expect("header").device_slots().count(), 0);
}

#[test]
fn scenario_change_the_master_password() {
    let dir = TempDir::create();
    let drive = LocalDrive::without_manifest(&dir.0);
    let state = made(&drive, "first password");
    let keychain = FakeKeychain::new();
    let (bytes, state) = enable_device_unlock(
        &keychain, &drive.get(&key()).expect("read"), &state, "d", Protection::DeviceUnlocked, NOW + 1, &limits(),
    )
    .expect("enabled");
    drive.put(&key(), &bytes).expect("written");
    let before = Container::parse(&drive.get(&key()).expect("read"), &limits()).expect("parses");
    let (bytes, _) = file::change_password(
        &drive.get(&key()).expect("read"), &state, "second password", cheap(), NOW + 2, &limits(),
    )
    .expect("changed");
    drive.put(&key(), &bytes).expect("written");
    let after = Container::parse(&drive.get(&key()).expect("read"), &limits()).expect("parses");
    assert_eq!(after.body, before.body, "the content was not re-encrypted");
    assert!(unlock_on(&drive, Unlock::Password("first password")).is_err());
    assert!(unlock_on(&drive, Unlock::Password("second password")).is_ok());
    // The device unlock survived the change.
    assert!(unlock_with_device(&keychain, &drive.get(&key()).expect("read"), ID, &limits()).is_ok());
    assert_eq!(files_under(&dir.0), vec![key()]);
}

#[test]
fn scenario_import() {
    let dir = TempDir::create();
    let drive = LocalDrive::without_manifest(&dir.0);
    made(&drive, "pw");
    let (state, mut vault) = unlock_on(&drive, Unlock::Password("pw")).expect("unlocks");
    // What an import of a browser's CSV leaves: new items with a folder and their own dates.
    for n in 0..25 {
        let mut item = Item::new(Kind::Login, &format!("imported {n}"), NOW + 5);
        item.username = format!("user{n}@example.org");
        item.password = format!("pw-{n}");
        item.urls = vec![format!("https://site{n}.example.org/login")];
        item.folder = "Imported/Chrome".to_string();
        vault.items.push(item);
    }
    let saved = save_on(&drive, &state, &vault, NOW + 5);
    assert_eq!(saved.stats.added, 25);
    let (_, read) = unlock_on(&drive, Unlock::Password("pw")).expect("unlocks");
    assert_eq!(read.items.len(), 28);
    assert_eq!(read.items.iter().filter(|i| i.folder == "Imported/Chrome").count(), 25);
    assert_eq!(files_under(&dir.0), vec![key()]);
}

#[test]
fn scenario_two_devices_edit_one_synced_file() {
    // The two devices have the same file; each saves; the sync delivers one device's file over
    // the other's at the wrong time. Nothing is lost.
    let dir_a = TempDir::create();
    let dir_b = TempDir::create();
    let a = LocalDrive::without_manifest(&dir_a.0);
    let b = LocalDrive::without_manifest(&dir_b.0);
    made(&a, "pw");
    b.put(&key(), &a.get(&key()).expect("read")).expect("synced");
    let (state_a, mut va) = unlock_on(&a, Unlock::Password("pw")).expect("A");
    let (state_b, mut vb) = unlock_on(&b, Unlock::Password("pw")).expect("B");
    va.items[0].password = "changed on A".to_string();
    va.items[0].modified = NOW + 10;
    let saved_a = save_on(&a, &state_a, &va, NOW + 10);
    vb.items.push(Item::new(Kind::Note, "written on B", NOW + 11));
    let saved_b = save_on(&b, &state_b, &vb, NOW + 11);
    // The sync brings B's file to A and A's file to B (each overwrites): A's device sees a file it
    // did not write, merges and writes.
    let file_a = a.get(&key()).expect("read");
    let file_b = b.get(&key()).expect("read");
    a.put(&key(), &file_b).expect("synced B -> A");
    let saved_a2 = save_on(&a, &saved_a.state, &va, NOW + 12);
    let merged = saved_a2.merged.expect("A found B's file and merged");
    assert!(merged.items.iter().any(|i| i.title == "written on B"));
    assert!(merged.items.iter().any(|i| i.password == "changed on A"));
    // B receives A's merged file and has both changes too.
    b.put(&key(), &a.get(&key()).expect("read")).expect("synced A -> B");
    let (_, on_b) = unlock_on(&b, Unlock::Password("pw")).expect("B opens");
    assert_eq!(on_b.items.len(), 4);
    assert!(on_b.items.iter().any(|i| i.password == "changed on A"));
    let _ = (file_a, saved_b);
}
