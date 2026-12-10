use super::*;
use crate::test_folder;

#[test]
fn without_a_file_there_is_the_local_store_only() {
    let root = test_folder("stores-default");
    let list = StoreList::load(&root).expect("a list");
    assert_eq!(list.active, LOCAL_STORE);
    assert_eq!(list.stores.len(), 1);
    assert_eq!(list.stores[0].address, local_file(&root).display().to_string());
    assert!(!list.saved);
    assert!(!root.exists());
}

#[test]
fn a_saved_list_reads_back_and_a_damaged_one_is_an_error() {
    let root = test_folder("stores-saved");
    let mut list = StoreList::load(&root).expect("a list");
    let team = StoreEntry::new(
        "team",
        StoreKind::Libsql,
        "libsql://db.example.com",
        DEFAULT_KEY_ID,
        &Caps::default(),
    )
    .expect("an entry");
    list.stores.push(team);
    list.active = "team".to_string();
    list.save().expect("saved");
    let read = StoreList::load(&root).expect("a list");
    assert_eq!(read.stores, list.stores);
    assert_eq!(read.active, "team");
    assert_eq!(read.find("team").expect("team").address, "https://db.example.com");
    fs::write(root.join("stores.json"), "{").expect("written");
    assert_eq!(StoreList::load(&root).err(), Some(SecretsError::Damaged));
}

#[test]
fn addresses() {
    for good in [
        "https://x.turso.io",
        "libsql://x.turso.io/",
        "http://127.0.0.1:8200",
        "http://localhost:8080",
        "http://[::1]:8200",
    ] {
        assert!(clean_url(good).is_ok(), "{good}");
    }
    for bad in [
        "http://example.com",
        "http://127.0.0.1.example.com",
        "https://user:pass@example.com",
        "https://example.com?authToken=x",
        "ftp://example.com",
        "example.com",
        "https://",
        "https://a b",
    ] {
        assert_eq!(clean_url(bad), Err(SecretsError::BadAddress), "{bad}");
    }
}
