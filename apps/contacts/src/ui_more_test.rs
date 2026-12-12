//! File's `...`: every row of the list runs a command of its own and the menu has the lines the
//! sheet leaves out.

use super::*;

#[test]
fn every_item_of_the_list_runs_its_own_command() {
    let mut ran: Vec<Action> = nav::more_sheet_rows().into_iter().map(|(_, _, a)| action_of(a)).collect();
    let count = ran.len();
    ran.dedup();
    assert_eq!(ran.len(), count, "no two rows run the same command");
    assert_eq!(action_of(MoreAction::Close), Action::CloseWindow);
    assert_eq!(action_of(MoreAction::Import), Action::Import);
}

#[test]
fn the_exports_wait_for_contacts_and_nothing_else_does() {
    let app = crate::ui::ui_test::empty_app();
    assert_eq!(why_not(&app, MoreAction::ExportList), Some("azcontacts-nothing-to-export"));
    assert_eq!(why_not(&app, MoreAction::PrintList), Some("azcontacts-nothing-to-export"));
    assert_eq!(why_not(&app, MoreAction::Import), None);
    assert_eq!(why_not(&app, MoreAction::Settings), None);
    assert_eq!(why_not(&app, MoreAction::Close), None);
}
