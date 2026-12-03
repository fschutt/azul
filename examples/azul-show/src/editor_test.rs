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
fn the_title_the_deck_has_already_is_no_change() {
    let mut ed = editor();
    assert!(!ed.rename("Azlin Workspace"));
    assert!(!ed.dirty, "nothing changed, nothing to write");
    assert!(!ed.can_undo());
}
