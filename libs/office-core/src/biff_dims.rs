//! What an old `.xls` makes its reader take of the memory, counted before the reader starts.
//!
//! The reader (calamine) takes memory in three ways that a file of a few kilobytes can drive as high as it likes, and a failed allocation
//! ends the program, which no code can catch:
//!
//! - It believes the DIMENSIONS record of a sheet and reserves one cell for each row and column it names. A file that claims four billion
//!   rows by 65,535 columns asks for eleven petabytes.
//! - It makes one place for every cell of the rectangle from the first used cell to the last. A number in row 1 and one in row 65,536,
//!   column 65,536, ask for 128 GiB.
//! - It copies a shared text into every cell that names it. A text of 64 KiB named by a million cells is 64 GiB.
//!
//! So the records are walked here first, the way the reader walks them: the start of the workbook names the place where each sheet begins,
//! and each sheet is read from there. All sheets together have to fit into one [`Room`]. A file that cannot be followed to its end is
//! refused, because nobody knows then what the reader would find in it.
//!
//! What was walked is what the reader gets: [`checked_xls`] hands on a compound file made here that holds the one stream that was checked.
//! The reader finds a stream by other rules than we do (it takes the first entry of that name, of any kind), and a file made for it could
//! show it another workbook than the one we looked at.

use crate::{
    cfb_map,
    package::{Limits, Refusal},
    sheet_room::{Extent, Room},
};

// the types of the records the walk looks at
const EOF: u16 = 0x000A;
const FORMULA: u16 = 0x0006;
const CONTINUE: u16 = 0x003C;
const BOUND_SHEET: u16 = 0x0085;
const MUL_RK: u16 = 0x00BD;
const RICH_STRING: u16 = 0x00D6;
const SST: u16 = 0x00FC;
const LABEL_SST: u16 = 0x00FD;
const DIMENSIONS: u16 = 0x0200;
const NUMBER: u16 = 0x0203;
const LABEL: u16 = 0x0204;
const BOOL_ERR: u16 = 0x0205;
const STRING: u16 = 0x0207;
const RK: u16 = 0x027E;
const BOF: u16 = 0x0809;

/// The most CONTINUE records behind one record. The shared texts of a 12 MiB workbook are cut into 1,500 of them; the reader takes each
/// one off the front of a list, which with millions of empty ones takes hours.
const MAX_PIECES: usize = 16_384;

fn damaged(why: &str) -> Refusal {
    Refusal::Unreadable(why.to_string())
}

fn cut_off() -> Refusal {
    damaged("a record of the workbook is cut off")
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])))
}

fn long(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A record with the CONTINUE records that follow it.
struct Record<'a> {
    kind: u16,
    data: &'a [u8],
    more: Vec<&'a [u8]>,
}

impl Record<'_> {
    /// The row and the column a record of a cell begins with.
    fn place(&self) -> Result<(u32, u32), Refusal> {
        word(self.data, 0).zip(word(self.data, 2)).ok_or_else(cut_off)
    }
}

/// The records of a stream, one after the other.
struct Records<'a> {
    rest: &'a [u8],
}

impl<'a> Records<'a> {
    /// The type of the next record and its data.
    fn one(&mut self) -> Result<(u16, &'a [u8]), Refusal> {
        let kind = word(self.rest, 0).ok_or_else(cut_off)? as u16;
        let len = word(self.rest, 2).ok_or_else(cut_off)? as usize;
        let data = self.rest.get(4..4 + len).ok_or_else(cut_off)?;
        self.rest = &self.rest[4 + len..];
        Ok((kind, data))
    }

    /// The next record; `None` at the end of the stream.
    fn next(&mut self) -> Result<Option<Record<'a>>, Refusal> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        let (kind, data) = self.one()?;
        let mut more = Vec::new();
        while self.rest.len() > 4 && word(self.rest, 0) == Some(u32::from(CONTINUE)) {
            if more.len() == MAX_PIECES {
                return Err(damaged("a record of the workbook is cut into too many pieces"));
            }
            more.push(self.one()?.1);
        }
        Ok(Some(Record { kind, data, more }))
    }
}

/// The shared texts, read for their lengths alone.
struct Texts<'a, 'b> {
    now: &'a [u8],
    more: std::slice::Iter<'b, &'a [u8]>,
}

impl<'a> Texts<'a, '_> {
    fn next_piece(&mut self) -> bool {
        match self.more.next() {
            Some(piece) => {
                self.now = *piece;
                true
            }
            None => false,
        }
    }

    fn bytes(&mut self, count: usize) -> Result<&'a [u8], Refusal> {
        let (taken, rest) = self.now.split_at_checked(count).ok_or_else(cut_off)?;
        self.now = rest;
        Ok(taken)
    }

    fn skip(&mut self, mut count: u64) -> Result<(), Refusal> {
        while count > 0 {
            if self.now.is_empty() && !self.next_piece() {
                return Err(cut_off());
            }
            let step = usize::try_from(count).unwrap_or(usize::MAX).min(self.now.len());
            self.now = &self.now[step..];
            count -= step as u64;
        }
        Ok(())
    }

    /// The most bytes the next text can have in memory: two for a letter stored in one byte, three for one stored in two.
    fn one(&mut self) -> Result<u32, Refusal> {
        if self.now.is_empty() {
            return Ok(0);
        }
        let head = self.bytes(3)?;
        let (mut letters, flags) = (usize::from(u16::from_le_bytes([head[0], head[1]])), head[2]);
        let runs = if flags & 0x8 != 0 { word(self.bytes(2)?, 0).ok_or_else(cut_off)? } else { 0 };
        let extra = if flags & 0x4 != 0 { long(self.bytes(4)?, 0).ok_or_else(cut_off)? } else { 0 };
        let mut wide = flags & 0x1 != 0;
        let mut size = 0usize;
        while letters > 0 {
            let here = if wide { self.now.len() / 2 } else { self.now.len() }.min(letters);
            self.now = &self.now[if wide { 2 * here } else { here }..];
            size += here * if wide { 3 } else { 2 };
            letters -= here;
            // a text goes on in the next piece, which says again how wide its letters are
            if letters > 0 {
                if !self.next_piece() {
                    return Err(cut_off());
                }
                wide = self.bytes(1)?[0] & 0x1 != 0;
            }
        }
        self.skip(u64::from(runs) * 4)?;
        self.skip(u64::from(extra))?;
        Ok(u32::try_from(size).unwrap_or(u32::MAX))
    }
}

/// How large each shared text is in memory, at most.
fn text_sizes(record: &Record<'_>) -> Result<Vec<u32>, Refusal> {
    // two counts come before the first text; the reader does not look at them
    let now = record.data.get(8..).ok_or_else(cut_off)?;
    let mut texts = Texts { now, more: record.more.iter() };
    let mut sizes = Vec::new();
    while !texts.now.is_empty() || texts.next_piece() {
        sizes.push(texts.one()?);
    }
    Ok(sizes)
}

/// The rows and the columns one DIMENSIONS record claims, counted the way the reader counts them (a last row before the first wraps
/// round, as it does there, and is as large as a claim can be); `None` for a record of a length the reader refuses anyway.
fn claim(data: &[u8]) -> Option<(u64, u64)> {
    let (word, long) = (|at: usize| word(data, at), |at: usize| long(data, at));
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

/// Walks the sheet that begins at `rest` and takes its room. Returns how many bytes of the stream it has.
fn check_sheet(rest: &[u8], texts: &[u32], room: &mut Room) -> Result<usize, Refusal> {
    let mut records = Records { rest };
    let (mut values, mut formulas, mut text) = (Extent::default(), Extent::default(), 0u64);
    // the cell of the last formula: a formula that gives a text has it in a record of its own behind it
    let mut last = (0, 0);
    // a chart in the sheet is a stream of records inside of it, with cells that are not the sheet's
    let (mut begun, mut inside) = (false, 0usize);
    while let Some(record) = records.next()? {
        match record.kind {
            BOF if begun => inside += 1,
            BOF => begun = true,
            EOF if inside > 0 => inside -= 1,
            EOF => break,
            _ if inside > 0 => {}
            DIMENSIONS => {
                if let Some((rows, columns)) = claim(record.data) {
                    room.fits(rows, columns)?;
                }
            }
            NUMBER | LABEL | RICH_STRING | BOOL_ERR | RK => {
                let (row, column) = record.place()?;
                values.add(row, column);
            }
            LABEL_SST => {
                let (row, column) = record.place()?;
                let which = long(record.data, 6).ok_or_else(cut_off)? as usize;
                // the reader leaves out a cell that names a text that is not there
                if let Some(size) = texts.get(which) {
                    values.add(row, column);
                    text += u64::from(*size);
                }
            }
            MUL_RK => {
                let (row, first) = record.place()?;
                // row, first column, six bytes for each number, last column
                let count = u32::try_from(record.data.len().saturating_sub(6) / 6).unwrap_or(u32::MAX);
                if count > 0 {
                    values.add(row, first);
                    values.add(row, first.saturating_add(count - 1));
                }
            }
            FORMULA => {
                last = record.place()?;
                values.add(last.0, last.1);
                formulas.add(last.0, last.1);
            }
            STRING => values.add(last.0, last.1),
            _ => {}
        }
    }
    room.take_sheet(&values, &formulas, text)?;
    Ok(rest.len() - records.rest.len())
}

/// Refuses a workbook stream (the records of an old workbook) whose sheets do not fit into the memory `limits` gives them.
///
/// # Errors
/// [`Refusal::SheetTooBig`] or [`Refusal::TotalTooLarge`] for that; [`Refusal::Unreadable`] for a stream that cannot be followed.
pub(crate) fn check_stream(stream: &[u8], limits: &Limits) -> Result<(), Refusal> {
    let mut records = Records { rest: stream };
    let mut sheets: Vec<usize> = Vec::new();
    let mut texts: Vec<u32> = Vec::new();
    while let Some(record) = records.next()? {
        match record.kind {
            BOUND_SHEET => sheets.push(long(record.data, 0).ok_or_else(cut_off)? as usize),
            SST => texts = text_sizes(&record)?,
            EOF => break,
            _ => {}
        }
    }
    let mut room = Room::new(limits);
    let mut walked = 0usize;
    for at in sheets {
        let rest = stream.get(at..).ok_or_else(|| damaged("a sheet begins behind the end of the file"))?;
        walked += check_sheet(rest, &texts, &mut room)?;
        // sheets follow one another; a thousand names for the same bytes would be read a thousand times
        if walked > stream.len() {
            return Err(damaged("its sheets lie over each other"));
        }
    }
    Ok(())
}

/// The workbook of an old `.xls`, checked ([`check_stream`]) and alone in a compound file of its own: what the reader is given.
///
/// # Errors
/// What [`check_stream`] refuses, and [`Refusal::Unreadable`] for a file without a workbook that can be found.
pub(crate) fn checked_xls(bytes: &[u8], limits: &Limits) -> Result<Vec<u8>, Refusal> {
    // some writers cut the last sector short; the sectors of the format are whole
    let mut whole = bytes.to_vec();
    whole.resize(whole.len().next_multiple_of(4096), 0);
    // the stream is called Workbook, and Book in the files of Excel 5
    let found = ["Workbook", "Book"].iter().find_map(|name| cfb_map::find(&whole, name).ok().flatten());
    let stream = found.ok_or_else(|| damaged("the workbook in it cannot be found"))?.read(&whole, usize::MAX);
    check_stream(&stream, limits)?;
    cfb_map::holding("Workbook", stream).ok_or_else(|| damaged("the workbook in it is too large"))
}

#[cfg(test)]
#[path = "biff_dims_test.rs"]
mod biff_dims_test;
