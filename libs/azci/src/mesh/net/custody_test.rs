use std::time::SystemTime;

use azul_storage::keyring::{CountingKeyring, GatedKeyring, KeyringGate};

use super::*;
use crate::mesh::net::{keys, scratch};

fn nothing(_: &str) -> Option<String> {
    None
}

/// A keyring that keeps its entries for the next run, as the one of a system does, and counts what it is asked.
struct OfTheSystem(Arc<CountingKeyring>);

impl KeyringStore for OfTheSystem {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.0.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.0.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.0.delete(key)
    }

    fn protection(&self) -> Protection {
        Protection::Os
    }
}

fn of_the_system(ring: &Arc<CountingKeyring>) -> Arc<dyn KeyringStore> {
    Arc::new(OfTheSystem(ring.clone()))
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
        let home = Home::with_keys(keep.to_path_buf(), of_the_system(&ring));
        assert_eq!(keys::load_or_create(&home).unwrap().id(), identity.id());
        assert_eq!(keys::load_owner(&home).unwrap().unwrap().verify.to_bytes(), owner.verify.to_bytes());
        if command == 1 {
            assert_eq!(secrets_in(&home), secrets, "the first command leaves the files");
            assert_eq!(state(&home).unwrap().0, "file");
            time_passes(&home);
        }
    }
    let home = Home::with_keys(keep.to_path_buf(), of_the_system(&ring));
    let owner_id = owner.verify.bundle_id().to_hex();
    assert_eq!(ring.names(), [format!("mesh/node/{}", identity.dial()), format!("mesh/owner/{owner_id}")]);
    for path in [home.key_file(), home.owner_key_file()] {
        let left = text(&path);
        assert!(secrets.iter().all(|secret| !left.contains(secret.as_str())), "{}", path.display());
    }
    assert_eq!(state(&home).unwrap().0, "keyring");

    // a command reads each key once, however often it needs it, and its id without the keyring
    let (before, _, _) = ring.counts();
    assert_eq!(keys::own_dial(&home).unwrap(), Some(identity.dial().to_string()));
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
    let first = keys::load_or_create(&Home::with_keys(keep.to_path_buf(), of_the_system(&ring))).unwrap();
    let reference = text(&keep.join("node.key"));
    assert!(reference.starts_with(key_file::REFERENCE_HEADER), "a new key never touches the disk");
    let locked = Home::with_keys(keep.to_path_buf(), Arc::new(GatedKeyring::new(OfTheSystem(ring.clone()), KeyringGate::closed())));
    let empty = Home::with_keys(keep.to_path_buf(), of_the_system(&Arc::new(CountingKeyring::new())));
    for home in [locked, empty, Home::without_keyring(keep.to_path_buf())] {
        let why = keys::load_or_create(&home).err().unwrap();
        assert!(why.contains("No new key was made"), "{why}");
        assert_eq!(keys::own_dial(&home).unwrap(), Some(first.dial().to_string()), "the id is still known");
    }
    assert_eq!(text(&keep.join("node.key")), reference);
    assert_eq!(keys::load_or_create(&Home::with_keys(keep.to_path_buf(), of_the_system(&ring))).unwrap().id(), first.id());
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
        let home = Home::for_reading(keep.to_path_buf(), of_the_system(&ring));
        assert_eq!(keys::load_or_create(&home).unwrap().id(), identity.id());
        assert!(keys::load_owner(&home).unwrap().is_some());
    }
    assert_eq!(ring.operations(), 0);
    assert_eq!(secrets_in(&old), secrets);
    // and it makes none
    let none = scratch("custody-reading-none");
    assert!(keys::load_or_create(&Home::for_reading(none.to_path_buf(), of_the_system(&ring))).is_err());
    assert!(!none.join("node.key").exists() && ring.names().is_empty());
}

/// The listener and the followers of jobs read the keys and move none, whatever the rule says: they could not find a moved key after an
/// update of azci, and nobody is there to answer.
#[test]
fn the_listener_moves_no_key() {
    let keep = scratch("custody-listener");
    let old = Home::without_keyring(keep.to_path_buf());
    let identity = keys::load_or_create(&old).unwrap();
    let secrets = secrets_in_node(&old);
    let ring = Arc::new(CountingKeyring::new());
    for _ in 0..3 {
        time_passes(&old);
        let home = Home::with_keys(keep.to_path_buf(), of_the_system(&ring)).quiet();
        assert_eq!(keys::load_or_create(&home).unwrap().id(), identity.id());
    }
    assert_eq!((ring.operations(), secrets_in_node(&old)), (0, secrets));
}

fn secrets_in_node(home: &Home) -> Vec<String> {
    text(&home.key_file()).lines().map(str::to_string).collect()
}

/// `azci set keys keyring` and `azci set keys file`: all keys of the machine go there and come back, the ones of ended networks too.
#[test]
fn the_keys_go_into_the_keyring_and_come_back() {
    let keep = scratch("custody-settle");
    let old = Home::without_keyring(keep.to_path_buf());
    let identity = keys::load_or_create(&old).unwrap();
    let ended = keys::create_owner(&old).unwrap();
    let ended_file = keep.join("owner-home-ab12.key");
    std::fs::rename(old.owner_key_file(), &ended_file).unwrap();
    let owner = keys::create_owner(&old).unwrap();
    let before = [text(&old.key_file()), text(&old.owner_key_file()), text(&ended_file)];

    let ring = Arc::new(CountingKeyring::new());
    let home = || Home::with_keys(keep.to_path_buf(), of_the_system(&ring));
    keys::settle(&home(), KeysIn::Keyring).unwrap();
    assert_eq!(ring.names().len(), 3);
    time_passes(&old);
    std::fs::File::options().write(true).open(&ended_file).unwrap().set_modified(SystemTime::now() - 2 * key_file::CONFIRM_AFTER).unwrap();
    // any command that reads the key of the machine finishes the move of the ended network's key as well
    keys::load_or_create(&home()).unwrap();
    keys::load_owner(&home()).unwrap().unwrap();
    for path in [old.key_file(), old.owner_key_file(), ended_file.clone()] {
        assert!(text(&path).starts_with(key_file::REFERENCE_HEADER), "{}", path.display());
    }

    keys::settle(&home(), KeysIn::File).unwrap();
    assert_eq!([text(&old.key_file()), text(&old.owner_key_file()), text(&ended_file)], before);
    // a build without a keyring works again
    assert_eq!(keys::load_or_create(&old).unwrap().id(), identity.id());
    assert_eq!(keys::load_owner(&old).unwrap().unwrap().verify.to_bytes(), owner.verify.to_bytes());
    assert_ne!(owner.verify.to_bytes(), ended.verify.to_bytes());
}

#[test]
fn the_rule_says_where_the_keys_belong() {
    let keep = scratch("custody-rules");
    let dir = keep.to_path_buf();
    let ssh = |name: &str| (name == "SSH_CONNECTION").then(|| "10.0.0.1 1 10.0.0.2 22".to_string());
    let sudo = |name: &str| (name == "SUDO_UID").then(|| "501".to_string());
    let rule = |get: &dyn Fn(&str) -> Option<String>, choice: Option<KeysIn>, lingers: bool, not_by_itself: Option<&'static str>| {
        file_rule(&Facts { get, choice, lingers, not_by_itself })
    };
    // no word of the person: only where every azci finds them
    assert_eq!(rule(&nothing, None, false, None), None);
    assert_eq!(rule(&nothing, None, false, Some("no signature")), Some("no signature"));
    assert!(rule(&nothing, None, true, None).unwrap().contains("before anybody logs in"));
    // the word of the person
    assert_eq!(rule(&nothing, Some(KeysIn::Keyring), true, Some("no signature")), None);
    assert_eq!(rule(&nothing, Some(KeysIn::File), false, None), Some("the setting keys of azci says so"));
    // over ssh and under sudo nothing moves, whatever was said
    for choice in [None, Some(KeysIn::Keyring)] {
        assert!(rule(&ssh, choice, false, None).unwrap().contains("ssh"));
        assert!(rule(&sudo, choice, false, None).unwrap().contains("sudo"));
    }

    let home = Home::without_keyring(dir.clone());
    assert!(state(&home).is_none(), "no key yet");
    keys::load_or_create(&home).unwrap();
    let (word, sentence) = state(&home).unwrap();
    assert_eq!(word, "file");
    assert!(sentence.contains("every program of this user can read"), "{sentence}");

}

/// The key of the machine is in the keyring and the owner key still in its file. A command under sudo or over ssh reads both, moves
/// none, and a new key goes into a file: the keyring of that command is another one, or nobody opens it.
#[test]
fn under_a_rule_for_files_keys_are_read_everywhere_and_go_into_files() {
    let keep = scratch("custody-mixed");
    let old = Home::without_keyring(keep.to_path_buf());
    let identity = keys::load_or_create(&old).unwrap();
    let ring = Arc::new(CountingKeyring::new());
    for _ in 0..2 {
        keys::load_or_create(&Home::by_rule(keep.to_path_buf(), of_the_system(&ring), None)).unwrap();
        time_passes(&old);
    }
    assert!(text(&old.key_file()).starts_with(key_file::REFERENCE_HEADER));
    let owner = keys::create_owner(&old).unwrap();
    let in_file = text(&old.owner_key_file());
    for _ in 0..3 {
        time_passes(&old);
        let sudo = Home::by_rule(keep.to_path_buf(), of_the_system(&ring), Some("this command runs under sudo"));
        assert_eq!(keys::load_or_create(&sudo).unwrap().id(), identity.id());
        assert_eq!(keys::load_owner(&sudo).unwrap().unwrap().verify.to_bytes(), owner.verify.to_bytes());
    }
    assert_eq!((ring.names().len(), text(&old.owner_key_file())), (1, in_file));
    std::fs::rename(old.owner_key_file(), keep.join("owner-home-ab12.key")).unwrap();
    let sudo = Home::by_rule(keep.to_path_buf(), of_the_system(&ring), Some("this command runs under sudo"));
    keys::create_owner(&sudo).unwrap();
    assert!(!text(&old.owner_key_file()).starts_with(key_file::REFERENCE_HEADER));
    assert_eq!(ring.names().len(), 1);
}

/// `azci set keys file` is refused half way (the person says no to a dialog): the machine still says that its keys are in the keyring, and
/// the next try brings all of them back.
#[test]
fn a_way_back_that_is_refused_half_way_goes_on_with_the_next_try() {
    struct Refuses(OfTheSystem, &'static str);
    impl KeyringStore for Refuses {
        fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
            if key.contains(self.1) { Err(KeyringError::Denied) } else { self.0.get(key) }
        }
        fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
            self.0.set(key, secret)
        }
        fn delete(&self, key: &str) -> Result<(), KeyringError> {
            self.0.delete(key)
        }
        fn protection(&self) -> Protection {
            Protection::Os
        }
    }
    let keep = scratch("custody-half-way");
    let ring = Arc::new(CountingKeyring::new());
    let home = Home::with_keys(keep.to_path_buf(), of_the_system(&ring));
    keys::load_or_create(&home).unwrap();
    keys::create_owner(&home).unwrap();
    for refused in ["mesh/owner/", "mesh/node/"] {
        let refusing = Home::by_rule(keep.to_path_buf(), Arc::new(Refuses(OfTheSystem(ring.clone()), refused)), Some("the setting keys of azci says so"));
        assert!(keys::settle(&refusing, KeysIn::File).is_err());
        assert!(has_reference(&keep) && text(&home.key_file()).starts_with(key_file::REFERENCE_HEADER), "{refused}");
    }
    let next = Home::by_rule(keep.to_path_buf(), of_the_system(&ring), Some("the setting keys of azci says so"));
    keys::settle(&next, KeysIn::File).unwrap();
    assert!(!has_reference(&keep));
    keys::load_or_create(&Home::without_keyring(keep.to_path_buf())).unwrap();
    assert!(keys::load_owner(&Home::without_keyring(keep.to_path_buf())).unwrap().is_some());
}

/// A machine that leaves its network has no keys any more, in the file and in the keyring. A keyring that does not let go is told, and the machine is out all the same.
#[test]
fn the_keys_of_a_machine_that_leaves_go_from_the_file_and_from_the_keyring() {
    struct Keeps(OfTheSystem);
    impl KeyringStore for Keeps {
        fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
            self.0.get(key)
        }
        fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
            self.0.set(key, secret)
        }
        fn delete(&self, _: &str) -> Result<(), KeyringError> {
            Err(KeyringError::Denied)
        }
        fn protection(&self) -> Protection {
            Protection::Os
        }
    }
    let keep = scratch("custody-leave");
    let ring = Arc::new(CountingKeyring::new());
    let home = Home::with_keys(keep.to_path_buf(), of_the_system(&ring));
    let first = keys::load_or_create(&home).unwrap();
    assert_eq!(ring.names().len(), 1);
    assert_eq!(keys::forget(&home), Ok(keys::Gone::All));
    assert!(ring.names().is_empty() && !home.key_file().exists());
    assert_eq!(keys::forget(&home), Ok(keys::Gone::All), "there are none any more");

    let next = keys::Identity::generate().unwrap();
    keys::keep(&home, &next).unwrap();
    assert_eq!(keys::load_or_create(&home).unwrap().id(), next.id());
    assert_ne!(next.id(), first.id());
    assert!(keys::keep(&home, &first).unwrap_err().contains("never overwritten"));

    let holds = Home::with_keys(keep.to_path_buf(), Arc::new(Keeps(OfTheSystem(ring.clone()))));
    assert!(matches!(keys::forget(&holds), Ok(keys::Gone::EntryStays { .. })));
    assert!(!holds.key_file().exists());
    assert_ne!(keys::load_or_create(&holds).unwrap().id(), next.id(), "nothing refers to the entry that stayed");
}

/// The owner key of a network that ended is kept under another name, and it is still found in the keyring.
#[test]
fn a_renamed_owner_key_is_still_the_same_key() {
    let keep = scratch("custody-renamed");
    let home = Home::with_keys(keep.to_path_buf(), of_the_system(&Arc::new(CountingKeyring::new())));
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

/// A keyring that is locked: a new machine gets its key in the file, and a later command moves it when the keyring is open.
#[test]
fn a_locked_keyring_leaves_a_new_key_in_the_file() {
    let keep = scratch("custody-new-locked");
    let ring = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    struct Locked(Arc<CountingKeyring>, KeyringGate);
    impl KeyringStore for Locked {
        fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
            if self.1.is_open() { self.0.get(key) } else { Err(KeyringError::Denied) }
        }
        fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
            if self.1.is_open() { self.0.set(key, secret) } else { Err(KeyringError::Denied) }
        }
        fn delete(&self, key: &str) -> Result<(), KeyringError> {
            self.0.delete(key)
        }
        fn protection(&self) -> Protection {
            Protection::Os
        }
    }
    let home = || Home::with_keys(keep.to_path_buf(), Arc::new(Locked(ring.clone(), gate.clone())));
    let first = keys::load_or_create(&home()).unwrap().id();
    let owner = keys::create_owner(&home()).unwrap();
    assert!(!has_reference(&keep) && ring.names().is_empty());
    assert_eq!(state(&home()).unwrap().0, "file");
    gate.open("the person logged in");
    for _ in 0..2 {
        assert_eq!(keys::load_or_create(&home()).unwrap().id(), first);
        assert_eq!(keys::load_owner(&home()).unwrap().unwrap().verify.to_bytes(), owner.verify.to_bytes());
        time_passes(&home());
    }
    assert_eq!(state(&home()).unwrap().0, "keyring");
}

#[test]
fn no_owner_key_is_made_in_a_session_over_ssh() {
    let ssh = |value: &'static str| move |name: &str| (name == "SSH_CONNECTION").then(|| value.to_string());
    let why = owner_key_belongs_here(&ssh("192.0.2.1 50000 192.0.2.2 22")).unwrap_err();
    assert!(why.contains("your own computer") && why.contains(OWNER_KEY_HERE), "{why}");
    assert_eq!(owner_key_belongs_here(&ssh("")), Ok(()));
    assert_eq!(owner_key_belongs_here(&|_| None), Ok(()));
}
