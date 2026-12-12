//! A workbook that came from a file is saved with the sizes, the merged cells, the panes and the grid lines the person gave it, written into
//! the file it came from: no other part of the package changes, and the save does not say that anything is lost.

use std::sync::{mpsc::channel, Arc};

use azoffice::patch::{self, Patch};

use super::*;
use crate::{
    engine::CellArea,
    ironcalc_engine::IronCalcEngine,
    worker::{handle_with, EngineMsg, Reply, ViewRequest},
};

fn at(row: i32, column: i32) -> CellAddr {
    CellAddr::new(0, row, column)
}

/// A workbook of the engine with two parts the engine does not know: a chart and a picture.
fn workbook_with_a_chart() -> Vec<u8> {
    let mut e = IronCalcEngine::new_empty();
    e.set_cell_input(at(1, 1), "Region").unwrap();
    e.set_cell_input(at(1, 2), "42").unwrap();
    e.set_cell_input(at(2, 1), "=B1*2").unwrap();
    e.set_cell_input(at(3, 1), "north").unwrap();
    with_a_chart(&e.save_xlsx().unwrap())
}

fn with_a_chart(bytes: &[u8]) -> Vec<u8> {
    let info = patch::listing(bytes).unwrap();
    let mut extra = Patch::default();
    extra.set("xl/charts/chart1.xml", b"<c:chartSpace/>".to_vec(), &info);
    extra.set("xl/media/image1.png", vec![1, 2, 3, 4], &info);
    patch::apply(bytes, &extra).unwrap()
}

struct Session {
    engine: IronCalcEngine,
    origin: Origin,
    seq: u64,
}

impl Session {
    fn open(bytes: &[u8]) -> Self {
        let mut session = Self { engine: IronCalcEngine::new_empty(), origin: Origin::default(), seq: 0 };
        let reply = session.send(Command::Load { bytes: Arc::new(bytes.to_vec()), name: "book".into(), peek: None, token: None });
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        session
    }

    fn send(&mut self, command: Command) -> Reply {
        self.seq += 1;
        let (tx, _rx) = channel();
        let view = ViewRequest { sheet: 0, rows: vec![(1, 3)], columns: vec![(1, 3)], selection: Vec::new() };
        handle_with(&mut self.engine, &EngineMsg { seq: self.seq, command, view, reply: tx }, &mut self.origin)
    }

    fn run(&mut self, command: Command) {
        let reply = self.send(command);
        assert!(reply.result.is_ok(), "{:?}", reply.result);
    }

    fn save(&mut self) -> Reply {
        let reply = self.send(Command::Save);
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        reply
    }
}

fn loaded(bytes: &[u8]) -> IronCalcEngine {
    let mut e = IronCalcEngine::new_empty();
    e.load_xlsx(bytes, "back").unwrap();
    e
}

/// The save of `session`: the file, after the checks every layout save has to pass. Only the part of the sheet changed (and the style sheet
/// when `with_styles`: a merge centres its cell), and the chart and the picture are the original's.
fn saved_in_place(session: &mut Session, original: &[u8], with_styles: bool) -> Vec<u8> {
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "nothing is lost: {:?}", reply.lossy);
    let saved = reply.saved.expect("the bytes");
    let cmp = patch::compare(original, &saved).unwrap();
    assert!(cmp.same.contains(&"xl/charts/chart1.xml".to_string()) && cmp.same.contains(&"xl/media/image1.png".to_string()), "{cmp:?}");
    assert!(cmp.missing.is_empty() && cmp.new.is_empty(), "{cmp:?}");
    let mut expected = vec!["xl/worksheets/sheet1.xml".to_string()];
    if with_styles {
        expected.push("xl/styles.xml".to_string());
    }
    let mut changed = cmp.changed.clone();
    changed.sort();
    expected.sort();
    assert_eq!(changed, expected, "only the sheet changed");
    saved
}

#[test]
fn a_column_width_is_written_into_the_file_it_came_from() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    let before = loaded(&original);
    session.run(Command::ColumnWidth { sheet: 0, first: 2, last: 3, px: 180.0 });
    let saved = saved_in_place(&mut session, &original, false);
    let back = loaded(&saved);
    assert!((back.column_width(0, 2) - 180.0).abs() < 1e-6 && (back.column_width(0, 3) - 180.0).abs() < 1e-6, "{} {}", back.column_width(0, 2), back.column_width(0, 3));
    assert!((back.column_width(0, 1) - before.column_width(0, 1)).abs() < 1e-6, "the column next to them is as it was");
    assert_eq!(back.cell_input(at(2, 1)), "=B1*2", "the cells are as they were");
}

#[test]
fn a_row_height_is_written_into_the_file_it_came_from() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    let before = loaded(&original);
    session.run(Command::RowHeight { sheet: 0, first: 2, last: 3, px: 50.0 });
    session.run(Command::RowHeight { sheet: 0, first: 10, last: 10, px: 75.0 });
    let saved = saved_in_place(&mut session, &original, false);
    let back = loaded(&saved);
    for row in 2..=3 {
        assert!((back.row_height(0, row) - 50.0).abs() < 1e-6, "row {row}: {}", back.row_height(0, row));
    }
    assert!((back.row_height(0, 1) - before.row_height(0, 1)).abs() < 1e-6, "the row above is as it was");
    // a row with no cell is a row element of its own: 75 px are 48 points
    let sheet = String::from_utf8(azoffice::package::read_part(&saved, "xl/worksheets/sheet1.xml", 1 << 20).unwrap()).unwrap();
    assert!(sheet.contains("<row r=\"10\" ht=\"48\" customHeight=\"1\"/>"), "{sheet}");
}

#[test]
fn a_merge_is_written_into_the_file_it_came_from() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    session.run(Command::MergeCenter { area: CellArea::spanning(0, 3, 1, 3, 2) });
    let saved = saved_in_place(&mut session, &original, true);
    let back = loaded(&saved);
    assert_eq!(back.merges(0), vec![CellArea::spanning(0, 3, 1, 3, 2)]);
    assert_eq!(back.cell_input(at(3, 1)), "north", "the value of the merged cell stays");
    assert!(back.cell_own_style(at(3, 1)).h_align == crate::engine::HAlign::Center, "and it is centred");
}

#[test]
fn a_merge_the_file_has_is_taken_out_by_an_unmerge() {
    let mut e = IronCalcEngine::new_empty();
    e.set_cell_input(at(1, 1), "Title").unwrap();
    e.merge(CellArea::spanning(0, 1, 1, 1, 3)).unwrap();
    e.merge(CellArea::spanning(0, 4, 1, 5, 2)).unwrap();
    let original = with_a_chart(&e.save_xlsx().unwrap());
    assert_eq!(loaded(&original).merges(0).len(), 2);
    let mut session = Session::open(&original);
    session.run(Command::Unmerge { area: CellArea::cell(at(1, 1)) });
    let saved = saved_in_place(&mut session, &original, false);
    assert_eq!(loaded(&saved).merges(0), vec![CellArea::spanning(0, 4, 1, 5, 2)], "the other merge stays");
}

#[test]
fn frozen_panes_are_written_into_the_file_it_came_from_and_can_be_taken_away() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    session.run(Command::Freeze { sheet: 0, rows: 1, columns: 1 });
    let saved = saved_in_place(&mut session, &original, false);
    assert_eq!(loaded(&saved).frozen(0), (1, 1));
    // the saved file is the next original: its panes go again
    let mut again = Session::open(&saved);
    again.run(Command::Freeze { sheet: 0, rows: 0, columns: 0 });
    let back = saved_in_place(&mut again, &saved, false);
    assert_eq!(loaded(&back).frozen(0), (0, 0));
}

#[test]
fn hidden_grid_lines_are_written_into_the_file_it_came_from() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    assert!(loaded(&original).show_grid_lines(0));
    session.run(Command::GridLines { sheet: 0, show: false });
    let saved = saved_in_place(&mut session, &original, false);
    assert!(!loaded(&saved).show_grid_lines(0));
}

#[test]
fn a_layout_and_a_cell_changed_together_are_both_in_the_file() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    session.run(Command::SetInput { at: at(1, 2), input: "50".into() });
    session.run(Command::ColumnWidth { sheet: 0, first: 1, last: 1, px: 270.0 });
    session.run(Command::Freeze { sheet: 0, rows: 1, columns: 0 });
    let saved = saved_in_place(&mut session, &original, false);
    let back = loaded(&saved);
    assert_eq!(back.cell_input(at(1, 2)), "50");
    assert_eq!(back.cell_formatted(at(2, 1)), "100", "the formula was calculated again");
    assert!((back.column_width(0, 1) - 270.0).abs() < 1e-6);
    assert_eq!(back.frozen(0), (1, 0));
}

#[test]
fn a_width_that_was_set_and_set_back_is_the_width_the_file_had() {
    let original = workbook_with_a_chart();
    let before = loaded(&original).column_width(0, 2);
    let mut session = Session::open(&original);
    session.run(Command::ColumnWidth { sheet: 0, first: 2, last: 2, px: 450.0 });
    session.run(Command::ColumnWidth { sheet: 0, first: 2, last: 2, px: before });
    let saved = saved_in_place(&mut session, &original, false);
    assert!((loaded(&saved).column_width(0, 2) - before).abs() < 1e-6);
}

/// The most rows a patch writes a height for, as a row number.
fn most_rows() -> i32 {
    i32::try_from(MAX_ROWS_TOUCHED).expect("the cap is a small number")
}

#[test]
fn a_height_over_one_row_more_than_a_patch_writes_is_named_and_the_engine_writes_the_file() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    session.run(Command::RowHeight { sheet: 0, first: 1, last: most_rows() + 1, px: 40.0 });
    let reply = session.save();
    assert_eq!(reply.lossy, vec!["azsheets-lossy-sizes"]);
    assert!(reply.saved.as_deref().is_some_and(|b| b.starts_with(b"PK")));
}

#[test]
fn a_height_over_as_many_rows_as_a_patch_writes_is_written_into_the_file_it_came_from() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    session.run(Command::RowHeight { sheet: 0, first: 1, last: most_rows(), px: 40.0 });
    let saved = saved_in_place(&mut session, &original, false);
    let back = loaded(&saved);
    assert!((back.row_height(0, 1) - 40.0).abs() < 1e-6 && (back.row_height(0, most_rows()) - 40.0).abs() < 1e-6, "the first and the last row have the height");
    assert!((back.row_height(0, most_rows() + 1) - loaded(&original).row_height(0, most_rows() + 1)).abs() < 1e-6, "the row after them is as it was");
}

#[test]
fn what_a_command_changes_of_a_sheet_is_a_layout_and_not_a_loss() {
    assert_eq!(classify(&Command::ColumnWidth { sheet: 1, first: 2, last: 4, px: 90.0 }), Class::Layout(Touch::Columns { sheet: 1, first: 2, last: 4 }));
    assert_eq!(classify(&Command::RowHeight { sheet: 0, first: 5, last: 5, px: 40.0 }), Class::Layout(Touch::Rows { sheet: 0, first: 5, last: 5 }));
    assert_eq!(classify(&Command::Freeze { sheet: 2, rows: 1, columns: 0 }), Class::Layout(Touch::Panes { sheet: 2 }));
    assert_eq!(classify(&Command::GridLines { sheet: 0, show: false }), Class::Layout(Touch::Grid { sheet: 0 }));
    assert_eq!(classify(&Command::MergeCenter { area: CellArea::spanning(1, 1, 1, 2, 2) }), Class::Layout(Touch::Merges { sheet: 1 }));
    assert_eq!(classify(&Command::Unmerge { area: CellArea::cell(CellAddr::new(3, 1, 1)) }), Class::Layout(Touch::Merges { sheet: 3 }));
    // what a patch still cannot write stays a loss
    assert_eq!(classify(&Command::InsertColumns { sheet: 0, column: 1, count: 1 }), Class::Other("azsheets-lossy-rows"));
}
