//! The charts of a workbook, as plain Rust (no azul types, tested without a window).
//!
//! A chart belongs to a cell: its ANCHOR is a cell, and the chart shows in the flow of the sheet as a bubble at the anchor cell's bottom
//! right corner. The anchor moves with its cell: rows or columns inserted above or to the left of it push it down or right, rows or
//! columns deleted pull it back, and the data range of the chart follows the same way. The charts are saved in the workbook's sidecar
//! (`storage::Sidecar::charts`), so a file written before charts were anchored has none and opens as it always did.
//!
//! In the page view (`page_layout`) a chart is a frame on a page: its top left corner lies at an offset from the anchor cell's bottom
//! right corner (`page_dx`, `page_dy`, px) and it has a size (`page_width`, `page_height`, px; zero is the default size). The offset is
//! relative to the anchor, so the frame follows the anchor when rows or columns come and go.
//!
//! ```text
//!      A    B    C    D
//!  1 | .. | .. | .. | .. |
//!  2 | .. | .. | .. | .. |      the bubble (o) is at the bottom right corner of the anchor cell C3;
//!  3 | .. | .. | ..o| .. |      the chart opens when the bubble is pressed.
//! ```

use serde::{Deserialize, Serialize};

/// The most charts a workbook keeps: more is a sheet nobody reads, and every bubble is a node of the window.
pub const MAX_CHARTS: usize = 64;

/// How many colour schemes a chart has to choose from.
pub const PALETTES: u8 = 5;

/// The size a chart has on a page until the person sets one, px.
pub const DEFAULT_WIDTH: i32 = 360;
pub const DEFAULT_HEIGHT: i32 = 240;
/// The least a chart is made on a page, px: below this the plot is a smudge.
pub const MIN_WIDTH: i32 = 96;
pub const MIN_HEIGHT: i32 = 64;

/// One chart: where it is anchored, the data it draws and how it draws it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartSpec {
    /// The number the chart is told apart by: it stays when other charts come and go.
    pub id: u32,
    /// The sheet the chart is anchored on (0-based).
    pub sheet: u32,
    /// The anchor cell (1-based row and column): the bubble is at its bottom right corner.
    pub row: i32,
    pub column: i32,
    /// The data range (1-based, inclusive), on the same sheet.
    pub first_row: i32,
    pub first_column: i32,
    pub last_row: i32,
    pub last_column: i32,
    /// The title over the chart, as the person gave it; empty: "Chart n" in the person's language, n the chart's place among the
    /// workbook's charts ([`number_of`]). A new chart gets that default written in.
    pub title: String,
    /// The type, by name ([`KIND_NAMES`]): a name stays what it is when the list of types grows.
    pub kind: String,
    /// The series run along the rows (the first column holds the names) instead of down the columns.
    pub by_rows: bool,
    /// The legend under the plot.
    pub legend: bool,
    /// The gridlines of the axes.
    pub grid: bool,
    /// The colour scheme (below [`PALETTES`]).
    pub palette: u8,
    /// Where the chart's top left corner is on its page, px right of the anchor cell's bottom right corner.
    pub page_dx: i32,
    /// Where the chart's top left corner is on its page, px below the anchor cell's bottom right corner.
    pub page_dy: i32,
    /// The chart's width on a page, px (zero: [`DEFAULT_WIDTH`]).
    pub page_width: i32,
    /// The chart's height on a page, px (zero: [`DEFAULT_HEIGHT`]).
    pub page_height: i32,
}

/// The names of the chart types, in the order the chart view offers them.
pub static KIND_NAMES: [&str; 7] = ["line", "area", "bar", "stacked", "scatter", "pie", "donut"];

impl Default for ChartSpec {
    fn default() -> Self {
        Self {
            id: 0,
            sheet: 0,
            row: 1,
            column: 1,
            first_row: 1,
            first_column: 1,
            last_row: 1,
            last_column: 1,
            title: String::new(),
            kind: String::from("bar"),
            by_rows: false,
            legend: true,
            grid: true,
            palette: 0,
            page_dx: 0,
            page_dy: 0,
            page_width: 0,
            page_height: 0,
        }
    }
}

impl ChartSpec {
    /// The index of the type in [`KIND_NAMES`] (a name this version does not know is columns, as in every spreadsheet).
    #[must_use]
    pub fn kind_index(&self) -> usize {
        KIND_NAMES.iter().position(|name| *name == self.kind).unwrap_or(2)
    }

    /// Whether the type has axes: a pie or a donut has none.
    #[must_use]
    pub fn has_axes(&self) -> bool {
        !matches!(self.kind.as_str(), "pie" | "donut")
    }

    /// The scheme of the chart, held below [`PALETTES`].
    #[must_use]
    pub fn palette_index(&self) -> u8 {
        self.palette.min(PALETTES - 1)
    }

    /// The size of the chart on a page, px: the person's, else the default; never below the least.
    #[must_use]
    pub fn page_size(&self) -> (i32, i32) {
        let pick = |own: i32, default: i32, least: i32| if own > 0 { own.max(least) } else { default };
        (pick(self.page_width, DEFAULT_WIDTH, MIN_WIDTH), pick(self.page_height, DEFAULT_HEIGHT, MIN_HEIGHT))
    }
}

/// A change of the workbook that moves what the charts are anchored to: rows or columns inserted or deleted, a sheet deleted or moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    InsertRows { sheet: u32, at: i32, count: i32 },
    DeleteRows { sheet: u32, at: i32, count: i32 },
    InsertColumns { sheet: u32, at: i32, count: i32 },
    DeleteColumns { sheet: u32, at: i32, count: i32 },
    /// The sheet (0-based) was deleted: its charts go with it, and the charts of the sheets after it are one sheet nearer the start.
    SheetDeleted { sheet: u32 },
    /// The sheet `from` now stands at `to`: the sheets in between make room for it, and the charts stay on their sheets.
    SheetMoved { from: u32, to: u32 },
    /// The sheet `from` was copied as the sheet `to`: its charts are copied with it (to the most a workbook holds).
    SheetCopied { from: u32, to: u32 },
}

/// Where a position (a row or a column, 1-based) goes when `count` positions are inserted at `at`, or deleted from `at`. A position
/// inside the deleted block lands on the first position after it (which is `at` once the block is gone).
fn moved(position: i32, at: i32, count: i32, insert: bool) -> i32 {
    let count = count.max(0);
    if insert {
        if position >= at {
            position.saturating_add(count)
        } else {
            position
        }
    } else if position < at {
        position
    } else if position >= at.saturating_add(count) {
        position - count
    } else {
        at
    }
}

/// Where the LAST position of a range goes: inserting inside the range makes it longer, deleting its tail shortens it.
fn moved_end(position: i32, at: i32, count: i32, insert: bool) -> i32 {
    let count = count.max(0);
    if insert || position < at {
        return moved(position, at, count, insert);
    }
    if position >= at.saturating_add(count) {
        position - count
    } else {
        at - 1
    }
}

/// Where sheet `sheet` stands after the sheet `from` was moved to `to`.
fn sheet_after_move(sheet: u32, from: u32, to: u32) -> u32 {
    if sheet == from {
        to
    } else if from < to && sheet > from && sheet <= to {
        sheet - 1
    } else if from > to && sheet >= to && sheet < from {
        sheet + 1
    } else {
        sheet
    }
}

impl ChartSpec {
    /// The chart after `edit`: its anchor and its data range follow their cells. `false` when the chart has no data left to draw (the
    /// whole of its data was deleted, or its sheet was): it is taken away then, not left to draw what moved into its place.
    pub fn shift(&mut self, edit: Edit) -> bool {
        let (rows, at, count, insert, sheet) = match edit {
            Edit::InsertRows { sheet, at, count } => (true, at, count, true, sheet),
            Edit::DeleteRows { sheet, at, count } => (true, at, count, false, sheet),
            Edit::InsertColumns { sheet, at, count } => (false, at, count, true, sheet),
            Edit::DeleteColumns { sheet, at, count } => (false, at, count, false, sheet),
            Edit::SheetDeleted { sheet } => {
                if self.sheet == sheet {
                    return false;
                }
                if self.sheet > sheet {
                    self.sheet -= 1;
                }
                return true;
            }
            Edit::SheetMoved { from, to } => {
                self.sheet = sheet_after_move(self.sheet, from, to);
                return true;
            }
            Edit::SheetCopied { .. } => return true,
        };
        if sheet != self.sheet {
            return true;
        }
        let (first, last) = if rows { (self.first_row, self.last_row) } else { (self.first_column, self.last_column) };
        if !insert && first >= at && last < at.saturating_add(count.max(0)) {
            return false;
        }
        if rows {
            self.row = moved(self.row, at, count, insert).max(1);
            self.first_row = moved(self.first_row, at, count, insert).max(1);
            self.last_row = moved_end(self.last_row, at, count, insert).max(self.first_row);
        } else {
            self.column = moved(self.column, at, count, insert).max(1);
            self.first_column = moved(self.first_column, at, count, insert).max(1);
            self.last_column = moved_end(self.last_column, at, count, insert).max(self.first_column);
        }
        true
    }
}

/// Every chart after `edit`; a chart with no data left to draw is taken away, and the charts of a copied sheet are copied.
pub fn shift_all(charts: &mut Vec<ChartSpec>, edit: Edit) {
    if let Edit::SheetCopied { from, to } = edit {
        let copies: Vec<ChartSpec> = on_sheet(charts, from).cloned().collect();
        for copy in copies {
            if charts.len() >= MAX_CHARTS {
                break;
            }
            let id = next_id(charts);
            charts.push(ChartSpec { id, sheet: to, ..copy });
        }
        return;
    }
    charts.retain_mut(|chart| chart.shift(edit));
}

/// The number a new chart takes: one past the largest.
#[must_use]
pub fn next_id(charts: &[ChartSpec]) -> u32 {
    charts.iter().map(|c| c.id).max().map_or(1, |id| id.saturating_add(1))
}

/// Adds a chart anchored at the cell (`row`, `column`) of `sheet`, drawing the range `first_row..=last_row` by `first_column..=last_column`.
/// `None` when the workbook has [`MAX_CHARTS`] already.
pub fn add(
    charts: &mut Vec<ChartSpec>,
    sheet: u32,
    anchor: (i32, i32),
    range: (i32, i32, i32, i32),
) -> Option<u32> {
    if charts.len() >= MAX_CHARTS {
        return None;
    }
    let id = next_id(charts);
    let (first_row, first_column, last_row, last_column) = range;
    charts.push(ChartSpec {
        id,
        sheet,
        row: anchor.0.max(1),
        column: anchor.1.max(1),
        first_row: first_row.max(1),
        first_column: first_column.max(1),
        last_row: last_row.max(first_row).max(1),
        last_column: last_column.max(first_column).max(1),
        ..ChartSpec::default()
    });
    Some(id)
}

/// The place of chart `id` among the workbook's charts, counted from 1 (the n of its default title "Chart n"); 0 when there is no such chart.
#[must_use]
pub fn number_of(charts: &[ChartSpec], id: u32) -> usize {
    charts.iter().position(|c| c.id == id).map_or(0, |at| at + 1)
}

/// The chart with this number.
#[must_use]
pub fn find(charts: &[ChartSpec], id: u32) -> Option<&ChartSpec> {
    charts.iter().find(|c| c.id == id)
}

/// The chart with this number, to change.
pub fn find_mut(charts: &mut [ChartSpec], id: u32) -> Option<&mut ChartSpec> {
    charts.iter_mut().find(|c| c.id == id)
}

/// Takes the chart with this number away; whether there was one.
pub fn remove(charts: &mut Vec<ChartSpec>, id: u32) -> bool {
    let before = charts.len();
    charts.retain(|c| c.id != id);
    charts.len() != before
}

/// The charts anchored on `sheet`, in the order they were added.
pub fn on_sheet(charts: &[ChartSpec], sheet: u32) -> impl Iterator<Item = &ChartSpec> {
    charts.iter().filter(move |c| c.sheet == sheet)
}

#[cfg(test)]
#[path = "charts_test.rs"]
mod charts_test;
