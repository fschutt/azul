//! Copy and paste: which paste takes the cells and which the text, and what the engines do with the cells.

use std::{cell::Cell, sync::mpsc::channel};

use super::*;
use crate::{
    engine::{SheetEngine, StylePatch, LAST_ROW},
    fake_engine::FakeEngine,
    ironcalc_engine::IronCalcEngine,
    worker::{handle, CellView, EngineMsg, Reply, Snapshot, TableOp, ViewRequest},
};

fn at(row: i32, column: i32) -> CellAddr {
    CellAddr::new(0, row, column)
}

fn area(r0: i32, c0: i32, r1: i32, c1: i32) -> CellArea {
    CellArea::spanning(0, r0, c0, r1, c1)
}

fn clip(cut: bool, text: &str) -> Clip {
    Clip { book: String::from("a"), area: area(1, 1, 2, 2), cut, text: String::from(text) }
}

fn send(engine: &mut dyn SheetEngine, command: Command) -> Reply {
    let (tx, _rx) = channel();
    let view = ViewRequest { sheet: 0, rows: vec![(1, 5)], columns: vec![(1, 3)], selection: Vec::new() };
    handle(engine, &EngineMsg { seq: 1, command, view, reply: tx })
}

#[test]
fn a_paste_takes_the_cells_as_long_as_their_text_is_on_the_clipboard() {
    let copied = clip(false, "1\t\"x y\"\n2\t\n");
    let cells = Pasted::Cells(copied.clone());
    assert_eq!(pasted(Some(&copied), "a", Some("1\tx y\r\n2\t")), cells, "line ends and quotes are the system's");
    assert_eq!(pasted(Some(&copied), "a", None), cells, "a system without a clipboard to read");
    let other = Pasted::Text(String::from("https://example.com"));
    assert_eq!(pasted(Some(&copied), "a", Some("https://example.com")), other, "another app copied since");
    assert_eq!(pasted(Some(&copied), "b", Some("1\tx y\n2\t")), Pasted::Text(String::from("1\tx y\n2\t")), "another workbook gets the text");
    assert_eq!(pasted(Some(&copied), "b", None), Pasted::Nothing);
    assert_eq!(pasted(None, "a", Some("")), Pasted::Nothing);
}

#[test]
fn a_cut_of_other_cells_is_not_carried_out_by_a_text_that_was_copied_later() {
    let cut = clip(true, "1\t2");
    assert!(matches!(pasted(Some(&cut), "a", Some("other words")), Pasted::Text(_)), "the cells that were cut stay");
    assert!(stays(&cut, at(1, 1)), "a cut pasted on itself moves nothing");
    assert!(!stays(&cut, at(1, 2)));
    assert!(!stays(&cut, CellAddr::new(1, 1, 1)), "the same cell of another sheet is another place");
}

#[test]
fn the_text_of_a_copy_is_whole_only_when_the_snapshot_has_all_its_rows() {
    let cell = |row, text: &str| CellView {
        row,
        column: 1,
        formatted: String::from(text),
        input: String::from(text),
        kind: crate::worker::ValueKind::Text,
        style: 0,
    };
    let cache = ViewCache::of(Snapshot {
        rows: vec![(1, 50)],
        columns: vec![(1, 20)],
        extent: (400, 1),
        cells: vec![cell(1, "a"), cell(2, "b")],
        ..Snapshot::default()
    });
    assert!(is_whole(&cache, area(1, 1, 2, 1)));
    assert!(!is_whole(&cache, area(1, 1, LAST_ROW, 1)), "the column goes on below the window");
    assert_eq!(shown_text(&cache, area(1, 1, 2, 1)), "a\nb\n");
}

#[test]
fn a_copied_formula_moves_its_references_and_takes_its_look_along() {
    let mut e = IronCalcEngine::new_empty();
    for (row, value) in [(1, "1"), (2, "2"), (3, "3")] {
        e.set_cell_input(at(row, 1), value).unwrap();
    }
    e.set_cell_input(at(1, 2), "=A1*$A$3").unwrap();
    e.update_style(area(1, 2, 1, 2), &StylePatch::Bold(true)).unwrap();
    let reply = send(&mut e, Command::CopyCells { source: area(1, 2, 1, 2), to: at(2, 2), cut: false });
    assert!(reply.result.is_ok(), "{:?}", reply.result);
    assert_eq!(reply.steps, 1, "one paste is one Undo");
    assert_eq!(e.cell_input(at(2, 2)), "=A2*$A$3");
    assert_eq!(e.cell_formatted(at(2, 2)), "6");
    assert!(e.cell_style(at(2, 2)).bold);
    assert_eq!(e.cell_input(at(1, 2)), "=A1*$A$3", "a copy leaves the source");
    e.undo().unwrap();
    assert_eq!(e.cell_input(at(2, 2)), "");
}

#[test]
fn cells_that_are_cut_and_pasted_over_a_part_of_themselves_are_all_there() {
    let calls = Cell::new(0);
    let check = |e: &mut dyn SheetEngine| {
        for (row, value) in [(1, "one"), (2, "two"), (3, "three")] {
            e.set_cell_input(at(row, 1), value).unwrap();
        }
        assert!(send(e, Command::CopyCells { source: area(1, 1, 3, 1), to: at(2, 1), cut: true }).result.is_ok());
        let column: Vec<String> = (1..=4).map(|row| e.cell_input(at(row, 1))).collect();
        assert_eq!(column, ["", "one", "two", "three"]);
        calls.set(calls.get() + 1);
    };
    check(&mut FakeEngine::new());
    check(&mut IronCalcEngine::new_empty());
    assert_eq!(calls.get(), 2);
}

#[test]
fn a_paste_over_the_edge_of_the_sheet_is_refused_and_changes_nothing() {
    let mut e = IronCalcEngine::new_empty();
    e.set_cell_input(at(1, 1), "a").unwrap();
    e.set_cell_input(at(2, 1), "b").unwrap();
    let reply = send(&mut e, Command::CopyCells { source: area(1, 1, 2, 1), to: at(LAST_ROW, 2), cut: true });
    assert_eq!(reply.result, Err(String::from("azsheets-paste-past-edge")));
    assert_eq!((e.cell_input(at(1, 1)), e.cell_input(at(2, 1))), (String::from("a"), String::from("b")));
}

#[test]
fn pasted_text_keeps_its_empty_lines_and_its_short_rows() {
    let mut e = IronCalcEngine::new_empty();
    e.paste_tsv(at(1, 1), "a\tb\tc\r\n\r\nd\r\n\"two\nlines\"\te\r\n\r\n").unwrap();
    assert_eq!(e.cell_input(at(1, 3)), "c");
    assert_eq!(e.cell_input(at(2, 1)), "");
    assert_eq!(e.cell_input(at(3, 1)), "d", "the row below an empty line stays where it was");
    assert_eq!(e.cell_input(at(4, 1)), "two\nlines");
    assert_eq!(e.cell_input(at(4, 2)), "e");
}

#[test]
fn a_sort_reaches_the_rows_that_are_not_on_screen() {
    let check = |e: &mut dyn SheetEngine| {
        let mut rows = vec![vec![String::from("Name"), String::from("Count")]];
        rows.extend((1..=300).map(|n| vec![format!("n{n}"), n.to_string()]));
        e.set_inputs(at(1, 1), &rows).unwrap();
        // a block of its own beside the table is not part of it
        e.set_cell_input(at(1, 5), "note").unwrap();
        let reply = send(e, Command::OnTable { at: at(3, 2), what: TableOp::Sort { descending: true } });
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        assert_eq!(e.cell_input(at(1, 1)), "Name", "the header stays");
        assert_eq!((e.cell_input(at(2, 1)), e.cell_input(at(2, 2))), (String::from("n300"), String::from("300")));
        assert_eq!((e.cell_input(at(301, 1)), e.cell_input(at(301, 2))), (String::from("n1"), String::from("1")));
        assert_eq!(e.cell_input(at(1, 5)), "note");
    };
    check(&mut FakeEngine::new());
    check(&mut IronCalcEngine::new_empty());
}

#[test]
fn a_german_engine_reads_and_shows_numbers_dates_and_formulas_the_german_way() {
    let mut e = IronCalcEngine::new_empty_in(true);
    assert!(e.decimal_comma());
    e.set_cell_input(at(1, 1), "1.234,5").unwrap();
    assert_eq!(e.cell_value(at(1, 1)), crate::engine::CellValue::Number(1234.5));
    e.set_cell_input(at(2, 1), "12,5").unwrap();
    assert_eq!(e.cell_value(at(2, 1)), crate::engine::CellValue::Number(12.5));
    e.set_cell_input(at(3, 1), "=ROUND(A2*1,1;1)").unwrap();
    assert_eq!(e.cell_formatted(at(3, 1)), "13,8");
    // 3 April and not 4 March
    e.set_cell_input(at(4, 1), "03.04.2026").unwrap();
    let mut english = IronCalcEngine::new_empty();
    english.set_cell_input(at(1, 1), "2026-04-03").unwrap();
    assert_eq!(e.cell_value(at(4, 1)), english.cell_value(at(1, 1)));
    // the sample is the same workbook in both
    crate::sample::budget(&mut e).unwrap();
    crate::sample::budget(&mut english).unwrap();
    let growth = CellAddr::new(crate::sample::ASSUMPTIONS, 2, 3);
    assert_eq!(e.cell_value(growth), english.cell_value(growth));
}

#[test]
fn a_german_export_parts_its_fields_with_semicolons() {
    let mut e = IronCalcEngine::new_empty_in(true);
    e.set_cell_input(at(1, 1), "Tee").unwrap();
    e.set_cell_input(at(1, 2), "2,5").unwrap();
    assert_eq!(crate::ops::export_csv(&e, 0), "Tee;2,5\n");
}

/// The comma is the window's: the file has a decimal point and commas between the arguments, as every spreadsheet reads it, and it opens
/// in either window with the same numbers.
#[test]
fn a_german_workbook_is_the_same_file_as_an_english_one() {
    let mut german = IronCalcEngine::new_empty_in(true);
    german.set_cell_input(at(1, 1), "1,5").unwrap();
    german.set_cell_input(at(2, 1), "=ROUND(A1*1,5;1)").unwrap();
    german.set_cell_input(at(3, 1), "03.04.2026").unwrap();
    let file = german.save_xlsx().unwrap();

    let mut english = IronCalcEngine::from_xlsx_bytes(&file, "Book1").unwrap();
    assert_eq!(english.cell_value(at(1, 1)), crate::engine::CellValue::Number(1.5));
    assert_eq!(english.cell_input(at(2, 1)), "=ROUND(A1*1.5,1)");
    assert_eq!(english.cell_value(at(2, 1)), german.cell_value(at(2, 1)));
    assert_eq!(english.cell_value(at(3, 1)), german.cell_value(at(3, 1)));

    english.set_cell_input(at(4, 1), "=SUM(A1,2.25)").unwrap();
    let back = IronCalcEngine::from_xlsx_bytes_with(&english.save_xlsx().unwrap(), "Book1", &azul_appkit::job::Token::free(), true).unwrap();
    assert_eq!(back.cell_input(at(2, 1)), "=ROUND(A1*1,5;1)");
    assert_eq!(back.cell_input(at(4, 1)), "=SUM(A1;2,25)");
    assert_eq!(back.cell_value(at(4, 1)), crate::engine::CellValue::Number(3.75));
}
