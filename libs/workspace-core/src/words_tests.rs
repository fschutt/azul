//! Words: arguments, redaction, the log line; and the one check that every key this crate names
//! is in the app's English and German resources.

use std::path::Path;

use azul_appkit::l10n_check::check;

use crate::words::{redact, Words};

#[test]
fn words_keep_their_arguments_in_order_and_find_them_by_name() {
    let words = Words::new("azworkspace-dns-unreachable").arg("server", "1.1.1.1").arg("seconds", 5);
    assert_eq!(words.key, "azworkspace-dns-unreachable");
    assert_eq!(words.args.len(), 2);
    assert_eq!(words.get("server"), Some("1.1.1.1"));
    assert_eq!(words.get("seconds"), Some("5"));
    assert_eq!(words.get("nothing"), None);
}

#[test]
fn the_log_line_names_the_key_and_the_arguments() {
    let words = Words::new("azworkspace-ssh-refused").arg("host", "10.0.0.2");
    assert_eq!(words.to_string(), "azworkspace-ssh-refused (host=10.0.0.2)");
    assert_eq!(Words::new("azworkspace-ssh-failed").to_string(), "azworkspace-ssh-failed");
}

#[test]
fn a_secret_is_blanked_in_every_argument() {
    let words = Words::new("azworkspace-install-failed").arg("detail", "login with hunter2-secret failed").arg("other", "hunter2-secret");
    let clean = words.redacted(&["hunter2-secret"]);
    assert_eq!(clean.get("detail"), Some("login with *** failed"));
    assert_eq!(clean.get("other"), Some("***"));
}

#[test]
fn a_secret_that_is_too_short_to_look_for_is_left_alone() {
    // "ab" would blank half of any text.
    assert_eq!(redact("a table of abs", &["ab"]), "a table of abs");
    assert_eq!(redact("pass: abcd", &["abcd"]), "pass: ***");
}

#[test]
fn redaction_with_no_secrets_changes_nothing() {
    assert_eq!(redact("nothing to hide", &[]), "nothing to hide");
}

#[test]
fn every_key_of_the_core_source_is_in_the_apps_english_and_german_resources() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let en = include_str!("../../../apps/workspace/resources/en.ftl");
    let de = include_str!("../../../apps/workspace/resources/de.ftl");
    let problems = check(&manifest.join("src"), &["azworkspace"], en, de);
    assert!(problems.is_empty(), "{problems:#?}");
}
