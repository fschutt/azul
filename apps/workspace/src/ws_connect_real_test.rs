//! The owner key of azproxy for "Connect": azproxy's own keyring entry, a key file of its first version moved in by azproxy
//! itself, and no key made by the app.

use std::{path::PathBuf, sync::Arc};

use azproxy::{
    home::Home,
    keychain::{Keychain, OWNER_ITEM},
};
use azul_storage::{
    key_file::CONFIRM_AFTER,
    keyring::{CountingKeyring, KeyringError, KeyringStore, Protection},
    testing::TempDir,
};
use azworkspace_core::{
    connect::{CertKind, ConnectBackend, Points, Serve, Shown, CERTIFICATE_LATER, CERTIFICATE_NAMES, NO_OWNER_KEY},
    stalwart_plan::Secret,
    words::Words,
};

use super::{lists_host, ordered, reason_of, said_of, AzproxyConnect, Ran, Zeroizing, HTTPS_PORT};

fn home_of(dir: &TempDir) -> PathBuf {
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    home
}

fn connect(home: &PathBuf, keyring: &Arc<CountingKeyring>) -> AzproxyConnect {
    let store: Arc<dyn KeyringStore> = keyring.clone();
    AzproxyConnect { home: Some(home.clone()), ssh_dir: None, exe_dir: None, keyring: Some(store), ssh: None, https_port: HTTPS_PORT }
}

fn failed(why: String) -> Words {
    Words::new("azworkspace-connect-register-failed").arg("why", why)
}

#[test]
fn with_no_key_anywhere_the_flow_stops_and_nothing_is_made() {
    let dir = TempDir::new("connect-no-owner-key");
    let home = home_of(&dir);
    let keyring = Arc::new(CountingKeyring::new());
    let words = connect(&home, &keyring).register(&Serve::Network("main".to_string()), "shop.example.com", &Points::Folder("site".to_string())).unwrap_err();
    assert_eq!(words.key, NO_OWNER_KEY);
    assert!(keyring.names().is_empty(), "no key in the keyring");
    assert_eq!(keyring.counts().1, 0, "nothing was written");
    assert!(!Home::new(home.clone()).owner_key_file().exists(), "no key file");
}

/// A keyring that keeps its entries for the next run, as the one of a system does.
struct OfTheSystem(Arc<CountingKeyring>);

impl KeyringStore for OfTheSystem {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.0.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.0.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.0.delete(key)
    }

    fn protection(&self) -> Protection {
        Protection::Os
    }
}

/// The first command puts the key into the entry and leaves the file; a command a minute or more later finds the entry and removes the file.
#[test]
fn a_key_file_of_the_first_version_counts_and_azproxy_moves_it_into_the_keyring() {
    let dir = TempDir::new("connect-owner-key-file");
    let home = home_of(&dir);
    let made = Home::new(home.clone()).owner_keys(true).expect("azproxy of the first version made its key file");
    let file = Home::new(home.clone()).owner_key_file();
    let keyring = Arc::new(CountingKeyring::new());
    let keychain = connect(&home, &keyring).keychain_with_key(&failed).expect("there is a key");
    assert!(file.is_file(), "asking moves nothing");
    // the command reads the key the way the command line does
    let held = Home::new(home.clone()).with_keychain(keychain).owner_keys(false).expect("the key");
    assert_eq!(held.publisher(), made.publisher(), "the same key, not a new one");
    assert_eq!(keyring.names(), [OWNER_ITEM]);
    assert!(file.is_file(), "the file stays with the first command");

    let mut note = file.clone().into_os_string();
    note.push(".ref");
    let before = std::time::SystemTime::now() - 2 * CONFIRM_AFTER;
    std::fs::File::options().write(true).open(note).unwrap().set_modified(before).unwrap();
    let later = Keychain::in_keyring(Arc::new(OfTheSystem(keyring.clone())));
    let held = Home::new(home.clone()).with_keychain(later).owner_keys(false).expect("the key");
    assert_eq!(held.publisher(), made.publisher(), "still the same key");
    assert!(!file.exists(), "the file is gone");
    assert_eq!(keyring.names(), [OWNER_ITEM]);
}

#[test]
fn with_the_entry_there_the_file_is_not_read() {
    let dir = TempDir::new("connect-owner-key-entry");
    let home = home_of(&dir);
    let file = Home::new(home.clone()).owner_key_file();
    // not a key: reading it would fail
    std::fs::write(&file, "not a key").unwrap();
    let keyring = Arc::new(CountingKeyring::new());
    keyring.set(OWNER_ITEM, "the kept key").unwrap();
    assert!(connect(&home, &keyring).keychain_with_key(&failed).is_ok());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "not a key");
    assert_eq!(keyring.counts(), (1, 1, 0), "one read, and only the write of this test");
}

#[test]
fn an_imported_key_goes_into_the_keyring_of_azproxy() {
    let dir = TempDir::new("connect-owner-key-import");
    let home = home_of(&dir);
    // a key file made elsewhere, pasted as text
    let other = dir.path().join("elsewhere");
    std::fs::create_dir_all(&other).unwrap();
    let made = Home::new(other.clone()).owner_keys(true).expect("a key");
    let text = std::fs::read_to_string(Home::new(other).owner_key_file()).unwrap();
    let keyring = Arc::new(CountingKeyring::new());
    let real = connect(&home, &keyring);
    assert_eq!(real.import_owner_key(&Secret::new("not a key")).unwrap_err().key, "azworkspace-connect-owner-key-invalid");
    real.import_owner_key(&Secret::new(&text)).expect("imported");
    assert_eq!(keyring.names(), [OWNER_ITEM]);
    assert!(!Home::new(home.clone()).owner_key_file().exists(), "never a file");
    let held = Home::new(home).with_keychain(Keychain::in_keyring(keyring.clone())).owner_keys(false).expect("the key");
    assert_eq!(held.publisher(), made.publisher());
}

#[test]
fn without_a_keyring_nothing_runs() {
    let real = AzproxyConnect { home: None, ssh_dir: None, exe_dir: None, keyring: None, ssh: None, https_port: HTTPS_PORT };
    let words = real.register(&Serve::Network("main".to_string()), "shop.example.com", &Points::Folder("site".to_string())).unwrap_err();
    assert_eq!(words.key, "azworkspace-connect-no-keychain");
}

#[test]
fn the_site_list_of_azproxy_says_which_hosts_are_served() {
    let json = br#"{"proxies": [], "sites": [{"host": "shop.example.com", "agree": true, "summary": ""}], "next": "", "network": "main"}"#;
    assert_eq!(lists_host(json, "shop.example.com"), Ok(true));
    assert_eq!(lists_host(json, "blog.example.com"), Ok(false));
    assert!(lists_host(b"{}", "shop.example.com").is_err());
    assert!(lists_host(b"not json", "shop.example.com").is_err());
}

#[test]
fn what_a_server_says_of_a_certificate_is_read_from_its_own_row() {
    let list = br#"{"proxies":[
        {"name":"vps1","reachable":true,"sites":[{"host":"wp.example.org","certificate":{"state":"serving","days_left":26,"ended":false,"renewal":null,"failing":false}}]},
        {"name":"vps2","reachable":true,"sites":[{"host":"wp.example.org","certificate":{"state":"self-signed","days_left":396,"ended":false,"renewal":"asks again in 1 h","failing":true}}]},
        {"name":"vps3","reachable":false,"sites":[]}],"sites":[]}"#;
    assert_eq!(said_of(list, "vps1", "wp.example.org"), Some(("serving".to_string(), false)), "nobody renews a file of a person");
    assert_eq!(said_of(list, "vps2", "wp.example.org"), Some(("self-signed".to_string(), false)), "a renewal that fails is none");
    assert_eq!(said_of(list, "vps3", "wp.example.org"), None, "a silent server says nothing");
    assert_eq!(said_of(list, "vps1", "other.example.org"), None);
    let one = br#"{"proxies":[],"sites":[{"host":"wp.example.org","certificate":{"state":"serving","days_left":61,"ended":false,"renewal":"renewed in 31 days","failing":false}}]}"#;
    assert_eq!(said_of(one, "vps1", "wp.example.org"), Some(("serving".to_string(), true)));
    assert_eq!(said_of(b"nothing", "vps1", "wp.example.org"), None);
    // a site without HTTPS has no certificate: the order runs, and azproxy names what is wrong
    let off = br#"{"proxies":[],"sites":[{"host":"wp.example.org","certificate":null}]}"#;
    let (state, renews) = said_of(off, "vps1", "wp.example.org").expect("the site");
    assert_eq!(CertKind::of(None, &state, renews), CertKind::None);
    // the server cannot read what it knows of the certificate: there may be one of a person
    let damaged = br#"{"proxies":[],"sites":[{"host":"wp.example.org","certificate":null,"problem":"the certificate status is damaged: not JSON"}]}"#;
    let (state, renews) = said_of(damaged, "vps1", "wp.example.org").expect("the site");
    assert_eq!(CertKind::of(None, &state, renews), CertKind::NotSeen);
}

/// A newer azproxy writes `none` and `self_signed` for the pair the server made for itself. It is no file of a person: Connect orders
/// over it without a question.
#[test]
fn the_own_pair_of_a_server_is_the_same_in_both_forms() {
    let shown = Shown { issuer: "wp.example.org".to_string(), own: true, trusted: false };
    for certificate in [r#"{"state":"none","self_signed":true,"days_left":396,"ended":false,"renewal":null,"failing":false}"#, r#"{"state":"self-signed","days_left":396,"ended":false,"renewal":null,"failing":false}"#] {
        let list = format!(r#"{{"proxies":[],"sites":[{{"host":"wp.example.org","certificate":{certificate}}}]}}"#);
        let (state, renews) = said_of(list.as_bytes(), "vps1", "wp.example.org").expect("the site");
        let kind = CertKind::of(Some(&shown), &state, renews);
        assert_eq!((kind.clone(), kind.in_the_way()), (CertKind::StandIn, false), "{certificate}");
    }
    let by_hand = br#"{"proxies":[],"sites":[{"host":"wp.example.org","certificate":{"state":"serving","self_signed":false,"days_left":300,"ended":false,"renewal":null,"failing":false}}]}"#;
    let (state, renews) = said_of(by_hand, "vps1", "wp.example.org").expect("the site");
    assert_eq!(CertKind::of(Some(&shown), &state, renews), CertKind::SelfSigned, "a self-signed file of a person stays one");
}

#[test]
fn a_limit_of_the_authority_is_later_and_not_a_failed_proof() {
    let ran = |status: i32| Ran { status, rows: Vec::new(), out: Zeroizing::new(Vec::new()), why: "waiting for the weekly limit".to_string(), notes: Vec::new() };
    assert_eq!(ordered(&ran(0), "wp.example.org"), Ok(()));
    assert_eq!(ordered(&ran(75), "wp.example.org").unwrap_err().key, CERTIFICATE_LATER);
    assert_eq!(ordered(&ran(1), "wp.example.org").unwrap_err().key, "azworkspace-connect-cert-failed");
    // port 80 that is closed and names that differ have the same status: only the first one is a reason for the proof over DNS
    let refused = |why: &str| ordered(&Ran { why: format!("azproxy: cert: {why}"), ..ran(2) }, "wp.example.org").unwrap_err().key;
    assert_eq!(refused("1 of 2 servers cannot take the request"), "azworkspace-connect-cert-failed");
    assert_eq!(refused(&format!("{} wp.example.org: www.example.org is in its certificate only on vps2", azproxy::acme_owner::NAMES_DIFFER)), CERTIFICATE_NAMES);
}

#[test]
fn the_reason_of_a_certificate_that_did_not_come_is_what_the_server_said() {
    let ran = |out: &str, why: &str| Ran { status: 1, rows: Vec::new(), out: Zeroizing::new(out.as_bytes().to_vec()), why: why.to_string(), notes: Vec::new() };
    let out = "account of main at acme-v02.api.letsencrypt.org: key abc\nvps1: can answer the authority on port 80\nvps1: no certificate: the authority says connection refused\nmain: 0 of 2 servers have their certificate; the others try again by themselves\nNext: azproxy status --network main\n";
    assert_eq!(reason_of(&ran(out, "[3/4] vps1 orders the certificate")), "vps1: no certificate: the authority says connection refused");
    assert_eq!(reason_of(&ran(out, "azproxy: cert: nothing was changed")), "azproxy: cert: nothing was changed");
    assert_eq!(reason_of(&ran("", "[3/3] asking")), "[3/3] asking");
}
