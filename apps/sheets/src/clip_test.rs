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

fn taken(e: &mut dyn SheetEngine, source: CellArea) {
    assert!(send(e, Command::CopyText { area: source }).result.is_ok());
}

/// Copied, then typed over, cleared and sorted: the paste is what was copied, and it can be pasted again.
#[test]
fn a_paste_is_what_was_copied_whatever_happened_to_the_cells_since() {
    let mut e = IronCalcEngine::new_empty();
    for (row, value) in [(1, "5"), (2, "=A1*2"), (3, "three")] {
        e.set_cell_input(at(row, 1), value).unwrap();
    }
    let source = area(1, 1, 3, 1);
    taken(&mut e, source);
    e.set_cell_input(at(1, 1), "7").unwrap();
    assert!(send(&mut e, Command::Clear { areas: vec![area(2, 1, 3, 1)] }).result.is_ok());
    for column in [3, 4] {
        assert!(send(&mut e, Command::CopyCells { source, to: at(1, column), cut: false }).result.is_ok());
        assert_eq!(e.cell_input(at(1, column)), "5");
        assert_eq!(e.cell_formatted(at(2, column)), "10", "the formula stands on the copied number");
        assert_eq!(e.cell_input(at(3, column)), "three");
    }
    assert_eq!(e.cell_input(at(1, 1)), "7", "the source is what was typed");
    // copied again, the newer cells are pasted
    taken(&mut e, source);
    assert!(send(&mut e, Command::CopyCells { source, to: at(1, 6), cut: false }).result.is_ok());
    assert_eq!((e.cell_input(at(1, 6)), e.cell_input(at(3, 6))), (String::from("7"), String::new()));
}

#[test]
fn a_copy_ends_with_its_sheet_and_a_cut_with_the_first_change() {
    let (copied, cut) = (clip(false, "1"), clip(true, "1"));
    let typed = Command::SetInput { at: at(9, 9), input: String::from("x") };
    let cleared = Command::Clear { areas: vec![area(1, 1, 2, 2)] };
    for change in [&typed, &cleared, &Command::Undo] {
        assert!(!ends(&copied, change), "{change:?}");
        assert!(ends(&cut, change), "{change:?}");
    }
    for look in [Command::Styles { areas: vec![area(1, 1, 1, 1)], patches: vec![StylePatch::Bold(true)] }, Command::Fetch, Command::Save] {
        assert!(!ends(&copied, &look) && !ends(&cut, &look), "{look:?}");
    }
    for gone in [Command::DeleteSheet { sheet: 0 }, Command::Sample { language: String::from("en") }] {
        assert!(ends(&copied, &gone) && ends(&cut, &gone), "{gone:?}");
    }
}

/// Dates as Excel writes them (its short date) and as a German window writes them, moved about in either window: 3 April stays 3 April, and
/// 13 April does not become a text.
#[test]
fn a_date_stays_the_same_day_when_it_is_sorted_copied_or_entered_again() {
    for comma in [false, true] {
        for format in ["mm-dd-yy", "dd.mm.yyyy", "yyyy-mm-dd", "d mmm yyyy"] {
            let mut e = IronCalcEngine::new_empty_in(comma);
            // 13 April and 3 April 2026
            for (row, day) in [(1, 46125.0_f64), (2, 46115.0)] {
                e.set_cell_input(at(row, 1), &day.to_string()).unwrap();
                e.set_cell_input(at(row, 2), if row == 1 { "later" } else { "sooner" }).unwrap();
            }
            e.update_style(area(1, 1, 2, 1), &StylePatch::NumberFormat(String::from(format))).unwrap();
            let day = |e: &IronCalcEngine, row: i32, column: i32| match e.cell_value(at(row, column)) {
                crate::engine::CellValue::Number(day) => day,
                other => panic!("{format} in a window with comma {comma}: {other:?}"),
            };
            crate::ops::sort_area(&mut e, area(1, 1, 2, 2), 1, false, false).unwrap();
            assert_eq!((day(&e, 1, 1), day(&e, 2, 1)), (46115.0, 46125.0), "sorted, {format}, {comma}");
            assert_eq!(e.cell_input(at(1, 2)), "sooner");
            assert!(send(&mut e, Command::CopyCells { source: area(1, 1, 2, 1), to: at(1, 4), cut: false }).result.is_ok());
            assert_eq!((day(&e, 1, 4), day(&e, 2, 4)), (46115.0, 46125.0), "copied, {format}, {comma}");
            for row in [1, 2] {
                let shown = e.cell_input(at(row, 1));
                e.set_cell_input(at(row, 1), &shown).unwrap();
            }
            assert_eq!((day(&e, 1, 1), day(&e, 2, 1)), (46115.0, 46125.0), "entered again, {format}, {comma}");
            assert_eq!(e.cell_own_style(at(1, 1)).num_fmt, format, "and the format stays");
            assert_eq!(e.cell_input(at(1, 1)), if comma { "03.04.2026" } else { "2026-04-03" });
        }
    }
}

#[test]
fn excels_short_date_is_shown_the_german_way_in_a_german_window() {
    let shown = |comma: bool| {
        let mut e = IronCalcEngine::new_empty_in(comma);
        e.set_cell_input(at(1, 1), "46115").unwrap();
        e.update_style(area(1, 1, 1, 1), &StylePatch::NumberFormat(String::from("mm-dd-yy"))).unwrap();
        e.cell_formatted(at(1, 1))
    };
    assert_eq!(shown(true), "03.04.2026");
    assert_eq!(shown(false), "04-03-26");
}

/// A date typed into some rows only: a sort moves what the cells hold and not their formats, and the date must not be shown as 46115.
#[test]
fn a_date_that_is_sorted_into_a_cell_without_a_format_is_still_shown_as_a_date() {
    for (comma, typed) in [(false, "2026-04-03"), (true, "03.04.2026")] {
        let mut e = IronCalcEngine::new_empty_in(comma);
        for (row, name) in [(1, "b"), (2, "a"), (3, "c")] {
            e.set_cell_input(at(row, 1), name).unwrap();
        }
        e.set_cell_input(at(1, 2), typed).unwrap();
        crate::ops::sort_area(&mut e, area(1, 1, 3, 2), 1, false, false).unwrap();
        assert_eq!(e.cell_input(at(2, 1)), "b");
        assert_eq!((e.cell_formatted(at(2, 2)), e.cell_value(at(2, 2))), (String::from(typed), crate::engine::CellValue::Number(46115.0)));
        assert_eq!(e.cell_input(at(1, 2)), "");
    }
}

#[test]
fn a_calculated_date_is_shown_like_the_typed_one_beside_it() {
    let mut e = IronCalcEngine::new_empty_in(true);
    e.set_cell_input(at(1, 1), "46115").unwrap();
    e.set_cell_input(at(2, 1), "=A1+30").unwrap();
    e.update_style(area(1, 1, 2, 1), &StylePatch::NumberFormat(String::from("mm-dd-yy"))).unwrap();
    assert_eq!((e.cell_formatted(at(1, 1)), e.cell_formatted(at(2, 1))), (String::from("03.04.2026"), String::from("03.05.2026")));
    assert_eq!(e.cell_input(at(2, 1)), "=A1+30");
}

/// An article number is a text, and stays one with its zeros.
#[test]
fn a_text_that_looks_like_a_number_is_still_a_text_after_a_sort() {
    let mut e = IronCalcEngine::new_empty();
    e.set_cell_input(at(1, 1), "'00123").unwrap();
    e.set_cell_input(at(2, 1), "'00045").unwrap();
    crate::ops::sort_area(&mut e, area(1, 1, 2, 1), 1, false, false).unwrap();
    assert_eq!(e.cell_value(at(1, 1)), crate::engine::CellValue::Text(String::from("00045")));
    assert_eq!(e.cell_value(at(2, 1)), crate::engine::CellValue::Text(String::from("00123")));
}

#[test]
fn a_german_formula_with_rows_in_an_array_can_be_entered_again() {
    let mut e = IronCalcEngine::new_empty_in(true);
    e.set_cell_input(at(1, 1), "=SUM({1;2\\3;4})/2").unwrap();
    assert_eq!(e.cell_value(at(1, 1)), crate::engine::CellValue::Number(5.0));
    let shown = e.cell_input(at(1, 1));
    e.set_cell_input(at(1, 1), &shown).unwrap();
    assert_eq!(e.cell_value(at(1, 1)), crate::engine::CellValue::Number(5.0), "{shown}");
}

#[test]
fn a_german_formula_with_rows_in_an_array_can_be_copied() {
    let mut e = IronCalcEngine::new_empty_in(true);
    e.set_cell_input(at(1, 1), "10").unwrap();
    e.set_cell_input(at(1, 2), "=A1+SUM({1;2\\3;4})").unwrap();
    e.set_cell_input(at(2, 1), "20").unwrap();
    let reply = send(&mut e, Command::CopyCells { source: area(1, 2, 1, 2), to: at(2, 2), cut: false });
    assert!(reply.result.is_ok(), "{:?}", reply.result);
    assert_eq!(e.cell_value(at(2, 2)), crate::engine::CellValue::Number(30.0), "{}", e.cell_input(at(2, 2)));
    e.undo().unwrap();
    assert_eq!(e.cell_input(at(2, 2)), "", "one paste is one Undo");
}

/// A paste away from the first cell, and on a sheet that is not the first one: it was done and reported as failed, and nothing was calculated.
#[test]
fn a_paste_anywhere_works_and_the_formulas_follow() {
    let mut e = IronCalcEngine::new_empty();
    e.add_sheet().unwrap();
    for sheet in [0, 1] {
        e.set_cell_input(CellAddr::new(sheet, 1, 1), "=SUM(D5:D6)").unwrap();
        e.paste_tsv(CellAddr::new(sheet, 5, 4), "2\n3\n").unwrap();
        assert_eq!(e.cell_value(CellAddr::new(sheet, 1, 1)), crate::engine::CellValue::Number(5.0), "sheet {sheet}");
    }
}
