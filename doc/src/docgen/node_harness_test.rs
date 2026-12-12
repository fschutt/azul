//! Scripts of the site that run under node, for the tests that need the objects of a browser.
//!
//! A harness is a `.js` file next to the sources of `docgen`. It gets the scripts it runs in the
//! environment, checks what it must and prints `ok <number of checks>`. It ends the process with a
//! message when a check fails.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// `node`, if the machine has it. `AZ_REQUIRE_NODE=1` turns a missing node into a failure.
pub(crate) fn node() -> Option<()> {
    if Command::new("node").arg("--version").output().is_ok() {
        return Some(());
    }
    assert!(
        std::env::var_os("AZ_REQUIRE_NODE").is_none(),
        "AZ_REQUIRE_NODE is set and node does not start"
    );
    eprintln!("SKIPPED: node is not on this machine; the structure tests above still ran");
    None
}

/// The file `name` of `doc/templates`.
pub(crate) fn template(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("templates").join(name)
}

/// Runs the harness `harness` with the files of `files` (name of the variable, path) in its
/// environment and gives the line it printed. `None` when the machine has no node. A harness that
/// fails fails the test, with what it printed.
pub(crate) fn run_harness(harness: &str, files: &[(&str, PathBuf)]) -> Option<String> {
    node()?;
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/docgen").join(harness);
    let mut command = Command::new("node");
    command.arg(&script);
    for (variable, file) in files {
        command.env(variable, file);
    }
    let out = command.output().expect("node starts");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{harness} failed:\n{}{stdout}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(stdout.trim().to_string())
}

/// The code of a script without its comments: no block comments and no line that starts with `//`.
pub(crate) fn js_code(js: &str) -> String {
    super::heading_scale_test::strip_comments(js)
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}
