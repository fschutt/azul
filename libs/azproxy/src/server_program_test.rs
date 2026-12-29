use azul_crypto::{
    rng::OsRng,
    sig::{sig_keygen, sign, SigningKeys},
};
use azul_storage::testing::TempDir;

use super::*;

const NOW: u64 = 1_800_000_000;

fn release() -> SigningKeys {
    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1
}

fn release_hex(keys: &SigningKeys) -> String {
    hex(&keys.verify_keys().to_bytes())
}

fn sha(bytes: &[u8]) -> String {
    hex(&Suite::V1.digest(&[bytes]))
}

fn manifest(program: &[u8], issued: u64) -> String {
    format!(
        "azlin-install-manifest 2\nprogram azproxy\nversion 0.1.0\nserial 3\nissued {issued}\nnext azproxy --help\nfile aarch64-macos azproxy-aarch64-macos {} 4\nfile server-x86_64-linux azproxy-server-x86_64-linux {} {}\n",
        "ab".repeat(32),
        sha(program),
        program.len()
    )
}

/// A source folder with the manifest `text` signed by `keys`, and the program for x86_64 servers.
fn source(dir: &TempDir, keys: &SigningKeys, text: &str, program: &[u8]) -> ServerSource {
    let folder = dir.path().join("source/azproxy");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("manifest"), text).unwrap();
    std::fs::write(folder.join("manifest.sig"), sign(&Policy::strongest(), keys, DOMAIN, text.as_bytes(), &mut OsRng).unwrap().to_bytes()).unwrap();
    std::fs::write(folder.join("azproxy-server-x86_64-linux"), program).unwrap();
    ServerSource { base: format!("file://{}", dir.path().join("source").display()), cache: dir.path().join("home/programs"), release: Some(release_hex(keys)), now: NOW }
}

#[test]
fn a_server_program_of_a_signed_manifest_is_fetched_checked_and_kept() {
    let dir = TempDir::new("azproxy-server-program");
    let keys = release();
    let program = b"\x7fELF a static program".to_vec();
    let from = source(&dir, &keys, &manifest(&program, NOW - 86_400), &program);
    let kept = fetch(&from, "x86_64-unknown-linux-musl").unwrap();
    assert_eq!(kept, dir.path().join("home/programs/azproxy-x86_64-unknown-linux-musl"));
    assert_eq!(std::fs::read(&kept).unwrap(), program);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&kept).unwrap().permissions().mode() & 0o777, 0o755);
    }
    // The kept program is taken while the manifest names its SHA-256: the file of the source is not read again.
    std::fs::write(dir.path().join("source/azproxy/azproxy-server-x86_64-linux"), b"other bytes").unwrap();
    assert_eq!(std::fs::read(fetch(&from, "x86_64-unknown-linux-musl").unwrap()).unwrap(), program);
}

#[test]
fn a_manifest_of_another_key_or_a_program_that_does_not_match_keeps_nothing() {
    let dir = TempDir::new("azproxy-server-program");
    let (keys, other) = (release(), release());
    let program = b"\x7fELF a static program".to_vec();
    let mut from = source(&dir, &other, &manifest(&program, NOW), &program);
    from.release = Some(release_hex(&keys));
    let refused = fetch(&from, "x86_64-unknown-linux-musl").unwrap_err();
    assert_eq!(refused.code, "manifest");
    assert!(refused.message.contains("not signed by the release key"), "{}", refused.message);
    assert!(!from.cache.exists());

    let from = source(&dir, &keys, &manifest(&program, NOW), b"\x7fELF another program");
    let refused = fetch(&from, "x86_64-unknown-linux-musl").unwrap_err();
    assert!(refused.message.contains("the manifest says"), "{}", refused.message);
    assert!(!from.cache.join("azproxy-x86_64-unknown-linux-musl").exists());
}

#[test]
fn a_manifest_that_lists_no_program_for_the_server_or_a_build_without_a_release_key_says_so() {
    let dir = TempDir::new("azproxy-server-program");
    let keys = release();
    let program = b"\x7fELF".to_vec();
    let from = source(&dir, &keys, &manifest(&program, NOW), &program);
    assert_eq!(fetch(&from, "aarch64-unknown-linux-musl").unwrap_err().code, "no-server-build");
    assert_eq!(fetch(&from, "x86_64-unknown-linux-gnu").unwrap_err().code, "no-server-build");
    let without = ServerSource { release: None, ..from.clone() };
    assert_eq!(fetch(&without, "x86_64-unknown-linux-musl").unwrap_err().code, "no-release-key");
    let relative = ServerSource { base: "source".to_string(), ..from };
    assert_eq!(fetch(&relative, "x86_64-unknown-linux-musl").unwrap_err().code, "bad-source");
}

#[test]
fn the_checks_of_the_install_scripts_apply_to_the_manifest() {
    let program = b"\x7fELF".to_vec();
    let good = manifest(&program, NOW);
    assert_eq!(listed(&good, "server-x86_64-linux", NOW).unwrap(), Listed { name: "azproxy-server-x86_64-linux".to_string(), sha256: sha(&program), size: 4 });
    let old = manifest(&program, NOW - 401 * 86_400);
    assert!(listed(&old, "server-x86_64-linux", NOW).unwrap_err().message.contains("401 days ago"));
    let ahead = manifest(&program, NOW + 3 * 86_400);
    assert!(listed(&ahead, "server-x86_64-linux", NOW).unwrap_err().message.contains("in the future"));
    assert!(listed(&good.replace("program azproxy", "program azci"), "server-x86_64-linux", NOW).unwrap_err().message.contains("not the one of azproxy"));
    assert!(listed(&good.replace("issued", "made"), "server-x86_64-linux", NOW).unwrap_err().message.contains("no issued line"));
    assert!(listed(&good.replace("azlin-install-manifest 2", "azlin-install-manifest 9"), "server-x86_64-linux", NOW).is_err());
    assert!(listed(&good.replace("azproxy-server-x86_64-linux", "../azproxy"), "server-x86_64-linux", NOW).unwrap_err().message.contains("not a plain name"));
    let twice = format!("{good}file server-x86_64-linux again {} 4\n", sha(&program));
    assert!(listed(&twice, "server-x86_64-linux", NOW).unwrap_err().message.contains("more than once"));
    let level = good.replace(" 4\n", " 4 x86-64-v2\n");
    assert!(listed(&level, "server-x86_64-linux", NOW).unwrap_err().message.contains("words after the platform"));
    assert!(listed(&good.replace(&sha(&program), &"AB".repeat(32)), "server-x86_64-linux", NOW).unwrap_err().message.contains("hex digits"));
}

#[cfg(feature = "install")]
#[test]
fn install_fetches_the_program_when_none_is_beside_this_one() {
    let dir = TempDir::new("azproxy-server-program");
    let keys = release();
    let program = b"\x7fELF a static program".to_vec();
    let from = source(&dir, &keys, &manifest(&program, NOW), &program);
    let beside = dir.path().join("bin");
    std::fs::create_dir_all(&beside).unwrap();
    let found = crate::install::find_binary(None, Some(&beside), Some(&from), "x86_64-unknown-linux-musl").unwrap();
    assert_eq!(found, from.cache.join("azproxy-x86_64-unknown-linux-musl"));
    // A program beside this one wins, and nothing is fetched for it.
    std::fs::write(beside.join("azproxy-x86_64-unknown-linux-musl"), b"local").unwrap();
    assert_eq!(crate::install::find_binary(None, Some(&beside), Some(&from), "x86_64-unknown-linux-musl").unwrap(), beside.join("azproxy-x86_64-unknown-linux-musl"));
    // A build without the release key says what to build.
    let without = ServerSource { release: None, ..from };
    let refused = crate::install::find_binary(None, Some(&beside), Some(&without), "aarch64-unknown-linux-musl").unwrap_err();
    assert_eq!(refused.code, "no-binary");
}

#[test]
fn the_platform_of_a_server_program_is_named_for_the_manifest() {
    assert_eq!(platform_of("x86_64-unknown-linux-musl"), Some("server-x86_64-linux"));
    assert_eq!(platform_of("aarch64-unknown-linux-musl"), Some("server-aarch64-linux"));
    assert_eq!(platform_of("x86_64-apple-darwin"), None);
}

#[test]
fn a_release_has_the_proxy_and_the_runner_and_an_older_serial_is_refused() {
    let dir = TempDir::new("azproxy-server-program");
    let keys = release();
    let program = b"\x7fELF a static program".to_vec();
    let text = |serial: u32| manifest(&program, NOW).replace("serial 3", &format!("serial {serial}")) + &format!("file runner-x86_64-linux azproxy-runner-x86_64-linux {} 5\n", sha(b"azrun"));
    let from = source(&dir, &keys, &text(4), &program);
    std::fs::write(dir.path().join("source/azproxy/azproxy-runner-x86_64-linux"), b"azrun").unwrap();
    let found = newest(&from).unwrap();
    assert_eq!((found.version.as_str(), found.serial), ("0.1.0", 4));
    let kept = super::program(&from, &found, Part::Runner, TRIPLES[0]).unwrap();
    assert_eq!((std::fs::read(&kept).unwrap(), kept.file_name().unwrap().to_str().unwrap()), (b"azrun".to_vec(), "azrun-x86_64-unknown-linux-musl"));
    assert_eq!(super::program(&from, &found, Part::Runner, TRIPLES[1]).unwrap_err().code, "no-server-build");
    source(&dir, &keys, &text(3), &program);
    assert_eq!(newest(&from).unwrap_err().code, "manifest-older");
}

#[test]
fn a_release_says_which_program_can_bring_a_server_to_it() {
    let text = |more: &str| manifest(b"x", NOW) + more;
    let any = parse_release(&text(""), NOW).unwrap();
    assert_eq!((any.needs_newer(), any.workspace), (false, None));
    let same = parse_release(&text(&format!("needs-client {CLIENT_LEVEL}\nazworkspace 0.2.0\n")), NOW).unwrap();
    assert_eq!((same.needs_newer(), same.workspace.as_deref()), (false, Some("0.2.0")));
    for later in [format!("{}", CLIENT_LEVEL + 1), "two".to_string()] {
        assert!(parse_release(&text(&format!("needs-client {later}\n")), NOW).unwrap().needs_newer());
    }
}

/// Finding 7 of the review of 22 December: an install and the update of one server took a manifest that the update of a network refused.
#[test]
fn an_install_takes_no_release_that_an_update_refuses() {
    let dir = TempDir::new("azproxy-server-program");
    let keys = release();
    let program = b"\x7fELF".to_vec();
    let text = manifest(&program, NOW);
    newest(&source(&dir, &keys, &text.replace("serial 3", "serial 9"), &program)).unwrap();
    let older = source(&dir, &keys, &text, &program);
    assert_eq!(fetch(&older, "x86_64-unknown-linux-musl").unwrap_err().code, "manifest-older");
    let ahead = source(&dir, &keys, &text.replace("serial 3", &format!("serial 9\nneeds-client {}", CLIENT_LEVEL + 1)), &program);
    assert_eq!(fetch(&ahead, "x86_64-unknown-linux-musl").unwrap_err().code, "needs-newer");
    assert!(!ahead.cache.join("azproxy-x86_64-unknown-linux-musl").exists());
}

/// A release that mends a hole says so in its signed manifest: the watch of a server with an older program finds it there, and the release is read as before.
#[test]
fn the_holes_that_a_release_mends_stand_in_its_signed_manifest() {
    let dir = TempDir::new("azproxy-manifest-holes");
    let text = format!("{}hole AZ-1 high - 0.1.0 A page could read a file.\n", manifest(b"program", NOW));
    let (release, signed) = newest_text(&source(&dir, &release(), &text, b"program")).unwrap();
    assert_eq!((release.version.as_str(), release.files.len()), ("0.1.0", 1));
    let holes = |version| azlin_watch::holes::of_manifest(&signed, version).into_iter().map(|hole| (hole.id, hole.mended)).collect::<Vec<_>>();
    assert_eq!(holes("0.0.9"), [("AZ-1".to_string(), Some("0.1.0".to_string()))]);
    assert_eq!(holes("0.1.0"), []);
}

#[test]
fn php_for_browsers_comes_from_the_signed_release_and_from_nowhere_else() {
    let dir = TempDir::new("azproxy-php-browser");
    let keys = release();
    let php = b"azlin-php-browser 1 and more".to_vec();
    let text = format!("{}file package-php-browser azproxy-package-php-browser {} {}\n", manifest(b"p", NOW), sha(&php), php.len());
    let from = source(&dir, &keys, &text, b"p");
    let there = dir.path().join("source/azproxy/azproxy-package-php-browser");
    std::fs::write(&there, b"azlin-php-browser 1 and evil").unwrap();
    assert!(php_for_browsers(&from).unwrap_err().message.contains("the manifest says"));
    assert!(!from.cache.join("php-browser").exists());
    std::fs::write(&there, &php).unwrap();
    assert_eq!(php_for_browsers(&from).unwrap(), Some(php.clone()));
    // the kept file is taken without the source, and a kept one that was changed is fetched again
    std::fs::write(&there, b"other").unwrap();
    assert_eq!(php_for_browsers(&from).unwrap(), Some(php.clone()));
    std::fs::write(&there, &php).unwrap();
    std::fs::write(from.cache.join("php-browser"), b"changed").unwrap();
    assert_eq!(php_for_browsers(&from).unwrap(), Some(php));
    let other = ServerSource { release: Some(release_hex(&release())), ..from };
    assert!(php_for_browsers(&other).unwrap_err().message.contains("not signed by the release key"));

    let dir = TempDir::new("azproxy-php-browser-none");
    assert_eq!(php_for_browsers(&source(&dir, &keys, &manifest(b"p", NOW), b"p")).unwrap(), None);
}

#[test]
fn the_root_program_comes_from_the_signed_release_for_the_processor_of_the_server() {
    let dir = TempDir::new("azproxy-root-program");
    let keys = release();
    let program = b"\x7fELF for the orders of the owner".to_vec();
    let text = format!("{}file root-x86_64-linux azproxy-root-x86_64-linux {} {}\n", manifest(b"p", NOW), sha(&program), program.len());
    let from = source(&dir, &keys, &text, b"p");
    let there = dir.path().join("source/azproxy/azproxy-root-x86_64-linux");
    let mut other = program.clone();
    other[8] ^= 1;
    std::fs::write(&there, &other).unwrap();
    assert!(root_program(&from, TRIPLES[0]).unwrap_err().message.contains("the manifest says"));
    std::fs::write(&there, &program).unwrap();
    assert_eq!(root_program(&from, TRIPLES[0]).unwrap(), program);
    // a kept file that something changed is not brought to a server: it is fetched again
    std::fs::write(from.cache.join("azlin-root-x86_64-unknown-linux-musl"), &other).unwrap();
    assert_eq!(root_program(&from, TRIPLES[0]).unwrap(), program);
    let none = root_program(&from, TRIPLES[1]).unwrap_err();
    assert_eq!(none.code, "no-server-build");
    assert!(none.message.contains("root-aarch64-linux"), "{}", none.message);
    // it is no part of what an update of azproxy brings
    assert!(newest(&from).unwrap().files.iter().all(|(part, _, _)| *part == Part::Proxy));
}

#[test]
fn a_kept_file_that_changes_before_it_is_read_again_is_refused() {
    let dir = TempDir::new("azproxy-php-browser-again");
    let kept = dir.path().join("php-browser");
    let file = Listed { name: "php-browser".to_string(), sha256: sha(b"good"), size: 4 };
    std::fs::write(&kept, b"good").unwrap();
    assert_eq!(read_again(&kept, &file).unwrap(), b"good");
    std::fs::write(&kept, b"evil").unwrap();
    assert_eq!(read_again(&kept, &file).unwrap_err().code, "program-changed");
}

#[test]
fn a_runtime_that_the_manifest_says_is_too_large_is_not_fetched() {
    let dir = TempDir::new("azproxy-php-browser-large");
    let keys = release();
    let text = format!("{}file package-php-browser azproxy-package-php-browser {} {}\n", manifest(b"p", NOW), sha(b"x"), KIT_MAX_BYTES + 1);
    let refused = php_for_browsers(&source(&dir, &keys, &text, b"p")).unwrap_err();
    assert!(refused.message.contains("more than the runtime can have"), "{}", refused.message);
}
