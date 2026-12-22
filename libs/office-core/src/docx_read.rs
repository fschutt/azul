//! Word files read into the small document model of [`crate::docx`].
//!
//! The package is checked first, for size, entries and bombs ([`crate::package::open`]). Then `office_oxide` reads it into its
//! intermediate representation, and this module maps that: headings, paragraphs and their runs, lists with their levels, tables of
//! text, pictures, rules and page breaks. The model has no place for notes, comments, headers, text boxes, charts and equations. They are
//! not read. [`crate::report`] counts them from the package, so the person is told.
//!
//! A run keeps a font or a size only where it differs from the body of the document. The body is the font and size most characters
//! have. A document in Calibri 11 is not frozen into Calibri 11 in the editor, and a heading takes the editor's heading look.

use std::io::Cursor;

use office_oxide::{
    format::DocumentFormat,
    ir::{self, Element, InlineContent, ParagraphAlignment, UnderlineStyle},
    options::ParseOptions,
    Document as OfficeDocument,
};

use crate::{
    docx::{sniff_image, Align, Block, Document, Image, Kind, Run, Table},
    package::{self, Kind as PackageKind, Limits, Refusal},
    report::{self, Report},
};

/// A Word file read: the document and what the file has that the document does not.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub document: Document,
    pub report: Report,
    /// How many blocks came after [`MAX_BLOCKS`] and were left out.
    pub blocks_cut: usize,
}

/// The most blocks one file opens as. A book of a thousand pages has about thirty thousand paragraphs.
pub const MAX_BLOCKS: usize = 100_000;

/// The memory `office_oxide` may use for one file: enough for a book, below what a phone can spare.
const MEMORY_BYTES: u64 = 512 << 20;

/// What `office_oxide` is asked for: the text as it stands, no deleted or hidden text, and a memory limit.
pub(crate) fn parse_options() -> ParseOptions {
    let mut options = ParseOptions::default();
    options.include_deleted_text = false;
    options.include_hidden_text = false;
    // the limit names are the library's own; a name it does not know is an error that costs nothing here
    let _ = options.set_option("memory_bytes", MEMORY_BYTES);
    options
}

/// The fonts that are monospace: a run in one is inline code.
const MONOSPACE: [&str; 12] = [
    "courier", "courier new", "consolas", "menlo", "monaco", "lucida console", "source code pro", "dejavu sans mono", "liberation mono", "fira code", "cascadia code", "sf mono",
];

/// Reads the Word file at `bytes` under `limits`.
///
/// # Errors
/// A [`Refusal`] when the file is no Word package, is over a limit, or cannot be read at all.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Read, Refusal> {
    let package = package::open(bytes, limits)?.expect(PackageKind::Docx)?;
    let report = report::docx(bytes, &package, &[]);
    let options = parse_options();
    // A panic of the reader on a file it did not expect is a refusal where the build unwinds (tests, the e2e profile). The shipped
    // profile aborts on a panic: there the reader is only as safe as it is tested (`flipped_and_cut_files_never_panic`).
    let ir = std::panic::catch_unwind(|| {
        OfficeDocument::from_reader_with(Cursor::new(bytes.to_vec()), DocumentFormat::Docx, &options)
            .map(|opened| opened.to_ir())
            .map_err(|e| e.to_string())
    })
    .map_err(|_| Refusal::Unreadable("the reader stopped on this file".to_string()))?
    .map_err(Refusal::Unreadable)?;
    let (document, blocks_cut) = convert(&ir);
    Ok(Read { document, report, blocks_cut })
}

/// Where the cells of a row stand in the columns of the editor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RowPlaces {
    /// The first column of each cell.
    pub(crate) first: Vec<usize>,
    /// The columns a cell of a row above goes on in: the column, and which cell it is (row, number).
    pub(crate) above: Vec<(usize, (usize, usize))>,
    /// How many columns the row has.
    pub(crate) width: usize,
}

/// The columns of a table's cells. `rows`: how wide and how many rows high each cell is, without the cells another one covers. The columns a wide
/// cell covers are empty, and so are the ones below a high cell.
pub(crate) fn places_of(rows: &[Vec<(usize, usize)>]) -> Vec<RowPlaces> {
    // where a cell of a row above goes on: its column, how many rows it still covers, how wide it is, which cell it is
    let mut down: Vec<(usize, usize, usize, (usize, usize))> = Vec::new();
    let mut out = Vec::with_capacity(rows.len());
    for (r, row) in rows.iter().enumerate() {
        let mut places = RowPlaces::default();
        let mut below = Vec::new();
        let mut covered = |places: &mut RowPlaces| {
            while let Some(from_above) = down.iter_mut().find(|d| d.1 > 0 && d.0 == places.width) {
                from_above.1 -= 1;
                places.above.push((places.width, from_above.3));
                places.width += from_above.2;
            }
        };
        for (n, &(span, height)) in row.iter().enumerate() {
            covered(&mut places);
            if height > 1 {
                below.push((places.width, height - 1, span, (r, n)));
            }
            places.first.push(places.width);
            places.width += span;
        }
        covered(&mut places);
        down.retain(|d| d.1 > 0);
        down.extend(below);
        out.push(places);
    }
    out
}

/// The most columns a cell is taken to cover.
pub(crate) const MAX_SPAN: usize = 64;

/// The rows of a table as the editor holds them: one text for each column ([`places_of`]).
fn rows_of(t: &ir::Table) -> Vec<Vec<String>> {
    let sizes: Vec<Vec<(usize, usize)>> = t
        .rows
        .iter()
        .map(|row| row.cells.iter().map(|c| (usize::try_from(c.col_span).unwrap_or(1).clamp(1, MAX_SPAN), usize::try_from(c.row_span).unwrap_or(1))).collect())
        .collect();
    places_of(&sizes)
        .into_iter()
        .zip(&t.rows)
        .map(|(places, row)| {
            let mut cells = vec![String::new(); places.width];
            for (first, cell) in places.first.into_iter().zip(&row.cells) {
                cells[first] = plain_text(&cell.content);
            }
            cells
        })
        .collect()
}

/// The font and the size most of the text is in: the document's body, which the runs do not repeat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Body {
    family: Option<String>,
    size: u32,
}

fn body_of(sections: &[ir::Section]) -> Body {
    let mut families: Vec<(Option<String>, usize)> = Vec::new();
    let mut sizes: Vec<(u32, usize)> = Vec::new();
    fn tally<T: PartialEq>(list: &mut Vec<(T, usize)>, key: T, weight: usize) {
        match list.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += weight,
            None => list.push((key, weight)),
        }
    }
    fn walk(elements: &[Element], families: &mut Vec<(Option<String>, usize)>, sizes: &mut Vec<(u32, usize)>) {
        for element in elements {
            match element {
                Element::Paragraph(p) => {
                    for c in &p.content {
                        if let InlineContent::Text(t) = c {
                            let weight = t.text.chars().count();
                            tally(families, t.font_name.clone(), weight);
                            tally(sizes, t.font_size_half_pt.unwrap_or(0), weight);
                        }
                    }
                }
                Element::List(l) => walk_list(l, families, sizes),
                _ => {}
            }
        }
    }
    fn walk_list(list: &ir::List, families: &mut Vec<(Option<String>, usize)>, sizes: &mut Vec<(u32, usize)>) {
        for item in &list.items {
            walk(&item.content, families, sizes);
            if let Some(nested) = &item.nested {
                walk_list(nested, families, sizes);
            }
        }
    }
    for section in sections {
        walk(&section.elements, &mut families, &mut sizes);
    }
    Body {
        family: families.into_iter().max_by_key(|(_, n)| *n).and_then(|(f, _)| f),
        size: sizes.into_iter().max_by_key(|(_, n)| *n).map_or(0, |(s, _)| s),
    }
}

fn is_monospace(font: &str) -> bool {
    let f = font.to_ascii_lowercase();
    MONOSPACE.iter().any(|m| f == *m || f.starts_with(&format!("{m} ")))
}

fn align_of(a: Option<&ParagraphAlignment>) -> Align {
    match a {
        Some(ParagraphAlignment::Center) => Align::Center,
        Some(ParagraphAlignment::Right) => Align::Right,
        Some(ParagraphAlignment::Justify | ParagraphAlignment::Distribute) => Align::Justify,
        _ => Align::Left,
    }
}

/// The runs of an inline content: the formats the model has, the font and the size where they differ from the body's.
fn runs_of(content: &[InlineContent], body: &Body, keep_look: bool) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut push = |run: Run| match out.last_mut() {
        Some(last) if last.same_look(&run) => last.text.push_str(&run.text),
        _ => out.push(run),
    };
    for c in content {
        match c {
            InlineContent::Text(t) if !t.text.is_empty() => {
                let mono = t.font_name.as_deref().is_some_and(is_monospace);
                let family = t.font_name.clone().filter(|f| !f.is_empty() && !mono && keep_look && body.family.as_deref() != Some(f.as_str()));
                let size = t.font_size_half_pt.filter(|s| keep_look && *s != body.size).map_or(0, |s| u16::try_from(s.min(u32::from(u16::MAX))).unwrap_or(0));
                push(Run {
                    text: t.text.clone(),
                    bold: t.bold,
                    italic: t.italic,
                    underline: t.underline.as_ref().is_some_and(|u| !matches!(u, UnderlineStyle::None)),
                    strike: t.strikethrough,
                    code: mono,
                    link: t.hyperlink.clone().filter(|l| !l.is_empty()),
                    family,
                    half_points: size,
                    color: t.color.filter(|c| *c != [0, 0, 0]),
                    highlight: t.highlight,
                });
            }
            InlineContent::LineBreak => push(Run::plain("\n")),
            _ => {}
        }
    }
    // a line break is a character of the run before it, as the editor keeps it
    let mut merged: Vec<Run> = Vec::with_capacity(out.len());
    for run in out {
        match merged.last_mut() {
            Some(last) if run.text == "\n" => last.text.push('\n'),
            _ => merged.push(run),
        }
    }
    merged
}

fn plain_text(elements: &[Element]) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    for element in elements {
        match element {
            Element::Paragraph(p) => paragraphs.push(p.content.iter().map(inline_text).collect()),
            Element::Heading(h) => paragraphs.push(h.content.iter().map(inline_text).collect()),
            Element::List(l) => {
                for item in &l.items {
                    let text = plain_text(&item.content);
                    if !text.is_empty() {
                        paragraphs.push(text);
                    }
                    let below = item.nested.as_ref().map(|list| plain_text(&[Element::List(list.clone())])).unwrap_or_default();
                    if !below.is_empty() {
                        paragraphs.push(below);
                    }
                }
            }
            _ => {}
        }
    }
    paragraphs.join("\n")
}

fn inline_text(c: &InlineContent) -> String {
    match c {
        InlineContent::Text(t) => t.text.clone(),
        InlineContent::LineBreak => "\n".to_string(),
        _ => String::new(),
    }
}

struct Converter<'a> {
    out: Document,
    body: &'a Body,
    /// The blocks left out because the document was full.
    cut: usize,
}

impl Converter<'_> {
    fn full(&self) -> bool {
        self.out.blocks.len() >= MAX_BLOCKS
    }

    fn block(&mut self, kind: Kind, runs: Vec<Run>, align: Align, quote_depth: u8) {
        if self.full() {
            self.cut += 1;
            return;
        }
        self.out.blocks.push(Block { kind, runs, align, quote_depth });
    }

    fn element(&mut self, element: &Element) {
        match element {
            Element::Heading(h) => {
                if h.page_break_before {
                    self.block(Kind::PageBreak, Vec::new(), Align::Left, 0);
                }
                let runs = runs_of(&h.content, self.body, false);
                if !runs.is_empty() {
                    self.block(Kind::Heading(h.level.clamp(1, 6)), runs, align_of(h.alignment.as_ref()), 0);
                }
            }
            Element::Paragraph(p) => self.paragraph(p),
            Element::List(l) => self.list(l, l.level.min(8)),
            Element::Table(t) => {
                let rows = rows_of(t);
                if !rows.is_empty() {
                    let header = t.rows.first().is_some_and(|r| r.is_header);
                    self.block(Kind::Table(Table { rows, header }), Vec::new(), Align::Left, 0);
                }
            }
            Element::Image(image) => self.image(image),
            Element::ThematicBreak => self.block(Kind::Rule, Vec::new(), Align::Left, 0),
            Element::PageBreak => self.block(Kind::PageBreak, Vec::new(), Align::Left, 0),
            Element::CodeBlock(c) if !c.content.is_empty() => {
                self.block(Kind::Code, vec![Run::plain(&c.content)], Align::Left, 0);
            }
            _ => {}
        }
    }

    fn paragraph(&mut self, p: &ir::Paragraph) {
        if p.page_break_before {
            self.block(Kind::PageBreak, Vec::new(), Align::Left, 0);
        }
        let style = p.style.as_deref().unwrap_or("").to_ascii_lowercase();
        let heading = match p.outline_level {
            Some(level) if level < 6 => Some(level + 1),
            _ => match style.as_str() {
                "title" => Some(1),
                s => s.strip_prefix("heading").and_then(|n| n.trim().parse::<u8>().ok()).filter(|n| (1..=6).contains(n)),
            },
        };
        let code = style.contains("code") || style.contains("preformatted");
        let quote = u8::from(style.contains("quote") || style == "block text");
        let runs = runs_of(&p.content, self.body, heading.is_none());
        if runs.iter().all(|r| r.text.trim().is_empty()) {
            // an empty paragraph is spacing in Word; the editor spaces its blocks itself
            return;
        }
        let align = align_of(p.alignment.as_ref());
        match (heading, code) {
            (Some(level), _) => self.block(Kind::Heading(level), runs, align, 0),
            (None, true) => self.block(Kind::Code, runs, Align::Left, quote),
            (None, false) => self.block(Kind::Paragraph, runs, align, quote),
        }
    }

    fn list(&mut self, list: &ir::List, level: u8) {
        for item in &list.items {
            let mut first = true;
            for element in &item.content {
                match element {
                    Element::Paragraph(p) if first => {
                        first = false;
                        let runs = runs_of(&p.content, self.body, true);
                        let kind = if list.ordered { Kind::Numbered(level) } else { Kind::Bullet(level) };
                        self.block(kind, runs, align_of(p.alignment.as_ref()), 0);
                    }
                    other => {
                        first = false;
                        self.element(other);
                    }
                }
            }
            if let Some(nested) = &item.nested {
                self.list(nested, (level + 1).min(8));
            }
        }
    }

    fn image(&mut self, image: &ir::Image) {
        if self.full() {
            self.cut += 1;
            return;
        }
        let Some(bytes) = image.data.as_ref() else {
            return;
        };
        let Some((format, w, h)) = sniff_image(bytes) else {
            return;
        };
        let to_px = |emu: Option<u64>, fallback: u32| emu.map_or(fallback, |e| u32::try_from((e / 9_525).max(1)).unwrap_or(fallback));
        let (width_px, height_px) = (to_px(image.display_width_emu, w), to_px(image.display_height_emu, h));
        self.out.images.push(Image { bytes: bytes.clone(), format });
        let alt = image.alt_text.clone().unwrap_or_default();
        let index = self.out.images.len() - 1;
        self.block(Kind::Image { index, alt, width_px, height_px }, Vec::new(), Align::Left, 0);
    }
}

fn convert(ir: &ir::DocumentIR) -> (Document, usize) {
    let body = body_of(&ir.sections);
    let mut c = Converter { out: Document { title: ir.metadata.title.clone().unwrap_or_default(), ..Document::default() }, body: &body, cut: 0 };
    for section in &ir.sections {
        for element in &section.elements {
            c.element(element);
        }
    }
    (c.out, c.cut)
}

#[cfg(test)]
#[path = "docx_read_test.rs"]
mod docx_read_test;
