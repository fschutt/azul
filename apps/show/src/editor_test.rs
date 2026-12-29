//! What the editor does for the app beside the editing of slides: the deck takes a new title.

use super::*;
use crate::model::sample_deck;

fn editor() -> Editor {
    Editor::new(sample_deck("t", Theme::office()))
}

#[test]
fn a_new_title_is_one_undo_step_and_marks_the_deck_changed() {
    let mut ed = editor();
    assert!(!ed.dirty);
    assert!(ed.rename("Quarterly plan"));
    assert_eq!(ed.deck.title, "Quarterly plan");
    assert!(ed.dirty);
    assert!(ed.undo());
    assert_eq!(ed.deck.title, "Azlin Workspace", "the title is part of what undo takes back");
    assert!(ed.redo());
    assert_eq!(ed.deck.title, "Quarterly plan");
}

#[test]
fn a_version_of_its_own_keeps_its_title_through_undo_until_the_person_names_it() {
    let mut ed = editor();
    assert!(ed.rename("Plan") && ed.rename("Plan B") && ed.undo());
    assert_eq!(ed.part_as("own", "Plan (14:05)"), "Plan");
    assert!(ed.undo() && ed.redo());
    assert_eq!((ed.deck.id.as_str(), ed.deck.title.as_str()), ("own", "Plan (14:05)"), "a step from before says the title without the mark");
    assert!(ed.rename("Plan") && ed.rename("Plan C") && ed.undo());
    assert_eq!(ed.deck.title, "Plan", "the person took the mark away");
    ed.deck.title = String::from("Plan (from Laptop, 14:05)");
    assert!(!ed.rename("(from Laptop, 14:05)") && ed.rename("Plan (from Laptop, 14:05) final"));
    assert_eq!(ed.deck.title, "Plan final", "the device is no part of a title");
}

#[test]
fn the_title_the_deck_has_already_is_no_change() {
    let mut ed = editor();
    assert!(!ed.rename("Azlin Workspace"));
    assert!(!ed.dirty, "nothing changed, nothing to write");
    assert!(!ed.can_undo());
}

/// A deck with the body of its second slide in edit, and the state its editor starts with.
fn editing() -> (Editor, RichTextEditorState) {
    let mut ed = editor();
    ed.go_to(1);
    let at = ed.slide().elements.iter().position(|e| e.placeholder == Some(crate::model::PlaceholderRole::Title)).expect("a title");
    assert!(ed.activate(at));
    let id = ed.editing.expect("in edit");
    let state = crate::text::state_for(ed.edited_body_mut().expect("a text"), id, None);
    (ed, state)
}

fn with_text(state: &RichTextEditorState, text: &str) -> RichTextEditorState {
    let mut next = state.clone();
    next.doc = azul::widgets::RichTextDoc::create_from_plain_text(text, 0);
    next
}

#[test]
fn what_is_typed_into_a_text_box_is_one_step_and_an_undo_takes_nothing_else_with_it() {
    let (mut ed, state) = editing();
    ed.deck.title = String::from("before");
    let before = ed.deck.clone();
    for text in ["N", "Ne", "New"] {
        assert!(ed.type_text(with_text(&state, text)));
    }
    assert_eq!(ed.deck.slides[1].title(), "New");
    assert!(ed.dirty);
    ed.stop_editing();
    assert!(ed.undo());
    assert_eq!(ed.deck, before);
    assert!(!ed.can_undo(), "three letters, one step");
    assert!(ed.redo());
    assert_eq!(ed.deck.slides[1].title(), "New");
}

#[test]
fn a_caret_that_moves_in_a_text_box_is_no_change() {
    let (mut ed, mut state) = editing();
    state.caret_byte = 1;
    assert!(!ed.type_text(state));
    assert!(!ed.dirty && !ed.can_undo());
    assert!(ed.text.is_some(), "the editor's state is kept");
}

#[test]
fn undo_is_the_texts_while_the_newest_step_is_typing_and_the_decks_after_a_size() {
    let (mut ed, state) = editing();
    assert!(ed.newest_text().is_none(), "nothing was typed yet");
    assert!(ed.type_text(with_text(&state, "New")));
    assert!(ed.newest_text().is_some());
    ed.grow_text(4.0);
    assert!(ed.newest_text().is_none(), "the size is a step of the deck: Undo takes it back first");
    let mut moved = with_text(&state, "New");
    moved.caret_byte = 1;
    assert!(!ed.type_text(moved));
    assert!(ed.newest_text().is_none(), "a caret that moves is no step: Undo still takes the size back first");
    assert!(ed.type_text(with_text(&state, "Newer")));
    assert!(ed.newest_text().is_some());
    ed.stop_editing();
    assert!(ed.newest_text().is_none());
}

#[test]
fn a_text_box_left_and_entered_again_starts_a_step_of_its_own() {
    let (mut ed, state) = editing();
    assert!(ed.type_text(with_text(&state, "One")));
    ed.stop_editing();
    let at = ed.slide().elements.iter().position(|e| e.placeholder == Some(crate::model::PlaceholderRole::Title)).expect("a title");
    assert!(ed.activate(at));
    assert!(ed.type_text(with_text(&state, "One two")));
    assert!(ed.undo());
    assert_eq!(ed.deck.slides[1].title(), "One");
}

#[test]
fn notes_and_cells_are_steps_and_an_undo_of_an_older_step_leaves_them() {
    let _words = crate::l10n::in_english();
    let mut ed = editor();
    ed.go_to(1);
    assert!(ed.rename("Plan"));
    ed.set_notes("a");
    ed.set_notes("ab");
    let table = ed.insert_table(2, 2);
    assert!(ed.set_cell(table, 1, 0, "x"));
    assert!(ed.set_cell(table, 1, 0, "xy"));
    assert!(ed.undo());
    assert!(matches!(&ed.slide().element(table).expect("the table").kind, ElementKind::Table { rows, .. } if rows[1][0].is_empty()));
    assert!(ed.undo());
    assert!(ed.slide().element(table).is_none());
    assert_eq!(ed.slide().notes, "ab");
    assert!(ed.undo());
    assert_ne!(ed.slide().notes, "ab");
    assert_eq!(ed.deck.title, "Plan");
}

#[test]
fn an_object_becomes_another_kind_where_it_stands_and_a_picture_takes_the_place_of_one() {
    let _words = crate::l10n::in_english();
    let mut ed = editor();
    ed.go_to(1);
    let id = ed.insert_table(2, 2);
    let frame = ed.slide().element(id).expect("the table").frame;
    assert!(!ed.switch_object(ObjectKind::Table), "it is one");
    assert!(ed.switch_object(ObjectKind::Chart));
    let chart = ed.slide().element(id).expect("the chart");
    assert!(matches!(&chart.kind, ElementKind::Chart { title, .. } if title == "Chart title"));
    assert_eq!(chart.frame, frame);
    ed.go_to(0);
    assert!(ed.replace_with_picture(id, "media/a.png"), "the slide on the screen may be another one by now");
    assert!(matches!(&ed.deck.slides[1].element(id).expect("the picture").kind, ElementKind::Image { media, .. } if media == "media/a.png"));
    assert!(ed.undo() && ed.undo());
    assert!(matches!(ed.deck.slides[1].element(id).expect("the table").kind, ElementKind::Table { .. }));
    assert!(!ed.replace_with_picture(9_999, "media/a.png"));
    let shape = ed.insert_shape(ShapeKind::Rect);
    ed.selection.click(shape);
    assert!(!ed.switch_object(ObjectKind::Chart), "a shape is no object of the text");
}
