use std::path::PathBuf;

use azlin_sdt::{network::Network, BridgeKey, Container, OpenOptions, Suite};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::home::ProxyRecord;

struct Bench {
    dir: TempDir,
    folder: PathBuf,
    home: Home,
    bridge: BridgeKey,
}

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-package");
    let home = Home::new(dir.path().join("home"));
    let bridge = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    home.save_record(&ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: bridge.slot_public(), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None }).unwrap();
    std::fs::create_dir_all(dir.path().join("site/docs")).unwrap();
    std::fs::write(dir.path().join("site/index.html"), b"<h1>front</h1>").unwrap();
    std::fs::write(dir.path().join("site/docs/a.txt"), b"a").unwrap();
    let folder = dir.path().join("site");
    Bench { dir, folder, home, bridge }
}

fn request<'a>(bench: &'a Bench, out: &'a Path) -> Request<'a> {
    Request { folder: &bench.folder, out, to: Recipients::Proxy("web"), site: None, version: Some(3), name: None, allow: Vec::new(), block_log2: None, now: 1_800_000_000 }
}

fn open(bench: &Bench, path: &Path) -> Container<Vec<u8>> {
    Container::open(std::fs::read(path).unwrap(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap()
}

#[test]
fn a_folder_becomes_a_file_the_proxy_opens_and_the_owner_signed() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let made = package(&bench.home, &request(&bench, &out), &SdtLimits::default(), &mut OsRng).unwrap();
    assert_eq!((made.files, made.version), (2, 3));
    let container = open(&bench, &out);
    assert_eq!(container.version(), 3);
    assert_eq!(container.root(), made.root);
    assert_eq!(container.signed_by(), Some(bench.home.owner_keys(false).unwrap().publisher()));
    assert_eq!(container.manifest().name, "site");
    let mut seen = Vec::new();
    container.for_each_file(|row, body| {
        seen.push((row.path.clone(), body.to_vec()));
        Ok(())
    }).unwrap();
    assert_eq!(seen, [("/docs/a.txt".to_string(), b"a".to_vec()), ("/index.html".to_string(), b"<h1>front</h1>".to_vec())]);
    let leftovers: Vec<_> = std::fs::read_dir(bench.dir.path()).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().contains(".part-")).collect();
    assert!(leftovers.is_empty());
}

#[test]
fn the_site_id_and_the_owner_stay_the_same_and_the_default_version_is_the_time() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let first = package(&bench.home, &request(&bench, &out), &SdtLimits::default(), &mut OsRng).unwrap();
    let second = package(&bench.home, &Request { version: None, name: Some("Front page"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    assert_eq!(first.site_id, second.site_id);
    assert_eq!(second.version, 1_800_000_000);
    let container = open(&bench, &out);
    assert_eq!(container.manifest().name, "Front page");
    assert_eq!(container.version(), 1_800_000_000);
}

#[test]
fn a_package_for_a_named_site_carries_the_id_of_that_site_and_a_bad_name_makes_none() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let plain = package(&bench.home, &request(&bench, &out), &SdtLimits::default(), &mut OsRng).unwrap();
    let named = package(&bench.home, &Request { site: Some("a.test"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    let other = package(&bench.home, &Request { site: Some("b.test"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    let again = package(&bench.home, &Request { site: Some("a.test"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    assert!(named.site_id != plain.site_id && named.site_id != other.site_id);
    assert_eq!(named.site_id, again.site_id);
    let error = package(&bench.home, &Request { site: Some("A B"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap_err();
    assert_eq!(error.exit, 64);
}

#[test]
fn a_secret_name_is_refused_unless_it_is_named_and_nothing_is_left_behind() {
    let bench = bench();
    std::fs::write(bench.dir.path().join("site/.env"), b"KEY=1").unwrap();
    let out = bench.dir.path().join("site.sdt");
    let error = package(&bench.home, &request(&bench, &out), &SdtLimits::default(), &mut OsRng).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (2, "sdt-secret-name"));
    assert!(!out.exists());
    let leftovers = std::fs::read_dir(bench.dir.path()).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().contains(".part-")).count();
    assert_eq!(leftovers, 0);
    let named = package(&bench.home, &Request { allow: vec!["/.env".to_string()], ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    assert_eq!(named.files, 3);
}

#[test]
fn a_cap_names_its_setting_and_an_unknown_proxy_says_what_to_run() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let few = SdtLimits { entries: 1, ..SdtLimits::default() };
    let error = package(&bench.home, &request(&bench, &out), &few, &mut OsRng).unwrap_err();
    assert_eq!(error.exit, 2);
    assert!(error.message.contains("entries"), "{}", error.message);
    let error = package(&bench.home, &Request { to: Recipients::Proxy("nope"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap_err();
    assert_eq!(error.exit, 2);
    assert!(error.message.contains("azproxy install --ssh"), "{}", error.message);
    let error = package(&bench.home, &Request { folder: &bench.dir.path().join("none"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap_err();
    assert_eq!(error.exit, 74);
}

/// A second proxy with a key of its own, recorded as `name`.
fn second_proxy(bench: &Bench, name: &str) -> BridgeKey {
    let bridge = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    bench.home.save_record(&ProxyRecord { name: name.to_string(), login: format!("deploy@{name}.example.org"), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: bridge.slot_public(), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None }).unwrap();
    bridge
}

fn network_of(bench: &Bench, name: &str, members: &[&str]) {
    let mut network = Network::new(name).unwrap();
    for member in members {
        network.add(member).unwrap();
    }
    bench.home.save_network(&network).unwrap();
}

#[test]
fn a_file_for_a_network_is_opened_by_each_proxy_of_it_with_its_own_key_and_by_nobody_else() {
    let bench = bench();
    let two = second_proxy(&bench, "two");
    network_of(&bench, "main", &["two", "web"]);
    let out = bench.dir.path().join("site.sdt");
    let made = package(&bench.home, &Request { to: Recipients::Network("main"), site: Some("pages.test"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    assert_eq!((made.proxies, made.epoch), (2, 0));
    let bytes = std::fs::read(&out).unwrap();
    for secret in [&bench.bridge.slot_secret, &two.slot_secret] {
        let container = Container::open(bytes.clone(), secret, &OpenOptions::default()).unwrap();
        assert_eq!(container.root(), made.root);
        assert_eq!(container.prelude().nslots, 3, "two proxies and the owner");
    }
    let stranger = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    assert_eq!(Container::open(bytes, &stranger.slot_secret, &OpenOptions::default()).unwrap_err().code, "sdt-key-no-slot");
}

#[test]
fn a_network_keeps_one_site_id_for_each_site_and_a_page_for_a_network_needs_its_site() {
    let bench = bench();
    second_proxy(&bench, "two");
    network_of(&bench, "main", &["two", "web"]);
    let out = bench.dir.path().join("site.sdt");
    let ask = |site: Option<&str>| package(&bench.home, &Request { to: Recipients::Network("main"), site, ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng);
    let first = ask(Some("a.test")).unwrap();
    let again = ask(Some("a.test")).unwrap();
    let other = ask(Some("b.test")).unwrap();
    assert_eq!(first.site_id, again.site_id);
    assert_ne!(first.site_id, other.site_id);
    let alone = package(&bench.home, &Request { site: Some("a.test"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    assert_ne!(first.site_id, alone.site_id, "the id a proxy keeps for a site and the id a network keeps for it are two");
    let error = ask(None).unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("--site HOST"), "{}", error.message);
    assert_eq!(ask(Some("A B")).unwrap_err().exit, 64);
}

#[test]
fn a_network_that_is_unknown_or_empty_or_has_a_member_without_a_record_says_what_to_run() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let ask = |name: &'static str| package(&bench.home, &Request { to: Recipients::Network(name), site: Some("a.test"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap_err();
    let unknown = ask("none");
    assert_eq!((unknown.exit, unknown.code.as_str()), (2, "unknown-network"));
    assert!(unknown.message.contains("azproxy network create none"), "{}", unknown.message);
    network_of(&bench, "empty", &[]);
    let empty = ask("empty");
    assert_eq!((empty.exit, empty.code.as_str()), (2, "network-empty"));
    assert!(empty.message.contains("azproxy network add empty"), "{}", empty.message);
    network_of(&bench, "gone", &["ghost", "web"]);
    let gone = ask("gone");
    assert_eq!((gone.exit, gone.code.as_str()), (2, "network-member-missing"));
    assert!(gone.message.contains("ghost") && gone.message.contains("azproxy network remove gone ghost"), "{}", gone.message);
    assert!(!out.exists(), "nothing was written");
}

#[test]
fn two_members_with_one_key_are_one_proxy_and_the_network_says_which() {
    let bench = bench();
    // The same server, installed a second time under another name.
    let web = bench.home.record("web").unwrap();
    bench.home.save_record(&ProxyRecord { name: "twin".to_string(), ..web }).unwrap();
    network_of(&bench, "main", &["twin", "web"]);
    let out = bench.dir.path().join("site.sdt");
    let error = package(&bench.home, &Request { to: Recipients::Network("main"), site: Some("a.test"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (2, "network-same-key"));
    assert!(error.message.contains("twin") && error.message.contains("web") && error.message.contains("azproxy network remove main web"), "{}", error.message);
}

#[test]
fn a_proxy_that_was_taken_out_cannot_open_the_next_file_and_the_others_can() {
    let bench = bench();
    let two = second_proxy(&bench, "two");
    network_of(&bench, "main", &["two", "web"]);
    let out = bench.dir.path().join("site.sdt");
    let ask = |version: u64| package(&bench.home, &Request { to: Recipients::Network("main"), site: Some("a.test"), version: Some(version), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap();
    let first = ask(3);
    assert_eq!((first.proxies, first.epoch), (2, 0));
    let before = std::fs::read(&out).unwrap();
    let mut network = bench.home.network("main").unwrap();
    assert!(network.remove("two").unwrap());
    bench.home.save_network(&network).unwrap();
    let second = ask(4);
    assert_eq!((second.proxies, second.epoch), (1, 1));
    let after = std::fs::read(&out).unwrap();
    assert!(Container::open(after.clone(), &bench.bridge.slot_secret, &OpenOptions::default()).is_ok());
    assert_eq!(Container::open(after, &two.slot_secret, &OpenOptions::default()).unwrap_err().code, "sdt-key-no-slot");
    // What it was sent before stays readable by it: a key is not taken back.
    assert!(Container::open(before, &two.slot_secret, &OpenOptions::default()).is_ok());
}
