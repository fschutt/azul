//! What the text of this crate has to hold: few dependencies, no panic, no clock, no disk, no network, no random numbers.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The keys of one part of the manifest, for example of `[dependencies]`.
fn keys_of(manifest: &str, part: &str) -> BTreeSet<String> {
    manifest
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != part)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, _)| key.trim().to_string())
        .collect()
}

/// The files of `src/`, without the tests beside them.
fn sources() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(root().join("src")).expect("the folder src") {
        let entry = entry.expect("an entry of the folder");
        let name = entry.file_name().to_string_lossy().to_string();
        assert!(name.ends_with(".rs"), "{name} is no source file");
        if !name.ends_with("_test.rs") {
            let text = fs::read_to_string(entry.path()).expect("a source file");
            out.push((name, text));
        }
    }
    out.sort();
    out
}

/// A crate that reads what a stranger shows has few others under it.
#[test]
fn the_dependencies_are_these() {
    let manifest = fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml");
    let set = |names: &[&str]| -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    };
    assert_eq!(
        keys_of(&manifest, "[dependencies]"),
        set(&["azlin-seams", "azlin-regbase", "base64", "thiserror"])
    );
    for part in ["[dev-dependencies]", "[build-dependencies]", "[features]"] {
        assert_eq!(keys_of(&manifest, part), set(&[]), "{part}");
    }
    assert!(!root().join("build.rs").exists());
}

#[test]
fn the_crate_forbids_unsafe_code_and_every_way_to_panic() {
    let lib = fs::read_to_string(root().join("src/lib.rs")).expect("src/lib.rs");
    assert!(lib.contains("#![forbid(unsafe_code)]"));
    assert!(lib.contains("#![warn(missing_docs)]"));
    for lint in [
        "clippy::unwrap_used",
        "clippy::expect_used",
        "clippy::panic",
        "clippy::unreachable",
        "clippy::todo",
        "clippy::unimplemented",
        "clippy::indexing_slicing",
    ] {
        assert!(lib.contains(lint), "src/lib.rs does not name {lint}");
    }
}

/// Words that have no place in this crate: ways to panic, values made up where one is missing, and everything outside of the program.
const NOT_HERE: &[&str] = &[
    ".unwrap()",
    ".expect(",
    "panic!",
    "unreachable!",
    "todo!",
    "unimplemented!",
    "unwrap_or_default",
    ".ok()",
    "let _ =",
    "println!",
    "dbg!",
    "std::fs",
    "std::net",
    "std::thread",
    "std::process",
    "std::io",
    "std::env",
    "std::time",
    "SystemTime",
    "Instant",
    "rand::",
    "getrandom",
];

#[test]
fn no_source_file_panics_or_asks_the_outside_world() {
    let sources = sources();
    let names: Vec<&str> = sources.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["join_code.rs", "lib.rs", "phrase.rs", "squares.rs"]);
    for (name, text) in &sources {
        for (at, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for word in NOT_HERE {
                assert!(
                    !line.contains(word),
                    "src/{name}, line {}: `{word}` in: {line}",
                    at + 1
                );
            }
        }
    }
}

/// Every public item names the section of the plan and who calls it.
#[test]
fn every_public_item_names_its_section_and_its_caller() {
    for (name, text) in sources() {
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let item = line.starts_with("pub ")
                && !line.starts_with("pub use ")
                && !line.starts_with("pub mod ");
            if !item {
                continue;
            }
            let doc: String = lines[..at]
                .iter()
                .rev()
                .take_while(|line| line.starts_with("///") || line.starts_with("#["))
                .copied()
                .collect();
            for word in ["planning/architecture.md section ", "Caller:"] {
                assert!(doc.contains(word), "src/{name}: `{line}` without `{word}`");
            }
        }
    }
}
