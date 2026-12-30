//! The adapter holds no rule: it copies the library's kinds, scopes and stores across the seam and
//! hands the app's keyring over as bytes. The tests run the library's local store (SQLite in the
//! program, as the library's own tests do) with the library's keyring in memory. The system keyring
//! stays out of reach.

use azul_storage::{
    keyring::{CountingKeyring, GatedKeyring, KeyringGate},
    testing::TempDir,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

use super::*;

fn key(store: &str, scope: Scope, name: &str) -> SecretKey {
    SecretKey { store: store.to_string(), scope, name: name.to_string() }
}

fn org(name: &str) -> SecretKey {
    key(lib::LOCAL_STORE, Scope::org(), name)
}

fn open_in(dir: &TempDir, keyring: Arc<lib::MemoryKeyring>) -> LibraryStores {
    LibraryStores::open(lib::Secrets::open(&dir.path().join("ci"), Box::new(keyring)).expect("open"))
}

/// A keyring that answers every call with one failure.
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

// ---- the kinds, the scopes, the caps ----

#[test]
fn every_refusal_of_the_library_is_the_kind_of_the_same_name() {
    let pairs = [
        (lib::SecretsError::NotFound, StoreError::NotFound),
        (lib::SecretsError::Exists, StoreError::Exists),
        (lib::SecretsError::NoKeyring, StoreError::NoKeyring),
        (lib::SecretsError::KeyringDenied, StoreError::KeyringDenied),
        (lib::SecretsError::AccountToken, StoreError::AccountToken),
        (lib::SecretsError::TokenRejected, StoreError::TokenRejected),
        (lib::SecretsError::Unreachable, StoreError::Unreachable),
        (lib::SecretsError::ReadOnly, StoreError::ReadOnly),
        (lib::SecretsError::Conflict { current: 7 }, StoreError::Conflict { current: 7 }),
        (lib::SecretsError::Older { known: 5, shown: 4 }, StoreError::Older { known: 5, shown: 4 }),
        (lib::SecretsError::Gone { known: 5 }, StoreError::Gone { known: 5 }),
        (lib::SecretsError::OldLetters, StoreError::OldLetters),
        (lib::SecretsError::ActiveStore, StoreError::ActiveStore),
        (lib::SecretsError::BuiltInStore, StoreError::BuiltInStore),
        (lib::SecretsError::BadName, StoreError::BadName),
        (lib::SecretsError::BadAddress, StoreError::BadAddress),
        (lib::SecretsError::TooLarge { max: 8 }, StoreError::TooLarge { max: 8 }),
        (lib::SecretsError::TooMany { max: 9 }, StoreError::TooMany { max: 9 }),
        (lib::SecretsError::MissingKey("the-item".to_string()), StoreError::MissingKey("the-item".to_string())),
        (lib::SecretsError::Damaged, StoreError::Damaged),
        (lib::SecretsError::Other("why".to_string()), StoreError::Other("why".to_string())),
    ];
    for (library, seam) in pairs {
        assert_eq!(store_error(library.clone()), seam, "{library:?}");
    }
}

#[test]
fn a_scope_goes_across_and_comes_back_unchanged() {
    for scope in [Scope::org(), Scope::of(ScopeKind::Repo, "azlin/site"), Scope::of(ScopeKind::Env, "production"), Scope::of(ScopeKind::Runner, "build-1")] {
        assert_eq!(seam_scope(&library_scope(&scope)), scope);
    }
    assert_eq!(library_scope(&Scope::of(ScopeKind::Repo, "site")), lib::Scope::Repo("site".to_string()));
    assert_eq!(library_scope(&Scope::org()), lib::Scope::Org);
}

#[test]
fn the_caps_are_the_libraries_and_need_no_lock() {
    let dir = TempDir::new("secret-adapter-caps");
    let lazy = LibraryStores::lazy(dir.path().join("ci"), Arc::new(azul_storage::keyring::MemoryKeyring::new()));
    assert_eq!(lazy.caps(), Caps::default());
    assert_eq!(lazy.caps(), seam_caps(lib::Caps::default()));
    assert!(!dir.path().join("ci").exists(), "asking for the caps opens nothing");
}

// ---- the keyring of the app, as the library asks for it ----

#[test]
fn the_keyring_of_the_app_holds_the_libraries_items_as_text() {
    let inner = Arc::new(azul_storage::keyring::MemoryKeyring::new());
    let keyring = StorageKeyring::new(inner.clone());
    assert_eq!(lib::Keyring::get(&keyring, "io.azlin.ci.test"), Ok(None));
    assert_eq!(lib::Keyring::put(&keyring, "io.azlin.ci.test", b"0a1b2c"), Ok(()));
    assert_eq!(inner.get("io.azlin.ci.test"), Ok(Some("0a1b2c".to_string())), "the app's keyring holds text");
    let read = lib::Keyring::get(&keyring, "io.azlin.ci.test").expect("get").expect("an item");
    assert_eq!(read.as_slice(), b"0a1b2c");
    assert_eq!(lib::Keyring::remove(&keyring, "io.azlin.ci.test"), Ok(()));
    assert_eq!(lib::Keyring::remove(&keyring, "io.azlin.ci.test"), Ok(()), "an item that is not there is fine");
    assert_eq!(inner.names(), Vec::<String>::new());
}

#[test]
fn an_item_that_is_no_text_is_not_stored() {
    let inner = Arc::new(azul_storage::keyring::MemoryKeyring::new());
    let keyring = StorageKeyring::new(inner.clone());
    let refused = lib::Keyring::put(&keyring, "io.azlin.ci.test", &[0xff, 0xfe]);
    assert!(matches!(refused, Err(lib::KeyringError::Failed(_))), "{refused:?}");
    assert!(inner.names().is_empty());
}

#[test]
fn the_failures_of_the_keyring_of_the_app_are_the_libraries() {
    for (given, wanted) in [
        (KeyringError::Denied, lib::KeyringError::Denied),
        (KeyringError::Deferred, lib::KeyringError::Deferred),
        (KeyringError::Unavailable, lib::KeyringError::Unavailable),
        (KeyringError::Failed("locked".to_string()), lib::KeyringError::Failed("locked".to_string())),
    ] {
        let keyring = StorageKeyring::new(Arc::new(Refusing(given)));
        assert_eq!(lib::Keyring::get(&keyring, "x").err(), Some(wanted.clone()));
        assert_eq!(lib::Keyring::put(&keyring, "x", b"y").err(), Some(wanted.clone()));
        assert_eq!(lib::Keyring::remove(&keyring, "x").err(), Some(wanted));
    }
}

#[test]
fn a_keyring_that_says_no_is_told_to_the_window_as_a_kind() {
    let dir = TempDir::new("secret-adapter-denied");
    let denied = LibraryStores::lazy(dir.path().join("ci"), Arc::new(Refusing(KeyringError::Denied)));
    assert_eq!(denied.keyring_status(), Err(StoreError::KeyringDenied));
    let none = LibraryStores::lazy(dir.path().join("ci"), Arc::new(Refusing(KeyringError::Unavailable)));
    assert_eq!(none.keyring_status(), Err(StoreError::NoKeyring));
    assert_eq!(none.stores().map(|stores| stores.len()), Ok(1), "the list of stores needs no keyring");
}

#[test]
fn a_keyring_behind_a_closed_gate_is_told_as_not_opened_yet_and_is_never_asked() {
    let said = StoreError::Other("the keyring is not opened yet: nothing the person did needs it so far".to_string());
    let backend = Arc::new(CountingKeyring::new());
    let closed = Arc::new(GatedKeyring::new(backend.clone(), KeyringGate::closed()));
    let keyring = StorageKeyring::new(closed.clone());
    assert_eq!(lib::Keyring::get(&keyring, "x").err(), Some(lib::KeyringError::Deferred));
    assert_eq!(lib::Keyring::put(&keyring, "x", b"y").err(), Some(lib::KeyringError::Deferred));
    assert_eq!(lib::Keyring::remove(&keyring, "x").err(), Some(lib::KeyringError::Deferred));
    let dir = TempDir::new("secret-adapter-closed");
    let stores = LibraryStores::lazy(dir.path().join("ci"), closed);
    assert_eq!(stores.keyring_status(), Err(said.clone()));
    assert_eq!(stores.put(&org("TOKEN"), "value"), Err(said));
    assert_eq!(backend.operations(), 0, "the system keyring was not reached");
}

// ---- the late start ----

#[test]
fn the_library_is_opened_by_the_first_call_and_a_damaged_list_is_told_every_time() {
    let dir = TempDir::new("secret-adapter-late");
    let root = dir.path().join("ci");
    let lazy = LibraryStores::lazy(root.clone(), Arc::new(azul_storage::keyring::MemoryKeyring::new()));
    assert!(!root.exists());
    let stores = lazy.stores().expect("stores");
    assert_eq!(stores.len(), 1);
    assert_eq!((stores[0].name.as_str(), stores[0].kind), (lib::LOCAL_STORE, StoreKind::Azlin));
    assert_eq!(lazy.active(), Ok(lib::LOCAL_STORE.to_string()));

    let broken = TempDir::new("secret-adapter-damaged");
    let broken_root = broken.path().join("ci");
    std::fs::create_dir_all(&broken_root).expect("folder");
    std::fs::write(broken_root.join("stores.json"), "{ not a list").expect("file");
    let damaged = LibraryStores::lazy(broken_root, Arc::new(azul_storage::keyring::MemoryKeyring::new()));
    assert_eq!(damaged.stores().err(), Some(StoreError::Damaged));
    assert_eq!(damaged.active().err(), Some(StoreError::Damaged), "it is tried again, and told again");
}

// ---- what the library refuses before it asks anyone ----

#[test]
fn a_token_of_the_wrong_kind_is_refused_before_a_server_is_asked() {
    let dir = TempDir::new("secret-adapter-token");
    let stores = open_in(&dir, Arc::new(lib::MemoryKeyring::default()));
    let claims = URL_SAFE_NO_PAD.encode(r#"{"org_id":"example"}"#);
    let account = Zeroizing::new(format!("eyJhbGciOiJFZERTQSJ9.{claims}.c2ln"));
    assert_eq!(stores.connect("team", StoreKind::Libsql, "libsql://team-example.turso.io", Some(account)), Err(StoreError::AccountToken));
    assert_eq!(stores.connect("team", StoreKind::Libsql, "libsql://team-example.turso.io", None), Err(StoreError::TokenRejected));
    assert_eq!(stores.connect("team", StoreKind::Libsql, "libsql://team-example.turso.io", Some(Zeroizing::new("two words".to_string()))), Err(StoreError::TokenRejected));
    assert_eq!(stores.connect("team name", StoreKind::Libsql, "libsql://team-example.turso.io", Some(Zeroizing::new("token".to_string()))), Err(StoreError::BadName));
    assert_eq!(stores.connect("team", StoreKind::Libsql, "ftp://example.org", Some(Zeroizing::new("token".to_string()))), Err(StoreError::BadAddress));
    assert_eq!(stores.stores().map(|found| found.len()), Ok(1), "nothing was kept");
}

// ---- the local store through the seam ----

#[test]
fn the_local_store_saves_reads_edits_rotates_and_deletes_through_the_seam() {
    let dir = TempDir::new("secret-adapter-local");
    let stores = open_in(&dir, Arc::new(lib::MemoryKeyring::default()));
    assert_eq!(stores.keyring_status(), Ok(()));
    assert_eq!(stores.list(lib::LOCAL_STORE), Ok(Vec::new()));

    assert_eq!(stores.put(&org("NPM_TOKEN"), "first-value"), Ok(1));
    let production = key(lib::LOCAL_STORE, Scope::of(ScopeKind::Env, "production"), "NPM_TOKEN");
    assert_eq!(stores.put(&production, "other-value"), Ok(1), "the same name in another scope is another secret");
    assert_eq!(stores.put(&org("NPM_TOKEN"), "second-value"), Ok(2));
    let (version, value) = stores.get(&org("NPM_TOKEN")).expect("get");
    assert_eq!((version, value.as_str()), (2, "second-value"));

    let listed = stores.list(lib::LOCAL_STORE).expect("list");
    assert_eq!(listed.len(), 2);
    let newest = listed.iter().find(|s| s.scope == Scope::org()).expect("the organization's");
    assert_eq!((newest.name.as_str(), newest.version), ("NPM_TOKEN", 2));
    assert!(newest.created_at > 0);
    assert!(listed.iter().any(|s| s.scope == Scope::of(ScopeKind::Env, "production")));

    assert_eq!(stores.edit(&org("NPM_TOKEN"), 2, "edited-value"), Ok(3));
    assert_eq!(stores.edit(&org("NPM_TOKEN"), 2, "late-value"), Err(StoreError::Conflict { current: 3 }));
    assert_eq!(stores.get(&org("NPM_TOKEN")).map(|(_, v)| v.to_string()), Ok("edited-value".to_string()));

    assert_eq!(stores.rotate(&org("SIGNING_KEY")), Ok(1), "a secret that is not there is made");
    let made = stores.get(&org("SIGNING_KEY")).expect("get").1;
    assert_eq!(made.len(), 40);
    assert!(made.chars().all(|c| c.is_ascii_alphanumeric()));
    assert_eq!(stores.rotate(&org("SIGNING_KEY")), Ok(2));

    assert_eq!(stores.delete_secret(&org("NPM_TOKEN")), Ok(3), "every version goes");
    assert_eq!(stores.get(&org("NPM_TOKEN")), Err(StoreError::NotFound));
    assert_eq!(stores.delete_secret(&org("NPM_TOKEN")), Err(StoreError::NotFound));
    assert_eq!(stores.get(&production).map(|(version, _)| version), Ok(1), "the other scope stays");
}

#[test]
fn a_name_the_library_does_not_allow_and_a_name_that_differs_in_case_are_refused() {
    let dir = TempDir::new("secret-adapter-names");
    let stores = open_in(&dir, Arc::new(lib::MemoryKeyring::default()));
    assert_eq!(stores.put(&org("Pages deploy key"), "value"), Err(StoreError::BadName));
    assert_eq!(stores.put(&key(lib::LOCAL_STORE, Scope::of(ScopeKind::Repo, "a b"), "NPM_TOKEN"), "value"), Err(StoreError::BadName));
    assert_eq!(stores.put(&org("NPM_TOKEN"), "value"), Ok(1));
    assert_eq!(stores.put(&org("Npm_Token"), "value"), Err(StoreError::Exists));
    assert_eq!(stores.put(&key("nowhere", Scope::org(), "NPM_TOKEN"), "value"), Err(StoreError::NotFound));
}

#[test]
fn the_stores_are_connected_switched_and_forgotten_through_the_seam() {
    let dir = TempDir::new("secret-adapter-stores");
    let keyring = Arc::new(lib::MemoryKeyring::default());
    let stores = open_in(&dir, keyring);
    let second = dir.path().join("second.db").display().to_string();
    assert_eq!(stores.connect("second", StoreKind::Azlin, &second, None), Ok(Access::ReadWrite));
    assert_eq!(stores.active(), Ok(lib::LOCAL_STORE.to_string()), "connect does not switch");
    assert_eq!(stores.connect("second", StoreKind::Azlin, &second, None), Err(StoreError::Exists));
    assert_eq!(stores.check_store("second"), Ok(Access::ReadWrite));
    assert_eq!(stores.check_store("nowhere"), Err(StoreError::NotFound));

    assert_eq!(stores.switch("second"), Ok(()));
    assert_eq!(stores.active(), Ok("second".to_string()));
    assert_eq!(stores.delete_store("second"), Err(StoreError::ActiveStore));
    assert_eq!(stores.delete_store(lib::LOCAL_STORE), Err(StoreError::BuiltInStore));
    assert_eq!(stores.switch("nowhere"), Err(StoreError::NotFound));

    let kept = key("second", Scope::org(), "NPM_TOKEN");
    assert_eq!(stores.put(&kept, "value"), Ok(1));
    assert_eq!(stores.switch(lib::LOCAL_STORE), Ok(()));
    assert_eq!(stores.delete_store("second"), Ok(()));
    let names: Vec<String> = stores.stores().expect("stores").into_iter().map(|s| s.name).collect();
    assert_eq!(names, vec![lib::LOCAL_STORE.to_string()]);
    assert_eq!(stores.list("second"), Err(StoreError::NotFound));
    assert!(std::path::Path::new(&second).exists(), "the data of a forgotten store stays where it is");
}

#[test]
fn a_store_of_another_computer_names_the_missing_key_in_words() {
    let dir = TempDir::new("secret-adapter-key");
    let here = open_in(&dir, Arc::new(lib::MemoryKeyring::default()));
    assert_eq!(here.put(&org("NPM_TOKEN"), "value"), Ok(1));
    // another computer: the same database, a keyring without the key
    let there = open_in(&dir, Arc::new(lib::MemoryKeyring::default()));
    let missing = StoreError::MissingKey(lib::DEFAULT_KEY_ID.to_string());
    assert_eq!(there.get(&org("NPM_TOKEN")).err(), Some(missing.clone()));
    assert_eq!(there.put(&org("MORE"), "value").err(), Some(missing.clone()));
    assert_eq!(there.list(lib::LOCAL_STORE).map(|found| found.len()), Ok(1), "the names are listed without the key");
    let words = missing.words();
    assert_eq!(words.key, "azworkspace-store-err-missing-key");
    assert_eq!(words.get("item"), Some(lib::DEFAULT_KEY_ID));
}
