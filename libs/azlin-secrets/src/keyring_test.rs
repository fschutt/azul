use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use super::*;
use crate::{test_folder, Scope, Secrets, LOCAL_STORE};

const NOT_OPENED: &str = "the keyring is not opened yet: nothing the person did needs it so far";

/// A keyring behind a closed gate, as the app hands it in: every call is answered `Deferred`.
/// The counts are the calls that reached it.
#[derive(Default)]
struct Closed {
    gets: AtomicUsize,
    puts: AtomicUsize,
    removes: AtomicUsize,
}

impl Keyring for Closed {
    fn put(&self, _id: &str, _value: &[u8]) -> Result<(), KeyringError> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        Err(KeyringError::Deferred)
    }

    fn get(&self, _id: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        Err(KeyringError::Deferred)
    }

    fn remove(&self, _id: &str) -> Result<(), KeyringError> {
        self.removes.fetch_add(1, Ordering::SeqCst);
        Err(KeyringError::Deferred)
    }
}

#[test]
fn a_closed_gate_is_a_failure_of_its_own() {
    assert_eq!(KeyringError::Deferred, KeyringError::Deferred.clone());
    for other in [
        KeyringError::Unavailable,
        KeyringError::Denied,
        KeyringError::Failed(NOT_OPENED.to_string()),
    ] {
        assert_ne!(KeyringError::Deferred, other);
    }
    assert_eq!(format!("{:?}", KeyringError::Deferred), "Deferred");
}

#[test]
fn a_closed_gate_is_told_as_a_keyring_that_is_not_opened_yet() {
    let said = SecretsError::from(KeyringError::Deferred);
    assert_eq!(said, SecretsError::Other(NOT_OPENED.to_string()));
    assert!(said.to_string().contains(NOT_OPENED), "{said}");
}

#[test]
fn the_other_failures_are_told_as_before() {
    assert_eq!(SecretsError::from(KeyringError::Unavailable), SecretsError::NoKeyring);
    assert_eq!(SecretsError::from(KeyringError::Denied), SecretsError::KeyringDenied);
    assert_eq!(
        SecretsError::from(KeyringError::Failed("locked".to_string())),
        SecretsError::Other("locked".to_string())
    );
}

#[test]
fn the_library_over_a_closed_keyring_says_so_and_keeps_no_key() {
    let root = test_folder("keyring-closed");
    let keyring = Arc::new(Closed::default());
    let secrets = Secrets::open(&root, Box::new(keyring.clone())).expect("open");
    let said = SecretsError::Other(NOT_OPENED.to_string());
    assert_eq!(secrets.keyring_status(), Err(said.clone()));
    assert_eq!(secrets.put(LOCAL_STORE, &Scope::Org, "TOKEN", "v"), Err(said));
    assert!(keyring.gets.load(Ordering::SeqCst) >= 2, "the status and the write asked the keyring");
    assert_eq!(keyring.puts.load(Ordering::SeqCst), 0, "no key was made while the gate was closed");
    assert_eq!(keyring.removes.load(Ordering::SeqCst), 0);
}
