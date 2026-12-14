//! The data table's words under the language of the window, through the engine's dispatcher on a headless window: the names a screen
//! reader reads (the box of a row, the notice of a table with no rows) follow `set_system_language`, German for a German window and
//! English again when the platform's language comes back, and a screen reader's default action reaches the box by its German name.
//!
//! The page is the one of `data_table_mouse_ops_tests.rs`. What the screen shows in each language is `widgets/data_table_words_test.rs`
//! (a real layout window): this page is a finished document, which no layout callback builds.

use std::sync::{Arc, Mutex};

use super::data_table_mouse_ops_tests::{assert_passes, keys, of_kind, page, run, table, Log};
use crate::widgets::data_table::DataTableEventKind;

fn language(locale: &str) -> serde_json::Value {
    serde_json::json!({ "op": "set_system_language", "locale": locale })
}

/// The table's rows are the document of its view, the first nested one (dom 1): a name is looked up in the dom the step names.
fn named(name: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_exists", "dom_id": 1, "accessible_name": name })
}

fn not_named(name: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_not_exists", "dom_id": 1, "accessible_name": name })
}

#[test]
fn a_screen_reader_hears_the_table_in_the_language_of_the_window() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_words_language",
        page(table(&log).with_row_count(0)),
        vec![
            named("No rows"),
            not_named("Keine Zeilen"),
            language("de-DE"),
            named("Keine Zeilen"),
            not_named("No rows"),
            language("de_AT.UTF-8"),
            named("Keine Zeilen"),
            language("fr-FR"),
            named("No rows"),
            language("de-DE"),
            language(""),
            named("No rows"),
            not_named("Keine Zeilen"),
        ],
    );
    assert_passes(&result);
}

#[test]
fn the_default_action_of_a_box_reaches_the_row_by_the_name_a_german_screen_reader_says() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let act = |name: &str| {
        serde_json::json!({ "op": "accessibility_action", "dom_id": 1, "accessible_name": name, "action": "default" })
    };
    let result = run(
        "table_words_german_box",
        page(table(&log).with_row_checkboxes(true)),
        vec![
            named("Select row 3"),
            language("de-DE"),
            named("Zeile 3 ausw\u{e4}hlen"),
            named("Alle Zeilen ausw\u{e4}hlen"),
            not_named("Select row 3"),
            act("Zeile 3 ausw\u{e4}hlen"),
            act("Zeile 5 ausw\u{e4}hlen"),
            language(""),
            act("Select row 3"),
        ],
    );
    assert_passes(&result);
    let selected: Vec<Vec<u64>> = of_kind(&log, DataTableEventKind::Select).iter().map(keys).collect();
    assert_eq!(
        selected,
        vec![vec![2], vec![2, 4], vec![4]],
        "the German name ticks row 3, then row 5, and the English name of row 3 takes it out again once the platform's language is back"
    );
}
