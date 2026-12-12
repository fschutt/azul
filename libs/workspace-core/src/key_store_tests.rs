//! The key store seam and its stand-in: keys by name, a missing key is words, and nothing but the
//! names ever shows.

use crate::{
    key_store::{load, store_name, KeyStore, MemoryKeyStore},
    stalwart_plan::Secret,
};

#[test]
fn a_key_is_kept_read_back_replaced_and_forgotten() {
    let store = MemoryKeyStore::new();
    assert_eq!(store.get("a").unwrap().map(|s| s.expose().to_string()), None);
    store.put("a", &Secret::new("one")).unwrap();
    assert_eq!(load(&store, "a").unwrap().expose(), "one");
    store.put("a", &Secret::new("two")).unwrap();
    assert_eq!(load(&store, "a").unwrap().expose(), "two", "a key under the same name is replaced");
    store.remove("a").unwrap();
    store.remove("a").unwrap();
    assert!(store.get("a").unwrap().is_none());
}

#[test]
fn a_key_that_is_not_there_is_words_with_its_name() {
    let store = MemoryKeyStore::new();
    let error = load(&store, "azlin-workspace-ssh-x-1").unwrap_err();
    assert_eq!(error.key, "azworkspace-key-store-missing");
    assert_eq!(error.args, vec![("name".to_string(), "azlin-workspace-ssh-x-1".to_string())]);
}

#[test]
fn the_store_shows_its_names_and_never_a_key() {
    let store = MemoryKeyStore::new();
    store.put("b", &Secret::new("hunter2-secret-text")).unwrap();
    store.put("a", &Secret::new("another-secret-text")).unwrap();
    assert_eq!(store.names(), vec!["a".to_string(), "b".to_string()]);
    let shown = format!("{store:?}");
    assert!(shown.contains('a') && !shown.contains("secret-text"), "{shown}");
}

#[test]
fn the_name_of_a_key_holds_its_label_and_the_id_of_its_public_half() {
    assert_eq!(store_name("mail", "0123abcd"), "azlin-workspace-ssh-mail-0123abcd");
}
