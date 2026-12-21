//! What a chart preview draws: the selected range as series, read from the snapshot the grid draws from (so only what the window has
//! loaded; a range partly outside it previews what is in it).
//!
//! The reading is the one a person does with the eye: when the first row of the range holds no number it is the header (the series'
//! names), when the first column of the rest holds no number it is the categories (the x axis), every other column is a series.
//! Nothing here is the chart's own: the Chart widget draws what [`ChartData`] hands it.

use crate::{engine::CellArea, worker::ValueKind, ViewCache};

/// The most series a preview draws: the chart's palette has eight colours, a ninth would repeat the first.
pub const MAX_SERIES: usize = 8;

/// The most categories (rows) a preview draws: more is a picture nobody can read, and the chart lays out every one.
pub const MAX_CATEGORIES: usize = 500;

/// One series: its name (empty: the caller numbers it) and one value per category.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Series {
    pub name: String,
    pub values: Vec<f32>,
}

/// The range as a chart reads it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ChartData {
    /// The names along the x axis (empty: the caller numbers them).
    pub categories: Vec<String>,
    pub series: Vec<Series>,
    /// Rows the cap of [`MAX_CATEGORIES`] left out.
    pub cut_rows: usize,
    /// Columns the cap of [`MAX_SERIES`] left out.
    pub cut_columns: usize,
}

/// A number as a cell shows it: "1,234.50", "12 %", "$3", "(5)" (a loss in brackets), "-7"; `None` for anything else and for what is
/// no finite number. With `comma` the marks change places: "1.234,50".
#[must_use]
pub fn parse_number(shown: &str, comma: bool) -> Option<f64> {
    let trimmed = shown.trim();
    if trimmed.is_empty() {
        return None;
    }
    let brackets = trimmed.starts_with('(') && trimmed.ends_with(')');
    let percent = trimmed.ends_with('%');
    let digits: String = trimmed
        .chars()
        .filter_map(|c| match (c, comma) {
            ('.', true) | (',', false) => None,
            (',', true) => Some('.'),
            _ => Some(c),
        })
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '(' | ')' | '%' | '$' | '\u{20ac}' | '\u{a3}' | '\u{a5}'))
        .collect();
    let mut value: f64 = digits.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    if percent {
        value /= 100.0;
    }
    Some(if brackets { -value.abs() } else { value })
}

/// Whether the cell at `row`, `column` shows a number.
fn is_number(cache: &ViewCache, row: i32, column: i32) -> bool {
    cache
        .cell(row, column)
        .is_some_and(|v| v.kind == ValueKind::Number || (v.kind != ValueKind::Text && parse_number(&v.formatted, cache.snapshot.decimal_comma).is_some()))
}

/// What the cell at `row`, `column` shows ("" when the snapshot has nothing there).
fn shown(cache: &ViewCache, row: i32, column: i32) -> String {
    cache.shown(row, column)
}

/// The range `area` as a chart reads it, the series down its columns. An empty range, or one with no number in it, has no series.
#[must_use]
pub fn from_range(cache: &ViewCache, area: CellArea) -> ChartData {
    from_range_by(cache, area, false)
}

/// The range `area` as a chart reads it: the series down its columns, or along its rows (`by_rows`: the first column of the range holds
/// the names of the series and its first row the categories, as the columns reading has them the other way round).
#[must_use]
pub fn from_range_by(cache: &ViewCache, area: CellArea, by_rows: bool) -> ChartData {
    // the reading is done on a grid whose rows are the area's rows (or, by rows, its columns)
    let (first_row, last_row, first_column, last_column) = if by_rows {
        (area.column, area.last_column(), area.row, area.last_row())
    } else {
        (area.row, area.last_row(), area.column, area.last_column())
    };
    let actual = |row: i32, column: i32| if by_rows { (column, row) } else { (row, column) };
    let number = |row: i32, column: i32| {
        let (r, c) = actual(row, column);
        is_number(cache, r, c)
    };
    let shown_at = |row: i32, column: i32| {
        let (r, c) = actual(row, column);
        shown(cache, r, c)
    };
    let present = |row: i32, column: i32| {
        let (r, c) = actual(row, column);
        cache.cell(r, c).is_some()
    };
    if last_row < first_row || last_column < first_column {
        return ChartData::default();
    }
    // a header: more than one row, and no number among the cells of the first
    let header = last_row > first_row && !(first_column..=last_column).any(|c| number(first_row, c));
    let data_first = if header { first_row + 1 } else { first_row };
    // categories: more than one column, and no number in the first column below the header
    let categories_column = last_column > first_column
        && !(data_first..=last_row).any(|r| number(r, first_column))
        && (data_first..=last_row).any(|r| present(r, first_column));
    let value_first = if categories_column { first_column + 1 } else { first_column };
    let rows_all = usize::try_from(last_row - data_first + 1).unwrap_or(0);
    let rows = rows_all.min(MAX_CATEGORIES);
    let last_kept = data_first + i32::try_from(rows).unwrap_or(0) - 1;
    let columns_all = usize::try_from(last_column - value_first + 1).unwrap_or(0);
    let mut data = ChartData {
        cut_rows: rows_all - rows,
        cut_columns: columns_all.saturating_sub(MAX_SERIES),
        ..ChartData::default()
    };
    if categories_column {
        data.categories = (data_first..=last_kept).map(|r| shown_at(r, first_column)).collect();
    }
    for column in (value_first..=last_column).take(MAX_SERIES) {
        // a column with no number at all draws nothing (a note column beside the data)
        if !(data_first..=last_kept).any(|r| number(r, column)) {
            continue;
        }
        let values = (data_first..=last_kept)
            .map(|r| parse_number(&shown_at(r, column), cache.snapshot.decimal_comma).map_or(0.0, |v| v as f32))
            .collect();
        let name = if header { shown_at(first_row, column) } else { String::new() };
        data.series.push(Series { name, values });
    }
    // nothing to draw: the caps and the categories of an empty reading mean nothing
    if data.series.is_empty() {
        return ChartData::default();
    }
    data
}

/// The block of filled cells around (`row`, `column`), found in what the snapshot holds: what a chart of one selected cell draws. The block
/// reaches up, down, left and right until an empty row or column (at most [`REGION_ROWS`] rows and [`REGION_COLUMNS`] columns); the cell
/// alone when its neighbours are empty.
#[must_use]
pub fn region_around(cache: &ViewCache, sheet: u32, row: i32, column: i32) -> CellArea {
    let filled = |r: i32, c: i32| cache.cell(r, c).is_some_and(|v| !v.formatted.is_empty());
    let (mut top, mut bottom, mut left, mut right) = (row, row, column, column);
    loop {
        let before = (top, bottom, left, right);
        if top > 1 && top - row > -REGION_ROWS && (left..=right).any(|c| filled(top - 1, c)) {
            top -= 1;
        }
        if bottom - row < REGION_ROWS && (left..=right).any(|c| filled(bottom + 1, c)) {
            bottom += 1;
        }
        if left > 1 && (top..=bottom).any(|r| filled(r, left - 1)) && column - left < REGION_COLUMNS {
            left -= 1;
        }
        if right - column < REGION_COLUMNS && (top..=bottom).any(|r| filled(r, right + 1)) {
            right += 1;
        }
        if (top, bottom, left, right) == before {
            break;
        }
    }
    CellArea::spanning(sheet, top, left, bottom, right)
}

/// How far [`region_around`] reaches from the cell down and up, in rows.
pub const REGION_ROWS: i32 = 200;

/// How far [`region_around`] reaches from the cell to the left and right, in columns.
pub const REGION_COLUMNS: i32 = 26;

#[cfg(test)]
#[path = "chart_data_test.rs"]
mod chart_data_test;
