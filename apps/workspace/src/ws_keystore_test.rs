use std::{path::PathBuf, sync::atomic::{AtomicUsize, Ordering}};

use azworkspace_core::{key_store::MemoryKeyStore, ssh_keys::{generate_in_store, KeyRef}};

use super::*;
use crate::ws::Services;

#[test]
fn a_refusal_names_the_entry_and_nothing_else() {
    let words = failed("azlin-workspace-page-pag-1");
    assert_eq!(words.key, "azworkspace-key-store-failed");
    assert_eq!(words.args, vec![("name".to_string(), "azlin-workspace-page-pag-1".to_string())]);
}

#[test]
fn the_keys_of_a_run_that_reads_none_refuse_every_call_and_name_the_entry_only() {
    let words = NoKeys.get("azlin-workspace-ssh-mail-x").expect_err("no key store");
    assert_eq!(words.key, "azworkspace-key-store-failed");
    assert!(NoKeys.put("a", &Secret::from_string("secret".to_string())).is_err());
    assert!(NoKeys.remove("a").is_err());
}

/// A key store that counts the questions put to it.
struct Counting {
    inside: MemoryKeyStore,
    gets: AtomicUsize,
}

impl KeyStore for Counting {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        self.inside.put(name, key)
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inside.get(name)
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        self.inside.remove(name)
    }
}

/// A key store that is locked.
struct Locked;

impl KeyStore for Locked {
    fn put(&self, name: &str, _key: &Secret) -> Outcome<()> {
        Err(failed(name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        Err(failed(name))
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        Err(failed(name))
    }
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }
}

#[test]
fn a_key_that_is_not_in_the_store_is_said_when_a_call_needs_it_and_nothing_is_tried() {
    let ssh = StoreSsh::over(Arc::new(MemoryKeyStore::new()), "azlin-workspace-ssh-mail-none".to_string());
    let words = ssh.run(&target(), "true", Duration::from_secs(1)).expect_err("no key");
    assert_eq!(words.key, "azworkspace-key-store-missing");
    assert_eq!(words.get("name"), Some("azlin-workspace-ssh-mail-none"));
}

#[test]
fn a_store_that_refuses_is_said_as_it_is() {
    let ssh = StoreSsh::over(Arc::new(Locked), "azlin-workspace-ssh-mail-x".to_string());
    assert_eq!(ssh.scan_host_key("203.0.113.7", 22).expect_err("locked").key, "azworkspace-key-store-failed");
    assert_eq!(ssh.copy_file(&target(), Path::new("/nothing"), "/tmp/x", Duration::from_secs(1)).expect_err("locked").key, "azworkspace-key-store-failed");
}

#[test]
fn the_key_is_read_from_the_store_once_for_all_the_calls_of_a_job() {
    let store = Arc::new(Counting { inside: MemoryKeyStore::new(), gets: AtomicUsize::new(0) });
    let key = generate_in_store(store.as_ref(), "mail").expect("a key");
    let name = key.store_name().expect("a name");
    let ssh = StoreSsh::over(store.clone(), name);
    assert!(ssh.client().is_ok());
    assert!(ssh.client().is_ok());
    assert_eq!(store.gets.load(Ordering::SeqCst), 1);
}

#[test]
fn the_ssh_that_only_reads_host_keys_makes_its_own_key_and_asks_no_store() {
    let ssh = StoreSsh::scanner();
    assert!(ssh.client().is_ok());
    assert!(matches!(ssh.source, Source::Throwaway));
}

fn same_ssh(a: &Services, b: &Services) -> bool {
    std::ptr::addr_eq(Arc::as_ptr(&a.ssh), Arc::as_ptr(&b.ssh))
}

fn a_key(path: &str, id: Option<&str>) -> KeyRef {
    KeyRef { label: "mail".to_string(), path: path.to_string(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: id.map(str::to_string), generated: false }
}

#[test]
fn only_a_key_in_the_store_changes_the_ssh_of_a_job_and_a_sample_run_never_does() {
    let mut real = Services::sample();
    real.sample_dns = None;
    assert!(same_ssh(&real, &real.for_key(None)));
    assert!(same_ssh(&real, &real.for_key(Some(&a_key("/home/anna/.ssh/id_ed25519", None)))), "a key file is used as it is");
    assert!(!same_ssh(&real, &real.for_key(Some(&a_key("", Some("0123456789abcdef"))))), "a key without a file is read from the store");
    let sample = Services::sample();
    assert!(same_ssh(&sample, &sample.for_key(Some(&a_key("", Some("0123456789abcdef"))))), "a sample run touches no keyring");
}
