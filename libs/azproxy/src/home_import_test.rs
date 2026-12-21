use std::sync::Arc;

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};

use super::*;
use crate::unit::Mode;

fn record(name: &str, public: u8) -> ProxyRecord {
    ProxyRecord { name: name.to_string(), login: "root@203.0.113.7".to_string(), ssh_port: 22, key: "/home/me/.ssh/key".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![public; 32], version: "azproxy 0.2.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: Mode::System }
}

/// A home as the command line leaves it on a computer without a keyring: two proxies in the network `mesh`, both key files.
fn old_home(dir: &TempDir) -> Home {
    let home = Home::new(dir.path().join("old/home"));
    home.save_record(&record("vps1", 4)).unwrap();
    home.save_record(&record("vps2", 5)).unwrap();
    home.save_network(&Network { name: "mesh".to_string(), epoch: 0, members: vec!["vps1".to_string(), "vps2".to_string()] }).unwrap();
    home.owner_keys(true).unwrap();
    home.control_keys(true).unwrap();
    let mut seen = Seen::default();
    seen.set("site wp.example.org", 7);
    fs::create_dir_all(home.dir().join("issued")).unwrap();
    seen.save_file(&home.issued_file("ab")).unwrap();
    fs::create_dir_all(home.dir().join("builds")).unwrap();
    fs::write(home.dir().join("builds/wp.example.org.txt"), "x").unwrap();
    fs::write(home.dir().join("builds/wp.example.org.sdt"), "large").unwrap();
    fs::write(home.known_hosts(), "203.0.113.7 ssh-ed25519 AAAA\n").unwrap();
    home
}

#[test]
fn a_home_comes_over_with_its_keys_and_stays_where_it_was() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let new = Home::new(dir.path().join("new"));
    let ring = Arc::new(MemoryKeyring::default());
    let keychain = Keychain::in_keyring(ring);
    // the folder above the home is what a person picks
    let done = import(&dir.path().join("old"), &new, &keychain).unwrap();
    assert_eq!((done.proxies.len(), done.networks.len(), done.key_files.len()), (2, 1, 2));
    assert_eq!(new.record("vps2").unwrap().bridge_public, vec![5; 32]);
    assert_eq!(new.network("mesh").unwrap().members, ["vps1", "vps2"]);
    assert_eq!(Seen::load_file(&new.issued_file("ab")).unwrap().get("site wp.example.org"), 7);
    assert!(new.dir().join("builds/wp.example.org.txt").is_file() && !new.dir().join("builds/wp.example.org.sdt").exists());
    assert!(fs::read_to_string(new.known_hosts()).unwrap().contains("203.0.113.7"));
    let held = new.clone().with_keychain(keychain.clone());
    assert_eq!(*held.owner_keys(false).unwrap().to_text(), *Home::new(old.dir()).owner_keys(false).unwrap().to_text());
    assert!(!new.owner_key_file().exists() && !new.control_key_file().exists(), "no key in a file of this home");
    assert!(old.owner_key_file().is_file() && old.control_key_file().is_file());
    // once more changes nothing; then the files go on request
    import(old.dir(), &new, &keychain).unwrap();
    delete_key_files(&done.key_files, &keychain).unwrap();
    assert!(!old.owner_key_file().exists() && !old.control_key_file().exists());
}

#[test]
fn the_higher_counter_of_both_homes_counts() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let new = Home::new(dir.path().join("new"));
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    let mut mine = Seen::default();
    mine.set("site wp.example.org", 9);
    mine.set("limits", 2);
    fs::create_dir_all(new.dir().join("issued")).unwrap();
    mine.save_file(&new.issued_file("ab")).unwrap();
    import(old.dir(), &new, &keychain).unwrap();
    let after = Seen::load_file(&new.issued_file("ab")).unwrap();
    assert_eq!((after.get("site wp.example.org"), after.get("limits")), (9, 2));
}

#[test]
fn another_proxy_of_the_name_or_another_owner_key_refuses_before_anything_is_written() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let new = Home::new(dir.path().join("new"));
    new.save_record(&record("vps2", 9)).unwrap();
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    assert_eq!(import(old.dir(), &new, &keychain).unwrap_err().code, "name-taken");
    assert!(new.record("vps1").is_err());

    let fresh = Home::new(dir.path().join("fresh"));
    let other = Home::new(dir.path().join("other")).with_keychain(keychain.clone());
    fs::create_dir_all(other.dir()).unwrap();
    other.owner_keys(true).unwrap();
    assert_eq!(import(old.dir(), &fresh, &keychain).unwrap_err().code, "owner-key-twice");
    assert!(fresh.record("vps1").is_err());
    assert_eq!(import(dir.path(), &fresh, &keychain).unwrap_err().code, "no-home");
}
