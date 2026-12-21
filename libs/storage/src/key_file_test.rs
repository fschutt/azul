use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use super::*;
use crate::{
    keyring::{GatedKeyring, KeyringGate, MemoryKeyring},
    testing::TempDir,
};

const KEY: &str = "test-key 1\nid=aa11\nsecret=sesame\n";
const OTHER: &str = "test-key 1\nid=bb22\nsecret=open\n";

/// The keys of this test: `id=` names the key, the part is `node` for `aa11` and `owner` for the rest.
fn check(text: &str) -> Result<KeyName, String> {
    let id = text
        .strip_prefix("test-key 1\n")
        .and_then(|rest| rest.lines().find_map(|line| line.strip_prefix("id=")))
        .ok_or("this is no key")?;
    let part = if id == "aa11" { "node" } else { "owner" };
    Ok(KeyName { item: String::from("test/keys"), part: String::from(part), id: id.to_string() })
}

fn key_at(dir: &TempDir, text: &str) -> PathBuf {
    let path = dir.path().join("node.key");
    durable::replace(&path, text.as_bytes(), Mode::Private).unwrap();
    path
}

fn on_disk(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// What a keyring does wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    Refuses(&'static str),
    Unavailable,
    /// Takes the text and gives back another.
    Mangles,
    /// The process dies in the operation with this number (1 is the first).
    Dies(usize),
}

struct Ring {
    inner: MemoryKeyring,
    fault: Mutex<Fault>,
    ops: AtomicUsize,
}

impl Ring {
    fn new(fault: Fault) -> Ring {
        Ring { inner: MemoryKeyring::new(), fault: Mutex::new(fault), ops: AtomicUsize::new(0) }
    }

    fn becomes(&self, fault: Fault) {
        *self.fault.lock().unwrap_or_else(|e| e.into_inner()) = fault;
        self.ops.store(0, Ordering::SeqCst);
    }

    fn admit(&self, op: &str) -> Result<Fault, KeyringError> {
        let fault = *self.fault.lock().unwrap_or_else(|e| e.into_inner());
        let n = self.ops.fetch_add(1, Ordering::SeqCst) + 1;
        match fault {
            Fault::Refuses(which) if which == op => Err(KeyringError::Denied),
            Fault::Unavailable => Err(KeyringError::Unavailable),
            Fault::Dies(at) if at == n => panic!("the process dies here"),
            other => Ok(other),
        }
    }
}

impl KeyringStore for Ring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.admit("get")?;
        self.inner.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        if self.admit("set")? == Fault::Mangles {
            return self.inner.set(key, "{}");
        }
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.admit("delete")?;
        self.inner.delete(key)
    }
}

#[test]
fn an_old_key_file_moves_into_the_keyring_and_leaves_a_reference_without_the_secret() {
    let dir = TempDir::new("key-file-move");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    let loaded = load(&ring, &path, &check).unwrap().unwrap();
    assert_eq!(loaded.text.expose(), KEY);
    assert!(loaded.moved && loaded.kept == Kept::Keyring);
    let left = on_disk(&path);
    assert!(left.starts_with(REFERENCE_HEADER) && !left.contains("sesame"), "{left}");
    // the public id is read without the keyring
    let Some(Peek::Reference(name)) = peek(&path).unwrap() else { panic!("no reference") };
    assert_eq!((name.id.as_str(), name.item.as_str()), ("aa11", "test/keys"));
    // the second start reads the same key and moves nothing
    let again = load(&ring, &path, &check).unwrap().unwrap();
    assert_eq!(again.text.expose(), KEY);
    assert!(!again.moved && again.kept == Kept::Keyring);
    // nothing else in the folder holds the secret
    for entry in std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.path().is_file()) {
        assert!(!on_disk(&entry.path()).contains("sesame"), "{:?}", entry.path());
    }
}

#[cfg(unix)]
#[test]
fn the_reference_and_the_key_of_a_computer_without_a_keyring_are_for_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = TempDir::new("key-file-modes");
    let reference = key_at(&dir, KEY);
    load(&Ring::new(Fault::None), &reference, &check).unwrap();
    assert_eq!(mode(&reference), 0o600);
    let plain = dir.path().join("server.key");
    let kept = create(&NoKeyring, &plain, &SecretText::new(KEY.into()), &check).unwrap();
    assert_eq!(kept, Kept::File(Reason::NoKeyring));
    assert_eq!(mode(&plain), 0o600);
    // a key that others can open is refused, and the file is left alone
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
    let error = load(&Ring::new(Fault::None), &plain, &check).err().unwrap();
    assert_eq!(error, KeyFileError::Open { path: plain.clone(), mode: 0o644 });
    assert_eq!(on_disk(&plain), KEY);
}

/// The process dies in every keyring operation of a move in turn. After each death the key is still
/// had from what is on the disk and in the keyring, it is the same key, and the next start finishes.
#[test]
fn a_death_at_any_step_of_the_move_loses_nothing_and_the_next_start_finishes_it() {
    for step in 1..=3 {
        let dir = TempDir::new("key-file-death");
        let path = key_at(&dir, KEY);
        let ring = Ring::new(Fault::Dies(step));
        assert!(catch_unwind(AssertUnwindSafe(|| load(&ring, &path, &check).is_ok())).is_err(), "step {step} is an operation of the move");
        assert_eq!(on_disk(&path), KEY, "step {step}: the file goes last");
        ring.becomes(Fault::None);
        let loaded = load(&ring, &path, &check).unwrap().unwrap();
        assert_eq!(loaded.text.expose(), KEY, "step {step}: the same key");
        assert!(loaded.moved, "step {step}");
        assert_eq!(ring.inner.names(), ["test/keys"]);
    }
    // there is no fourth operation: the list above is complete
    let dir = TempDir::new("key-file-no-death");
    let path = key_at(&dir, KEY);
    assert!(load(&Ring::new(Fault::Dies(4)), &path, &check).unwrap().unwrap().moved);
}

#[test]
fn a_keyring_that_refuses_fails_or_mangles_leaves_the_old_file_and_the_program_goes_on_with_it() {
    let refusals = [
        (Fault::Refuses("get"), Reason::Refused),
        (Fault::Refuses("set"), Reason::Refused),
        (Fault::Unavailable, Reason::NoKeyring),
        (Fault::Mangles, Reason::Failed(String::from("it took the key and did not give it back"))),
    ];
    for (fault, reason) in refusals {
        let dir = TempDir::new("key-file-refused");
        let path = key_at(&dir, KEY);
        let loaded = load(&Ring::new(fault), &path, &check).unwrap().unwrap();
        assert_eq!(loaded.text.expose(), KEY);
        assert_eq!(loaded.kept, Kept::File(reason));
        assert!(!loaded.moved);
        assert_eq!(on_disk(&path), KEY);
    }
}

/// The start of a window: its gate is closed. The key is had from the old file, and the keyring is not
/// asked; the move waits for the person's first action.
#[test]
fn a_closed_gate_moves_nothing_and_asks_nothing() {
    let dir = TempDir::new("key-file-gate");
    let path = key_at(&dir, KEY);
    let gate = KeyringGate::closed();
    let ring = GatedKeyring::new(MemoryKeyring::new(), gate.clone());
    let loaded = load(&ring, &path, &check).unwrap().unwrap();
    assert_eq!(loaded.kept, Kept::File(Reason::NotOpened));
    assert_eq!(gate.admitted(), 0);
    assert_eq!(on_disk(&path), KEY);
    gate.open("a click");
    assert!(load(&ring, &path, &check).unwrap().unwrap().moved);
}

/// The key is in the keyring, and the keyring is locked, absent, or another user's: an error that says
/// so, and never a new key.
#[test]
fn a_locked_an_absent_and_a_wrong_keyring_are_errors_and_never_a_new_key() {
    let dir = TempDir::new("key-file-locked");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    load(&ring, &path, &check).unwrap();
    let reference = on_disk(&path);
    for (fault, why) in [(Fault::Refuses("get"), Reason::Refused), (Fault::Unavailable, Reason::NoKeyring)] {
        ring.becomes(fault);
        let error = load(&ring, &path, &check).err().unwrap();
        assert_eq!(error, KeyFileError::Keyring { path: path.clone(), item: "test/keys".into(), why });
        assert!(error.to_string().contains("No new key was made"), "{error}");
        assert!(matches!(create(&ring, &path, &SecretText::new(OTHER.into()), &check), Err(KeyFileError::Exists { .. })));
        assert_eq!(on_disk(&path), reference);
    }
    let wrong = Ring::new(Fault::None);
    assert!(matches!(load(&wrong, &path, &check), Err(KeyFileError::Gone { .. })));
    // an entry of the same name that holds another key is not taken for this one
    wrong.set("test/keys", &format!("{{\"node\":{:?}}}", OTHER)).unwrap();
    assert!(matches!(load(&wrong, &path, &check), Err(KeyFileError::Damaged { .. })));
    // and one that is no entry of ours is left as it is
    wrong.set("test/keys", "a password of the person").unwrap();
    assert!(matches!(load(&wrong, &path, &check), Err(KeyFileError::Keyring { .. })));
    assert_eq!(on_disk(&path), reference);
}

#[test]
fn a_new_key_goes_to_the_keyring_or_nowhere_when_the_keyring_refuses() {
    let dir = TempDir::new("key-file-new");
    let path = dir.path().join("deep/node.key");
    let refused = Ring::new(Fault::Refuses("set"));
    assert!(matches!(create(&refused, &path, &SecretText::new(KEY.into()), &check), Err(KeyFileError::Keyring { .. })));
    assert!(!path.exists(), "a refusal writes no key in the clear");
    let ring = Ring::new(Fault::None);
    assert_eq!(create(&ring, &path, &SecretText::new(KEY.into()), &check).unwrap(), Kept::Keyring);
    assert!(!on_disk(&path).contains("sesame"));
    assert_eq!(load(&ring, &path, &check).unwrap().unwrap().text.expose(), KEY);
    assert!(matches!(create(&ring, &path, &SecretText::new(OTHER.into()), &check), Err(KeyFileError::Exists { .. })));
}

/// The keys of one program are one entry, so one question of the system reads them all. A key that
/// would make it longer than the smallest keyring takes gets an entry of its own.
#[test]
fn the_keys_of_one_program_share_an_entry_until_it_is_full() {
    let dir = TempDir::new("key-file-shared");
    let ring = Ring::new(Fault::None);
    let (node, owner) = (dir.path().join("node.key"), dir.path().join("owner.key"));
    create(&ring, &node, &SecretText::new(KEY.into()), &check).unwrap();
    create(&ring, &owner, &SecretText::new(OTHER.into()), &check).unwrap();
    assert_eq!(ring.inner.names(), ["test/keys"]);
    let long = format!("test-key 1\nid=cc33\nsecret={}\n", "x".repeat(MAX_ENTRY_BYTES));
    let long_check = |text: &str| check(text).map(|name| KeyName { part: format!("part-{}", name.id), ..name });
    let third = dir.path().join("third.key");
    create(&ring, &third, &SecretText::new(long.clone()), &long_check).unwrap();
    assert_eq!(ring.inner.names(), ["test/keys", "test/keys/part-cc33"]);
    assert_eq!(load(&ring, &node, &check).unwrap().unwrap().text.expose(), KEY);
    assert_eq!(load(&ring, &owner, &check).unwrap().unwrap().text.expose(), OTHER);
    assert_eq!(load(&ring, &third, &long_check).unwrap().unwrap().text.expose(), long);
}

#[test]
fn a_file_that_is_no_key_is_refused_without_its_text_and_left_as_it_is() {
    let dir = TempDir::new("key-file-damaged");
    let ring = Ring::new(Fault::None);
    let long = format!("{KEY}{}", "x".repeat(MAX_KEY_FILE_BYTES));
    for text in ["sesame", long.as_str(), "azlin-key-ref 1\nstore=keyring\nitem=a b\npart=c\nid=d\n", "azlin-key-ref 1\nstore=cloud\nitem=a\npart=c\nid=d\n"] {
        let path = key_at(&dir, text);
        let error = load(&ring, &path, &check).err().unwrap();
        assert!(matches!(error, KeyFileError::Damaged { .. }), "{error}");
        assert!(!error.to_string().contains("sesame"), "{error}");
        assert_eq!(on_disk(&path), text);
    }
    assert!(ring.inner.names().is_empty());
    assert!(load(&ring, &dir.path().join("none.key"), &check).unwrap().is_none());
}

/// Two programs start at the same moment on a computer that has the old file: both get the same key.
#[test]
fn two_starts_at_once_get_the_same_key() {
    let dir = TempDir::new("key-file-two");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    std::thread::scope(|scope| {
        let starts: Vec<_> = (0..8).map(|_| scope.spawn(|| load(&ring, &path, &check).unwrap().unwrap().text.expose().to_string())).collect();
        for start in starts {
            assert_eq!(start.join().unwrap(), KEY);
        }
    });
    assert!(matches!(peek(&path).unwrap(), Some(Peek::Reference(_))));
}
