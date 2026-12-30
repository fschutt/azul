use std::{fs, path::PathBuf};

use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    error::Kind,
    keys::BridgeKey,
    reader::{Container, OpenOptions},
    suite::Suite,
};

struct Bench {
    dir: TempDir,
    folder: PathBuf,
    owner: OwnerKeys,
    bridge: BridgeKey,
}

fn bench() -> Bench {
    bench_of(Suite::DEFAULT)
}

fn bench_of(suite: Suite) -> Bench {
    let dir = TempDir::new("sdt-package");
    fs::create_dir_all(dir.path().join("site/docs")).unwrap();
    fs::write(dir.path().join("site/index.html"), b"<h1>front</h1>").unwrap();
    fs::write(dir.path().join("site/docs/a.txt"), b"a").unwrap();
    let folder = dir.path().join("site");
    Bench { dir, folder, owner: OwnerKeys::generate(suite, &mut OsRng).unwrap(), bridge: BridgeKey::generate(suite, &mut OsRng).unwrap() }
}

fn request<'a>(bench: &'a Bench, out: &'a Path) -> Request<'a> {
    Request { folder: &bench.folder, out, proxies: vec![bench.bridge.slot_public()], site_id: [7; 16], version: Some(3), name: None, fallback_name: "pages", allow: Vec::new(), block_log2: None, epoch: 0, now: 1_800_000_000, generator: "a test 1" }
}

fn make(bench: &Bench, request: &Request<'_>) -> Result<Packaged> {
    package(request, &bench.owner, &Limits::default(), &mut OsRng)
}

fn leftovers(dir: &Path) -> usize {
    fs::read_dir(dir).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().contains(".part-")).count()
}

#[test]
fn a_folder_becomes_a_file_the_proxy_opens_and_the_owner_signed_and_reads_back() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let made = make(&bench, &request(&bench, &out)).unwrap();
    assert_eq!((made.files, made.version, made.site_id), (2, 3, [7; 16]));
    assert_eq!(made.publisher, bench.owner.publisher());
    let bytes = fs::read(&out).unwrap();
    let by_proxy = Container::open(bytes.clone(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!((by_proxy.version(), by_proxy.root()), (3, made.root));
    assert_eq!(by_proxy.signed_by(), Some(bench.owner.publisher()));
    assert_eq!(by_proxy.manifest().name, "site");
    let by_owner = Container::open(bytes, &bench.owner.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!(by_owner.root(), made.root, "the owner reads the file back with the key of the owner's slot");
    let mut seen = Vec::new();
    by_proxy
        .for_each_file(|row, body| {
            seen.push((row.path.clone(), body.to_vec()));
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, [("/docs/a.txt".to_string(), b"a".to_vec()), ("/index.html".to_string(), b"<h1>front</h1>".to_vec())]);
    assert_eq!(leftovers(bench.dir.path()), 0);
}

#[test]
fn a_smaller_block_makes_a_smaller_file_for_a_small_page_and_a_block_size_out_of_range_is_refused() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    make(&bench, &request(&bench, &out)).unwrap();
    let standard = fs::read(&out).unwrap();
    make(&bench, &Request { block_log2: Some(18), ..request(&bench, &out) }).unwrap();
    let small = fs::read(&out).unwrap();
    let container = Container::open(small.clone(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!((container.prelude().block_log2, container.manifest().block_log2), (18, 18));
    assert_eq!(Container::open(standard.clone(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap().prelude().block_log2, 20, "the default is 1 MiB");
    // A small page is one block, padded to a whole block: 1 MiB under the default and 256 KiB at 18.
    assert!(standard.len() > (1 << 20), "{} bytes", standard.len());
    assert!(small.len() * 3 < standard.len(), "{} bytes at 18, {} bytes at 20", small.len(), standard.len());
    for wrong in [0u8, 17, 23, 255] {
        let error = make(&bench, &Request { block_log2: Some(wrong), ..request(&bench, &out) }).unwrap_err();
        assert_eq!((error.kind, error.code), (Kind::Input, "sdt-input-block-log2"), "{wrong}");
        assert!(error.detail.contains("from 18 to 22"), "{}", error.detail);
    }
    assert_eq!(leftovers(bench.dir.path()), 0);
}

#[test]
fn the_default_version_is_the_time_and_a_name_and_a_generator_are_written() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let made = make(&bench, &Request { version: None, name: Some("Front page"), ..request(&bench, &out) }).unwrap();
    assert_eq!(made.version, 1_800_000_000);
    let container = Container::open(fs::read(&out).unwrap(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!((container.manifest().name.as_str(), container.version()), ("Front page", 1_800_000_000));
    assert_eq!(container.manifest().generator, "a test 1");
}

#[test]
fn a_folder_without_a_name_takes_the_fallback_name() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let folder = bench.folder.join("..");
    make(&bench, &Request { folder: &folder, ..request(&bench, &out) }).unwrap();
    let container = Container::open(fs::read(&out).unwrap(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!(container.manifest().name, "pages");
}

#[test]
fn a_secret_name_is_refused_unless_it_is_named_and_nothing_is_left_behind() {
    let bench = bench();
    fs::write(bench.folder.join(".env"), b"KEY=1").unwrap();
    let out = bench.dir.path().join("site.sdt");
    let error = make(&bench, &request(&bench, &out)).unwrap_err();
    assert_eq!((error.kind, error.code), (Kind::SecretName, "sdt-secret-name"));
    assert!(!out.exists());
    assert_eq!(leftovers(bench.dir.path()), 0);
    let named = make(&bench, &Request { allow: vec!["/.env".to_string()], ..request(&bench, &out) }).unwrap();
    assert_eq!(named.files, 3);
}

#[test]
fn a_cap_names_its_setting_and_leaves_no_file() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let few = Limits { entries: 1, ..Limits::default() };
    let error = package(&request(&bench, &out), &bench.owner, &few, &mut OsRng).unwrap_err();
    assert_eq!(error.kind, Kind::TooLarge);
    assert!(error.detail.contains("entries"), "{}", error.detail);
    let short = Limits { path_bytes: 4, ..Limits::default() };
    let error = package(&request(&bench, &out), &bench.owner, &short, &mut OsRng).unwrap_err();
    assert!(error.detail.contains("path-bytes"), "{}", error.detail);
    assert!(!out.exists());
    assert_eq!(leftovers(bench.dir.path()), 0);
}

#[test]
fn a_name_that_is_too_long_or_empty_is_refused_with_its_range() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let long = "n".repeat(257);
    let error = make(&bench, &Request { name: Some(&long), ..request(&bench, &out) }).unwrap_err();
    assert_eq!(error.code, "sdt-input-name");
    assert!(error.detail.contains("1 to 256"), "{}", error.detail);
    assert!(!out.exists());
}

#[test]
fn a_folder_that_is_not_there_or_is_a_file_and_a_place_that_cannot_be_written_are_named() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let none = bench.dir.path().join("none");
    assert_eq!(make(&bench, &Request { folder: &none, ..request(&bench, &out) }).unwrap_err().kind, Kind::Io);
    let file = bench.folder.join("index.html");
    assert_eq!(make(&bench, &Request { folder: &file, ..request(&bench, &out) }).unwrap_err().code, "sdt-input-folder");
    let nowhere = bench.dir.path().join("no/such/folder/site.sdt");
    assert_eq!(make(&bench, &request(&bench, &nowhere)).unwrap_err().code, "sdt-out-folder");
    assert_eq!(leftovers(bench.dir.path()), 0);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folder_is_refused() {
    let bench = bench();
    std::os::unix::fs::symlink("/etc/hosts", bench.folder.join("hosts")).unwrap();
    let out = bench.dir.path().join("site.sdt");
    assert_eq!(make(&bench, &request(&bench, &out)).unwrap_err().code, "sdt-folder-link");
    assert!(!out.exists());
}

#[test]
fn a_second_build_replaces_the_file_and_keeps_the_site_id() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let first = make(&bench, &request(&bench, &out)).unwrap();
    fs::write(bench.folder.join("index.html"), b"<h1>two</h1>").unwrap();
    let second = make(&bench, &Request { version: Some(4), ..request(&bench, &out) }).unwrap();
    assert_eq!(first.site_id, second.site_id);
    assert_ne!(first.root, second.root);
    let container = Container::open(fs::read(&out).unwrap(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!(container.version(), 4);
}

#[test]
fn a_file_for_a_network_is_opened_by_each_proxy_and_by_the_owner_and_by_no_other_key() {
    let bench = bench();
    let second = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let stranger = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let out = bench.dir.path().join("site.sdt");
    let made = make(&bench, &Request { proxies: vec![bench.bridge.slot_public(), second.slot_public()], ..request(&bench, &out) }).unwrap();
    let bytes = fs::read(&out).unwrap();
    for secret in [&bench.bridge.slot_secret, &second.slot_secret, &bench.owner.slot_secret] {
        let container = Container::open(bytes.clone(), secret, &OpenOptions::default()).unwrap();
        assert_eq!((container.root(), container.version()), (made.root, 3));
    }
    assert_eq!(Container::open(bytes, &stranger.slot_secret, &OpenOptions::default()).unwrap_err().code, "sdt-key-no-slot");
}

#[test]
fn a_new_epoch_is_a_new_file_key_that_a_proxy_that_is_out_cannot_use() {
    let bench = bench();
    let gone = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let (before, again, after) = (bench.dir.path().join("before.sdt"), bench.dir.path().join("again.sdt"), bench.dir.path().join("after.sdt"));
    make(&bench, &Request { proxies: vec![bench.bridge.slot_public(), gone.slot_public()], ..request(&bench, &before) }).unwrap();
    make(&bench, &Request { version: Some(4), ..request(&bench, &again) }).unwrap();
    make(&bench, &Request { version: Some(5), epoch: 1, ..request(&bench, &after) }).unwrap();
    let (before, again, after) = (fs::read(&before).unwrap(), fs::read(&again).unwrap(), fs::read(&after).unwrap());
    assert!(Container::open(before.clone(), &gone.slot_secret, &OpenOptions::default()).is_ok(), "what the proxy holds stays readable by it");
    assert_eq!(Container::open(after.clone(), &gone.slot_secret, &OpenOptions::default()).unwrap_err().code, "sdt-key-no-slot");
    let kept = Container::open(after.clone(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!((kept.manifest().epoch, kept.version()), (1, 5));
    let data = |bytes: &[u8]| {
        let start = Container::open(bytes.to_vec(), &bench.owner.slot_secret, &OpenOptions::default()).unwrap().prelude().data_off as usize;
        bytes[start..start + 512].to_vec()
    };
    assert_eq!(data(&before), data(&again), "the same page under the same file key gives the same blocks");
    assert_ne!(data(&before), data(&after), "a new epoch gives every block again");
}

#[test]
fn a_request_names_from_one_to_fifteen_proxies_and_none_twice() {
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let keys: Vec<Vec<u8>> = (0..16).map(|_| BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap().slot_public()).collect();
    make(&bench, &Request { proxies: keys[..15].to_vec(), ..request(&bench, &out) }).unwrap();
    let opened = Container::open(fs::read(&out).unwrap(), &bench.owner.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!(opened.prelude().nslots, 16, "fifteen proxies and the owner fill the sixteen key slots");
    for (proxies, wanted) in [(keys.clone(), "from 1 to 15"), (Vec::new(), "from 1 to 15"), (vec![keys[0].clone(), keys[0].clone()], "same key")] {
        let error = make(&bench, &Request { proxies, ..request(&bench, &out) }).unwrap_err();
        assert_eq!(error.code, "sdt-input-proxies");
        assert!(error.detail.contains(wanted), "{}", error.detail);
    }
}

#[test]
fn what_this_build_makes_is_suite_three_and_suite_one_is_still_made_for_keys_of_suite_one() {
    for (suite, id) in [(Suite::DEFAULT, 3u8), (Suite::V1, 1)] {
        let bench = bench_of(suite);
        let out = bench.dir.path().join("site.sdt");
        let made = make(&bench, &request(&bench, &out)).unwrap();
        let container = Container::open(fs::read(&out).unwrap(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
        assert_eq!(container.prelude().suite, id);
        assert_eq!((container.version(), container.root()), (3, made.root));
        assert_eq!(container.signed_by(), Some(bench.owner.publisher()));
        assert_eq!(container.slots().len(), 2, "the proxy's slot and the owner's");
        let all = container.verify().unwrap();
        assert_eq!(all.files, 2);
    }
    assert_eq!(Suite::DEFAULT, Suite::V3);
}

#[test]
fn the_head_of_a_file_of_suite_three_grows_with_its_key_slots_and_the_head_of_suite_one_does_not() {
    let out_of = |bench: &Bench| bench.dir.path().join("site.sdt");
    let head = |suite: Suite, proxies: usize| {
        let bench = bench_of(suite);
        let keys: Vec<Vec<u8>> = (0..proxies).map(|_| BridgeKey::generate(suite, &mut OsRng).unwrap().slot_public()).collect();
        let out = out_of(&bench);
        make(&bench, &Request { proxies: keys, ..request(&bench, &out) }).unwrap();
        let container = Container::open(fs::read(&out).unwrap(), &bench.owner.slot_secret, &OpenOptions::default()).unwrap();
        (container.prelude().nslots, container.prelude().meta_off)
    };
    // suite 1: a slot is 128 bytes, so the head stays one page
    assert_eq!(head(Suite::V1, 1), (2, 4096));
    assert_eq!(head(Suite::V1, 15), (16, 4096));
    // suite 3: a slot is 1,792 bytes (the wrap of 1,765 bytes and its 14 bytes of its own, rounded up to 128), and the head is rounded up to 4 KiB
    assert_eq!(head(Suite::V3, 1), (2, 4096));
    assert_eq!(head(Suite::V3, 2), (3, 8192));
    assert_eq!(head(Suite::V3, 3), (4, 8192));
    assert_eq!(head(Suite::V3, 4), (5, 12288));
    assert_eq!(head(Suite::V3, 15), (16, 32768));
}

#[test]
fn a_proxy_of_another_suite_than_the_owner_is_refused_with_a_sentence_that_names_both_and_nothing_is_written() {
    for (owner_suite, proxy_suite) in [(Suite::V3, Suite::V1), (Suite::V1, Suite::V3)] {
        let bench = bench_of(owner_suite);
        let other = BridgeKey::generate(proxy_suite, &mut OsRng).unwrap();
        let out = bench.dir.path().join("site.sdt");
        let error = make(&bench, &Request { proxies: vec![bench.bridge.slot_public(), other.slot_public()], ..request(&bench, &out) }).unwrap_err();
        assert_eq!(error.code, "sdt-input-proxies");
        assert!(error.detail.contains("proxy 2"), "{}", error.detail);
        assert!(error.detail.contains(&format!("suite {}", proxy_suite.id())), "{}", error.detail);
        assert!(error.detail.contains(&format!("suite {}", owner_suite.id())), "{}", error.detail);
        assert!(error.detail.contains("install the proxy again"), "{}", error.detail);
        assert!(!out.exists());
        assert_eq!(leftovers(bench.dir.path()), 0);
    }
    // a key that is no key of any suite is named as that
    let bench = bench();
    let out = bench.dir.path().join("site.sdt");
    let error = make(&bench, &Request { proxies: vec![vec![1u8; 33]], ..request(&bench, &out) }).unwrap_err();
    assert_eq!(error.code, "sdt-input-proxies");
    assert!(error.detail.contains("no suite this build knows"), "{}", error.detail);
}

fn app_folder(bench: &Bench, declaration: &str) {
    fs::create_dir_all(bench.folder.join("runtime")).unwrap();
    fs::write(bench.folder.join("app.html"), b"<p>shell</p>").unwrap();
    fs::write(bench.folder.join("runtime/m.wasm"), b"\0asm\x01\0\0\0").unwrap();
    fs::write(bench.folder.join(".sdt-app.json"), declaration).unwrap();
}

#[test]
fn a_folder_with_a_declaration_becomes_an_app_and_the_declaration_is_not_a_file_of_it() {
    let bench = bench();
    app_folder(&bench, r#"{"app": {"shell": "/app.html", "state": {"persist": "idb", "quota_mb": 64}, "network": "none"}, "runtimes": [{"id": "m", "src": "/runtime/m.wasm", "load": "eager", "requires": ["wasm"]}]}"#);
    let out = bench.dir.path().join("app.sdt");
    let made = make(&bench, &request(&bench, &out)).unwrap();
    assert_eq!(made.files, 4, "index, docs/a.txt, app.html and the runtime: not the declaration");
    let container = Container::open(fs::read(&out).unwrap(), &bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    let declared = &container.manifest().declared;
    let app = declared.app.as_ref().unwrap();
    assert_eq!((app.shell.as_str(), app.quota_mb), ("/app.html", 64));
    assert_eq!((declared.runtimes[0].src.as_str(), declared.runtimes[0].size), ("/runtime/m.wasm", 8));
    assert!(container.manifest().files.iter().all(|row| row.path != "/.sdt-app.json"));
}

#[test]
fn an_app_that_names_a_file_the_folder_does_not_have_is_refused_and_leaves_nothing_behind() {
    let bench = bench();
    app_folder(&bench, r#"{"app": {"shell": "/missing.html", "state": {"persist": "none"}}}"#);
    let out = bench.dir.path().join("app.sdt");
    let error = make(&bench, &request(&bench, &out)).unwrap_err();
    assert_eq!(error.code, "sdt-reject-closure", "{error}");
    assert!(error.detail.contains("/missing.html"), "{}", error.detail);
    assert!(!out.exists());
    assert_eq!(leftovers(bench.dir.path()), 0);
    fs::write(bench.folder.join(".sdt-app.json"), "{\"app\": 1}").unwrap();
    assert_eq!(make(&bench, &request(&bench, &out)).unwrap_err().code, "sdt-input-declaration");
}
