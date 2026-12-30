use std::sync::atomic::{AtomicUsize, Ordering};

use azul_storage::{
    keyring::{GatedKeyring, KeyringError, KeyringGate, MemoryKeyring},
    testing::TempDir,
};

use crate::{
    secrets::{drive_token_entry, AtRest, FileSecrets, SEALED_FORMAT},
    state::StateDir,
};

use super::*;

/// A keyring that keeps its entries for the next run, as the one of a system does.
struct OfTheSystem(Arc<MemoryKeyring>);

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

/// The folder of `dir` with `ring` as the keyring that asks and as the quiet one.
fn with(dir: &TempDir, ring: Arc<dyn KeyringStore>) -> StateDir {
    StateDir::open(dir.path()).unwrap().sealed_with(Keyrings { asking: ring.clone(), quiet: ring })
}

/// A new run of the bridge on the state folder of `dir`.
fn run(dir: &TempDir, ring: &Arc<MemoryKeyring>) -> StateDir {
    with(dir, Arc::new(OfTheSystem(ring.clone())))
}

fn on_disk(dir: &TempDir) -> String {
    std::fs::read_to_string(dir.path().join("secrets.json")).unwrap()
}

/// The key was made by a run two minutes ago.
fn time_passes(dir: &TempDir) {
    let before = SystemTime::now() - 2 * key_file::CONFIRM_AFTER;
    std::fs::File::options().write(true).open(dir.path().join(KEY_FILE)).unwrap().set_modified(before).unwrap();
}

/// A folder of an earlier version whose session is sealed, and its keyring.
fn sealed_folder() -> (TempDir, Arc<MemoryKeyring>, String) {
    let dir = TempDir::new("azcloud-sealing");
    let token = drive_token_entry("d_1");
    StateDir::open(dir.path()).unwrap().secrets().set(&token, "dt_f.0.sesame").unwrap();
    let ring = Arc::new(MemoryKeyring::new());
    run(&dir, &ring).secrets().seal_what_is_plain().unwrap();
    time_passes(&dir);
    run(&dir, &ring).secrets().seal_what_is_plain().unwrap();
    (dir, ring, token)
}

/// A keyring that does not answer left the session readable, and nobody was told.
#[test]
fn a_session_that_stays_readable_is_known() {
    let dir = TempDir::new("azcloud-sealing-at-rest");
    let secrets = StateDir::open(dir.path()).unwrap().secrets();
    let at_rest = |days: u32| secrets.at_rest(SystemTime::now() + days * std::time::Duration::from_secs(25 * 60 * 60)).unwrap();
    assert_eq!(at_rest(0), AtRest::Closed, "there is none");
    secrets.set(&drive_token_entry("d_1"), "dt_f.0.sesame").unwrap();
    assert_eq!(at_rest(0), AtRest::Readable, "no key was ever made");
    let ring = Arc::new(MemoryKeyring::new());
    run(&dir, &ring).secrets().seal_what_is_plain().unwrap();
    assert_eq!((at_rest(0), at_rest(1)), (AtRest::ClosedSoon, AtRest::Readable));
    time_passes(&dir);
    run(&dir, &ring).secrets().seal_what_is_plain().unwrap();
    assert_eq!((at_rest(0), at_rest(1)), (AtRest::Closed, AtRest::Closed));
    // a run without the keyring keeps the new session as it is
    secrets.set(&drive_token_entry("d_2"), "dt_f.1.sesame").unwrap();
    assert_eq!(at_rest(0), AtRest::Readable);
}

/// The first run makes the key and seals nothing; the next one, which reads the key from the keyring, seals. The session is had
/// all the time, and rotates sealed.
#[test]
fn a_session_in_the_clear_is_sealed_by_the_second_run() {
    let dir = TempDir::new("azcloud-sealing-first");
    let token = drive_token_entry("d_1");
    StateDir::open(dir.path()).unwrap().secrets().set(&token, "dt_f.0.sesame").unwrap();
    let ring = Arc::new(MemoryKeyring::new());
    let first = run(&dir, &ring);
    first.secrets().seal_what_is_plain().unwrap();
    first.secrets().set(&token, "dt_f.1.sesame").unwrap();
    assert!(on_disk(&dir).contains("dt_f.1.sesame"), "no other run has seen the key yet");
    assert_eq!(ring.names().len(), 1);
    assert!(!std::fs::read_to_string(dir.path().join(KEY_FILE)).unwrap().contains("key="), "a reference, no key");

    time_passes(&dir);
    let second = run(&dir, &ring);
    second.secrets().seal_what_is_plain().unwrap();
    let text = on_disk(&dir);
    assert!(!text.contains("sesame") && text.contains(SEALED_FORMAT), "{text}");
    assert_eq!(second.secrets().get(&token).unwrap().as_deref(), Some("dt_f.1.sesame"));
    second.secrets().set(&token, "dt_f.2.sesame").unwrap();
    assert!(!on_disk(&dir).contains("sesame"));
    assert_eq!(run(&dir, &ring).secrets().get(&token).unwrap().as_deref(), Some("dt_f.2.sesame"));
    assert!(second.secrets().remove(&token).unwrap());
    assert_eq!(second.secrets().get(&token).unwrap(), None);
}

/// The keyring lost the key before the second run (a debug build keeps it in memory, the power went): nothing was sealed with it.
#[test]
fn a_keyring_that_loses_the_key_after_the_first_run_costs_no_session() {
    let dir = TempDir::new("azcloud-sealing-lost");
    let token = drive_token_entry("d_1");
    StateDir::open(dir.path()).unwrap().secrets().set(&token, "dt_f.0.sesame").unwrap();
    for round in 1..=3 {
        let state = run(&dir, &Arc::new(MemoryKeyring::new()));
        state.secrets().seal_what_is_plain().unwrap();
        let next = format!("dt_f.{round}.sesame");
        state.secrets().set(&token, &next).unwrap();
        assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some(next.as_str()));
        time_passes(&dir);
    }
    // a keyring that says itself that it keeps nothing gets no key at all
    let other = TempDir::new("azcloud-sealing-memory");
    let state = with(&other, Arc::new(MemoryKeyring::new()));
    state.secrets().set(&token, "dt_f.0.sesame").unwrap();
    assert!(!other.path().join(KEY_FILE).exists());
}

/// The keyring is locked when a new token has to be kept: the token server has spent the old one, so the new one goes into the file as
/// it is, and is sealed when the keyring answers again.
#[test]
fn a_locked_keyring_costs_no_new_token() {
    let (dir, ring, token) = sealed_folder();
    let gate = KeyringGate::closed();
    let locked = || with(&dir, Arc::new(GatedKeyring::new(OfTheSystem(ring.clone()), gate.clone())));
    let state = locked();
    let why = state.secrets().get(&token).unwrap_err().to_string();
    assert!(!why.contains("sesame"), "{why}");
    state.secrets().set(&token, "dt_f.1.sesame").unwrap();
    assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some("dt_f.1.sesame"));
    gate.open("a click");
    let state = locked();
    state.secrets().seal_what_is_plain().unwrap();
    assert!(!on_disk(&dir).contains("sesame"));
    assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some("dt_f.1.sesame"));
}

/// A keyring that counts the questions and refuses each of them, as a person does who says no to the dialog.
struct Refusing(AtomicUsize);

impl KeyringStore for Refusing {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(KeyringError::Denied)
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(KeyringError::Denied)
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }

    fn protection(&self) -> Protection {
        Protection::Os
    }
}

/// The person says no: one question for the whole run, however often the session is read and changes. The quiet keyring is asked from then
/// on, so that the bridge goes on by itself when the keyring is open again. It holds for a folder without a key and for one that has a key.
#[test]
fn a_keyring_that_refuses_is_asked_once_in_a_run() {
    let (sealed, ring, token) = sealed_folder();
    let fresh = TempDir::new("azcloud-sealing-refused");
    for (dir, quiet) in [(&fresh, Arc::new(MemoryKeyring::new())), (&sealed, ring)] {
        let asking = Arc::new(Refusing(AtomicUsize::new(0)));
        let gate = KeyringGate::closed();
        let state = StateDir::open(dir.path()).unwrap().sealed_with(Keyrings {
            asking: asking.clone(),
            quiet: Arc::new(GatedKeyring::new(OfTheSystem(quiet), gate.clone())),
        });
        let _ = state.secrets().get(&token);
        for round in 0..4 {
            state.secrets().set(&drive_token_entry("d_2"), "dt_g.0.sesame").unwrap();
            state.secrets().set(&token, &format!("dt_f.{round}.sesame")).unwrap();
            state.secrets().seal_what_is_plain().unwrap();
        }
        assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some("dt_f.3.sesame"));
        gate.open("the person opened the keyring");
        state.secrets().seal_what_is_plain().unwrap();
        assert_eq!(on_disk(dir).contains("sesame"), std::ptr::eq(dir, &fresh), "a folder that had its key seals in the same run");
        assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some("dt_f.3.sesame"));
        assert_eq!(asking.0.load(Ordering::SeqCst), 1);
    }
}

/// A run was cut off after it wrote the key file and before the keyring had the key: the next runs bring the key into the keyring, and
/// then the session is sealed.
#[test]
fn a_key_that_was_left_in_the_clear_goes_into_the_keyring() {
    let dir = TempDir::new("azcloud-sealing-cut");
    let token = drive_token_entry("d_1");
    StateDir::open(dir.path()).unwrap().secrets().set(&token, "dt_f.0.sesame").unwrap();
    let text = SecretText::new(format!("{HEADER}\nkey={}\n", encode_hex(&[7u8; KEY_BYTES])));
    assert!(matches!(key_file::create(&key_file::NoKeyring, &dir.path().join(KEY_FILE), &text, &name_of), Ok(Kept::File(_))));
    let ring = Arc::new(MemoryKeyring::new());
    for _ in 0..3 {
        run(&dir, &ring).secrets().seal_what_is_plain().unwrap();
        time_passes(&dir);
    }
    assert!(!on_disk(&dir).contains("sesame"));
    assert!(!std::fs::read_to_string(dir.path().join(KEY_FILE)).unwrap().contains("key="));
    assert_eq!(run(&dir, &ring).secrets().get(&token).unwrap().as_deref(), Some("dt_f.0.sesame"));
}

/// The folder is moved or renamed: its key goes with it, because the reference is in it.
#[test]
fn a_folder_that_moved_still_opens() {
    let (dir, ring, token) = sealed_folder();
    let other = TempDir::new("azcloud-sealing-moved");
    for name in ["secrets.json", KEY_FILE] {
        std::fs::copy(dir.path().join(name), other.path().join(name)).unwrap();
    }
    assert_eq!(run(&other, &ring).secrets().get(&token).unwrap().as_deref(), Some("dt_f.0.sesame"));
}

/// A run without the keyring (`--keyring file`), another keyring and a changed file: an error that names the entry, no secret, and the file
/// is left as it is.
#[test]
fn a_sealed_entry_without_its_key_is_an_error_and_stays() {
    let (dir, ring, token) = sealed_folder();
    let before = on_disk(&dir);
    let plain = FileSecrets::new(dir.path().join("secrets.json"));
    assert!(plain.get(&token).unwrap_err().to_string().contains("sealed with a key in the keyring"));
    assert!(run(&dir, &Arc::new(MemoryKeyring::new())).secrets().get(&token).is_err());
    assert_eq!(on_disk(&dir), before);
    // the sealed text under another name does not open
    let moved = before.replace("azlin/d_1", "azlin/d_2");
    std::fs::write(dir.path().join("secrets.json"), moved).unwrap();
    assert!(run(&dir, &ring).secrets().get(&drive_token_entry("d_2")).is_err());
}

/// A computer without a keyring: the file is what it was before, and no key file appears.
#[test]
fn a_computer_without_a_keyring_keeps_the_file_as_before() {
    let dir = TempDir::new("azcloud-sealing-none");
    let token = drive_token_entry("d_1");
    let state = with(&dir, Arc::new(key_file::NoKeyring));
    state.secrets().set(&token, "dt_f.0.sesame").unwrap();
    assert_eq!(state.secrets().get(&token).unwrap().as_deref(), Some("dt_f.0.sesame"));
    assert!(!dir.path().join(KEY_FILE).exists());
}
