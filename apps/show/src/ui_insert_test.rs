//! The lists as widgets: the menu of a desktop, the action sheet of a phone and the words of the rows. No window.

use std::path::PathBuf;

use super::*;
use crate::{args::Args, insert::Group};

fn state() -> AppState {
    AppState::new(Args::default(), PathBuf::from("data"))
}

#[test]
fn the_words_of_an_entry_are_the_ribbons_own_and_a_shape_has_its_name() {
    let _words = crate::l10n::in_english();
    let entries = Overflow::Insert.entries();
    assert_eq!(text_of(&entries[0]), "Table");
    assert_eq!(text_of(&entries[1]), "Pictures");
    assert_eq!(text_of(&Overflow::Shapes.entries()[0]), "Rectangle");
    for entry in Overflow::Text.entries() {
        assert_ne!(text_of(&entry), "", "{entry:?}");
    }
}

#[test]
fn the_menu_of_the_plus_has_a_row_for_each_group_and_illustrations_is_a_submenu_of_its_actions() {
    let _words = crate::l10n::in_english();
    let menu = menu(&RefAny::new(()), Overflow::Insert);
    let rows = menu.items.as_ref();
    assert_eq!(rows.len(), crate::insert::GROUPS.len());
    let counts: Vec<usize> = rows
        .iter()
        .map(|row| match row {
            MenuItem::String(item) => item.children.as_ref().len(),
            _ => 0,
        })
        .collect();
    assert_eq!(counts, vec![0, 0, Group::Illustrations.entries().len(), 0, 0]);
}

#[test]
fn a_desktop_has_no_action_sheet_and_a_phone_has_one_only_while_a_list_is_open() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    let app = RefAny::new(());
    assert!(sheet(&st, &app, true).is_none(), "no list was opened");
    st.insert_sheet = Some(Overflow::Insert);
    assert!(sheet(&st, &app, false).is_none(), "a desktop has the menu at the button");
    assert!(sheet(&st, &app, true).is_some());
}
