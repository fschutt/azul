//! Changing cells of an Excel file without writing the file again.
//!
//! IronCalc reads a workbook into its own model and writes a new file from it. What the model has no place for (tables, validation, filters,
//! charts, pictures, pivot tables, notes, the macro project) is lost. [`patch`] does the other thing: it takes the original file, changes the
//! `<c>` elements of the cells that changed in the sheet part, and copies every other part as it is ([`crate::patch`]).
//!
//! A text goes in as an inline string, so the shared-string table stays as it was. A cell keeps its style unless the edit names another one.
//! A formula is written with the value the engine calculated. The calculation chain is dropped when a formula was added, changed or removed
//! (Excel builds it again), together with its content type and relationship.
//!
//! What this cannot express is [`Unpatchable`]: the app tells the person before it saves, and offers a copy.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    package::{read_part, Package},
    patch::{self, Patch},
    xlsx,
    xlsx_layout::{self, Layout},
    xlsx_style::{Look, StyleBook},
};

/// The value of a cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    /// An error value as Excel writes it: `#DIV/0!`, `#N/A`, `#NAME?`, `#NULL!`, `#NUM!`, `#REF!`, `#VALUE!`.
    Error(String),
}

/// What a cell is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub value: Value,
    /// The formula without its leading `=`; the value is what it calculated.
    pub formula: Option<String>,
    /// The index into the cell formats of the workbook; `None` keeps the style the cell had (none for a new cell).
    pub style: Option<u32>,
}

/// One cell to change.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    /// The name of the sheet.
    pub sheet: String,
    /// 1-based row and column.
    pub row: u32,
    pub col: u32,
    /// What the cell is now; `None` clears it (the element is left out).
    pub cell: Option<Cell>,
}

/// One cell that looks another way now. The cell keeps what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restyle {
    /// The name of the sheet.
    pub sheet: String,
    /// 1-based row and column.
    pub row: u32,
    pub col: u32,
    /// What changes in the look the cell has.
    pub look: Look,
}

/// Why a change cannot be made into the file as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unpatchable {
    /// The file is no zip, or has no workbook part.
    NoWorkbook,
    /// The workbook has no sheet of this name.
    NoSheet(String),
    /// The cell is the first of a shared formula: other cells depend on it.
    SharedFormula { sheet: String, cell: String },
    /// The cell lies in an array formula.
    ArrayFormula { sheet: String, cell: String },
    /// The sheet part is no XML this patch reads.
    Malformed(String),
    /// A value that Excel cannot hold: not a number, or a name that is no error.
    BadValue(String),
    /// The sheet stores the conditions of a filter: rows shown or hidden by hand would no longer be the rows the conditions pick.
    FilterConditions(String),
}

impl std::fmt::Display for Unpatchable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Unpatchable {}

// ---- a small reader of tags: the positions in the text are what the patch needs ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Open,
    Close,
    SelfClosing,
}

/// One tag of the text: slices of it, nothing is copied.
pub(crate) struct Tag<'a> {
    /// The name with its prefix, `x:c`.
    pub(crate) name: &'a str,
    pub(crate) start: usize,
    /// The position after the `>`.
    pub(crate) end: usize,
    pub(crate) kind: Kind,
    /// The text between the name and the `>` (or `/>`).
    pub(crate) attrs: &'a str,
}

impl Tag<'_> {
    pub(crate) fn local(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(self.name)
    }

    fn attribute(&self, name: &str) -> Option<String> {
        attributes(self.attrs).into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

/// The attributes of a start tag: name and value of each, in the order of the file.
pub(crate) type Attrs = Vec<(String, String)>;

/// Every `key="value"` of the text of a start tag, the values unescaped.
pub(crate) fn attributes(attrs: &str) -> Attrs {
    let bytes = attrs.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = &attrs[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if key.is_empty() || i >= bytes.len() || bytes[i] != b'=' {
            break;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some(&quote) = bytes.get(i) else { break };
        if quote != b'"' && quote != b'\'' {
            break;
        }
        let value_start = i + 1;
        let Some(close) = attrs[value_start..].find(quote as char) else { break };
        out.push((key.to_string(), unescape(&attrs[value_start..value_start + close])));
        i = value_start + close + 1;
    }
    out
}

pub(crate) fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The text for XML content: the three characters that mean something, and none of the ones XML 1.0 cannot hold at all.
pub(crate) fn escape(text: &str) -> String {
    let holds = |c: &char| !matches!(*c, '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}');
    text.chars().filter(holds).collect::<String>().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Calls `visit` for every tag of `xml` in order. Comments, processing instructions, CDATA and the text between tags are skipped.
pub(crate) fn scan<'a>(xml: &'a str, mut visit: impl FnMut(Tag<'a>)) -> Result<(), Unpatchable> {
    let bytes = xml.as_bytes();
    let mut i = 0;
    while let Some(rel) = xml[i..].find('<') {
        let start = i + rel;
        let rest = &xml[start..];
        let skip = |end: &str, len: usize, what: &str| -> Result<usize, Unpatchable> {
            rest.find(end).map(|close| start + close + len).ok_or_else(|| Unpatchable::Malformed(format!("{what} is not closed")))
        };
        if rest.starts_with("<!--") {
            i = skip("-->", 3, "a comment")?;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            i = skip("]]>", 3, "a CDATA section")?;
            continue;
        }
        if rest.starts_with("<?") {
            i = skip("?>", 2, "a processing instruction")?;
            continue;
        }
        if rest.starts_with("<!") {
            i = skip(">", 1, "a declaration")?;
            continue;
        }
        // the end of the tag lies outside the quotes of its attributes
        let mut j = start + 1;
        let mut quote = 0u8;
        let end = loop {
            let Some(&b) = bytes.get(j) else {
                return Err(Unpatchable::Malformed("a tag is not closed".into()));
            };
            if quote != 0 {
                if b == quote {
                    quote = 0;
                }
            } else if b == b'"' || b == b'\'' {
                quote = b;
            } else if b == b'>' {
                break j + 1;
            }
            j += 1;
        };
        let inner = &xml[start + 1..end - 1];
        let (kind, body) = if let Some(close) = inner.strip_prefix('/') {
            (Kind::Close, close)
        } else if let Some(open) = inner.strip_suffix('/') {
            (Kind::SelfClosing, open)
        } else {
            (Kind::Open, inner)
        };
        let name_len = body.find(|c: char| c.is_ascii_whitespace()).unwrap_or(body.len());
        visit(Tag { name: &body[..name_len], start, end, kind, attrs: &body[name_len..] });
        i = end;
    }
    Ok(())
}

/// `B3` as (row 3, column 2).
pub(crate) fn parse_ref(reference: &str) -> Option<(u32, u32)> {
    let letters: String = reference.chars().take_while(char::is_ascii_alphabetic).collect();
    let digits = &reference[letters.len()..];
    if letters.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let col = letters.to_ascii_uppercase().bytes().try_fold(0u32, |acc, b| acc.checked_mul(26)?.checked_add(u32::from(b - b'A') + 1))?;
    Some((digits.parse().ok()?, col))
}

fn column_name(mut col: u32) -> String {
    let mut name = Vec::new();
    while col > 0 {
        col -= 1;
        name.push(b'A' + u8::try_from(col % 26).unwrap_or(0));
        col /= 26;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

pub(crate) fn reference(row: u32, col: u32) -> String {
    format!("{}{row}", column_name(col))
}

// ---- the cells of one sheet part ----

struct CellAt {
    col: u32,
    start: usize,
    end: usize,
    style: Option<String>,
    /// The cell holds the first cell of a shared formula, or an array formula, or any formula.
    shared_master: bool,
    array: bool,
    has_formula: bool,
}

struct RowAt {
    r: u32,
    start: usize,
    /// The end of the start tag.
    open_end: usize,
    /// The start of `</row>`; for a self-closing row, the end of the tag.
    close: usize,
    self_closing: bool,
    /// The cells, kept only for the rows an edit names.
    cells: Vec<CellAt>,
}

struct Sheet {
    rows: Vec<RowAt>,
    /// `<sheetData>`: the start and end of the open tag, the start of the close tag, whether it was one empty tag.
    data: (usize, usize, usize, bool),
    /// The namespace prefix of the sheet's elements with its colon (`x:`), empty for the usual default namespace.
    prefix: String,
}

/// The rows of the sheet, and the cells of the rows in `wanted`.
fn index(xml: &str, wanted: &BTreeSet<u32>) -> Result<Sheet, Unpatchable> {
    let mut rows: Vec<RowAt> = Vec::new();
    let mut data: Option<(usize, usize, usize, bool)> = None;
    let mut prefix = String::new();
    let mut row_open = false;
    let mut cell: Option<CellAt> = None;
    let mut last_col = 0u32;
    scan(xml, |t| {
        let local = t.local();
        match (local, t.kind) {
            ("sheetData", Kind::SelfClosing | Kind::Open) => {
                data = Some((t.start, t.end, t.end, t.kind == Kind::SelfClosing));
                prefix = t.name.strip_suffix("sheetData").unwrap_or_default().to_string();
            }
            ("sheetData", Kind::Close) => {
                if let Some(d) = data.as_mut() {
                    d.2 = t.start;
                }
            }
            ("row", Kind::Open | Kind::SelfClosing) => {
                let r = t.attribute("r").and_then(|v| v.parse().ok()).unwrap_or_else(|| rows.last().map_or(1, |x: &RowAt| x.r + 1));
                rows.push(RowAt { r, start: t.start, open_end: t.end, close: t.end, self_closing: t.kind == Kind::SelfClosing, cells: Vec::new() });
                row_open = t.kind == Kind::Open;
                last_col = 0;
            }
            ("row", Kind::Close) => {
                if let Some(row) = rows.last_mut() {
                    row.close = t.start;
                }
                row_open = false;
            }
            ("c", Kind::Open | Kind::SelfClosing) if row_open => {
                let col = t.attribute("r").and_then(|v| parse_ref(&v)).map_or(last_col + 1, |(_, col)| col);
                last_col = col;
                let keep = rows.last().is_some_and(|row| wanted.contains(&row.r));
                let at = CellAt { col, start: t.start, end: t.end, style: t.attribute("s"), shared_master: false, array: false, has_formula: false };
                if t.kind == Kind::Open {
                    cell = keep.then_some(at);
                } else if keep {
                    if let Some(row) = rows.last_mut() {
                        row.cells.push(at);
                    }
                }
            }
            ("c", Kind::Close) => {
                if let Some(mut at) = cell.take() {
                    at.end = t.end;
                    if let Some(row) = rows.last_mut() {
                        row.cells.push(at);
                    }
                }
            }
            ("f", Kind::Open | Kind::SelfClosing) => {
                if let Some(at) = cell.as_mut() {
                    at.has_formula = true;
                    let kind = t.attribute("t");
                    at.array |= kind.as_deref() == Some("array");
                    at.shared_master |= kind.as_deref() == Some("shared") && t.attribute("ref").is_some();
                }
            }
            _ => {}
        }
    })?;
    let data = data.ok_or_else(|| Unpatchable::Malformed("the sheet has no sheetData".into()))?;
    Ok(Sheet { rows, data, prefix })
}

// ---- the XML of a cell ----

fn number_text(n: f64) -> Result<String, Unpatchable> {
    if n.is_finite() {
        Ok(format!("{n}"))
    } else {
        Err(Unpatchable::BadValue(format!("{n}")))
    }
}

static ERRORS: [&str; 8] = ["#DIV/0!", "#N/A", "#NAME?", "#NULL!", "#NUM!", "#REF!", "#VALUE!", "#GETTING_DATA"];

/// The XML of one cell. `p` is the namespace prefix of the sheet's elements with its colon, or empty.
pub(crate) fn cell_xml(p: &str, row: u32, col: u32, cell: &Cell, style: Option<&str>) -> Result<String, Unpatchable> {
    let mut out = format!("<{p}c r=\"{}\"", reference(row, col));
    if let Some(s) = style {
        out.push_str(&format!(" s=\"{}\"", escape(s).replace('"', "&quot;")));
    }
    let formula = cell.formula.as_deref().map(|f| format!("<{p}f>{}</{p}f>", escape(f.trim_start_matches('='))));
    let f = formula.unwrap_or_default();
    match &cell.value {
        Value::Empty => {
            if f.is_empty() {
                out.push_str("/>");
            } else {
                out.push_str(&format!(">{f}</{p}c>"));
            }
        }
        Value::Number(n) => out.push_str(&format!(">{f}<{p}v>{}</{p}v></{p}c>", number_text(*n)?)),
        Value::Bool(b) => out.push_str(&format!(" t=\"b\">{f}<{p}v>{}</{p}v></{p}c>", u8::from(*b))),
        Value::Error(e) => {
            if !ERRORS.contains(&e.as_str()) {
                return Err(Unpatchable::BadValue(e.clone()));
            }
            out.push_str(&format!(" t=\"e\">{f}<{p}v>{}</{p}v></{p}c>", escape(e)));
        }
        Value::Text(t) => {
            let space = if t.starts_with(char::is_whitespace) || t.ends_with(char::is_whitespace) || t.contains('\n') { " xml:space=\"preserve\"" } else { "" };
            if f.is_empty() {
                out.push_str(&format!(" t=\"inlineStr\"><{p}is><{p}t{space}>{}</{p}t></{p}is></{p}c>", escape(t)));
            } else {
                // the text a formula calculated
                out.push_str(&format!(" t=\"str\">{f}<{p}v>{}</{p}v></{p}c>", escape(t)));
            }
        }
    }
    Ok(out)
}

// ---- the patch of a sheet ----

/// One change of the text: the range `start..end` becomes `text`. An insertion has `start == end`.
pub(crate) struct Splice {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
}

/// The text of a start tag without the attribute `name`.
pub(crate) fn strip_attribute(tag: &str, name: &str) -> String {
    let key = format!(" {name}=");
    match tag.find(&key) {
        Some(at) => {
            let value_start = at + key.len();
            let quote = tag.as_bytes().get(value_start).copied().unwrap_or(b'"');
            let end = tag.get(value_start + 1..).and_then(|rest| rest.find(quote as char)).map_or(tag.len(), |e| value_start + 1 + e + 1);
            format!("{}{}", &tag[..at], &tag[end..])
        }
        None => tag.to_string(),
    }
}

/// What happens to one cell: a new content, a new look, or both.
#[derive(Default)]
struct Change<'a> {
    edit: Option<&'a Edit>,
    look: Option<&'a Look>,
}

/// The start tag of the cell text `cell` with the style `style`.
fn with_style(cell: &str, style: &str) -> String {
    // the start tag ends at the first `>` outside the quotes
    let mut quote = 0u8;
    let mut end = cell.len();
    for (i, b) in cell.bytes().enumerate() {
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            end = i + 1;
            break;
        }
    }
    let tag = &cell[..end];
    let (core, tail) = match tag.strip_suffix("/>") {
        Some(core) => (core, "/>"),
        None => (tag.strip_suffix('>').unwrap_or(tag), ">"),
    };
    let core = strip_attribute(core.trim_end(), "s");
    format!("{core} s=\"{style}\"{tail}{}", &cell[end..])
}

/// The XML of a cell after its change, `None` when the cell is gone. `old` is the cell as the sheet has it.
fn cell_after(xml: &str, p: &str, row: u32, col: u32, old: Option<&CellAt>, change: &Change, book: Option<&mut StyleBook>) -> Result<Option<String>, Unpatchable> {
    let old_style = old.and_then(|o| o.style.clone());
    let new_style = match (change.look, book) {
        (Some(look), Some(book)) => Some(book.style_for(old_style.as_deref().and_then(|s| s.parse::<u32>().ok()), look)?.to_string()),
        (Some(_), None) => return Err(Unpatchable::Malformed("the workbook has no style sheet".into())),
        (None, _) => None,
    };
    match (change.edit, new_style) {
        (Some(edit), new_style) => match &edit.cell {
            Some(cell) => {
                let style = cell.style.map(|s| s.to_string()).or(new_style).or(old_style);
                Ok(Some(cell_xml(p, row, col, cell, style.as_deref())?))
            }
            None => Ok(None),
        },
        // only the look changes: the cell stays as it is, with another format
        (None, Some(style)) => match old {
            Some(old) => Ok(Some(with_style(&xml[old.start..old.end], &style))),
            None => Ok(Some(format!("<{p}c r=\"{}\" s=\"{style}\"/>", reference(row, col)))),
        },
        (None, None) => Ok(old.map(|o| xml[o.start..o.end].to_string())),
    }
}

/// The sheet part with the edits made, whether a formula was added, changed or removed, and the largest (row, column) written.
fn patch_sheet(xml: &str, sheet: &str, edits: &[&Edit], restyles: &[&Restyle], mut book: Option<&mut StyleBook>) -> Result<(String, bool, (u32, u32)), Unpatchable> {
    let mut by_row: BTreeMap<u32, BTreeMap<u32, Change>> = BTreeMap::new();
    for e in edits {
        by_row.entry(e.row).or_default().entry(e.col).or_default().edit = Some(*e);
    }
    for r in restyles {
        by_row.entry(r.row).or_default().entry(r.col).or_default().look = Some(&r.look);
    }
    let wanted: BTreeSet<u32> = by_row.keys().copied().collect();
    let index = index(xml, &wanted)?;
    let p = index.prefix.as_str();
    let mut splices: Vec<Splice> = Vec::new();
    let mut formulas_changed = false;
    let mut max = (0u32, 0u32);
    let mut new_rows: Vec<(u32, String)> = Vec::new();
    for (&r, cols) in &by_row {
        for (&col, change) in cols {
            max = (max.0.max(r), max.1.max(col));
            formulas_changed |= change.edit.is_some_and(|e| e.cell.as_ref().is_some_and(|cell| cell.formula.is_some()));
        }
        let Some(row) = index.rows.iter().find(|row| row.r == r) else {
            let mut body = String::new();
            for (&col, change) in cols {
                if let Some(text) = cell_after(xml, p, r, col, None, change, book.as_deref_mut())? {
                    body.push_str(&text);
                }
            }
            if !body.is_empty() {
                new_rows.push((r, format!("<{p}row r=\"{r}\">{body}</{p}row>")));
            }
            continue;
        };
        // the cells the row has after the changes, in column order: the old ones that stay, the new text of the changed ones
        let mut after: BTreeMap<u32, String> = BTreeMap::new();
        for old in &row.cells {
            if cols.contains_key(&old.col) {
                continue;
            }
            after.insert(old.col, xml[old.start..old.end].to_string());
        }
        for (&col, change) in cols {
            let old = row.cells.iter().find(|c| c.col == col);
            if let (Some(old), Some(_)) = (old, change.edit) {
                if old.shared_master {
                    return Err(Unpatchable::SharedFormula { sheet: sheet.to_string(), cell: reference(r, col) });
                }
                if old.array {
                    return Err(Unpatchable::ArrayFormula { sheet: sheet.to_string(), cell: reference(r, col) });
                }
                formulas_changed |= old.has_formula;
            }
            if let Some(text) = cell_after(xml, p, r, col, old, change, book.as_deref_mut())? {
                after.insert(col, text);
            }
        }
        if row.self_closing {
            // `<row r="5" .../>` becomes `<row r="5" ...>cells</row>`
            let tag = strip_attribute(xml[row.start..row.open_end - 2].trim_end(), "spans");
            let body: String = after.values().map(String::as_str).collect();
            splices.push(Splice { start: row.start, end: row.open_end, text: if body.is_empty() { format!("{tag}/>") } else { format!("{tag}>{body}</{p}row>") } });
            continue;
        }
        // an open row: the cells between the start tag and `</row>` become the new ones. Old cells that stayed are copied from the text,
        // and anything between them (there is nothing in a well-formed sheet but cells) goes with the replacement.
        let first = row.cells.first().map_or(row.close, |c| c.start);
        let last = row.cells.last().map_or(row.close, |c| c.end);
        let body: String = after.values().map(String::as_str).collect();
        splices.push(Splice { start: first, end: last, text: body });
        // a row hint of columns (`spans`) may be too small now: it is only a hint, and it is left out
        let tag = &xml[row.start..row.open_end];
        if tag.contains(" spans=") {
            splices.push(Splice { start: row.start, end: row.open_end, text: strip_attribute(tag, "spans") });
        }
    }
    // new rows go before the first later row, else at the end of the sheet data (all of those in one piece: an empty sheetData is one tag)
    let mut tail = String::new();
    for (r, text) in new_rows {
        match index.rows.iter().find(|row| row.r > r) {
            Some(later) => splices.push(Splice { start: later.start, end: later.start, text }),
            None => tail.push_str(&text),
        }
    }
    if !tail.is_empty() {
        let (open_start, open_end, close_start, empty) = index.data;
        if empty {
            let tag = &xml[open_start..open_end - 2];
            splices.push(Splice { start: open_start, end: open_end, text: format!("{}>{tail}</{p}sheetData>", tag.trim_end()) });
        } else {
            splices.push(Splice { start: close_start, end: close_start, text: tail });
        }
    }
    Ok((apply_splices(xml, &splices)?, formulas_changed, max))
}

/// `xml` with every splice made.
///
/// # Errors
/// [`Unpatchable::Malformed`] when two changes touch the same place: the sheet is not what the patch reads.
pub(crate) fn apply_splices(xml: &str, splices: &[Splice]) -> Result<String, Unpatchable> {
    let mut ascending: Vec<&Splice> = splices.iter().collect();
    ascending.sort_by_key(|s| (s.start, s.end));
    if ascending.windows(2).any(|w| w[0].end > w[1].start) {
        return Err(Unpatchable::Malformed("the cells of the sheet overlap".into()));
    }
    // from the end of the text, so the positions of the earlier splices stay right; at one place a replacement goes before an insertion, and
    // the insertions keep the order they were made in
    let mut order: Vec<usize> = (0..splices.len()).collect();
    order.sort_by_key(|&k| (std::cmp::Reverse(splices[k].start), splices[k].start == splices[k].end, std::cmp::Reverse(k)));
    let mut out = xml.to_string();
    for k in order {
        let s = &splices[k];
        out.replace_range(s.start..s.end, &s.text);
    }
    Ok(out)
}

/// The part name of the sheet called `name`, from the workbook and its relationships.
fn sheet_part(workbook: &str, rels: &str, name: &str) -> Option<String> {
    let mut id = None;
    scan(workbook, |t| {
        if t.local() == "sheet" && id.is_none() && t.attribute("name").as_deref() == Some(name) {
            // the relationship attribute is `r:id`, or has another prefix
            id = attributes(t.attrs).into_iter().find(|(k, _)| k == "r:id" || k.ends_with(":id")).map(|(_, v)| v);
        }
    })
    .ok()?;
    let id = id?;
    let mut target = None;
    scan(rels, |t| {
        if t.local() == "Relationship" && target.is_none() && t.attribute("Id").as_deref() == Some(id.as_str()) {
            target = t.attribute("Target");
        }
    })
    .ok()?;
    Some(part_name(&target?))
}

/// The name of the part a relationship `Target` points to: relative to `xl/`, or from the root of the package when it starts with `/` or
/// `../`. Some writers use backslashes.
pub(crate) fn part_name(target: &str) -> String {
    let target = target.replace('\\', "/");
    match target.strip_prefix('/').or_else(|| target.strip_prefix("../")) {
        Some(absolute) => absolute.to_string(),
        None => format!("xl/{target}"),
    }
}

/// The dimension of the sheet, widened to hold the cell (row, column) when the sheet has one. Only the range changes: the tag stays as it was.
fn widen_dimension(xml: &str, max: (u32, u32)) -> String {
    let mut found: Option<(usize, usize, String)> = None;
    let _ = scan(xml, |t| {
        if found.is_none() && t.local() == "dimension" {
            if let Some(range) = t.attribute("ref") {
                found = Some((t.start, t.end, range));
            }
        }
    });
    let Some((start, end, range)) = found else { return xml.to_string() };
    let (first, last) = range.split_once(':').unwrap_or((range.as_str(), range.as_str()));
    let (Some((r1, c1)), Some((r2, c2))) = (parse_ref(first), parse_ref(last)) else { return xml.to_string() };
    let (r2, c2) = (r2.max(max.0), c2.max(max.1));
    let widened = format!("{}:{}", reference(r1, c1), reference(r2, c2));
    let tag = &xml[start..end];
    let tag = [format!("ref=\"{range}\""), format!("ref='{range}'")]
        .iter()
        .find(|old| tag.contains(old.as_str()))
        .map_or_else(|| tag.to_string(), |old| tag.replacen(old.as_str(), &format!("ref=\"{widened}\""), 1));
    format!("{}{tag}{}", &xml[..start], &xml[end..])
}

/// The parts that the relationships of the workbook name as sheets.
pub(crate) fn worksheet_parts(rels: &str) -> Vec<String> {
    let mut out = Vec::new();
    let _ = scan(rels, |t| {
        if t.local() == "Relationship" && t.attribute("Type").is_some_and(|ty| ty.ends_with("/worksheet")) {
            if let Some(target) = t.attribute("Target") {
                out.push(part_name(&target));
            }
        }
    });
    out
}

/// The part a relationship of the workbook with a type that ends in `kind` points to (`/styles`).
fn related_part(rels: &str, kind: &str) -> Option<String> {
    let mut target = None;
    let _ = scan(rels, |t| {
        if t.local() == "Relationship" && target.is_none() && t.attribute("Type").is_some_and(|ty| ty.ends_with(kind)) {
            target = t.attribute("Target");
        }
    });
    target.map(|t| part_name(&t))
}

/// The original file with `edits` made in its sheets. Every part that no edit touches is copied byte for byte.
///
/// # Errors
/// [`Unpatchable`] when a change cannot be made into the file as it is: the caller saves a copy from the model instead.
pub fn patch(original: &[u8], edits: &[Edit]) -> Result<Vec<u8>, Unpatchable> {
    patch_with(original, edits, &[])
}

/// [`patch`], and cells that look another way: a cell format is added to the style sheet for each (`crate::xlsx_style`).
///
/// # Errors
/// [`Unpatchable`] when a change cannot be made into the file as it is.
pub fn patch_with(original: &[u8], edits: &[Edit], restyles: &[Restyle]) -> Result<Vec<u8>, Unpatchable> {
    patch_all(original, edits, restyles, &[])
}

/// [`patch_with`], and the sizes of columns and rows, the merged cells, the frozen panes and the grid lines of sheets (`crate::xlsx_layout`).
///
/// # Errors
/// [`Unpatchable`] when a change cannot be made into the file as it is.
pub fn patch_all(original: &[u8], edits: &[Edit], restyles: &[Restyle], layouts: &[Layout]) -> Result<Vec<u8>, Unpatchable> {
    let info = patch::listing(original).map_err(|_| Unpatchable::NoWorkbook)?;
    let workbook = read_part(original, "xl/workbook.xml", 64 << 20).ok_or(Unpatchable::NoWorkbook)?;
    let rels = read_part(original, "xl/_rels/workbook.xml.rels", 64 << 20).unwrap_or_default();
    let (workbook, rels) = (String::from_utf8(workbook).map_err(|_| Unpatchable::NoWorkbook)?, String::from_utf8_lossy(&rels).into_owned());
    let mut patch = Patch::default();
    let mut formulas_changed = false;
    // the style sheet is read only when a cell looks another way
    let styles_part = related_part(&rels, "/styles").unwrap_or_else(|| "xl/styles.xml".to_string());
    // a workbook with no style sheet gets the one that Excel writes, and the content type and relationship it needs
    let styles_missing = !restyles.is_empty() && !info.has(&styles_part);
    let mut book = if restyles.is_empty() {
        None
    } else if styles_missing {
        Some(StyleBook::open(&xlsx::default_styles())?)
    } else {
        let bytes = read_part(original, &styles_part, 16 << 20).ok_or_else(|| Unpatchable::Malformed("the style sheet cannot be read".into()))?;
        let xml = String::from_utf8(bytes).map_err(|_| Unpatchable::Malformed("the style sheet is no UTF-8".into()))?;
        // the schema makes fonts, fills and cell formats optional: the ones a file leaves out are added when a look needs a format
        Some(StyleBook::open(&xlsx::with_cell_format_collections(&xml).unwrap_or(xml))?)
    };
    let mut sheets: Vec<&str> = edits.iter().map(|e| e.sheet.as_str()).chain(restyles.iter().map(|r| r.sheet.as_str())).chain(layouts.iter().map(|l| l.sheet.as_str())).collect();
    sheets.sort_unstable();
    sheets.dedup();
    for name in sheets {
        let part = sheet_part(&workbook, &rels, name).ok_or_else(|| Unpatchable::NoSheet(name.to_string()))?;
        let bytes = read_part(original, &part, 256 << 20).ok_or_else(|| Unpatchable::NoSheet(name.to_string()))?;
        let xml = String::from_utf8(bytes).map_err(|_| Unpatchable::Malformed(format!("{part} is no UTF-8")))?;
        let mine: Vec<&Edit> = edits.iter().filter(|e| e.sheet == name).collect();
        let looks: Vec<&Restyle> = restyles.iter().filter(|r| r.sheet == name).collect();
        let mut text = xml;
        if !mine.is_empty() || !looks.is_empty() {
            let (patched, formulas, max) = patch_sheet(&text, name, &mine, &looks, book.as_mut())?;
            formulas_changed |= formulas;
            text = widen_dimension(&patched, max);
        }
        for layout in layouts.iter().filter(|l| l.sheet == name) {
            if !layout.hidden_rows.is_empty() && stores_filter(original, &part, &text) {
                return Err(Unpatchable::FilterConditions(name.to_string()));
            }
            text = xlsx_layout::apply(&text, layout)?;
        }
        patch.set(&part, text.into_bytes(), &info);
    }
    if let Some(new_styles) = book.as_ref().and_then(StyleBook::finish) {
        patch.set(&styles_part, new_styles.into_bytes(), &info);
        if styles_missing {
            register_styles(original, &info, &rels, &styles_part, &mut patch)?;
        }
    }
    if formulas_changed && info.has("xl/calcChain.xml") {
        drop_calc_chain(original, &info, &mut patch);
    }
    patch::apply(original, &patch).map_err(Unpatchable::Malformed)
}

/// Whether the sheet `part` (its text is `xml`) stores the conditions of a filter, in the sheet itself or in a table of it. A filter that has
/// none is only the buttons in the header: the rows it hides are rows of their own.
fn stores_filter(original: &[u8], part: &str, xml: &str) -> bool {
    let has_conditions = |text: &str| {
        let mut found = false;
        let _ = scan(text, |t| found |= t.local() == "filterColumn");
        found
    };
    if has_conditions(xml) {
        return true;
    }
    let dir = xlsx::folder(part);
    let file = part.rsplit('/').next().unwrap_or(part);
    let rels_part = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
    let Some(rels) = read_part(original, &rels_part, 16 << 20).and_then(|bytes| String::from_utf8(bytes).ok()) else { return false };
    let mut tables: Vec<String> = Vec::new();
    let _ = scan(&rels, |t| {
        if t.local() == "Relationship" && t.attribute("Type").is_some_and(|kind| kind.ends_with("/table")) {
            if let Some(target) = t.attribute("Target") {
                tables.push(xlsx::resolve(dir, &target));
            }
        }
    });
    tables.iter().any(|table| read_part(original, table, 16 << 20).and_then(|bytes| String::from_utf8(bytes).ok()).is_some_and(|text| has_conditions(&text)))
}

/// The content type of a style sheet, and the relationship from the workbook to it.
const STYLES_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";
const STYLES_RELATIONSHIP: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";

/// Makes the style sheet `part`, which the patch adds to a workbook that had none, a part of the package: its content type in
/// `[Content_Types].xml` and, when the workbook names no style sheet, a relationship from the workbook.
fn register_styles(original: &[u8], info: &Package, rels: &str, part: &str, patch: &mut Patch) -> Result<(), Unpatchable> {
    let text_of = |name: &str| read_part(original, name, 16 << 20).and_then(|bytes| String::from_utf8(bytes).ok());
    let types = text_of("[Content_Types].xml").ok_or_else(|| Unpatchable::Malformed("the file has no content types".into()))?;
    let name = format!("/{part}");
    if !types.contains(&format!("PartName=\"{name}\"")) {
        let end = types.rfind("</Types>").ok_or_else(|| Unpatchable::Malformed("the content types are not closed".into()))?;
        let entry = format!("<Override PartName=\"{name}\" ContentType=\"{STYLES_CONTENT_TYPE}\"/>");
        patch.set("[Content_Types].xml", format!("{}{entry}{}", &types[..end], &types[end..]).into_bytes(), info);
    }
    if related_part(rels, "/styles").is_none() {
        let end = rels.rfind("</Relationships>").ok_or_else(|| Unpatchable::Malformed("the workbook has no relationships".into()))?;
        let id = (1..).map(|n| format!("rId{n}")).find(|id| !rels.contains(&format!("Id=\"{id}\""))).unwrap_or_default();
        let target = part.strip_prefix("xl/").unwrap_or(part);
        let entry = format!("<Relationship Id=\"{id}\" Type=\"{STYLES_RELATIONSHIP}\" Target=\"{target}\"/>");
        patch.set("xl/_rels/workbook.xml.rels", format!("{}{entry}{}", &rels[..end], &rels[end..]).into_bytes(), info);
    }
    Ok(())
}

/// Leaves the calculation chain out, with its content type and its relationship.
fn drop_calc_chain(original: &[u8], info: &Package, patch: &mut Patch) {
    patch.remove("xl/calcChain.xml");
    for (part, tag, key) in [("[Content_Types].xml", "Override", "PartName"), ("xl/_rels/workbook.xml.rels", "Relationship", "Target")] {
        let Some(bytes) = read_part(original, part, 16 << 20) else { continue };
        let Ok(text) = String::from_utf8(bytes) else { continue };
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let _ = scan(&text, |t| {
            if t.local() == tag && t.attribute(key).is_some_and(|v| v.ends_with("calcChain.xml")) {
                ranges.push((t.start, t.end));
            }
        });
        if ranges.is_empty() {
            continue;
        }
        let mut out = text.clone();
        for (start, end) in ranges.into_iter().rev() {
            out.replace_range(start..end, "");
        }
        patch.set(part, out.into_bytes(), info);
    }
}

#[cfg(test)]
#[path = "xlsx_patch_test.rs"]
mod xlsx_patch_test;

#[cfg(test)]
#[path = "xlsx_patch_styles_test.rs"]
mod xlsx_patch_styles_test;

#[cfg(test)]
#[path = "xlsx_patch_filter_test.rs"]
mod xlsx_patch_filter_test;
