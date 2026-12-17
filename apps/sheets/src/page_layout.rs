//! The page view of a workbook as plain Rust (no azul types, tested without a window).
//!
//! The FLOW is the sheet as a grid that scrolls without end; the PAGES are the same sheet cut into the sheets of paper the report will be
//! printed on, laid side by side in one strip that scrolls sideways (the way AzReview shows a document). A page is A4 landscape at 96 dpi
//! with a margin all around; its cells have the sheet's standard row height and column width, so a page holds
//! [`rows_per_page`] rows of [`columns_per_page`] columns. The pages run down a band of columns first and then across to the next band:
//!
//! ```text
//!   page 1      page 2      page 3      page 4
//!  +-------+   +-------+   +-------+   +-------+
//!  | A1:J27|   |A28:J54|   |K1:T27 |   |K28:T54|        band of columns A:J, then K:T
//!  +-------+   +-------+   +-------+   +-------+
//! ```
//!
//! A chart is a frame on the page that holds its top left corner. Its place is saved as an offset from the anchor cell's bottom right
//! corner (`charts::ChartSpec::page_dx`, `page_dy`) and a size, so it follows its anchor when rows or columns come and go. The page keeps
//! a chart whole: a frame that would stand over the page's edge is held inside the margins.

use crate::charts::{ChartSpec, MIN_HEIGHT, MIN_WIDTH};

/// The two ways the workbook is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    /// The grid that scrolls without end (the default).
    #[default]
    Flow,
    /// The pages of the report side by side.
    Pages,
}

impl ViewMode {
    /// The icon of the mode's button.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Flow => "notes",
            Self::Pages => "description",
        }
    }

    /// The key of the mode's name (the same words as AzWriter's: "Flow" and "Page layout").
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Flow => "azsheets-flow-layout",
            Self::Pages => "azsheets-page-layout",
        }
    }
}

/// A page's width, px (A4 landscape at 96 dpi).
pub const PAGE_WIDTH: f32 = 1123.0;
/// A page's height, px.
pub const PAGE_HEIGHT: f32 = 794.0;
/// The margin around the cells and the charts of a page, px.
pub const MARGIN: f32 = 48.0;
/// The height of a row on a page, px.
pub const ROW_PX: f32 = 25.0;
/// The width of a column on a page, px.
pub const COLUMN_PX: f32 = 100.0;
/// The most rows and columns of the sheet the page view fetches (a sheet has more than a report prints).
pub const FETCH_ROWS: i32 = 1000;
pub const FETCH_COLUMNS: i32 = 40;
/// The most pages the strip holds: a sheet with more is cut off at the last page (every page is a window node tree).
pub const MAX_PAGES: i32 = 120;

/// How many rows a page holds.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn rows_per_page() -> i32 {
    ((PAGE_HEIGHT - 2.0 * MARGIN) / ROW_PX).floor() as i32
}

/// How many columns a page holds.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn columns_per_page() -> i32 {
    ((PAGE_WIDTH - 2.0 * MARGIN) / COLUMN_PX).floor() as i32
}

/// A frame on a page, px from the page's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One page: which cells it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    /// Its place in the strip (0-based).
    pub index: usize,
    /// The first row it holds (1-based).
    pub first_row: i32,
    /// The first column it holds (1-based).
    pub first_column: i32,
    /// The rows and the columns it holds.
    pub rows: i32,
    pub columns: i32,
}

impl Page {
    /// Where the page's cells start on the sheet's plane (the plane has the sheet's cells at their standard size), px.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn origin(&self) -> (f32, f32) {
        ((self.first_column - 1) as f32 * COLUMN_PX, (self.first_row - 1) as f32 * ROW_PX)
    }

    /// Whether the cell (1-based) is on this page.
    #[must_use]
    pub fn holds(&self, row: i32, column: i32) -> bool {
        row >= self.first_row
            && row < self.first_row + self.rows
            && column >= self.first_column
            && column < self.first_column + self.columns
    }
}

/// How the sheet is cut: bands of rows down, bands of columns across.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub row_bands: i32,
    pub column_bands: i32,
}

/// The bands that hold `extent` (the sheet's last used row and column) and the top left corner of every chart's frame.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn layout(extent: (i32, i32), charts: &[&ChartSpec]) -> Layout {
    let (rows, columns) = (rows_per_page(), columns_per_page());
    let mut last_row = extent.0.max(1);
    let mut last_column = extent.1.max(1);
    for chart in charts {
        let (x, y, _, _) = plane_rect(chart);
        // the cell the frame's top left corner lies in: a chart stands on the page of that corner ([`frame_of`]) and is held inside the
        // margins of it, so its far corner asks for no page of its own
        last_row = last_row.max((y / ROW_PX).floor() as i32 + 1);
        last_column = last_column.max((x / COLUMN_PX).floor() as i32 + 1);
    }
    let row_bands = ((last_row + rows - 1) / rows).clamp(1, MAX_PAGES);
    let column_bands = ((last_column + columns - 1) / columns).clamp(1, (MAX_PAGES / row_bands).max(1));
    Layout { row_bands, column_bands }
}

impl Layout {
    /// How many pages the strip has.
    #[must_use]
    pub fn count(&self) -> usize {
        usize::try_from(self.row_bands * self.column_bands).unwrap_or(1).max(1)
    }

    /// The page `index` (held to the last page).
    #[must_use]
    pub fn page(&self, index: usize) -> Page {
        let index = index.min(self.count() - 1);
        let i = i32::try_from(index).unwrap_or(0);
        let (rows, columns) = (rows_per_page(), columns_per_page());
        Page {
            index,
            first_row: i % self.row_bands * rows + 1,
            first_column: i / self.row_bands * columns + 1,
            rows,
            columns,
        }
    }

    /// Every page, in the order of the strip.
    #[must_use]
    pub fn pages(&self) -> Vec<Page> {
        (0..self.count()).map(|i| self.page(i)).collect()
    }

    /// The page a point of the plane (px) lies on, held to the pages there are.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    pub fn page_at(&self, x: f32, y: f32) -> usize {
        let (rows, columns) = (rows_per_page(), columns_per_page());
        let column_band = ((x.max(0.0) / (columns as f32 * COLUMN_PX)).floor() as i32).clamp(0, self.column_bands - 1);
        let row_band = ((y.max(0.0) / (rows as f32 * ROW_PX)).floor() as i32).clamp(0, self.row_bands - 1);
        usize::try_from(column_band * self.row_bands + row_band).unwrap_or(0)
    }
}

/// The chart's frame on the sheet's plane: x, y, width, height, px.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn plane_rect(chart: &ChartSpec) -> (f32, f32, f32, f32) {
    let (w, h) = chart.page_size();
    (
        (chart.column as f32 * COLUMN_PX + chart.page_dx as f32).max(0.0),
        (chart.row as f32 * ROW_PX + chart.page_dy as f32).max(0.0),
        w as f32,
        h as f32,
    )
}

/// The room a page gives its charts, as a frame: inside the margins.
#[must_use]
pub const fn content() -> Frame {
    Frame { x: MARGIN, y: MARGIN, width: PAGE_WIDTH - 2.0 * MARGIN, height: PAGE_HEIGHT - 2.0 * MARGIN }
}

/// A frame held inside the margins of a page, no smaller than the least a chart is.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn held(frame: Frame) -> Frame {
    let room = content();
    let width = frame.width.clamp(MIN_WIDTH as f32, room.width);
    let height = frame.height.clamp(MIN_HEIGHT as f32, room.height);
    Frame {
        x: frame.x.clamp(room.x, room.x + room.width - width),
        y: frame.y.clamp(room.y, room.y + room.height - height),
        width,
        height,
    }
}

/// The page a chart is on and its frame there (px from the page's top left corner, held inside the margins).
#[must_use]
pub fn frame_of(chart: &ChartSpec, layout: &Layout) -> (usize, Frame) {
    let (x, y, width, height) = plane_rect(chart);
    let page = layout.page(layout.page_at(x, y));
    let (ox, oy) = page.origin();
    (page.index, held(Frame { x: MARGIN + x - ox, y: MARGIN + y - oy, width, height }))
}

/// Gives `chart` the place `frame` (on `page`) says: the frame is held inside the margins, then saved as the offset from the anchor and
/// the size.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn place(chart: &mut ChartSpec, page: &Page, frame: Frame) {
    let frame = held(frame);
    let (ox, oy) = page.origin();
    let (x, y) = (ox + frame.x - MARGIN, oy + frame.y - MARGIN);
    chart.page_dx = (x - chart.column as f32 * COLUMN_PX).round() as i32;
    chart.page_dy = (y - chart.row as f32 * ROW_PX).round() as i32;
    chart.page_width = frame.width.round() as i32;
    chart.page_height = frame.height.round() as i32;
}

/// The charts that stand on `page`, in the order they are drawn (the last is on top): their position in `charts` and their frame.
#[must_use]
pub fn charts_on(charts: &[&ChartSpec], layout: &Layout, page: usize) -> Vec<(usize, Frame)> {
    charts
        .iter()
        .enumerate()
        .filter_map(|(i, chart)| {
            let (on, frame) = frame_of(chart, layout);
            (on == page).then_some((i, frame))
        })
        .collect()
}

#[cfg(test)]
#[path = "page_layout_test.rs"]
mod page_layout_test;
