//! The phone's sheets: which command a row runs.

use super::*;

#[test]
fn the_rows_of_a_pages_sheet_run_the_commands_of_the_ribbon() {
    assert_eq!(command(SheetAction::TogglePin, false), Action::Pin);
    assert_eq!(command(SheetAction::Move, false), Action::MovePage);
    assert_eq!(command(SheetAction::History, false), Action::History);
    assert_eq!(command(SheetAction::ExportPdf, false), Action::ExportPdf);
    assert_eq!(command(SheetAction::ExportMarkdown, false), Action::ExportMarkdown);
    assert_eq!(command(SheetAction::ExportText, false), Action::ExportText);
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

#[test]
fn a_pages_right_click_menu_lists_the_rows_of_its_sheet_and_a_page_in_the_trash_starts_with_restore() {
    let rows = page_rows(false, false);
    assert_eq!(rows.len(), nav::SHEET.len());
    for ((text, action), sheet_row) in rows.iter().zip(nav::SHEET.iter()) {
        assert_eq!(*text, sheet_row.label);
        assert_eq!(*action, command(sheet_row.action, false));
    }
    let in_trash = page_rows(true, false);
    assert_eq!(in_trash.len(), nav::SHEET.len() + 1);
    assert_eq!(in_trash[0], ("aznotes-restore", Action::Restore));
    assert_eq!(in_trash.last().cloned(), Some(("aznotes-delete-forever", Action::DeleteForever)), "the red row of a page in the Trash");
    assert_eq!(rows.last().map(|r| r.1.clone()), Some(Action::Trash));
}

#[test]
fn a_pinned_page_is_unpinned_by_the_row_that_pins_the_others() {
    let words = |pinned| page_rows(false, pinned)[0].0;
    assert_eq!(words(false), "aznotes-pin-page");
    assert_eq!(words(true), "aznotes-unpin-page");
    assert_eq!(page_rows(false, true)[0].1, page_rows(false, false)[0].1, "one command does both");
}

#[test]
fn a_notebooks_sheet_runs_a_new_notebook_inside_a_new_name_and_the_trash_on_its_path() {
    let sheet = Sheet::Notebook("Work/Offsite".into());
    let expect = [
        Action::NewNotebookIn("Work/Offsite".into()),
        Action::RenameNotebook("Work/Offsite".into()),
        Action::TrashNotebook("Work/Offsite".into()),
    ];
    assert_eq!(nav::NOTEBOOK_SHEET.len(), expect.len());
    for (i, want) in expect.iter().enumerate() {
        assert_eq!(chosen(Some(&sheet), nav::sheet_tag(i), false).as_ref(), Some(want));
    }
    assert_eq!(chosen(Some(&sheet), 0, false), None);
    assert_eq!(chosen(Some(&sheet), nav::NOTEBOOK_SHEET.len() + 1, false), None);
    assert!(nav::NOTEBOOK_SHEET.last().is_some_and(|r| r.danger && r.action == nav::NotebookAction::Trash));
    assert_eq!(nav::NOTEBOOK_SHEET.iter().filter(|r| r.danger).count(), 1);
}
