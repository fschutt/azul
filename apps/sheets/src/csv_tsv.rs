//! Opening a CSV file as a workbook: the text as the TSV the engine pastes (`Command::Paste`), read with the delimiter the file uses
//! (German spreadsheets write semicolons) and capped at what a sheet of a phone can take.
//!
//! The engine's paste reads TSV with the same CSV reader, so a field with a tab, a quote or a line break in it goes through quoted and
//! comes out in one cell.

use std::{borrow::Cow, path::Path};

/// The most rows a CSV file opens with: more is a file for a database, and pasting it would keep the engine busy for minutes.
pub const MAX_ROWS: usize = 50_000;

/// The most columns a CSV file opens with.
pub const MAX_COLUMNS: usize = 256;

/// A CSV file as the engine pastes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    /// The table, tab-separated, quoted where a field needs it, one line per row.
    pub tsv: String,
    /// The rows taken.
    pub rows: usize,
    /// The widest row taken, in columns.
    pub columns: usize,
    /// Rows the cap left out.
    pub cut_rows: usize,
    /// Columns the cap left out of the widest row.
    pub cut_columns: usize,
}

/// The text of a CSV file: UTF-8, UTF-16 by its mark (Excel's "Unicode text"), else Windows-1252, which German and Western spreadsheets
/// write: its umlauts and its euro sign are letters.
#[must_use]
pub fn text_of(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], big: bool| {
        let units: Vec<u16> =
            rest.chunks_exact(2).map(|pair| if big { u16::from_be_bytes([pair[0], pair[1]]) } else { u16::from_le_bytes([pair[0], pair[1]]) }).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, false),
        [0xFE, 0xFF, rest @ ..] => wide(rest, true),
        _ => std::str::from_utf8(bytes).map_or_else(|_| bytes.iter().map(|b| windows_1252(*b)).collect(), str::to_string),
    }
}

/// The letter of a byte in Windows-1252: Latin-1 but for 0x80 to 0x9F, where the euro sign, the dashes and the quotation marks are.
const fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{fffd}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02c6}', '\u{2030}', '\u{0160}',
        '\u{2039}', '\u{0152}', '\u{fffd}', '\u{017d}', '\u{fffd}', '\u{fffd}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{02dc}', '\u{2122}', '\u{0161}', '\u{203a}', '\u{0153}', '\u{fffd}', '\u{017e}', '\u{0178}',
    ];
    if byte >= 0x80 && byte <= 0x9F {
        HIGH[(byte - 0x80) as usize]
    } else {
        byte as char
    }
}

/// Whether a file's name says it is a table of delimited text.
#[must_use]
pub fn is_csv(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("csv") || e.eq_ignore_ascii_case("tsv"))
}

/// The delimiter a CSV text uses: whichever of comma, semicolon, tab and bar its first line with one of them has most of (a comma when
/// there is none).
#[must_use]
pub fn delimiter_of(text: &str) -> u8 {
    // a title in the first line says nothing: the first of the lines at the top that has a delimiter does
    let first = text.lines().take(20).find(|line| line.contains([',', ';', '\t', '|'])).unwrap_or("");
    b",;\t|"
        .iter()
        .copied()
        .max_by_key(|d| (first.bytes().filter(|b| b == d).count(), *d == b','))
        .unwrap_or(b',')
}

/// The TSV of a CSV text, or why it cannot be read.
///
/// # Errors
///
/// The sentence of the CSV reader (or writer) when the text is not a table.
pub fn to_tsv(text: &str) -> Result<Parsed, String> {
    read(text, None)
}

/// [`to_tsv`] for an engine whose numbers have a decimal comma, or a point (`comma`): a file from the other side of the border has its
/// numbers written for the engine, or `1.5` would be a text in one and `1,500` a thousand in the other.
///
/// # Errors
/// As [`to_tsv`].
pub fn to_tsv_for(text: &str, comma: bool) -> Result<Parsed, String> {
    read(text, Some(comma))
}

/// The digits and marks of a field: without its sign, a currency before or behind them, a percent sign and an exponent. The text before
/// them, they themselves, the text behind them.
fn number_in(field: &str) -> (&str, &str, &str) {
    const AROUND: [char; 7] = [' ', '\u{a0}', '+', '-', '$', '\u{20ac}', '\u{a3}'];
    let digits = field.trim_start_matches(AROUND);
    let before = &field[..field.len() - digits.len()];
    let core = digits.trim_end_matches([' ', '\u{a0}', '%', '$', '\u{20ac}', '\u{a3}']);
    let exponent = core.find(['e', 'E']).filter(|at| {
        let power = core[at + 1..].trim_start_matches(['+', '-']);
        !power.is_empty() && power.bytes().all(|b| b.is_ascii_digit())
    });
    let core = exponent.map_or(core, |at| &core[..at]);
    (before, core, &digits[core.len()..])
}

/// Whether a field is the address of a computer (`192.168.178.100`): with three digits in every group it could be a number too.
fn is_address(field: &str) -> bool {
    let groups: Vec<&str> = field.split('.').collect();
    groups.len() == 4 && groups.iter().all(|group| (1..=3).contains(&group.len()) && group.parse::<u8>().is_ok())
}

/// A number written with the decimal mark `mark`, with the two marks changed for each other (`1.234,50` is `1,234.50`); `None` for
/// anything else, a date (`31.12.2026`) and a version (`1.2.3`) among it.
#[must_use]
pub fn swapped(field: &str, mark: char) -> Option<String> {
    let group = if mark == ',' { '.' } else { ',' };
    let (before, digits, behind) = number_in(field.trim());
    if is_address(digits) {
        return None;
    }
    let (whole, part) = digits.split_once(mark).map_or((digits, None), |(whole, part)| (whole, Some(part)));
    let all_digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let mut groups = whole.split(group);
    let first = groups.next().unwrap_or("");
    let grouped = whole.contains(group);
    // `.5` is a number without its zero
    let number = (all_digits(first) || (whole.is_empty() && part.is_some()))
        && (!grouped || first.len() <= 3)
        && groups.all(|g| g.len() == 3 && all_digits(g))
        && part.is_none_or(|part| all_digits(part));
    if !number || (part.is_none() && !grouped) {
        return None;
    }
    let turned: String = digits.chars().map(|c| if c == mark { group } else if c == group { mark } else { c }).collect();
    Some(format!("{before}{turned}{behind}"))
}

/// The decimal mark a number says it has: `2,50`, `0.125` and `49.123456` cannot be grouped numbers, in `1.234,50` the last mark is the
/// decimal one, in `1.234.567` the mark groups. `None` for `1.234`, which can be either, and for what is no number.
fn mark_said_by(field: &str) -> Option<char> {
    let (_, digits, _) = number_in(field.trim());
    if !digits.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b',')) {
        return None;
    }
    let other = |mark: char| if mark == ',' { '.' } else { ',' };
    let last = digits.chars().rev().find(|c| matches!(c, '.' | ','))?;
    let mark = if digits.contains(other(last)) {
        last
    } else if digits.matches(last).count() > 1 {
        other(last)
    } else {
        let (whole, part) = digits.split_once(last)?;
        if part.len() == 3 && (1..=3).contains(&whole.len()) && !whole.starts_with('0') {
            return None;
        }
        last
    };
    // a date (31.12.2026) and a version say nothing
    swapped(field, mark).map(|_| mark)
}

/// The decimal mark of a table: the one most of its numbers say they have. When they say nothing (`1.234` alone), a comma between the
/// fields says that it is the point; else `None`.
fn mark_of(records: &[csv::StringRecord], delimiter: u8) -> Option<char> {
    let (mut commas, mut points) = (0_usize, 0_usize);
    for mark in records.iter().flat_map(csv::StringRecord::iter).filter_map(mark_said_by) {
        if mark == ',' {
            commas += 1;
        } else {
            points += 1;
        }
    }
    match commas.cmp(&points) {
        std::cmp::Ordering::Greater => Some(','),
        std::cmp::Ordering::Less => Some('.'),
        std::cmp::Ordering::Equal => (delimiter == b',').then_some('.'),
    }
}

fn read(text: &str, comma: Option<bool>) -> Result<Parsed, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter_of(text))
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut writer = csv::WriterBuilder::new()
        .delimiter(b'\t')
        .terminator(csv::Terminator::Any(b'\n'))
        .flexible(true)
        .from_writer(Vec::new());
    let mut parsed = Parsed::default();
    let records = reader.records().collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    // the marks change only when the file says its own and it is not the engine's
    let swap = comma.and_then(|comma| mark_of(&records, delimiter_of(text)).filter(|mark| (*mark == ',') != comma));
    for record in &records {
        if parsed.rows >= MAX_ROWS {
            parsed.cut_rows += 1;
            continue;
        }
        parsed.columns = parsed.columns.max(record.len().min(MAX_COLUMNS));
        parsed.cut_columns = parsed.cut_columns.max(record.len().saturating_sub(MAX_COLUMNS));
        let fields = record.iter().take(MAX_COLUMNS).map(|field| match swap.and_then(|mark| swapped(field, mark)) {
            Some(number) => Cow::Owned(number),
            // an engine whose groups are parted by points would read a number: the mark in front makes it a text
            None if comma == Some(true) && is_address(field.trim()) => Cow::Owned(format!("'{}", field.trim())),
            None => Cow::Borrowed(field),
        });
        writer.write_record(fields.map(|field| field.as_bytes().to_vec())).map_err(|e| e.to_string())?;
        parsed.rows += 1;
    }
    let bytes = writer
        .into_inner()
        .map_err(|_| String::from("the table could not be written"))?;
    parsed.tsv = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    Ok(parsed)
}

#[cfg(test)]
#[path = "csv_tsv_test.rs"]
mod csv_tsv_test;
