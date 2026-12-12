//! The keyring as the storage layer sees it: one text per entry name, read and written from any
//! thread, errors that never show a secret.

use std::sync::Arc;

use crate::keyring::{KeyringError, KeyringStore, MemoryKeyring};

#[test]
fn a_keyring_entry_reads_back_what_was_stored_and_debug_shows_no_secret() {
    let keyring = MemoryKeyring::new();
    assert_eq!(keyring.get("azul-storage/s3/d_1"), Ok(None));
    keyring.set("azul-storage/s3/d_1", "sesame").unwrap();
    assert_eq!(
        keyring.get("azul-storage/s3/d_1").unwrap().as_deref(),
        Some("sesame")
    );
    keyring.set("azul-storage/s3/d_1", "open").unwrap();
    assert_eq!(
        keyring.get("azul-storage/s3/d_1").unwrap().as_deref(),
        Some("open"),
        "a store replaces what was there"
    );
    keyring.delete("azul-storage/s3/d_1").unwrap();
    keyring
        .delete("azul-storage/s3/d_1")
        .expect("deleting an entry that is not there is no error");
    assert_eq!(keyring.get("azul-storage/s3/d_1"), Ok(None));
    keyring.set("azcloud/checkouts", "sesame").unwrap();
    let shown = format!("{keyring:?}");
    assert!(
        shown.contains("azcloud/checkouts") && !shown.contains("sesame"),
        "{shown}"
    );
}

#[test]
fn threads_share_one_keyring_behind_its_trait() {
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let keyring = keyring.clone();
            std::thread::spawn(move || keyring.set(&format!("entry-{i}"), "value").unwrap())
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    for i in 0..8 {
        assert_eq!(
            keyring.get(&format!("entry-{i}")).unwrap().as_deref(),
            Some("value")
        );
    }
}

#[test]
fn a_keyring_error_says_what_went_wrong() {
    assert!(KeyringError::Unavailable
        .to_string()
        .contains("no keyring"));
    assert!(KeyringError::Denied.to_string().contains("refused"));
    assert!(KeyringError::Failed(String::from("locked"))
        .to_string()
        .contains("locked"));
}

#[test]
fn the_azlin_apps_share_one_keyring_namespace_and_any_other_app_keeps_its_own() {
    use crate::keyring::KeyringNamespace;
    assert_eq!(KeyringNamespace::azlin_shared().as_str(), "io.azlin.shared");
    assert_eq!(
        KeyringNamespace::app().as_str(),
        "",
        "empty: the app's own id, which azul fills in"
    );
    assert_eq!(
        KeyringNamespace::named(" org.example.Editor ").as_str(),
        "org.example.Editor"
    );
}

/// A keyring that refuses `refused` (as the user's "No" to the system's prompt does) and counts
/// every read.
struct Refusing {
    inner: MemoryKeyring,
    refused: &'static str,
    reads: std::sync::atomic::AtomicUsize,
}

impl KeyringStore for Refusing {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if key == self.refused {
            return Err(KeyringError::Denied);
        }
        self.inner.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.inner.delete(key)
    }
}

fn refusing(refused: &'static str) -> Refusing {
    let inner = MemoryKeyring::new();
    inner.set("a", "1").unwrap();
    inner.set("c", "3").unwrap();
    Refusing {
        inner,
        refused,
        reads: std::sync::atomic::AtomicUsize::new(0),
    }
}

fn keys(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

/// "Unlock drives": one round reads every drive's entry, one after the other, and the user's
/// first "No" ends it - the entries after it answer Denied unread, so a refusal is never
/// followed by one more prompt per drive.
#[test]
fn a_round_that_asks_reads_each_entry_once_and_ends_at_the_first_refusal() {
    use crate::keyring::{read_entries, Asking};
    let keyring = refusing("b");
    let answers = read_entries(&keyring, &keys(&["a", "b", "c", "missing"]), Asking::User);
    let names: Vec<&str> = answers.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(names, ["a", "b", "c", "missing"], "one answer per entry, in order");
    assert_eq!(answers[0].1, Ok(Some(String::from("1"))));
    assert_eq!(answers[1].1, Err(KeyringError::Denied));
    assert_eq!(answers[2].1, Err(KeyringError::Denied), "not read after the refusal");
    assert_eq!(answers[3].1, Err(KeyringError::Denied));
    assert_eq!(keyring.reads.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// Background work reads quietly - no read can raise a prompt - so a quiet round reads every
/// entry: one that would need the user does not hold back the drives that need nobody.
#[test]
fn a_quiet_round_reads_every_entry_even_after_a_refusal() {
    use crate::keyring::{read_entries, Asking};
    let keyring = refusing("a");
    let answers = read_entries(&keyring, &keys(&["a", "c", "missing"]), Asking::Never);
    assert_eq!(answers[0].1, Err(KeyringError::Denied));
    assert_eq!(answers[1].1, Ok(Some(String::from("3"))));
    assert_eq!(answers[2].1, Ok(None), "an entry that is not there");
    assert_eq!(keyring.reads.load(std::sync::atomic::Ordering::SeqCst), 3);
}

/// The gate of an app's keyring: closed at the start, it turns every operation away before the
/// keyring behind it sees one, and it counts what it turned away.
#[test]
fn a_closed_gate_never_reaches_the_keyring_behind_it() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let keyring = GatedKeyring::new(counting.clone(), gate.clone());
    assert_eq!(keyring.get("a"), Err(KeyringError::Deferred));
    assert_eq!(keyring.set("a", "1"), Err(KeyringError::Deferred));
    assert_eq!(keyring.delete("a"), Err(KeyringError::Deferred));
    assert_eq!(counting.operations(), 0, "no operation reached the keyring");
    assert_eq!(gate.refused(), 3);
    assert_eq!(gate.admitted(), 0);
    assert!(!gate.is_open());
    assert_eq!(gate.opened_by(), None);
}

/// The person's first action opens the gate for every clone of it; opening again is no news, so
/// the background work that waited starts once.
#[test]
fn an_open_gate_lets_every_operation_through_and_opens_once() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let one = GatedKeyring::new(counting.clone(), gate.clone());
    let two = GatedKeyring::new(counting.clone(), gate.clone());
    assert!(gate.open("unlock"), "the first call opens it");
    assert!(!gate.open("sync now"), "a later call is no news");
    assert_eq!(gate.opened_by(), Some("unlock"), "the first action stays the reason");
    one.set("a", "1").unwrap();
    assert_eq!(two.get("a").unwrap().as_deref(), Some("1"));
    two.delete("a").unwrap();
    assert_eq!(counting.counts(), (1, 1, 1));
    assert_eq!(gate.admitted(), 3);
    assert_eq!(gate.refused(), 0);
}

/// A program whose whole run is one action (a command line tool, a test) has no closed phase.
#[test]
fn a_gate_made_open_for_an_action_is_open_at_once() {
    use crate::keyring::KeyringGate;
    let gate = KeyringGate::opened_for("command line");
    assert!(gate.is_open());
    assert_eq!(gate.opened_by(), Some("command line"));
    assert!(!gate.open("again"));
}

/// A hold is a lock file of this user, not a keyring operation: it is neither counted nor turned
/// away.
#[test]
fn a_hold_is_not_a_keyring_operation() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let gate = KeyringGate::closed();
    let keyring = GatedKeyring::new(CountingKeyring::new(), gate.clone());
    let _held = keyring.hold("azul-storage/entry/a").unwrap();
    assert_eq!(gate.refused(), 0);
    assert_eq!(gate.admitted(), 0);
}

#[test]
fn the_deferred_error_says_it_is_no_answer_of_the_system() {
    let said = KeyringError::Deferred.to_string();
    assert!(said.contains("not opened yet"), "{said}");
}

/// The keyring of what the person does opens the gate with its first operation; the one of what
/// runs by itself never does, and waits at a closed gate.
#[test]
fn the_keyring_of_the_person_opens_the_gate_and_the_one_of_a_timer_never_does() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let person = GatedKeyring::new(counting.clone(), gate.clone()).opening_for("a click");
    let timer = GatedKeyring::new(counting.clone(), gate.clone());

    assert_eq!(timer.get("a"), Err(KeyringError::Deferred));
    assert!(!gate.is_open(), "a timer's operation opens nothing");
    assert_eq!(counting.operations(), 0);

    person.set("a", "1").unwrap();
    assert!(gate.is_open(), "the person's first operation opens it");
    assert_eq!(gate.opened_by(), Some("a click"));
    assert_eq!(timer.get("a").unwrap().as_deref(), Some("1"), "and the timer's keyring follows");
    assert_eq!(counting.counts(), (1, 1, 0));
}
