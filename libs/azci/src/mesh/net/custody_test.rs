use azul_storage::keyring::{CountingKeyring, GatedKeyring, KeyringGate};

use super::*;
use crate::mesh::net::{keys, scratch};

fn nothing(_: &str) -> Option<String> {
    None
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// The machine of an earlier version: `node.key` and `owner.key` in the clear. With a keyring both move into one
/// entry, the machine keeps its id and its owner key, and no file holds a secret any more.
#[test]
fn the_key_files_of_an_earlier_version_move_into_one_entry_of_the_keyring() {
    let keep = scratch("custody-move");
    let old = Home::without_keyring(keep.to_path_buf());
    let identity = keys::load_or_create(&old).unwrap();
    let owner = keys::create_owner(&old).unwrap();
    let secrets: Vec<String> = [old.key_file(), old.owner_key_file()]
        .iter()
        .flat_map(|path| text(path).lines().filter_map(|l| l.strip_prefix("sign=").or(l.strip_prefix("iroh="))).map(str::to_string).collect::<Vec<_>>())
        .collect();
    assert_eq!(secrets.len(), 3);

    let ring = Arc::new(CountingKeyring::new());
    let home = Home::with_keys(keep.to_path_buf(), ring.clone());
    assert_eq!(keys::load_or_create(&home).unwrap().id_hex(), identity.id_hex());
    assert_eq!(keys::load_owner(&home).unwrap().unwrap().verify.to_bytes(), owner.verify.to_bytes());
    assert_eq!(ring.names(), [format!("mesh/keys/{}", identity.id_hex())], "one entry, so one question of the system");
    for path in [home.key_file(), home.owner_key_file()] {
        let left = text(&path);
        assert!(secrets.iter().all(|secret| !left.contains(secret.as_str())), "{}", path.display());
    }
    assert_eq!(state(&home).unwrap().0, "keyring");

    // the next command reads both keys with one read of the keyring, and its id with none
    let (before, _, _) = ring.counts();
    let next = Home::with_keys(keep.to_path_buf(), ring.clone());
    assert_eq!(keys::own_id(&next).unwrap(), Some(identity.id_hex()));
    assert_eq!(ring.counts().0, before);
    keys::load_or_create(&next).unwrap();
    keys::load_owner(&next).unwrap().unwrap();
    keys::load_or_create(&next).unwrap();
    assert_eq!(ring.counts().0, before + 1);
}

/// The key is in the keyring and the keyring does not answer (locked, a build without one, a session over ssh): an
/// error that says so. The machine never gets a second id.
#[test]
fn a_keyring_that_does_not_answer_is_an_error_and_not_a_new_machine() {
    let keep = scratch("custody-locked");
    let ring = Arc::new(CountingKeyring::new());
    let first = keys::load_or_create(&Home::with_keys(keep.to_path_buf(), ring.clone())).unwrap().id_hex();
    let reference = text(&keep.join("node.key"));
    let locked = Home::with_keys(keep.to_path_buf(), Arc::new(GatedKeyring::new(ring.clone(), KeyringGate::closed())));
    for home in [locked, Home::without_keyring(keep.to_path_buf())] {
        let why = keys::load_or_create(&home).err().unwrap();
        assert!(why.contains("No new key was made"), "{why}");
        assert_eq!(keys::own_id(&home).unwrap(), Some(first.clone()), "the id is still known");
    }
    assert_eq!(text(&keep.join("node.key")), reference);
    assert_eq!(keys::load_or_create(&Home::with_keys(keep.to_path_buf(), ring)).unwrap().id_hex(), first);
}

#[test]
fn a_machine_that_nobody_sits_at_keeps_its_keys_in_files_and_says_so() {
    let keep = scratch("custody-rules");
    let dir = keep.to_path_buf();
    let ssh = |name: &str| (name == "SSH_CONNECTION").then(|| "10.0.0.1 1 10.0.0.2 22".to_string());
    let asked = |name: &str| (name == "AZCI_KEYS").then(|| "file".to_string());
    assert_eq!(file_rule(&dir, &nothing, false), None);
    assert!(file_rule(&dir, &nothing, true).unwrap().contains("before anybody logs in"));
    assert!(file_rule(&dir, &ssh, false).unwrap().contains("ssh"));
    assert_eq!(file_rule(&dir, &asked, false), Some("AZCI_KEYS=file"));

    let home = Home::without_keyring(dir.clone());
    assert!(state(&home).is_none(), "no key yet");
    keys::load_or_create(&home).unwrap();
    let (word, sentence) = state(&home).unwrap();
    assert_eq!(word, "file");
    assert!(sentence.contains("every program of this user can read"), "{sentence}");

    // a key that is in the keyring stays there, whoever asks
    keys::load_or_create(&Home::with_keys(dir.clone(), Arc::new(CountingKeyring::new()))).unwrap();
    assert_eq!(file_rule(&dir, &ssh, true), None);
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
    std::fs::rename(&kept, home.owner_key_file()).unwrap();
    assert_eq!(keys::load_owner(&home).unwrap().unwrap().verify.to_bytes(), first.verify.to_bytes());
}
