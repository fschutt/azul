//! AzCtl's words in azul's localization: every key its source names is in resources/en.ftl and
//! resources/de.ftl and both parse; the engine gets them with appkit's; a language switch
//! changes a label; money and counts follow the language. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{keep, set_locale, t},
    l10n_check::check,
};

use crate::l10n::{count, money, sources, DE, EN};

#[test]
fn every_key_of_azctls_source_is_in_english_and_german_and_both_parse() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let problems = check(&dir, &["azctl"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_azctls_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azctl-page-overview"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_and_how_money_is_written() {
    keep(&sources());
    set_locale("en-US");
    assert_eq!(t("azctl-page-overview"), "Overview");
    assert_eq!(money(499, "EUR"), "EUR 4.99");
    assert_eq!(money(-50, "EUR"), "-EUR 0.50");
    assert_eq!(count(1_234_567), "1,234,567");
    set_locale("de-DE");
    assert_eq!(t("azctl-page-overview"), "Übersicht");
    assert_eq!(money(499, "EUR"), "4,99 EUR");
    assert_eq!(count(1_234_567), "1.234.567");
    set_locale("en-US");
}

/// Fluent keeps the first of two messages with one id and the window shows the wrong words
/// (a disks card titled like a cost field). The ids of a resource are unique.
#[test]
fn no_message_id_is_defined_twice_in_a_resource() {
    for (lang, source) in [("en", EN), ("de", DE)] {
        let mut seen = std::collections::BTreeSet::new();
        let twice: Vec<&str> = source
            .lines()
            .filter_map(|line| {
                let (id, _) = line.split_once(" = ")?;
                let id = id.trim();
                (id.starts_with("azctl-") && !seen.insert(id)).then_some(id)
            })
            .collect();
        assert!(twice.is_empty(), "{lang}: {twice:?}");
    }
}
