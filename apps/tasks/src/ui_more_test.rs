//! File's old items: each row has a command, the menu is made of the same rows as the sheet.

use super::*;

#[test]
fn every_row_of_the_more_button_runs_one_command_and_no_two_run_the_same() {
    let commands: Vec<Command> = nav::more_sheet_rows().into_iter().map(|row| command_of(row.2)).collect();
    for (i, a) in commands.iter().enumerate() {
        assert!(!commands[i + 1..].contains(a), "{a:?} stands twice");
    }
    assert_eq!(command_of(MoreAction::Close), Command::Close);
    assert_eq!(command_of(MoreAction::NewList), Command::NewList);
}

#[test]
fn the_menu_has_a_line_where_the_rows_have_one_and_two_rows_more_than_the_sheet() {
    let rows = nav::MORE.len();
    let lines = nav::MORE.iter().filter(|r| matches!(r, MoreRow::Separator)).count();
    // (the keys and Close: `nav::more_sheet_rows`)
    assert_eq!(rows - lines, nav::more_sheet_rows().len() + 2);
}
