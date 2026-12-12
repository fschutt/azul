//! The commands only the palette and the keys run ([`extras`]) and their names in the keymaps.

use super::*;
use crate::{
    commands::folder_root,
    keymap::{self, Keymap, MetaKey},
};

fn named_once(all: &[Action]) {
    let mut names: Vec<&str> = all.iter().map(|a| a.name()).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before, "no two commands share a name");
}

#[test]
fn every_command_is_found_by_its_name_and_has_words() {
    let mut all: Vec<Action> = ACTIONS.to_vec();
    all.extend(extras());
    named_once(&all);
    for a in all {
        assert_eq!(Action::from_name(a.name()), Some(a), "{a:?}");
        assert!(!a.label().is_empty() && !a.category().is_empty() && !a.icon().is_empty(), "{a:?}");
    }
    assert_eq!(Action::from_name("  save "), Some(Action::Save), "a name is read without its white space");
    assert_eq!(Action::from_name("no-such-command"), None);
}

#[test]
fn no_extra_is_a_command_of_the_menu_bar() {
    for a in extras() {
        assert!(!ACTIONS.contains(&a), "{a:?} is in the table of the menu");
    }
}

#[test]
fn every_command_the_emacs_keys_name_exists() {
    for (chord, command) in keymap::EMACS {
        if *command != keymap::VIEW {
            assert!(Action::from_name(command).is_some(), "{chord} runs {command}, which is no command");
        }
    }
}

#[test]
fn the_palette_lists_the_extras_that_have_something_to_act_on() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    let none = available(&st);
    assert!(none.contains(&Action::UseKeymap(Preset::Emacs)), "the keys not in force can be chosen");
    assert!(!none.contains(&Action::UseKeymap(Preset::Standard)), "the keys in force are not offered");
    assert!(none.contains(&Action::OpenKeymapFile));
    assert!(!none.contains(&Action::Text(TextCommand::KillLine)), "no file: nothing to kill in");
    assert!(!none.contains(&Action::SetMark));

    let grammar = st.grammar();
    st.tabs.open(crate::app::Doc::open(1, &folder_root(std::path::Path::new("/tmp/p")), "a.rs", b"x", &grammar));
    let some = available(&st);
    assert!(some.contains(&Action::Text(TextCommand::KillLine)));
    assert!(some.contains(&Action::SetMark) && some.contains(&Action::RevertFile));
    assert!(!some.contains(&Action::CommandPalette), "the palette does not list itself");
}

#[test]
fn the_keys_of_a_command_are_the_keymaps_in_force() {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    assert_eq!(Action::Save.keys_in(&st), "Mod+S", "the standard keys: the table's");
    assert_eq!(Action::Text(TextCommand::LineEnd).keys_in(&st), "");
    st.keymap = Keymap::new(Preset::Emacs, false, MetaKey::Command, &[]);
    assert_eq!(Action::Text(TextCommand::LineEnd).keys_in(&st), "Ctrl+E");
    assert_eq!(Action::Save.keys_in(&st), "Ctrl+S");
    assert_eq!(Action::QuickOpen.keys_in(&st), "Ctrl+O");
    // The user's chords are laid over the standard keys too.
    st.keymap = Keymap::new(Preset::Standard, false, MetaKey::Command, &[("Ctrl+Alt+K".to_string(), "kill-line".to_string())]);
    assert_eq!(Action::Text(TextCommand::KillLine).keys_in(&st), "Ctrl+Alt+K");
    assert_eq!(Action::Save.keys_in(&st), "Mod+S");
}
