//! The sheet of a workbook row: which row asks for what, and that a desktop has no sheet.

use std::path::PathBuf;

use super::*;

#[test]
fn every_row_has_its_own_tag_and_a_tag_names_its_row() {
    let rows = [Row::Show, Row::Collab, Row::ExportCsv, Row::ExportPdf, Row::Close];
    for (i, a) in rows.iter().enumerate() {
        assert_ne!(a.tag(), 0, "tag 0 is no row");
        assert_eq!(Row::of_tag(a.tag()), Some(*a));
        for b in &rows[i + 1..] {
            assert_ne!(a.tag(), b.tag(), "two rows share a tag");
        }
    }
    assert_eq!(Row::of_tag(0), None);
    assert_eq!(Row::of_tag(99), None);
}

#[test]
fn only_the_export_rows_export_and_each_runs_its_own_export() {
    assert_eq!(Row::ExportCsv.export(), Some(Action::ExportCsv));
    assert_eq!(Row::ExportPdf.export(), Some(Action::ExportPdf));
    assert_eq!(Row::Show.export(), None);
    assert_eq!(Row::Collab.export(), None);
    assert_eq!(Row::Close.export(), None);
}

#[test]
fn the_collaboration_row_offers_the_state_the_workbook_is_not_in() {
    assert_ne!(collab_key(true), collab_key(false));
}

#[test]
fn a_desktop_has_no_sheet_and_a_phone_has_one_only_while_a_row_was_pressed_and_held() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    let app = RefAny::new(());
    assert!(sheet(&s, &app, true).is_none(), "no row was pressed");
    s.sheet_book = Some(s.doc.id.clone());
    assert!(sheet(&s, &app, false).is_none(), "a desktop has the ribbon and the keys");
    assert!(sheet(&s, &app, true).is_some());
    s.sheet_book = Some("a workbook that is not open".to_string());
    assert!(sheet(&s, &app, true).is_none(), "a row that is not there");
}

#[test]
fn the_quadrant_is_chart_function_percent_and_more_and_enter_cancel_sum_and_more_while_a_cell_is_edited() {
    let idle: Vec<Action> = crate::quadrant_actions(false).iter().map(|(_, _, action)| *action).collect();
    assert_eq!(idle, [Action::Chart, Action::InsertFunction, Action::FormatPercent, Action::MoreMenu]);
    let editing: Vec<Action> = crate::quadrant_actions(true).iter().map(|(_, _, action)| *action).collect();
    assert_eq!(editing, [Action::CommitEdit, Action::CancelEdit, Action::AutoSum, Action::MoreMenu]);
}

#[test]
fn the_menu_of_the_dots_is_a_phones_and_holds_sum_fill_undo_and_the_file_pages() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    let app = RefAny::new(());
    assert!(more_sheet(&s, &app, true).is_none(), "the dots were not pressed");
    s.more_menu = true;
    assert!(more_sheet(&s, &app, false).is_none(), "a desktop has the ribbon");
    assert!(more_sheet(&s, &app, true).is_some());
    let actions: Vec<Action> = MORE_ROWS.iter().map(|(_, _, action)| *action).collect();
    assert_eq!(actions, [Action::AutoSum, Action::FillYellow, Action::Undo, Action::FilePages]);
}
