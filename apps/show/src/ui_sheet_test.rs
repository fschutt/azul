//! The sheet of a deck row: which row asks for what.

use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{
    app::OpenDeck,
    args::Args,
    model::{Deck, SlideSize, Theme},
};

#[test]
fn the_rows_show_close_and_switch_collaboration_for_the_deck_the_sheet_is_for() {
    assert_eq!(command_of(SHOW, 2, false), Some(Command::SwitchDeck(2)));
    assert_eq!(command_of(CLOSE, 2, true), Some(Command::CloseDeckAt(2)));
    assert_eq!(command_of(0, 2, false), None);
    assert_eq!(command_of(99, 2, false), None);
}

#[test]
fn the_export_rows_export_the_deck_the_sheet_is_for_not_the_shown_one() {
    assert_eq!(command_of(EXPORT_PDF, 3, false), Some(Command::ExportOf(3, Export::Pdf)));
    assert_eq!(command_of(EXPORT_DECK, 0, true), Some(Command::ExportOf(0, Export::Deck)));
    assert_eq!(command_of(EXPORT_PPTX, 1, false), Some(Command::ExportOf(1, Export::Pptx)));
    let tags = [SHOW, COLLAB, CLOSE, EXPORT_PDF, EXPORT_DECK, EXPORT_PPTX];
    for (i, a) in tags.iter().enumerate() {
        assert_ne!(*a, 0, "tag 0 is no row");
        for b in &tags[i + 1..] {
            assert_ne!(a, b, "two rows share a tag");
        }
    }
}

#[test]
fn the_collaboration_row_asks_for_the_state_the_deck_is_not_in() {
    assert_eq!(command_of(COLLAB, 1, false), Some(Command::Collab(1, true)));
    assert_eq!(command_of(COLLAB, 1, true), Some(Command::Collab(1, false)));
    assert_ne!(collab_key(true), collab_key(false), "the row says what it would do");
}

#[test]
fn a_desktop_has_no_sheet_and_a_phone_has_one_only_while_a_row_was_pressed_and_held() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(Deck::new("a", "Alpha", Theme::office(), SlideSize::Wide), HashMap::new(), true));
    assert!(sheet(&st, &RefAny::new(()), true).is_none(), "no row was pressed");
    st.sheet_deck = Some(0);
    assert!(sheet(&st, &RefAny::new(()), false).is_none(), "a desktop has the ribbon and the keys");
    assert!(sheet(&st, &RefAny::new(()), true).is_some());
    st.sheet_deck = Some(5);
    assert!(sheet(&st, &RefAny::new(()), true).is_none(), "a row that is not there");
}
