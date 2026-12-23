//! A rich text (azul's `RichTextDoc`, which AzWriter, AzNotes and AzMail edit) as the document azlin-doc-sync merges, and
//! back; and the places of carets in the two.
//!
//! The text is one sequence, `body`: the characters, and a mark where a block begins. What a block is stands in its
//! fields, what a run looks like in the attributes of its characters. A field or an attribute that says "as always"
//! is not there, so that two people's documents without it are the same. A table is a grid whose cells hold text.

use std::{collections::BTreeMap, sync::Arc};

use azlin_together::doc_sync::{Attrs, Block, Grid, Kind, Name, Node, Owner, Piece, Place, Value};
use azul::{
    css::ColorU,
    option::{OptionColorU, OptionString},
    str::String as AzString,
    vec::{RichBlockVec, RichRunVec, RichTableRowVec, StringVec, U32Vec},
    widgets::{RichAlign, RichBlock, RichBlockKind, RichCheck, RichFont, RichFormats, RichImage, RichRun, RichTable, RichTableRow, RichTextDoc},
};

/// The name of the sequence.
const BODY: &str = "body";
const TABLE: &str = "table";
const CELL: &str = "text";
/// The attributes this version writes; one of a newer version stays as it is.
pub static ATTRIBUTES: [&str; 10] = ["bold", "italic", "underline", "strike", "code", "link", "font", "size", "color", "mark"];

/// The longest address of a link, name of a font, and value of a block (the address of a picture, its description) that a step can hold.
const LINK_MAX: usize = 1_500;
const FONT_MAX: usize = 200;
const FIELD_MAX: usize = 32_000;

/// A text that is a value, and not one whose letters are merged; what a step cannot hold is left out ([`too_long`]).
fn words(text: &str, most: usize) -> Value {
    if text.len() > most { Value::Null } else { Value::text(text) }
}

/// What in the document is longer than others can get it: it is not in what they see.
#[must_use]
pub fn too_long(doc: &RichTextDoc) -> Vec<String> {
    let mut out = Vec::new();
    let mut look = |text: &str, most: usize| {
        if text.len() > most {
            out.push(text.to_string());
        }
    };
    for b in doc.blocks.as_ref() {
        match &b.kind {
            RichBlockKind::Image(i) => {
                look(i.src.as_str(), FIELD_MAX);
                look(i.alt.as_str(), FIELD_MAX);
            }
            RichBlockKind::Code(language) => look(language.as_str(), FIELD_MAX),
            RichBlockKind::Table(t) => {
                for list in [&t.column_widths, &t.row_heights] {
                    look(numbers_text(list).as_str(), FIELD_MAX);
                }
            }
            RichBlockKind::Paragraph
            | RichBlockKind::Heading(_)
            | RichBlockKind::Bullet(_)
            | RichBlockKind::Numbered(_)
            | RichBlockKind::Check(_)
            | RichBlockKind::Rule
            | RichBlockKind::PageBreak => {}
        }
        for run in b.runs.as_ref() {
            for (text, most) in [(&run.link, LINK_MAX), (&run.font.family, FONT_MAX)] {
                if let OptionString::Some(text) = text {
                    look(text.as_str(), most);
                }
            }
        }
    }
    out
}

/// The place of the text.
#[must_use]
pub fn body() -> Place {
    Place::new(Owner::Root, Kind::Text, BODY)
}

fn color(value: &OptionColorU) -> Value {
    match value {
        OptionColorU::Some(c) => Value::Int(i64::from(u32::from_be_bytes([c.r, c.g, c.b, c.a]))),
        OptionColorU::None => Value::Null,
    }
}

fn color_back(value: Option<&Value>) -> OptionColorU {
    let Some(Value::Int(n)) = value else { return OptionColorU::None };
    let Ok(n) = u32::try_from(*n) else { return OptionColorU::None };
    let [r, g, b, a] = n.to_be_bytes();
    OptionColorU::Some(ColorU { r, g, b, a })
}

fn attrs(run: &RichRun) -> Attrs {
    let mut out: BTreeMap<Name, Value> = BTreeMap::new();
    let f = &run.formats;
    for (name, on) in [("bold", f.bold), ("italic", f.italic), ("underline", f.underline), ("strike", f.strike), ("code", f.code)] {
        if on {
            out.insert(Arc::from(name), Value::Bool(true));
        }
    }
    let mut put = |name: &str, value: Value| {
        if value != Value::Null {
            out.insert(Arc::from(name), value);
        }
    };
    let text = |value: &OptionString, most: usize| match value {
        OptionString::Some(text) => words(text.as_str(), most),
        OptionString::None => Value::Null,
    };
    put("link", text(&run.link, LINK_MAX));
    put("font", text(&run.font.family, FONT_MAX));
    put("size", if run.font.half_points == 0 { Value::Null } else { Value::Int(i64::from(run.font.half_points)) });
    put("color", color(&run.font.color));
    put("mark", color(&run.font.highlight));
    Arc::new(out)
}

fn text_of(value: Option<&Value>) -> OptionString {
    match value.and_then(Value::as_text) {
        Some(text) => OptionString::Some(AzString::from(text)),
        None => OptionString::None,
    }
}

fn run(piece: &Piece) -> RichRun {
    let on = |name: &str| piece.attrs.get(name) == Some(&Value::Bool(true));
    let size = match piece.attrs.get("size") {
        Some(Value::Int(n)) => u16::try_from(*n).unwrap_or(0),
        _ => 0,
    };
    RichRun {
        text: AzString::from(piece.text.as_str()),
        link: text_of(piece.attrs.get("link")),
        formats: RichFormats {
            bold: on("bold"),
            italic: on("italic"),
            underline: on("underline"),
            strike: on("strike"),
            code: on("code"),
        },
        font: RichFont {
            family: text_of(piece.attrs.get("font")),
            half_points: size,
            color: color_back(piece.attrs.get("color")),
            highlight: color_back(piece.attrs.get("mark")),
        },
    }
}

fn numbers_text(list: &U32Vec) -> String {
    list.as_ref().iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

fn numbers(list: &U32Vec) -> Value {
    let text = numbers_text(list);
    if text.is_empty() { Value::Null } else { words(&text, FIELD_MAX) }
}

fn numbers_back(value: Option<&Value>) -> U32Vec {
    let list = value.and_then(Value::as_text).unwrap_or_default().split(',').filter_map(|n| n.parse().ok()).collect::<Vec<u32>>();
    U32Vec::from_vec(list)
}

fn block(b: &RichBlock) -> Block {
    let int = |n: u8| if n == 0 { Value::Null } else { Value::Int(i64::from(n)) };
    let bit = |on: bool| if on { Value::Bool(true) } else { Value::Null };
    let (mut level, mut checked, mut language, mut alt, mut header) = (Value::Null, Value::Null, Value::Null, Value::Null, Value::Null);
    let (mut widths, mut heights) = (Value::Null, Value::Null);
    let mut grid = None;
    let kind = match &b.kind {
        RichBlockKind::Paragraph => Value::Null,
        RichBlockKind::Heading(n) => {
            level = int(*n);
            Value::text("heading")
        }
        RichBlockKind::Bullet(n) => {
            level = int(*n);
            Value::text("bullet")
        }
        RichBlockKind::Numbered(n) => {
            level = int(*n);
            Value::text("numbered")
        }
        RichBlockKind::Check(c) => {
            (level, checked) = (int(c.indent), bit(c.checked));
            Value::text("check")
        }
        RichBlockKind::Code(l) => {
            language = if l.as_str().is_empty() { Value::Null } else { words(l.as_str(), FIELD_MAX) };
            Value::text("code")
        }
        RichBlockKind::Rule => Value::text("rule"),
        RichBlockKind::PageBreak => Value::text("page"),
        RichBlockKind::Image(i) => {
            (language, alt) = (words(i.src.as_str(), FIELD_MAX), words(i.alt.as_str(), FIELD_MAX));
            Value::text("image")
        }
        RichBlockKind::Table(t) => {
            (header, widths, heights) = (bit(t.has_header), numbers(&t.column_widths), numbers(&t.row_heights));
            let rows = t.rows.as_ref();
            let cols = rows.iter().map(|r| r.cells.as_ref().len()).max().unwrap_or(0);
            let mut cells = BTreeMap::new();
            for (y, row) in (0u64..).zip(rows) {
                for (x, cell) in (0u64..).zip(row.cells.as_ref()) {
                    if !cell.as_str().is_empty() {
                        cells.insert((y, x), Node::default().with_text(CELL, vec![Block::plain(cell.as_str())]));
                    }
                }
            }
            grid = Some(Grid { rows: Some(rows.len() as u64), cols: Some(cols as u64), cells });
            Value::text("table")
        }
    };
    let align = match b.align {
        RichAlign::Left => Value::Null,
        RichAlign::Center => Value::text("center"),
        RichAlign::Right => Value::text("right"),
        RichAlign::Justify => Value::text("justify"),
    };
    let pieces = b.runs.as_ref().iter().filter(|r| !r.text.as_str().is_empty());
    let pieces = pieces.map(|r| Piece { text: r.text.as_str().to_string(), attrs: attrs(r) }).collect();
    let mut out = Block { pieces, ..Block::default() };
    for (name, value) in [
        ("kind", kind),
        ("level", level),
        ("checked", checked),
        ("source", language),
        ("alt", alt),
        ("header", header),
        ("widths", widths),
        ("heights", heights),
        ("align", align),
        ("quote", int(b.quote_depth)),
    ] {
        // (Named also when it says nothing: a field that is not named stays as it was.)
        out = out.with(name, value);
    }
    if let Some(grid) = grid {
        out.node = out.node.with_grid(TABLE, grid);
    }
    out
}

fn block_back(b: &Block) -> RichBlock {
    let field = |name: &str| b.node.fields.get(name);
    let small = |name: &str| match field(name) {
        Some(Value::Int(n)) => u8::try_from(*n).unwrap_or(0),
        _ => 0,
    };
    let on = |name: &str| field(name) == Some(&Value::Bool(true));
    let text = |name: &str| AzString::from(field(name).and_then(Value::as_text).unwrap_or_default());
    let kind = match field("kind").and_then(Value::as_text) {
        Some("heading") => RichBlockKind::Heading(small("level").clamp(1, 6)),
        Some("bullet") => RichBlockKind::Bullet(small("level")),
        Some("numbered") => RichBlockKind::Numbered(small("level")),
        Some("check") => RichBlockKind::Check(RichCheck { indent: small("level"), checked: on("checked") }),
        Some("code") => RichBlockKind::Code(text("source")),
        Some("rule") => RichBlockKind::Rule,
        Some("page") => RichBlockKind::PageBreak,
        Some("image") => RichBlockKind::Image(RichImage { src: text("source"), alt: text("alt") }),
        Some("table") => {
            let grid = b.node.grids.get(TABLE).cloned().unwrap_or_default();
            // (What somebody sends is no reason to make a million cells.)
            let (rows, cols) = (grid.rows.unwrap_or(0).min(10_000), grid.cols.unwrap_or(0).min(1_000));
            let (rows, cols) = if rows * cols > 200_000 { (200_000 / cols.max(1), cols) } else { (rows, cols) };
            let cell = |y: u64, x: u64| {
                let blocks = grid.cells.get(&(y, x)).and_then(|n| n.texts.get(CELL));
                AzString::from(blocks.into_iter().flatten().map(Block::text).collect::<Vec<_>>().join("\n"))
            };
            let row = |y| RichTableRow { cells: StringVec::from_vec((0..cols).map(|x| cell(y, x)).collect()) };
            RichBlockKind::Table(RichTable {
                rows: RichTableRowVec::from_vec((0..rows).map(row).collect()),
                has_header: on("header"),
                column_widths: numbers_back(field("widths")),
                row_heights: numbers_back(field("heights")),
            })
        }
        _ => RichBlockKind::Paragraph,
    };
    RichBlock {
        kind,
        runs: RichRunVec::from_vec(b.pieces.iter().filter(|p| !p.text.is_empty()).map(run).collect()),
        align: match field("align").and_then(Value::as_text) {
            Some("center") => RichAlign::Center,
            Some("right") => RichAlign::Right,
            Some("justify") => RichAlign::Justify,
            _ => RichAlign::Left,
        },
        quote_depth: small("quote"),
    }
}

/// Whether a block shows no text of its own: then text that ended up in it (somebody typed there while somebody else made it a
/// line or a table) stands in a paragraph behind it.
pub(crate) fn is_without_text(kind: &RichBlockKind) -> bool {
    matches!(kind, RichBlockKind::Rule | RichBlockKind::PageBreak | RichBlockKind::Image(_) | RichBlockKind::Table(_))
}

/// The document for the merge.
#[must_use]
pub fn to_node(doc: &RichTextDoc) -> Node {
    Node::default().with_text(BODY, doc.blocks.as_ref().iter().map(block).collect())
}

/// The document for the editor, and for each of its blocks where its text begins in the sequence.
#[derive(Clone, Debug)]
pub struct Shown {
    pub doc: RichTextDoc,
    /// Place of the first character, and the text.
    starts: Vec<(u64, String)>,
}

/// What the merge has, as the editor shows it.
#[must_use]
pub fn from_node(node: &Node) -> Shown {
    let (mut blocks, mut starts, mut at) = (Vec::new(), Vec::new(), 0u64);
    for b in node.texts.get(BODY).into_iter().flatten() {
        // The mark of the block counts as one character; text before the first mark has none.
        at += u64::from(b.id.is_some());
        let mut shown = block_back(b);
        let text = b.text();
        let len = text.chars().count() as u64;
        if is_without_text(&shown.kind) {
            let runs = std::mem::replace(&mut shown.runs, RichRunVec::from_vec(Vec::new()));
            blocks.push(shown);
            starts.push((at, String::new()));
            if !text.is_empty() {
                blocks.push(RichBlock { runs, ..RichBlock::default() });
                starts.push((at, text));
            }
        } else {
            blocks.push(shown);
            starts.push((at, text));
        }
        at += len;
    }
    let mut doc = RichTextDoc::create();
    if blocks.is_empty() {
        starts.push((0, String::new()));
    } else {
        doc.blocks = RichBlockVec::from_vec(blocks);
    }
    Shown { doc, starts }
}

impl Shown {
    /// The block and the byte in its text of a place in the sequence.
    #[must_use]
    pub fn at(&self, place: u64) -> (u32, u32) {
        let block = self.starts.iter().rposition(|(start, _)| *start <= place).unwrap_or(0);
        let Some((start, text)) = self.starts.get(block) else { return (0, 0) };
        let chars = usize::try_from(place.saturating_sub(*start)).unwrap_or(usize::MAX);
        let byte = text.char_indices().nth(chars).map_or(text.len(), |(at, _)| at);
        (u32::try_from(block).unwrap_or(0), u32::try_from(byte).unwrap_or(0))
    }

    /// The place in the sequence of a byte in the text of a block.
    #[must_use]
    pub fn place(&self, block: u32, byte: u32) -> u64 {
        let Some((start, text)) = self.starts.get(block as usize).or(self.starts.last()) else { return 0 };
        start + text.char_indices().take_while(|(at, _)| *at < byte as usize).count() as u64
    }
}

#[cfg(test)]
#[path = "rich_test.rs"]
mod rich_test;
