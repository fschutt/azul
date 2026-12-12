//! The start of AzDrive does no keyring operation: both of the app's keyrings answer `Deferred`
//! while the gate is closed, and the keyring behind them sees nothing - not a read, not a write,
//! not a removal. Opened by the person's action, the same handles reach it.

use std::sync::Arc;

use azul_storage::{
    keyring::{Asking, CountingKeyring, KeyringError, KeyringGate, KeyringStore},
    testing::TempDir,
};

use crate::keyrings::Keyrings;

/// Keyrings over two counting maps, behind `gate`; the locks are in `dir`.
fn counted(gate: &KeyringGate, dir: &TempDir) -> (Keyrings, Arc<CountingKeyring>, Arc<CountingKeyring>) {
    let user = Arc::new(CountingKeyring::new());
    let background = Arc::new(CountingKeyring::new());
    let keyrings = Keyrings::over(
        gate,
        Arc::clone(&user) as Arc<dyn KeyringStore>,
        Arc::clone(&background) as Arc<dyn KeyringStore>,
        dir.path(),
    );
    (keyrings, user, background)
}

/// Every kind of operation, on both handles.
fn try_everything(keyrings: &Keyrings) -> Vec<Result<(), KeyringError>> {
    let mut answers = Vec::new();
    for keyring in [keyrings.user(), keyrings.background()] {
        let store = keyring.store();
        answers.push(store.get("d_1").map(|_| ()));
        answers.push(store.set("d_1", "keys"));
        answers.push(store.delete("d_1"));
    }
    answers
}

#[test]
fn a_closed_gate_leaves_both_keyrings_untouched_and_says_it_is_not_opened_yet() {
    let dir = TempDir::new("azdrive-keyrings-closed");
    let gate = KeyringGate::closed();
    let (keyrings, user, background) = counted(&gate, &dir);
    for answer in try_everything(&keyrings) {
        assert_eq!(answer, Err(KeyringError::Deferred));
    }
    assert_eq!(user.operations(), 0, "the user's keyring saw nothing");
    assert_eq!(background.operations(), 0, "the background keyring saw nothing");
    assert_eq!(gate.refused(), 6, "the refusals are counted");
    assert_eq!(gate.admitted(), 0);
    assert!(!gate.is_open());
}

#[test]
fn an_open_gate_lets_every_operation_through_to_the_keyring_of_its_handle() {
    let dir = TempDir::new("azdrive-keyrings-open");
    let gate = KeyringGate::closed();
    let (keyrings, user, background) = counted(&gate, &dir);
    assert!(gate.open("a test"), "the first opening says so");
    for answer in try_everything(&keyrings) {
        assert!(answer.is_ok(), "{answer:?}");
    }
    assert_eq!(user.counts(), (1, 1, 1), "the user's keyring: one of each");
    assert_eq!(background.counts(), (1, 1, 1), "the background keyring: one of each");
    assert_eq!(gate.refused(), 0);
    assert_eq!(gate.opened_by(), Some("a test"));
}

#[test]
fn a_gate_opened_by_a_clone_of_the_keyrings_is_open_for_all_of_them() {
    let dir = TempDir::new("azdrive-keyrings-clone");
    let gate = KeyringGate::closed();
    let (keyrings, user, _background) = counted(&gate, &dir);
    // A worker thread, a timer and a dialog each hold a clone.
    let worker = keyrings.clone();
    assert_eq!(worker.user().store().get("d_1"), Err(KeyringError::Deferred));
    assert!(keyrings.gate().open("unlock"));
    assert_eq!(worker.user().store().get("d_1"), Ok(None));
    assert_eq!(user.counts(), (1, 0, 0), "only the read after the opening reached the keyring");
    assert!(!worker.gate().open("unlock again"), "opening twice changes nothing");
}

#[test]
fn the_two_handles_are_told_apart_and_the_stores_are_the_same_gated_keyrings() {
    let keyrings = Keyrings::closed();
    assert!(keyrings.is_background(keyrings.background()));
    assert!(!keyrings.is_background(keyrings.user()));
    assert!(Arc::ptr_eq(&keyrings.store(Asking::User), &keyrings.user().store_arc()));
    assert!(Arc::ptr_eq(&keyrings.store(Asking::Never), &keyrings.background().store_arc()));
    // The store of a worker is behind the same gate: closed at the start.
    assert_eq!(keyrings.store(Asking::User).get("d_1"), Err(KeyringError::Deferred));
    assert_eq!(keyrings.store(Asking::Never).get("d_1"), Err(KeyringError::Deferred));
    assert_eq!(keyrings.gate().refused(), 2);
}
