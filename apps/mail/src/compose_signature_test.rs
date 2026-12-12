//! The account's signature: what is kept, what goes under a message.

use super::*;
use crate::send::SendSettings;
use crate::sending::SendingForm;
use crate::testutil::{MailFolder, TempDir};

#[test]
fn a_signature_is_kept_clean_and_cut_at_its_caps() {
    assert_eq!(clean_signature("  Ada Lovelace  \r\nGarden club \r\n\r\n"), "Ada Lovelace\nGarden club");
    assert_eq!(clean_signature("   \n  "), "");
    let many: String = (0..30).map(|n| format!("line {n}\n")).collect();
    let cut = clean_signature(&many);
    assert_eq!(cut.lines().count(), SIGNATURE_MAX_LINES);
    assert!(cut.starts_with("line 0\n") && cut.ends_with("line 19"));
    let long = "x".repeat(5000);
    assert_eq!(clean_signature(&long).chars().count(), SIGNATURE_MAX_CHARS);
}

#[test]
fn the_signature_lines_start_with_the_mark_and_its_space() {
    assert_eq!(
        signature_lines("Ada\nGarden club"),
        vec![String::from("-- "), String::from("Ada"), String::from("Garden club")]
    );
    assert!(signature_lines("  \n").is_empty(), "no signature, no mark");
}

#[test]
fn the_signature_is_kept_in_the_settings_file_and_the_form_edits_it() {
    let dir = TempDir::new("signature-settings");
    let settings = SendSettings {
        signature: String::from("Ada\nGarden club"),
        ..SendSettings::default()
    };
    settings.save(&dir.folder(), "ada@example.org").unwrap();
    let loaded = SendSettings::load(&dir.folder(), "ada@example.org");
    assert_eq!(loaded.signature, "Ada\nGarden club");
    let mut form = SendingForm::from_settings(&loaded);
    assert_eq!(form.signature, "Ada\nGarden club");
    form.signature = String::from("  New text \r\n");
    assert_eq!(form.apply(&loaded).unwrap().signature, "New text");
    form.signature = String::new();
    let none = form.apply(&loaded).unwrap();
    assert_eq!(none.signature, "");
    none.save(&dir.folder(), "ada@example.org").unwrap();
    let text = std::fs::read_to_string(dir.0.join("ada@example.org").join("sending.json")).unwrap();
    assert!(!text.contains("signature"), "an empty signature is not written: {text}");
}
