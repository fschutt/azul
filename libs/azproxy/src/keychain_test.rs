use azul_storage::{
    keyring::{CountingKeyring, GatedKeyring, KeyringGate, MemoryKeyring},
    testing::TempDir,
};

use super::*;

/// A keyring that answers every call with one error.
struct Refusing(KeyringError);

impl KeyringStore for Refusing {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Err(self.0.clone())
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(self.0.clone())
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(self.0.clone())
    }
}

/// A keyring that takes a text and gives nothing back.
struct Forgetful;

impl KeyringStore for Forgetful {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Ok(None)
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Ok(())
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Ok(())
    }

    fn protection(&self) -> Protection {
        Protection::Os
    }
}

fn home(dir: &TempDir) -> Home {
    Home::new(dir.path().join("home"))
}

fn ring() -> (Arc<MemoryKeyring>, Keychain) {
    let memory = Arc::new(MemoryKeyring::new());
    let keychain = Keychain::in_keyring(Arc::new(OfTheSystem(memory.clone())));
    (memory, keychain)
}

/// A keyring that keeps its entries for the next run, as the one of a system does.
pub(crate) struct OfTheSystem(pub(crate) Arc<MemoryKeyring>);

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

/// The note that the key of `file` is in the keyring was made two minutes ago.
pub(crate) fn time_passes(file: &std::path::Path) {
    let before = std::time::SystemTime::now() - 2 * CONFIRM_AFTER;
    std::fs::File::options().write(true).open(reference_of(file)).unwrap().set_modified(before).unwrap();
}

/// The first version's way: the keys are a file of the home folder.
fn old_file(home: &Home) -> OwnerKeys {
    Keychain::files().owner_keys(home, true).unwrap().keys
}

#[test]
fn a_file_keychain_makes_the_file_once_and_reads_it_back() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let keychain = Keychain::files();
    assert!(!keychain.has_keyring());
    assert_eq!(keychain.owner_keys(&home, false).unwrap_err().code, "no-owner-key");
    let made = keychain.owner_keys(&home, true).unwrap();
    assert!(made.notes.is_empty());
    assert!(home.owner_key_file().is_file());
    assert_eq!(keychain.owner_keys(&home, false).unwrap().publisher(), made.publisher());
}

#[test]
fn a_keyring_holds_the_keys_and_no_file_is_made() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let (memory, keychain) = ring();
    assert!(keychain.has_keyring());
    let made = keychain.owner_keys(&home, true).unwrap();
    assert!(made.notes.is_empty());
    assert!(!home.owner_key_file().exists(), "the keys are not a file");
    assert_eq!(memory.names(), [OWNER_ITEM]);
    let text = memory.get(OWNER_ITEM).unwrap().unwrap();
    assert!(text.starts_with("azproxy-owner-key 1\nsuite 3\n"), "the entry is the versioned key text, of the newest suite");
    assert_eq!(keychain.owner_keys(&home, false).unwrap().publisher(), made.publisher());
}

#[test]
fn without_keys_and_without_create_nothing_is_made() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let (memory, keychain) = ring();
    let error = keychain.owner_keys(&home, false).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (2, "no-owner-key"));
    assert!(memory.names().is_empty());
    assert!(!home.owner_key_file().exists());
}

#[test]
fn the_file_of_the_first_version_moves_into_the_keyring_in_two_commands_and_one_line_says_each() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let before = old_file(&home);
    let (memory, keychain) = ring();
    let held = keychain.owner_keys(&home, false).unwrap();
    assert_eq!(held.publisher(), before.publisher(), "the same keys, not new ones");
    assert_eq!(held.notes.len(), 1, "{:?}", held.notes);
    assert!(held.notes[0].contains("a later command removes") && held.notes[0].contains("owner.key") && held.notes[0].contains(OWNER_SERVICE) && held.notes[0].contains(OWNER_ITEM), "{:?}", held.notes);
    assert!(home.owner_key_file().is_file(), "the file stays for now");
    assert_eq!(memory.names(), [OWNER_ITEM]);
    // at once again: too early, and nothing to say
    let soon = keychain.owner_keys(&home, true).unwrap();
    assert!(soon.notes.is_empty() && home.owner_key_file().is_file());
    time_passes(&home.owner_key_file());
    let later = keychain.owner_keys(&home, true).unwrap();
    assert!(later.notes.len() == 1 && later.notes[0].contains("removed"), "{:?}", later.notes);
    assert!(!home.owner_key_file().exists(), "the file is gone");
    let again = keychain.owner_keys(&home, true).unwrap();
    assert!(again.notes.is_empty(), "the move is told once");
    assert_eq!(again.publisher(), before.publisher());
}

/// The keyring took the keys and lost them before the next command (the power went, a debug build keeps its keyring in memory). The
/// file is still there, and both keys are the ones of before.
#[test]
fn a_keyring_that_loses_the_keys_after_the_first_command_costs_nothing() {
    let dir = TempDir::new("azproxy-keychain-lost");
    let home = home(&dir);
    let before = old_file(&home);
    let control = Keychain::files().control_keys(&home, true).unwrap().keys.verify_keys().to_bytes();
    for round in 0..3 {
        let (_, keychain) = ring();
        assert_eq!(keychain.owner_keys(&home, true).unwrap().publisher(), before.publisher(), "round {round}");
        assert_eq!(keychain.control_keys(&home, true).unwrap().keys.verify_keys().to_bytes(), control, "round {round}");
        time_passes(&home.owner_key_file());
        time_passes(&home.control_key_file());
    }
}

/// A keyring in the memory of the process: the file is never removed for it.
#[test]
fn a_keyring_in_memory_never_costs_the_file() {
    let dir = TempDir::new("azproxy-keychain-memory");
    let home = home(&dir);
    let before = old_file(&home);
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::new()));
    for _ in 0..3 {
        assert_eq!(keychain.owner_keys(&home, true).unwrap().publisher(), before.publisher());
        time_passes(&home.owner_key_file());
    }
    assert!(home.owner_key_file().is_file());
}

#[test]
fn a_move_that_was_cut_before_the_file_went_finishes_without_new_keys() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let before = old_file(&home);
    let (memory, keychain) = ring();
    memory.set(OWNER_ITEM, &std::fs::read_to_string(home.owner_key_file()).unwrap()).unwrap();
    // no note: the wait starts with this command
    assert_eq!(keychain.owner_keys(&home, false).unwrap().publisher(), before.publisher());
    assert!(home.owner_key_file().is_file());
    time_passes(&home.owner_key_file());
    let held = keychain.owner_keys(&home, false).unwrap();
    assert_eq!(held.publisher(), before.publisher());
    assert!(held.notes[0].contains("removed"), "{:?}", held.notes);
    assert!(!home.owner_key_file().exists());
}

#[test]
fn a_keyring_and_a_file_with_different_keys_stop_the_command_and_change_nothing() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    old_file(&home);
    let file_text = std::fs::read_to_string(home.owner_key_file()).unwrap();
    let (memory, keychain) = ring();
    let other = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap().to_text();
    memory.set(OWNER_ITEM, &other).unwrap();
    let error = keychain.owner_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (78, "owner-key-twice"));
    assert!(error.message.contains("owner.key"), "{}", error.message);
    assert_eq!(std::fs::read_to_string(home.owner_key_file()).unwrap(), file_text);
    assert_eq!(memory.get(OWNER_ITEM).unwrap().as_deref(), Some(other.as_str()));
}

#[test]
fn a_keyring_that_does_not_give_the_keys_back_leaves_the_file_where_it_is() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let before = old_file(&home);
    let keychain = Keychain::in_keyring(Arc::new(Forgetful));
    let error = keychain.owner_keys(&home, false).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (1, "keyring-not-kept"));
    assert!(error.message.contains("Nothing was removed"), "{}", error.message);
    assert_eq!(Keychain::files().owner_keys(&home, false).unwrap().publisher(), before.publisher(), "the file still holds the keys");
    // and a new key is not made on a keyring that forgets
    let fresh = TempDir::new("azproxy-keychain");
    assert_eq!(keychain.owner_keys(&Home::new(fresh.path().join("h")), true).unwrap_err().code, "keyring-not-kept");
}

#[test]
fn a_system_without_a_keyring_keeps_the_file_and_says_so() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let keychain = Keychain::in_keyring(Arc::new(Refusing(KeyringError::Unavailable)));
    assert_eq!(keychain.owner_keys(&home, false).unwrap_err().code, "no-owner-key");
    let made = keychain.owner_keys(&home, true).unwrap();
    assert_eq!(made.notes.len(), 1);
    assert!(made.notes[0].contains("no keyring") && made.notes[0].contains("owner.key"), "{:?}", made.notes);
    assert!(home.owner_key_file().is_file());
    assert_eq!(keychain.owner_keys(&home, false).unwrap().publisher(), made.publisher());
}

#[test]
fn a_declined_prompt_is_denied_and_a_broken_keyring_is_a_failure_and_the_file_is_left_alone() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let before = old_file(&home);
    let denied = Keychain::in_keyring(Arc::new(Refusing(KeyringError::Denied)));
    let error = denied.owner_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (77, "keyring-denied"));
    let broken = Keychain::in_keyring(Arc::new(Refusing(KeyringError::Failed("the keychain is locked".to_string()))));
    let error = broken.owner_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (1, "keyring-failed"));
    assert!(error.message.contains("locked"), "{}", error.message);
    assert_eq!(Keychain::files().owner_keys(&home, false).unwrap().publisher(), before.publisher());
}

#[test]
fn a_closed_gate_turns_the_call_away_before_the_system_is_asked_and_touches_nothing() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let before = old_file(&home);
    let gate = KeyringGate::closed();
    let behind = GatedKeyring::new(MemoryKeyring::new(), gate.clone());
    let keychain = Keychain::in_keyring(Arc::new(behind));
    let error = keychain.owner_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (1, "keyring-closed"));
    assert_eq!(gate.admitted(), 0);
    assert_eq!(gate.refused(), 1, "one call, turned away");
    assert!(home.owner_key_file().is_file(), "the file is not moved while the gate is closed");
    assert_eq!(Keychain::files().owner_keys(&home, false).unwrap().publisher(), before.publisher());
}

#[test]
fn making_a_keychain_and_a_home_asks_the_keyring_for_nothing() {
    let dir = TempDir::new("azproxy-keychain");
    let counting = Arc::new(CountingKeyring::new());
    let keychain = Keychain::in_keyring(counting.clone());
    let home = Home::new(dir.path().join("home")).with_keychain(keychain.clone());
    let _ = (format!("{keychain:?}"), home.dir(), home.names());
    assert_eq!(counting.operations(), 0);
    home.owner_keys(true).unwrap();
    assert!(counting.operations() > 0, "the call that needs the keys is the one that asks");
}

#[cfg(unix)]
#[test]
fn a_file_that_is_open_to_others_is_refused_and_is_not_copied_into_the_keyring() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    old_file(&home);
    std::fs::set_permissions(home.owner_key_file(), std::fs::Permissions::from_mode(0o640)).unwrap();
    let (memory, keychain) = ring();
    assert_eq!(keychain.owner_keys(&home, false).unwrap_err().code, "file-too-open");
    assert!(memory.names().is_empty(), "a key that others could read is not taken over");
    assert!(home.owner_key_file().is_file());
}

#[test]
fn a_file_that_is_no_key_file_is_named_and_the_keyring_stays_empty() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    perm::write_file(&home.owner_key_file(), b"not a key file\n", 0o600, false).unwrap();
    let (memory, keychain) = ring();
    let error = keychain.owner_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (78, "owner-key"));
    assert!(error.message.contains("owner.key"), "{}", error.message);
    assert!(memory.names().is_empty());
}

#[test]
fn damaged_keys_in_the_keyring_are_named_and_never_replaced() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let (memory, keychain) = ring();
    memory.set(OWNER_ITEM, "azproxy-owner-key 1\nsuite 1\nroot nothex\n").unwrap();
    let error = keychain.owner_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (78, "owner-key"));
    assert!(error.message.contains("left as it is"), "{}", error.message);
    assert!(memory.get(OWNER_ITEM).unwrap().unwrap().contains("nothex"));
    assert!(!home.owner_key_file().exists());
}

#[test]
fn two_computers_of_one_name_each_make_their_own_keys() {
    let (first, second) = (TempDir::new("azproxy-keychain"), TempDir::new("azproxy-keychain"));
    let (_, one) = ring();
    let (_, two) = ring();
    let a = one.owner_keys(&home(&first), true).unwrap();
    let b = two.owner_keys(&home(&second), true).unwrap();
    assert_ne!(a.publisher(), b.publisher());
}

#[test]
fn only_the_commands_that_need_the_owner_key_are_on_the_list_and_all_of_them_exist() {
    for name in NEEDS_OWNER_KEYS.iter() {
        assert!(crate::help::find(name).is_some(), "{name} is no command");
    }
    assert!(!NEEDS_OWNER_KEYS.contains(&"serve") && !NEEDS_OWNER_KEYS.contains(&"sync"), "a server never reaches for the owner key");
}

#[cfg(not(any(feature = "keyring", feature = "keyring-static")))]
#[test]
fn a_build_without_the_keyring_feature_keeps_a_file_for_every_command() {
    for line in ["package x", "connect y", "serve", ""] {
        let arguments: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        assert!(!Keychain::of_this_build(&arguments).has_keyring(), "{line}");
    }
}

/// The arguments of a command line, as the program gets them.
#[cfg(any(feature = "keyring", feature = "keyring-static"))]
fn arguments(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

/// Run only with the feature `keyring`, which links libazul: one step of a runner that has built libazul (see the README). The
/// keyring of the system is made and never asked in these two tests: no entry is read or written.
#[cfg(any(feature = "keyring", feature = "keyring-static"))]
#[test]
fn a_build_with_the_keyring_feature_has_the_keyring_of_the_system_for_every_command_and_asks_it_nothing() {
    for line in ["package x", "connect y", "status", "serve", ""] {
        assert!(Keychain::of_this_build(&arguments(line)).has_keyring(), "{line}");
    }
    assert!(Keychain::for_command("a test").has_keyring());
    assert!(Keychain::closed("a test").has_keyring());
    assert_eq!(format!("{:?}", Keychain::closed("a test")), "Keychain(keyring)");
}

#[cfg(any(feature = "keyring", feature = "keyring-static"))]
#[test]
fn a_command_that_needs_no_key_gets_the_keyring_of_the_system_behind_a_closed_gate_and_makes_nothing() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let before = old_file(&home);
    for line in ["status", "serve", "sync x", ""] {
        let error = Keychain::of_this_build(&arguments(line)).owner_keys(&home, true).unwrap_err();
        assert_eq!((error.exit, error.code.as_str()), (1, "keyring-closed"), "{line}");
    }
    assert!(home.owner_key_file().is_file(), "the file of the first version is not moved while the gate is closed");
    assert_eq!(Keychain::files().owner_keys(&home, false).unwrap().publisher(), before.publisher());
    let empty = Home::new(dir.path().join("empty"));
    let error = Keychain::closed("a test").owner_keys(&empty, true).unwrap_err();
    assert_eq!(error.code.as_str(), "keyring-closed");
    assert!(!empty.owner_key_file().exists(), "no key was made");
}

#[test]
fn a_file_keychain_makes_the_control_key_once_and_keeps_it_beside_the_owner_key() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let keychain = Keychain::files();
    assert_eq!(keychain.control_keys(&home, false).unwrap_err().code, "no-control-key");
    assert!(!home.control_key_file().exists(), "asking for a key that is not there makes none");
    let made = keychain.control_keys(&home, true).unwrap();
    assert!(made.notes.is_empty());
    assert!(home.control_key_file().is_file() && !home.owner_key_file().exists());
    let again = keychain.control_keys(&home, false).unwrap();
    assert_eq!(crate::records::public_text(&again.keys.verify_keys()), crate::records::public_text(&made.keys.verify_keys()));
    assert_eq!(format!("{made:?}"), "HeldControl(..)", "the secret is not in a debug line");
}

#[cfg(unix)]
#[test]
fn a_control_key_file_that_is_open_to_others_or_is_no_key_is_refused_and_left_as_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    Keychain::files().control_keys(&home, true).unwrap();
    std::fs::set_permissions(home.control_key_file(), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(Keychain::files().control_keys(&home, false).unwrap_err().code, "file-too-open");
    std::fs::set_permissions(home.control_key_file(), std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(home.control_key_file(), "not a key\n").unwrap();
    let error = Keychain::files().control_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (78, "control-key"));
    assert!(error.message.contains("left as it is"), "{}", error.message);
    assert_eq!(std::fs::read_to_string(home.control_key_file()).unwrap(), "not a key\n");
}

#[test]
fn a_keyring_holds_the_control_key_in_its_own_item_and_no_file_is_made() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let (memory, keychain) = ring();
    assert_eq!(keychain.control_keys(&home, false).unwrap_err().code, "no-control-key");
    assert!(memory.names().is_empty());
    let made = keychain.control_keys(&home, true).unwrap();
    assert!(made.notes.is_empty());
    assert_eq!(memory.names(), [CONTROL_ITEM]);
    assert!(!home.control_key_file().exists());
    keychain.owner_keys(&home, true).unwrap();
    let mut names = memory.names();
    names.sort();
    assert_eq!(names, [CONTROL_ITEM, OWNER_ITEM], "two items, two keys");
    assert_eq!(crate::records::public_text(&keychain.control_keys(&home, false).unwrap().keys.verify_keys()), crate::records::public_text(&made.keys.verify_keys()));
}

#[test]
fn a_control_key_file_moves_into_an_empty_keyring_in_two_commands_and_one_line_says_each() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let made = Keychain::files().control_keys(&home, true).unwrap();
    let (memory, keychain) = ring();
    let public = |held: &HeldControl| crate::records::public_text(&held.keys.verify_keys());
    let copied = keychain.control_keys(&home, false).unwrap();
    assert!(copied.notes.len() == 1 && copied.notes[0].contains("a later command removes"), "{:?}", copied.notes);
    assert_eq!((memory.names(), public(&copied)), (vec![CONTROL_ITEM.to_string()], public(&made)));
    assert!(home.control_key_file().is_file());
    time_passes(&home.control_key_file());
    let moved = keychain.control_keys(&home, false).unwrap();
    assert!(moved.notes.len() == 1 && moved.notes[0].contains("removed"), "{:?}", moved.notes);
    assert!(!home.control_key_file().exists());
    assert_eq!(public(&moved), public(&made));
    let again = keychain.control_keys(&home, false).unwrap();
    assert!(again.notes.is_empty());
    assert_eq!(public(&again), public(&made));
}

#[test]
fn a_damaged_control_key_file_is_not_moved_and_left_as_it_is() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    Keychain::files().control_keys(&home, true).unwrap();
    std::fs::write(home.control_key_file(), "not a key\n").unwrap();
    let (memory, keychain) = ring();
    assert_eq!(keychain.control_keys(&home, false).unwrap_err().code, "control-key");
    assert!(memory.names().is_empty());
    assert_eq!(std::fs::read_to_string(home.control_key_file()).unwrap(), "not a key\n");
}

#[test]
fn a_system_without_a_keyring_keeps_the_control_key_in_a_file_and_says_so() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let keychain = Keychain::in_keyring(Arc::new(Refusing(KeyringError::Unavailable)));
    let made = keychain.control_keys(&home, true).unwrap();
    assert_eq!(made.notes.len(), 1);
    assert!(made.notes[0].contains("no keyring") && made.notes[0].contains("control.key"), "{:?}", made.notes);
    assert!(home.control_key_file().is_file());
}

#[test]
fn a_declined_prompt_a_broken_keyring_and_a_keyring_that_forgets_leave_no_control_key() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let denied = Keychain::in_keyring(Arc::new(Refusing(KeyringError::Denied)));
    assert_eq!(denied.control_keys(&home, true).unwrap_err().exit, 77);
    let broken = Keychain::in_keyring(Arc::new(Refusing(KeyringError::Failed("the keychain is locked".to_string()))));
    let error = broken.control_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (1, "keyring-failed"));
    let forgetful = Keychain::in_keyring(Arc::new(Forgetful));
    let error = forgetful.control_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (1, "keyring-not-kept"));
    assert!(error.message.contains("control key"), "{}", error.message);
    assert!(!home.control_key_file().exists());
}

#[test]
fn a_closed_gate_turns_the_control_key_away_and_a_damaged_one_in_the_keyring_is_never_replaced() {
    let dir = TempDir::new("azproxy-keychain");
    let home = home(&dir);
    let gate = KeyringGate::closed();
    let behind = GatedKeyring::new(MemoryKeyring::new(), gate.clone());
    let error = Keychain::in_keyring(Arc::new(behind)).control_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (1, "keyring-closed"));
    assert_eq!(gate.admitted(), 0);
    let (memory, keychain) = ring();
    memory.set(CONTROL_ITEM, "azproxy-control-key 1\nsuite 3\nseed nothex\n").unwrap();
    let error = keychain.control_keys(&home, true).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (78, "control-key"));
    assert!(memory.get(CONTROL_ITEM).unwrap().unwrap().contains("nothex"));
}

#[test]
fn every_command_that_signs_opens_the_gate() {
    for command in ["package", "deploy", "connect", "install", "control-key", "site", "set", "preview", "rollback", "network", "remove"] {
        assert!(NEEDS_OWNER_KEYS.contains(&command), "{command} signs with a key of the owner and needs the gate open");
    }
    let words = |line: &str| -> Vec<String> { line.split_whitespace().map(str::to_string).collect() };
    for line in ["serve --file site", "serve --port 8080 --file=site.sdt", "package x", "site remove a.test --proxy web"] {
        assert!(needs_owner_key(&words(line)), "{line}");
    }
    for line in ["serve", "serve --root /var/lib/azproxy --limit sites=4", "sync", "status", "", "serve --filex"] {
        assert!(!needs_owner_key(&words(line)), "{line}");
    }
    for command in ["follow", "accept", "status", "cert", "keygen", "help"] {
        assert!(!NEEDS_OWNER_KEYS.contains(&command), "{command} needs no key of the owner");
    }
}

#[test]
fn whether_there_is_an_owner_key_is_asked_without_making_or_moving_one() {
    let dir = TempDir::new("azproxy-keychain-has");
    let home = home(&dir);
    let (memory, keychain) = ring();
    assert!(!keychain.has_owner_key(&home).unwrap());
    assert!(memory.names().is_empty() && !home.owner_key_file().exists(), "nothing is made");
    // the file of the first version counts, and stays where it is
    old_file(&home);
    assert!(keychain.has_owner_key(&home).unwrap());
    assert!(home.owner_key_file().is_file() && memory.names().is_empty(), "nothing is moved");
    assert!(Keychain::files().has_owner_key(&home).unwrap());
    // a keyring that is not there: the file decides
    assert!(Keychain::in_keyring(Arc::new(Refusing(KeyringError::Unavailable))).has_owner_key(&home).unwrap());
    assert_eq!(Keychain::in_keyring(Arc::new(Refusing(KeyringError::Deferred))).has_owner_key(&home).unwrap_err().code, "keyring-closed");
}

#[test]
fn with_the_entry_there_the_file_is_not_read_to_answer() {
    let dir = TempDir::new("azproxy-keychain-has-entry");
    let home = home(&dir);
    let (memory, keychain) = ring();
    memory.set(OWNER_ITEM, &OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap().to_text()).unwrap();
    std::fs::create_dir_all(home.dir()).unwrap();
    std::fs::write(home.owner_key_file(), "not a key").unwrap();
    assert!(keychain.has_owner_key(&home).unwrap());
    assert_eq!(std::fs::read_to_string(home.owner_key_file()).unwrap(), "not a key");
}

#[test]
fn an_imported_owner_key_goes_into_the_keyring_and_never_into_a_file() {
    let dir = TempDir::new("azproxy-keychain-import");
    let home = home(&dir);
    let (memory, keychain) = ring();
    let keys = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let text = keys.to_text();
    // pasted into one line: the line ends became spaces
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    keychain.import_owner_key(&format!("  {one_line}  ")).unwrap();
    assert_eq!(memory.get(OWNER_ITEM).unwrap().as_deref(), Some(text.as_str()));
    assert!(!home.owner_key_file().exists());
    assert_eq!(keychain.owner_keys(&home, false).unwrap().publisher(), keys.publisher());
    // the same key again changes nothing; another key is refused
    keychain.import_owner_key(&text).unwrap();
    let other = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap().to_text();
    assert_eq!(keychain.import_owner_key(&other).unwrap_err().code, "owner-key-twice");
    assert_eq!(memory.get(OWNER_ITEM).unwrap().as_deref(), Some(text.as_str()));
    // no key, and no keyring
    assert_eq!(keychain.import_owner_key("not a key").unwrap_err().code, "owner-key");
    assert!(Keychain::files().import_owner_key(&text).is_err());
    assert!(!home.owner_key_file().exists(), "never a file");
}

/// The keys are in the keyring. The same computer over ssh, a build without a keyring, and a keyring that lost the
/// entries all stop: none of them makes a second owner key or a second control key.
#[test]
fn keys_that_are_in_the_keyring_are_never_made_a_second_time() {
    let dir = TempDir::new("azproxy-keychain-ref");
    let home = home(&dir);
    let (memory, keychain) = ring();
    let publisher = keychain.owner_keys(&home, true).unwrap().publisher();
    keychain.control_keys(&home, true).unwrap();
    assert!(!home.owner_key_file().exists() && !home.control_key_file().exists());
    let ssh = Keychain::in_keyring(Arc::new(Refusing(KeyringError::Unavailable)));
    for other in [&ssh, &Keychain::files()] {
        assert_eq!(other.owner_keys(&home, true).unwrap_err().code, "keyring-unavailable");
        assert_eq!(other.control_keys(&home, true).unwrap_err().code, "keyring-unavailable");
    }
    assert_eq!(ssh.has_owner_key(&home).unwrap_err().code, "keyring-unavailable");
    let (_, emptied) = ring();
    assert_eq!(emptied.owner_keys(&home, true).unwrap_err().code, "keyring-entry-gone");
    assert_eq!(emptied.control_keys(&home, true).unwrap_err().code, "keyring-entry-gone");
    assert!(!home.owner_key_file().exists() && !home.control_key_file().exists(), "no key in a file");
    assert_eq!(keychain.owner_keys(&home, true).unwrap().publisher(), publisher);
    // the notes beside the keys hold no key
    let owner = memory.get(OWNER_ITEM).unwrap().unwrap();
    for entry in std::fs::read_dir(home.dir()).unwrap().flatten().filter(|e| e.path().is_file()) {
        let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
        assert!(!owner.lines().filter_map(|l| l.split_once(' ')).any(|(_, v)| v.len() >= 32 && text.contains(v)), "{:?}", entry.path());
    }
}

/// Two programs make the control key at the same moment (AzWorkspace and the command line): one key stands, and both have it.
#[test]
fn two_programs_at_once_have_one_control_key() {
    let dir = TempDir::new("azproxy-keychain-control-two");
    let home = home(&dir);
    let (memory, keychain) = ring();
    let publics: Vec<String> = std::thread::scope(|scope| {
        let starts: Vec<_> = (0..6).map(|_| scope.spawn(|| crate::records::public_text(&keychain.control_keys(&home, true).unwrap().keys.verify_keys()))).collect();
        starts.into_iter().map(|start| start.join().unwrap()).collect()
    });
    assert!(publics.iter().all(|public| *public == publics[0]));
    assert_eq!(memory.names(), [CONTROL_ITEM]);
}

/// A file with another control key beside the one of the keyring (an earlier version made it over ssh): the keyring's key is the one in
/// use, and the file stays.
#[test]
fn another_control_key_in_a_file_is_left_alone() {
    let dir = TempDir::new("azproxy-keychain-control-other");
    let home = home(&dir);
    let (_, keychain) = ring();
    let used = crate::records::public_text(&keychain.control_keys(&home, true).unwrap().keys.verify_keys());
    std::fs::remove_file(reference_of(&home.control_key_file())).unwrap();
    Keychain::files().control_keys(&home, true).unwrap();
    let before = std::fs::read(home.control_key_file()).unwrap();
    for _ in 0..2 {
        assert_eq!(crate::records::public_text(&keychain.control_keys(&home, true).unwrap().keys.verify_keys()), used);
    }
    assert_eq!(std::fs::read(home.control_key_file()).unwrap(), before);
}

/// A debug build keeps its keyring in the memory of the process. A key that is made there would be gone with it, and a server may have its
/// public half already: the key goes into the file.
#[test]
fn a_keyring_in_memory_gets_no_new_key() {
    let dir = TempDir::new("azproxy-keychain-memory-new");
    let home = home(&dir);
    let memory = Arc::new(MemoryKeyring::new());
    let keychain = Keychain::in_keyring(memory.clone());
    let made = keychain.owner_keys(&home, true).unwrap();
    assert!(made.notes.len() == 1 && made.notes[0].contains("in memory"), "{:?}", made.notes);
    let control = crate::records::public_text(&keychain.control_keys(&home, true).unwrap().keys.verify_keys());
    // the next run has an empty keyring
    let next = Keychain::in_keyring(Arc::new(MemoryKeyring::new()));
    assert_eq!(next.owner_keys(&home, true).unwrap().publisher(), made.publisher());
    assert_eq!(crate::records::public_text(&next.control_keys(&home, true).unwrap().keys.verify_keys()), control);
}

/// The same owner key saved by an editor with other line ends is the same key and no second owner.
#[test]
fn a_key_file_with_other_line_ends_holds_the_same_key() {
    let dir = TempDir::new("azproxy-keychain-line-ends");
    let home = home(&dir);
    let before = old_file(&home);
    let (_, keychain) = ring();
    keychain.owner_keys(&home, false).unwrap();
    let text = std::fs::read_to_string(home.owner_key_file()).unwrap();
    std::fs::write(home.owner_key_file(), text.trim_end()).unwrap();
    assert_eq!(keychain.owner_keys(&home, false).unwrap().publisher(), before.publisher());
    time_passes(&home.owner_key_file());
    keychain.owner_keys(&home, false).unwrap();
    assert!(!home.owner_key_file().exists());
}

/// AzWorkspace makes the key with the first website: in the keyring or not at all.
#[test]
fn the_owner_key_of_a_window_is_made_in_the_keyring_and_never_in_a_file() {
    let dir = TempDir::new("azproxy-keychain-window");
    let home = home(&dir);
    let (memory, keychain) = ring();
    assert!(Keychain::noted(&home).is_empty());
    keychain.make_owner_key(&home).unwrap();
    let text = memory.get(OWNER_ITEM).unwrap().unwrap();
    keychain.make_owner_key(&home).unwrap();
    assert_eq!((memory.get(OWNER_ITEM).unwrap(), home.owner_key_file().exists()), (Some(text.clone()), false), "it stays, and there is no file");
    assert_eq!((Keychain::noted(&home), &*keychain.owner_keys(&home, false).unwrap().keys.to_text()), (vec![OWNER_ITEM], &text));
    // the entry is gone: a second key would shut the owner out of his own websites
    memory.delete(OWNER_ITEM).unwrap();
    assert!(keychain.make_owner_key(&home).is_err() && memory.get(OWNER_ITEM).unwrap().is_none());
    let other = Home::new(dir.path().join("other"));
    for none in [Keychain::files(), Keychain::in_keyring(Arc::new(Refusing(KeyringError::Unavailable)))] {
        assert!(none.make_owner_key(&other).is_err() && !other.owner_key_file().exists());
    }
}
