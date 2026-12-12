//! Three guards on who may write what.
//!
//! The classic envelope (algorithm 1 and 2, signed CBOR) stays in this crate for the readers and for
//! the tests that pin its bytes. Nobody outside this crate names it. The strong lane never calls a
//! classic writer. The classic writers are built only for tests: a build without the feature
//! `test-support` has none of them (crypto audit 2026-12-09, rows CRYPTO-30 and 31).

use std::fs;
use std::path::{Path, PathBuf};

/// The modules of the classic envelope and of the classic key hierarchy.
const CLASSIC_PATHS: [&str; 5] = [
    "azlin_keys::envelope",
    "azlin_keys::member",
    "azlin_keys::group",
    "azlin_keys::space",
    "azlin_keys::recovery",
];

/// The functions and types that write a classic envelope.
const CLASSIC_WRITERS: [&str; 5] = [
    "wrap_x25519",
    "wrap_hybrid",
    "seal_with_key",
    "RecipientX25519",
    "RecipientHybrid",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
fn no_crate_outside_this_one_names_the_classic_envelope() {
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize().unwrap();
    let mut crates = 0usize;
    for entry in ["apps", "libs", "examples"].iter().flat_map(|top| fs::read_dir(examples_dir().join("..").join(top)).into_iter().flatten()).flatten() {
        let root = entry.path();
        if !root.join("Cargo.toml").is_file() || root.canonicalize().unwrap() == own {
            continue;
        }
        crates += 1;
        let mut files = Vec::new();
        rust_files(&root, &mut files);
        for file in files {
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            for needle in CLASSIC_PATHS.iter().chain(CLASSIC_WRITERS.iter()) {
                assert!(
                    !text.contains(needle),
                    "{} names `{needle}`: a dependent uses ids, `Secret`, `Entropy`, `sign` and \
                     `SpaceChainView`, and the strong lane for envelopes",
                    file.display()
                );
            }
        }
    }
    assert!(crates > 10, "the scan found {crates} sibling crates: has the layout changed?");
}

#[test]
fn the_strong_lane_calls_no_classic_writer() {
    let mut files = Vec::new();
    rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/strong"), &mut files);
    let mut checked = 0usize;
    for file in files {
        // This file lists the names, so it is the one file that is not scanned.
        if file.file_name().is_some_and(|f| f == "guard_test.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for (n, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for needle in CLASSIC_WRITERS {
                assert!(
                    !line.contains(needle),
                    "{} line {}: the strong lane names the classic writer `{needle}`",
                    file.display(),
                    n + 1
                );
            }
        }
        checked += 1;
    }
    assert!(checked >= 4, "the scan found {checked} files in src/strong");
}

/// The line that keeps a retired writer out of every build but a test build.
const TEST_ONLY: &str = "#[cfg(any(test, feature = \"test-support\"))]";

/// The retired writers: the file and the start of the definition. A function with two builds, one
/// with the feature `pq` and one without, appears once and is checked at every definition.
static RETIRED: [(&str, &str); 10] = [
    ("src/envelope/x25519.rs", "pub fn wrap_x25519("),
    ("src/envelope/hybrid.rs", "pub fn wrap_hybrid("),
    ("src/envelope/opening.rs", "pub fn seal_with_key("),
    ("src/member.rs", "pub fn wrap_member_key_to_device("),
    ("src/group.rs", "pub fn wrap_group_key_to_member("),
    ("src/space.rs", "pub fn wrap_space_key("),
    ("src/space.rs", "pub fn chain_wrap("),
    ("src/recovery/sealed.rs", "pub fn seal_share_to_contact("),
    ("src/recovery/passphrase.rs", "pub fn wrap_with_code<"),
    ("src/recovery/passphrase.rs", "pub(crate) fn wrap_code_with_params("),
];

#[test]
fn the_classic_writers_are_built_only_for_tests() {
    let mut found = 0usize;
    for (file, definition) in RETIRED.iter() {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let mut here = 0usize;
        for (n, line) in lines.iter().enumerate() {
            if !line.trim_start().starts_with(definition) {
                continue;
            }
            here += 1;
            // The doc comment and the attributes above the definition.
            let mut gated = false;
            for above in lines[..n].iter().rev() {
                let above = above.trim();
                if above.starts_with("///") {
                    continue;
                }
                if !above.starts_with("#[") {
                    break;
                }
                gated |= above == TEST_ONLY;
            }
            assert!(gated, "{file} line {}: `{definition}` is not built only for tests", n + 1);
        }
        assert!(here >= 1, "{file}: `{definition}` was not found: was it renamed?");
        found += here;
    }
    assert!(found >= RETIRED.len(), "the scan found {found} definitions");
}
