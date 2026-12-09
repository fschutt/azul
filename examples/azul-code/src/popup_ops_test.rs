//! What the window does to the popup: a row taken into the text, the list narrowed as the word is typed, the popup put
//! away when the editor moves on.

use super::*;
use crate::{app::Doc, commands::folder_root, popup::{Anchor, Card, Item, List}};
use std::path::Path;

fn state_with(text: &str) -> AppState {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    let grammar = st.grammar();
    st.tabs.open(Doc::open(1, &folder_root(Path::new("/tmp/popup")), "a.rs", text.as_bytes(), &grammar));
    st
}

fn put_caret(st: &mut AppState, line: usize, column: usize) {
    let at = Pos::new(line, column);
    if let Some(doc) = st.tabs.active_mut() {
        doc.put_selection(at, at);
    }
}

fn line_of(st: &AppState, n: usize) -> String {
    st.tabs.active().and_then(|d| d.with_text(|t| t.buffer.line(n))).unwrap_or_default()
}

fn anchor() -> Anchor {
    Anchor { x: 100.0, y: 100.0, line: 19.0, area_width: 800.0, area_height: 600.0 }
}

fn list_at(st: &AppState, line: usize, start: usize, labels: &[&str]) -> Popup {
    let ident = st.tabs.active().map(|d| d.ident.clone()).unwrap_or_default();
    let items = labels.iter().map(|l| Item { label: (*l).to_string(), icon: "label", container: String::new(), detail: String::new() }).collect();
    Popup::List(List { ident, line, start, items, selected: 0, anchor: anchor() })
}

const TEXT: &str = "word_alpha word_beta\nlet wo\n";

#[test]
fn a_row_taken_replaces_the_word_typed_and_puts_the_caret_after_it() {
    let mut st = state_with(TEXT);
    put_caret(&mut st, 1, 6);
    st.popup.shown = Some(list_at(&st, 1, 4, &["word_alpha", "word_beta"]));
    assert!(take(&mut st, Some(1)));
    assert_eq!(line_of(&st, 1), "let word_beta");
    let (_, head) = st.tabs.active().expect("a file in front").selection();
    assert_eq!((head.line, head.column), (1, 13));
    assert!(!st.popup.is_open(), "the list is closed");
}

#[test]
fn the_selected_row_is_taken_when_no_row_is_named() {
    let mut st = state_with(TEXT);
    put_caret(&mut st, 1, 6);
    st.popup.shown = Some(list_at(&st, 1, 4, &["word_alpha", "word_beta"]));
    if let Some(Popup::List(list)) = st.popup.shown.as_mut() {
        list.step(1);
    }
    assert!(take(&mut st, None));
    assert_eq!(line_of(&st, 1), "let word_beta");
}

#[test]
fn nothing_is_put_in_when_the_caret_left_the_line_of_the_word() {
    let mut st = state_with(TEXT);
    put_caret(&mut st, 0, 3);
    st.popup.shown = Some(list_at(&st, 1, 4, &["word_alpha"]));
    assert!(!take(&mut st, None));
    assert_eq!(line_of(&st, 1), "let wo", "the text is as it was");
    assert!(!st.popup.is_open());
}

#[test]
fn typing_narrows_the_list_to_the_words_of_the_open_files_that_fit() {
    let mut st = state_with(TEXT);
    put_caret(&mut st, 1, 6);
    st.popup.shown = Some(list_at(&st, 1, 4, &["x"]));
    after_edit(&mut st);
    let Some(Popup::List(list)) = st.popup.shown.as_ref() else {
        panic!("the list stays open: two words complete `wo`");
    };
    let labels: Vec<&str> = list.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["word_alpha", "word_beta"]);
    assert_eq!(list.selected, 0, "the selection starts again at the first row");
    assert_eq!((list.line, list.start), (1, 4), "the word still starts where it did");
}

#[test]
fn a_list_closes_when_nothing_fits_what_was_typed() {
    let mut st = state_with("word_alpha\nlet wox\n");
    put_caret(&mut st, 1, 7);
    st.popup.shown = Some(list_at(&st, 1, 4, &["word_alpha"]));
    after_edit(&mut st);
    assert!(!st.popup.is_open());
}

#[test]
fn a_list_closes_when_something_but_a_word_is_typed() {
    let mut st = state_with("let wo \n");
    put_caret(&mut st, 0, 7);
    st.popup.shown = Some(list_at(&st, 0, 4, &["word"]));
    after_edit(&mut st);
    assert!(!st.popup.is_open(), "a space ends the word");
}

#[test]
fn a_list_closes_when_the_edit_was_in_another_file() {
    let mut st = state_with(TEXT);
    put_caret(&mut st, 1, 6);
    st.popup.shown = Some(list_at(&st, 1, 4, &["word_alpha"]));
    if let Some(Popup::List(list)) = st.popup.shown.as_mut() {
        list.ident = "another".to_string();
    }
    after_edit(&mut st);
    assert!(!st.popup.is_open());
}

#[test]
fn a_card_is_over_at_the_first_edit_and_at_a_move() {
    let mut st = state_with(TEXT);
    let card = Card {
        ident: st.tabs.active().map(|d| d.ident.clone()).unwrap_or_default(),
        icon: "functions",
        name: "n".to_string(),
        container: String::new(),
        signature: "fn n()".to_string(),
        doc: Vec::new(),
        place: "a.rs:1".to_string(),
        anchor: anchor(),
    };
    st.popup.shown = Some(Popup::Card(card.clone()));
    after_edit(&mut st);
    assert!(!st.popup.is_open());
    st.popup.shown = Some(Popup::Card(card));
    after_move(&mut st);
    assert!(!st.popup.is_open());
}
