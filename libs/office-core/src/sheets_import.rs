//! Spreadsheets the engine does not read, written as the package it does.
//!
//! IronCalc reads `.xlsx`. Old `.xls` files, binary `.xlsb` workbooks and OpenDocument `.ods` spreadsheets are read by `calamine`, and the
//! values and formulas it finds are written as a small `.xlsx` package, one sheet part for each sheet. Formats (colors, fonts, widths,
//! merged cells) are not carried over: a date gets the date format of Excel, nothing else gets a style.

use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Write},
};

use calamine::{Data, Reader};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::{
    package::{self, Limits, Refusal, OLE_MAGIC, STANDARD},
    sheet_room::{Room, MEMORY_PER_FILE_BYTE},
    xlsx_patch::{cell_xml, Cell, Value},
};

/// The most cells one file is converted with; a workbook that holds more is refused.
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
/// [`Refusal::Unreadable`] with the reader's words when the file cannot be read, and the refusals of [`read_within`] under the
/// [`STANDARD`] limits.
pub fn read(bytes: &[u8]) -> Result<Vec<Sheet>, Refusal> {
    read_within(bytes, &STANDARD)
}

/// [`read`] under `limits`. The memory the reader will take is counted before it starts, and it works behind a wall
/// ([`crate::foreign`]): a file made to end the program is a refusal.
///
/// # Errors
/// [`Refusal::FileTooLarge`], [`Refusal::SheetTooBig`], [`Refusal::TotalTooLarge`] or [`Refusal::TooManyCells`] for a workbook over the
/// limits, [`Refusal::Unreadable`] for one that cannot be read.
pub fn read_within(bytes: &[u8], limits: &Limits) -> Result<Vec<Sheet>, Refusal> {
    // each kind has its own check, so each is given to its own reader and to no other
    let sheets = match kind_of(bytes) {
        OldKind::Xls => {
            small_enough(bytes, limits)?;
            let file = crate::biff_dims::checked_xls(bytes, limits)?;
            guarded(file, |file| sheets_of(calamine::Xls::new(Cursor::new(file))))
        }
        OldKind::Xlsb => {
            small_enough(bytes, limits)?;
            let room = Room::new(limits);
            guarded(bytes.to_vec(), move |file| sheets_of_xlsb(file, room))
        }
        OldKind::Ods => {
            check_ods(bytes, limits)?;
            // calamine's own words say nothing to a person
            guarded(bytes.to_vec(), |file| sheets_of(calamine::Ods::new(Cursor::new(file)))).map_err(|refusal| match refusal {
                Refusal::Unreadable(_) => unreadable(NO_ODS),
                other => other,
            })
        }
        OldKind::Other => Err(unreadable("it is no spreadsheet this app knows")),
    }?;
    if sheets.is_empty() {
        return Err(unreadable("the workbook has no sheet"));
    }
    Ok(sheets)
}

const NO_ODS: &str = "this OpenDocument spreadsheet could not be read: it may be protected with a password or damaged";

/// The kinds of workbooks read here.
enum OldKind {
    /// A compound file.
    Xls,
    /// A package with a binary workbook in it.
    Xlsb,
    /// A package that says it is an OpenDocument spreadsheet.
    Ods,
    Other,
}

fn kind_of(bytes: &[u8]) -> OldKind {
    if bytes.starts_with(&OLE_MAGIC) {
        OldKind::Xls
    } else if package::read_part(bytes, "mimetype", 1 << 10).is_some_and(|m| String::from_utf8_lossy(&m).contains("opendocument.spreadsheet")) {
        OldKind::Ods
    } else if package::read_part(bytes, "xl/workbook.bin", 1).is_some() {
        OldKind::Xlsb
    } else {
        OldKind::Other
    }
}

/// The reader keeps every cell of an old workbook in memory: a big one is refused before it is read.
fn small_enough(bytes: &[u8], limits: &Limits) -> Result<(), Refusal> {
    if bytes.len() as u64 > limits.max_legacy_sheet_bytes {
        return Err(Refusal::FileTooLarge { bytes: bytes.len() as u64, max: limits.max_legacy_sheet_bytes });
    }
    Ok(())
}

/// The XML parts of an OpenDocument spreadsheet, looked at before calamine reads them. Its reader loops without end on a table that is
/// never closed, so a file whose elements do not close is refused here, with the part and the element. And it writes out every repeated
/// row and cell, so they are counted ([`crate::ods_room`]).
fn check_ods(bytes: &[u8], limits: &Limits) -> Result<(), Refusal> {
    for part in ["content.xml", "styles.xml", "meta.xml"] {
        let Some(raw) = package::read_part(bytes, part, limits.max_xml_bytes) else {
            // the other two may be missing
            if part == "content.xml" {
                return Err(unreadable(NO_ODS));
            }
            continue;
        };
        let text = String::from_utf8_lossy(&raw);
        crate::xml_lite::balance(&text).map_err(|why| Refusal::Unreadable(format!("the OpenDocument spreadsheet is damaged: {part}: {why}")))?;
        if part == "content.xml" {
            crate::ods_room::check(&text, &mut Room::new(limits))?;
        }
    }
    Ok(())
}

/// Runs a reader of calamine behind the wall.
fn guarded(bytes: Vec<u8>, reader: impl FnOnce(Vec<u8>) -> Result<Vec<Sheet>, Refusal> + Send + 'static) -> Result<Vec<Sheet>, Refusal> {
    let holds = (bytes.len() as u64).saturating_mul(MEMORY_PER_FILE_BYTE);
    crate::foreign::read(bytes, holds, reader)?
}

/// The cells read so far, of all sheets.
#[derive(Default)]
struct Count(usize);

impl Count {
    /// One more cell; a workbook with more than [`MAX_CELLS`] is refused, because one that is cut would be saved without its end.
    fn one(&mut self) -> Result<(), Refusal> {
        self.0 += 1;
        if self.0 > MAX_CELLS {
            return Err(Refusal::TooManyCells { count: self.0 as u64, max: MAX_CELLS as u64 });
        }
        Ok(())
    }
}

/// The names the sheets have in the file, and the ones they get in the package ([`sheet_name`] changes a name Excel does not take): a
/// formula of an `.ods` file names a sheet by its old name.
struct Names {
    old: Vec<String>,
    new: Vec<String>,
}

impl Names {
    fn of(all: Vec<String>) -> Self {
        let old: Vec<String> = all.into_iter().take(MAX_SHEETS).collect();
        let mut new: Vec<String> = Vec::with_capacity(old.len());
        for name in &old {
            let made = sheet_name(name, &new);
            new.push(made);
        }
        Self { old, new }
    }

    /// The formula as Excel writes it; `None` for one that has no such form: the cell keeps its value only.
    fn formula(&self, raw: &str) -> Option<String> {
        if raw.is_empty() {
            return None;
        }
        let renamed = |old: &str| self.old.iter().position(|n| n == old).and_then(|at| self.new.get(at).cloned()).unwrap_or_else(|| old.to_string());
        crate::ods_formula::to_excel(raw, &renamed)
    }
}

fn unreadable(why: impl std::fmt::Display) -> Refusal {
    Refusal::Unreadable(why.to_string())
}

/// The sheets of an `.xls` or an `.ods`: the reader has read all of the file and gives each sheet as a rectangle.
fn sheets_of<B: Reader<Cursor<Vec<u8>>>>(book: Result<B, B::Error>) -> Result<Vec<Sheet>, Refusal>
where
    B::Error: std::fmt::Display,
{
    let mut book = book.map_err(unreadable)?;
    let names = Names::of(book.sheet_names());
    let mut sheets = Vec::with_capacity(names.old.len());
    let mut count = Count::default();
    for name in &names.old {
        let range = book.worksheet_range(name).map_err(unreadable)?;
        let mut formulas = HashMap::new();
        // the formulas of an `.xls` and an `.ods` were read with the values; a sheet the reader has none for keeps its values
        if let Ok(found) = book.worksheet_formula(name) {
            if let Some((row0, column0)) = found.start() {
                for (r, c, raw) in found.cells() {
                    if let Some(formula) = names.formula(raw) {
                        formulas.insert((row0 + r as u32, column0 + c as u32), formula);
                    }
                }
            }
        }
        let mut cells = Vec::new();
        if let Some((row0, column0)) = range.start() {
            for (r, c, data) in range.cells() {
                let (row, column) = (row0 + r as u32, column0 + c as u32);
                if let Some(cell) = cell_of(value_of(data), formulas.remove(&(row, column))) {
                    count.one()?;
                    cells.push((row + 1, column + 1, cell));
                }
            }
        }
        sheets.push(Sheet { name: name.clone(), cells });
    }
    Ok(sheets)
}

/// A cell with a value, a formula or both.
fn cell_of(value: Option<(Value, Option<u32>)>, formula: Option<String>) -> Option<Cell> {
    match (value, formula) {
        (Some((value, style)), formula) => Some(Cell { value, formula, style }),
        (None, Some(formula)) => Some(Cell { value: Value::Empty, formula: Some(formula), style: None }),
        (None, None) => None,
    }
}

/// The last row and the last column a sheet can have, counted from zero.
const LAST_ROW: u32 = 1_048_575;
const LAST_COLUMN: u32 = 16_383;

/// The place of a cell in its sheet; an `.xlsb` may name one that no sheet has.
fn inside((row, column): (u32, u32)) -> Result<(u32, u32), Refusal> {
    if row > LAST_ROW || column > LAST_COLUMN {
        return Err(unreadable("a cell lies outside of its sheet"));
    }
    Ok((row, column))
}

type Xlsb = calamine::Xlsb<Cursor<Vec<u8>>>;

/// The values of one sheet of an `.xlsb`, read cell by cell.
fn values_of(book: &mut Xlsb, name: &str, room: &mut Room) -> Result<BTreeMap<(u32, u32), (Value, Option<u32>)>, Refusal> {
    let mut values = BTreeMap::new();
    let mut reader = book.worksheet_cells_reader(name).map_err(unreadable)?;
    while let Some(cell) = reader.next_cell().map_err(unreadable)? {
        let place = inside(cell.get_position())?;
        // a shared text is one text for all cells that name it, until it is copied here
        if let Some(value) = value_of(&Data::from(cell.get_value().clone())) {
            room.take((std::mem::size_of::<(u32, u32, Cell)>() + text_in(&value.0)) as u64)?;
            values.insert(place, value);
        }
    }
    Ok(values)
}

/// The formulas of one sheet of an `.xlsb`.
fn formulas_of(book: &mut Xlsb, name: &str, names: &Names, room: &mut Room) -> Result<BTreeMap<(u32, u32), String>, Refusal> {
    let mut formulas = BTreeMap::new();
    let mut reader = book.worksheet_cells_reader(name).map_err(unreadable)?;
    loop {
        match reader.next_formula() {
            Ok(Some(cell)) => {
                let place = inside(cell.get_position())?;
                if let Some(formula) = names.formula(cell.get_value()) {
                    room.take(formula.len() as u64)?;
                    formulas.insert(place, formula);
                }
            }
            Ok(None) => return Ok(formulas),
            // drop: a formula the reader does not know leaves the sheet with its values
            Err(_) => return Ok(BTreeMap::new()),
        }
    }
}

/// The sheets of an `.xlsb`. As a rectangle a sheet with two cells far apart would ask for more memory than there is, so no rectangle is
/// made.
fn sheets_of_xlsb(bytes: Vec<u8>, mut room: Room) -> Result<Vec<Sheet>, Refusal> {
    let mut book: Xlsb = calamine::Xlsb::new(Cursor::new(bytes)).map_err(unreadable)?;
    let names = Names::of(book.sheet_names());
    let mut sheets = Vec::with_capacity(names.old.len());
    let mut count = Count::default();
    for name in &names.old {
        let values = values_of(&mut book, name, &mut room)?;
        let mut formulas = formulas_of(&mut book, name, &names, &mut room)?;
        let mut cells = Vec::with_capacity(values.len());
        for ((row, column), (value, style)) in values {
            count.one()?;
            cells.push((row + 1, column + 1, Cell { value, formula: formulas.remove(&(row, column)), style }));
        }
        // what is left has a formula and no value
        for ((row, column), formula) in formulas {
            count.one()?;
            cells.push((row + 1, column + 1, Cell { value: Value::Empty, formula: Some(formula), style: None }));
        }
        sheets.push(Sheet { name: name.clone(), cells });
    }
    Ok(sheets)
}

/// The bytes of the text in a value.
fn text_in(value: &Value) -> usize {
    match value {
        Value::Text(text) | Value::Error(text) => text.len(),
        Value::Empty | Value::Number(_) | Value::Bool(_) => 0,
    }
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
/// What [`read`] refuses, and [`Refusal::Unreadable`] when the package cannot be written.
pub fn to_xlsx(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    package(&read(bytes)?)
}

/// [`to_xlsx`] under `limits`: [`read_within`] and [`package_within`].
///
/// # Errors
/// What the two refuse.
pub fn to_xlsx_within(bytes: &[u8], limits: &Limits) -> Result<Vec<u8>, Refusal> {
    package_within(&read_within(bytes, limits)?, limits.max_xml_bytes)
}

#[cfg(test)]
#[path = "sheets_import_test.rs"]
mod sheets_import_test;
