//! The charts of a workbook: the anchor moves with its cell, the file keeps them, an old file has none. No window.

use super::*;
use crate::storage::Sidecar;

fn one(row: i32, column: i32) -> Vec<ChartSpec> {
    let mut charts = Vec::new();
    add(&mut charts, 0, (row, column), (2, 1, 6, 4)).expect("room for a chart");
    charts
}

#[test]
fn a_new_chart_is_anchored_at_its_cell_and_gets_the_next_number() {
    let mut charts = one(7, 3);
    assert_eq!((charts[0].row, charts[0].column), (7, 3));
    assert_eq!(charts[0].id, 1);
    let second = add(&mut charts, 0, (1, 1), (1, 1, 2, 2)).unwrap();
    assert_eq!(second, 2);
    assert!(remove(&mut charts, 1));
    assert_eq!(add(&mut charts, 0, (1, 1), (1, 1, 2, 2)), Some(3), "a number is not taken again while a larger one is there");
    assert!(!remove(&mut charts, 99));
}

#[test]
fn a_workbook_keeps_at_most_the_most_charts_and_says_none_past_it() {
    let mut charts = Vec::new();
    for _ in 0..MAX_CHARTS {
        assert!(add(&mut charts, 0, (1, 1), (1, 1, 1, 1)).is_some());
    }
    assert_eq!(add(&mut charts, 0, (1, 1), (1, 1, 1, 1)), None);
    assert_eq!(charts.len(), MAX_CHARTS);
}

#[test]
fn rows_inserted_above_the_anchor_push_it_down_and_rows_below_leave_it() {
    let mut charts = one(7, 3);
    shift_all(&mut charts, Edit::InsertRows { sheet: 0, at: 3, count: 2 });
    assert_eq!((charts[0].row, charts[0].column), (9, 3));
    assert_eq!((charts[0].first_row, charts[0].last_row), (2, 8), "rows inserted inside the data make it longer");
    shift_all(&mut charts, Edit::InsertRows { sheet: 0, at: 1, count: 1 });
    assert_eq!((charts[0].first_row, charts[0].last_row), (3, 9), "rows inserted above the data push all of it down");
    shift_all(&mut charts, Edit::InsertRows { sheet: 0, at: 20, count: 5 });
    assert_eq!(charts[0].row, 10);
}

#[test]
fn rows_deleted_above_the_anchor_pull_it_up_and_rows_that_hold_it_leave_it_at_the_place_they_were() {
    let mut charts = one(7, 3);
    shift_all(&mut charts, Edit::DeleteRows { sheet: 0, at: 1, count: 2 });
    assert_eq!(charts[0].row, 5);
    shift_all(&mut charts, Edit::DeleteRows { sheet: 0, at: 4, count: 3 });
    assert_eq!(charts[0].row, 4, "the cell is gone: the anchor stays where it was in the sheet");
    assert!(charts[0].last_row >= charts[0].first_row, "a range never turns upside down");
}

#[test]
fn columns_move_the_anchor_sideways_and_another_sheet_is_not_touched() {
    let mut charts = one(7, 3);
    shift_all(&mut charts, Edit::InsertColumns { sheet: 0, at: 1, count: 1 });
    assert_eq!(charts[0].column, 4);
    shift_all(&mut charts, Edit::DeleteColumns { sheet: 0, at: 2, count: 1 });
    assert_eq!(charts[0].column, 3);
    shift_all(&mut charts, Edit::InsertRows { sheet: 1, at: 1, count: 9 });
    assert_eq!(charts[0].row, 7, "the other sheet's rows are not this chart's");
}

#[test]
fn an_insert_inside_the_range_makes_it_longer_and_a_delete_of_its_tail_makes_it_shorter() {
    let mut charts = one(7, 3);
    shift_all(&mut charts, Edit::InsertRows { sheet: 0, at: 4, count: 2 });
    assert_eq!((charts[0].first_row, charts[0].last_row), (2, 8));
    shift_all(&mut charts, Edit::DeleteRows { sheet: 0, at: 7, count: 5 });
    assert_eq!((charts[0].first_row, charts[0].last_row), (2, 6));
}

#[test]
fn deleting_the_whole_data_of_a_chart_takes_the_chart_away_instead_of_drawing_what_moved_into_its_place() {
    let mut charts = one(7, 3);
    shift_all(&mut charts, Edit::DeleteRows { sheet: 0, at: 2, count: 5 });
    assert!(charts.is_empty(), "rows 2 to 6 held all of its data");
    let mut charts = one(7, 3);
    shift_all(&mut charts, Edit::DeleteColumns { sheet: 0, at: 1, count: 4 });
    assert!(charts.is_empty(), "columns 1 to 4 held all of its data");
    let mut charts = one(7, 3);
    shift_all(&mut charts, Edit::DeleteRows { sheet: 0, at: 2, count: 4 });
    assert_eq!(charts.len(), 1, "one row of its data is left");
}

fn on_sheets(sheets: &[u32]) -> Vec<ChartSpec> {
    let mut charts = Vec::new();
    for sheet in sheets {
        add(&mut charts, *sheet, (7, 3), (2, 1, 6, 4)).expect("room for a chart");
    }
    charts
}

fn sheets_of(charts: &[ChartSpec]) -> Vec<u32> {
    charts.iter().map(|c| c.sheet).collect()
}

#[test]
fn deleting_a_sheet_takes_its_charts_away_and_the_sheets_after_it_move_up() {
    let mut charts = on_sheets(&[0, 1, 2, 2, 3]);
    shift_all(&mut charts, Edit::SheetDeleted { sheet: 2 });
    assert_eq!(sheets_of(&charts), vec![0, 1, 2], "the two charts of sheet 2 are gone and sheet 3 is sheet 2 now");
    let mut charts = on_sheets(&[0, 1]);
    shift_all(&mut charts, Edit::SheetDeleted { sheet: 0 });
    assert_eq!(sheets_of(&charts), vec![0], "the chart of sheet 1 stays with its sheet, which is the first now");
}

#[test]
fn moving_a_sheet_keeps_each_chart_on_its_own_sheet() {
    let mut charts = on_sheets(&[0, 1, 2, 3]);
    shift_all(&mut charts, Edit::SheetMoved { from: 1, to: 0 });
    assert_eq!(sheets_of(&charts), vec![1, 0, 2, 3]);
    let mut charts = on_sheets(&[0, 1, 2, 3]);
    shift_all(&mut charts, Edit::SheetMoved { from: 0, to: 2 });
    assert_eq!(sheets_of(&charts), vec![2, 0, 1, 3]);
    let mut charts = on_sheets(&[0, 1, 2, 3]);
    shift_all(&mut charts, Edit::SheetMoved { from: 3, to: 1 });
    assert_eq!(sheets_of(&charts), vec![0, 2, 3, 1]);
}

#[test]
fn copying_a_sheet_copies_its_charts_with_numbers_of_their_own() {
    let mut charts = on_sheets(&[0, 1, 0]);
    shift_all(&mut charts, Edit::SheetCopied { from: 0, to: 2 });
    assert_eq!(sheets_of(&charts), vec![0, 1, 0, 2, 2]);
    let mut ids: Vec<u32> = charts.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 5, "no number is used twice");
    let mut full = on_sheets(&[0; MAX_CHARTS]);
    shift_all(&mut full, Edit::SheetCopied { from: 0, to: 1 });
    assert_eq!(full.len(), MAX_CHARTS, "a workbook holds no more charts than the most");
}

#[test]
fn the_anchor_is_saved_with_the_workbook_and_comes_back() {
    let mut sidecar = Sidecar::titled("Budget");
    sidecar.charts = one(7, 3);
    sidecar.charts[0].kind = "pie".into();
    sidecar.charts[0].palette = 3;
    let json = serde_json::to_string(&sidecar).unwrap();
    let back: Sidecar = serde_json::from_str(&json).unwrap();
    assert_eq!(back.charts, sidecar.charts);
    assert_eq!(back.charts[0].kind_index(), 5);
}

#[test]
fn a_file_saved_before_charts_were_anchored_opens_with_none() {
    let old = r#"{"title":"Budget","zoom":125,"sheet":1,"active":[4,2],"top_left":[1,1],"modified":7,"origin":null}"#;
    let sidecar: Sidecar = serde_json::from_str(old).unwrap();
    assert!(sidecar.charts.is_empty());
    assert_eq!(sidecar.title, "Budget");
    assert_eq!(sidecar.zoom, 125);
}

#[test]
fn a_chart_with_a_field_missing_or_a_type_this_version_does_not_know_still_opens() {
    let spec: ChartSpec = serde_json::from_str(r#"{"id":4,"row":9,"kind":"radar"}"#).unwrap();
    assert_eq!((spec.id, spec.row, spec.column), (4, 9, 1));
    assert_eq!(spec.kind_index(), 2, "an unknown type is columns");
    assert!(spec.legend && spec.grid);
    let tall = ChartSpec { palette: 200, ..ChartSpec::default() };
    assert_eq!(tall.palette_index(), PALETTES - 1);
}

#[test]
fn a_pie_has_no_axes_and_the_other_types_have() {
    let mut spec = ChartSpec::default();
    for name in KIND_NAMES {
        spec.kind = name.into();
        assert_eq!(spec.has_axes(), !matches!(name, "pie" | "donut"), "{name}");
    }
}
