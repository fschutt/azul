//! The window's keys: the shortcut table of the editor, as the app answers them.

use super::*;

fn key(code: VirtualKeyCode, primary: bool, shift: bool) -> Option<Command> {
    editor_shortcut(code, primary, shift, false, false, Screen::Editor)
}

#[test]
fn mod_shift_n_shows_and_hides_the_notes_pane_and_mod_n_makes_a_deck() {
    assert_eq!(key(VirtualKeyCode::N, true, true), Some(Command::ToggleNotes));
    assert_eq!(key(VirtualKeyCode::N, true, false), Some(Command::NewDeck));
    assert_eq!(key(VirtualKeyCode::N, false, true), None);
}

#[test]
fn mod_m_makes_the_slide_the_ribbon_and_the_rail_make() {
    assert_eq!(key(VirtualKeyCode::M, true, false), Some(Command::NewSlide(NEW_SLIDE_LAYOUT)));
}

#[test]
fn the_show_starts_from_the_first_slide_or_from_the_current_one() {
    assert_eq!(key(VirtualKeyCode::F5, false, false), Some(Command::StartShow { from_current: false }));
    assert_eq!(key(VirtualKeyCode::F5, false, true), Some(Command::StartShow { from_current: true }));
}

#[test]
fn the_slide_keys_work_only_while_the_canvas_has_the_keys() {
    let slide_keys = |code| editor_shortcut(code, true, false, true, false, Screen::Editor);
    let typing = |code| editor_shortcut(code, true, false, false, false, Screen::Editor);
    assert_eq!(slide_keys(VirtualKeyCode::Z), Some(Command::Text(TextTool::Undo)));
    assert_eq!(typing(VirtualKeyCode::Z), None, "in a text field Mod+Z is the field's");
    assert_eq!(slide_keys(VirtualKeyCode::D), Some(Command::Duplicate));
    assert_eq!(slide_keys(VirtualKeyCode::Y), Some(Command::Text(TextTool::Redo)));
    assert_eq!(editor_shortcut(VirtualKeyCode::Z, true, true, true, false, Screen::Editor), Some(Command::Text(TextTool::Redo)), "a Mac's Redo is no Undo");
}

#[test]
fn escape_leaves_the_text_or_the_backstage() {
    assert_eq!(
        editor_shortcut(VirtualKeyCode::Escape, false, false, false, true, Screen::Editor),
        Some(Command::StopEditing)
    );
    assert_eq!(
        editor_shortcut(VirtualKeyCode::Escape, false, false, false, false, Screen::Backstage),
        Some(Command::CloseBackstage)
    );
    assert_eq!(editor_shortcut(VirtualKeyCode::Escape, false, false, false, false, Screen::Editor), None);
}

#[test]
fn the_shortcut_table_lists_the_notes_key_in_a_group_of_its_own() {
    assert!(SHORTCUTS.iter().any(|s| s.keys == "Mod+Shift+N"));
    assert_eq!(SHORTCUTS.len(), 21);
}

#[test]
fn the_keys_of_every_app_work_for_decks_too() {
    assert_eq!(key(VirtualKeyCode::O, true, false), Some(Command::OpenBackstage(BackstagePage::Open)));
    assert_eq!(key(VirtualKeyCode::W, true, false), Some(Command::CloseDeck));
    assert_eq!(key(VirtualKeyCode::P, true, false), Some(Command::ExportPdf));
    assert_eq!(key(VirtualKeyCode::P, false, false), None);
}
