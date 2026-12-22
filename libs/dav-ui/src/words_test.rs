use std::path::Path;

use azul_appkit::l10n_check::check;

use crate::{DE, EN};

#[test]
fn every_key_of_the_source_is_in_english_and_german_and_both_parse() {
    let problems = check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &["azdav"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_german_words_are_formal() {
    for line in DE.lines() {
        for informal in [" du ", " dein", " dir ", " dich "] {
            assert!(!line.to_lowercase().contains(informal), "{line}");
        }
    }
}
