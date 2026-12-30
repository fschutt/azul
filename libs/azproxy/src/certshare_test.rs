use azul_storage::testing::TempDir;

use super::*;
use crate::{
    certs::Keeper,
    netsite::NetworkSite,
    pki,
    plan::Mode,
};

const NOW: u64 = 1_800_000_000;
const HOST: &str = "a.test";
const WWW: &str = "www.a.test";

/// A server with the site `a.test`, which the owner put on the network `main` (the text was checked when it was taken).
fn server(dir: &TempDir, name: &str, hosts: &[&str]) -> Store {
    let store = Store::new(dir.path().join(name));
    let folder = netsite::dir(&store);
    perm::make_private_dir(store.root()).unwrap();
    perm::make_private_dir(&folder).unwrap();
    for host in hosts {
        store.ensure_site(host).unwrap();
        let text = NetworkSite { network: "main".to_string(), origin: crate::fixtures::ORIGIN, list: 1, host: (*host).to_string(), publisher: [1; 32], mode: Mode::Auto, closed: false, approval: None, start: None, gone: false, issued: NOW };
        perm::write_file(&folder.join(format!("{host}.txt")), format!("{}sig 00\n", text.body()).as_bytes(), 0o600, true).unwrap();
    }
    store
}

fn put(store: &Store, host: &str, pki: &pki::Pki) {
    let site = store.site(host).unwrap();
    perm::make_private_dir(&site.tls_dir()).unwrap();
    perm::write_file(&site.bundle_file(), &certs::join_bundle(&pki.chain_pem, &pki.key_pem), 0o600, true).unwrap();
}

fn look(store: &Store, host: &str) -> CertStatus {
    Keeper::new(std::sync::Arc::new(tls::Certificates::new()), Policy::Hybrid, host.to_string()).look(&store.site(host).unwrap(), &Limits::default(), NOW).0
}

fn member(name: &str) -> Member {
    Member { name: name.to_string(), id: "ab".repeat(16), link: crate::fixtures::link(1), addresses: Vec::new(), place: None, port: None }
}

/// `count` servers were taken out of the network `main`.
fn removed(count: usize) -> cert_out::Removals {
    cert_out::Removals { origin: crate::fixtures::ORIGIN, count }
}

fn main_account() -> AccountName {
    AccountName::of(&crate::fixtures::no_servers("main").id(), crate::acme::LETS_ENCRYPT).unwrap()
}

/// Puts the site under an authority on `store`, as `azproxy cert HOST --acme` does; the thumbprint of its account.
fn on_authority(store: &Store, names: &[&str]) -> String {
    let key = azul_crypto::compat::Es256Key::from_secret(&[if store.root().ends_with("a") { 7u8 } else { 9u8 }; 32]).unwrap();
    let settings = Settings { directory: crate::acme::LETS_ENCRYPT.to_string(), contact: None, terms: None, way: Way::Http, names: names.iter().map(|name| (*name).to_string()).collect() };
    let thumbprint = crate::acme::thumbprint(&key);
    acme_site::keep_account(store, &main_account(), &crate::acme::key_pem(&key), &thumbprint).unwrap();
    acme_site::use_account(&store.site(HOST).unwrap(), &main_account()).unwrap();
    perm::write_file(&store.site(HOST).unwrap().acme_file(), settings.to_text().as_bytes(), 0o600, true).unwrap();
    thumbprint
}

#[test]
fn a_new_server_answers_the_authority_as_the_others_do_and_orders_nothing() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST, WWW]), server(&dir, "b", &[HOST, WWW]));
    put(&a, HOST, &pki::make(&[HOST, WWW], (pki::LONG.0, NOW + 10 * 86_400), 1));
    let thumbprint = on_authority(&a, &[WWW]);
    let shown = look(&a, HOST);
    look(&b, HOST);
    let line = line(&a, HOST, &crate::fixtures::no_servers("main"), &limits).unwrap();
    let (host, digest, end) = read_line(line.trim_end()).unwrap();
    assert_eq!((host, digest.to_string(), end), (HOST, hex(&shown.sha256.unwrap()), shown.not_after));
    assert!(super::line(&a, HOST, &crate::fixtures::no_servers("other"), &limits).is_none() && wants(&b, HOST, &crate::fixtures::no_servers("main"), digest, end, NOW) && !wants(&b, HOST, &crate::fixtures::no_servers("other"), digest, end, NOW) && !wants(&b, HOST, &crate::fixtures::no_servers("main"), digest, NOW - 1, NOW));
    let given = export(&a, HOST, &crate::fixtures::no_servers("main"), Some(&member("eu1")), &limits, NOW).unwrap();
    // RED when a server that still has an old list hands the key of the account to one that was taken out.
    let key = std::fs::read_to_string(a.acme_account_file(&main_account())).unwrap();
    let value: Value = serde_json::from_slice(&given).unwrap();
    assert!(!value["acme"].to_string().contains("PRIVATE KEY") && !String::from_utf8_lossy(&given).contains(key.lines().nth(1).unwrap()));
    assert!(matches!(take(&b, HOST, &crate::fixtures::no_servers("main"), &given, &limits, NOW).unwrap(), Shared::Taken(line) if line.contains("taken")));
    assert!(!b.acme_account_file(&main_account()).exists(), "the key comes from the owner");
    let site = b.site(HOST).unwrap();
    assert_eq!(Settings::load(&site).unwrap(), Settings::load(&a.site(HOST).unwrap()).unwrap());
    assert_eq!(Store::read_text(&b.acme_thumbprint_file(&main_account())).unwrap().trim(), thumbprint);
    assert_eq!(acme_site::orderer_of_site(&site).as_deref(), Some("eu1"), "the server that gave it orders the next one");
    assert!(!site.acme_hold_file().exists());
    assert_eq!(look(&b, HOST).sha256, shown.sha256);
    assert!(!wants(&b, HOST, &crate::fixtures::no_servers("main"), digest, end, NOW));
    assert_eq!(take(&b, HOST, &crate::fixtures::no_servers("main"), &given, &limits, NOW).unwrap(), Shared::OursIsAsGood);
    // A person took the site off the authority here: it does not come back to it.
    for file in [site.acme_file(), site.acme_orderer_file()] {
        std::fs::remove_file(file).unwrap();
    }
    let longer = pki::make(&[HOST, WWW], pki::LONG, 1);
    put(&a, HOST, &longer);
    look(&a, HOST);
    let given = export(&a, HOST, &crate::fixtures::no_servers("main"), Some(&member("eu1")), &limits, NOW).unwrap();
    assert!(matches!(take(&b, HOST, &crate::fixtures::no_servers("main"), &given, &limits, NOW).unwrap(), Shared::Taken(_)));
    assert!(!site.acme_file().exists());
}

#[test]
fn what_does_not_go_together_is_refused_and_the_self_signed_one_is_never_handed_out() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    look(&a, HOST);
    look(&b, HOST);
    assert!(line(&a, HOST, &crate::fixtures::no_servers("main"), &limits).is_none() && export(&a, HOST, &crate::fixtures::no_servers("main"), None, &limits, NOW).is_none(), "it has only its own");
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    on_authority(&a, &[]);
    look(&a, HOST);
    let given = export(&a, HOST, &crate::fixtures::no_servers("main"), Some(&member("eu1")), &limits, NOW).unwrap();
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut value: Value = serde_json::from_slice(&given).unwrap();
        change(&mut value);
        value.to_string().into_bytes()
    };
    let bad: [(&str, Vec<u8>); 5] = [
        ("not the account", changed(&|value| value["acme"]["thumbprint"] = "another".into())),
        ("a name the certificate does not have", changed(&|value| value["acme"]["settings"] = value["acme"]["settings"].as_str().unwrap().replace("challenge http-01\n", "challenge http-01\nnames b.test\n").into())),
        ("no name of a server", changed(&|value| value["acme"]["orderer"] = "../x".into())),
        ("another version", changed(&|value| value["v"] = 2.into())),
        ("no answer", b"nothing".to_vec()),
    ];
    for (what, bytes) in bad {
        assert!(take(&b, HOST, &crate::fixtures::no_servers("main"), &bytes, &limits, NOW).is_err(), "{what}");
        let site = b.site(HOST).unwrap();
        assert!(!site.bundle_file().exists() && !site.acme_file().exists() && !b.acme_thumbprint_file(&main_account()).exists(), "{what}: nothing is left of it");
    }
    let other = pki::make(&["b.test"], pki::LONG, 1);
    let foreign = json!({"v": 1, "bundle": String::from_utf8(certs::join_bundle(&other.chain_pem, &other.key_pem)).unwrap(), "acme": null}).to_string();
    assert_eq!(take(&b, HOST, &crate::fixtures::no_servers("main"), foreign.as_bytes(), &limits, NOW).unwrap_err().code, "certificate-host");
}

/// The hostile act: a server of the network `main` asks for the certificate of a site that this server keeps with the account of another
/// network. It gets the certificate, and nothing about that account. The other network may have the same name: it was deleted and founded again.
#[test]
fn the_account_of_another_network_is_never_handed_out() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    on_authority(&a, &[]);
    let before = ServerList { origin: [7; 16], ..crate::fixtures::no_servers("main") };
    let other = AccountName::of(&before.id(), crate::acme::LETS_ENCRYPT).unwrap();
    acme_site::keep_account(&a, &other, "the key of the other network", "x").unwrap();
    acme_site::use_account(&a.site(HOST).unwrap(), &other).unwrap();
    look(&a, HOST);
    let given = export(&a, HOST, &crate::fixtures::no_servers("main"), Some(&member("eu1")), &limits, NOW).unwrap();
    let value: Value = serde_json::from_slice(&given).unwrap();
    assert!(value["acme"].is_null() && !String::from_utf8_lossy(&given).contains("the key of the other network"));
    assert!(matches!(take(&b, HOST, &crate::fixtures::no_servers("main"), &given, &limits, NOW).unwrap(), Shared::Taken(_)));
    assert!(b.site(HOST).unwrap().bundle_file().exists() && !b.site(HOST).unwrap().acme_file().exists());
}

/// The owner gave `b` the new key of the account, and `a` still has the old one. RED when the old thumbprint takes the place of the new one, or when `b` does not
/// come under the authority because the two are not the same.
#[test]
fn a_server_that_has_the_account_already_keeps_its_own() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    on_authority(&a, &[]);
    look(&a, HOST);
    let own = on_authority(&b, &[]);
    std::fs::remove_file(b.site(HOST).unwrap().acme_file()).unwrap();
    let given = export(&a, HOST, &crate::fixtures::no_servers("main"), Some(&member("eu1")), &limits, NOW).unwrap();
    assert!(matches!(take(&b, HOST, &crate::fixtures::no_servers("main"), &given, &limits, NOW).unwrap(), Shared::Taken(_)));
    let site = b.site(HOST).unwrap();
    assert!(site.bundle_file().exists() && site.acme_file().exists() && !site.acme_hold_file().exists());
    assert_eq!(acme_site::orderer_of_site(&site).as_deref(), Some("eu1"));
    assert_eq!((Store::read_text(&b.acme_thumbprint_file(&main_account())).unwrap().trim(), acme_site::thumbprint_of(&b, &main_account())), (own.as_str(), Some(own.clone())));
}

/// The file that says which account is here cannot be read (a bad place of the disk, too many open files): that is no server without an account.
#[test]
fn the_account_of_a_server_is_not_written_over_when_it_cannot_be_read() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    on_authority(&a, &[]);
    look(&a, HOST);
    on_authority(&b, &[]);
    let site = b.site(HOST).unwrap();
    std::fs::remove_file(site.acme_file()).unwrap();
    let key = Store::read_text(&b.acme_account_file(&main_account())).unwrap();
    perm::write_file(&b.acme_thumbprint_file(&main_account()), b"\xff\xfe", 0o600, true).unwrap();
    let given = export(&a, HOST, &crate::fixtures::no_servers("main"), Some(&member("eu1")), &limits, NOW).unwrap();
    assert_eq!(take(&b, HOST, &crate::fixtures::no_servers("main"), &given, &limits, NOW).unwrap_err().code, "file-line");
    assert_eq!(Store::read_text(&b.acme_account_file(&main_account())).unwrap(), key);
    assert!(!site.bundle_file().exists() && !site.acme_file().exists(), "it asks again");
}

/// A file that cannot be read is no missing one: what is there is not replaced by a guess.
#[test]
fn a_certificate_that_cannot_be_read_is_not_replaced() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    look(&a, HOST);
    let given = export(&a, HOST, &crate::fixtures::no_servers("main"), None, &limits, NOW).unwrap();
    let site = b.site(HOST).unwrap();
    perm::make_private_dir(&site.tls_dir()).unwrap();
    perm::write_file(&site.bundle_file(), b"damaged", 0o600, true).unwrap();
    assert!(take(&b, HOST, &crate::fixtures::no_servers("main"), &given, &limits, NOW).is_err());
    assert_eq!(std::fs::read(site.bundle_file()).unwrap(), b"damaged");
}

/// Both show the same certificate, and then `a` has a new one because the key of the old one went with a server. RED when `b` keeps the old one, which is good for
/// weeks, or when the old one comes back from a server that was off.
#[test]
fn a_certificate_whose_key_went_gives_way_at_once_and_does_not_come_back() {
    let dir = TempDir::new("azproxy-certshare");
    let (limits, list) = (Limits::default(), crate::fixtures::no_servers("main"));
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    // An own authority of the company, so that the new one is as good as the old one.
    let old = pki::make(&[HOST], (pki::LONG.0, NOW + 80 * 86_400), 1);
    put(&a, HOST, &old);
    put(&b, HOST, &old);
    let site = b.site(HOST).unwrap();
    for count in [0, 1] {
        let _lines = cert_out::look(&site, HOST, removed(count), &limits, NOW).unwrap();
    }
    let shown = look(&b, HOST).sha256.unwrap();
    assert_eq!(out_lines(&b, HOST, &list, NOW).iter().map(|line| read_out_line(line.trim_end())).collect::<Vec<_>>(), [Some((HOST, shown))]);
    assert!(out_lines(&a, HOST, &list, NOW).is_empty() && out_lines(&b, HOST, &crate::fixtures::no_servers("other"), NOW).is_empty());
    let (new, end) = ("cd".repeat(32), NOW + 70 * 86_400);
    assert!(wants(&b, HOST, &list, &new, end, NOW) && !wants(&b, HOST, &list, &hex(&shown), end, NOW));
    look(&a, HOST);
    assert!(!wants(&a, HOST, &list, &new, end, NOW), "nobody told a that its key is out");
    // A second server goes and has the key of the second certificate: a server that was off offers the first one, which ends later and is out as well.
    put(&b, HOST, &pki::make(&[HOST], (pki::LONG.0, end), 2));
    for count in [1, 2] {
        let _lines = cert_out::look(&site, HOST, removed(count), &limits, NOW).unwrap();
    }
    let second = look(&b, HOST).sha256.unwrap();
    assert!(second != shown && cert_out::is_out(&site, &second) && wants(&b, HOST, &list, &new, end, NOW));
    assert!(!wants(&b, HOST, &list, &hex(&shown), NOW + 80 * 86_400, NOW), "the first one came back");
}

/// `b` was off when a server went. It still shows the old certificate, and `a` has a new one since. RED when `a` says by then no more that the old one is out: `b` would
/// show it until it ends.
#[test]
fn a_server_that_was_off_hears_that_its_certificate_is_out_and_takes_the_new_one() {
    let dir = TempDir::new("azproxy-certshare");
    let (limits, list) = (Limits::default(), crate::fixtures::no_servers("main"));
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    let (site_a, site_b) = (a.site(HOST).unwrap(), b.site(HOST).unwrap());
    let old = pki::make(&[HOST], (pki::LONG.0, NOW + 80 * 86_400), 1);
    put(&a, HOST, &old);
    put(&b, HOST, &old);
    let _lines = cert_out::look(&site_b, HOST, removed(0), &limits, NOW).unwrap();
    for count in [0, 1] {
        let _lines = cert_out::look(&site_a, HOST, removed(count), &limits, NOW).unwrap();
    }
    let end = NOW + 70 * 86_400;
    put(&a, HOST, &pki::make_with(&[HOST], (pki::LONG.0, end), 1, 5));
    let _lines = cert_out::look(&site_a, HOST, removed(1), &limits, NOW).unwrap();
    let (first, second) = (look(&b, HOST).sha256.unwrap(), look(&a, HOST).sha256.unwrap());
    assert!(!wants(&b, HOST, &list, &hex(&second), end, NOW), "nobody told b");
    let told = out_lines(&a, HOST, &list, NOW);
    assert_eq!(told.iter().map(|line| read_out_line(line.trim_end())).collect::<Vec<_>>(), [Some((HOST, first))]);
    cert_out::hear(&site_b, HOST, &first, &limits, NOW).unwrap();
    let _lines = cert_out::look(&site_b, HOST, removed(0), &limits, NOW).unwrap();
    assert!(wants(&b, HOST, &list, &hex(&second), end, NOW));
    let given = export(&a, HOST, &list, None, &limits, NOW).unwrap();
    assert!(matches!(take(&b, HOST, &list, &given, &limits, NOW).unwrap(), Shared::Taken(_)));
    assert_eq!(look(&b, HOST).sha256, Some(second));
}

/// The certificate of `b` ends in ten days. `a` was off, and still shows the one of before, which ends in eighty: `b` knows that a server that went has its key. Gives
/// `a`, `b` and the digest of the one that `a` shows.
fn one_that_is_out_ends_later(dir: &TempDir) -> (Store, Store, String) {
    let limits = Limits::default();
    let (a, b) = (server(dir, "a", &[HOST]), server(dir, "b", &[HOST]));
    let site = b.site(HOST).unwrap();
    let before = pki::make_with(&[HOST], (pki::LONG.0, NOW + 80 * 86_400), 1, 2);
    put(&a, HOST, &before);
    put(&b, HOST, &before);
    for count in [0, 1] {
        let _lines = cert_out::look(&site, HOST, removed(count), &limits, NOW).unwrap();
    }
    put(&b, HOST, &pki::make_with(&[HOST], (pki::LONG.0, NOW + 10 * 86_400), 1, 3));
    let _lines = cert_out::look(&site, HOST, removed(1), &limits, NOW).unwrap();
    let (theirs, ours) = (look(&a, HOST).sha256.unwrap(), look(&b, HOST).sha256.unwrap());
    assert!(cert_out::is_out(&site, &theirs) && !cert_out::is_out(&site, &ours));
    (a, b, hex(&theirs))
}

/// RED when the later end alone counts: `b` would ask for the certificate that it exchanged because of its key.
#[test]
fn a_certificate_that_is_out_is_not_asked_for_when_ours_ends_soon() {
    let dir = TempDir::new("azproxy-certshare");
    let list = crate::fixtures::no_servers("main");
    let (_a, b, theirs) = one_that_is_out_ends_later(&dir);
    let end = NOW + 80 * 86_400;
    assert!(!wants(&b, HOST, &list, &theirs, end, NOW));
    assert!(wants(&b, HOST, &list, &"cd".repeat(32), end, NOW), "another one that ends later is asked for");
}

/// RED when the later end alone counts: the answer to the question for a certificate can hold another one than the one that was named.
#[test]
fn a_certificate_that_is_out_is_not_taken_when_ours_ends_soon() {
    let dir = TempDir::new("azproxy-certshare");
    let (limits, list) = (Limits::default(), crate::fixtures::no_servers("main"));
    let (a, b, _) = one_that_is_out_ends_later(&dir);
    let ours = look(&b, HOST).sha256;
    let given = export(&a, HOST, &list, None, &limits, NOW).unwrap();
    assert_eq!(take(&b, HOST, &list, &given, &limits, NOW).unwrap(), Shared::OursIsAsGood);
    assert_eq!(look(&b, HOST).sha256, ours);
    put(&a, HOST, &pki::make_with(&[HOST], (pki::LONG.0, NOW + 80 * 86_400), 1, 4));
    let another = look(&a, HOST).sha256;
    let given = export(&a, HOST, &list, None, &limits, NOW).unwrap();
    assert!(matches!(take(&b, HOST, &list, &given, &limits, NOW).unwrap(), Shared::Taken(_)), "another one that ends later is taken");
    assert_eq!(look(&b, HOST).sha256, another);
}
