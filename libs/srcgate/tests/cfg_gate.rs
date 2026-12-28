//! Gate: a `#[cfg(..)]` of the engine names a feature or a cfg that exists.
//!
//! `#[cfg(feature = "table_layout")]` in a crate whose `[features]` has no `table_layout` compiles: the code behind it
//! is off in every build, and a reader takes it for code that runs. The compiler finds such a name (the lint
//! `unexpected_cfgs`), but as a warning, and the three crates of the engine had switched that warning off. Four places
//! were dead this way in December 2026; one of them put the framebuffer of a window back after an image callback.
//!
//! So the crates below make the lint an error in their Cargo.toml. This gate holds the two halves of it: the entry is in
//! the Cargo.toml, and no Rust file of the crate lowers the lint again (`#![allow(unexpected_cfgs)]` wins over the entry).

use std::path::{Path, PathBuf};

use azul_srcgate::{code, idents, locate, workspace};

/// The crates that deny the lint, by folder. The list only grows.
const CRATES: &[&str] = &["core", "layout", "dll"];

const LINT: &str = "unexpected_cfgs";

/// How the `[lints.rust]` table of a Cargo.toml sets the lint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    /// An error of the build.
    Denied,
    /// Written down, and not as an error.
    Lower,
    NotSet,
}

/// The level of the lint in the text of a Cargo.toml. An entry is one line, `unexpected_cfgs = "deny"` or
/// `unexpected_cfgs = { level = "deny", .. }`.
fn level(manifest: &str) -> Level {
    let mut in_table = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_table = line == "[lints.rust]";
            continue;
        }
        let Some(value) = line.strip_prefix(LINT).map(|rest| rest.trim_start_matches([' ', '='])) else {
            continue;
        };
        if !in_table {
            continue;
        }
        let set = value.strip_prefix("{ level = ").unwrap_or(value);
        return if set.starts_with("\"deny\"") || set.starts_with("\"forbid\"") {
            Level::Denied
        } else {
            Level::Lower
        };
    }
    Level::NotSet
}

/// The lines of a Rust file that name the lint. It has no reason to: the level is in the Cargo.toml.
fn named_in(text: &str) -> Vec<usize> {
    idents(&locate(&code(text)), LINT)
}

/// The Rust files under a folder.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn a_cfg_with_an_unknown_name_is_an_error_in_the_crates_of_the_engine() {
    let mut wrong = Vec::new();
    for name in CRATES {
        let manifest = workspace().join(name).join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest).unwrap_or_else(|e| panic!("{}: {e}", manifest.display()));
        match level(&text) {
            Level::Denied => {}
            Level::Lower => wrong.push(format!("{name}/Cargo.toml sets {LINT} lower than \"deny\"")),
            Level::NotSet => wrong.push(format!("{name}/Cargo.toml has no {LINT} = \"deny\" under [lints.rust]")),
        }
        let mut files = Vec::new();
        rust_files(&workspace().join(name).join("src"), &mut files);
        assert!(files.len() >= 20, "{name}/src: only {} Rust files read", files.len());
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            for line in named_in(&text) {
                wrong.push(format!("{}:{line} names {LINT}: the level belongs into the Cargo.toml", file.display()));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_gate_tells_an_error_from_a_warning_and_from_no_entry() {
    assert_eq!(level("[lints.rust]\nunexpected_cfgs = \"deny\"\n"), Level::Denied);
    assert_eq!(
        level("[lints.rust]\nunexpected_cfgs = { level = \"deny\", check-cfg = [\"cfg(a)\"] }\n"),
        Level::Denied
    );
    assert_eq!(level("[lints.rust]\nunexpected_cfgs = \"allow\"\n"), Level::Lower);
    assert_eq!(level("[lints.rust]\nunexpected_cfgs = { level = \"warn\", check-cfg = [] }\n"), Level::Lower);
    assert_eq!(level("[features]\nunexpected_cfgs = [\"deny\"]\n"), Level::NotSet, "another table");
    assert_eq!(level("[lints.rust]\n# unexpected_cfgs = \"deny\"\n"), Level::NotSet, "a comment");

    assert_eq!(named_in("#![allow(dead_code,\n    unexpected_cfgs)]\n"), [2]);
    assert_eq!(named_in("// unexpected_cfgs\nfn a() {}\n"), Vec::<usize>::new());
}
