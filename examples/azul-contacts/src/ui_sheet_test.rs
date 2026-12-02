//! What a chosen row of a phone's sheet runs: the plain mapping, no window.

use super::*;
use crate::nav::MoreAction;

#[test]
fn every_row_of_a_contacts_sheet_runs_its_own_command() {
    let open = Sheet::Contact("a".into());
    let ran: Vec<Option<Action>> = (0..=nav::SHEET.len() + 1).map(|tag| chosen(Some(&open), false, tag)).collect();
    assert_eq!(ran[0], None, "no row has tag 0");
    assert_eq!(ran[1], Some(Action::Call(0)));
    assert_eq!(ran[2], Some(Action::Mail(0)));
    assert_eq!(ran[3], Some(Action::Share));
    assert_eq!(ran[4], Some(Action::ToggleFavourite));
    assert_eq!(ran[5], Some(Action::Edit));
    assert_eq!(ran[6], Some(Action::Delete));
    assert_eq!(ran[7], None, "no row past the last");
}

#[test]
fn the_question_runs_delete_or_keep_whatever_sheet_was_open() {
    for open in [None, Some(Sheet::File), Some(Sheet::Contact("a".into()))] {
        assert_eq!(chosen(open.as_ref(), true, DELETE_TAG), Some(Action::ConfirmDelete));
        assert_eq!(chosen(open.as_ref(), true, KEEP_TAG), Some(Action::KeepContact));
        assert_eq!(chosen(open.as_ref(), true, 3), None);
    }
}

#[test]
fn the_row_of_files_sheet_runs_the_item_at_its_place() {
    let rows = nav::more_sheet_rows();
    for (i, (_, _, action)) in rows.iter().enumerate() {
        assert_eq!(chosen(Some(&Sheet::File), false, i + 1), Some(ui_more::action_of(*action)));
    }
    assert_eq!(chosen(Some(&Sheet::File), false, 0), None);
    assert_eq!(chosen(Some(&Sheet::File), false, rows.len() + 1), None);
    assert_eq!(chosen(Some(&Sheet::File), false, 1), Some(ui_more::action_of(MoreAction::Import)));
}

#[test]
fn with_no_sheet_open_nothing_runs() {
    assert_eq!(chosen(None, false, 1), None);
}

#[test]
fn deleting_is_the_last_row_and_it_asks_first() {
    assert_eq!(command(SheetAction::Delete), Action::Delete, "the row asks, the question deletes");
    assert_ne!(command(SheetAction::Delete), Action::ConfirmDelete);
}
