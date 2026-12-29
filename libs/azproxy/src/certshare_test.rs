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
    let folder = netsite::dir(store.root()).join("main");
    perm::make_private_dir(store.root()).unwrap();
    perm::make_private_dir(&netsite::dir(store.root())).unwrap();
    perm::make_private_dir(&folder).unwrap();
    for host in hosts {
        store.ensure_site(host).unwrap();
        let text = NetworkSite { network: "main".to_string(), host: (*host).to_string(), publisher: [1; 32], mode: Mode::Auto, closed: false, approval: None, gone: false, issued: NOW };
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

fn main_account() -> AccountName {
    AccountName::of("main", crate::acme::LETS_ENCRYPT).unwrap()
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
    let line = line(&a, HOST, "main", &limits).unwrap();
    let (host, digest, end) = read_line(line.trim_end()).unwrap();
    assert_eq!((host, digest.to_string(), end), (HOST, hex(&shown.sha256.unwrap()), shown.not_after));
    assert!(super::line(&a, HOST, "other", &limits).is_none() && wants(&b, HOST, "main", digest, end, NOW) && !wants(&b, HOST, "other", digest, end, NOW) && !wants(&b, HOST, "main", digest, NOW - 1, NOW));
    let given = export(&a, HOST, "main", Some(&member("eu1")), &limits, NOW).unwrap();
    assert!(matches!(take(&b, HOST, "main", &given, &limits, NOW).unwrap(), Shared::Taken(line) if line.contains("taken")));
    let site = b.site(HOST).unwrap();
    assert_eq!(Settings::load(&site).unwrap(), Settings::load(&a.site(HOST).unwrap()).unwrap());
    assert_eq!(Store::read_text(&b.acme_thumbprint_file(&main_account())).unwrap().trim(), thumbprint);
    assert_eq!(acme_site::orderer_of_site(&site).as_deref(), Some("eu1"), "the server that gave it orders the next one");
    assert!(!site.acme_hold_file().exists());
    assert_eq!(look(&b, HOST).sha256, shown.sha256);
    assert!(!wants(&b, HOST, "main", digest, end, NOW));
    assert_eq!(take(&b, HOST, "main", &given, &limits, NOW).unwrap(), Shared::OursIsAsGood);
    // A person took the site off the authority here: it does not come back to it.
    for file in [site.acme_file(), site.acme_orderer_file()] {
        std::fs::remove_file(file).unwrap();
    }
    let longer = pki::make(&[HOST, WWW], pki::LONG, 1);
    put(&a, HOST, &longer);
    look(&a, HOST);
    let given = export(&a, HOST, "main", Some(&member("eu1")), &limits, NOW).unwrap();
    assert!(matches!(take(&b, HOST, "main", &given, &limits, NOW).unwrap(), Shared::Taken(_)));
    assert!(!site.acme_file().exists());
}

#[test]
fn what_does_not_go_together_is_refused_and_the_self_signed_one_is_never_handed_out() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    look(&a, HOST);
    look(&b, HOST);
    assert!(line(&a, HOST, "main", &limits).is_none() && export(&a, HOST, "main", None, &limits, NOW).is_none(), "it has only its own");
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    on_authority(&a, &[]);
    look(&a, HOST);
    let given = export(&a, HOST, "main", Some(&member("eu1")), &limits, NOW).unwrap();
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
        assert!(take(&b, HOST, "main", &bytes, &limits, NOW).is_err(), "{what}");
        let site = b.site(HOST).unwrap();
        assert!(!site.bundle_file().exists() && !site.acme_file().exists() && !b.acme_account_file(&main_account()).exists(), "{what}: nothing is left of it");
    }
    let other = pki::make(&["b.test"], pki::LONG, 1);
    let foreign = json!({"v": 1, "bundle": String::from_utf8(certs::join_bundle(&other.chain_pem, &other.key_pem)).unwrap(), "acme": null}).to_string();
    assert_eq!(take(&b, HOST, "main", foreign.as_bytes(), &limits, NOW).unwrap_err().code, "certificate-host");
}

/// The hostile act: a server of the network `main` asks for the certificate of a site that this server keeps with the account of another
/// network. It gets the certificate, and not the key of that account, which is good for all websites of the other network.
#[test]
fn the_account_of_another_network_is_never_handed_out() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    on_authority(&a, &[]);
    let other = AccountName::of("other", crate::acme::LETS_ENCRYPT).unwrap();
    acme_site::keep_account(&a, &other, "the key of the other network", "x").unwrap();
    acme_site::use_account(&a.site(HOST).unwrap(), &other).unwrap();
    look(&a, HOST);
    let given = export(&a, HOST, "main", Some(&member("eu1")), &limits, NOW).unwrap();
    let value: Value = serde_json::from_slice(&given).unwrap();
    assert!(value["acme"].is_null() && !String::from_utf8_lossy(&given).contains("the key of the other network"));
    assert!(matches!(take(&b, HOST, "main", &given, &limits, NOW).unwrap(), Shared::Taken(_)));
    assert!(b.site(HOST).unwrap().bundle_file().exists() && !b.site(HOST).unwrap().acme_file().exists());
}

/// A server that already works with an account of its own keeps it: it takes the certificate and orders none.
#[test]
fn a_server_with_another_account_takes_the_certificate_alone() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    on_authority(&a, &[]);
    look(&a, HOST);
    let own = on_authority(&b, &[]);
    std::fs::remove_file(b.site(HOST).unwrap().acme_file()).unwrap();
    let given = export(&a, HOST, "main", Some(&member("eu1")), &limits, NOW).unwrap();
    assert!(matches!(take(&b, HOST, "main", &given, &limits, NOW).unwrap(), Shared::Taken(_)));
    let site = b.site(HOST).unwrap();
    assert!(site.bundle_file().exists() && !site.acme_file().exists() && !site.acme_hold_file().exists());
    assert_eq!(Store::read_text(&b.acme_thumbprint_file(&main_account())).unwrap().trim(), own);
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
    let given = export(&a, HOST, "main", Some(&member("eu1")), &limits, NOW).unwrap();
    assert_eq!(take(&b, HOST, "main", &given, &limits, NOW).unwrap_err().code, "file-line");
    assert_eq!(Store::read_text(&b.acme_account_file(&main_account())).unwrap(), key);
    assert!(!site.bundle_file().exists() && !site.acme_file().exists(), "it asks again");
}

/// The seal of an answer is made with a public key that everybody can have: only the server that the list names can make one that is taken.
#[test]
fn an_answer_that_another_made_is_refused() {
    let dir = TempDir::new("azproxy-certshare");
    let (a, b, asker) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]), [7u8; 40]);
    let by = azlin_mesh::Id::of(&a.link_key().unwrap().verify_keys());
    let rng = &mut azul_crypto::rng::OsRng;
    let made = signed(&a, "main", HOST, &asker, b"answer\nmore", rng, NOW).unwrap();
    assert_eq!(opened(&made, &by, "main", HOST, &asker, NOW + 60).unwrap(), b"answer\nmore");
    let mut changed = made.to_vec();
    *changed.last_mut().unwrap() ^= 1;
    let forged = signed(&b, "main", HOST, &asker, b"answer", rng, NOW).unwrap();
    for (what, bytes, network, host, asker, now) in [
        ("another server", forged.as_slice(), "main", HOST, asker, NOW),
        ("another answer", changed.as_slice(), "main", HOST, asker, NOW),
        ("another network", made.as_slice(), "other", HOST, asker, NOW),
        ("another site", made.as_slice(), "main", WWW, asker, NOW),
        ("another question", made.as_slice(), "main", HOST, [8u8; 40], NOW),
        ("an old one", made.as_slice(), "main", HOST, asker, NOW + 2 * 86_400),
        ("no proof", b"{}".as_slice(), "main", HOST, asker, NOW),
    ] {
        assert!(opened(bytes, &by, network, host, &asker, now).is_err(), "{what}");
    }
}

/// A file that cannot be read is no missing one: what is there is not replaced by a guess.
#[test]
fn a_certificate_that_cannot_be_read_is_not_replaced() {
    let dir = TempDir::new("azproxy-certshare");
    let limits = Limits::default();
    let (a, b) = (server(&dir, "a", &[HOST]), server(&dir, "b", &[HOST]));
    put(&a, HOST, &pki::make(&[HOST], pki::LONG, 1));
    look(&a, HOST);
    let given = export(&a, HOST, "main", None, &limits, NOW).unwrap();
    let site = b.site(HOST).unwrap();
    perm::make_private_dir(&site.tls_dir()).unwrap();
    perm::write_file(&site.bundle_file(), b"damaged", 0o600, true).unwrap();
    assert!(take(&b, HOST, "main", &given, &limits, NOW).is_err());
    assert_eq!(std::fs::read(site.bundle_file()).unwrap(), b"damaged");
}
