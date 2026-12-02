//! A sheet row runs the command of the row it is: a task's rows and File's rows.

use super::*;

#[test]
fn a_task_sheet_row_runs_its_command_and_the_destructive_one_is_delete() {
    for (i, row) in nav::SHEET.iter().enumerate() {
        let sheet = Sheet::Task("t".into());
        assert_eq!(chosen(Some(&sheet), nav::sheet_tag(i)), Some(command_of(row.action)));
    }
    assert_eq!(command_of(SheetAction::Delete), Command::Delete);
    assert_eq!(command_of(SheetAction::Start), Command::Start);
    assert_eq!(command_of(SheetAction::Today), Command::DueToday);
    assert_eq!(command_of(SheetAction::Tomorrow), Command::DueTomorrow);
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
