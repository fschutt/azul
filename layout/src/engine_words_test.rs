//! The engine's own words: both languages for every key, the language chosen by its primary tag, and every key a
//! widget says is a word of the table (and every word is said by a widget).

use super::*;

/// The widgets whose sources name the keys of the table.
const WIDGET_SOURCES: [&str; 5] = [
    include_str!("widgets/titlebar.rs"),
    include_str!("widgets/sidebar.rs"),
    include_str!("widgets/location_bar.rs"),
    include_str!("widgets/action_sheet.rs"),
    include_str!("widgets/preview.rs"),
];

/// The prefixes of the keys the widgets say: the title bar's, the sidebar's, the location block's, the sheet's and the preview's.
const KEY_PREFIXES: [&str; 5] = ["azul-csd-", "azul-sidebar-", "azul-locbar-", "azul-sheet-", "azul-preview-"];

/// The keys a source says: its literals that begin with one of the [`KEY_PREFIXES`] (a widget hands the key to the helper that makes
/// the declaration, or to `AzString::tr` itself).
fn keys_said_by(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for prefix in KEY_PREFIXES {
        let mut rest = source;
        while let Some(at) = rest.find(&format!("\"{prefix}")) {
            rest = &rest[at + 1..];
            if let Some(end) = rest.find('"') {
                keys.push(rest[..end].to_string());
            }
        }
    }
    keys
}

/// The keys whose word is the same in both languages (a name, a loan word): none yet.
const SAME_IN_BOTH: [&str; 0] = [];

#[test]
fn every_word_is_said_in_english_and_in_german() {
    for (key, english, german) in ENGINE_WORDS {
        assert!(key.starts_with("azul-"), "{key}: the engine's keys carry the azul- prefix");
        assert!(
            key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{key}: lower case and hyphens"
        );
        assert!(!english.trim().is_empty(), "{key}: no English word");
        assert!(!german.trim().is_empty(), "{key}: a key that exists in English has no German word");
        if !SAME_IN_BOTH.contains(key) {
            assert_ne!(english, german, "{key}: the German is the English left as it was (name it in SAME_IN_BOTH if it is one word)");
        }
    }
    let mut keys: Vec<&str> = ENGINE_WORDS.iter().map(|(key, _, _)| *key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), ENGINE_WORDS.len(), "a key is said once");
}

#[test]
fn german_is_said_for_a_german_language_and_english_for_every_other() {
    assert_eq!(engine_word("azul-csd-close", "de-DE"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "de"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "de_AT"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "DE-ch"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "en-US"), Some("Close"));
    assert_eq!(engine_word("azul-csd-close", "fr-FR"), Some("Close"), "a language the table does not speak: English");
    assert_eq!(engine_word("azul-csd-close", ""), Some("Close"));
    // a language that only STARTS with the letters is not German
    assert_eq!(engine_word("azul-csd-close", "deu-DE"), Some("Close"));
    assert_eq!(engine_word("azul-csd-minimize", "de-DE"), Some("Minimieren"));
}

#[test]
fn a_key_the_engine_has_no_word_for_is_an_apps_own() {
    assert_eq!(engine_word("kit-close", "de-DE"), None);
    assert_eq!(engine_word("", "de-DE"), None);
}

#[test]
fn every_key_a_widget_says_is_a_word_of_the_table_and_every_word_is_said() {
    let mut said = Vec::new();
    for source in WIDGET_SOURCES {
        said.extend(keys_said_by(source));
    }
    assert!(!said.is_empty(), "the widgets say their words by key");
    for key in &said {
        assert!(engine_word(key, "en").is_some(), "a widget says `{key}`, which the table has no word for");
    }
    for (key, _, _) in ENGINE_WORDS {
        assert!(
            WIDGET_SOURCES.iter().any(|source| source.contains(&format!("\"{key}\""))),
            "`{key}` is a word of the table that no widget says"
        );
    }
}
