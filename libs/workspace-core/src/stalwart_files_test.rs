use super::*;

const X86: &str = "x86_64-unknown-linux-musl";
const ARM: &str = "aarch64-unknown-linux-musl";

#[test]
fn the_default_release_has_a_sound_file_for_every_cpu_of_the_install() {
    let files = pinned();
    for triple in [X86, ARM] {
        let server = find(&files, DEFAULT_STALWART, triple).unwrap();
        assert_eq!(server.addresses, [format!("https://github.com/stalwartlabs/stalwart/releases/download/{DEFAULT_STALWART}/stalwart-{triple}.tar.gz")]);
    }
    let hashes: std::collections::HashSet<String> = files.into_iter().map(|f| f.sha256).collect();
    assert_eq!(hashes.len(), 2, "two files, two hashes");
}

#[test]
fn a_release_or_a_cpu_without_a_checked_file_has_none() {
    let mut files = pinned();
    assert_eq!(find(&files, "v1.2.4", X86), None);
    // the right version for another CPU is no file for this one
    files.retain(|f| f.triple == ARM);
    assert!(find(&files, DEFAULT_STALWART, ARM).is_some() && find(&files, DEFAULT_STALWART, X86).is_none());
}

#[test]
fn an_entry_that_is_not_whole_is_no_entry() {
    let good = ReleaseFile::published("v1.3.2", X86, &"a".repeat(64), 10);
    assert!(good.is_sound());
    let with = |change: &dyn Fn(&mut ReleaseFile)| {
        let mut file = good.clone();
        change(&mut file);
        find(&[file], "v1.3.2", X86).is_some()
    };
    assert!(with(&|_| {}));
    assert!(!with(&|f| f.sha256 = String::new()));
    assert!(!with(&|f| f.sha256 = "A".repeat(64)), "upper case never equals what sha256sum prints");
    assert!(!with(&|f| f.sha256 = "a".repeat(63)));
    assert!(!with(&|f| f.size = 0));
    assert!(!with(&|f| f.size = MAX_FILE_BYTES + 1));
    assert!(!with(&|f| f.addresses.clear()));
    for address in ["http://github.com/x", "https://github.com/x y", "https://github.com/$(id)", "https://github.com/'", "file:///etc/passwd"] {
        assert!(!with(&|f| f.addresses = vec![address.to_string()]), "{address}");
    }
    assert!(!with(&|f| f.addresses = vec!["https://a.example/x".to_string(); MAX_ADDRESSES + 1]));
}

#[test]
fn the_setup_of_the_test_server_takes_the_same_files() {
    // scripts/ci/stalwart_setup.py starts the server of the mail tests: it must be the version people get
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/ci/stalwart_setup.py");
    let text = std::fs::read_to_string(path).unwrap();
    for file in &pinned() {
        assert!(text.contains(&format!("'{}'", file.version)), "{} is not in {path}", file.version);
        assert!(text.contains(&format!("'{}'", file.sha256)), "the hash of {} is not in {path}", file.addresses[0]);
    }
}
