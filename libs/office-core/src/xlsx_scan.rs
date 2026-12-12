//! The pre-analysis of a workbook: one cheap pass over its sheets before any engine reads them.
//!
//! The pass counts what decides how a workbook should be opened: the cells and the formulas of each sheet, how many formulas carry
//! the value Excel saved with them, which formulas call functions that change on their own (`NOW`, `RAND`, `INDIRECT` ...), which
//! read a whole column or a whole row, which are array formulas, and whether the workbook links to other files. It reads each sheet
//! once, in chunks, and keeps nothing of the text: a sheet of 200 MiB costs about one second and 300 KiB of memory.
//!
//! What the apps do with it: a workbook that is [`Scan::is_heavy`] is shown first from its saved values and calculated in the
//! background; a workbook over the cell or formula limit is refused with a sentence before any engine allocates for it.

use std::{
    collections::HashMap,
    io::{Cursor, Read},
};

use zip::ZipArchive;

use crate::{
    package::Refusal,
    xlsx_book::{book_info, part_text, BookInfo},
    xlsx_peek::parse_a1,
    xml_lite::{attr, attr_u32},
};

/// The most bytes of one sheet the pass reads; a sheet that is longer is counted up to here and marked [`SheetScan::cut`].
pub const SHEET_SCAN_BYTES: u64 = 192 << 20;

/// The longest formula the pass looks into; a longer one is counted and not analysed.
const FORMULA_BYTES: usize = 16 << 10;

/// The most bytes of one unfinished tag the pass waits for.
const MAX_OPEN_TAG: usize = 1 << 20;

/// What a whole column or row counts as in [`SheetScan::range_cells`]: the rows a sheet of data has, about.
pub const WHOLE_LINE_CELLS: u64 = 100_000;

/// The cells all ranges of a workbook may span before it is heavy: an engine reads about twenty million cells a second.
const HEAVY_RANGE_CELLS: u64 = 20_000_000;

/// The cells IronCalc 0.9.1 reads for a lookup (`VLOOKUP`, `HLOOKUP`, `MATCH`, `LOOKUP`) over a whole column: every row of the sheet, used or
/// not. It builds the list of the column's values for each call, and every empty cell puts one record into the evaluation as well.
pub const LOOKUP_WHOLE_COLUMN_READS: u64 = 1_048_576;

/// The same for a whole row: every column of the sheet.
pub const LOOKUP_WHOLE_ROW_READS: u64 = 16_384;

/// The most shared-formula groups whose cost the pass remembers; the formulas of a group after the first inherit it.
const MAX_SHARED_GROUPS: usize = 1_000_000;

/// The lookups the engine does not clip to the used cells of a sheet (the other functions that take a range, `SUMIF` and `XLOOKUP` among
/// them, do).
static UNCLIPPED_LOOKUPS: [&str; 4] = ["VLOOKUP", "HLOOKUP", "MATCH", "LOOKUP"];

/// The functions that give another value whenever the workbook is calculated.
static VOLATILE: [&str; 9] = ["NOW", "TODAY", "RAND", "RANDBETWEEN", "RANDARRAY", "OFFSET", "INDIRECT", "INFO", "CELL"];

/// The ceilings of what an engine is asked to hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    /// The most cells (all sheets).
    pub max_cells: u64,
    /// The most formulas (all sheets).
    pub max_formulas: u64,
    /// The most cells the formulas' lookups and ranges may read when the workbook is calculated ([`Scan::calc_reads`]): the work a person
    /// waits for. The engine reads about seven million cells of a whole-column lookup a second, and the apps give a calculation ten
    /// minutes. A workbook over this is refused with [`Refusal::TooMuchWork`] before the engine starts; below it the apps calculate in the
    /// background and Cancel stops the wait.
    pub max_calc_reads: u64,
}

/// The limits of a desktop: IronCalc needs about 150 bytes for a cell, so six million cells are about a gigabyte.
pub static DESKTOP_LIMITS: ScanLimits = ScanLimits { max_cells: 6_000_000, max_formulas: 1_500_000, max_calc_reads: 4_000_000_000 };

/// The limits of a phone.
pub static PHONE_LIMITS: ScanLimits = ScanLimits { max_cells: 1_500_000, max_formulas: 400_000, max_calc_reads: 2_000_000_000 };

/// What the pass found in one sheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetScan {
    pub name: String,
    pub part: String,
    pub hidden: bool,
    /// The bytes of the sheet's XML that were read.
    pub xml_bytes: u64,
    /// `<c>` elements, empty styled cells included.
    pub cells: u64,
    pub formulas: u64,
    /// Formulas that carry the value Excel saved with them.
    pub cached: u64,
    pub array_formulas: u64,
    pub shared_formulas: u64,
    /// Formulas that call a function of [`VOLATILE`].
    pub volatile: u64,
    /// Formulas that read a whole column (`A:B`) or a whole row (`3:5`).
    pub whole_line_refs: u64,
    /// The cells the ranges of all formulas span, added up (`SUM(A1:A100)` is 100; a whole column counts as [`WHOLE_LINE_CELLS`]). The
    /// work of a calculation grows with it.
    pub range_cells: u64,
    /// The cells the engine reads for the lookups of the sheet's formulas over whole columns and rows ([`LOOKUP_WHOLE_COLUMN_READS`] for
    /// a column), the formulas of a shared group included. The ranges of those lookups are in `range_cells` as well, at their small count.
    pub lookup_reads: u64,
    /// The last row number the sheet names.
    pub last_row: u32,
    /// The pass stopped at its byte cap or when asked to: the counts are lower bounds.
    pub cut: bool,
}

/// What the pass found in the workbook.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub sheets: Vec<SheetScan>,
    /// The sheet shown first.
    pub first_shown: usize,
    /// Dates count from 1904.
    pub date1904: bool,
    /// Parts of links to other workbooks.
    pub external_links: u32,
    /// The workbook has a calculation chain (Excel calculated it once).
    pub has_calc_chain: bool,
    /// `<si>` entries of the shared strings.
    pub shared_strings: u64,
}

impl Scan {
    /// Cells of all sheets.
    #[must_use]
    pub fn cells(&self) -> u64 {
        self.sheets.iter().map(|s| s.cells).sum()
    }

    /// Formulas of all sheets.
    #[must_use]
    pub fn formulas(&self) -> u64 {
        self.sheets.iter().map(|s| s.formulas).sum()
    }

    /// Formulas that carry no saved value: an engine has to calculate them before the sheet is whole.
    #[must_use]
    pub fn uncached(&self) -> u64 {
        self.sheets.iter().map(|s| s.formulas.saturating_sub(s.cached)).sum()
    }

    /// Formulas with a whole-column or whole-row reference.
    #[must_use]
    pub fn whole_line_refs(&self) -> u64 {
        self.sheets.iter().map(|s| s.whole_line_refs).sum()
    }

    /// Formulas that change on their own.
    #[must_use]
    pub fn volatile(&self) -> u64 {
        self.sheets.iter().map(|s| s.volatile).sum()
    }

    /// The cells all ranges of all formulas span.
    #[must_use]
    pub fn range_cells(&self) -> u64 {
        self.sheets.iter().map(|s| s.range_cells).fold(0u64, u64::saturating_add)
    }

    /// The cells the engine reads for the whole-column and whole-row lookups of all sheets.
    #[must_use]
    pub fn lookup_reads(&self) -> u64 {
        self.sheets.iter().map(|s| s.lookup_reads).fold(0u64, u64::saturating_add)
    }

    /// The cells a calculation of the workbook reads, about: the ranges of all formulas and the whole-column lookups as the engine reads
    /// them. The time it takes grows with it.
    #[must_use]
    pub fn calc_reads(&self) -> u64 {
        self.range_cells().saturating_add(self.lookup_reads())
    }

    /// Whether the workbook may take long to calculate or to load: the apps show it first from its saved values, calculate it in
    /// the background and say so in the status bar.
    #[must_use]
    pub fn is_heavy(&self) -> bool {
        let formulas = self.formulas();
        self.cells() > 150_000
            || formulas > 5_000
            || (self.whole_line_refs() > 0 && formulas > 100)
            || self.range_cells() > HEAVY_RANGE_CELLS
            || self.sheets.iter().any(|s| s.cut)
    }

    /// Whether the saved values are the whole picture: every formula has one and none changes on its own.
    #[must_use]
    pub fn saved_values_are_whole(&self) -> bool {
        self.uncached() == 0 && self.volatile() == 0
    }

    /// The sentence-to-be of a workbook over the limits.
    ///
    /// # Errors
    /// [`Refusal::TooManyCells`], [`Refusal::TooManyFormulas`] or [`Refusal::TooMuchWork`].
    pub fn within(&self, limits: &ScanLimits) -> Result<(), Refusal> {
        let (cells, formulas) = (self.cells(), self.formulas());
        if cells > limits.max_cells {
            return Err(Refusal::TooManyCells { count: cells, max: limits.max_cells });
        }
        if formulas > limits.max_formulas {
            return Err(Refusal::TooManyFormulas { count: formulas, max: limits.max_formulas });
        }
        let reads = self.calc_reads();
        if reads > limits.max_calc_reads {
            return Err(Refusal::TooMuchWork { reads, max: limits.max_calc_reads });
        }
        Ok(())
    }
}

/// Counts the sheet XML read from `reader`, `cap` bytes at most, asking `stop` between chunks.
pub fn scan_sheet<R: Read>(mut reader: R, cap: u64, stop: &mut dyn FnMut() -> bool) -> SheetScan {
    let mut out = SheetScan::default();
    let mut carry: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 256 << 10];
    let mut cell = CellState::default();
    // what each shared-formula group reads in a lookup: the cells that share a formula do not repeat its text
    let mut groups: HashMap<u32, u64> = HashMap::new();
    loop {
        if stop() || out.xml_bytes >= cap {
            out.cut = true;
            break;
        }
        let wanted = usize::try_from(cap - out.xml_bytes).map_or(chunk.len(), |n| n.min(chunk.len()));
        let n = match reader.read(&mut chunk[..wanted]) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        out.xml_bytes += n as u64;
        carry.extend_from_slice(&chunk[..n]);
        let used = feed(&carry, false, &mut out, &mut cell, &mut groups);
        carry.drain(..used);
        // a tag that stays open for a megabyte is no tag of a sheet: it is let go, so a hostile text cannot make the pass hold all of it
        if carry.len() > MAX_OPEN_TAG {
            carry.clear();
        }
    }
    if !out.cut {
        // what is left at the end of the text is complete or never will be
        feed(&carry, true, &mut out, &mut cell, &mut groups);
    }
    out
}

#[derive(Default)]
struct CellState {
    in_cell: bool,
    has_formula: bool,
    has_value: bool,
}

/// Counts the tags in `buf`; returns how many bytes it is done with. A tag (and the text of a formula) that is not all there waits for
/// the next chunk unless `last`.
fn feed(buf: &[u8], last: bool, out: &mut SheetScan, cell: &mut CellState, groups: &mut HashMap<u32, u64>) -> usize {
    let mut at = 0;
    loop {
        let Some(open) = buf[at..].iter().position(|&b| b == b'<').map(|p| at + p) else {
            return buf.len();
        };
        let Some(close) = buf[open..].iter().position(|&b| b == b'>').map(|p| open + p) else {
            return if last { buf.len() } else { open };
        };
        let tag = &buf[open..=close];
        // the tag without its angle brackets: `c r="A1"`, `/c`, `f t="shared"/`
        let body = &tag[1..tag.len() - 1];
        let closing = body.first() == Some(&b'/');
        let name_start = usize::from(closing);
        let name_len = body[name_start..].iter().position(|b| b.is_ascii_whitespace() || *b == b'/').unwrap_or(body.len() - name_start);
        let name = &body[..name_start + name_len];
        let empty = body.last() == Some(&b'/');
        let mut next = close + 1;
        match name {
            b"c" => {
                out.cells += 1;
                *cell = CellState { in_cell: !empty, has_formula: false, has_value: false };
            }
            b"/c" => {
                if cell.in_cell && cell.has_formula && cell.has_value {
                    out.cached += 1;
                }
                *cell = CellState::default();
            }
            b"v" if !empty => cell.has_value = true,
            b"row" => {
                let text = String::from_utf8_lossy(tag);
                if let Some(r) = attr_u32(&text, "r") {
                    out.last_row = out.last_row.max(r);
                }
            }
            b"f" => {
                // the formula's text is up to the next `</f>`; when that is not here yet, the whole tag waits for the next chunk
                let text_end = if empty { None } else { find(&buf[next..], b"</f>") };
                if !empty && text_end.is_none() && !last && buf.len() - next <= FORMULA_BYTES {
                    return open;
                }
                out.formulas += 1;
                cell.has_formula = true;
                let text = String::from_utf8_lossy(tag);
                let shared = attr(&text, "t") == Some("shared");
                match attr(&text, "t") {
                    Some("array") => out.array_formulas += 1,
                    Some("shared") => out.shared_formulas += 1,
                    _ => {}
                }
                let group = if shared { attr_u32(&text, "si") } else { None };
                if let Some(end) = text_end {
                    if end <= FORMULA_BYTES {
                        let reads = analyse(&buf[next..next + end], out);
                        out.lookup_reads = out.lookup_reads.saturating_add(reads);
                        // the text of a shared formula is written once: the cells of its group read the same
                        if let Some(si) = group {
                            if groups.len() < MAX_SHARED_GROUPS || groups.contains_key(&si) {
                                groups.insert(si, reads);
                            }
                        }
                    }
                    next += end + 4;
                } else if let Some(si) = group {
                    out.lookup_reads = out.lookup_reads.saturating_add(groups.get(&si).copied().unwrap_or(0));
                }
            }
            _ => {}
        }
        at = next;
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// What the text of one formula says about it: it is counted into `out`, and the cells its lookups read are returned.
fn analyse(formula: &[u8], out: &mut SheetScan) -> u64 {
    let text = crate::xml_lite::unescape(&String::from_utf8_lossy(formula)).into_owned();
    let code = without_strings(&text);
    if calls_volatile(&code) {
        out.volatile += 1;
    }
    if reads_whole_line(&code) {
        out.whole_line_refs += 1;
    }
    out.range_cells = out.range_cells.saturating_add(range_cells(&code));
    lookup_reads(&code)
}

/// The formula with the text between double quotes taken out, so a word in a string is no function and a `:` in a string is no range.
fn without_strings(formula: &str) -> String {
    let mut out = String::with_capacity(formula.len());
    let mut quoted = false;
    for c in formula.chars() {
        if c == '"' {
            quoted = !quoted;
            out.push(' ');
        } else if !quoted {
            out.push(c);
        }
    }
    out
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '.'
}

/// Whether the formula calls one of the functions of [`VOLATILE`].
fn calls_volatile(code: &str) -> bool {
    let upper = code.to_ascii_uppercase();
    VOLATILE.iter().any(|name| {
        let mut from = 0;
        while let Some(i) = upper[from..].find(name) {
            let start = from + i;
            let end = start + name.len();
            let before_ok = upper[..start].chars().next_back().is_none_or(|c| !is_name_char(c));
            let after_ok = upper[end..].trim_start().starts_with('(');
            if before_ok && after_ok {
                return true;
            }
            from = end;
        }
        false
    })
}

/// The two tokens either side of every `:` of a formula: `A1` and `B2` in `SUM(A1:B2)`, `$D` and `$E` in `$D:$E`.
fn colon_pairs(code: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = code.chars().collect();
    let token = |from: usize, to: usize| -> String { chars[from..to].iter().collect() };
    let mut pairs = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if c != ':' {
            continue;
        }
        let mut left = i;
        while left > 0 && (chars[left - 1].is_ascii_alphanumeric() || chars[left - 1] == '$') {
            left -= 1;
        }
        let mut right = i + 1;
        while right < chars.len() && (chars[right].is_ascii_alphanumeric() || chars[right] == '$') {
            right += 1;
        }
        // a sheet name before `!` is no part of the token: the walk above stops at `!`
        pairs.push((token(left, i), token(i + 1, right)));
    }
    pairs
}

/// Whether the two sides of a `:` are column letters (`$D:$E`) or row numbers (`3:5`).
fn is_whole_line(left: &str, right: &str) -> bool {
    let (left, right) = (left.replace('$', ""), right.replace('$', ""));
    let letters = |s: &str| !s.is_empty() && s.len() <= 3 && s.chars().all(|c| c.is_ascii_alphabetic());
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    (letters(&left) && letters(&right)) || (digits(&left) && digits(&right))
}

/// Whether the formula reads a whole column (`$A:$C`, `Sheet1!B:B`) or a whole row (`3:5`): a `:` between two column letters or two
/// row numbers with no digit or letter of the other kind beside them.
fn reads_whole_line(code: &str) -> bool {
    colon_pairs(code).iter().any(|(left, right)| is_whole_line(left, right))
}

/// The cells the ranges of the formula span: `A1:B2` is four, a whole column or row counts as [`WHOLE_LINE_CELLS`].
fn range_cells(code: &str) -> u64 {
    colon_pairs(code)
        .iter()
        .map(|(left, right)| match (parse_a1(left), parse_a1(right)) {
            (Some((c1, r1)), Some((c2, r2))) => (u64::from(c1.abs_diff(c2)) + 1) * (u64::from(r1.abs_diff(r2)) + 1),
            _ if is_whole_line(left, right) => WHOLE_LINE_CELLS,
            _ => 0,
        })
        .fold(0u64, u64::saturating_add)
}

/// The start of the next call of one of [`UNCLIPPED_LOOKUPS`] at or after `from` in `upper` (the formula in capitals, strings taken
/// out), and the position of its opening parenthesis. A longer name (`VLOOKUPS`, `MYMATCH`) is another function.
fn next_lookup(upper: &str, from: usize) -> Option<(usize, usize)> {
    UNCLIPPED_LOOKUPS
        .iter()
        .filter_map(|name| {
            let mut at = from;
            while let Some(i) = upper.get(at..)?.find(name) {
                let start = at + i;
                let end = start + name.len();
                let before_ok = upper[..start].chars().next_back().is_none_or(|c| !is_name_char(c));
                let rest = upper[end..].trim_start();
                if before_ok && rest.starts_with('(') {
                    return Some((start, upper.len() - rest.len()));
                }
                at = end;
            }
            None
        })
        .min()
}

/// The position after the parenthesis that closes the one at `open` (the end of the text when it is never closed).
fn call_end(code: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (i, c) in code[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return open + i + 1;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// The cells the engine reads for the lookups of the formula over whole columns and rows ([`LOOKUP_WHOLE_COLUMN_READS`] for a column,
/// [`LOOKUP_WHOLE_ROW_READS`] for a row): the whole-line ranges inside the parentheses of a call of an unclipped lookup. A call inside
/// another call is part of it and is not counted again. `code` is the formula with the text of its strings taken out.
fn lookup_reads(code: &str) -> u64 {
    let upper = code.to_ascii_uppercase();
    let mut total = 0u64;
    let mut from = 0;
    while let Some((_, open)) = next_lookup(&upper, from) {
        let end = call_end(&upper, open);
        for (left, right) in colon_pairs(&code[open..end]) {
            if is_whole_line(&left, &right) {
                let column = left.replace('$', "").chars().all(|c| c.is_ascii_alphabetic());
                total = total.saturating_add(if column { LOOKUP_WHOLE_COLUMN_READS } else { LOOKUP_WHOLE_ROW_READS });
            }
        }
        from = end;
    }
    total
}

/// Counts the workbook's parts: the sheets of `book` one by one, then the package's other markers. `stop` is asked between chunks; a
/// scan that was stopped marks the sheet it was in as cut.
///
/// # Errors
/// [`Refusal::NotAZip`] for bytes that are no zip, [`Refusal::Unreadable`] for a package without a workbook part.
pub fn scan_with(bytes: &[u8], stop: &mut dyn FnMut() -> bool) -> Result<Scan, Refusal> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Refusal::NotAZip)?;
    let info: BookInfo = book_info(&mut zip)?;
    let mut scan = Scan { first_shown: info.first_shown(), date1904: info.date1904, ..Scan::default() };
    for sheet in &info.sheets {
        let mut counted = SheetScan { name: sheet.name.clone(), part: sheet.part.clone(), hidden: sheet.hidden, ..SheetScan::default() };
        if !sheet.part.is_empty() && !stop() {
            if let Ok(part) = zip.by_name(&sheet.part) {
                let found = scan_sheet(part, SHEET_SCAN_BYTES, stop);
                counted = SheetScan { name: counted.name, part: counted.part, hidden: counted.hidden, ..found };
            }
        } else if !sheet.part.is_empty() {
            counted.cut = true;
        }
        scan.sheets.push(counted);
    }
    for i in 0..zip.len() {
        let Ok(part) = zip.by_index_raw(i) else {
            continue;
        };
        let name = part.name().map_or_else(|_| String::new(), |n| n.to_string());
        if name.starts_with("xl/externalLinks/") && name.ends_with(".xml") {
            scan.external_links += 1;
        } else if name == "xl/calcChain.xml" {
            scan.has_calc_chain = true;
        }
    }
    if let Some(strings) = part_text(&mut zip, "xl/sharedStrings.xml", 1 << 16) {
        // the header of the shared strings names the count: `<sst count="12" uniqueCount="9">`
        let mut at = 0;
        while let Some(tag) = crate::xml_lite::next_tag(&strings, at) {
            at = tag.end;
            if tag.name == "sst" && !tag.closing {
                scan.shared_strings = u64::from(attr_u32(tag.text, "uniqueCount").or_else(|| attr_u32(tag.text, "count")).unwrap_or(0));
                break;
            }
        }
    }
    Ok(scan)
}

/// [`scan_with`] that is never stopped.
///
/// # Errors
/// As [`scan_with`].
pub fn scan(bytes: &[u8]) -> Result<Scan, Refusal> {
    scan_with(bytes, &mut || false)
}

#[cfg(test)]
#[path = "xlsx_scan_test.rs"]
mod xlsx_scan_test;
