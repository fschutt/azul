//! `templates/i18n.js` against a small fake page (`i18n_harness.js`), and what the script and the build must agree on.

use std::{path::Path, process::Command};

const SCRIPT: &str = include_str!("../../templates/i18n.js");

/// The number of checks of the harness. A check that is dropped by mistake is seen here.
const CHECKS: usize = 85;

fn node() -> bool {
    if Command::new("node").arg("--version").output().is_ok() {
        return true;
    }
    assert!(std::env::var_os("AZ_REQUIRE_NODE").is_none(), "AZ_REQUIRE_NODE is set and node does not start");
    eprintln!("SKIPPED: node is not on this machine; the structure tests of i18n.js still ran");
    false
}

#[test]
fn the_script_passes_its_harness_and_chooses_as_the_boot_snippet_does() {
    if !node() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("node")
        .arg(root.join("src/l10n/i18n_harness.js"))
        .env("AZ_I18N_JS", root.join("templates/i18n.js"))
        .env("AZ_I18N_CASES", root.join("l10n/tests/cases.json"))
        .env("AZ_I18N_BOOT", crate::l10n::tree::BOOT)
        .output()
        .expect("node starts");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "the harness failed:\n{}{stdout}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(stdout.trim(), format!("ok {CHECKS}"));
}

#[test]
fn the_script_has_no_way_to_write_markup_and_none_to_the_picker_of_the_programming_languages() {
    let code: String = SCRIPT
        .lines()
        .filter(|l| !l.trim_start().starts_with("//") && !l.trim_start().starts_with('*') && !l.trim_start().starts_with("/*"))
        .collect::<Vec<_>>()
        .join("\n");
    for forbidden in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function"] {
        assert!(!code.contains(forbidden), "i18n.js uses `{forbidden}`: a dictionary could write markup");
    }
    for old in ["azul-lang", "selectLanguage", "lang-grid", "azul-cpp-version"] {
        assert!(!code.contains(old), "i18n.js touches `{old}` of the picker of the programming languages");
    }
    assert!(code.contains("azlin-site-lang"));
    assert!(SCRIPT.len() < 18 * 1024, "{} bytes", SCRIPT.len());
}
