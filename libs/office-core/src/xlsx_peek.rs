//! The first picture of a workbook: the cells, the saved values and the styles of one sheet, read without an engine.
//!
//! A workbook carries the value Excel calculated next to every formula. A spreadsheet engine has to parse the whole workbook, build
//! its model and calculate it before it can show a cell, and for a large workbook that takes seconds or minutes. [`Peek::open`] reads
//! only what a screen needs: the sheet list, the style sheet, the shared strings and the XML of the sheet that is shown. It answers a
//! window of rows and columns ([`Peek::window`]) from the saved values, in milliseconds, so the app can draw the workbook at once
//! while the engine loads it in the background.
//!
//! What it does not do: it calculates nothing, so a formula without a saved value is an empty cell; it knows no theme colors and no
//! borders; and it reads at most [`SHEET_PEEK_BYTES`] of the sheet and [`STRINGS_PEEK_BYTES`] of the shared strings, so the first
//! picture of a sheet larger than that shows what fits ([`Peek::truncated`]).

use std::io::Cursor;

use zip::ZipArchive;

use crate::{
    package::Refusal,
    xlsx_book::{book_info, part_text, BookInfo},
    xml_lite::{attr, attr_f64, attr_on, attr_text, attr_u32, inner_text, next_tag, plain, unescape},
};

/// The most bytes of the shown sheet's XML the first picture reads.
pub const SHEET_PEEK_BYTES: u64 = 48 << 20;

/// The most bytes of the shared strings the first picture reads.
pub const STRINGS_PEEK_BYTES: u64 = 24 << 20;

/// The most shared strings the first picture keeps.
pub const MAX_STRINGS: usize = 1_000_000;

/// The most bytes of the style sheet the first picture reads.
const STYLES_PEEK_BYTES: u64 = 8 << 20;

/// What a cell shows.
#[derive(Clone, Debug, PartialEq)]
pub enum PeekValue {
    Empty,
    Number(f64),
    Text(String),
    Boolean(bool),
    /// An error value as Excel writes it (`#DIV/0!`).
    Error(String),
}

/// How a cell is aligned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PeekAlign {
    #[default]
    General,
    Left,
    Center,
    Right,
    Justify,
}

/// How a cell looks: one entry of the style sheet's cell formats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeekStyle {
    /// The number format's id; a custom one has its code in `num_fmt`.
    pub num_fmt_id: u32,
    pub num_fmt: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub font_size: Option<f32>,
    /// `#RRGGBB`.
    pub font_color: Option<String>,
    /// `#RRGGBB`, a solid fill.
    pub fill: Option<String>,
    pub align: PeekAlign,
    pub wrap: bool,
}

/// One cell of a window. Rows and columns count from 1.
#[derive(Clone, Debug, PartialEq)]
pub struct PeekCell {
    pub row: u32,
    pub column: u32,
    pub value: PeekValue,
    /// The formula's text without `=`; `None` for a constant and for a shared formula's follower (Excel stores its text once).
    pub formula: Option<String>,
    /// An index into [`Peek::styles`].
    pub style: u32,
}

/// A window of the sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub cells: Vec<PeekCell>,
    /// The rows of the window with a height of their own, in px; 0 for a hidden row.
    pub row_heights: Vec<(u32, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
struct ColumnSpec {
    min: u32,
    max: u32,
    px: f64,
    hidden: bool,
}

/// The first look at one sheet of a workbook.
#[derive(Clone, Debug)]
pub struct Peek {
    pub info: BookInfo,
    /// The index of the sheet this peek reads.
    pub shown: usize,
    /// The cell formats of the style sheet.
    pub styles: Vec<PeekStyle>,
    /// Frozen (rows, columns).
    pub frozen: (u32, u32),
    pub grid_lines: bool,
    /// Merged areas as (first row, first column, last row, last column).
    pub merges: Vec<(u32, u32, u32, u32)>,
    /// The last row and column the sheet says it holds.
    pub extent: (u32, u32),
    /// The sheet or its strings were longer than the first picture reads.
    pub truncated: bool,
    /// `1` when the workbook counts dates from 1904.
    pub date1904: bool,
    strings: Vec<String>,
    xml: String,
    data: (usize, usize),
    rows: Vec<(u32, usize)>,
    columns: Vec<ColumnSpec>,
    default_column_px: f64,
    default_row_px: f64,
}

/// An Excel column width in characters as px: the width of the digit `0` is 7 px, and the cell adds 5 px of padding.
fn width_px(chars: f64) -> f64 {
    (chars * 7.0 + 5.0).round()
}

/// px of a height in points.
fn points_px(points: f64) -> f64 {
    (points * 96.0 / 72.0).round()
}

/// The column and the row of `A1`, `$B$7`, `AA10`.
#[must_use]
pub fn parse_a1(reference: &str) -> Option<(u32, u32)> {
    let mut column: u32 = 0;
    let mut letters = 0;
    let mut rest = reference.trim_start_matches('$');
    for c in rest.chars() {
        if c.is_ascii_alphabetic() {
            column = column.checked_mul(26)?.checked_add(u32::from(c.to_ascii_uppercase()) - u32::from(b'A') + 1)?;
            letters += 1;
        } else {
            break;
        }
    }
    if letters == 0 || letters > 3 {
        return None;
    }
    rest = rest[letters..].trim_start_matches('$');
    let row: u32 = rest.parse().ok()?;
    (row >= 1).then_some((column, row))
}

/// `#RRGGBB` of the `rgb` attribute of a color tag (`FF336699` or `336699`).
fn rgb_of(tag: &str) -> Option<String> {
    let rgb = attr(tag, "rgb")?;
    let digits = rgb.get(rgb.len().checked_sub(6)?..)?;
    digits.chars().all(|c| c.is_ascii_hexdigit()).then(|| format!("#{}", digits.to_ascii_uppercase()))
}

/// The inner texts of the elements `name` inside `xml`, each with its start tag.
fn elements<'a>(xml: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(tag) = next_tag(xml, at) {
        at = tag.end;
        if tag.name != name || tag.closing {
            continue;
        }
        if tag.empty {
            out.push((tag.text, ""));
            continue;
        }
        let close = format!("</{name}>");
        let inner_end = xml[tag.end..].find(&close).map_or(xml.len(), |i| tag.end + i);
        out.push((tag.text, &xml[tag.end..inner_end]));
        at = (inner_end + close.len()).min(xml.len());
    }
    out
}

/// The text between `<name ...>` and `</name>`.
fn section<'a>(xml: &'a str, name: &str) -> &'a str {
    let mut at = 0;
    while let Some(tag) = next_tag(xml, at) {
        at = tag.end;
        if tag.name == name && !tag.closing {
            return inner_text(xml, &tag).unwrap_or("");
        }
    }
    ""
}

/// The cell formats of a style sheet.
fn parse_styles(xml: &str) -> Vec<PeekStyle> {
    let custom: Vec<(u32, String)> = elements(section(xml, "numFmts"), "numFmt")
        .into_iter()
        .filter_map(|(tag, _)| Some((attr_u32(tag, "numFmtId")?, attr_text(tag, "formatCode")?)))
        .collect();
    let fonts: Vec<PeekStyle> = elements(section(xml, "fonts"), "font")
        .into_iter()
        .map(|(_, inner)| {
            let mut style = PeekStyle::default();
            let mut at = 0;
            while let Some(tag) = next_tag(inner, at) {
                at = tag.end;
                if tag.closing {
                    continue;
                }
                let on = |t: &str| attr(t, "val").is_none_or(|v| !matches!(v, "0" | "false"));
                match tag.name {
                    "b" => style.bold = on(tag.text),
                    "i" => style.italic = on(tag.text),
                    "strike" => style.strike = on(tag.text),
                    "u" => style.underline = attr(tag.text, "val").is_none_or(|v| v != "none"),
                    "sz" => style.font_size = attr_f64(tag.text, "val").map(|v| v as f32),
                    "color" => style.font_color = rgb_of(tag.text),
                    _ => {}
                }
            }
            style
        })
        .collect();
    let fills: Vec<Option<String>> = elements(section(xml, "fills"), "fill")
        .into_iter()
        .map(|(_, inner)| {
            let pattern = elements(inner, "patternFill").into_iter().next()?;
            if attr(pattern.0, "patternType") != Some("solid") {
                return None;
            }
            elements(pattern.1, "fgColor").into_iter().find_map(|(tag, _)| rgb_of(tag))
        })
        .collect();
    elements(section(xml, "cellXfs"), "xf")
        .into_iter()
        .map(|(tag, inner)| {
            let font = attr_u32(tag, "fontId").and_then(|i| fonts.get(i as usize)).cloned().unwrap_or_default();
            let num_fmt_id = attr_u32(tag, "numFmtId").unwrap_or(0);
            let align_tag = elements(inner, "alignment").into_iter().next().map(|(t, _)| t);
            PeekStyle {
                num_fmt_id,
                num_fmt: custom.iter().find(|(id, _)| *id == num_fmt_id).map(|(_, code)| code.clone()),
                fill: attr_u32(tag, "fillId").and_then(|i| fills.get(i as usize)).cloned().flatten(),
                align: match align_tag.and_then(|t| attr(t, "horizontal")) {
                    Some("left") => PeekAlign::Left,
                    Some("center" | "centerContinuous") => PeekAlign::Center,
                    Some("right") => PeekAlign::Right,
                    Some("justify") => PeekAlign::Justify,
                    _ => PeekAlign::General,
                },
                wrap: align_tag.is_some_and(|t| attr_on(t, "wrapText")),
                ..font
            }
        })
        .collect()
}

/// The shared strings, in order, up to the first picture's limits. The second value is true when they were cut.
fn parse_strings(xml: &str, cut_by_cap: bool) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut at = 0;
    let mut cut = cut_by_cap;
    while let Some(tag) = next_tag(xml, at) {
        at = tag.end;
        if tag.name != "si" || tag.closing {
            continue;
        }
        if out.len() >= MAX_STRINGS {
            cut = true;
            break;
        }
        if tag.empty {
            out.push(String::new());
            continue;
        }
        let Some(end) = xml[tag.end..].find("</si>") else {
            // the text ended inside this string: it is not whole, and neither is what comes after
            cut = true;
            break;
        };
        let inner = &xml[tag.end..tag.end + end];
        out.push(string_of(inner));
        at = tag.end + end + 5;
    }
    (out, cut)
}

/// The text of one shared string: its `<t>` runs, without phonetic runs (`<rPh>`).
fn string_of(inner: &str) -> String {
    let mut text = String::new();
    let mut at = 0;
    let mut phonetic = false;
    while let Some(tag) = next_tag(inner, at) {
        at = tag.end;
        match (tag.name, tag.closing) {
            ("rPh", false) => phonetic = !tag.empty,
            ("rPh", true) => phonetic = false,
            ("t", false) if !phonetic && !tag.empty => {
                if let Some(end) = inner[tag.end..].find("</t>") {
                    text.push_str(&unescape(&inner[tag.end..tag.end + end]));
                    at = tag.end + end + 4;
                }
            }
            _ => {}
        }
    }
    text
}

impl Peek {
    /// Reads the first look at `bytes`, showing the sheet `sheet` (the one the workbook was saved on when `None`).
    ///
    /// # Errors
    /// [`Refusal::NotAZip`] for bytes that are no zip, [`Refusal::Unreadable`] for a package without a workbook part or a sheet part
    /// for the sheet asked for.
    pub fn open(bytes: &[u8], sheet: Option<usize>) -> Result<Self, Refusal> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Refusal::NotAZip)?;
        let info = book_info(&mut zip)?;
        let shown = sheet.filter(|s| *s < info.sheets.len()).unwrap_or_else(|| info.first_shown());
        let part = info.sheets.get(shown).map(|s| s.part.clone()).filter(|p| !p.is_empty()).ok_or_else(|| Refusal::Unreadable(String::from("no sheet")))?;
        let styles = part_text(&mut zip, "xl/styles.xml", STYLES_PEEK_BYTES).map(|x| parse_styles(&x)).unwrap_or_default();
        let (strings, strings_cut) = match part_text(&mut zip, "xl/sharedStrings.xml", STRINGS_PEEK_BYTES) {
            Some(text) => {
                let at_cap = text.len() as u64 >= STRINGS_PEEK_BYTES;
                parse_strings(&text, at_cap)
            }
            None => (Vec::new(), false),
        };
        let xml = part_text(&mut zip, &part, SHEET_PEEK_BYTES).ok_or_else(|| Refusal::Unreadable(part.clone()))?;
        let sheet_cut = xml.len() as u64 >= SHEET_PEEK_BYTES;
        let date1904 = info.date1904;
        let mut peek = Self {
            info,
            shown,
            styles,
            frozen: (0, 0),
            grid_lines: true,
            merges: Vec::new(),
            extent: (0, 0),
            truncated: strings_cut || sheet_cut,
            date1904,
            strings,
            xml,
            data: (0, 0),
            rows: Vec::new(),
            columns: Vec::new(),
            default_column_px: 90.0,
            default_row_px: 25.0,
        };
        peek.read_head_and_tail();
        peek.index_rows();
        Ok(peek)
    }

    /// The frozen panes, the columns, the merged areas and the extent: the parts of the sheet outside `<sheetData>`.
    fn read_head_and_tail(&mut self) {
        let xml = std::mem::take(&mut self.xml);
        let data_start = xml.find("<sheetData").and_then(|i| xml[i..].find('>').map(|e| i + e + 1)).unwrap_or(xml.len());
        let data_end = xml[data_start..].find("</sheetData>").map_or(xml.len(), |i| data_start + i);
        self.data = (data_start, data_end);
        let mut regions: Vec<&str> = vec![&xml[..data_start.min(xml.len())]];
        if data_end < xml.len() {
            regions.push(&xml[data_end..]);
        }
        for region in regions {
            let mut at = 0;
            while let Some(tag) = next_tag(region, at) {
                at = tag.end;
                if tag.closing {
                    continue;
                }
                match tag.name {
                    "dimension" => {
                        let last = attr(tag.text, "ref").and_then(|r| r.rsplit(':').next()).and_then(parse_a1);
                        if let Some((column, row)) = last {
                            self.extent = (row, column);
                        }
                    }
                    "sheetFormatPr" => {
                        if let Some(points) = attr_f64(tag.text, "defaultRowHeight") {
                            self.default_row_px = points_px(points).max(1.0);
                        }
                        if let Some(chars) = attr_f64(tag.text, "defaultColWidth") {
                            self.default_column_px = width_px(chars);
                        }
                    }
                    "sheetView" => self.grid_lines = attr(tag.text, "showGridLines").is_none_or(|v| !matches!(v, "0" | "false")),
                    "pane" if attr(tag.text, "state").is_some_and(|s| s.starts_with("frozen")) => {
                        self.frozen = (attr_u32(tag.text, "ySplit").unwrap_or(0), attr_u32(tag.text, "xSplit").unwrap_or(0));
                    }
                    "col" => {
                        if let (Some(min), Some(max)) = (attr_u32(tag.text, "min"), attr_u32(tag.text, "max")) {
                            let px = attr_f64(tag.text, "width").map_or(self.default_column_px, width_px);
                            if self.columns.len() < 20_000 {
                                self.columns.push(ColumnSpec { min, max, px, hidden: attr_on(tag.text, "hidden") });
                            }
                        }
                    }
                    "mergeCell" => {
                        let cells = attr(tag.text, "ref").and_then(|r| {
                            let (a, b) = r.split_once(':')?;
                            Some((parse_a1(a)?, parse_a1(b)?))
                        });
                        if let (Some(((c1, r1), (c2, r2))), true) = (cells, self.merges.len() < 50_000) {
                            self.merges.push((r1, c1, r2, c2));
                        }
                    }
                    _ => {}
                }
            }
        }
        self.xml = xml;
    }

    /// Where each row starts in the sheet's XML.
    fn index_rows(&mut self) {
        let (start, end) = self.data;
        let region = &self.xml[start.min(self.xml.len())..end.min(self.xml.len())];
        let mut rows: Vec<(u32, usize)> = Vec::new();
        let mut at = 0;
        let mut previous = 0u32;
        while let Some(i) = region[at..].find("<row") {
            let open = at + i;
            let after = region[open + 4..].chars().next();
            let Some(close) = region[open..].find('>').map(|c| open + c) else {
                break;
            };
            at = close + 1;
            if !matches!(after, Some(' ' | '>' | '/' | '\t' | '\n' | '\r')) {
                continue;
            }
            let number = attr_u32(&region[open..=close], "r").unwrap_or_else(|| previous.saturating_add(1));
            previous = number;
            rows.push((number, start + open));
        }
        if let Some((last, _)) = rows.last() {
            self.extent.0 = self.extent.0.max(*last);
        }
        self.rows = rows;
    }

    /// The width of a column in px.
    #[must_use]
    pub fn column_px(&self, column: u32) -> f64 {
        match self.columns.iter().find(|c| c.min <= column && column <= c.max) {
            Some(c) if c.hidden => 0.0,
            Some(c) => c.px,
            None => self.default_column_px,
        }
    }

    /// The height of a row in px when it has none of its own.
    #[must_use]
    pub fn default_row_px(&self) -> f64 {
        self.default_row_px
    }

    /// The cells of rows `first_row..=last_row` and columns `first_column..=last_column` (counting from 1).
    #[must_use]
    pub fn window(&self, rows: (u32, u32), columns: (u32, u32)) -> Window {
        let mut window = Window::default();
        let first = self.rows.partition_point(|(r, _)| *r < rows.0);
        for (index, (row, start)) in self.rows.iter().enumerate().skip(first) {
            if *row > rows.1 {
                break;
            }
            let end = self.rows.get(index + 1).map_or(self.data.1, |(_, next)| *next).min(self.xml.len());
            let Some(text) = self.xml.get(*start..end) else {
                continue;
            };
            self.read_row(*row, text, columns, &mut window);
        }
        window
    }

    fn read_row(&self, row: u32, text: &str, columns: (u32, u32), window: &mut Window) {
        let Some(open) = next_tag(text, 0) else {
            return;
        };
        if attr_on(open.text, "hidden") {
            window.row_heights.push((row, 0.0));
        } else if let Some(points) = attr_f64(open.text, "ht") {
            window.row_heights.push((row, points_px(points)));
        }
        if open.empty {
            return;
        }
        let mut at = open.end;
        let mut column = 0u32;
        while let Some(tag) = next_tag(text, at) {
            at = tag.end;
            if tag.name != "c" || tag.closing {
                continue;
            }
            column = attr(tag.text, "r").and_then(parse_a1).map_or_else(|| column.saturating_add(1), |(c, _)| c);
            let inner = if tag.empty {
                ""
            } else {
                let end = text[tag.end..].find("</c>").map_or(text.len(), |i| tag.end + i);
                at = (end + 4).min(text.len());
                &text[tag.end..end]
            };
            if column < columns.0 || column > columns.1 {
                continue;
            }
            let style = attr_u32(tag.text, "s").unwrap_or(0);
            let cell = self.read_cell(row, column, style, attr(tag.text, "t").unwrap_or("n"), inner);
            if cell.value != PeekValue::Empty || cell.formula.is_some() || cell.style != 0 {
                window.cells.push(cell);
            }
        }
    }

    fn read_cell(&self, row: u32, column: u32, style: u32, kind: &str, inner: &str) -> PeekCell {
        let mut formula = None;
        let mut raw: Option<String> = None;
        let mut inline: Option<String> = None;
        let mut at = 0;
        while let Some(tag) = next_tag(inner, at) {
            at = tag.end;
            if tag.closing || tag.empty {
                continue;
            }
            match tag.name {
                "f" => {
                    if let Some(end) = inner[tag.end..].find("</f>") {
                        let text = unescape(&inner[tag.end..tag.end + end]).into_owned();
                        if !text.is_empty() {
                            formula = Some(text);
                        }
                        at = tag.end + end + 4;
                    }
                }
                "v" => {
                    if let Some(end) = inner[tag.end..].find("</v>") {
                        raw = Some(unescape(&inner[tag.end..tag.end + end]).into_owned());
                        at = tag.end + end + 4;
                    }
                }
                "is" => {
                    if let Some(end) = inner[tag.end..].find("</is>") {
                        inline = Some(plain(&inner[tag.end..tag.end + end]));
                        at = tag.end + end + 5;
                    }
                }
                _ => {}
            }
        }
        let value = match (kind, raw, inline) {
            ("inlineStr", _, Some(text)) => PeekValue::Text(text),
            ("s", Some(index), _) => index.trim().parse::<usize>().ok().and_then(|i| self.strings.get(i)).map_or(PeekValue::Empty, |s| PeekValue::Text(s.clone())),
            ("str" | "d", Some(text), _) => PeekValue::Text(text),
            ("b", Some(v), _) => PeekValue::Boolean(v.trim() == "1" || v.trim().eq_ignore_ascii_case("true")),
            ("e", Some(text), _) => PeekValue::Error(text),
            (_, Some(v), _) => v.trim().parse::<f64>().map_or(PeekValue::Empty, PeekValue::Number),
            _ => PeekValue::Empty,
        };
        let style = if (style as usize) < self.styles.len() { style } else { 0 };
        PeekCell { row, column, value, formula, style }
    }
}

#[cfg(test)]
#[path = "xlsx_peek_test.rs"]
mod xlsx_peek_test;
