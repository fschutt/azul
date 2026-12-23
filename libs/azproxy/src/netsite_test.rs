use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands,
    control::trust,
    fixtures::{container, keyset, Keyset, SITE},
    proxylist::{accept as take_list, sign as sign_list, Member, ProxyList},
    records::{fingerprint, generate_control_key, public_text},
};

const NOW: u64 = 1_800_000_000;
const HOST: &str = "site.example.org";

fn text(keys: &Keyset, issued: u64) -> NetworkSite {
    NetworkSite { network: "main".to_string(), host: HOST.to_string(), publisher: keys.owner.publisher(), mode: Mode::Staged, closed: false, approval: None, gone: false, issued }
}

/// A server that trusts the owner and is in the network `main`, without a site.
fn bench(owner: &SigningKeys, public: &VerifyKeys, dir: &TempDir) -> Store {
    let store = Store::new(dir.path().join("a"));
    commands::keygen(store.root(), &mut Vec::new()).unwrap();
    trust(&store, &public_text(public), false).unwrap();
    let list = ProxyList {
        network: "main".to_string(),
        serial: 1,
        issued: NOW,
        members: vec![Member { name: "a".to_string(), id: fingerprint(&store.bridge_public().unwrap()), addresses: vec!["203.0.113.1".parse().unwrap()], place: None, port: None }],
    };
    take_list(&store, &sign_list(&list, owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    store
}

#[test]
fn a_text_is_written_the_one_way_and_anything_else_is_refused() {
    let site = NetworkSite { closed: true, approval: Some(ApprovedBuild { publisher: [3; 32], root: [4; 32], later: true }), ..text(&keyset(), NOW) };
    let body = site.body();
    assert_eq!(NetworkSite::parse_body(&body).unwrap(), site);
    for (from, to) in [("closed yes", "closed YES"), ("mode staged", "mode later"), ("state here", "state away"), ("issued 1", "issued 01"), ("network main", "network ma in"), ("site site.", "site ../"), (" later\n", " sometimes\n"), ("azproxy-network-site 1", "azproxy-network-site 2")] {
        let bad = body.replacen(from, to, 1);
        assert_ne!(bad, body, "{from}");
        assert!(NetworkSite::parse_body(&bad).is_err(), "{to}");
    }
    assert!(NetworkSite::parse_body(&format!("{body}more\n")).is_err());
    assert!(site.says_the_same(&NetworkSite { issued: 5, ..site.clone() }) && !site.says_the_same(&NetworkSite { closed: false, ..site.clone() }));
}

#[test]
fn only_the_owner_puts_a_site_on_a_network_and_the_last_word_stays() {
    let dir = TempDir::new("azproxy-netsite");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &public, &dir);
    let keys = keyset();
    let give = |site: &NetworkSite, keys: &SigningKeys| accept(&store, &sign(site, keys, NOW, &mut OsRng).unwrap(), NOW).map_err(|failure| failure.code);
    assert_eq!(give(&text(&keys, NOW), &stranger), Err("network-site-signature"));
    assert_eq!(give(&NetworkSite { network: "other".to_string(), ..text(&keys, NOW) }, &owner), Err("network-site-network"));
    assert_eq!(give(&text(&keys, NOW + 2 * MAX_SKEW_SECONDS), &owner), Err("network-site-future"));
    assert_eq!(give(&text(&keys, NOW), &owner), Ok(Taken::New(text(&keys, NOW))));
    assert_eq!(give(&text(&keys, NOW), &owner), Ok(Taken::Same(text(&keys, NOW))));
    assert_eq!(give(&NetworkSite { closed: true, ..text(&keys, NOW) }, &owner), Err("network-site-conflict"));
    assert_eq!(give(&text(&keys, NOW - 1), &owner), Err("network-site-older"));
    // a release is no such text, and the other way round
    let body = text(&keys, NOW + 5).body();
    let as_release = released::sign_body(released::DOMAIN, &body, &owner, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &as_release, NOW).map_err(|failure| failure.code), Err("network-site-signature"));
    assert_eq!(list_text(&store, "main"), format!("{HOST} {NOW}\n"));
    assert_eq!(list_text(&store, "other"), "");
}

#[test]
fn a_site_that_was_taken_from_this_server_comes_back_by_a_later_word_only() {
    let dir = TempDir::new("azproxy-netsite");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &public, &dir);
    let keys = keyset();
    let give = |site: &NetworkSite| apply(&store, &sign(site, &owner, NOW, &mut OsRng).unwrap(), NOW);
    assert!(give(&text(&keys, NOW)).unwrap()[1].contains("a new site here"));
    assert!(waits_for_first(&store.site(HOST).unwrap()));
    assert_eq!(load_publisher(&store.site(HOST).unwrap()).unwrap(), Some(keys.owner.publisher()));
    control::remove_site(&store, HOST, NOW, NOW + 3).unwrap();
    assert!(held(store.root(), HOST).is_none() && settle_all(&store, &Limits::default(), NOW).is_empty());
    assert_eq!(give(&text(&keys, NOW + 2)).unwrap_err().code, "network-site-older");
    assert!(store.site_names().is_empty());
    assert_eq!(give(&text(&keys, NOW + 4)).unwrap().len(), 2);
    assert_eq!(store.site_names(), [HOST]);
}

/// The power goes between the folder of a site and its publisher.
#[test]
fn a_site_that_was_begun_is_finished_at_the_next_look_and_a_full_server_says_so_once() {
    let dir = TempDir::new("azproxy-netsite");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &public, &dir);
    let keys = keyset();
    accept(&store, &sign(&text(&keys, NOW), &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    store.ensure_site(HOST).unwrap();
    assert_eq!(settle_all(&store, &Limits::default(), NOW).len(), 1);
    assert!(waits_for_first(&store.site(HOST).unwrap()) && settle_all(&store, &Limits::default(), NOW).is_empty());
    let other = NetworkSite { host: "two.example.org".to_string(), ..text(&keys, NOW) };
    accept(&store, &sign(&other, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    let full = Limits { sites: 1, ..Limits::default() };
    let lines = settle_all(&store, &full, NOW);
    assert!(lines.len() == 1 && lines[0].contains("setting sites"), "{lines:?}");
    assert!(settle_all(&store, &full, NOW).is_empty(), "not every minute");
    assert_eq!(settle_all(&store, &Limits::default(), NOW).len(), 1, "there is room now");
}

/// A site that was here before the text keeps its versions, its mode and its publisher.
#[test]
fn a_text_changes_nothing_of_a_site_that_is_here() {
    let dir = TempDir::new("azproxy-netsite");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &public, &dir);
    let keys = keyset();
    let site = store.ensure_site(HOST).unwrap();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"<h1>1</h1>")]);
    let path = dir.path().join("1.sdt");
    fs::write(&path, bytes).unwrap();
    crate::push::accept(&site, &Limits::default(), NOW, &path, false).unwrap();
    let lines = apply(&store, &sign(&NetworkSite { publisher: [9; 32], ..text(&keys, NOW) }, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!((load_publisher(&site).unwrap(), Plan::load(&site).unwrap().mode), (Some(keys.owner.publisher()), Mode::Auto));
}

#[cfg(feature = "install")]
#[test]
fn the_owner_signs_a_site_once_and_again_when_something_changed() {
    use std::sync::Mutex;

    use azworkspace_core::{ssh, words::Outcome};

    /// The server behind the ssh of the owner: each script is `azproxy apply` with the text that it carries.
    struct Reached<'a> {
        store: &'a Store,
        key: ssh::HostKey,
        given: Mutex<Vec<u64>>,
    }

    impl ssh::SshTransport for Reached<'_> {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<ssh::HostKey> {
            Ok(self.key.clone())
        }

        fn run(&self, _target: &ssh::Target, script: &str, _timeout: std::time::Duration) -> Outcome<ssh::Output> {
            let start = script.find(HEADER).unwrap();
            let end = start + script[start..].find("\nsig ").unwrap() + 1;
            let text = &script[start..end + script[end..].find('\n').unwrap() + 1];
            self.given.lock().unwrap().push(NetworkSite::parse_body(released::body_of(text).unwrap()).unwrap().issued);
            let (code, lines) = match apply(self.store, text, NOW) {
                Ok(lines) => (0, lines),
                Err(failure) => (failure.exit, vec![format!("azproxy: {}", failure.message)]),
            };
            let said: String = lines.iter().map(|line| format!("AZ-LINE={line}\n")).collect();
            crate::scripted::output(0, &format!("AZ-RC={code}\n{said}"), "")
        }

        fn copy_file(&self, _target: &ssh::Target, _local: &Path, _remote: &str, _timeout: std::time::Duration) -> Outcome<()> {
            unreachable!("the text is in the script")
        }
    }

    let dir = TempDir::new("azproxy-netsite");
    let home = crate::home::Home::new(dir.path().join("owner"));
    let owner = home.control_keys(true).unwrap().keys;
    let store = bench(&owner, &owner.verify_keys(), &dir);
    let record = crate::home::ProxyRecord { name: "a".to_string(), login: "deploy@192.0.2.10".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], version: "azproxy_0.3.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    home.save_record(&record).unwrap();
    let ssh = Reached { key: crate::scripted::Scripted::on("192.0.2.10", 22, 1).key, store: &store, given: Mutex::new(Vec::new()) };
    ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
    let keys = keyset();
    let servers = ["a".to_string()];
    let say = |site: &NetworkSite, now: u64| tell(&ssh, &home, site, &servers, now, &mut OsRng, &mut Vec::new()).unwrap();
    assert_eq!(say(&text(&keys, NOW), NOW), Some(servers.to_vec()));
    assert_eq!(say(&text(&keys, NOW + 60), NOW + 60), None, "the servers know it");
    // The owner takes the site away: the record of that comes first, then the word for the network.
    control::remove_site(&store, HOST, NOW + 70, NOW + 70).unwrap();
    let gone = NetworkSite { gone: true, ..text(&keys, NOW + 70) };
    assert_eq!(say(&gone, NOW + 70), Some(servers.to_vec()));
    assert!(held(store.root(), HOST).is_some_and(|held| held.gone) && store.site_names().is_empty());
    assert_eq!(say(&text(&keys, NOW + 71), NOW + 71), Some(servers.to_vec()));
    assert_eq!(store.site_names(), [HOST]);
    assert_eq!(last(&home, "main", HOST).map(|site| site.gone), Some(false));
    // Taken from this server alone: the next deploy says it again, though this computer said it before.
    control::remove_site(&store, HOST, NOW + 80, NOW + 80).unwrap();
    assert_eq!(say(&text(&keys, NOW + 81), NOW + 81), None);
    forget_last(&home, "main", HOST).unwrap();
    assert_eq!(say(&text(&keys, NOW + 81), NOW + 81), Some(servers.to_vec()));
    assert_eq!(store.site_names(), [HOST]);
    // Another computer of the owner has a clock that is ahead: this command is the last word all the same.
    accept(&store, &sign(&NetworkSite { closed: true, ..text(&keys, NOW + 3_600) }, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert_eq!(say(&NetworkSite { mode: Mode::Auto, ..text(&keys, NOW + 90) }, NOW + 90), Some(servers.to_vec()));
    assert_eq!(held(store.root(), HOST).map(|held| (held.issued, held.closed)), Some((NOW + 3_601, false)));
    let given = ssh.given.lock().unwrap().clone();
    assert!(given.windows(2).all(|two| two[0] < two[1]), "{given:?}");
}
