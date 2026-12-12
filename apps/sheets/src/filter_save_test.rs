//! A filter shows or hides rows. The file the workbook came from gets the rows shown or hidden, with the chart and the picture it had, as
//! long as the sheet stores no conditions of a filter that the rows would no longer fit.

use azoffice::{
    package::read_part,
    patch::{self, Patch},
};

use super::{
    sheets_save_test::{loaded, on, Session},
    *,
};
use crate::{engine::CellArea, ironcalc_engine::IronCalcEngine};

/// A workbook of one sheet: a header and three rows (a, b, a) in column A, the rows `hidden` hidden, a chart and a picture. With
/// `conditions` the sheet stores the conditions of a filter.
fn filtered(hidden: &[i32], conditions: bool) -> Vec<u8> {
    let mut e = IronCalcEngine::new_empty();
    for (row, text) in [(1, "Kind"), (2, "a"), (3, "b"), (4, "a")] {
        e.set_cell_input(on(0, row, 1), text).unwrap();
    }
    for &row in hidden {
        e.set_rows_hidden(0, row, row, true).unwrap();
    }
    let bytes = e.save_xlsx().unwrap();
    let info = patch::listing(&bytes).unwrap();
    let mut extra = Patch::default();
    extra.set("xl/charts/chart1.xml", b"<c:chartSpace/>".to_vec(), &info);
    extra.set("xl/media/image1.png", vec![1, 2, 3, 4], &info);
    if conditions {
        let sheet = String::from_utf8(read_part(&bytes, "xl/worksheets/sheet1.xml", 1 << 20).unwrap()).unwrap();
        let condition = "</sheetData><autoFilter ref=\"A1:A4\"><filterColumn colId=\"0\"><filters><filter val=\"a\"/></filters></filterColumn></autoFilter>";
        assert!(sheet.contains("</sheetData>"));
        extra.set("xl/worksheets/sheet1.xml", sheet.replace("</sheetData>", condition).into_bytes(), &info);
    }
    patch::apply(&bytes, &extra).unwrap()
}

fn column_a(height: i32) -> CellArea {
    CellArea { sheet: 0, row: 1, column: 1, width: 1, height }
}

fn keep(text: &str, height: i32) -> Command {
    Command::Filter { area: column_a(height), column: 1, keep: Some(text.to_string()) }
}

#[test]
fn a_filter_hides_the_rows_it_does_not_keep_and_the_file_it_came_from_says_so() {
    let original = filtered(&[], false);
    let mut session = Session::open(&original);
    session.run(keep("a", 4));
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let saved = reply.saved.expect("the bytes");
    let back = loaded(&saved);
    let hidden: Vec<bool> = (1..=4).map(|row| back.row_hidden(0, row)).collect();
    assert_eq!(hidden, [false, false, true, false], "the header stays, row 3 holds b");
    let cmp = patch::compare(&original, &saved).unwrap();
    assert_eq!(cmp.changed, ["xl/worksheets/sheet1.xml"]);
    assert!(cmp.same.contains(&"xl/charts/chart1.xml".to_string()) && cmp.same.contains(&"xl/media/image1.png".to_string()), "{cmp:?}");
    assert_eq!(back.cell_input(on(0, 3, 1)), "b", "the hidden row keeps its cells");
}

#[test]
fn a_cleared_filter_shows_the_rows_again() {
    let original = filtered(&[3], false);
    assert!(loaded(&original).row_hidden(0, 3), "the file has the row hidden");
    let mut session = Session::open(&original);
    session.run(Command::Filter { area: column_a(4), column: 1, keep: None });
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let saved = reply.saved.expect("the bytes");
    assert!(!loaded(&saved).row_hidden(0, 3));
    assert_eq!(patch::compare(&original, &saved).unwrap().changed, ["xl/worksheets/sheet1.xml"]);
}

#[test]
fn a_row_outside_the_filtered_area_keeps_the_state_the_file_has() {
    let original = filtered(&[4], false);
    let mut session = Session::open(&original);
    session.run(keep("a", 3));
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let back = loaded(&reply.saved.expect("the bytes"));
    let hidden: Vec<bool> = (1..=4).map(|row| back.row_hidden(0, row)).collect();
    assert_eq!(hidden, [false, false, true, true], "row 3 is hidden by the filter, row 4 by the file");
}

#[test]
fn a_filter_that_is_undone_leaves_the_rows_as_the_file_has_them() {
    let original = filtered(&[], false);
    let mut session = Session::open(&original);
    session.run(keep("a", 4));
    session.run(Command::Undo);
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let back = loaded(&reply.saved.expect("the bytes"));
    assert!((1..=4).all(|row| !back.row_hidden(0, row)));
}

#[test]
fn a_sheet_that_stores_the_conditions_of_a_filter_is_not_written_with_rows_the_conditions_do_not_pick() {
    let original = filtered(&[], true);
    let mut session = Session::open(&original);
    session.run(keep("b", 4));
    assert_eq!(session.save().lossy, vec!["azsheets-lossy-filter"]);
    // the conditions are no obstacle to a cell that is changed
    let mut edit = Session::open(&original);
    edit.run(Command::SetInput { at: on(0, 2, 1), input: "c".into() });
    let reply = edit.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let saved = reply.saved.expect("the bytes");
    let sheet = String::from_utf8(read_part(&saved, "xl/worksheets/sheet1.xml", 1 << 20).unwrap()).unwrap();
    assert!(sheet.contains("<filterColumn colId=\"0\">"), "{sheet}");
}

#[test]
fn a_filter_over_more_rows_than_a_patch_writes_is_a_loss_the_save_names() {
    let mut e = IronCalcEngine::new_empty();
    e.set_cell_input(on(0, 1, 1), "Kind").unwrap();
    e.set_cell_input(on(0, 12_000, 1), "a").unwrap();
    let original = e.save_xlsx().unwrap();
    let mut session = Session::open(&original);
    session.run(keep("a", 12_000));
    assert_eq!(session.save().lossy, vec!["azsheets-lossy-filter"]);
}

#[test]
fn rows_inserted_after_a_filter_are_no_rows_the_filter_hid() {
    let original = filtered(&[], false);
    let mut session = Session::open(&original);
    session.run(keep("a", 4));
    session.run(Command::InsertRows { sheet: 0, row: 1, count: 1 });
    assert_eq!(session.save().lossy, vec!["azsheets-lossy-rows"]);
}

#[test]
fn a_filter_is_classified_as_the_rows_below_its_header() {
    let area = CellArea { sheet: 1, row: 2, column: 1, width: 2, height: 5 };
    assert_eq!(classify(&Command::Filter { area, column: 1, keep: None }), Class::Layout(Touch::Filter { sheet: 1, first: 3, last: 6 }));
}
