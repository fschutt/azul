//! The size an old `.xls` claims for its sheets, checked before the reader opens the file.
//!
//! Every sheet of a workbook of the old binary format starts with a DIMENSIONS record: the first and the last row, the first and the last
//! column. The record is eight to twelve bytes, and a reader that believes it reserves one cell for each row and column it names, before it
//! reads a cell. A sheet of the format has at most 65,536 rows and 256 columns (sixteen million cells, 671 MB reserved), and a file that
//! claims four billion rows by 65,535 columns asks for eleven petabytes: the allocation fails, and a failed allocation aborts the program,
//! which no code can catch. calamine did that up to 0.38; since 0.39 it reserves 8,192 cells at most and lets the rest grow with the cells
//! it finds.
//!
//! The claim is still read here first, so a file that lies about its size gets a reason a person can read: a claim larger than the memory
//! the app gives an old workbook is a [`Refusal::SheetTooBig`]. The memory is the one [`Limits::max_legacy_sheet_bytes`] already stands for
//! (the reader holds about seventy times the file's size), so the one setting that raises the limit on the size of an old workbook raises
//! this one as well.

use crate::{
    cfb_map,
    package::{Limits, Refusal},
};

/// The bytes one cell takes in the reader: the size of its `Cell<Data>` (a test holds it to that).
const CELL_BYTES: u64 = 40;

/// What the reader holds in memory for each byte of an old workbook (measured on an 18 MiB file that took 1.3 GiB).
const MEMORY_PER_FILE_BYTE: u64 = 70;

/// The record type of DIMENSIONS.
const DIMENSIONS: u16 = 0x0200;

/// The most cells one sheet may claim under `limits`: 22,020,096 for the standard 12 MiB, more than the 16,777,216 any sheet of the format
/// has.
#[must_use]
pub(crate) fn max_cells(limits: &Limits) -> u64 {
    limits.max_legacy_sheet_bytes.saturating_mul(MEMORY_PER_FILE_BYTE) / CELL_BYTES
}

/// The rows and the columns one DIMENSIONS record claims; `None` for a record of a length the reader refuses anyway. A last row
/// before the first wraps round and is as large as a claim can be.
fn claim(data: &[u8]) -> Option<(u64, u64)> {
    let word = |at: usize| data.get(at..at + 2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])));
    let long = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (first_row, last_row, mut first_col, last_col) = match data.len() {
        10 => (word(0)?, word(2)?, word(4)?, word(6)?),
        // the record of the second generation is 14 bytes; some writers add two more
        14 | 16 => (long(0)?, long(4)?, word(8)?, word(10)?),
        _ => return None,
    };
    // a first column beyond the last or beyond 255 is read as 0
    if first_col > 0xFF || last_col < first_col {
        first_col = 0;
    }
    let ((row_from, col_from), (row_to, col_to)) = if last_row >= 1 && last_col >= 1 {
        ((first_row, first_col), (last_row - 1, last_col - 1))
    } else {
        ((first_row, first_col), (first_row, first_col))
    };
    let rows = row_to.wrapping_sub(row_from).wrapping_add(1);
    let columns = col_to.wrapping_sub(col_from).wrapping_add(1);
    Some((u64::from(rows), u64::from(columns)))
}

/// Refuses a workbook stream (the records of an old workbook) one of whose DIMENSIONS records claims more than [`max_cells`].
///
/// # Errors
/// [`Refusal::SheetTooBig`] with the claim.
pub(crate) fn check_stream(stream: &[u8], limits: &Limits) -> Result<(), Refusal> {
    let max = max_cells(limits);
    let mut at = 0usize;
    // a record is its type, its length, and that many bytes; a stream that ends inside a record ends the walk
    while let Some(head) = stream.get(at..at + 4) {
        let kind = u16::from_le_bytes([head[0], head[1]]);
        let len = usize::from(u16::from_le_bytes([head[2], head[3]]));
        let Some(data) = stream.get(at + 4..at + 4 + len) else {
            break;
        };
        if kind == DIMENSIONS {
            if let Some((rows, columns)) = claim(data) {
                if rows.saturating_mul(columns) > max {
                    return Err(Refusal::SheetTooBig { rows, columns, max });
                }
            }
        }
        at += 4 + len;
    }
    Ok(())
}

/// Refuses an old workbook (a compound file) whose sheets claim more than the reader may make room for. A file whose workbook stream
/// cannot be found is left to the reader, which refuses it with its own reason.
///
/// # Errors
/// [`Refusal::SheetTooBig`] with the claim.
pub(crate) fn check_xls(bytes: &[u8], limits: &Limits) -> Result<(), Refusal> {
    // the stream is called Workbook, and Book in the files of Excel 5
    let found = ["Workbook", "Book"].iter().find_map(|name| cfb_map::find(bytes, name).ok().flatten());
    match found {
        Some(pieces) => check_stream(&pieces.read(bytes, usize::MAX), limits),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "biff_dims_test.rs"]
mod biff_dims_test;
