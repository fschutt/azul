use super::*;
use crate::{
    engine::{CellAddr, SheetEngine, StylePatch},
    ironcalc_engine::IronCalcEngine,
    worker,
};

fn view(rows: (i32, i32), columns: (i32, i32)) -> ViewRequest {
    ViewRequest { sheet: 0, rows: vec![rows], columns: vec![columns], selection: Vec::new() }
}

/// A workbook the engine made and saved: values, formulas with their saved values, formats, a bold header, a fill.
fn workbook() -> Vec<u8> {
    let mut e = IronCalcEngine::new_empty();
    let at = |r, c| CellAddr::new(0, r, c);
    for (r, c, text) in [
        (1, 1, "Item"),
        (1, 2, "Price"),
        (2, 1, "Rent & more"),
        (2, 2, "1234.5"),
        (3, 1, "Tax"),
        (3, 2, "0.19"),
        (4, 1, "Total"),
        (4, 2, "=B2*(1+B3)"),
        (5, 1, "Done"),
        (5, 2, "=B2>1"),
        (6, 1, "Oops"),
        (6, 2, "=1/0"),
    ] {
        e.set_cell_input(at(r, c), text).unwrap();
    }
    e.update_style(CellArea::cell(at(1, 1)), &StylePatch::Bold(true)).unwrap();
    e.update_style(CellArea::cell(at(1, 2)), &StylePatch::Fill(Some("#FFFF00".into()))).unwrap();
    e.update_style(CellArea::cell(at(2, 2)), &StylePatch::NumberFormat("#,##0.00".into())).unwrap();
    e.update_style(CellArea::cell(at(3, 2)), &StylePatch::NumberFormat("0%".into())).unwrap();
    e.save_xlsx().unwrap()
}

fn cell_of(snapshot: &Snapshot, row: i32, column: i32) -> Option<&CellView> {
    snapshot.cells.iter().find(|c| c.row == row && c.column == column)
}

#[test]
fn the_first_picture_shows_what_the_engine_shows() {
    let bytes = workbook();
    let peek = Peek::open(&bytes, None).unwrap();
    let request = view((1, 8), (1, 4));
    let easy = snapshot(&peek, "Book", &request, false);
    let engine = IronCalcEngine::from_xlsx_bytes(&bytes, "Book").unwrap();
    let real = worker::snapshot(&engine, &request);
    assert!(!real.cells.is_empty());
    for cell in &real.cells {
        let first = cell_of(&easy, cell.row, cell.column).unwrap_or_else(|| panic!("the first picture has no cell {},{}", cell.row, cell.column));
        assert_eq!(first.formatted, cell.formatted, "text of {},{}", cell.row, cell.column);
        assert_eq!(first.kind, cell.kind, "kind of {},{}", cell.row, cell.column);
        assert_eq!(first.input.starts_with('='), cell.input.starts_with('='), "formula of {},{}", cell.row, cell.column);
        assert_eq!(easy.styles[first.style as usize].bold, real.styles[cell.style as usize].bold);
        assert_eq!(easy.styles[first.style as usize].fill, real.styles[cell.style as usize].fill);
    }
    assert_eq!(easy.sheets, real.sheets);
    assert_eq!(easy.workbook_name, "Book");
    assert!(!easy.can_undo && !easy.can_redo);
}

#[test]
fn numbers_are_formatted_with_the_workbooks_own_formats() {
    let peek = Peek::open(&workbook(), None).unwrap();
    let easy = snapshot(&peek, "Book", &view((1, 8), (1, 4)), false);
    assert_eq!(cell_of(&easy, 2, 2).map(|c| c.formatted.as_str()), Some("1,234.50"));
    assert_eq!(cell_of(&easy, 3, 2).map(|c| c.formatted.as_str()), Some("19%"));
    assert_eq!(cell_of(&easy, 5, 2).map(|c| c.formatted.as_str()), Some("TRUE"));
    assert_eq!(cell_of(&easy, 6, 2).map(|c| (c.formatted.as_str(), c.kind)), Some(("#DIV/0!", ValueKind::Error)));
    assert_eq!(cell_of(&easy, 4, 2).map(|c| c.input.as_str()), Some("=B2*(1+B3)"));
}

#[test]
fn another_sheet_than_the_one_peeked_is_empty_until_the_engine_is_ready() {
    let peek = Peek::open(&workbook(), None).unwrap();
    let mut request = view((1, 8), (1, 4));
    request.sheet = 7;
    let easy = snapshot(&peek, "Book", &request, false);
    assert_eq!(easy.sheet, 0, "a sheet that is not there is the last one that is");
    let mut e = IronCalcEngine::new_empty();
    e.add_sheet().unwrap();
    let two = e.save_xlsx().unwrap();
    let peek = Peek::open(&two, Some(0)).unwrap();
    request.sheet = 1;
    let easy = snapshot(&peek, "Book", &request, false);
    assert_eq!(easy.sheet, 1);
    assert!(easy.cells.is_empty());
    assert_eq!(easy.sheets.len(), 2);
}

#[test]
fn rows_and_columns_have_the_sizes_of_the_sheet() {
    let peek = Peek::open(&workbook(), None).unwrap();
    let easy = snapshot(&peek, "Book", &view((1, 3), (1, 2)), false);
    assert_eq!(easy.row_heights.len(), 3);
    assert_eq!(easy.column_widths.len(), 2);
    assert!(easy.row_heights.iter().all(|(_, h)| *h > 0.0));
    assert_eq!(easy.rows, vec![(1, 3)]);
}
