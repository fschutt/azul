//! AzChat's words in azul's localization: every key its source (and azul-chat-core's) names is in resources/en.ftl and
//! resources/de.ftl and both parse; the reasons of a report, which the source names with a number, are there too; the engine gets the
//! words with appkit's; a language switch changes a label. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{set_locale, t},
    l10n_check::{check, ftl_ids},
};

use crate::{
    l10n::{sources, DE, EN},
    ui::REPORT_REASONS,
};

#[test]
fn every_key_of_azchat_source_is_in_english_and_german_and_both_parse() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems: Vec<String> = [manifest.join("src"), manifest.join("../azul-chat-core/src")]
        .iter()
        .flat_map(|dir| check(dir, &["azchat"], EN, DE))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn every_reason_of_a_report_has_its_words_in_both_languages() {
    for source in [EN, DE] {
        let ids = ftl_ids(source).expect("the resource parses");
        for i in 0..REPORT_REASONS {
            assert!(ids.contains(&format!("azchat-reason-{i}")), "azchat-reason-{i}");
        }
    }
}

#[test]
fn the_engine_gets_azchat_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azchat-send"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_of_azchat() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azchat-send"), "Send");
    let _language = set_locale("de-DE");
    assert_eq!(t("azchat-send"), "Senden");
    let _language = set_locale("en-US");
}
