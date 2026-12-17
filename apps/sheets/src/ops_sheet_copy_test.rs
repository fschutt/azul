//! A copy of a sheet: the new last sheet with the cells and the look of the first, one step for Undo, and no trace left behind when the
//! engine refuses a step. No window.

use super::*;
use crate::fake_engine::FakeEngine;

fn at(row: i32, column: i32) -> CellAddr {
    CellAddr::new(0, row, column)
}

fn engine_with(rows: &[&[&str]]) -> FakeEngine {
    let mut e = FakeEngine::new();
    let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|s| (*s).to_string()).collect()).collect();
    e.set_inputs(at(1, 1), &rows).unwrap();
    e
}

#[test]
fn a_copy_of_a_sheet_is_a_new_last_sheet_with_its_cells_and_one_undo_takes_it_back() {
    let mut e = engine_with(&[&["Rent", "1200"], &["Food", "=B1*2"]]);
    e.update_style(CellArea::cell(at(1, 1)), &StylePatch::Bold(true)).unwrap();
    duplicate_sheet(&mut e, 0).unwrap();
    let sheets = e.sheets();
    assert_eq!(sheets.len(), 2);
    assert_eq!(sheets[1].name, format!("{} (2)", sheets[0].name));
    let on_copy = |r: i32, c: i32| e.cell_input(CellAddr::new(1, r, c));
    assert_eq!(on_copy(1, 1), "Rent");
    assert_eq!(on_copy(1, 2), "1200");
    assert_eq!(on_copy(2, 2), "=B1*2", "a formula is the same text: it reads the copy's own cells");
    assert!(e.cell_own_style(CellAddr::new(1, 1, 1)).bold, "the look comes along");
    assert!(!e.cell_own_style(CellAddr::new(1, 2, 1)).bold);
    assert_eq!(e.cell_input(at(1, 1)), "Rent", "the sheet it was copied from is as it was");
    e.undo().unwrap();
    assert_eq!(e.sheets().len(), 1, "one Undo takes the whole copy back");
}

#[test]
fn the_name_of_a_copy_is_the_first_free_number() {
    let sheet = |n: &str| crate::engine::SheetInfo { name: n.to_string(), color: None, hidden: false };
    assert_eq!(copy_name(&[sheet("Budget")], "Budget"), "Budget (2)");
    assert_eq!(copy_name(&[sheet("Budget"), sheet("budget (2)")], "Budget"), "Budget (3)");
}

#[test]
fn a_copy_the_engine_stops_in_the_middle_of_leaves_no_half_copy_behind() {
    let mut e = engine_with(&[&["Rent", "1200"], &["Food", "=B1*2"], &["Fuel", "80"]]);
    e.refuse_inputs_after = Some(3);
    let outcome = duplicate_sheet(&mut e, 0);
    assert!(outcome.is_err(), "the fourth cell was refused");
    assert_eq!(e.sheets().len(), 1, "the sheet that was added is taken back");
    assert_eq!(e.cell_input(at(3, 2)), "80", "the sheet it was copied from is as it was");
    e.refuse_inputs_after = None;
    duplicate_sheet(&mut e, 0).unwrap();
    assert_eq!(e.sheets().len(), 2, "a copy made afterwards is whole");
    assert_eq!(e.cell_input(CellAddr::new(1, 3, 2)), "80");
}

#[test]
fn a_sheet_with_no_list_of_its_cells_and_a_huge_used_range_is_refused_before_anything_is_made() {
    let mut e = engine_with(&[&["near"]]);
    e.set_inputs(CellAddr::new(0, crate::engine::LAST_ROW, crate::engine::LAST_COLUMN), &[vec![String::from("far")]]).unwrap();
    assert!(e.occupied(0).is_none(), "this engine cannot list the cells of a sheet");
    let outcome = duplicate_sheet(&mut e, 0);
    assert_eq!(outcome, Err(crate::engine::keyed_error("azsheets-sheet-too-big-to-copy", "")));
    assert_eq!(e.sheets().len(), 1, "no sheet was added");
    assert_eq!(e.cell_input(at(1, 1)), "near");
}

#[test]
fn a_copy_starts_from_the_plain_look_of_a_new_sheet_not_from_a_far_cell_of_the_old_one() {
    let mut e = engine_with(&[&["a", "b"]]);
    e.update_style(CellArea::cell(at(1, 2)), &StylePatch::Italic(true)).unwrap();
    duplicate_sheet(&mut e, 0).unwrap();
    assert!(e.cell_own_style(CellAddr::new(1, 1, 2)).italic);
    assert!(!e.cell_own_style(CellAddr::new(1, 1, 1)).italic);
}
