//! The engine's own words: both languages for every key, the language chosen by its primary tag, and every key a
//! widget says is a word of the table (and every word is said by a widget).

use super::*;

/// The widgets whose sources name the keys of the table.
const WIDGET_SOURCES: [&str; 8] = [
    include_str!("widgets/titlebar.rs"),
    include_str!("widgets/tab_content_toggle.rs"),
    include_str!("widgets/ribbon.rs"),
    include_str!("widgets/sidebar.rs"),
    include_str!("widgets/location_bar.rs"),
    include_str!("widgets/action_sheet.rs"),
    include_str!("widgets/preview.rs"),
    include_str!("managers/a11y_snapshot.rs"),
];

/// The prefixes of the keys the widgets above say (each widget family has its own: a source holds other `azul-` literals, the
/// keys of nodes and the names of classes among them).
const KEY_PREFIXES: [&str; 8] = [
    "azul-csd-",
    "azul-tabs-content-",
    "azul-ribbon-reveal-",
    "azul-sidebar-",
    "azul-locbar-",
    "azul-sheet-",
    "azul-preview-",
    "azul-a11y-",
];

/// The keys a source says: its literals that begin with one of [`KEY_PREFIXES`] (a widget hands the key to the helper that makes
/// the declaration, or to `AzString::tr` in a declaration of its own).
fn keys_said_by(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for prefix in KEY_PREFIXES {
        let needle = format!("\"{prefix}");
        let mut rest = source;
        while let Some(at) = rest.find(&needle) {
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
fn the_chevrons_of_the_tab_row_are_named_in_german_and_in_english() {
    for (key, english, german) in [
        ("azul-tabs-content-show", "Show the tab content", "Tab-Inhalt anzeigen"),
        ("azul-tabs-content-hide", "Hide the tab content", "Tab-Inhalt ausblenden"),
        ("azul-ribbon-reveal-close", "Close the tab content", "Tab-Inhalt schlie\u{00DF}en"),
        ("azul-ribbon-reveal-keep", "Keep the tab content open", "Tab-Inhalt offen halten"),
    ] {
        assert_eq!(engine_word(key, "en-US"), Some(english), "{key} in English: the words the chevrons had before they were keys");
        assert_eq!(engine_word(key, "de-DE"), Some(german), "{key} in German");
    }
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

// ---- the DOM pass says the engine's words too -------------------------------------------------------

#[cfg(feature = "fluent")]
use azul_core::{
    dom::{Dom, NodeType},
    styled_dom::StyledDom,
};
#[cfg(feature = "fluent")]
use azul_css::corety::AzString;

#[cfg(feature = "fluent")]
use crate::fluent::{localize_styled_dom, translate_texts_in_dom, FluentLocalizerHandle};

/// The text of the one text child of `dom` (a `<p>` made with `Dom::create_p_with_text`).
#[cfg(feature = "fluent")]
fn said_by(dom: &Dom) -> String {
    match &dom.children.as_ref()[0].root.node_type {
        NodeType::Text(text) => text.as_ref().as_str().to_string(),
        other => panic!("expected the text child, got {other:?}"),
    }
}

/// `key` as a text node, through the layout pass's translation into `locale`, with `localizer`.
#[cfg(feature = "fluent")]
fn pass(localizer: &FluentLocalizerHandle, locale: &str, key: &str) -> String {
    let mut dom = Dom::create_p_with_text(AzString::tr(key));
    translate_texts_in_dom(&mut dom, localizer, locale);
    said_by(&dom)
}

#[cfg(feature = "fluent")]
#[test]
fn a_text_node_made_with_a_key_of_the_engine_says_its_word_without_any_resource() {
    // the localizer a window with no resources is given: it has no message at all
    let none = FluentLocalizerHandle::default();
    assert_eq!(pass(&none, "en-US", "azul-csd-close"), "Close");
    assert_eq!(pass(&none, "de-DE", "azul-csd-close"), "Schlie\u{00DF}en");
    assert_eq!(pass(&none, "fr-FR", "azul-csd-minimize"), "Minimize", "a language the table does not speak: English");
    // a key nobody has a word for stays what it is
    assert_eq!(pass(&none, "de-DE", "kit-nothing-says-this"), "kit-nothing-says-this");
}

#[cfg(feature = "fluent")]
#[test]
fn an_apps_message_of_the_same_id_wins_in_the_dom_pass() {
    let localizer = FluentLocalizerHandle::default();
    assert!(localizer.add_resource("en", "azul-csd-close = Shut\n"));
    assert!(localizer.add_resource("de", "azul-csd-close = Zumachen\n"));
    assert_eq!(pass(&localizer, "de-DE", "azul-csd-close"), "Zumachen");
    assert_eq!(pass(&localizer, "en-US", "azul-csd-close"), "Shut");
    // an id the app does not define keeps the engine's word
    assert_eq!(pass(&localizer, "de-DE", "azul-csd-minimize"), "Minimieren");
}

#[cfg(feature = "fluent")]
#[test]
fn the_engines_words_follow_a_language_change_in_place() {
    let none = FluentLocalizerHandle::default();
    let mut dom = Dom::create_body().with_child(Dom::create_p_with_text(AzString::tr("azul-csd-close")));
    translate_texts_in_dom(&mut dom, &none, "en-US");
    let mut styled = StyledDom::create_from_dom(dom);
    let text_of = |styled: &StyledDom| {
        styled
            .node_data
            .as_ref()
            .iter()
            .find_map(|node| match node.get_node_type() {
                NodeType::Text(text) => Some(text.as_ref().as_str().to_string()),
                _ => None,
            })
            .expect("the DOM holds a text node")
    };
    assert_eq!(text_of(&styled), "Close");
    assert!(localize_styled_dom(&mut styled, &none, "de-DE"), "the text changed");
    assert_eq!(text_of(&styled), "Schlie\u{00DF}en");
    assert!(localize_styled_dom(&mut styled, &none, "en-US"));
    assert_eq!(text_of(&styled), "Close");
    assert!(!localize_styled_dom(&mut styled, &none, "en-US"), "nothing moved the second time");
}
