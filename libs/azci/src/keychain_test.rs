//! The gate in front of the system keyring: a job's keyring on a closed gate is turned away
//! and the system is never asked. The keyring here is azlin-storage's counting stand-in, so
//! the tests touch no real keychain.

use std::{fs, path::PathBuf, sync::Arc};

use azlin_secrets::{Scope, Secrets};
use azul_storage::keyring::{CountingKeyring, GatedKeyring, KeyringGate, KeyringStore};

use super::*;
use crate::scratch::Scratch;
use crate::secrets::{for_job_in, Wanted};

fn folder(name: &str) -> Scratch {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/azci-keychain-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

/// The two keyrings over one gate and one counting keyring.
struct World {
    counting: Arc<CountingKeyring>,
    gate: KeyringGate,
    keyrings: Keyrings,
}

fn world(counting: Arc<CountingKeyring>, gate: KeyringGate) -> World {
    let user: Arc<dyn KeyringStore> =
        Arc::new(GatedKeyring::new(counting.clone(), gate.clone()).opening_for("a test command"));
    let background: Arc<dyn KeyringStore> =
        Arc::new(GatedKeyring::new(counting.clone(), gate.clone()));
    World { keyrings: Keyrings::from_stores(user, background), counting, gate }
}

fn wanted(name: &str) -> Wanted {
    Wanted { names: vec![name.to_string()], ..Wanted::default() }
}

#[test]
fn a_closed_gate_turns_a_job_away_and_the_system_is_not_asked() {
    let world = world(Arc::new(CountingKeyring::new()), KeyringGate::closed());
    let job = world.keyrings.background();
    assert_eq!(job.get("a-key").err(), Some(KeyringError::Deferred));
    assert!(job.put("a-key", b"x").is_err());
    assert!(job.remove("a-key").is_err());
    assert_eq!(world.counting.operations(), 0);
    assert_eq!(world.gate.refused(), 3);
    // a job never opens the gate
    assert!(!world.gate.is_open());
}

#[test]
fn the_first_call_of_the_person_opens_the_gate_and_then_a_job_reads_quietly() {
    let world = world(Arc::new(CountingKeyring::new()), KeyringGate::closed());
    world.keyrings.user().put("a-key", b"a value").unwrap();
    assert!(world.gate.is_open());
    assert_eq!(world.gate.opened_by(), Some("a test command"));
    let read = world.keyrings.background().get("a-key").unwrap().unwrap();
    assert_eq!(read.as_slice(), b"a value");
    assert!(world.keyrings.background().get("not-there").unwrap().is_none());
    assert_eq!(world.counting.counts(), (2, 1, 0));
}

#[test]
fn the_items_are_text() {
    let world = world(Arc::new(CountingKeyring::new()), KeyringGate::closed());
    let error = world.keyrings.user().put("a-key", &[0xff, 0xfe]).unwrap_err();
    assert_eq!(error, KeyringError::Failed("not text".to_string()));
    assert_eq!(world.counting.operations(), 0);
}

#[test]
fn a_job_that_names_a_secret_on_a_closed_gate_gets_deferred_and_nothing_is_read() {
    let root = folder("job");
    let counting = Arc::new(CountingKeyring::new());
    // the person stores a secret, with the gate open
    let person = world(counting.clone(), KeyringGate::closed());
    let secrets = Secrets::open(&root, person.keyrings.user()).unwrap();
    let store = secrets.active();
    secrets.put(&store, &Scope::Org, "TOKEN", "the value").unwrap();
    let before = counting.operations();
    assert!(before > 0, "the key of the store is in the keyring");

    // a later run, whose gate is closed: its job asks for the secret
    let closed = world(counting.clone(), KeyringGate::closed());
    let answer = for_job_in(&root, closed.keyrings.background(), &wanted("TOKEN"), "local");
    let error = answer.unwrap_err();
    assert!(error.contains("not opened"), "{error}");
    assert_eq!(counting.operations(), before, "the keyring was not asked");
    assert!(closed.gate.refused() >= 1);
    assert!(!closed.gate.is_open());

    // once the person has acted, the same job gets its value
    closed.keyrings.user().get("anything").unwrap();
    let values = for_job_in(&root, closed.keyrings.background(), &wanted("TOKEN"), "local").unwrap();
    assert_eq!(values["TOKEN"].as_str(), "the value");
}

#[test]
fn a_job_that_names_no_secret_asks_no_keyring_at_all() {
    let root = folder("none");
    let world = world(Arc::new(CountingKeyring::new()), KeyringGate::closed());
    let values = for_job_in(&root, world.keyrings.background(), &Wanted::default(), "local");
    assert!(values.unwrap().is_empty());
    assert_eq!(world.counting.operations(), 0);
    assert_eq!(world.gate.refused(), 0);
}

#[test]
fn a_command_gets_an_open_gate_and_the_keyring_of_a_job_gets_no_dialog() {
    // the keyrings of a command of this program are the real ones: nothing is called here,
    // only the shape is checked
    let keyrings = Keyrings::for_command("a test of the shape");
    let _ = keyrings.user();
    let _ = keyrings.background();
    // the window's keyrings are closed, and building them asks the system for nothing
    let _ = Keyrings::closed("a test of the window");
}
