//! The local store, through the transport of the library (SQLite in the program).
//! `servers_test.rs` runs the same checks against servers.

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

/// The list shows it, so a person can take it away, and the value that the jobs get does not go with it.
#[test]
fn a_value_that_an_older_version_saved_in_other_letters_can_be_deleted() {
    let root = test_folder("older-letters");
    let secrets = Secrets::open(&root, Box::new(MemoryKeyring::default())).expect("open");
    let (typed, known) = (Scope::Repo("Acme/Widgets".to_string()), Scope::Repo("acme/widgets".to_string()));
    let old = |name: &str| assert_eq!(secrets.backend(LOCAL_STORE).expect("the store").write(&typed, name, 0, "old"), Ok(Some(1)));
    let listed = || secrets.list(LOCAL_STORE).expect("list").into_iter().map(|info| (info.name, info.scope)).collect::<Vec<_>>();
    assert_eq!(secrets.put(LOCAL_STORE, &Scope::Org, "KEPT", "v"), Ok(1));
    old("TOKEN");
    assert_eq!(listed(), [("KEPT".to_string(), Scope::Org), ("TOKEN".to_string(), typed.clone())]);
    assert_eq!(secrets.delete_secret(LOCAL_STORE, &typed, "TOKEN"), Ok(1));
    old("SECOND");
    assert_eq!((secrets.put(LOCAL_STORE, &known, "SECOND", "new"), secrets.put(LOCAL_STORE, &known, "SECOND", "newer")), (Ok(1), Ok(2)));
    // what the question before the deletion shows
    let versions = || secrets.versions(LOCAL_STORE, &typed, "SECOND").map(|there| (there.scope, there.all.len()));
    assert_eq!(versions(), Ok((typed.clone(), 1)));
    assert_eq!(secrets.delete_secret(LOCAL_STORE, &typed, "SECOND"), Ok(1));
    // a second yes to the same question, from a list that is older: the value that the jobs get stays
    assert_eq!(secrets.delete_secret(LOCAL_STORE, &typed, "SECOND").err(), Some(SecretsError::NotFound));
    assert_eq!(listed(), [("KEPT".to_string(), Scope::Org), ("SECOND".to_string(), known.clone())]);
    assert_eq!(versions(), Ok((known.clone(), 2)));
    assert_eq!(secrets.delete_secret(LOCAL_STORE, &known, "SECOND"), Ok(2));
    assert_eq!(listed(), [("KEPT".to_string(), Scope::Org)]);
    assert_eq!(versions(), Ok((known, 0)));
}

#[test]
fn a_change_of_a_value_in_old_letters_does_not_go_to_the_one_that_the_jobs_get() {
    let root = test_folder("older-letters-change");
    let secrets = Secrets::open(&root, Box::new(MemoryKeyring::default())).expect("open");
    let (typed, known) = (Scope::Repo("Acme/Widgets".to_string()), Scope::Repo("acme/widgets".to_string()));
    let value = |scope: &Scope| secrets.get(LOCAL_STORE, scope, "TOKEN").map(|(version, value)| (version, value.to_string()));
    assert_eq!(secrets.put(LOCAL_STORE, &typed, "TOKEN", "of the jobs"), Ok(1));
    // without an old value these letters mean the one of today
    assert_eq!((value(&typed), secrets.edit(LOCAL_STORE, &typed, "TOKEN", 1, "of the jobs 2")), (Ok((1, "of the jobs".to_string())), Ok(2)));
    assert_eq!(secrets.backend(LOCAL_STORE).expect("the store").write(&typed, "TOKEN", 0, "old"), Ok(Some(1)));
    assert_eq!((value(&typed), value(&known)), (Ok((1, "old".to_string())), Ok((2, "of the jobs 2".to_string()))));
    for version in [1, 2] {
        assert_eq!(secrets.edit(LOCAL_STORE, &typed, "TOKEN", version, "new"), Err(SecretsError::OldLetters));
    }
    assert_eq!(secrets.exchange(LOCAL_STORE, &typed, "TOKEN", "new").err(), Some(SecretsError::OldLetters));
    assert_eq!(secrets.rotate(LOCAL_STORE, &typed, "TOKEN"), Err(SecretsError::OldLetters));
    assert_eq!((value(&typed), value(&known)), (Ok((1, "old".to_string())), Ok((2, "of the jobs 2".to_string()))));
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

#[test]
fn a_store_file_that_the_system_sqlite3_wrote_opens_lists_and_takes_a_new_version() {
    let root = test_folder("local-old");
    std::fs::create_dir_all(&root).unwrap();
    // three rows of the table as the program `sqlite3` made it: two numbers and a date as `created_at`
    std::fs::write(crate::stores::local_file(&root), include_bytes!("../testing/old_store.sqlite.db")).unwrap();
    let keyring = Arc::new(MemoryKeyring::default());
    let secrets = Secrets::open(&root, Box::new(keyring.clone())).expect("open");

    let mut list = secrets.list(LOCAL_STORE).expect("list");
    list.sort_by(|a, b| a.name.cmp(&b.name));
    let rows: Vec<(String, Scope, u64, u64)> = list.into_iter().map(|i| (i.name, i.scope, i.version, i.created_at)).collect();
    assert_eq!(
        rows,
        [
            ("DEPLOY".to_string(), Scope::Repo("acme/widgets".to_string()), 1, 1_700_000_000),
            ("OLD_TOKEN".to_string(), Scope::Org, 2, 1_700_000_100),
        ]
    );
    let versions = secrets.versions(LOCAL_STORE, &Scope::Org, "OLD_TOKEN").expect("versions").all;
    assert_eq!(versions.iter().map(|v| v.version).collect::<Vec<_>>(), [2, 1]);
    // the rows hold sealed bytes of another key: the keyring of this test has none
    assert_eq!(
        secrets.get(LOCAL_STORE, &Scope::Org, "OLD_TOKEN").err(),
        Some(SecretsError::MissingKey(crate::DEFAULT_KEY_ID.to_string()))
    );

    // with a root key the next write is version 3 of the same table
    keyring.put(crate::DEFAULT_KEY_ID, "11".repeat(32).as_bytes()).expect("key");
    assert_eq!(secrets.put(LOCAL_STORE, &Scope::Org, "OLD_TOKEN", "the new value"), Ok(3));
    let (version, value) = secrets.get(LOCAL_STORE, &Scope::Org, "OLD_TOKEN").expect("get");
    assert_eq!((version, value.as_str()), (3, "the new value"));
    assert_eq!(secrets.versions(LOCAL_STORE, &Scope::Org, "OLD_TOKEN").expect("versions").all.len(), 3);
}

/// The test that runs in a process of its own with an empty PATH.
const EMPTY_PATH_CHILD: &str = "AZLIN_SECRETS_EMPTY_PATH_CHILD";

#[test]
fn the_local_store_and_a_server_are_reached_with_an_empty_path() {
    if std::env::var_os(EMPTY_PATH_CHILD).is_some() {
        let root = test_folder("local-empty-path");
        let keyring = Arc::new(MemoryKeyring::default());
        let secrets = Secrets::open(&root, Box::new(keyring)).expect("open");
        assert_eq!(secrets.put(LOCAL_STORE, &Scope::Org, "NO_PROGRAM", "value"), Ok(1));
        let (version, value) = secrets.get(LOCAL_STORE, &Scope::Org, "NO_PROGRAM").expect("get");
        assert_eq!((version, value.as_str()), (1, "value"));
        assert_eq!(secrets.list(LOCAL_STORE).expect("list").len(), 1);
        crate::builtin::tests::a_loopback_server_is_reached();
        println!("EMPTY-PATH-DONE");
        return;
    }
    // the same test in a copy of this program whose PATH is empty: a program that the library would start fails the test
    let me = std::env::current_exe().expect("this program");
    let out = std::process::Command::new(me)
        .args(["--exact", "secrets::tests::the_local_store_and_a_server_are_reached_with_an_empty_path", "--nocapture", "--test-threads", "1"])
        .env("PATH", "")
        .env(EMPTY_PATH_CHILD, "1")
        .output()
        .expect("the copy of the program starts");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("EMPTY-PATH-DONE"), "{said}{}", String::from_utf8_lossy(&out.stderr));
}
