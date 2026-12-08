//! A sheet row runs the command of the row it is: a task's rows and File's rows.

use super::*;

#[test]
fn a_task_sheet_row_runs_its_command_and_the_destructive_one_is_delete() {
    for (i, row) in nav::SHEET.iter().enumerate() {
        let sheet = Sheet::Task("t".into());
        assert_eq!(chosen(Some(&sheet), nav::sheet_tag(i)), command_of(row.action));
    }
    assert_eq!(command_of(SheetAction::Delete), Some(Command::Delete));
    assert_eq!(command_of(SheetAction::Start), Some(Command::Start));
    assert_eq!(command_of(SheetAction::Today), Some(Command::DueToday));
    assert_eq!(command_of(SheetAction::Tomorrow), Some(Command::DueTomorrow));
}

#[test]
fn the_move_to_row_runs_no_command_it_opens_the_sheet_of_the_lists() {
    assert_eq!(command_of(SheetAction::MoveTo), None);
    let place = nav::SHEET.iter().position(|row| row.action == SheetAction::MoveTo).expect("the sheet has a Move to row");
    assert_eq!(chosen(Some(&Sheet::Task("t".into())), nav::sheet_tag(place)), None);
    assert_eq!(chosen(Some(&Sheet::MoveTo("t".into())), move_tag(0)), None, "a list of the move sheet is not a command");
}

#[test]
fn a_list_of_the_move_sheet_is_its_place_in_the_sidebars_order_plus_one() {
    for place in 0..5 {
        assert_eq!(move_place_of(move_tag(place)), Some(place));
    }
    assert_eq!(move_place_of(0), None, "tag 0 is no row");
}

#[test]
fn a_files_sheet_row_runs_the_command_of_the_menus_row() {
    for (i, (_, _, action)) in nav::more_sheet_rows().into_iter().enumerate() {
        assert_eq!(chosen(Some(&Sheet::File), nav::more_tag(i)), Some(ui_more::command_of(action)));
    }
}

#[test]
fn a_tag_no_row_has_and_no_sheet_run_nothing() {
    assert_eq!(chosen(Some(&Sheet::File), 0), None);
    assert_eq!(chosen(Some(&Sheet::File), 99), None);
    assert_eq!(chosen(Some(&Sheet::Task("t".into())), 99), None);
    assert_eq!(chosen(None, 1), None);
}
