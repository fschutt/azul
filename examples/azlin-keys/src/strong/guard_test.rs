//! Two guards on who may write what.
//!
//! The classic envelope (algorithm 1 and 2, signed CBOR) stays in this crate for the readers and for
//! the tests that pin its bytes. Nobody outside this crate names it. The strong lane never calls a
//! classic writer.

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
    for entry in fs::read_dir(examples_dir()).unwrap().flatten() {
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
