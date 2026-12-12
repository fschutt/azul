//! The private key of a server that is ordered is in the key store and in no file (build-ledger
//! row K1): the job that makes it, a note that names a key file, a key that left the store, the
//! scene of a finished order, and the sources of the app.

use std::path::{Path, PathBuf};

use azworkspace_core::{
    admin_model::{ServerRole, Workspace},
    limits::Limits,
    vm::{lights::Role, order::OrderSettings},
};

use super::*;
use crate::{
    ws::{Services, Ws},
    ws_actions::Act,
    ws_e2e::press,
    ws_e2e_vm::{confirmation_of, start},
    ws_vm_picker::{server_of, VmAct},
};

fn env_in(services: &Services, name: &str) -> Env {
    Env {
        http: services.http.clone(),
        reach: services.reach.clone(),
        vm: services.vm.clone(),
        keyring: services.keyring.clone(),
        dir: std::env::temp_dir().join(format!("azworkspace-vm-keys-{}-{name}", std::process::id())),
        settings: OrderSettings::default(),
        session: None,
    }
}

fn make(env: &Env, label: &str) -> Pending {
    match run(Job::Key { env: env.clone(), role: ServerRole::Mail, label: label.to_string() }, &Limits::default()) {
        Answer::Key(Ok(pending)) => pending,
        other => panic!("no key was made: {other:?}"),
    }
}

/// Every file under `dir`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return found };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// Fails when a file under `dir` holds a private key, or when the folder `keys` of the app has any file.
fn assert_no_private_key_file(dir: &Path) {
    for file in files_under(dir) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(!String::from_utf8_lossy(&bytes).contains("PRIVATE KEY"), "{} holds a private key", file.display());
    }
    assert!(files_under(&dir.join("keys")).is_empty(), "the keys folder of the app has a file: {:?}", files_under(&dir.join("keys")));
}

#[test]
fn the_key_made_for_an_order_is_in_the_key_store_and_in_no_file() {
    let services = Services::sample();
    let env = env_in(&services, "made");
    let pending = make(&env, "buyvm-server");
    assert!(pending.key.path.is_empty() && pending.key.generated, "{:?}", pending.key);
    let name = pending.key.store_name().expect("a name in the key store");
    let kept = KeyringKeys::new(env.keyring.clone()).get(&name).expect("the store answers").expect("the private half is in the store");
    assert!(kept.expose().contains("PRIVATE KEY"), "it is a private key");
    assert_no_private_key_file(&env.dir);
    // the note names the key in the store and holds the public half only
    let note = std::fs::read_to_string(env.dir.join(PENDING_FILE)).expect("the note");
    assert!(note.contains("ssh-ed25519") && !note.contains("PRIVATE KEY"));
}

#[test]
fn the_same_key_is_found_again_while_its_private_half_is_in_the_store_and_a_new_one_when_it_is_gone() {
    let services = Services::sample();
    let env = env_in(&services, "again");
    let first = make(&env, "first");
    assert_eq!(make(&env, "second").key, first.key, "the same key, not a second one");
    assert!(kept_pending(&env.dir, &KeyringKeys::new(env.keyring.clone())).is_some());
    // the private half left the store: the note is no key any more
    let name = first.key.store_name().expect("a name");
    KeyringKeys::new(env.keyring.clone()).remove(&name).expect("removed");
    assert!(kept_pending(&env.dir, &KeyringKeys::new(env.keyring.clone())).is_none());
    let next = make(&env, "third");
    assert_ne!(next.key.key_id, first.key.key_id, "a new key was made");
    assert_no_private_key_file(&env.dir);
}

#[test]
fn a_note_that_names_a_key_file_is_not_a_key_of_the_app() {
    let services = Services::sample();
    let env = env_in(&services, "file");
    std::fs::create_dir_all(&env.dir).expect("a folder");
    let old = Pending {
        key: KeyRef {
            label: "old".to_string(),
            path: env.dir.join("keys").join("old.key").to_string_lossy().into_owned(),
            algorithm: "ssh-ed25519".to_string(),
            public_line: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOldNoteOldNoteOldNoteOldNoteOldNoteOldNote old".to_string()),
            fingerprint: None,
            key_id: None,
            generated: true,
        },
        role: ServerRole::Mail,
    };
    std::fs::write(env.dir.join(PENDING_FILE), serde_json::to_vec(&old).expect("JSON")).expect("the note");
    assert_eq!(read_pending(&env.dir), None, "a key file is no key of the app");
    let made = make(&env, "new");
    assert!(made.key.path.is_empty(), "a new key is made, in the store");
    assert_ne!(made.key.label, "old");
    assert_no_private_key_file(&env.dir);
}

#[test]
fn a_finished_order_leaves_no_private_key_file_in_the_folder_of_the_window() {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, "test-keys-no-file", Role::Mail);
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = ws.vm.confirm.as_ref().map(Order::shown).expect("an order is on the confirmation");
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    let intent = ws.vm.made.last().expect("an order in the journal").clone();
    let key = server_of(&ws, &intent).and_then(|server| server.key.clone()).expect("the server of the order has a key");
    assert!(key.path.is_empty() && key.generated, "{key:?}");
    let name = key.store_name().expect("a name in the key store");
    let kept = KeyringKeys::new(ws.services.keyring.clone()).get(&name).expect("the store answers").expect("the private half is in the key store");
    assert!(kept.expose().contains("PRIVATE KEY"));
    assert_no_private_key_file(&ws.dir);
}

#[test]
fn no_source_of_the_app_writes_a_private_key_file() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in files_under(&src) {
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        if !name.ends_with(".rs") || name.ends_with("_test.rs") || name.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for call in ["generate_and_store(", "write_private_file("] {
            assert!(!text.contains(call), "{name} calls {call}: a private key goes to the key store, not to a file");
        }
    }
}
