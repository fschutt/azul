//! The popup's model: where a cell of the editor stands in the window, the side of the caret a box goes on, the rows
//! of a list, the keys of a list, the lines of a card.

use super::*;
use azul_codeindex::{
    model::Kind,
    query::LocKind,
};
use std::path::PathBuf;

fn metrics() -> Metrics {
    Metrics { char_width: 8.0, font_size: 13.0, line_height: 20.0, top_line: 10, left_column: 0, line_count: 500 }
}

fn editor() -> EditorBox {
    EditorBox { x: 300.0, y: 80.0, width: 900.0, height: 600.0 }
}

fn completion(label: &str, kind: CompletionKind, container: &str, detail: &str) -> Completion {
    Completion { label: label.to_string(), kind, detail: detail.to_string(), container: container.to_string(), score: 1 }
}

fn anchor() -> Anchor {
    Anchor { x: 400.0, y: 200.0, line: 20.0, area_width: 1000.0, area_height: 800.0 }
}

fn root() -> EditorBox {
    EditorBox { x: 0.0, y: 0.0, width: 1280.0, height: 800.0 }
}

fn list_of(n: usize) -> List {
    let items = (0..n).map(|i| item_of_word(&format!("word{i}"))).collect();
    List { ident: "f".to_string(), line: 3, start: 4, items, selected: 0, anchor: anchor() }
}

#[test]
fn a_tab_goes_to_the_next_tab_stop_and_a_column_counts_the_bytes_before_it() {
    assert_eq!(visual_column("abc", 2, 4), 2);
    assert_eq!(visual_column("\tab", 1, 4), 4);
    assert_eq!(visual_column("\tab", 3, 4), 6);
    assert_eq!(visual_column("a\tb", 2, 4), 4, "a tab after one cell goes to the stop at four");
    assert_eq!(visual_column("x\u{e9}y", 3, 4), 2, "a two-byte character is one cell");
    assert_eq!(visual_column("abc", 99, 4), 3, "a column past the end stops at the end");
}

#[test]
fn a_cell_stands_after_the_gutter_and_the_lines_above_it_in_the_view() {
    let m = metrics();
    let gutter = 3.0 * 8.0 + 2.0 * GUTTER_PAD + TEXT_PAD;
    assert!((m.text_left() - gutter).abs() < 0.01);
    let at = anchor_at(&editor(), &root(), &m, 13, 5).expect("the cell is in view");
    assert!((at.x - (300.0 + gutter + 5.0 * 8.0)).abs() < 0.01, "{at:?}");
    assert!((at.y - (80.0 + 3.0 * 20.0)).abs() < 0.01, "{at:?}");
    assert!((at.line - 20.0).abs() < 0.01);
}

#[test]
fn the_gutter_grows_with_the_digits_of_the_line_count() {
    let small = Metrics { line_count: 99, ..metrics() };
    let big = Metrics { line_count: 100_000, ..metrics() };
    assert!((big.text_left() - small.text_left() - 3.0 * 8.0).abs() < 0.01, "six digits against three");
}

#[test]
fn a_cell_is_set_against_the_box_of_the_window_root_not_the_window() {
    let m = metrics();
    let phone_root = EditorBox { x: 0.0, y: 48.0, width: 411.0, height: 842.0 };
    let editor = EditorBox { x: 0.0, y: 150.0, width: 411.0, height: 600.0 };
    let at = anchor_at(&editor, &phone_root, &m, 10, 0).expect("the cell is in view");
    assert!((at.y - 102.0).abs() < 0.01, "150 in the window is 102 under the root's top: {at:?}");
    assert!((at.area_height - 842.0).abs() < 0.01 && (at.area_width - 411.0).abs() < 0.01);
}

#[test]
fn a_cell_out_of_the_view_has_no_place() {
    let m = metrics();
    assert!(anchor_at(&editor(), &root(), &m, 9, 0).is_none(), "above the first line shown");
    assert!(anchor_at(&editor(), &root(), &m, 10 + 40, 0).is_none(), "under the last line shown");
    assert!(anchor_at(&editor(), &root(), &m, 12, 400).is_none(), "right of the view");
    let panned = Metrics { left_column: 20, ..m };
    assert!(anchor_at(&editor(), &root(), &panned, 12, 10).is_none(), "left of the first column shown");
    assert!(anchor_at(&editor(), &root(), &panned, 12, 20).is_some());
}

#[test]
fn a_box_goes_under_the_line_and_over_it_where_the_window_ends() {
    let (top, below) = vertical_place(&anchor(), 100.0, 24.0);
    assert!(below);
    assert!((top - 222.0).abs() < 0.01, "under the line, two px of air: {top}");
    let low = Anchor { y: 700.0, ..anchor() };
    let (bottom, below) = vertical_place(&low, 100.0, 24.0);
    assert!(!below);
    assert!((bottom - 102.0).abs() < 0.01, "its foot two px over the line: {bottom}");
    let high = Anchor { y: 30.0, ..anchor() };
    let (_, below) = vertical_place(&Anchor { area_height: 300.0, ..high }, 400.0, 24.0);
    assert!(below, "no room over the line either: it stays under");
}

#[test]
fn a_box_stays_inside_the_window_sideways() {
    assert!((horizontal_place(&anchor(), 300.0) - 400.0).abs() < 0.01);
    assert!((horizontal_place(&Anchor { x: 900.0, ..anchor() }, 300.0) - 696.0).abs() < 0.01);
    assert!((horizontal_place(&Anchor { x: -5.0, ..anchor() }, 300.0) - 4.0).abs() < 0.01);
}

#[test]
fn the_rows_of_a_list_are_the_index_first_then_the_words_each_name_once() {
    let from_index = vec![
        completion("area", CompletionKind::Item(Kind::Method), "Shape", "fn area(&self) -> f64"),
        completion("radius", CompletionKind::Local, "", "f64"),
    ];
    let words = vec!["radius".to_string(), "rect".to_string()];
    let items = items_of(&from_index, &words);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["area", "radius", "rect"]);
    assert_eq!(items[0].icon, "functions");
    assert_eq!(items[0].container, "Shape");
    assert_eq!(items[0].detail, "fn area(&self) -> f64");
    assert_eq!(items[1].icon, "label", "a local, the index's row of it kept over the word");
    assert_eq!(items[2].icon, "text_fields");
}

#[test]
fn a_list_keeps_the_cap_and_a_long_detail_is_cut() {
    let many: Vec<Completion> = (0..MAX_ITEMS + 30).map(|i| completion(&format!("n{i}"), CompletionKind::Local, "", "")).collect();
    assert_eq!(items_of(&many, &[]).len(), MAX_ITEMS);
    let long = completion("f", CompletionKind::Module, "", &"x".repeat(DETAIL_CHARS * 3));
    assert_eq!(item_of(&long).detail.chars().count(), DETAIL_CHARS);
}

#[test]
fn the_selection_is_a_ring_and_a_page_stops_at_the_ends() {
    let mut list = list_of(5);
    list.step(-1);
    assert_eq!(list.selected, 4, "up from the first goes to the last");
    list.step(1);
    assert_eq!(list.selected, 0, "down from the last goes to the first");
    list.step(2);
    assert_eq!(list.selected, 2);
    list.page(true);
    assert_eq!(list.selected, 4);
    list.page(false);
    assert_eq!(list.selected, 0);
    let mut none = list_of(0);
    none.step(1);
    none.page(true);
    assert_eq!(none.selected, 0);
    assert!(none.current().is_none());
    assert_eq!(list_of(30).visible(), MAX_ROWS);
    assert_eq!(list_of(3).visible(), 3);
}

#[test]
fn a_list_takes_the_arrows_tab_and_return_and_leaves_the_keys_with_a_modifier() {
    assert_eq!(list_key("Down", false), Some(ListKey::Next));
    assert_eq!(list_key("Up", false), Some(ListKey::Previous));
    assert_eq!(list_key("PageDown", false), Some(ListKey::PageDown));
    assert_eq!(list_key("PageUp", false), Some(ListKey::PageUp));
    assert_eq!(list_key("Tab", false), Some(ListKey::Accept));
    assert_eq!(list_key("Return", false), Some(ListKey::Accept));
    assert_eq!(list_key("Escape", false), Some(ListKey::Close));
    assert_eq!(list_key("Down", true), None, "Shift+Down extends the selection in the view");
    assert_eq!(list_key("A", false), None);
}

#[test]
fn the_view_leaves_its_keys_to_the_window_only_while_a_list_is_open() {
    let mut state = State::default();
    assert_eq!(state.keys(), "");
    assert_eq!(state.kind(), "none");
    state.shown = Some(Popup::List(list_of(2)));
    assert!(state.list_open() && state.is_open());
    assert_eq!(state.kind(), "completion");
    for key in ["Up", "Down", "Tab", "Return"] {
        assert!(state.keys().split(' ').any(|k| k == key), "{key}");
    }
    state.dismiss();
    assert!(!state.is_open());
    assert_eq!(state.keys(), "");
}

#[test]
fn what_was_typed_since_the_word_started_is_a_word_or_the_list_is_over() {
    assert_eq!(typed_since("let area = 1;", 4, 6), Some("ar"));
    assert_eq!(typed_since("let area = 1;", 4, 4), Some(""));
    assert_eq!(typed_since("let area = 1;", 4, 9), None, "a space was typed");
    assert_eq!(typed_since("a.b", 2, 1), None, "the caret went back before the start");
    assert_eq!(typed_since("x\u{e9}y", 1, 2), None, "not on a character boundary");
}

fn hover(doc: &str) -> Hover {
    Hover {
        signature: "pub fn   area(&self)   -> f64".to_string(),
        doc: doc.to_string(),
        kind: LocKind::Item(Kind::Method),
        name: "area".to_string(),
        container: "Shape".to_string(),
        path: PathBuf::from("/w/src/lib.rs"),
        line: 11,
    }
}

#[test]
fn a_card_squeezes_the_signature_and_shows_where_the_name_is() {
    let card = card_of(&hover("The shape's area.\n"), "f", "src/lib.rs", anchor());
    assert_eq!(card.signature, "pub fn area(&self) -> f64");
    assert_eq!(card.doc, ["The shape's area."]);
    assert_eq!(card.place, "src/lib.rs:12");
    assert_eq!(card.icon, "functions");
    assert_eq!(Popup::Card(card.clone()).ident(), "f");
    assert_eq!((card.name.as_str(), card.container.as_str()), ("area", "Shape"));
}

#[test]
fn the_comment_of_a_card_has_no_gap_at_the_ends_one_between_paragraphs_and_a_cap() {
    assert_eq!(doc_lines("\n\nOne.\n\n\n\nTwo.\n\n"), ["One.", "", "Two."]);
    assert!(doc_lines("").is_empty());
    let long: String = (0..50).map(|i| format!("line {i}\n")).collect();
    assert_eq!(doc_lines(&long).len(), CARD_DOC_LINES);
    let wide = doc_lines(&"w".repeat(CARD_LINE_CHARS * 2));
    assert_eq!(wide[0].chars().count(), CARD_LINE_CHARS + 1, "cut with an ellipsis");
    assert!(wide[0].ends_with('\u{2026}'));
}

#[test]
fn a_card_counts_the_lines_a_long_line_wraps_to() {
    let card = card_of(&hover("short\n\n".repeat(2).as_str()), "f", "a.rs", anchor());
    let narrow = card.lines_estimate(10);
    let wide = card.lines_estimate(200);
    assert!(narrow > wide, "{narrow} against {wide}");
    assert!(wide >= 3, "the header, the signature, the comment");
}
