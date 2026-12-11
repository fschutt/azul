//! Opening a CSV file as a workbook: the text as the TSV the engine pastes (`Command::Paste`), read with the delimiter the file uses
//! (German spreadsheets write semicolons) and capped at what a sheet of a phone can take.
//!
//! The engine's paste reads TSV with the same CSV reader, so a field with a tab, a quote or a line break in it goes through quoted and
//! comes out in one cell.

use std::path::Path;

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

/// Whether a file's name says it is a table of delimited text.
#[must_use]
pub fn is_csv(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("csv") || e.eq_ignore_ascii_case("tsv"))
}

/// The delimiter a CSV text uses: whichever of comma, semicolon, tab and bar its first line has most of (a comma when it has none).
#[must_use]
pub fn delimiter_of(text: &str) -> u8 {
    let first = text.lines().next().unwrap_or("");
    [b',', b';', b'\t', b'|']
        .into_iter()
        .max_by_key(|d| (first.bytes().filter(|b| b == d).count(), *d == b','))
        .unwrap_or(b',')
}

/// The TSV of a CSV text, or why it cannot be read.
///
/// # Errors
///
/// The sentence of the CSV reader (or writer) when the text is not a table.
pub fn to_tsv(text: &str) -> Result<Parsed, String> {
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
    for record in reader.records() {
        let record = record.map_err(|e| e.to_string())?;
        if parsed.rows >= MAX_ROWS {
            parsed.cut_rows += 1;
            continue;
        }
        parsed.columns = parsed.columns.max(record.len().min(MAX_COLUMNS));
        parsed.cut_columns = parsed.cut_columns.max(record.len().saturating_sub(MAX_COLUMNS));
        writer.write_record(record.iter().take(MAX_COLUMNS)).map_err(|e| e.to_string())?;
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
