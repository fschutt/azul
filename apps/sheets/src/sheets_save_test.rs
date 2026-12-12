//! A workbook that came from a file is saved with the sheets and the names the person gave it, written into the file it came from: a sheet that
//! is new, renamed, moved, deleted or coloured, and a defined name that is new or gone. The chart and the picture of the file stay as they
//! were, and the save does not say that anything is lost.

use std::sync::{mpsc::channel, Arc};

use azoffice::patch::{self, Patch};

use super::*;
use crate::{
    ironcalc_engine::IronCalcEngine,
    worker::{handle_with, EngineMsg, Reply, ViewRequest},
};

pub(super) fn on(sheet: u32, row: i32, column: i32) -> CellAddr {
    CellAddr::new(sheet, row, column)
}

/// A workbook of two sheets and the name `Rate`, with two parts the engine does not know: a chart and a picture.
fn workbook() -> Vec<u8> {
    let mut e = IronCalcEngine::new_empty();
    e.set_cell_input(on(0, 1, 1), "Region").unwrap();
    e.set_cell_input(on(0, 1, 2), "42").unwrap();
    e.set_cell_input(on(0, 2, 1), "north").unwrap();
    e.set_cell_input(on(0, 3, 1), "south").unwrap();
    e.add_sheet().unwrap();
    e.set_cell_input(on(1, 1, 1), "=Sheet1!B1*2").unwrap();
    e.add_defined_name("Rate", None, "Sheet1!$B$1").unwrap();
    let bytes = e.save_xlsx().unwrap();
    let info = patch::listing(&bytes).unwrap();
    let mut extra = Patch::default();
    extra.set("xl/charts/chart1.xml", b"<c:chartSpace/>".to_vec(), &info);
    extra.set("xl/media/image1.png", vec![1, 2, 3, 4], &info);
    patch::apply(&bytes, &extra).unwrap()
}

pub(super) struct Session {
    engine: IronCalcEngine,
    origin: Origin,
    seq: u64,
}

impl Session {
    pub(super) fn open(bytes: &[u8]) -> Self {
        let mut session = Self { engine: IronCalcEngine::new_empty(), origin: Origin::default(), seq: 0 };
        session.run(Command::Load { bytes: Arc::new(bytes.to_vec()), name: "book".into(), peek: None, token: None });
        session
    }

    fn send(&mut self, command: Command) -> Reply {
        self.seq += 1;
        let (tx, _rx) = channel();
        let view = ViewRequest { sheet: 0, rows: vec![(1, 3)], columns: vec![(1, 3)], selection: Vec::new() };
        handle_with(&mut self.engine, &EngineMsg { seq: self.seq, command, view, reply: tx }, &mut self.origin)
    }

    pub(super) fn run(&mut self, command: Command) {
        let reply = self.send(command);
        assert!(reply.result.is_ok(), "{:?}", reply.result);
    }

    pub(super) fn save(&mut self) -> Reply {
        let reply = self.send(Command::Save);
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        reply
    }
}

pub(super) fn loaded(bytes: &[u8]) -> IronCalcEngine {
    let mut e = IronCalcEngine::new_empty();
    e.load_xlsx(bytes, "back").unwrap();
    e
}

fn names_of(engine: &IronCalcEngine) -> Vec<String> {
    engine.sheets().into_iter().map(|s| s.name).collect()
}

/// The save of `session`: nothing is lost, the chart and the picture are the original's, no part is left out. Returns the file and what
/// changed (the parts that were there and are another now, sorted) and what is new.
fn saved_in_place(session: &mut Session, original: &[u8]) -> (Vec<u8>, Vec<String>, Vec<String>) {
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "nothing is lost: {:?}", reply.lossy);
    let saved = reply.saved.expect("the bytes");
    let cmp = patch::compare(original, &saved).unwrap();
    assert!(cmp.same.contains(&"xl/charts/chart1.xml".to_string()) && cmp.same.contains(&"xl/media/image1.png".to_string()), "{cmp:?}");
    let mut changed = cmp.changed.clone();
    changed.sort();
    (saved, changed, cmp.new)
}

#[test]
fn a_new_sheet_with_cells_is_a_part_of_the_file_it_came_from() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::AddSheet);
    session.run(Command::SetInput { at: on(2, 1, 1), input: "hello".into() });
    session.run(Command::SetInput { at: on(2, 2, 1), input: "=Sheet1!B1+1".into() });
    let (saved, changed, new) = saved_in_place(&mut session, &original);
    let back = loaded(&saved);
    assert_eq!(names_of(&back), ["Sheet1", "Sheet2", "Sheet3"]);
    assert_eq!(back.cell_input(on(2, 1, 1)), "hello");
    assert_eq!(back.cell_input(on(2, 2, 1)), "=Sheet1!B1+1");
    assert_eq!(back.cell_formatted(on(2, 2, 1)), "43");
    // the other sheets and their cells are what they were
    assert_eq!(back.cell_input(on(0, 1, 1)), "Region");
    assert_eq!(back.cell_input(on(1, 1, 1)), "=Sheet1!B1*2");
    assert_eq!(changed, ["[Content_Types].xml", "xl/_rels/workbook.xml.rels", "xl/workbook.xml"], "only the places that list the sheets");
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(new[0].starts_with("xl/worksheets/sheet"), "{new:?}");
}

#[test]
fn a_renamed_sheet_is_renamed_in_the_workbook_and_in_the_formulas_that_name_it() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::RenameSheet { sheet: 0, name: "Budget".into() });
    let reply = session.save();
    // the name `Rate` and the cell of the second sheet named the old name: the engine writes them with the new one, the file gets them so
    if reply.lossy.is_empty() {
        let saved = reply.saved.expect("the bytes");
        let back = loaded(&saved);
        assert_eq!(names_of(&back), ["Budget", "Sheet2"]);
        assert_eq!(back.cell_input(on(1, 1, 1)), "=Budget!B1*2");
        assert_eq!(back.cell_formatted(on(1, 1, 1)), "84");
        let rate = back.defined_names().into_iter().find(|n| n.name == "Rate").expect("the name stays");
        assert!(rate.formula.contains("Budget!"), "{rate:?}");
        let cmp = patch::compare(&original, &saved).unwrap();
        assert!(cmp.same.contains(&"xl/charts/chart1.xml".to_string()) && cmp.missing.is_empty(), "{cmp:?}");
        let workbook = String::from_utf8(azoffice::package::read_part(&saved, "xl/workbook.xml", 1 << 20).unwrap()).unwrap();
        assert!(!workbook.to_lowercase().contains("sheet1!"), "no name of the old sheet is left: {workbook}");
    } else {
        // the engine left a name pointing at the old sheet: the file would too, and the save says so
        assert_eq!(reply.lossy, vec!["azsheets-lossy-sheets"]);
    }
}

#[test]
fn a_sheet_that_nothing_names_is_renamed_with_the_workbook_as_the_only_part_that_changes() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::DeleteName { name: "Rate".into(), scope: None });
    session.run(Command::RenameSheet { sheet: 1, name: "Totals".into() });
    let (saved, changed, new) = saved_in_place(&mut session, &original);
    assert_eq!(names_of(&loaded(&saved)), ["Sheet1", "Totals"]);
    assert_eq!(changed, ["xl/workbook.xml"]);
    assert!(new.is_empty());
}

#[test]
fn a_moved_sheet_changes_the_order_and_nothing_of_the_sheets_themselves() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::MoveSheet { sheet: 1, to: 0 });
    let (saved, changed, new) = saved_in_place(&mut session, &original);
    let back = loaded(&saved);
    assert_eq!(names_of(&back), ["Sheet2", "Sheet1"]);
    assert_eq!(back.cell_input(on(0, 1, 1)), "=Sheet1!B1*2");
    assert_eq!(back.cell_input(on(1, 1, 1)), "Region");
    assert_eq!(changed, ["xl/workbook.xml"]);
    assert!(new.is_empty());
}

#[test]
fn a_deleted_sheet_leaves_the_file_with_its_part_relationship_and_content_type_gone() {
    let original = workbook();
    let mut session = Session::open(&original);
    // the name and the cell of sheet 1 name the first sheet, which stays; sheet 2 goes
    session.run(Command::DeleteSheet { sheet: 1 });
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let saved = reply.saved.expect("the bytes");
    assert_eq!(names_of(&loaded(&saved)), ["Sheet1"]);
    let cmp = patch::compare(&original, &saved).unwrap();
    assert!(cmp.same.contains(&"xl/charts/chart1.xml".to_string()) && cmp.same.contains(&"xl/media/image1.png".to_string()), "{cmp:?}");
    assert!(cmp.missing.iter().all(|m| m.starts_with("xl/worksheets/")), "only the sheet part is gone: {cmp:?}");
    assert_eq!(cmp.missing.len(), 1, "{cmp:?}");
    assert!(cmp.new.is_empty(), "{cmp:?}");
}

#[test]
fn a_colour_of_a_tab_is_written_into_its_sheet_and_taken_away_again() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::SheetColor { sheet: 1, color: Some("#FF8800".into()) });
    let (saved, changed, _) = saved_in_place(&mut session, &original);
    let colors: Vec<Option<String>> = loaded(&saved).sheets().into_iter().map(|s| s.color).collect();
    assert_eq!(colors, [None, Some("#FF8800".to_string())]);
    assert_eq!(changed, ["xl/worksheets/sheet2.xml"]);
    // and back: the sheet has no colour, as it had none
    let mut again = Session::open(&saved);
    again.run(Command::SheetColor { sheet: 1, color: None });
    let (saved, _, _) = saved_in_place(&mut again, &saved);
    assert_eq!(loaded(&saved).sheets().into_iter().map(|s| s.color).collect::<Vec<_>>(), [None, None]);
}

#[test]
fn a_new_name_and_a_name_that_is_gone_are_written_into_the_workbook() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::DefineName { name: "Doubled".into(), scope: None, formula: "Sheet1!$A$1:$B$1".into() });
    session.run(Command::DefineName { name: "Local".into(), scope: Some(1), formula: "Sheet2!$A$1".into() });
    session.run(Command::DeleteName { name: "Rate".into(), scope: None });
    let (saved, changed, new) = saved_in_place(&mut session, &original);
    let mut found: Vec<(String, Option<u32>)> = loaded(&saved).defined_names().into_iter().map(|n| (n.name, n.scope)).collect();
    found.sort();
    assert_eq!(found, [("Doubled".to_string(), None), ("Local".to_string(), Some(1))]);
    assert_eq!(changed, ["xl/workbook.xml"]);
    assert!(new.is_empty());
}

#[test]
fn a_sheet_that_is_added_and_deleted_again_leaves_the_file_as_it_was() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::AddSheet);
    session.run(Command::DeleteSheet { sheet: 2 });
    let (_, changed, new) = saved_in_place(&mut session, &original);
    assert!(changed.is_empty() && new.is_empty(), "{changed:?} {new:?}");
}

#[test]
fn an_undo_that_takes_a_sheet_back_is_noticed_and_the_save_says_so() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::DeleteSheet { sheet: 1 });
    session.run(Command::Undo);
    let reply = session.save();
    assert_eq!(reply.lossy, vec!["azsheets-lossy-sheets"], "the sheet the track deleted is back: no guess is written");
}

#[test]
fn sheets_and_names_are_classified_as_what_a_patch_writes() {
    assert_eq!(classify(&Command::AddSheet), Class::Sheets);
    assert_eq!(classify(&Command::RenameSheet { sheet: 0, name: "x".into() }), Class::Sheets);
    assert_eq!(classify(&Command::DeleteSheet { sheet: 0 }), Class::Sheets);
    assert_eq!(classify(&Command::MoveSheet { sheet: 0, to: 1 }), Class::Sheets);
    assert_eq!(classify(&Command::SheetColor { sheet: 2, color: None }), Class::Layout(Touch::Color { sheet: 2 }));
    assert_eq!(classify(&Command::DefineName { name: "n".into(), scope: None, formula: "A1".into() }), Class::Names);
    assert_eq!(classify(&Command::DeleteName { name: "n".into(), scope: None }), Class::Names);
}

#[test]
fn what_a_patch_still_cannot_write_stays_a_loss_next_to_sheets() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::AddSheet);
    session.run(Command::InsertColumns { sheet: 0, column: 1, count: 1 });
    let reply = session.save();
    assert_eq!(reply.lossy, vec!["azsheets-lossy-rows"]);
}

#[test]
fn rows_inserted_into_a_sheet_of_cells_are_written_into_the_file_it_came_from() {
    let original = workbook();
    let mut session = Session::open(&original);
    // the name over the first sheet would have to move with the rows: it goes, as it is not the point here
    session.run(Command::DeleteName { name: "Rate".into(), scope: None });
    session.run(Command::InsertRows { sheet: 0, row: 2, count: 2 });
    let (saved, changed, new) = saved_in_place(&mut session, &original);
    let back = loaded(&saved);
    assert_eq!(back.cell_input(on(0, 1, 1)), "Region");
    assert_eq!(back.cell_input(on(0, 2, 1)), "");
    assert_eq!(back.cell_input(on(0, 3, 1)), "");
    assert_eq!(back.cell_input(on(0, 4, 1)), "north");
    assert_eq!(back.cell_input(on(0, 5, 1)), "south");
    // the formula of the other sheet names a cell above the insertion: it stays
    assert_eq!(back.cell_input(on(1, 1, 1)), "=Sheet1!B1*2");
    assert_eq!(changed, ["xl/workbook.xml", "xl/worksheets/sheet1.xml"]);
    assert!(new.is_empty());
}

#[test]
fn rows_deleted_move_the_cells_below_up_and_the_formulas_that_name_them_follow() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::DeleteName { name: "Rate".into(), scope: None });
    session.run(Command::SetInput { at: on(1, 2, 1), input: "=Sheet1!A3".into() });
    session.run(Command::DeleteRows { sheet: 0, row: 2, count: 1 });
    let (saved, changed, _) = saved_in_place(&mut session, &original);
    let back = loaded(&saved);
    assert_eq!(back.cell_input(on(0, 1, 1)), "Region");
    assert_eq!(back.cell_input(on(0, 2, 1)), "south");
    assert_eq!(back.cell_input(on(0, 3, 1)), "");
    assert_eq!(back.cell_input(on(1, 2, 1)), "=Sheet1!A2");
    assert_eq!(back.cell_formatted(on(1, 2, 1)), "south");
    assert_eq!(changed, ["xl/workbook.xml", "xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml"]);
}

#[test]
fn rows_of_a_sheet_that_something_else_of_the_file_holds_are_not_written_and_the_save_says_so() {
    let original = workbook();
    let info = patch::listing(&original).unwrap();
    let mut with_chart = Patch::default();
    with_chart.set("xl/charts/chart2.xml", b"<c:chartSpace><c:f>Sheet1!$A$1:$A$3</c:f></c:chartSpace>".to_vec(), &info);
    let original = patch::apply(&original, &with_chart).unwrap();
    let mut session = Session::open(&original);
    session.run(Command::DeleteName { name: "Rate".into(), scope: None });
    session.run(Command::InsertRows { sheet: 0, row: 1, count: 1 });
    let reply = session.save();
    assert_eq!(reply.lossy, vec!["azsheets-lossy-rows"], "the chart would point at the old rows");
    // rows of the other sheet move nothing the chart names
    let mut other = Session::open(&original);
    other.run(Command::DeleteName { name: "Rate".into(), scope: None });
    other.run(Command::InsertRows { sheet: 1, row: 1, count: 1 });
    let reply = other.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
}

#[test]
fn a_height_set_before_rows_moved_is_no_height_of_the_row_it_was_set_on() {
    let original = workbook();
    let mut session = Session::open(&original);
    session.run(Command::DeleteName { name: "Rate".into(), scope: None });
    session.run(Command::RowHeight { sheet: 0, first: 3, last: 3, px: 60.0 });
    session.run(Command::InsertRows { sheet: 0, row: 1, count: 1 });
    assert_eq!(session.save().lossy, vec!["azsheets-lossy-rows"]);
    // a height set after the move is the height of a row as it stands
    let mut after = Session::open(&original);
    after.run(Command::DeleteName { name: "Rate".into(), scope: None });
    after.run(Command::InsertRows { sheet: 0, row: 1, count: 1 });
    after.run(Command::RowHeight { sheet: 0, first: 3, last: 3, px: 60.0 });
    let (saved, _, _) = saved_in_place(&mut after, &original);
    assert!((loaded(&saved).row_height(0, 3) - 60.0).abs() < 1.0);
}

#[test]
fn rows_are_classified_as_a_shift_of_the_sheet() {
    assert_eq!(classify(&Command::InsertRows { sheet: 2, row: 1, count: 1 }), Class::RowShift(2));
    assert_eq!(classify(&Command::DeleteRows { sheet: 0, row: 1, count: 1 }), Class::RowShift(0));
    assert_eq!(classify(&Command::InsertColumns { sheet: 0, column: 1, count: 1 }), Class::Other("azsheets-lossy-rows"));
}
