use std::{fs, path::{Path, PathBuf}};

use super::*;

const SHA: &str = "d97f6cf3dcda8aac8401ffc168b0e6b6debb387a10816752e40e4bc88de33fa2";

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-nodejs-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder
}

/// A manifest with the row `node22` made from the given fields.
fn manifest(file: &str, url: &str, sha: &str) -> String {
    format!(r#"{{"node22": {{"version": "22.24.0", "floor": 22, "linux_amd64_file": "{file}", "linux_amd64_url": "{url}", "linux_amd64_sha256": "{sha}"}}}}"#)
}

#[test]
fn the_manifest_pins_the_archive_of_node_22_24_0_for_linux_x86_64() {
    let pin = pin_of(crate::runtime::MANIFEST, "linux_amd64").unwrap();
    assert_eq!(pin.version, "22.24.0");
    assert_eq!(pin.floor, 22);
    assert_eq!(pin.file, "node-v22.24.0-linux-x64.tar.xz");
    assert_eq!(pin.url, "https://nodejs.org/dist/v22.24.0/node-v22.24.0-linux-x64.tar.xz");
    assert_eq!(pin.sha256, SHA);
    assert_eq!(pin.top(), "node-v22.24.0-linux-x64");
    assert_eq!(pin.program(Path::new("/store")), Path::new("/store/node22/node-v22.24.0-linux-x64/bin/node"));
    assert_eq!(platform_key("linux", "x86_64"), Some("linux_amd64"));
    for (os, arch) in [("linux", "aarch64"), ("macos", "aarch64"), ("macos", "x86_64"), ("windows", "x86_64")] {
        assert_eq!(platform_key(os, arch), None, "{os} {arch}");
    }
    assert!(pin_of(crate::runtime::MANIFEST, "linux_aarch64").unwrap_err().contains("linux_aarch64_file is missing"));
}

#[test]
fn a_pin_is_an_archive_of_nodejs_org_with_a_plain_file_name_and_a_sha256_in_lower_case_hex() {
    let url = "https://nodejs.org/dist/v22.24.0/node-v22.24.0-linux-x64.tar.xz";
    let file = "node-v22.24.0-linux-x64.tar.xz";
    assert!(pin_of(&manifest(file, url, SHA), "linux_amd64").is_ok());
    let other_host = "https://example.org/dist/v22.24.0/node-v22.24.0-linux-x64.tar.xz";
    let other_file = "https://nodejs.org/dist/v22.24.0/node-v22.24.0-linux-arm64.tar.xz";
    for (file, url, sha, said) in [
        (file, other_host, SHA, "an address of https://nodejs.org/dist/ that ends in the file name"),
        (file, other_file, SHA, "an address of https://nodejs.org/dist/ that ends in the file name"),
        ("../node.tar.xz", url, SHA, "a file name that ends in .tar.xz"),
        ("node.tar.gz", url, SHA, "a file name that ends in .tar.xz"),
        (file, url, &SHA.to_uppercase(), "64 lower-case hex digits"),
        (file, url, &SHA[1..], "64 lower-case hex digits"),
    ] {
        let why = pin_of(&manifest(file, url, sha), "linux_amd64").unwrap_err();
        assert!(why.contains(said), "{file} {url} {sha}: {why}");
    }
    assert!(pin_of("{}", "linux_amd64").unwrap_err().contains("the row node22 is missing"));
    assert!(pin_of("[", "linux_amd64").unwrap_err().starts_with("tools.json: "));
}

#[test]
fn the_answer_of_node_version_is_ready_at_the_floor_old_below_it_and_unclear_when_it_holds_no_version() {
    assert_eq!(version_of("v22.24.0\n"), Some([22, 24, 0]));
    assert_eq!(version_of("22.24.0"), Some([22, 24, 0]));
    assert_eq!(version_of("v24.0.0-nightly20261201abc"), Some([24, 0, 0]));
    assert_eq!(version_of("v22.24"), None);
    assert_eq!(version_of("v22.24.0.1"), None);
    assert_eq!(version_of("node: command found"), None);
    assert_eq!(judge("v22.24.0\n", 22), Seen::Ready("v22.24.0".to_string()));
    assert_eq!(judge("v22.0.0", 22), Seen::Ready("v22.0.0".to_string()));
    assert_eq!(judge("v23.1.0", 22), Seen::Ready("v23.1.0".to_string()));
    assert_eq!(judge("v18.19.1\n", 22), Seen::Old("v18.19.1".to_string()));
    assert_eq!(judge("v21.99.99", 22), Seen::Old("v21.99.99".to_string()));
    assert_eq!(judge("a message", 22), Seen::Unclear("a message".to_string()));
    assert_eq!(judge(&"x".repeat(500), 22), Seen::Unclear("x".repeat(80)));
}

#[test]
fn a_folder_holds_the_pinned_archive_when_its_digest_file_names_the_pin_and_the_program_is_there() {
    let pin = pin_of(crate::runtime::MANIFEST, "linux_amd64").unwrap();
    let store = folder("own");
    let program = pin.program(&store);
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    assert!(!own_copy_is_pinned(&store, &pin), "the folder is empty");
    fs::write(store.join(FOLDER).join(DIGEST_FILE), format!("{SHA}  {}\n", pin.file)).unwrap();
    assert!(!own_copy_is_pinned(&store, &pin), "the digest is there and the program is missing");
    fs::write(&program, "program").unwrap();
    assert!(own_copy_is_pinned(&store, &pin));
    fs::write(store.join(FOLDER).join(DIGEST_FILE), format!("{}  {}\n", "0".repeat(64), pin.file)).unwrap();
    assert!(!own_copy_is_pinned(&store, &pin), "another digest is another archive");
}
