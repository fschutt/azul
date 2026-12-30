//! C9: no file is left out of the build. Every file under `src/` is declared by the module file above it (`lib.rs`, or the
//! `mod.rs` of its folder), and every `mod` line has its file. The fuzz project declares a target for every target file and
//! no entry without one.
//!
//! *Example.* Somebody writes `src/strong/quorum.rs` and forgets the line `mod quorum;`: no build reads the file, and no
//! test in it runs. This test names it.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The module names a source file declares with `mod x;`, `pub mod x;` or `pub(crate) mod x;`
/// (attributes on the line before are ignored; comments are skipped).
fn declared_modules(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("//") {
            continue;
        }
        let t = match t.strip_prefix("pub(crate) ") {
            Some(rest) => rest,
            None => t.strip_prefix("pub ").unwrap_or(t),
        };
        if let Some(rest) = t.strip_prefix("mod ") {
            if let Some(name) = rest.strip_suffix(';') {
                let name = name.trim();
                if !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                {
                    names.insert(name.to_string());
                }
            }
        }
    }
    names
}

/// The modules a folder holds as files and sub-folders, apart from the module file itself.
fn modules_on_disk(dir: &Path, module_file: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir).expect("a folder under src") {
        let entry = entry.expect("a directory entry");
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.') {
            continue; // `.DS_Store` and the like are no modules
        }
        if path.is_dir() {
            assert!(
                path.join("mod.rs").is_file(),
                "{} is a folder without a mod.rs: a module folder holds its mod.rs",
                path.display()
            );
            names.insert(file_name);
        } else {
            assert!(
                file_name.ends_with(".rs"),
                "{}: only .rs files live under src",
                path.display()
            );
            if file_name != module_file {
                names.insert(file_name.trim_end_matches(".rs").to_string());
            }
        }
    }
    names
}

/// Checks one folder and, recursively, its sub-folders.
fn check_folder(dir: &Path, module_file: &str) {
    let text = fs::read_to_string(dir.join(module_file)).expect("the module file of the folder");
    let declared = declared_modules(&text);
    let on_disk = modules_on_disk(dir, module_file);
    let orphans: Vec<_> = on_disk.difference(&declared).collect();
    let missing: Vec<_> = declared.difference(&on_disk).collect();
    assert!(
        orphans.is_empty(),
        "{}: files that no `mod` line declares (an orphan no build compiles): {orphans:?}",
        dir.display()
    );
    assert!(
        missing.is_empty(),
        "{}: `mod` lines without their file: {missing:?}",
        dir.display()
    );
    for name in &on_disk {
        let sub = dir.join(name);
        if sub.is_dir() {
            check_folder(&sub, "mod.rs");
        }
    }
}

#[test]
fn c9_every_source_file_is_part_of_the_library() {
    let src = crate_root().join("src");
    check_folder(&src, "lib.rs");

    let lib = fs::read_to_string(src.join("lib.rs")).expect("src/lib.rs");
    assert!(lib.contains("#![forbid(unsafe_code)]"));
    // The check above compares two lists. That neither of them is empty shows here.
    let declared = declared_modules(&lib);
    for name in ["derive", "error", "ids", "seam", "secret", "sign", "strong"] {
        assert!(declared.contains(name), "lib.rs does not declare {name}");
    }
}

#[test]
fn c9_the_fuzz_project_declares_a_target_for_every_target_file() {
    let manifest =
        fs::read_to_string(crate_root().join("fuzz/Cargo.toml")).expect("fuzz/Cargo.toml");
    let mut bins = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in manifest.lines() {
        let t = line.trim();
        if t == "[[bin]]" {
            if let Some(done) = current.take() {
                bins.push(done);
            }
            current = Some((String::new(), String::new()));
        } else if let Some((name, path)) = current.as_mut() {
            if let Some(v) = t.strip_prefix("name = ") {
                *name = v.trim_matches('"').to_string();
            } else if let Some(v) = t.strip_prefix("path = ") {
                *path = v.trim_matches('"').to_string();
            }
        }
    }
    if let Some(done) = current.take() {
        bins.push(done);
    }
    // The parsers of the crate, in the manifest's order. A target file and its `[[bin]]` come together: cargo fuzz
    // refuses the whole project when an entry names no file, and a file with no entry is a target CI never builds.
    let all = ["envelope_decode", "contact_text", "id_text"];
    let targets = crate_root().join("fuzz/fuzz_targets");
    let mut files: Vec<String> = fs::read_dir(&targets)
        .expect("fuzz/fuzz_targets")
        .map(|entry| entry.expect("a file").file_name().into_string().expect("a name"))
        .filter(|name| !name.starts_with('.'))
        .collect();
    files.sort();
    let mut wanted: Vec<String> = all.iter().map(|name| format!("{name}.rs")).collect();
    wanted.sort();
    assert_eq!(files, wanted, "the target files");
    let declared: Vec<&str> = bins.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(declared, all, "the declared targets keep the parser order");
    for (name, path) in &bins {
        assert_eq!(path, &format!("fuzz_targets/{name}.rs"), "{name}");
    }
    // Its own workspace and lock, libfuzzer-sys 0.4, the crate under its features.
    assert!(
        manifest.contains("\n[workspace]\n"),
        "the fuzz project is its own workspace"
    );
    assert!(manifest.contains("libfuzzer-sys = \"0.4\""));
    assert!(manifest.contains("azlin-keys = { path = \"..\""));
    assert!(manifest.contains("cargo-fuzz = true"));
    let ignore = fs::read_to_string(crate_root().join("fuzz/.gitignore")).expect("fuzz/.gitignore");
    assert!(ignore.lines().any(|l| l == "Cargo.lock") && ignore.lines().any(|l| l == "corpus/"));
}
