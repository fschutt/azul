//! The work on the vault files in the data tree, on a temporary folder: create, list, unlock, save,
//! a new master password, a device slot, the upgrade of an earlier JSON file, a copy a sync left.

use azul_pim::testing::TempDir;
use azul_storage::{Drive, LocalDrive};
use zeroize::Zeroizing;

use azpasswordcore::{
    container::Container,
    crypto::{Envelope, KdfParams},
    keychain::DeviceSecret,
};

use crate::store::{
    backup_key, file_key, keyring_name, legacy_backup_key, legacy_file_key, read_listing, run, Done,
    Failure, Opened, Work,
};
use crate::vault::{Item, Kind, Vault};

fn cheap() -> Option<KdfParams> {
    Some(KdfParams::with_cost(64, 1, 1).expect("random salt"))
}

fn pw(text: &str) -> Zeroizing<String> {
    Zeroizing::new(text.to_string())
}

fn sample_vault() -> Vault {
    let mut v = Vault::new("Personal", 1);
    let mut item = Item::new(Kind::Login, "CodeHost", 1);
    item.password = "q7#Rt!vW2m".to_string();
    item.folder = "Work".to_string();
    v.items.push(item);
    v
}

fn created(drive: &LocalDrive) -> Opened {
    match run(
        drive,
        Work::Create {
            vault: sample_vault(),
            password: pw("master"),
            kdf: cheap(),
        },
    ) {
        Done::Created(opened) => opened,
        Done::Failed(f) => panic!("create failed: {}", f.message),
        _ => panic!("not created"),
    }
}

fn unlocked(drive: &LocalDrive, key: &str, password: &str) -> Opened {
    match run(
        drive,
        Work::Unlock {
            key: key.to_string(),
            password: pw(password),
        },
    ) {
        Done::Unlocked(opened) => opened,
        Done::Failed(f) => panic!("unlock failed: {}", f.message),
        _ => panic!("not unlocked"),
    }
}

fn failure(done: Done) -> Failure {
    match done {
        Done::Failed(f) => f,
        _ => panic!("expected a failure"),
    }
}

#[test]
fn a_new_vault_is_written_listed_unlocked_saved_and_unlocked_again() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let opened = created(&drive);
    assert_eq!(opened.key, file_key(&opened.vault.id));
    assert!(opened.key.starts_with("keys/vaults/") && opened.key.ends_with(".azvault"));

    let Done::Listed { vaults, problems } = run(&drive, Work::List) else {
        panic!("not listed")
    };
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(vaults.len(), 1);
    assert_eq!(vaults[0].name(), "Personal");
    assert_eq!(vaults[0].id(), opened.vault.id);
    assert!(!vaults[0].legacy);

    let again = unlocked(&drive, &opened.key, "master");
    assert_eq!(again.vault.items, opened.vault.items);
    assert_eq!(again.file.data_key, opened.file.data_key);

    let mut changed = again.vault.clone();
    changed.items[0].title = "CodeHost (example)".to_string();
    changed.items[0].modified = 50;
    let Done::Saved { state, merged, .. } = run(
        &drive,
        Work::Save {
            key: again.key.clone(),
            state: again.file.clone(),
            vault: changed,
        },
    ) else {
        panic!("not saved")
    };
    assert!(merged.is_none());
    assert_eq!(state.header.revision.n, 1);

    let last = unlocked(&drive, &again.key, "master");
    assert_eq!(last.vault.items[0].title, "CodeHost (example)");
}

#[test]
fn a_wrong_password_and_a_stale_device_key_fail_as_such() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let opened = created(&drive);
    let f = failure(run(
        &drive,
        Work::Unlock {
            key: opened.key.clone(),
            password: pw("Master"),
        },
    ));
    assert!(f.wrong_password && !f.wrong_key);
    let stale = azpasswordcore::crypto::SecretKey::random().expect("random");
    let f = failure(run(
        &drive,
        Work::UnlockWithDevice {
            key: opened.key.clone(),
            secret: Zeroizing::new(stale.to_base64().to_string()),
        },
    ));
    assert!(f.wrong_key && !f.wrong_password);
    let f = failure(run(
        &drive,
        Work::Unlock {
            key: file_key("missing"),
            password: pw("master"),
        },
    ));
    assert!(!f.wrong_password && !f.message.is_empty());
}

#[test]
fn a_device_slot_is_added_unlocks_the_vault_and_is_removed() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let opened = created(&drive);
    let Done::DeviceEnabled {
        state,
        slot_id,
        secret,
        ..
    } = run(
        &drive,
        Work::EnableDevice {
            key: opened.key.clone(),
            state: opened.file.clone(),
            label: "test".to_string(),
        },
    ) else {
        panic!("not enabled")
    };
    assert!(DeviceSecret::decode(&secret).is_some());
    assert_eq!(keyring_name(&opened.vault.id), format!("azkeys.vault.{}", opened.vault.id));
    let by_device = match run(
        &drive,
        Work::UnlockWithDevice {
            key: opened.key.clone(),
            secret: secret.clone(),
        },
    ) {
        Done::Unlocked(o) => o,
        _ => panic!("the device key did not open the vault"),
    };
    assert_eq!(by_device.vault.items, opened.vault.items);
    assert!(!by_device.reenroll);
    let Done::DeviceDisabled { .. } = run(
        &drive,
        Work::DisableDevice {
            key: opened.key.clone(),
            state,
            slot_id,
        },
    ) else {
        panic!("not disabled")
    };
    let f = failure(run(
        &drive,
        Work::UnlockWithDevice {
            key: opened.key.clone(),
            secret,
        },
    ));
    assert!(f.wrong_key);
}

#[test]
fn a_new_master_password_opens_and_the_old_one_does_not() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let opened = created(&drive);
    let Done::PasswordChanged { .. } = run(
        &drive,
        Work::ChangePassword {
            key: opened.key.clone(),
            state: opened.file.clone(),
            password: pw("new master"),
            kdf: cheap(),
        },
    ) else {
        panic!("not changed")
    };
    assert!(failure(run(
        &drive,
        Work::Unlock {
            key: opened.key.clone(),
            password: pw("master")
        }
    ))
    .wrong_password);
    let again = unlocked(&drive, &opened.key, "new master");
    assert_eq!(again.vault.items, opened.vault.items);
}

#[test]
fn a_save_keeps_the_previous_file_as_a_backup_and_leaves_one_file_in_the_folder() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let opened = created(&drive);
    let before = drive.get(&opened.key).expect("written");
    let Done::Saved { .. } = run(
        &drive,
        Work::Save {
            key: opened.key.clone(),
            state: opened.file.clone(),
            vault: opened.vault.clone(),
        },
    ) else {
        panic!("not saved")
    };
    assert_eq!(drive.get(&backup_key(&opened.vault.id)).expect("backup"), before);
    assert_ne!(drive.get(&opened.key).expect("written"), before, "a fresh nonce");
    let names: Vec<String> = std::fs::read_dir(dir.0.join("keys").join("vaults"))
        .expect("the folder")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, vec![format!("{}.azvault", opened.vault.id)]);
}

#[test]
fn an_earlier_json_file_is_upgraded_at_the_first_unlock_and_kept_as_a_backup() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let vault = sample_vault();
    let kdf = KdfParams::with_cost(64, 1, 1).expect("salt");
    let (envelope, _) =
        Envelope::create(&vault.id, &vault.name, "master", kdf, &vault.to_json()).expect("sealed");
    let old_key = legacy_file_key(&vault.id);
    drive.put(&old_key, &envelope.to_bytes()).expect("written");

    let Done::Listed { vaults, problems } = run(&drive, Work::List) else {
        panic!("not listed")
    };
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(vaults.len(), 1);
    assert!(vaults[0].legacy);

    let opened = unlocked(&drive, &old_key, "master");
    assert!(opened.upgraded);
    assert_eq!(opened.key, file_key(&vault.id));
    assert_eq!(opened.vault.items, vault.items);
    assert!(drive.get(&old_key).is_err(), "the earlier file left the vault folder");
    assert_eq!(
        drive.get(&legacy_backup_key(&vault.id)).expect("the backup"),
        envelope.to_bytes()
    );
    // The listing now shows the one vault, not legacy.
    let Done::Listed { vaults, .. } = run(&drive, Work::List) else {
        panic!("not listed")
    };
    assert_eq!(vaults.len(), 1);
    assert!(!vaults[0].legacy);
    // And it opens with the password like before.
    let again = unlocked(&drive, &file_key(&vault.id), "master");
    assert!(!again.upgraded);
    assert_eq!(again.vault.items, vault.items);
}

#[test]
fn the_earlier_device_unlock_opens_an_earlier_file_and_asks_for_a_device_key() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let vault = sample_vault();
    let kdf = KdfParams::with_cost(64, 1, 1).expect("salt");
    let (envelope, vault_key) =
        Envelope::create(&vault.id, &vault.name, "master", kdf, &vault.to_json()).expect("sealed");
    let old_key = legacy_file_key(&vault.id);
    drive.put(&old_key, &envelope.to_bytes()).expect("written");
    let Done::Unlocked(opened) = run(
        &drive,
        Work::UnlockWithDevice {
            key: old_key,
            secret: Zeroizing::new(vault_key.to_base64().to_string()),
        },
    ) else {
        panic!("the earlier key did not open the earlier file")
    };
    assert!(opened.upgraded && opened.reenroll);
    assert_eq!(opened.vault.items, vault.items);
}

#[test]
fn a_copy_a_sync_left_next_to_the_file_is_merged_at_the_unlock() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let opened = created(&drive);
    // Another device has the same file and saves one more item into it.
    let other_dir = TempDir::create();
    let other = LocalDrive::new(&other_dir.0);
    other
        .put(&opened.key, &drive.get(&opened.key).expect("the file"))
        .expect("synced");
    let mut more = opened.vault.clone();
    more.items
        .push(Item::new(Kind::Note, "From the other device", 99));
    let Done::Saved { .. } = run(
        &other,
        Work::Save {
            key: opened.key.clone(),
            state: opened.file.clone(),
            vault: more,
        },
    ) else {
        panic!("not saved")
    };
    let copy_bytes = other.get(&opened.key).expect("the other device's file");
    // This device saves an edit of its own; then the sync leaves the other file next to it.
    let mut mine = opened.vault.clone();
    mine.items[0].notes = "edited here".to_string();
    mine.items[0].modified = 77;
    let Done::Saved { .. } = run(
        &drive,
        Work::Save {
            key: opened.key.clone(),
            state: opened.file.clone(),
            vault: mine,
        },
    ) else {
        panic!("not saved")
    };
    let copy_key = format!("keys/vaults/{} (conflicted copy).azvault", opened.vault.id);
    drive.put(&copy_key, &copy_bytes).expect("the copy");

    let Done::Listed { vaults, .. } = run(&drive, Work::List) else {
        panic!("not listed")
    };
    assert_eq!(vaults.len(), 1, "a copy is not a second vault");
    let merged = unlocked(&drive, &opened.key, "master");
    assert_eq!(merged.merged_copies, 1);
    assert!(merged
        .vault
        .items
        .iter()
        .any(|i| i.title == "From the other device"));
    assert!(merged.vault.items.iter().any(|i| i.notes == "edited here"));
    assert!(drive.get(&copy_key).is_err(), "the copy left the folder");
    assert!(drive
        .get(&format!("keys/backups/{} (conflicted copy).azvault", opened.vault.id))
        .is_ok());
    // The merged file is the vault's file; a second unlock finds no copy.
    let again = unlocked(&drive, &opened.key, "master");
    assert_eq!(again.merged_copies, 0);
    assert_eq!(again.vault.items.len(), 2);
    let header = Container::peek(
        &drive.get(&opened.key).expect("written"),
        &azpasswordcore::container::Limits::standard(),
    )
    .expect("a vault file");
    assert_eq!(header.id, opened.vault.id);
}

#[test]
fn a_file_in_the_vault_folder_that_is_no_vault_is_a_problem_not_a_vault() {
    let (vaults, problems) = read_listing(vec![
        ("keys/vaults/broken.azvault".to_string(), b"not a vault".to_vec()),
        ("keys/vaults/other.azkv".to_string(), br#"{"format":"x"}"#.to_vec()),
        ("keys/vaults/notes.txt".to_string(), b"ignored".to_vec()),
    ]);
    assert!(vaults.is_empty());
    assert_eq!(problems.len(), 2);
    assert!(problems[0].contains("broken.azvault"), "{problems:?}");
}

#[test]
fn the_files_live_in_the_keys_folder_and_the_keyring_entry_is_named_after_the_vault() {
    assert_eq!(file_key("abc"), "keys/vaults/abc.azvault");
    assert_eq!(legacy_file_key("abc"), "keys/vaults/abc.azkv");
    assert_eq!(legacy_backup_key("abc"), "keys/vaults/abc.azkv.bak");
    assert_eq!(backup_key("abc"), "keys/backups/abc.azvault");
    assert_eq!(keyring_name("abc"), "azkeys.vault.abc");
    assert_eq!(
        crate::store::audit_key("2026-10-03"),
        "keys/exports/audit-2026-10-03.txt"
    );
}
