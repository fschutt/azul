//! The local store, through the system's sqlite3. `servers_test.rs` runs the same checks
//! against servers.

use std::sync::Arc;

use super::*;
use crate::{servers_test, test_folder, MemoryKeyring, LOCAL_STORE};

#[test]
fn the_local_store_does_everything() {
    let root = test_folder("local-all");
    let keyring = Arc::new(MemoryKeyring::default());
    let secrets = Secrets::open(&root, Box::new(keyring.clone())).expect("open");
    servers_test::everything(&secrets, LOCAL_STORE);
    // the root key is in the keyring and no value is in a file
    assert_eq!(keyring.ids(), [crate::DEFAULT_KEY_ID]);
    let database = std::fs::read(root.join("secrets.sqlite.db")).expect("the database");
    assert!(!database.windows(10).any(|w| w == b"org-value-"));
    servers_test::a_write_that_comes_between_wins(&root, keyring, LOCAL_STORE);
}

#[test]
fn without_the_key_the_values_stay_closed() {
    let root = test_folder("local-key");
    let secrets = Secrets::open(&root, Box::new(MemoryKeyring::default())).expect("open");
    assert_eq!(secrets.put(LOCAL_STORE, &Scope::Org, "TOKEN", "v"), Ok(1));
    // another machine: the same database, an empty keyring
    let other = Secrets::open(&root, Box::new(MemoryKeyring::default())).expect("open");
    let missing = SecretsError::MissingKey(crate::DEFAULT_KEY_ID.to_string());
    assert_eq!(
        other.get(LOCAL_STORE, &Scope::Org, "TOKEN").err(),
        Some(missing.clone())
    );
    // and it does not start a second key beside the first
    assert_eq!(other.put(LOCAL_STORE, &Scope::Org, "MORE", "v").err(), Some(missing));
}

#[test]
fn the_caps() {
    let root = test_folder("local-caps");
    let mut secrets = Secrets::open(&root, Box::new(MemoryKeyring::default())).expect("open");
    secrets.caps.value_bytes = 8;
    secrets.caps.secrets = 1;
    let org = Scope::Org;
    assert_eq!(
        secrets.put(LOCAL_STORE, &org, "A", "123456789"),
        Err(SecretsError::TooLarge { max: 8 })
    );
    assert_eq!(secrets.put(LOCAL_STORE, &org, "A", "1"), Ok(1));
    assert_eq!(secrets.put(LOCAL_STORE, &org, "A", "2"), Ok(2));
    assert_eq!(
        secrets.put(LOCAL_STORE, &org, "B", "1"),
        Err(SecretsError::TooMany { max: 1 })
    );
    let many: Vec<String> = (0..=SECRETS_PER_JOB).map(|n| format!("A{n}")).collect();
    assert_eq!(
        secrets.for_job(LOCAL_STORE, &many, &JobScope::default()).err(),
        Some(SecretsError::TooMany { max: SECRETS_PER_JOB })
    );
}
