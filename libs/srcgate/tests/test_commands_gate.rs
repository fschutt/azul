//! Gate: a shipped AzDrive has none of the commands of its scenarios (`apps/drive/src/e2e`).
//!
//! They write and remove files, make a server lie and mount volumes with `sudo -n`. They were part of every build, and a start with `AZ_E2E` in
//! the environment turned them on. Now only a build with the feature `test-hooks` has them, and what packs, signs or uploads a program refuses
//! such a build by its marker (`scripts/check_no_test_hooks.py`).

use azul_srcgate::workspace;

/// The attribute of the module `e2e` in `text` that is read from its folder, not from a file named with `#[path]`.
fn condition(text: &str) -> Option<&str> {
    let mut before = "";
    for line in text.lines().map(str::trim) {
        if matches!(line, "mod e2e;" | "pub mod e2e;" | "pub(crate) mod e2e;") && !before.starts_with("#[path") {
            return Some(before);
        }
        before = line;
    }
    None
}

#[test]
fn a_shipped_azdrive_has_no_command_of_a_scenario() {
    let text = std::fs::read_to_string(workspace().join("apps/drive/src/lib.rs")).unwrap();
    assert_eq!(condition(&text), Some("#[cfg(any(test, feature = \"test-hooks\"))]"));
}

#[test]
fn a_module_without_the_condition_is_seen() {
    assert_eq!(condition("// words\nmod e2e;\n"), Some("// words"));
    assert_eq!(condition("#[path = \"e2e_absent.rs\"]\nmod e2e;\n#[cfg(test)]\nmod e2e;"), Some("#[cfg(test)]"));
}
