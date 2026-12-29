//! File's old items: every row of the menu runs a command, and the ones that need a page say so.

use super::*;

#[test]
fn every_row_of_the_menu_runs_a_different_command() {
    let mut seen: Vec<Action> = Vec::new();
    for row in &nav::MORE {
        if let MoreRow::Item { action, .. } = row {
            let command = action_of(*action);
            assert!(!seen.contains(&command), "{command:?} twice");
            seen.push(command);
        }
    }
    assert!(seen.contains(&Action::Share), "a link that somebody sent is opened there");
}

#[test]
fn the_close_row_closes_the_window_and_the_new_rows_make_pages_and_notebooks() {
    assert_eq!(action_of(MoreAction::Close), Action::CloseWindow);
    assert_eq!(action_of(MoreAction::NewPage), Action::NewPage);
    assert_eq!(action_of(MoreAction::NewNotebook), Action::NewNotebook);
    assert_eq!(action_of(MoreAction::OpenFile), Action::OpenFile);
    assert_eq!(action_of(MoreAction::ExportPdf), Action::ExportPdf);
    assert_eq!(action_of(MoreAction::ExportText), Action::ExportText);
}
