//! How much memory the sheets of one workbook may take, all of them together.
//!
//! The reader of old workbooks (calamine) makes one place for every cell of the rectangle from the first used cell of a sheet to the
//! last. A file of a few kilobytes with a number in the first corner of a sheet and one in the last makes it ask for 128 GiB. So the
//! corners are looked for first, in the file itself, and each sheet takes its part of one [`Room`].

use crate::package::{Limits, Refusal};

/// The bytes the reader reserves for one cell that a sheet claims to have: the size of its `Cell<Data>`.
pub(crate) const CELL_BYTES: u64 = 40;

/// The bytes of one place in the rectangle of the values: its `Data`.
pub(crate) const VALUE_BYTES: u64 = 32;

/// The bytes of one place in the rectangle of the formulas: a `String`.
pub(crate) const FORMULA_BYTES: u64 = 24;

/// What the reader holds in memory for each byte of an old workbook (measured on an 18 MiB file that took 1.3 GiB).
pub(crate) const MEMORY_PER_FILE_BYTE: u64 = 70;

/// The rectangle around the cells that a sheet uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Extent {
    /// First row, last row, first column, last column.
    corners: Option<(u32, u32, u32, u32)>,
}

impl Extent {
    pub(crate) fn add(&mut self, row: u32, column: u32) {
        self.corners = Some(match self.corners {
            None => (row, row, column, column),
            Some((top, bottom, left, right)) => (top.min(row), bottom.max(row), left.min(column), right.max(column)),
        });
    }

    /// Rows and columns.
    pub(crate) fn size(&self) -> (u64, u64) {
        self.corners.map_or((0, 0), |(top, bottom, left, right)| (u64::from(bottom - top) + 1, u64::from(right - left) + 1))
    }

    fn places(&self) -> u64 {
        let (rows, columns) = self.size();
        rows.saturating_mul(columns)
    }
}

/// The memory that is left for the sheets still to come.
#[derive(Debug)]
pub(crate) struct Room {
    all: u64,
    left: u64,
}

impl Room {
    /// The room under `limits`: 840 MiB for the standard ones.
    pub(crate) fn new(limits: &Limits) -> Self {
        let all = limits.max_legacy_sheet_bytes.saturating_mul(MEMORY_PER_FILE_BYTE);
        Self { all, left: all }
    }

    /// The most cells one sheet may span: 22,020,096 for the standard limits, more than the 16,777,216 any sheet of an `.xls` has.
    pub(crate) fn max_cells(&self) -> u64 {
        self.all / CELL_BYTES
    }

    /// Whether one sheet of that size may be believed.
    ///
    /// # Errors
    /// [`Refusal::SheetTooBig`].
    pub(crate) fn fits(&self, rows: u64, columns: u64) -> Result<(), Refusal> {
        let max = self.max_cells();
        if rows.saturating_mul(columns) > max {
            return Err(Refusal::SheetTooBig { rows, columns, max });
        }
        Ok(())
    }

    /// Whether `bytes` are left; they are not taken.
    ///
    /// # Errors
    /// [`Refusal::TotalTooLarge`].
    pub(crate) fn has(&self, bytes: u64) -> Result<(), Refusal> {
        if bytes > self.left {
            return Err(Refusal::TotalTooLarge { max: self.all });
        }
        Ok(())
    }

    /// Takes `bytes`.
    ///
    /// # Errors
    /// [`Refusal::TotalTooLarge`] when they are not there.
    pub(crate) fn take(&mut self, bytes: u64) -> Result<(), Refusal> {
        self.has(bytes)?;
        self.left -= bytes;
        Ok(())
    }

    /// Takes the room of one sheet: the rectangle of its values, the one of its formulas, and `text` bytes of text in them.
    ///
    /// # Errors
    /// [`Refusal::SheetTooBig`] for a sheet that is too large by itself, [`Refusal::TotalTooLarge`] when the sheets before it left too
    /// little.
    pub(crate) fn take_sheet(&mut self, values: &Extent, formulas: &Extent, text: u64) -> Result<(), Refusal> {
        for extent in [values, formulas] {
            let (rows, columns) = extent.size();
            self.fits(rows, columns)?;
        }
        let places = values.places().saturating_mul(VALUE_BYTES).saturating_add(formulas.places().saturating_mul(FORMULA_BYTES));
        self.take(places.saturating_add(text))
    }
}

#[cfg(test)]
#[path = "sheet_room_test.rs"]
mod sheet_room_test;
