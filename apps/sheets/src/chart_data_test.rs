//! The chart preview's reading of a range: numbers as cells show them, the header, the categories, the series, the caps.

use super::*;
use crate::worker::{CellView, Snapshot};

fn cell(row: i32, column: i32, shown: &str, kind: ValueKind) -> CellView {
    CellView {
        row,
        column,
        formatted: shown.to_string(),
        input: shown.to_string(),
        kind,
        style: 0,
    }
}

fn text(row: i32, column: i32, shown: &str) -> CellView {
    cell(row, column, shown, ValueKind::Text)
}

fn number(row: i32, column: i32, shown: &str) -> CellView {
    cell(row, column, shown, ValueKind::Number)
}

fn cache(cells: Vec<CellView>) -> ViewCache {
    ViewCache::of(Snapshot {
        cells,
        ..Snapshot::default()
    })
}

#[test]
fn a_number_is_read_the_way_a_cell_shows_it() {
    assert_eq!(parse_number("42", false), Some(42.0));
    assert_eq!(parse_number("-7.5", false), Some(-7.5));
    assert_eq!(parse_number("1,234.50", false), Some(1234.5));
    assert_eq!(parse_number(" 3 ", false), Some(3.0));
    assert_eq!(parse_number("$3", false), Some(3.0));
    assert_eq!(parse_number("\u{20ac}1,000", false), Some(1000.0));
    assert_eq!(parse_number("12%", false), Some(0.12));
    assert_eq!(parse_number("12.5 %", false), Some(0.125));
    assert_eq!(parse_number("(5)", false), Some(-5.0), "a loss in brackets");
    assert_eq!(parse_number("1e3", false), Some(1000.0));
}

#[test]
fn what_is_no_number_is_none_and_so_is_what_has_no_finite_value() {
    for text in ["", "  ", "Total", "abc", "12 apples", "-", ".", "inf", "NaN", "1/2/2027", "#DIV/0!"] {
        assert_eq!(parse_number(text, false), None, "{text:?}");
    }
}

#[test]
fn a_header_row_and_a_category_column_are_found_by_eye() {
    // B2:D5 of a sheet: names on top, months down the side
    let c = cache(vec![
        text(2, 2, "Month"),
        text(2, 3, "North"),
        text(2, 4, "South"),
        text(3, 2, "Jan"),
        number(3, 3, "10"),
        number(3, 4, "20"),
        text(4, 2, "Feb"),
        number(4, 3, "11"),
        number(4, 4, "21"),
        text(5, 2, "Mar"),
        number(5, 3, "12"),
        number(5, 4, "22"),
    ]);
    let data = from_range(&c, CellArea::spanning(0, 2, 2, 5, 4));
    assert_eq!(data.categories, vec!["Jan", "Feb", "Mar"]);
    assert_eq!(data.series.len(), 2);
    assert_eq!(data.series[0], Series { name: "North".to_string(), values: vec![10.0, 11.0, 12.0] });
    assert_eq!(data.series[1], Series { name: "South".to_string(), values: vec![20.0, 21.0, 22.0] });
    assert_eq!((data.cut_rows, data.cut_columns), (0, 0));
}

#[test]
fn numbers_only_are_series_without_names_or_categories() {
    let c = cache(vec![number(1, 1, "1"), number(1, 2, "10"), number(2, 1, "2"), number(2, 2, "20"), number(3, 1, "3"), number(3, 2, "30")]);
    let data = from_range(&c, CellArea::spanning(0, 1, 1, 3, 2));
    assert!(data.categories.is_empty(), "no text column: the caller numbers the categories");
    assert_eq!(data.series.len(), 2);
    assert_eq!(data.series[0].name, "", "no header: the caller numbers the series");
    assert_eq!(data.series[0].values, vec![1.0, 2.0, 3.0]);
    assert_eq!(data.series[1].values, vec![10.0, 20.0, 30.0]);
}

#[test]
fn one_column_of_numbers_is_one_series() {
    let c = cache(vec![number(5, 3, "4"), number(6, 3, "5"), number(7, 3, "6")]);
    let data = from_range(&c, CellArea::spanning(0, 5, 3, 7, 3));
    assert_eq!(data.series.len(), 1);
    assert_eq!(data.series[0].values, vec![4.0, 5.0, 6.0]);
}

#[test]
fn a_range_with_no_number_or_no_cell_has_nothing_to_draw() {
    let words = cache(vec![text(1, 1, "a"), text(1, 2, "b"), text(2, 1, "c"), text(2, 2, "d")]);
    assert!(from_range(&words, CellArea::spanning(0, 1, 1, 2, 2)).series.is_empty());
    let nothing = cache(Vec::new());
    assert_eq!(from_range(&nothing, CellArea::spanning(0, 1, 1, 9, 9)), ChartData { cut_rows: 0, cut_columns: 0, ..ChartData::default() });
    assert!(from_range(&nothing, CellArea::cell(crate::engine::CellAddr::new(0, 1, 1))).series.is_empty());
}

#[test]
fn a_note_column_beside_the_numbers_draws_nothing() {
    let c = cache(vec![
        text(1, 1, "Item"),
        text(1, 2, "Cost"),
        text(1, 3, "Note"),
        text(2, 1, "Rent"),
        number(2, 2, "900"),
        text(2, 3, "monthly"),
        text(3, 1, "Food"),
        number(3, 2, "300"),
        text(3, 3, "weekly"),
    ]);
    let data = from_range(&c, CellArea::spanning(0, 1, 1, 3, 3));
    assert_eq!(data.categories, vec!["Rent", "Food"]);
    assert_eq!(data.series.len(), 1, "only the cost column has numbers");
    assert_eq!(data.series[0].name, "Cost");
}

#[test]
fn a_cell_that_holds_no_number_in_a_series_is_a_zero_and_a_formatted_number_counts() {
    let c = cache(vec![number(1, 1, "$1,200.00"), text(2, 1, "n/a"), number(3, 1, "(30)"), number(1, 2, "5"), number(2, 2, "6"), number(3, 2, "7")]);
    let data = from_range(&c, CellArea::spanning(0, 1, 1, 3, 2));
    assert_eq!(data.series[0].values, vec![1200.0, 0.0, -30.0]);
}

#[test]
fn the_preview_draws_at_most_the_series_and_categories_a_chart_can_show_and_says_how_many_it_left_out() {
    let mut cells = Vec::new();
    let rows = i32::try_from(MAX_CATEGORIES).unwrap() + 40;
    let columns = i32::try_from(MAX_SERIES).unwrap() + 3;
    for r in 1..=rows {
        for c in 1..=columns {
            cells.push(number(r, c, "1"));
        }
    }
    let data = from_range(&cache(cells), CellArea::spanning(0, 1, 1, rows, columns));
    assert_eq!(data.series.len(), MAX_SERIES);
    assert!(data.series.iter().all(|s| s.values.len() == MAX_CATEGORIES));
    assert_eq!(data.cut_rows, 40);
    assert_eq!(data.cut_columns, 3);
}

#[test]
fn the_series_can_run_along_the_rows_as_well_as_down_the_columns() {
    // A1:D3 with the names down the side and the months along the top
    let c = cache(vec![
        text(1, 1, ""),
        text(1, 2, "Jan"),
        text(1, 3, "Feb"),
        text(1, 4, "Mar"),
        text(2, 1, "North"),
        number(2, 2, "1"),
        number(2, 3, "2"),
        number(2, 4, "3"),
        text(3, 1, "South"),
        number(3, 2, "4"),
        number(3, 3, "5"),
        number(3, 4, "6"),
    ]);
    let area = CellArea::spanning(0, 1, 1, 3, 4);
    let by_rows = from_range_by(&c, area, true);
    assert_eq!(by_rows.categories, vec!["Jan", "Feb", "Mar"]);
    let names: Vec<&str> = by_rows.series.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["North", "South"]);
    assert_eq!(by_rows.series[1].values, vec![4.0, 5.0, 6.0]);
    assert_eq!(from_range(&c, area), from_range_by(&c, area, false), "by columns is the reading there always was");
}

#[test]
fn one_selected_cell_draws_the_block_of_filled_cells_around_it() {
    let c = cache(vec![
        text(2, 2, "Month"),
        text(2, 3, "North"),
        text(3, 2, "Jan"),
        number(3, 3, "1"),
        text(4, 2, "Feb"),
        number(4, 3, "2"),
        number(9, 9, "9"),
    ]);
    let region = region_around(&c, 0, 3, 3);
    assert_eq!((region.row, region.column, region.last_row(), region.last_column()), (2, 2, 4, 3));
    let alone = region_around(&c, 0, 9, 9);
    assert_eq!((alone.row, alone.column, alone.width, alone.height), (9, 9, 1, 1), "a lone cell is itself");
    let empty = region_around(&c, 0, 20, 20);
    assert_eq!((empty.width, empty.height), (1, 1));
}

#[test]
fn a_german_number_is_read_with_its_own_marks() {
    assert_eq!(parse_number("1.234,50", true), Some(1234.5));
    assert_eq!(parse_number("12,5 %", true), Some(0.125));
    assert_eq!(parse_number("1.000", true), Some(1000.0));
}
