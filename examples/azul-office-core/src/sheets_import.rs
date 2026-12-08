//! Spreadsheets the engine does not read, written as the package it does.
//!
//! IronCalc reads `.xlsx`. Old `.xls` files, binary `.xlsb` workbooks and OpenDocument `.ods` spreadsheets are read by `calamine`, and the
//! values and formulas it finds are written as a small `.xlsx` package, one sheet part for each sheet. Formats (colors, fonts, widths,
//! merged cells) are not carried over: a date gets the date format of Excel, nothing else gets a style.

use std::io::{Cursor, Write};

use calamine::{Data, Reader};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::{
    package::Refusal,
    xlsx_patch::{cell_xml, Cell, Value},
};

/// The most cells one file is converted with; a sheet that holds more is cut there.
pub const MAX_CELLS: usize = 5_000_000;

/// The most sheets one file is converted with.
pub const MAX_SHEETS: usize = 256;

/// The most characters of a text that Excel holds in one cell.
const MAX_TEXT: usize = 32_767;

/// One sheet read: its name and its cells (1-based row and column).
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub cells: Vec<(u32, u32, Cell)>,
}

/// The style of a date in the package written here (the second format of its style sheet).
const DATE_STYLE: u32 = 1;

fn value_of(data: &Data) -> Option<(Value, Option<u32>)> {
    Some(match data {
        Data::Empty => return None,
        Data::Int(i) => (Value::Number(*i as f64), None),
        Data::Float(f) if f.is_finite() => (Value::Number(*f), None),
        Data::Float(_) => (Value::Error("#NUM!".to_string()), None),
        Data::String(s) => (Value::Text(s.chars().take(MAX_TEXT).collect()), None),
        Data::Bool(b) => (Value::Bool(*b), None),
        Data::DateTime(d) if d.as_f64().is_finite() => (Value::Number(d.as_f64()), Some(DATE_STYLE)),
        Data::DateTime(_) => (Value::Error("#NUM!".to_string()), None),
        Data::DateTimeIso(s) | Data::DurationIso(s) => (Value::Text(s.chars().take(MAX_TEXT).collect()), None),
        Data::Error(e) => {
            let text = e.to_string();
            let known = ["#DIV/0!", "#N/A", "#NAME?", "#NULL!", "#NUM!", "#REF!", "#VALUE!"];
            (Value::Error(if known.contains(&text.as_str()) { text } else { "#VALUE!".to_string() }), None)
        }
    })
}

/// Reads the workbook at `bytes` (an `.xls`, `.xlsb` or `.ods` file).
///
/// # Errors
/// [`Refusal::Unreadable`] with the reader's words when the file cannot be read.
pub fn read(bytes: &[u8]) -> Result<Vec<Sheet>, Refusal> {
    // a panic of the reader is a refusal where the build unwinds; a shipped build aborts
    std::panic::catch_unwind(|| read_unguarded(bytes)).map_err(|_| Refusal::Unreadable("the reader stopped on this file".to_string()))?
}

fn read_unguarded(bytes: &[u8]) -> Result<Vec<Sheet>, Refusal> {
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| Refusal::Unreadable(e.to_string()))?;
    let names: Vec<String> = book.sheet_names().into_iter().take(MAX_SHEETS).collect();
    let mut sheets = Vec::with_capacity(names.len());
    let mut total = 0usize;
    // the names the sheets have in the package ([`sheet_name`] changes a name Excel does not take): a formula of an `.ods` file names a sheet by its old name
    let mut kept: Vec<String> = Vec::with_capacity(names.len());
    for name in &names {
        let made = sheet_name(name, &kept);
        kept.push(made);
    }
    let renamed = |old: &str| names.iter().position(|n| n == old).and_then(|at| kept.get(at).cloned()).unwrap_or_else(|| old.to_string());
    for name in names.iter().cloned() {
        let range = book.worksheet_range(&name).map_err(|e| Refusal::Unreadable(e.to_string()))?;
        let formulas = book.worksheet_formula(&name).ok();
        let mut cells: Vec<(u32, u32, Cell)> = Vec::new();
        if let Some((row0, col0)) = range.start() {
            let mut formula_at = std::collections::HashMap::new();
            if let Some(formulas) = &formulas {
                if let Some((frow, fcol)) = formulas.start() {
                    for (r, c, f) in formulas.cells() {
                        if f.is_empty() {
                            continue;
                        }
                        // an `.ods` formula is written in Excel's form; one that has none keeps the cell's value only
                        if let Some(formula) = crate::ods_formula::to_excel(f, &renamed) {
                            formula_at.insert((frow + u32::try_from(r).unwrap_or(0), fcol + u32::try_from(c).unwrap_or(0)), formula);
                        }
                    }
                }
            }
            for (r, c, data) in range.cells() {
                let (row, col) = (row0 + u32::try_from(r).unwrap_or(0), col0 + u32::try_from(c).unwrap_or(0));
                let formula = formula_at.remove(&(row, col));
                match value_of(data) {
                    Some((value, style)) => cells.push((row + 1, col + 1, Cell { value, formula, style })),
                    None => {
                        if let Some(f) = formula {
                            cells.push((row + 1, col + 1, Cell { value: Value::Empty, formula: Some(f), style: None }));
                        }
                    }
                }
                total += 1;
                if total >= MAX_CELLS {
                    break;
                }
            }
        }
        sheets.push(Sheet { name, cells });
        if total >= MAX_CELLS {
            break;
        }
    }
    if sheets.is_empty() {
        return Err(Refusal::Unreadable("the workbook has no sheet".to_string()));
    }
    Ok(sheets)
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A sheet name Excel accepts: no `: \ / ? * [ ]`, at most 31 characters, not empty, and not the name of an earlier sheet.
fn sheet_name(name: &str, taken: &[String]) -> String {
    let mut clean: String = name.chars().map(|c| if ":\\/?*[]".contains(c) || c.is_control() { ' ' } else { c }).take(31).collect();
    clean = clean.trim().to_string();
    if clean.is_empty() {
        clean = "Sheet".to_string();
    }
    let mut candidate = clean.clone();
    let mut n = 2;
    while taken.iter().any(|t| t.eq_ignore_ascii_case(&candidate)) {
        let suffix = format!(" ({n})");
        candidate = format!("{}{suffix}", clean.chars().take(31 - suffix.chars().count()).collect::<String>());
        n += 1;
    }
    candidate
}

/// The `.xlsx` package of `sheets`.
///
/// # Errors
/// [`Refusal::Unreadable`] when a value cannot be written.
pub fn package(sheets: &[Sheet]) -> Result<Vec<u8>, Refusal> {
    package_within(sheets, u64::MAX)
}

/// [`package`] for sheets whose parts may be at most `max_sheet_bytes` of XML each: a sheet that would be larger is refused, not cut.
///
/// # Errors
/// [`Refusal::Unreadable`] when a value cannot be written or a sheet is larger than that.
pub fn package_within(sheets: &[Sheet], max_sheet_bytes: u64) -> Result<Vec<u8>, Refusal> {
    let bad = |e: String| Refusal::Unreadable(e);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut put = |name: &str, text: &str| -> Result<(), Refusal> {
        zip.start_file(name, opts).map_err(|e| bad(e.to_string()))?;
        zip.write_all(text.as_bytes()).map_err(|e| bad(e.to_string()))
    };
    let mut names: Vec<String> = Vec::new();
    let mut types = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>");
    let mut book = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>");
    let mut rels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for (i, sheet) in sheets.iter().enumerate() {
        let n = i + 1;
        let name = sheet_name(&sheet.name, &names);
        names.push(name.clone());
        types.push_str(&format!("<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"));
        book.push_str(&format!("<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", xml_escape(&name)));
        rels.push_str(&format!("<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"));
        // the rows in order, the cells of a row in order
        let mut cells: Vec<&(u32, u32, Cell)> = sheet.cells.iter().collect();
        cells.sort_by_key(|(r, c, _)| (*r, *c));
        let mut data = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>");
        let mut open_row = 0u32;
        for (r, c, cell) in cells {
            if *r != open_row {
                if open_row != 0 {
                    data.push_str("</row>");
                }
                data.push_str(&format!("<row r=\"{r}\">"));
                open_row = *r;
            }
            data.push_str(&cell_xml("", *r, *c, cell, cell.style.map(|s| s.to_string()).as_deref()).map_err(|e| bad(format!("{e}")))?);
            if data.len() as u64 > max_sheet_bytes {
                return Err(bad(format!("the sheet \"{name}\" holds more data than this app opens: written as an .xlsx file it would be larger than {} MiB", max_sheet_bytes >> 20)));
            }
        }
        if open_row != 0 {
            data.push_str("</row>");
        }
        data.push_str("</sheetData></worksheet>");
        put(&format!("xl/worksheets/sheet{n}.xml"), &data)?;
    }
    types.push_str("</Types>");
    book.push_str("</sheets></workbook>");
    rels.push_str(&format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>", sheets.len() + 1));
    put("[Content_Types].xml", &types)?;
    put("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")?;
    put("xl/workbook.xml", &book)?;
    put("xl/_rels/workbook.xml.rels", &rels)?;
    put(
        "xl/styles.xml",
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"14\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>",
    )?;
    Ok(zip.finish().map_err(|e| bad(e.to_string()))?.into_inner())
}

/// The workbook at `bytes` (an `.xls`, `.xlsb` or `.ods` file) as an `.xlsx` package.
///
/// # Errors
/// [`Refusal::Unreadable`] when the file cannot be read or written.
pub fn to_xlsx(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    package(&read(bytes)?)
}

/// [`to_xlsx`] with the limit of [`package_within`].
///
/// # Errors
/// [`Refusal::Unreadable`] when the file cannot be read or written, or a sheet is larger than the limit.
pub fn to_xlsx_within(bytes: &[u8], max_sheet_bytes: u64) -> Result<Vec<u8>, Refusal> {
    package_within(&read(bytes)?, max_sheet_bytes)
}

#[cfg(test)]
#[path = "sheets_import_test.rs"]
mod sheets_import_test;
