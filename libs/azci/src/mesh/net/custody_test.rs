use std::time::SystemTime;

use azul_storage::keyring::{CountingKeyring, GatedKeyring, KeyringGate};

use super::*;
use crate::mesh::net::{keys, scratch};

fn nothing(_: &str) -> Option<String> {
    None
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// The first command was longer ago than the wait of the move.
fn time_passes(home: &Home) {
    let before = SystemTime::now() - 2 * key_file::CONFIRM_AFTER;
    for path in [home.key_file(), home.owner_key_file()] {
        if let Ok(file) = std::fs::File::options().write(true).open(path) {
            file.set_modified(before).unwrap();
        }
    }
}

/// The secret lines of the key files in `home`.
fn secrets_in(home: &Home) -> Vec<String> {
    [home.key_file(), home.owner_key_file()]
        .iter()
        .flat_map(|path| text(path).lines().filter_map(|l| l.strip_prefix("sign=").or(l.strip_prefix("iroh="))).map(str::to_string).collect::<Vec<_>>())
        .collect()
}

/// The machine of an earlier version: `node.key` and `owner.key` in the clear. With a keyring both move there with the second command,
/// the machine keeps its id and its owner key, and no file holds a secret any more.
#[test]
fn the_key_files_of_an_earlier_version_move_into_the_keyring() {
    let keep = scratch("custody-move");
    let old = Home::without_keyring(keep.to_path_buf());
    let identity = keys::load_or_create(&old).unwrap();
    let owner = keys::create_owner(&old).unwrap();
    let secrets = secrets_in(&old);
    assert_eq!(secrets.len(), 3);

    let ring = Arc::new(CountingKeyring::new());
    for command in 1..=2 {
        let home = Home::with_keys(keep.to_path_buf(), ring.clone());
        assert_eq!(keys::load_or_create(&home).unwrap().id_hex(), identity.id_hex());
        assert_eq!(keys::load_owner(&home).unwrap().unwrap().verify.to_bytes(), owner.verify.to_bytes());
        if command == 1 {
            assert_eq!(secrets_in(&home), secrets, "the first command leaves the files");
            assert_eq!(state(&home).unwrap().0, "file");
            time_passes(&home);
        }
    }
    let home = Home::with_keys(keep.to_path_buf(), ring.clone());
    let owner_id = owner.verify.bundle_id().to_hex();
    assert_eq!(ring.names(), [format!("mesh/node/{}", identity.id_hex()), format!("mesh/owner/{owner_id}")]);
    for path in [home.key_file(), home.owner_key_file()] {
        let left = text(&path);
        assert!(secrets.iter().all(|secret| !left.contains(secret.as_str())), "{}", path.display());
    }
    assert_eq!(state(&home).unwrap().0, "keyring");

    // a command reads each key once, however often it needs it, and its id without the keyring
    let (before, _, _) = ring.counts();
    assert_eq!(keys::own_id(&home).unwrap(), Some(identity.id_hex()));
    assert_eq!(ring.counts().0, before);
    keys::load_or_create(&home).unwrap();
    keys::load_owner(&home).unwrap().unwrap();
    keys::load_or_create(&home).unwrap();
    assert_eq!(ring.counts().0, before + 2);
}

/// The key is in the keyring and the keyring does not answer (locked, a build without one, a session over ssh): an
/// error that says so. The machine never gets a second id.
#[test]
fn a_keyring_that_does_not_answer_is_an_error_and_not_a_new_machine() {
    let keep = scratch("custody-locked");
    let ring = Arc::new(CountingKeyring::new());
    let first = keys::load_or_create(&Home::with_keys(keep.to_path_buf(), ring.clone())).unwrap().id_hex();
    let reference = text(&keep.join("node.key"));
    assert!(reference.starts_with(key_file::REFERENCE_HEADER), "a new key never touches the disk");
    let locked = Home::with_keys(keep.to_path_buf(), Arc::new(GatedKeyring::new(ring.clone(), KeyringGate::closed())));
    let empty = Home::with_keys(keep.to_path_buf(), Arc::new(CountingKeyring::new()));
    for home in [locked, empty, Home::without_keyring(keep.to_path_buf())] {
        let why = keys::load_or_create(&home).err().unwrap();
        assert!(why.contains("No new key was made"), "{why}");
        assert_eq!(keys::own_id(&home).unwrap(), Some(first.clone()), "the id is still known");
    }
    assert_eq!(text(&keep.join("node.key")), reference);
    assert_eq!(keys::load_or_create(&Home::with_keys(keep.to_path_buf(), ring)).unwrap().id_hex(), first);
}

/// AzWorkspace reads the keys of azci with its own keyring. It moves none, because the azci of the computer may not find them there.
#[test]
fn another_program_reads_the_keys_and_moves_none() {
    let keep = scratch("custody-reading");
    let old = Home::without_keyring(keep.to_path_buf());
    let identity = keys::load_or_create(&old).unwrap();
    keys::create_owner(&old).unwrap();
    let secrets = secrets_in(&old);
    let ring = Arc::new(CountingKeyring::new());
    for _ in 0..2 {
        time_passes(&old);
        let home = Home::for_reading(keep.to_path_buf(), ring.clone());
        assert_eq!(keys::load_or_create(&home).unwrap().id_hex(), identity.id_hex());
        assert!(keys::load_owner(&home).unwrap().is_some());
    }
    assert_eq!(ring.operations(), 0);
    assert_eq!(secrets_in(&old), secrets);
    // and it makes none
    let none = scratch("custody-reading-none");
    assert!(keys::load_or_create(&Home::for_reading(none.to_path_buf(), ring.clone())).is_err());
    assert!(!none.join("node.key").exists() && ring.names().is_empty());
}

#[test]
fn the_rule_says_where_nobody_opens_a_keyring() {
    let keep = scratch("custody-rules");
    let dir = keep.to_path_buf();
    let ssh = |name: &str| (name == "SSH_CONNECTION").then(|| "10.0.0.1 1 10.0.0.2 22".to_string());
    let file = |name: &str| (name == "AZCI_KEYS").then(|| "file".to_string());
    let keyring = |name: &str| (name == "AZCI_KEYS").then(|| "keyring".to_string());
    assert_eq!(file_rule(&dir, "macos", &nothing, false), None);
    assert!(file_rule(&dir, "linux", &nothing, false).unwrap().contains("AZCI_KEYS=keyring"));
    assert!(file_rule(&dir, "windows", &nothing, false).is_some());
    assert_eq!(file_rule(&dir, "linux", &keyring, true), None);
    assert!(file_rule(&dir, "linux", &nothing, true).unwrap().contains("before anybody logs in"));
    assert!(file_rule(&dir, "macos", &ssh, false).unwrap().contains("ssh"));
    assert_eq!(file_rule(&dir, "macos", &file, false), Some("AZCI_KEYS=file"));

    let home = Home::without_keyring(dir.clone());
    assert!(state(&home).is_none(), "no key yet");
    keys::load_or_create(&home).unwrap();
    let (word, sentence) = state(&home).unwrap();
    assert_eq!(word, "file");
    assert!(sentence.contains("every program of this user can read"), "{sentence}");

    // a key that is in the keyring stays there, whoever asks
    let ring = Arc::new(CountingKeyring::new());
    for _ in 0..2 {
        keys::load_or_create(&Home::with_keys(dir.clone(), ring.clone())).unwrap();
        time_passes(&home);
    }
    for rule in [&ssh as &dyn Fn(&str) -> Option<String>, &file, &nothing] {
        assert_eq!(file_rule(&dir, "linux", rule, true), None);
    }
}

/// The owner key of a network that ended is kept under another name, and it is still found in the keyring.
#[test]
fn a_renamed_owner_key_is_still_the_same_key() {
    let keep = scratch("custody-renamed");
    let home = Home::with_keys(keep.to_path_buf(), Arc::new(CountingKeyring::new()));
    keys::load_or_create(&home).unwrap();
    let first = keys::create_owner(&home).unwrap();
    let kept = keep.join("owner-home-abc.key");
    std::fs::rename(home.owner_key_file(), &kept).unwrap();
    let second = keys::create_owner(&home).unwrap();
    assert_ne!(first.verify.to_bytes(), second.verify.to_bytes());
    assert!(keys::create_owner(&home).is_err(), "an owner key is never overwritten");
    std::fs::rename(&kept, home.owner_key_file()).unwrap();
    assert_eq!(keys::load_owner(&home).unwrap().unwrap().verify.to_bytes(), first.verify.to_bytes());
}
