//! The phone's sheets: which command a row runs.

use super::*;

#[test]
fn the_rows_of_a_pages_sheet_run_the_commands_of_the_ribbon() {
    assert_eq!(command(SheetAction::TogglePin, false), Action::Pin);
    assert_eq!(command(SheetAction::Move, false), Action::MovePage);
    assert_eq!(command(SheetAction::History, false), Action::History);
    assert_eq!(command(SheetAction::ExportPdf, false), Action::ExportPdf);
    assert_eq!(command(SheetAction::ExportMarkdown, false), Action::ExportMarkdown);
}

#[test]
fn the_red_row_is_the_trash_and_for_a_page_already_there_it_deletes_for_good() {
    assert_eq!(command(SheetAction::Delete, false), Action::Trash);
    assert_eq!(command(SheetAction::Delete, true), Action::DeleteForever);
}

#[test]
fn a_chosen_tag_leads_to_its_command_in_either_sheet() {
    let page = Sheet::Page("p".into());
    for (i, row) in nav::SHEET.iter().enumerate() {
        assert_eq!(chosen(Some(&page), nav::sheet_tag(i), false), Some(command(row.action, false)));
    }
    assert_eq!(chosen(Some(&page), RESTORE_TAG, true), Some(Action::Restore));
    assert_eq!(chosen(Some(&page), RESTORE_TAG, false), None, "only a page in the Trash has the row");
    assert_eq!(chosen(Some(&page), 0, false), None);
    for (i, (_, _, action)) in nav::more_sheet_rows().into_iter().enumerate() {
        assert_eq!(chosen(Some(&Sheet::File), nav::more_tag(i), false), Some(ui_more::action_of(action)));
    }
    assert_eq!(chosen(None, 1, false), None, "no sheet is open");
}
