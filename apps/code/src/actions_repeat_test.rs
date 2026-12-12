//! Repeat Last Command: the command is found by its name, the palette lists it once a command has run.

use super::*;

#[test]
fn repeat_last_command_is_found_by_its_name_and_the_emacs_keys_run_it() {
    assert_eq!(Action::from_name("repeat-last-command"), Some(Action::RepeatCommand));
    let bound = crate::keymap::EMACS.iter().find(|(_, command)| *command == "repeat-last-command");
    assert!(bound.is_some(), "the Emacs keys bind it");
}

#[test]
fn the_palette_lists_repeat_last_command_only_after_a_command_ran() {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    assert!(!available(&st).contains(&Action::RepeatCommand));
    st.last_action = Some(Action::ToggleSideBar);
    assert!(available(&st).contains(&Action::RepeatCommand));
}
