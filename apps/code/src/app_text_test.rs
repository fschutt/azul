//! The text commands of a file ([`Doc::run_text`] and the mark, the kill, the tabs before a save).

use std::path::Path;

use super::*;
use crate::commands::folder_root;

fn doc(name: &str, text: &str) -> Doc {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    let grammar = st.grammar();
    Doc::open(1, &folder_root(Path::new("/tmp/project")), name, text.as_bytes(), &grammar)
}

fn text_of(doc: &Doc) -> String {
    doc.with_text(|t| t.buffer.text()).unwrap()
}

fn caret_at(doc: &mut Doc, line: usize, column: usize) {
    doc.view.set_cursor(position(Pos::new(line, column)));
}

#[test]
fn a_mark_makes_the_motions_extend_the_selection_from_it() {
    let mut d = doc("a.txt", "alpha beta\ngamma");
    caret_at(&mut d, 0, 0);
    assert_eq!(d.set_mark(), Pos::new(0, 0));
    d.run_text(TextCommand::WordRight, 4, 80).expect("it moves");
    assert_eq!(d.selection(), (Pos::new(0, 0), Pos::new(0, 5)));
    d.run_text(TextCommand::WordRight, 4, 80).expect("it moves");
    assert_eq!(d.selection(), (Pos::new(0, 0), Pos::new(0, 10)), "the anchor stays on the mark");
    assert_eq!(d.selected_text().as_deref(), Some("alpha beta"));
}

#[test]
fn without_a_mark_a_motion_only_moves_the_caret() {
    let mut d = doc("a.txt", "alpha beta\ngamma");
    caret_at(&mut d, 0, 3);
    d.run_text(TextCommand::LineEnd, 4, 80).unwrap();
    assert_eq!(d.selection(), (Pos::new(0, 10), Pos::new(0, 10)));
    assert_eq!(d.selected_text(), None);
}

#[test]
fn a_click_after_the_mark_drops_the_mark() {
    let mut d = doc("a.txt", "alpha beta\ngamma");
    caret_at(&mut d, 0, 0);
    d.set_mark();
    caret_at(&mut d, 1, 2);
    d.run_text(TextCommand::CharRight, 4, 80).unwrap();
    assert_eq!(d.mark, None);
    assert_eq!(d.selection(), (Pos::new(1, 3), Pos::new(1, 3)), "the move did not extend from the old mark");
}

#[test]
fn the_caret_and_the_mark_swap() {
    let mut d = doc("a.txt", "alpha beta");
    assert!(!d.exchange_mark(), "no mark: nothing to swap");
    caret_at(&mut d, 0, 2);
    d.set_mark();
    d.run_text(TextCommand::LineEnd, 4, 80).unwrap();
    assert!(d.exchange_mark());
    assert_eq!(d.selection(), (Pos::new(0, 10), Pos::new(0, 2)), "the caret is where the mark was");
    assert_eq!(d.mark, Some(Pos::new(0, 10)));
}

#[test]
fn a_selection_is_cut_as_one_undo_step() {
    let mut d = doc("a.txt", "alpha beta\ngamma");
    d.view.select(position(Pos::new(0, 0)), position(Pos::new(1, 2)));
    assert_eq!(d.kill_region().as_deref(), Some("alpha beta\nga"));
    assert_eq!(text_of(&d), "mma");
    assert_eq!(d.selection(), (Pos::new(0, 0), Pos::new(0, 0)));
    assert!(d.dirty);
    d.undo_redo(false);
    assert_eq!(text_of(&d), "alpha beta\ngamma");
    assert_eq!(d.kill_region(), None, "nothing selected: nothing is cut");
}

#[test]
fn a_kill_hands_back_the_text_it_took() {
    let mut d = doc("a.txt", "alpha beta\ngamma");
    caret_at(&mut d, 0, 5);
    let done = d.run_text(TextCommand::KillLine, 4, 80).unwrap();
    assert_eq!(done.killed.as_deref(), Some(" beta"));
    assert_eq!(text_of(&d), "alpha\ngamma");
    let done = d.run_text(TextCommand::KillLine, 4, 80).unwrap();
    assert_eq!(done.killed.as_deref(), Some("\n"), "at the end of a line the break goes");
    assert_eq!(text_of(&d), "alphagamma");
}

#[test]
fn a_command_that_changes_the_text_ends_the_mark() {
    let mut d = doc("a.txt", "one\ntwo");
    caret_at(&mut d, 0, 0);
    d.set_mark();
    d.run_text(TextCommand::DuplicateLine, 4, 80).unwrap();
    assert_eq!(d.mark, None);
    assert_eq!(text_of(&d), "one\none\ntwo");
}

#[test]
fn tabs_are_cleared_before_a_save_except_in_a_language_that_needs_them() {
    let mut rust = doc("main.rs", "fn main() {\n\tlet a = 1;\t// one\n}");
    caret_at(&mut rust, 1, 1);
    assert!(rust.untabify(4));
    assert_eq!(text_of(&rust), "fn main() {\n    let a = 1;  // one\n}");
    assert_eq!(rust.selection().1, Pos::new(1, 4), "the caret stays after the same text");
    assert!(!rust.untabify(4), "nothing left to change");

    let mut go = doc("main.go", "func main() {\n\tprintln()\n}");
    assert!(!go.untabify(4));
    assert_eq!(text_of(&go), "func main() {\n\tprintln()\n}");
}

#[test]
fn the_settings_default_to_the_keys_in_force() {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    assert_eq!(st.keymap.preset(), Preset::Standard);
    assert!(!st.untabify_on_save());
    assert_eq!(st.fill_column(), textops::FILL_COLUMN);
    assert!(!st.sync_keymap(), "no settings: the keys stay");
    st.remake_keymap(Preset::Emacs);
    assert!(st.untabify_on_save(), "the Emacs keys clear tabs on save");
    assert_eq!(st.keymap.keys_of("line-start"), "Ctrl+A");
}
