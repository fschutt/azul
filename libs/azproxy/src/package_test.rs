use std::path::PathBuf;

use azlin_sdt::{BridgeKey, Container, OpenOptions, Suite};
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
    let bridge = BridgeKey::generate(Suite::V1, &mut OsRng).unwrap();
    home.save_record(&ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: bridge.slot_public(), version: "v".to_string(), object: None, drive: None, publisher: None }).unwrap();
    std::fs::create_dir_all(dir.path().join("site/docs")).unwrap();
    std::fs::write(dir.path().join("site/index.html"), b"<h1>front</h1>").unwrap();
    std::fs::write(dir.path().join("site/docs/a.txt"), b"a").unwrap();
    let folder = dir.path().join("site");
    Bench { dir, folder, home, bridge }
}

fn request<'a>(bench: &'a Bench, out: &'a Path) -> Request<'a> {
    Request { folder: &bench.folder, out, proxy: "web", site: None, version: Some(3), name: None, allow: Vec::new(), block_log2: None, now: 1_800_000_000 }
}

fn open(bench: &Bench, path: &Path) -> Container<Vec<u8>> {
    Container::open(std::fs::read(path).unwrap(), &*bench.bridge.slot_secret, &OpenOptions::default()).unwrap()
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
    assert_eq!(container.signed_by(), Some(bench.home.owner_keys(false).unwrap().signer_public()));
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
    let error = package(&bench.home, &Request { proxy: "nope", ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap_err();
    assert_eq!(error.exit, 2);
    assert!(error.message.contains("azproxy install --ssh"), "{}", error.message);
    let error = package(&bench.home, &Request { folder: &bench.dir.path().join("none"), ..request(&bench, &out) }, &SdtLimits::default(), &mut OsRng).unwrap_err();
    assert_eq!(error.exit, 74);
}
