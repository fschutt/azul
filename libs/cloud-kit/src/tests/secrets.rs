//! The secrets file: entries under the OS keyring's names, errors that never show a value.

use std::sync::Arc;

use azul_storage::{
    keyring::{GatedKeyring, KeyringError, KeyringGate, KeyringStore, MemoryKeyring},
    testing::TempDir,
};

use crate::{
    secrets::{credentials_entry, drive_token_entry, FileSecrets},
    state::StateDir,
};

#[test]
fn the_secrets_file_is_a_keyring_for_the_command_lines_drive_keys() {
    let dir = TempDir::new("azcloud-secrets-keyring");
    let secrets = FileSecrets::new(dir.path().join("secrets.json"));
    let keyring: &dyn KeyringStore = &secrets;
    assert_eq!(keyring.get("azul-storage/drive-key/d_1").unwrap(), None);
    keyring
        .set("azul-storage/drive-key/d_1", "{\"kind\": \"drive-key\"}")
        .unwrap();
    assert_eq!(
        secrets.get("azul-storage/drive-key/d_1").unwrap().as_deref(),
        Some("{\"kind\": \"drive-key\"}"),
        "the same entry the file keeps"
    );
    keyring.delete("azul-storage/drive-key/d_1").unwrap();
    keyring.delete("azul-storage/drive-key/d_1").unwrap();
    assert_eq!(keyring.get("azul-storage/drive-key/d_1").unwrap(), None);
    std::fs::write(secrets.path(), "not json sesame").unwrap();
    match keyring.get("x") {
        Err(KeyringError::Failed(why)) => assert!(!why.contains("sesame"), "{why}"),
        other => panic!("not a keyring failure: {other:?}"),
    }
}

#[test]
fn a_secret_is_kept_under_its_keyring_name_and_errors_never_show_it() {
    let dir = TempDir::new("azcloud-secrets");
    let secrets = FileSecrets::new(dir.path().join("secrets.json"));
    assert_eq!(secrets.get("x").unwrap(), None);
    secrets
        .set(&drive_token_entry("d_1"), "dt_f.0.sesame")
        .unwrap();
    secrets.set(&credentials_entry("d_1"), "{}").unwrap();
    assert_eq!(
        secrets.get("azul-storage/azlin/d_1").unwrap().as_deref(),
        Some("dt_f.0.sesame")
    );
    assert_eq!(credentials_entry("d_1"), "azul-storage/s3/d_1");
    assert!(secrets.remove("azul-storage/azlin/d_1").unwrap());
    assert!(!secrets.remove("azul-storage/azlin/d_1").unwrap());
    assert!(!format!("{secrets:?}").contains("sesame"));
    std::fs::write(
        secrets.path(),
        r#"{"format": "other", "version": 1, "entries": {"a": "sesame"}}"#,
    )
    .unwrap();
    let err = secrets.get("a").unwrap_err().to_string();
    assert!(!err.contains("sesame"), "{err}");
    std::fs::write(secrets.path(), r#"{"format": "azcloud.secrets", "entries": "sesame"}"#)
        .unwrap();
    let err = secrets.get("a").unwrap_err().to_string();
    assert!(!err.contains("sesame"), "a file that does not parse is not quoted: {err}");
}

/// AZ-K7: the secrets file is a plain file. It says so, and a drive's key goes into it only when
/// the user allowed it (the command line's `--allow-plain-secrets`); a credential does either way.
#[cfg(feature = "encryption")]
#[test]
fn az_k7_the_secrets_file_takes_a_drives_key_only_when_the_user_allowed_it() {
    use azul_storage::{
        crypto::{device::plan_drive_key, DriveKey},
        footprint::{Allow, KeyEntry, Protection},
    };

    let dir = TempDir::new("azcloud-secrets-plain");
    let path = dir.path().join("secrets.json");
    let file = FileSecrets::new(path.clone());
    assert_eq!(file.protection(), Protection::PlainFile { allow: Allow::Nothing });

    let key = DriveKey::generate().unwrap();
    let refused = plan_drive_key(&file, "d_1", &key).unwrap_err().to_string();
    assert!(refused.contains("plain file"), "{refused}");
    assert!(!refused.contains("sesame"), "{refused}");
    assert!(!path.exists(), "nothing was written for a refused key");

    // A credential is kept in it all the same.
    file.set(&credentials_entry("d_1"), "{}").unwrap();
    file.set(&drive_token_entry("d_1"), "dt_f.0.sesame").unwrap();

    let allowed = file.clone().allowing(Allow::PlainSecrets);
    assert_eq!(allowed.protection(), Protection::PlainFile { allow: Allow::PlainSecrets });
    plan_drive_key(&allowed, "d_1", &key).unwrap();
    assert!(allowed.get(&KeyEntry::PlannedKey.name("d_1")).unwrap().is_some());
}

/// AZ-K7: the state folder carries the user's word to every secrets file it hands out - the
/// account holds a copy of the folder, so a command that opened the folder allowed gets it.
#[test]
fn az_k7_the_state_folder_hands_out_a_secrets_file_that_carries_the_users_word() {
    use azul_storage::{
        footprint::{Allow, Protection},
        keyring::KeyringStore,
    };

    let dir = TempDir::new("azcloud-state-plain");
    let state = crate::state::StateDir::open(dir.path()).unwrap();
    assert_eq!(
        state.secrets().protection(),
        Protection::PlainFile { allow: Allow::Nothing }
    );
    let allowed = state.allowing_plain_secrets(Allow::PlainSecrets);
    assert_eq!(
        allowed.clone().secrets().protection(),
        Protection::PlainFile { allow: Allow::PlainSecrets }
    );
}

/// X-DELTA-AZDRIVE-KEYS-26: a change of the secrets file is made under a lock every process on the
/// state folder takes turns at. The whole file was read, changed and written back with nothing held:
/// two processes lost each other's change - a rotated drive token that is lost revokes the device's
/// family. Here the lock is held by "another process" (the test); the change waits for it and lands
/// after, and the file is not touched meanwhile (the old code wrote at once).
#[test]
fn x_delta_azdrive_keys_26_a_change_of_the_secrets_file_waits_for_the_lock_of_the_file() {
    use std::{sync::mpsc, time::Duration};

    use azul_storage::lock::LockDir;

    use crate::secrets::FILE_LOCK;

    let dir = TempDir::new("azcloud-secrets-lock");
    let secrets = FileSecrets::new(dir.path().join("secrets.json"));
    secrets.set("a", "one").unwrap();
    let held = LockDir::new(dir.path().join("locks"))
        .lock(FILE_LOCK, Duration::from_secs(5))
        .unwrap();

    let (done_tx, done) = mpsc::channel();
    let writer = {
        let secrets = secrets.clone();
        std::thread::spawn(move || {
            secrets.set("b", "two").unwrap();
            let removed = secrets.remove("a").unwrap();
            done_tx.send(removed).unwrap();
        })
    };
    assert!(
        done.recv_timeout(Duration::from_millis(300)).is_err(),
        "the change is waiting for the lock of the file"
    );
    assert_eq!(secrets.get("b").unwrap(), None, "and has written nothing");
    assert_eq!(secrets.get("a").unwrap().as_deref(), Some("one"));
    drop(held);
    assert!(done.recv_timeout(Duration::from_secs(10)).unwrap());
    writer.join().unwrap();
    assert_eq!(secrets.get("b").unwrap().as_deref(), Some("two"));
    assert_eq!(secrets.get("a").unwrap(), None);
}

/// X-DELTA-AZDRIVE-KEYS-26: many changes from several threads of one state folder lose none (the
/// threads stand for processes: the lock is the OS's file lock and the process's slot both).
#[test]
fn x_delta_azdrive_keys_26_changes_of_the_secrets_file_from_several_writers_lose_none() {
    let dir = TempDir::new("azcloud-secrets-many");
    let secrets = FileSecrets::new(dir.path().join("secrets.json"));
    let writers: Vec<_> = (0..4)
        .map(|writer| {
            let secrets = secrets.clone();
            std::thread::spawn(move || {
                for i in 0..10 {
                    secrets.set(&format!("w{writer}/e{i}"), "x").unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    for writer in 0..4 {
        for i in 0..10 {
            assert!(
                secrets.get(&format!("w{writer}/e{i}")).unwrap().is_some(),
                "w{writer}/e{i} was lost"
            );
        }
    }
}

/// X-DELTA-AZDRIVE-KEYS-26: the secrets file's `hold` of an entry is a lock of the state folder's
/// `locks/`, not the default's among the threads of this process: another holder of the same lock
/// (another process on the folder) is kept out, and a second `hold` of the entry waits.
#[test]
fn x_delta_azdrive_keys_26_the_hold_of_an_entry_is_a_lock_every_process_on_the_folder_sees() {
    use std::time::Duration;

    use azul_storage::lock::LockDir;

    use crate::secrets::entry_lock;

    let dir = TempDir::new("azcloud-secrets-hold");
    let secrets = FileSecrets::new(dir.path().join("secrets.json"));
    let keyring: &dyn KeyringStore = &secrets;
    let held = keyring.hold("azul-storage/drive-key/d_1").unwrap();
    let other = LockDir::new(dir.path().join("locks"));
    let busy = other
        .lock(
            &entry_lock("azul-storage/drive-key/d_1"),
            Duration::from_millis(100),
        )
        .unwrap_err();
    assert!(busy.is_busy(), "another process is kept out: {busy}");
    // Another entry is not held.
    drop(
        other
            .lock(
                &entry_lock("azul-storage/drive-key/d_2"),
                Duration::from_millis(100),
            )
            .unwrap(),
    );
    drop(held);
    drop(
        other
            .lock(
                &entry_lock("azul-storage/drive-key/d_1"),
                Duration::from_millis(100),
            )
            .unwrap(),
    );
}

/// The bridge of an earlier version kept the drive's session in the file. With a keyring behind it the
/// session moves there, under names that are not AzDrive's, and the file holds no secret any more.
#[test]
fn a_session_in_the_file_moves_into_the_keyring_behind_it() {
    let dir = TempDir::new("azcloud-secrets-behind");
    let token = drive_token_entry("d_1");
    let ring = Arc::new(MemoryKeyring::new());
    ring.set(&token, "the token family of AzDrive").unwrap();
    let old = StateDir::open(dir.path()).unwrap();
    old.secrets().set(&token, "dt_f.0.sesame").unwrap();

    let state = old.clone().with_keyring(ring.clone());
    assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some("dt_f.0.sesame"));
    let left = std::fs::read_to_string(old.secrets().path()).unwrap();
    assert!(!left.contains("sesame"), "{left}");
    state.secrets().set(&token, "dt_f.1.sesame").unwrap();
    assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some("dt_f.1.sesame"));
    assert_eq!(ring.get(&token).unwrap().as_deref(), Some("the token family of AzDrive"), "AzDrive's own session is another one");
    assert!(state.secrets().remove(&token).unwrap());
    assert_eq!(state.secrets().get(&token).unwrap(), None);
    assert!(!format!("{state:?}").contains("sesame"));
}

/// A stop between the write to the keyring and the write of the file leaves the entry in both. A newer token
/// that was put into the file in the meantime wins: the older one, used again, would lock the device out.
#[test]
fn an_entry_that_is_in_both_places_is_the_one_of_the_file() {
    let dir = TempDir::new("azcloud-secrets-both");
    let token = drive_token_entry("d_1");
    let ring = Arc::new(MemoryKeyring::new());
    let state = StateDir::open(dir.path()).unwrap();
    let behind = state.clone().with_keyring(ring.clone());
    behind.secrets().set(&token, "old").unwrap();
    state.secrets().set(&token, "new").unwrap();
    assert_eq!(behind.secrets().get(&token).unwrap().as_deref(), Some("new"));
    assert_eq!(state.secrets().get(&token).unwrap(), None);
}

/// A locked keyring takes nothing out of the file, and the session of the drive goes on from the file.
#[test]
fn a_locked_keyring_costs_no_session() {
    let dir = TempDir::new("azcloud-secrets-locked");
    let token = drive_token_entry("d_1");
    let ring = Arc::new(MemoryKeyring::new());
    let gate = KeyringGate::closed();
    let state = StateDir::open(dir.path()).unwrap();
    state.secrets().set(&token, "dt_f.0.sesame").unwrap();
    let behind = state.clone().with_keyring(Arc::new(GatedKeyring::new(ring.clone(), gate.clone())));
    assert_eq!(behind.secrets().get(&token).unwrap().as_deref(), Some("dt_f.0.sesame"));
    // the token server spent the old token: the new one must be kept somewhere
    behind.secrets().set(&token, "dt_f.1.sesame").unwrap();
    assert_eq!(behind.secrets().get(&token).unwrap().as_deref(), Some("dt_f.1.sesame"));
    assert!(ring.names().is_empty());
    // the keyring opens: the newest token moves in and leaves the file
    gate.open("a click");
    assert_eq!(behind.secrets().get(&token).unwrap().as_deref(), Some("dt_f.1.sesame"));
    assert_eq!(state.secrets().get(&token).unwrap(), None);
    // locked again after the token is in the keyring: the next new one goes into the file and wins afterwards
    gate.close();
    assert!(behind.secrets().get(&token).is_err(), "nothing in the file, and the keyring does not answer");
    behind.secrets().set(&token, "dt_f.2.sesame").unwrap();
    gate.open("a click");
    assert_eq!(behind.secrets().get(&token).unwrap().as_deref(), Some("dt_f.2.sesame"));
    assert_eq!(state.secrets().get(&token).unwrap(), None);
}

/// A drive's key is not a session: a keyring that refuses it is an error, and the file does not get it.
#[test]
fn a_drive_key_that_the_keyring_refuses_does_not_go_into_the_file() {
    let dir = TempDir::new("azcloud-secrets-drive-key");
    let state = StateDir::open(dir.path()).unwrap();
    let locked = Arc::new(GatedKeyring::new(MemoryKeyring::new(), KeyringGate::closed()));
    let behind = state.clone().with_keyring(locked);
    assert!(behind.secrets().set("azul-storage/drive-key/d_1", "sesame").is_err());
    assert!(behind.secrets().get("azul-storage/drive-key/d_1").is_err());
    assert!(!behind.secrets().path().exists());
}
