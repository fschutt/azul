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
const ITEM: &str = "test/keys/aa11";

fn check(text: &str) -> Result<KeyName, String> {
    let id = text
        .strip_prefix("test-key 1\n")
        .and_then(|rest| rest.lines().find_map(|line| line.strip_prefix("id=")))
        .ok_or("this is no key")?;
    Ok(KeyName { item: format!("test/keys/{id}"), id: id.to_string() })
}

/// A key file that an earlier version made a year ago.
fn key_at(dir: &TempDir, text: &str) -> PathBuf {
    let path = dir.path().join("node.key");
    durable::replace(&path, text.as_bytes(), Mode::Private).unwrap();
    a_year_old(&path);
    path
}

fn a_year_old(path: &Path) {
    let before = SystemTime::now() - Duration::from_secs(365 * 86_400);
    File::options().write(true).open(path).unwrap().set_modified(before).unwrap();
}

fn on_disk(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// A time after the wait of the move.
fn later() -> SystemTime {
    SystemTime::now() + CONFIRM_AFTER + Duration::from_secs(5)
}

/// The two calls that move the key at `path` into `ring`.
fn moved(ring: &dyn KeyringStore, path: &Path) {
    load(ring, path, &check).unwrap().unwrap();
    assert!(load_at(ring, path, &check, later()).unwrap().unwrap().moved);
}

/// What a keyring does wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    Refuses(&'static str),
    Unavailable,
    /// Takes the text and gives back another.
    Mangles,
    /// Takes the text and does not keep it.
    Forgets,
    /// Shows no entry: a locked keyring whose dialog was dismissed.
    Hides,
    /// The process dies in the operation with this number (1 is the first), before it is done.
    Dies(usize),
    /// The process dies after the operation with this number was done.
    DiesAfter(usize),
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

    fn run<T>(&self, op: &str, done: impl FnOnce(Fault) -> Result<T, KeyringError>) -> Result<T, KeyringError> {
        let fault = *self.fault.lock().unwrap_or_else(|e| e.into_inner());
        let n = self.ops.fetch_add(1, Ordering::SeqCst) + 1;
        match fault {
            Fault::Refuses(which) if which == op => return Err(KeyringError::Denied),
            Fault::Unavailable => return Err(KeyringError::Unavailable),
            Fault::Dies(at) if at == n => panic!("the process dies here"),
            _ => {}
        }
        let answer = done(fault);
        assert!(fault != Fault::DiesAfter(n), "the process dies here");
        answer
    }
}

impl KeyringStore for Ring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.run("get", |fault| if fault == Fault::Hides { Ok(None) } else { self.inner.get(key) })
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.run("set", |fault| match fault {
            Fault::Mangles => self.inner.set(key, "{}"),
            Fault::Forgets => Ok(()),
            _ => self.inner.set(key, secret),
        })
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.run("delete", |_| self.inner.delete(key))
    }

    fn protection(&self) -> Protection {
        Protection::Os
    }
}

/// The key of `ITEM`, wherever it is: in the file or in the keyring behind `ring`.
fn still_had(ring: &Ring, path: &Path) -> bool {
    let in_file = std::fs::read_to_string(path).is_ok_and(|text| text == KEY);
    in_file || ring.inner.get(ITEM).unwrap().as_deref() == Some(KEY)
}

#[test]
fn an_old_key_file_moves_in_two_calls_and_leaves_a_reference_without_the_secret() {
    let dir = TempDir::new("key-file-move");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    let first = load(&ring, &path, &check).unwrap().unwrap();
    assert_eq!(first.text.expose(), KEY);
    assert_eq!((first.kept, first.moved), (Kept::File(Reason::Moving), false));
    assert_eq!(on_disk(&path), KEY, "the first call leaves the file");
    assert_eq!(ring.inner.get(ITEM).unwrap().as_deref(), Some(KEY));
    // at once again: still too early
    let soon = load(&ring, &path, &check).unwrap().unwrap();
    assert_eq!(soon.kept, Kept::File(Reason::Moving));
    assert_eq!(on_disk(&path), KEY);

    let second = load_at(&ring, &path, &check, later()).unwrap().unwrap();
    assert_eq!(second.text.expose(), KEY);
    assert_eq!((second.kept, second.moved), (Kept::Keyring, true));
    let left = on_disk(&path);
    assert!(left.starts_with(REFERENCE_HEADER) && !left.contains("sesame"), "{left}");
    // the public id is read without the keyring
    assert_eq!(peek(&path).unwrap(), Some(Peek::Reference(KeyName { item: ITEM.into(), id: "aa11".into() })));
    // and from then on the key is read, not moved
    let next = load(&ring, &path, &check).unwrap().unwrap();
    assert_eq!(next.text.expose(), KEY);
    assert_eq!((next.kept, next.moved), (Kept::Keyring, false));
    for entry in std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.path().is_file()) {
        assert!(!on_disk(&entry.path()).contains("sesame"), "{:?}", entry.path());
    }
}

/// The keyring took the key and lost it before the second call (the power went before it was on the disk). The file is
/// still there, and the move starts again.
#[test]
fn a_keyring_that_loses_the_key_before_the_second_call_costs_nothing() {
    let dir = TempDir::new("key-file-lost");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    load(&ring, &path, &check).unwrap();
    ring.inner.delete(ITEM).unwrap();
    let again = load_at(&ring, &path, &check, later()).unwrap().unwrap();
    assert_eq!((again.text.expose(), again.kept), (KEY, Kept::File(Reason::Moving)));
    assert_eq!(on_disk(&path), KEY);
    assert_eq!(ring.inner.get(ITEM).unwrap().as_deref(), Some(KEY));
}

#[cfg(unix)]
#[test]
fn the_reference_and_the_key_of_a_computer_without_a_keyring_are_for_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = TempDir::new("key-file-modes");
    let reference = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    moved(&ring, &reference);
    assert_eq!(mode(&reference), 0o600);
    let plain = dir.path().join("server.key");
    let kept = create(&NoKeyring, &plain, &SecretText::new(KEY.into()), &check).unwrap();
    assert_eq!(kept, Kept::File(Reason::NoKeyring));
    assert_eq!(mode(&plain), 0o600);
    // a key that others can open is refused, and the file is left alone
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
    let error = load(&ring, &plain, &check).err().unwrap();
    assert_eq!(error, KeyFileError::Open { path: plain.clone(), mode: 0o644 });
    assert_eq!(on_disk(&plain), KEY);
}

/// The process dies before and after every keyring operation of both calls. After each death the key is still in the file or in
/// the keyring, the next two calls give the same key, and they finish the move.
#[test]
fn a_death_at_any_step_of_the_move_loses_nothing() {
    // the operations: the look, the look under the lock, the write, the read back
    const FIRST_CALL: usize = 4;
    for (second_call, steps) in [(false, FIRST_CALL), (true, 1)] {
        for step in 1..=steps {
            for fault in [Fault::Dies(step), Fault::DiesAfter(step)] {
                let dir = TempDir::new("key-file-death");
                let path = key_at(&dir, KEY);
                let ring = Ring::new(Fault::None);
                if second_call {
                    load(&ring, &path, &check).unwrap();
                }
                ring.becomes(fault);
                let now = if second_call { later() } else { SystemTime::now() };
                let died = catch_unwind(AssertUnwindSafe(|| load_at(&ring, &path, &check, now).is_ok())).is_err();
                assert!(died, "step {step} is an operation of the call");
                ring.becomes(Fault::None);
                assert!(still_had(&ring, &path), "step {step}");
                assert_eq!(on_disk(&path), KEY, "step {step}: the file goes last");
                moved(&ring, &path);
                assert_eq!(load(&ring, &path, &check).unwrap().unwrap().text.expose(), KEY);
                assert_eq!(ring.inner.names(), [ITEM]);
            }
        }
        // there is no further operation: the numbers above are complete
        let dir = TempDir::new("key-file-no-death");
        let path = key_at(&dir, KEY);
        let ring = Ring::new(Fault::None);
        if second_call {
            load(&ring, &path, &check).unwrap();
        }
        ring.becomes(Fault::Dies(steps + 1));
        assert!(load_at(&ring, &path, &check, if second_call { later() } else { SystemTime::now() }).is_ok());
    }
}

#[test]
fn a_keyring_that_refuses_fails_forgets_or_mangles_leaves_the_old_file_and_the_program_goes_on_with_it() {
    let not_given_back = || Reason::Failed(String::from("it took the key and did not give it back"));
    let refusals = [
        (Fault::Refuses("get"), Reason::Refused),
        (Fault::Refuses("set"), Reason::Refused),
        (Fault::Unavailable, Reason::NoKeyring),
        (Fault::Mangles, not_given_back()),
        (Fault::Forgets, not_given_back()),
        (Fault::Hides, not_given_back()),
    ];
    for (fault, reason) in refusals {
        let dir = TempDir::new("key-file-refused");
        let path = key_at(&dir, KEY);
        let ring = Ring::new(fault);
        for now in [SystemTime::now(), later()] {
            let loaded = load_at(&ring, &path, &check, now).unwrap().unwrap();
            assert_eq!(loaded.text.expose(), KEY);
            assert!(!loaded.moved);
            assert_eq!(on_disk(&path), KEY);
            if now <= SystemTime::now() {
                assert_eq!(loaded.kept, Kept::File(reason.clone()));
            }
        }
    }
}

/// The entry under the name of the key holds something else: it is not written over, and the file stays.
#[test]
fn an_entry_that_holds_something_else_is_never_written_over() {
    let dir = TempDir::new("key-file-other");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    ring.inner.set(ITEM, "a password of the person").unwrap();
    for now in [SystemTime::now(), later()] {
        let loaded = load_at(&ring, &path, &check, now).unwrap().unwrap();
        assert!(matches!(loaded.kept, Kept::File(Reason::Failed(ref why)) if why.contains("left as it is")));
    }
    assert!(matches!(create(&ring, &dir.path().join("new.key"), &SecretText::new(KEY.into()), &check), Err(KeyFileError::Keyring { .. })));
    assert!(!dir.path().join("new.key").exists());
    assert_eq!(ring.inner.get(ITEM).unwrap().as_deref(), Some("a password of the person"));
    assert_eq!(on_disk(&path), KEY);
}

/// The start of a window: its gate is closed. The key is had from the old file, and the keyring is not
/// asked; the move waits for the person's first action.
#[test]
fn a_closed_gate_moves_nothing_and_asks_nothing() {
    let dir = TempDir::new("key-file-gate");
    let path = key_at(&dir, KEY);
    let gate = KeyringGate::closed();
    let ring = GatedKeyring::new(Ring::new(Fault::None), gate.clone());
    let loaded = load_at(&ring, &path, &check, later()).unwrap().unwrap();
    assert_eq!(loaded.kept, Kept::File(Reason::NotOpened));
    assert_eq!(gate.admitted(), 0);
    assert_eq!(on_disk(&path), KEY);
    gate.open("a click");
    moved(&ring, &path);
}

/// The key is in the keyring, and the keyring is locked, absent, hides the entry, or is another user's: an error that says
/// so, never a new key, and the reference stays.
#[test]
fn a_locked_an_absent_and_a_wrong_keyring_are_errors_and_never_a_new_key() {
    let dir = TempDir::new("key-file-locked");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    moved(&ring, &path);
    let reference = on_disk(&path);
    let answers = [
        (Fault::Refuses("get"), KeyFileError::Keyring { path: path.clone(), item: ITEM.into(), why: Reason::Refused }),
        (Fault::Unavailable, KeyFileError::Keyring { path: path.clone(), item: ITEM.into(), why: Reason::NoKeyring }),
        (Fault::Hides, KeyFileError::Gone { path: path.clone(), item: ITEM.into() }),
    ];
    for (fault, expected) in answers {
        ring.becomes(fault);
        for load in [load, load_in_place] {
            let error = load(&ring, &path, &check).err().unwrap();
            assert_eq!(error, expected);
            assert!(error.to_string().contains("No new key was made"), "{error}");
        }
        assert!(matches!(create(&ring, &path, &SecretText::new(OTHER.into()), &check), Err(KeyFileError::Exists { .. })));
        assert_eq!(on_disk(&path), reference);
    }
    ring.becomes(Fault::None);
    assert_eq!(load(&ring, &path, &check).unwrap().unwrap().text.expose(), KEY);
    // an entry of the same name in another keyring that holds another key is not taken for this one
    let wrong = Ring::new(Fault::None);
    wrong.set(ITEM, OTHER).unwrap();
    assert!(matches!(load(&wrong, &path, &check), Err(KeyFileError::Damaged { .. })));
    wrong.set(ITEM, "a password of the person").unwrap();
    let error = load(&wrong, &path, &check).err().unwrap();
    assert!(matches!(error, KeyFileError::Damaged { .. }) && !error.to_string().contains("password"), "{error}");
    assert_eq!(on_disk(&path), reference);
}

#[test]
fn a_new_key_goes_to_the_keyring_or_nowhere_when_the_keyring_refuses() {
    let dir = TempDir::new("key-file-new");
    let path = dir.path().join("deep/node.key");
    for fault in [Fault::Refuses("set"), Fault::Refuses("get"), Fault::Forgets, Fault::Mangles] {
        let refused = Ring::new(fault);
        assert!(matches!(create(&refused, &path, &SecretText::new(KEY.into()), &check), Err(KeyFileError::Keyring { .. })));
        assert!(!path.exists(), "a refusal writes no key in the clear");
    }
    let ring = Ring::new(Fault::None);
    assert_eq!(create(&ring, &path, &SecretText::new(KEY.into()), &check).unwrap(), Kept::Keyring);
    assert!(!on_disk(&path).contains("sesame"));
    assert_eq!(load(&ring, &path, &check).unwrap().unwrap().text.expose(), KEY);
    assert!(matches!(create(&ring, &path, &SecretText::new(OTHER.into()), &check), Err(KeyFileError::Exists { .. })));
    assert_eq!(ring.inner.names(), [ITEM]);
}

/// A program that reads the key of another one (AzWorkspace the key of azci) moves nothing, whatever keyring it has.
#[test]
fn a_program_that_reads_the_key_of_another_one_leaves_it_where_it_is() {
    let dir = TempDir::new("key-file-in-place");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    for _ in 0..2 {
        let loaded = load_in_place(&ring, &path, &check).unwrap().unwrap();
        assert_eq!((loaded.text.expose(), loaded.kept), (KEY, Kept::File(Reason::NotAsked)));
    }
    assert!(ring.inner.names().is_empty());
    assert_eq!(on_disk(&path), KEY);
    moved(&ring, &path);
    assert_eq!(load_in_place(&ring, &path, &check).unwrap().unwrap().kept, Kept::Keyring);
}

#[test]
fn a_file_that_is_no_key_is_refused_without_its_text_and_left_as_it_is() {
    let dir = TempDir::new("key-file-damaged");
    let ring = Ring::new(Fault::None);
    let long = format!("{KEY}{}", "x".repeat(MAX_KEY_FILE_BYTES));
    for text in ["sesame", long.as_str(), "azlin-key-ref 1\nstore=keyring\nitem=a b\nid=d\n", "azlin-key-ref 1\nstore=cloud\nitem=a\nid=d\n", "azlin-key-ref 1\nstore=keyring\nitem=a\n"] {
        let path = key_at(&dir, text);
        for load in [load, load_in_place] {
            let error = load(&ring, &path, &check).err().unwrap();
            assert!(matches!(error, KeyFileError::Damaged { .. }), "{error}");
            assert!(!error.to_string().contains("sesame"), "{error}");
        }
        assert_eq!(on_disk(&path), text);
    }
    assert!(ring.inner.names().is_empty());
    assert!(load(&ring, &dir.path().join("none.key"), &check).unwrap().is_none());
}

/// The path is a link to the file with the key: the key does not move, because the file behind the link would keep it.
#[cfg(unix)]
#[test]
fn a_link_to_a_key_is_read_and_not_replaced() {
    let dir = TempDir::new("key-file-link");
    let real = key_at(&dir, KEY);
    let link = dir.path().join("link.key");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let ring = Ring::new(Fault::None);
    load(&ring, &link, &check).unwrap();
    let loaded = load_at(&ring, &link, &check, later()).unwrap().unwrap();
    assert_eq!(loaded.text.expose(), KEY);
    assert!(matches!(loaded.kept, Kept::File(Reason::Failed(_))));
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(on_disk(&real), KEY);
}

/// Programs start at the same moment on a computer that has the old file, in the first call and in the second: all of
/// them get the same key.
#[test]
fn starts_at_once_get_the_same_key() {
    let dir = TempDir::new("key-file-two");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    for now in [SystemTime::now(), later()] {
        std::thread::scope(|scope| {
            let starts: Vec<_> = (0..8).map(|_| scope.spawn(|| load_at(&ring, &path, &check, now).unwrap().unwrap().text.expose().to_string())).collect();
            for start in starts {
                assert_eq!(start.join().unwrap(), KEY);
            }
        });
    }
    assert!(matches!(peek(&path).unwrap(), Some(Peek::Reference(_))));
    assert_eq!(ring.inner.names(), [ITEM]);
}

/// A clock that was set back, or a file from a computer whose clock is ahead: the wait starts again, and the file does not go early.
#[test]
fn a_file_with_a_time_in_the_future_waits_again() {
    let dir = TempDir::new("key-file-future");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    load(&ring, &path, &check).unwrap();
    let ahead = SystemTime::now() + Duration::from_secs(86_400);
    File::options().write(true).open(&path).unwrap().set_modified(ahead).unwrap();
    assert_eq!(load(&ring, &path, &check).unwrap().unwrap().kept, Kept::File(Reason::Moving));
    assert!(load_at(&ring, &path, &check, later()).unwrap().unwrap().moved);
}

/// A second program starts while the first one is between the write to the keyring and its end, on a file that is a year old. It finds the
/// entry and must not take the old time of the file for a wait that is over.
#[test]
fn a_look_right_after_the_entry_was_written_does_not_take_an_old_file_for_a_confirmed_one() {
    for fault in [Fault::DiesAfter(3), Fault::Dies(4)] {
        let dir = TempDir::new("key-file-old-time");
        let path = key_at(&dir, KEY);
        let ring = Ring::new(fault);
        assert!(catch_unwind(AssertUnwindSafe(|| load(&ring, &path, &check).is_ok())).is_err());
        assert_eq!(ring.inner.get(ITEM).unwrap().as_deref(), Some(KEY), "the entry is there");
        ring.becomes(Fault::None);
        assert_eq!(load(&ring, &path, &check).unwrap().unwrap().kept, Kept::File(Reason::Moving));
        assert_eq!(on_disk(&path), KEY);
    }
}

/// A debug build and a test keep their keyring in the memory of the process. A key that went there would be gone at the end of it.
#[test]
fn a_keyring_in_memory_gets_no_key() {
    let dir = TempDir::new("key-file-memory");
    let path = key_at(&dir, KEY);
    let ring = MemoryKeyring::new();
    assert_eq!(ring.protection(), Protection::Memory);
    for now in [SystemTime::now(), later()] {
        assert_eq!(load_at(&ring, &path, &check, now).unwrap().unwrap().kept, Kept::File(Reason::NoKeyring));
    }
    let new = dir.path().join("new.key");
    assert_eq!(create(&ring, &new, &SecretText::new(OTHER.into()), &check).unwrap(), Kept::File(Reason::NoKeyring));
    assert!(ring.names().is_empty());
    assert_eq!((on_disk(&path), on_disk(&new)), (KEY.to_string(), OTHER.to_string()));
}

/// The way back: the key is in its file again, for this user alone, and may move again later.
#[test]
fn a_key_goes_back_into_its_file() {
    let dir = TempDir::new("key-file-restore");
    let path = key_at(&dir, KEY);
    let ring = Ring::new(Fault::None);
    assert!(!restore(&ring, &path, &check).unwrap(), "it is in the file");
    moved(&ring, &path);
    let reference = on_disk(&path);
    ring.becomes(Fault::Refuses("get"));
    assert!(restore(&ring, &path, &check).is_err());
    assert_eq!(on_disk(&path), reference, "a keyring that refuses changes nothing");
    ring.becomes(Fault::None);
    assert!(restore(&ring, &path, &check).unwrap());
    assert_eq!(on_disk(&path), KEY);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(load(&ring, &path, &check).unwrap().unwrap().kept, Kept::File(Reason::Moving), "not at once again");
    assert!(!restore(&ring, &dir.path().join("none.key"), &check).unwrap());
}
