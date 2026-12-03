//! No test of the tree is ignored: an ignored test is a decision to stop looking, and a test
//! that does not run checks nothing. A test that is red is fixed in the code or in the test; a
//! test that needs a display, a network or a person is made hermetic (the headless backend, a
//! fake, a planted tree) or removed; a dump or a measurement is a tool, not a test.
//!
//! The first test that was ignored here (`an_incremental_cpu_frame_matches_a_full_redraw`: 261
//! pixels at 1x, found by a seed sweep) was a correct finding, and the list of such tests grew
//! to over a hundred, most of them tests that had never been run again. This gate replaces that
//! list: it reads every `.rs` file of the workspace (`core`, `css`, `layout`, `dll`, `doc`,
//! `webrender`, `examples`, ... but not `target` or `third_party`) and fails on an attribute
//! that ignores a test, by file and line.
//!
//! It reads files, not the crate: it keeps working whatever the layout API does, and a
//! directory or a file it cannot read fails it by name - an unread file is not a file with
//! nothing ignored in it. A line is an attribute when, trimmed, it begins with the attribute
//! (a comment, a doc line and a string that talks about one are none), so this file can say
//! the word in a sentence.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The directories that hold no sources of ours.
const SKIPPED_DIRS: &[&str] = &["target", ".git", "node_modules", "third_party"];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crate sits in the workspace")
        .to_path_buf()
}

/// Every `.rs` file below `dir`, from the workspace root, `/`-separated. A directory or a file
/// that cannot be read fails the walk by name.
fn rust_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()));
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry
            .file_type()
            .unwrap_or_else(|e| panic!("cannot stat {}: {e}", path.display()));
        if kind.is_dir() {
            if !SKIPPED_DIRS.contains(&name.as_str()) {
                rust_files(root, &path, out);
            }
        } else if name.ends_with(".rs") {
            let relative = path
                .strip_prefix(root)
                .expect("below the root")
                .to_string_lossy()
                .replace('\\', "/");
            out.push(relative);
        }
    }
}

/// A line that ignores a test: the attribute itself (spelled in two pieces, so that this file
/// holds none), or `cfg_attr` that adds it on some condition (`cfg_attr(windows, ignore)`
/// ignores the test on Windows). One condition is let off: `miri`. Miri is an interpreter that
/// cannot `dlopen` a library or start a child process, and a test that does is not run by
/// `cargo miri test` - it is run by every other `cargo test`.
fn ignores_a_test(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with(&["#[", "ignore"].concat())
        || (line.starts_with("#[cfg_attr(")
            && line.contains(", ignore")
            && !line.starts_with("#[cfg_attr(miri, "))
}

/// Every ignored test of the workspace: `(file, line)`.
fn ignored_tests_found() -> Vec<(String, usize)> {
    let root = workspace_root();
    let mut files = Vec::new();
    rust_files(&root, &root, &mut files);
    files.sort();
    assert!(
        files.len() > 1000,
        "the scan read {} files: the wrong place ({})",
        files.len(),
        root.display()
    );
    let mut found = Vec::new();
    for file in &files {
        // (bytes, read as lossy text: a source with a byte that is no UTF-8 is still read, not skipped)
        let bytes = fs::read(root.join(file)).unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
        let source = String::from_utf8_lossy(&bytes);
        // (the search of the standard library is fast even in a debug build; the lines of a
        // hundred megabytes of sources are not)
        if !source.contains("ignore") {
            continue;
        }
        for (at, line) in source.lines().enumerate() {
            if ignores_a_test(line) {
                found.push((file.clone(), at + 1));
            }
        }
    }
    found
}

#[test]
fn no_test_of_the_tree_is_ignored() {
    let found = ignored_tests_found();
    let lines: Vec<String> = found
        .iter()
        .map(|(file, line)| format!("  {file}:{line}"))
        .collect();
    assert!(
        lines.is_empty(),
        "tests that are ignored - fix the test, fix the code, make the test hermetic or remove \
         it (a measurement or a dump is a tool, not a test):\n{}",
        lines.join("\n")
    );
}

/// The reader on planted lines: an attribute is found, a comment, a doc line and a sentence are
/// not.
#[test]
fn the_reader_finds_the_attribute_and_not_the_talk_about_it() {
    let attribute = ["#[", "ignore"].concat();
    assert!(ignores_a_test(&format!("{attribute}]")));
    assert!(ignores_a_test(&format!("    {attribute} = \"why\"]")));
    assert!(ignores_a_test("#[cfg_attr(windows, ignore)]"));
    assert!(!ignores_a_test(
        "#[cfg_attr(miri, ignore)] // Miri cannot dlopen"
    ));
    assert!(!ignores_a_test(&format!("/// not {attribute}]")));
    assert!(!ignores_a_test(&format!("// {attribute}]")));
    assert!(!ignores_a_test(&format!("let s = \"{attribute}]\";")));
    assert!(!ignores_a_test("#[cfg_attr(windows, inline)]"));
    assert!(!ignores_a_test("#[test]"));
}
