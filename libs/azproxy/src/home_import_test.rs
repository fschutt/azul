use std::sync::Arc;

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};

use super::*;
use crate::{scripted::ed25519_line, unit::Mode};

fn record(name: &str, public: u8) -> ProxyRecord {
    ProxyRecord { name: name.to_string(), login: "root@203.0.113.7".to_string(), ssh_port: 22, key: "/home/me/.ssh/key".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![public; 32], link: crate::fixtures::link(public), version: "azproxy 0.2.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: Mode::System }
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
    fs::write(home.known_hosts(), format!("{}\n", ed25519_line("203.0.113.7", 22, 1))).unwrap();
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
    assert_eq!(fs::read_to_string(new.known_hosts()).unwrap(), format!("{}\n", ed25519_line("203.0.113.7", 22, 1)));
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
    // another key is in the keyring: a keyring in memory takes no new key by itself, so it is made in a file and handed over
    let other = Home::new(dir.path().join("other"));
    fs::create_dir_all(other.dir()).unwrap();
    keychain.import_owner_key(&other.owner_keys(true).unwrap().to_text()).unwrap();
    assert_eq!(import(old.dir(), &fresh, &keychain).unwrap_err().code, "owner-key-twice");
    assert!(fresh.record("vps1").is_err());
    assert_eq!(import(dir.path(), &fresh, &keychain).unwrap_err().code, "no-home");
}

/// Finding 12 of the review of 22 December: the window said "Nothing was imported", and the owner key of the folder signed the next page.
#[test]
fn a_refused_import_leaves_the_keyring_as_it_was() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let new = Home::new(dir.path().join("new"));
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    // a computer that installed a server and packaged no page has a control key and no owner key
    let other = Home::new(dir.path().join("other"));
    fs::create_dir_all(other.dir()).unwrap();
    other.control_keys(true).unwrap();
    keychain.import_control_key(&fs::read_to_string(other.control_key_file()).unwrap()).unwrap();
    assert_eq!(import(old.dir(), &new, &keychain).unwrap_err().code, "control-key-twice");
    assert!(!keychain.has_owner_key(&new).unwrap() && new.names().is_empty());
}

/// Finding 12: a damaged file in the middle left half an import.
#[test]
fn a_damaged_file_refuses_the_import_before_anything_is_written() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    fs::write(old.issued_file("cd"), "no counters\n").unwrap();
    let new = Home::new(dir.path().join("new"));
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    import(old.dir(), &new, &keychain).unwrap_err();
    assert!(!keychain.has_owner_key(&new).unwrap() && !new.dir().exists());
}

/// Finding 12: a stale or prepared `known_hosts` added keys for hosts that had a confirmed one, and for every host.
#[test]
fn only_the_host_keys_of_the_servers_that_come_over_come_over() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let line = |name: &str, seed: u8| ed25519_line("h", 22, seed).replacen("h ", &format!("{name} "), 1);
    let theirs = [line("203.0.113.7,x", 9), line("*", 8), format!("@cert-authority {}", line("*", 7)), line("198.51.100.1", 6), line("203.0.113.7", 5)];
    fs::write(old.known_hosts(), theirs.join("\n") + "\n").unwrap();
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    let new = Home::new(dir.path().join("new"));
    import(old.dir(), &new, &keychain).unwrap();
    assert_eq!(fs::read_to_string(new.known_hosts()).unwrap(), format!("{}\n", ed25519_line("203.0.113.7", 22, 5)));
    // a server whose key was confirmed here keeps that one
    let mine = Home::new(dir.path().join("mine"));
    fs::create_dir_all(mine.dir()).unwrap();
    fs::write(mine.known_hosts(), format!("{}\n", ed25519_line("203.0.113.7", 22, 1))).unwrap();
    import(old.dir(), &mine, &keychain).unwrap();
    assert_eq!(fs::read_to_string(mine.known_hosts()).unwrap(), format!("{}\n", ed25519_line("203.0.113.7", 22, 1)));
}

/// Finding 12: a key file that was a link was "deleted", and the key stayed where it was. One that others can read was taken.
#[cfg(unix)]
#[test]
fn a_key_file_is_a_file_of_its_own_that_nobody_else_reads() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    let real = dir.path().join("elsewhere.key");
    fs::rename(old.owner_key_file(), &real).unwrap();
    symlink(&real, old.owner_key_file()).unwrap();
    let new = Home::new(dir.path().join("new"));
    assert_eq!(import(old.dir(), &new, &keychain).unwrap_err().code, "key-file-link");
    assert_eq!(delete_key_files(&[old.owner_key_file()], &keychain).unwrap_err().code, "key-file-link");
    fs::remove_file(old.owner_key_file()).unwrap();
    fs::rename(&real, old.owner_key_file()).unwrap();
    fs::set_permissions(old.owner_key_file(), fs::Permissions::from_mode(0o644)).unwrap();
    import(old.dir(), &new, &keychain).unwrap_err();
    assert!(!keychain.has_owner_key(&new).unwrap());
    // and a key that the keyring does not hold is not deleted
    fs::set_permissions(old.owner_key_file(), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(delete_key_files(&[old.owner_key_file()], &keychain).unwrap_err().code, "key-not-kept");
    assert!(old.owner_key_file().is_file());
}

/// The signed lists come over with the public key that they are read with. RED when the list comes without the key: it counts as damaged then, and nobody knows
/// who is in the network. RED too when the list of another owner takes the place of what is here.
#[test]
fn the_list_of_a_network_comes_over_with_the_key_of_its_owner_and_never_beside_another_one() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let member = |name: &str, byte: u8| crate::serverlist::Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), link: crate::fixtures::link(byte), addresses: vec!["203.0.113.7".parse().unwrap()], place: None, port: None };
    let list = crate::serverlist::ServerList { network: "mesh".to_string(), origin: crate::fixtures::ORIGIN, serial: 3, issued: 1_800_000_000, members: vec![member("vps1", 4), member("vps2", 5)] };
    crate::fixtures::keep_list(&old, &list, &old.control_keys(false).unwrap().keys);
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    let new = Home::new(dir.path().join("new"));
    import(old.dir(), &new, &keychain).unwrap();
    assert_eq!(saved(&new, "mesh").unwrap(), Saved::List(list.clone()));
    // What this computer said to the network comes too, and nothing that is here already is replaced.
    let (theirs, mine) = (old.notes_of(&list.origin), new.notes_of(&list.origin));
    for (file, text) in [(theirs.pause_file("a.test"), "old"), (theirs.pause_file("b.test"), "paused"), (theirs.site_file("a.test"), "gone"), (theirs.dns_file(), "name"), (theirs.came_file(), "vps1 a.test\n")] {
        theirs.write(&file, text.as_bytes()).unwrap();
    }
    mine.write(&mine.pause_file("a.test"), b"new").unwrap();
    import(old.dir(), &new, &keychain).unwrap();
    let there = [mine.pause_file("a.test"), mine.pause_file("b.test"), mine.site_file("a.test"), mine.dns_file(), mine.came_file()].map(|file| fs::read_to_string(file).unwrap());
    assert_eq!(there, ["new", "paused", "gone", "name", "vps1 a.test\n"]);
    // The network was founded again on the old computer: a higher number of another network makes no newer list.
    let again = crate::serverlist::ServerList { origin: [9; 16], serial: 9, ..list.clone() };
    crate::fixtures::keep_list(&old, &again, &old.control_keys(false).unwrap().keys);
    import(old.dir(), &new, &keychain).unwrap();
    assert_eq!(saved(&new, "mesh").unwrap(), Saved::List(list));

    // This computer reads its lists with the key of another owner.
    let mine = Home::new(dir.path().join("mine"));
    let stranger = Home::new(dir.path().join("stranger")).control_keys(true).unwrap().keys;
    let blog = crate::serverlist::ServerList { network: "blog".to_string(), origin: crate::fixtures::ORIGIN, serial: 1, issued: 1_800_000_000, members: vec![member("far", 6)] };
    crate::fixtures::keep_list(&mine, &blog, &stranger);
    import(old.dir(), &mine, &Keychain::in_keyring(Arc::new(MemoryKeyring::default()))).unwrap();
    assert_eq!((saved(&mine, "mesh").unwrap(), saved(&mine, "blog").unwrap()), (Saved::Nothing, Saved::List(blog)));
}

/// The old computer took `vps2` out of the network, and this one has the key of its ACME account. RED when the list comes over and nobody ends the account that
/// `vps2` knows.
#[test]
fn a_list_that_comes_over_says_who_was_taken_out_there() {
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let owner = old.control_keys(false).unwrap().keys;
    let member = |name: &str, byte: u8| crate::serverlist::Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), link: crate::fixtures::link(byte), addresses: vec!["203.0.113.7".parse().unwrap()], place: None, port: None };
    let list = crate::serverlist::ServerList { members: vec![member("vps1", 4), member("vps2", 5)], ..crate::fixtures::no_servers("mesh") };
    crate::fixtures::keep_list(&old, &list, &owner);
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    let new = Home::new(dir.path().join("new"));
    import(old.dir(), &new, &keychain).unwrap();
    assert_eq!(crate::acme_change::leaving(&new).unwrap().len(), 0);
    let _account = crate::acme::account_key(&new, &list.id(), crate::acme::LETS_ENCRYPT, &mut azul_crypto::rng::OsRng, false).unwrap();
    crate::fixtures::keep_list(&old, &crate::serverlist::ServerList { serial: 2, members: vec![member("vps1", 4)], ..list.clone() }, &owner);
    import(old.dir(), &new, &keychain).unwrap();
    let noted = crate::acme_change::leaving_of(&new, &list.id()).unwrap().unwrap();
    assert_eq!((noted.network.as_deref(), noted.servers), (Some("mesh"), vec![crate::acme_change::Gone { name: "vps2".to_string(), link: Some(crate::fixtures::link(5)) }]));
}

/// Finding 1 of the second review: the servers were added first and found by themselves, so each had a name of its own; the folder came
/// second, and its networks know the proxies by other names.
#[test]
fn a_proxy_that_was_found_before_the_folder_came_gets_the_name_of_the_folder() {
    const DRIVE: &str = "folder laptop /srv/pages";
    let dir = TempDir::new("azproxy-import");
    let old = old_home(&dir);
    let new = Home::new(dir.path().join("new"));
    let mut found = record("203-0-113-7", 4);
    (found.login, found.key, found.drive) = ("admin@203.0.113.7".to_string(), "store:web".into(), Some(DRIVE.to_string()));
    new.save_record(&found).unwrap();
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    let done = import(old.dir(), &new, &keychain).unwrap();
    assert_eq!(new.names(), ["vps1", "vps2"]);
    let vps1 = new.record("vps1").unwrap();
    assert_eq!((vps1.login.as_str(), vps1.key.to_str(), vps1.drive.as_deref()), ("admin@203.0.113.7", Some("store:web"), Some(DRIVE)), "the way in that works here stays");
    assert_eq!(done.proxies[0].login, "admin@203.0.113.7");
    // once more, with the names of the folder: nothing is lost of what this computer knows
    import(old.dir(), &new, &keychain).unwrap();
    assert_eq!(new.record("vps1").unwrap().drive.as_deref(), Some(DRIVE));
    // one that is in a network here under its other name is a question for a person
    let mine = Home::new(dir.path().join("mine"));
    mine.save_record(&found).unwrap();
    mine.save_network(&Network { name: "web".to_string(), epoch: 0, members: vec!["203-0-113-7".to_string()] }).unwrap();
    assert_eq!(import(old.dir(), &mine, &Keychain::in_keyring(Arc::new(MemoryKeyring::default()))).unwrap_err().code, "name-taken");
    assert_eq!(mine.names(), ["203-0-113-7"]);
}

/// Both computers signed for the site. RED when the older word stays: the next command here would put a site back that the owner took away, or let one go on that he
/// paused.
#[test]
fn of_two_notes_about_a_site_the_later_one_counts() {
    let dir = TempDir::new("azproxy-import-later");
    let old = old_home(&dir);
    let list = crate::fixtures::no_servers("mesh");
    crate::fixtures::keep_list(&old, &list, &old.control_keys(false).unwrap().keys);
    let new = Home::new(dir.path().join("new"));
    let (theirs, mine) = (old.notes_of(&list.origin), new.notes_of(&list.origin));
    let word = |state: &str, issued: u64| format!("state {state}\nissued {issued}\n");
    for (host, there, here) in [("a.test", 9, 5), ("b.test", 5, 9), ("c.test", 7, 7)] {
        theirs.write(&theirs.site_file(host), word("gone", there).as_bytes()).unwrap();
        mine.write(&mine.site_file(host), word("here", here).as_bytes()).unwrap();
        theirs.write(&theirs.pause_file(host), word("paused", there).as_bytes()).unwrap();
        mine.write(&mine.pause_file(host), word("runs", here).as_bytes()).unwrap();
    }
    theirs.write(&theirs.site_file("d.test"), word("gone", 9).as_bytes()).unwrap();
    mine.write(&mine.site_file("d.test"), b"torn").unwrap();
    import(old.dir(), &new, &Keychain::in_keyring(Arc::new(MemoryKeyring::default()))).unwrap();
    let site = |host: &str| fs::read_to_string(mine.site_file(host)).unwrap();
    let pause = |host: &str| fs::read_to_string(mine.pause_file(host)).unwrap();
    assert_eq!([site("a.test"), site("b.test"), site("c.test"), site("d.test")], [word("gone", 9), word("here", 9), word("here", 7), "torn".to_string()]);
    assert_eq!([pause("a.test"), pause("b.test")], [word("paused", 9), word("runs", 9)]);
}

/// RED when a key that was ended on the other computer is signed again by this one.
#[test]
fn the_ended_deploy_keys_of_both_computers_are_joined() {
    let dir = TempDir::new("azproxy-import-ended");
    let old = old_home(&dir);
    let key = |byte: u8, name: &str| Ended { id: [byte; 32], site: "a.test".to_string(), name: name.to_string() };
    let new = Home::new(dir.path().join("new"));
    remember_ended(&old, &[key(1, "GitHub"), key(2, "old job")]).unwrap();
    remember_ended(&new, &[key(3, "Forgejo"), key(1, "")]).unwrap();
    let keychain = Keychain::in_keyring(Arc::new(MemoryKeyring::default()));
    import(old.dir(), &new, &keychain).unwrap();
    assert_eq!(ended(&new).unwrap(), [key(3, "Forgejo"), key(1, "GitHub"), key(2, "old job")]);
    fs::write(old.dir().join("deploy-keys-ended"), "torn").unwrap();
    assert_eq!(import(old.dir(), &new, &keychain).unwrap_err().code, "deploy-note");
}
