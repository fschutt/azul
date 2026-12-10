//! The forge views' words in azul's localization: every key the source names is in
//! resources/en.ftl and resources/de.ftl and both parse; a language switch changes a word. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{set_locale, t, t_args, Arg},
    l10n_check::check,
};

use crate::l10n::{in_english, sources, DE, EN};

#[test]
fn every_key_of_the_source_is_in_english_and_german_and_both_parse() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems = check(&manifest.join("src"), &["azforge"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_the_forge_words_with_appkits() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        assert!(source.contains("azforge-tab-code = "), "{tag} lacks the forge words");
        assert!(source.contains("kit-"), "{tag} lacks appkit's words");
    }
}

#[test]
fn switching_the_language_changes_a_word() {
    let _words = in_english();
    assert_eq!(t("azforge-tab-code"), "Code");
    assert_eq!(t_args("azforge-ago-days", &[("count", Arg::from(3_u64))]), "3 days ago");
    let _language = set_locale("de-DE");
    assert_eq!(t("azforge-tab-pulls"), "Pull-Requests");
    assert_eq!(t_args("azforge-ago-days", &[("count", Arg::from(3_u64))]), "vor 3 Tagen");
    let _language = set_locale("en-US");
}
