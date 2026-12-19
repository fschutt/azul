//! The owner key of azproxy in the keychain of the app: moved in from the key file once, read from the keychain after.

use azproxy::home::Home;
use azul_storage::{
    keyring::{CountingKeyring, KeyringStore},
    testing::TempDir,
};

use super::{owner_key, OWNER_KEY_ENTRY};

#[test]
fn the_key_file_moves_into_the_keychain_and_is_removed() {
    let dir = TempDir::new("owner-key-move");
    Home::new(dir.path()).owner_keys(true).expect("azproxy makes its key file");
    let file = Home::new(dir.path()).owner_key_file();
    let on_disk = std::fs::read_to_string(&file).expect("the key file");
    let keyring = CountingKeyring::new();

    let text = owner_key(&keyring, Some(dir.path())).expect("the key");

    assert_eq!(text.as_str(), on_disk);
    assert_eq!(keyring.get(OWNER_KEY_ENTRY).unwrap().as_deref(), Some(on_disk.as_str()));
    assert!(!file.exists(), "the file is gone");
    assert_eq!(keyring.names(), vec![OWNER_KEY_ENTRY.to_string()]);
}

#[test]
fn with_the_entry_there_the_file_is_not_read() {
    let dir = TempDir::new("owner-key-kept");
    let file = Home::new(dir.path()).owner_key_file();
    // Not a key: reading it would fail, so the answer shows that it was not read.
    std::fs::write(&file, "not a key").unwrap();
    let keyring = CountingKeyring::new();
    keyring.set(OWNER_KEY_ENTRY, "the kept key").unwrap();

    let text = owner_key(&keyring, Some(dir.path())).expect("the key");

    assert_eq!(text.as_str(), "the kept key");
    assert!(file.exists(), "the file is left alone");
    assert_eq!(keyring.counts(), (1, 1, 0), "one read, and only the write of this test");
}

#[test]
fn with_neither_a_new_key_is_made_and_kept() {
    let dir = TempDir::new("owner-key-new");
    let keyring = CountingKeyring::new();

    let text = owner_key(&keyring, Some(dir.path())).expect("the key");

    assert_eq!(keyring.get(OWNER_KEY_ENTRY).unwrap().as_deref(), Some(text.as_str()));
    assert!(!Home::new(dir.path()).owner_key_file().exists(), "no file is made");
    let again = owner_key(&keyring, Some(dir.path())).expect("the key");
    assert_eq!(again.as_str(), text.as_str(), "the same key the next time");
}

#[test]
fn a_damaged_key_file_stays_and_nothing_is_kept() {
    let dir = TempDir::new("owner-key-damaged");
    let file = Home::new(dir.path()).owner_key_file();
    std::fs::write(&file, "not a key").unwrap();
    let keyring = CountingKeyring::new();

    assert!(owner_key(&keyring, Some(dir.path())).is_err());
    assert!(file.exists());
    assert_eq!(keyring.counts(), (1, 0, 0));
}

#[test]
fn the_site_list_of_azproxy_says_which_hosts_are_served() {
    let json = br#"{"proxies": [], "sites": [{"host": "shop.example.com", "agree": true, "summary": ""}], "next": "", "network": "main"}"#;
    assert_eq!(super::lists_host(json, "shop.example.com"), Ok(true));
    assert_eq!(super::lists_host(json, "blog.example.com"), Ok(false));
    assert!(super::lists_host(b"{}", "shop.example.com").is_err());
    assert!(super::lists_host(b"not json", "shop.example.com").is_err());
}
