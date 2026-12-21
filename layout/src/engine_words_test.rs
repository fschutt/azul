//! The engine's own words: both languages for every key, the language chosen by its primary tag, and every key a
//! widget says is a word of the table (and every word is said by a widget).

use super::*;

/// The widgets whose sources name the keys of the table.
static WIDGET_SOURCES: [&str; 14] = [
    include_str!("widgets/alert.rs"),
    include_str!("widgets/titlebar.rs"),
    include_str!("widgets/tab_content_toggle.rs"),
    include_str!("widgets/ribbon.rs"),
    include_str!("widgets/sidebar.rs"),
    include_str!("widgets/location_bar.rs"),
    include_str!("widgets/action_sheet.rs"),
    include_str!("widgets/preview.rs"),
    include_str!("widgets/data_table.rs"),
    include_str!("widgets/combobox.rs"),
    include_str!("widgets/node_graph.rs"),
    include_str!("widgets/thumbnail_strip.rs"),
    include_str!("widgets/cell_grid.rs"),
    include_str!("managers/a11y_snapshot.rs"),
];

/// The prefixes of the keys the widgets above say (each widget family has its own: a source holds other `azul-` literals, the
/// keys of nodes and the names of classes among them).
static KEY_PREFIXES: [&str; 14] = [
    "azul-kind-",
    "azul-csd-",
    "azul-tabs-content-",
    "azul-ribbon-reveal-",
    "azul-sidebar-",
    "azul-locbar-",
    "azul-sheet-",
    "azul-preview-",
    "azul-table-",
    "azul-combobox-",
    "azul-graph-",
    "azul-thumbnails-",
    "azul-grid-",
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

/// The keys whose word is the same in both languages (a name, a loan word): the placeholder of an empty filter.
const SAME_IN_BOTH: [&str; 1] = ["azul-table-filter"];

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

// ---- the places of a word ---------------------------------------------------------------------------

use azul_core::dom::{FluentArg, FluentArgKV, FluentArgKVVec};

fn number(name: &str, n: i32) -> FluentArgKV {
    FluentArgKV { key: name.into(), value: FluentArg::I32(n) }
}

fn said(key: &str, language: &str, args: Vec<FluentArgKV>) -> Option<String> {
    let args = FluentArgKVVec::from_vec(args);
    engine_text(key, language, &word_args(Some(&args)))
}

#[test]
fn the_places_of_a_word_are_filled_and_a_count_is_grouped_by_the_language() {
    let args = || vec![number("copied", 50_000), number("total", 500_000)];
    assert_eq!(said("azul-table-copy-cut", "en-US", args()).as_deref(), Some("50,000 of 500,000 rows copied"));
    assert_eq!(said("azul-table-copy-cut", "de-DE", args()).as_deref(), Some("50.000 von 500.000 Zeilen kopiert"));
    assert_eq!(said("azul-table-rows", "de", vec![]).as_deref(), Some("Zeilen"), "a word with no place needs no argument");
    let small = vec![number("copied", 1), number("total", 999)];
    assert_eq!(said("azul-table-copy-cut", "en", small).as_deref(), Some("1 of 999 rows copied"), "no separator under a thousand");
    let big = vec![number("copied", 1_234_567), number("total", -1000)];
    assert_eq!(said("azul-table-copy-cut", "de", big).as_deref(), Some("1.234.567 von -1.000 Zeilen kopiert"));
}

#[test]
fn a_text_argument_is_written_as_it_is_and_a_place_without_an_argument_stays() {
    let title = FluentArgKV { key: "title".into(), value: FluentArg::String("{rows} City".into()) };
    assert_eq!(said("azul-table-filter-of", "en-US", vec![title.clone()]).as_deref(), Some("Filter {rows} City"));
    assert_eq!(said("azul-table-filter-of", "de-DE", vec![title]).as_deref(), Some("{rows} City filtern"));
    assert_eq!(
        said("azul-table-filter-of", "en-US", vec![]).as_deref(),
        Some("Filter {title}"),
        "a place no argument names is kept: the word is still readable"
    );
    assert_eq!(said("kit-nothing", "en-US", vec![]), None, "an app's own key has no word here");
}

// ---- the words of the data table ---------------------------------------------------------------------

/// The keys of the words that speak to the user directly (a German sentence in the polite `Sie`, capitalised): none. The words are
/// labels, nouns and infinitives, and need no pronoun.
const ADDRESS_THE_USER: [&str; 0] = [];

/// The words a German label must not hold: the familiar forms of "you", and the polite forms written with a small first letter.
const FORBIDDEN_GERMAN: [&str; 14] = [
    "du", "dir", "dich", "dein", "deine", "deinen", "deiner", "deinem", "deines", "sie", "ihnen", "ihr", "ihre", "ihren",
];

/// The words of `text`, split where a letter ends.
fn words_of(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty()).collect()
}

#[test]
fn no_german_word_of_the_engine_says_du_and_the_polite_form_is_written_with_a_capital() {
    for (key, _, german) in ENGINE_WORDS {
        for word in words_of(german) {
            assert!(
                !FORBIDDEN_GERMAN.contains(&word),
                "{key}: the German `{german}` holds `{word}`: a label needs no pronoun, and where it speaks to the user it is `Sie`, `Ihnen`, `Ihr`, capitalised"
            );
        }
        let capitalised = words_of(german).iter().any(|word| matches!(*word, "Sie" | "Ihnen" | "Ihr" | "Ihre" | "Ihren"));
        assert_eq!(
            capitalised,
            ADDRESS_THE_USER.contains(key),
            "{key}: a word that addresses the user is named in ADDRESS_THE_USER, and no other word does"
        );
    }
}

#[test]
fn every_word_of_the_data_table_has_a_german_text_that_is_not_the_english() {
    let table: Vec<&(&str, &str, &str)> = ENGINE_WORDS.iter().filter(|(key, _, _)| key.starts_with("azul-table-")).collect();
    assert_eq!(table.len(), 15, "the words the table says: a new one is a row here and a test of its German");
    for (key, english, german) in table {
        assert!(!german.trim().is_empty(), "{key}: no German text");
        if !SAME_IN_BOTH.contains(key) {
            assert_ne!(english, german, "{key}: the German is the English left as it was");
        }
        // the places of both languages are the same: an argument one language leaves out is a word that says less
        let places = |text: &str| {
            let mut found: Vec<String> = text.split('{').skip(1).filter_map(|rest| rest.split('}').next()).map(str::to_string).collect();
            found.sort();
            found
        };
        assert_eq!(places(english), places(german), "{key}: both languages fill the same places");
    }
}

#[test]
fn the_german_of_the_data_table_is_worded_as_labels() {
    for (key, german) in [
        ("azul-table-select-row", "Zeile {row} ausw\u{e4}hlen"),
        ("azul-table-select-all", "Alle Zeilen ausw\u{e4}hlen"),
        ("azul-table-select", "Auswahl"),
        ("azul-table-filter", "Filter"),
        ("azul-table-filter-of", "{title} filtern"),
        ("azul-table-sorting", "{rows} Zeilen werden sortiert..."),
        ("azul-table-no-rows", "Keine Zeilen"),
        ("azul-table-no-match", "Keine Zeile passt zu den Filtern"),
        ("azul-table-rows", "Zeilen"),
        ("azul-table-columns", "Spalten"),
        ("azul-table-copy-cut", "{copied} von {total} Zeilen kopiert"),
        ("azul-table-row-of", "Zeile {row} von {rows}"),
        ("azul-table-column-of", "Spalte {column} von {columns}"),
    ] {
        assert_eq!(engine_word(key, "de-DE"), Some(german), "{key}");
    }
}

#[cfg(not(feature = "fluent"))]
#[test]
fn a_build_without_fluent_says_the_engines_words_in_place_of_their_keys() {
    use azul_core::dom::{Dom, NodeType};
    use azul_css::corety::AzString;

    let args = FluentArgKVVec::from_vec(vec![number("rows", 100_000)]);
    let mut dom = Dom::create_body().with_child(Dom::create_p_with_text(AzString::tr("azul-table-sorting")).with_fluent_args(args));
    say_engine_words_in_dom(&mut dom, "de-DE");
    let text = match &dom.children.as_ref()[0].children.as_ref()[0].root.node_type {
        NodeType::Text(text) => text.as_ref().as_str().to_string(),
        other => panic!("expected the text, got {other:?}"),
    };
    assert_eq!(text, "100.000 Zeilen werden sortiert...", "the places of the parent are filled, the count grouped as German writes it");
}

#[cfg(not(feature = "fluent"))]
#[test]
fn a_change_of_language_says_the_words_of_a_laid_out_dom_again_in_place() {
    use azul_core::{
        dom::{Dom, NodeType},
        styled_dom::StyledDom,
    };
    use azul_css::corety::AzString;

    let args = FluentArgKVVec::from_vec(vec![number("rows", 100_000)]);
    let mut dom = Dom::create_body()
        .with_child(Dom::create_p_with_text(AzString::tr("azul-table-sorting")).with_fluent_args(args))
        .with_child(Dom::create_p_with_text(AzString::tr("an-apps-own-key")));
    let (css, _) = azul_css::parser2::new_from_str("");
    let mut styled = StyledDom::create(&mut dom, css);
    let texts = |styled: &StyledDom| -> Vec<String> {
        styled
            .node_data
            .as_ref()
            .iter()
            .filter_map(|node| match node.get_node_type() {
                NodeType::Text(text) => Some(text.as_ref().as_str().to_string()),
                _ => None,
            })
            .collect()
    };
    assert!(say_engine_words_in_styled_dom(&mut styled, "en-US"));
    assert_eq!(texts(&styled), ["Sorting 100,000 rows...", "an-apps-own-key"], "a word of the engine is said, a key of the app is left");
    assert!(say_engine_words_in_styled_dom(&mut styled, "de-DE"), "the language moved: the text is said again");
    assert_eq!(texts(&styled), ["100.000 Zeilen werden sortiert...", "an-apps-own-key"]);
    assert!(!say_engine_words_in_styled_dom(&mut styled, "de-AT"), "the same language again changes nothing");
    assert!(say_engine_words_in_styled_dom(&mut styled, "fr-FR"));
    assert_eq!(texts(&styled), ["Sorting 100,000 rows...", "an-apps-own-key"], "a language the table does not speak says English");
}
