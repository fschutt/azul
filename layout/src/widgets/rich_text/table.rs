//! A table's geometry and the edits behind its handles: the width of each column, the least height of each row, a border
//! dragged to a new place, a row or a column added.
//!
//! Widths and heights are px, whole numbers, kept in the table itself ([`RichTable::column_widths`],
//! [`RichTable::row_heights`]). A table with no widths is laid out from its text; the first border dragged gives every
//! column the width it has on screen, so a column border moves the two columns beside it and nothing else. The numbers
//! the functions here take as "now" come from the layout (the editor measures the cells) or from the table itself.
//!
//! Every function is plain data: the editor records the document in its history before it calls one, and the tests run
//! without a window.

use alloc::vec::Vec;

use azul_css::{AzString, StringVec, U32Vec};

use super::doc::{RichBlockKind, RichTable, RichTableRow, RichTextDoc};

/// The narrowest a column is dragged to, in px.
pub const MIN_COLUMN_PX: u32 = 40;

/// The lowest a row is dragged to, in px.
pub const MIN_ROW_PX: u32 = 24;

/// The widest a column and the highest a row can be made, in px: a drag cannot ask for more.
pub const MAX_EXTENT_PX: u32 = 4000;

/// How far a drag of `delta` px (a float: a pointer's place) moves a border, in whole px. A value that is not a number
/// moves nothing.
#[must_use]
pub fn whole_px(delta: f32) -> i32 {
    if delta.is_finite() {
        // the clamp keeps the cast inside i32
        delta.round().clamp(-(MAX_EXTENT_PX as f32), MAX_EXTENT_PX as f32) as i32
    } else {
        0
    }
}

/// The widths of the columns after the border between column `border` and column `border + 1` moves by `dx` px (to the
/// right when positive): the two columns share the change, so the sum of all the widths stays, and neither goes under
/// [`MIN_COLUMN_PX`]. `current` holds the width of every column now. `None` when the border does not exist, the two columns
/// have no room to move, or the move is nothing.
#[must_use]
pub fn resized_columns(current: &[u32], border: usize, dx: i32) -> Option<Vec<u32>> {
    let left = u64::from(*current.get(border)?);
    let right = u64::from(*current.get(border.checked_add(1)?)?);
    let sum = left + right;
    let min = u64::from(MIN_COLUMN_PX);
    if sum < 2 * min {
        return None;
    }
    let wanted = i64::try_from(left).ok()?.saturating_add(i64::from(dx));
    let new_left = u64::try_from(wanted.clamp(i64::try_from(min).ok()?, i64::try_from(sum - min).ok()?)).ok()?;
    if new_left == left {
        return None;
    }
    let mut widths = current.to_vec();
    widths[border] = u32::try_from(new_left).ok()?;
    widths[border + 1] = u32::try_from(sum - new_left).ok()?;
    Some(widths)
}

/// The height of a row `current` px high after its bottom border moves by `dy` px (down when positive), between
/// [`MIN_ROW_PX`] and [`MAX_EXTENT_PX`]. `None` when it stays as it is.
#[must_use]
pub fn resized_row(current: u32, dy: i32) -> Option<u32> {
    let wanted = i64::from(current).saturating_add(i64::from(dy));
    let height = u32::try_from(wanted.clamp(i64::from(MIN_ROW_PX), i64::from(MAX_EXTENT_PX))).ok()?;
    (height != current).then_some(height)
}

impl RichTable {
    /// The width of every column in px, when the table has one for each column (`None`: the layout sizes the columns).
    #[must_use]
    pub fn column_widths_px(&self) -> Option<&[u32]> {
        let widths: &[u32] = self.column_widths.as_ref();
        (!widths.is_empty() && widths.len() == self.columns()).then_some(widths)
    }

    /// The least height of row `row` in px (`None`: as high as its text).
    #[must_use]
    pub fn row_height_px(&self, row: usize) -> Option<u32> {
        let heights: &[u32] = self.row_heights.as_ref();
        heights.get(row).copied().filter(|height| *height > 0)
    }

    /// This table with these column widths in px (one for each column, else none are kept).
    #[must_use]
    pub fn with_column_widths(mut self, widths: &[u32]) -> Self {
        self.column_widths = if widths.len() == self.columns() {
            U32Vec::from_vec(widths.to_vec())
        } else {
            U32Vec::from_vec(Vec::new())
        };
        self
    }

    /// This table with these least row heights in px (0: as high as the text).
    #[must_use]
    pub fn with_row_heights(mut self, heights: &[u32]) -> Self {
        self.row_heights = U32Vec::from_vec(heights.to_vec());
        self
    }
}

impl RichTextDoc {
    /// Moves the border after column `border` of table block `index` by `dx` px (to the right when positive).
    /// `current` is the width of every column now, as shown. The columns on both sides of the border share the change.
    /// Returns whether anything changed.
    pub fn resize_table_column(&mut self, index: usize, border: usize, dx: i32, current: &[u32]) -> bool {
        let Some(table) = self.table_mut(index) else {
            return false;
        };
        if current.len() != table.columns() {
            return false;
        }
        let Some(widths) = resized_columns(current, border, dx) else {
            return false;
        };
        table.column_widths = U32Vec::from_vec(widths);
        true
    }

    /// Moves the bottom border of row `row` of table block `index` by `dy` px (down when positive); `current` is the
    /// height of the row now, as shown. Returns whether anything changed.
    pub fn resize_table_row(&mut self, index: usize, row: usize, dy: i32, current: u32) -> bool {
        let Some(table) = self.table_mut(index) else {
            return false;
        };
        let rows = table.rows.as_ref().len();
        if row >= rows {
            return false;
        }
        let Some(height) = resized_row(current, dy) else {
            return false;
        };
        let mut heights: Vec<u32> = table.row_heights.as_ref().to_vec();
        heights.resize(rows, 0);
        heights[row] = height;
        table.row_heights = U32Vec::from_vec(heights);
        true
    }

    /// An empty row after row `after` of table block `index`, as wide as the table. Returns whether the table took it.
    pub fn insert_table_row(&mut self, index: usize, after: usize) -> bool {
        let Some(table) = self.table_mut(index) else {
            return false;
        };
        let mut rows: Vec<RichTableRow> = table.rows.as_ref().to_vec();
        if after >= rows.len() && !rows.is_empty() {
            return false;
        }
        let at = if rows.is_empty() { 0 } else { after + 1 };
        rows.insert(at, RichTableRow::create_empty(table.columns().max(1)));
        table.rows = rows.into();
        let mut heights: Vec<u32> = table.row_heights.as_ref().to_vec();
        if !heights.is_empty() {
            heights.resize(at.max(heights.len()), 0);
            heights.insert(at, 0);
            table.row_heights = U32Vec::from_vec(heights);
        }
        true
    }

    /// An empty column after column `after` of table block `index` (a row that is shorter gets it at its end). The new
    /// column is as wide as the one before it, when the table has widths. Returns whether the table took it.
    pub fn insert_table_column(&mut self, index: usize, after: usize) -> bool {
        let Some(table) = self.table_mut(index) else {
            return false;
        };
        let columns = table.columns();
        if columns == 0 || after >= columns {
            return false;
        }
        let widths = table.column_widths_px().map(<[u32]>::to_vec);
        let mut rows: Vec<RichTableRow> = table.rows.as_ref().to_vec();
        for row in &mut rows {
            let mut cells: Vec<AzString> = row.cells.as_ref().to_vec();
            cells.resize(columns, AzString::from_const_str(""));
            cells.insert(after + 1, AzString::from_const_str(""));
            row.cells = StringVec::from_vec(cells);
        }
        table.rows = rows.into();
        table.column_widths = match widths {
            Some(mut widths) => {
                let copy = widths[after];
                widths.insert(after + 1, copy);
                U32Vec::from_vec(widths)
            }
            None => U32Vec::from_vec(Vec::new()),
        };
        true
    }

    /// The table of block `index`, mutable.
    fn table_mut(&mut self, index: usize) -> Option<&mut RichTable> {
        match &mut self.block_mut(index)?.kind {
            RichBlockKind::Table(table) => Some(table),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "table_test.rs"]
mod table_test;
