//! The edge to Word: the editor's `RichTextDoc` and the neutral `azoffice::docx::Document`, both ways.
//!
//! `azoffice` reads and writes the `.docx` file. This module only maps. Every block kind, run format, font, color, link, alignment,
//! quote depth, table and picture of the editor has a place in the Word model, and the other way round. A document that goes out and
//! comes back is the same document (`office_test.rs` shows it). What Word has and the editor has not is named by `azoffice::report`.

use azoffice::docx as w;
use azul::{
    css::ColorU,
    option::{OptionColorU, OptionString},
    str::String as AzString,
    widgets::{
        RichAlign, RichBlock, RichBlockKind, RichCheck, RichFont, RichFormats, RichImage, RichRun, RichTable, RichTableRow, RichTextDoc,
    },
};

/// A picture of a Word file: the name the editor's image block uses as its `src`, and the file's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub src: String,
    pub bytes: Vec<u8>,
}

fn color_out(color: &OptionColorU) -> Option<[u8; 3]> {
    (*color).into_option().map(|c| [c.r, c.g, c.b])
}

fn color_in(color: Option<[u8; 3]>) -> OptionColorU {
    match color {
        Some([r, g, b]) => OptionColorU::Some(ColorU { r, g, b, a: 255 }),
        None => OptionColorU::None,
    }
}

fn text_out(text: &OptionString) -> Option<String> {
    text.clone().into_option().map(|t| t.as_str().to_string())
}

fn align_out(align: RichAlign) -> w::Align {
    match align {
        RichAlign::Left => w::Align::Left,
        RichAlign::Center => w::Align::Center,
        RichAlign::Right => w::Align::Right,
        RichAlign::Justify => w::Align::Justify,
    }
}

fn align_in(align: w::Align) -> RichAlign {
    match align {
        w::Align::Left => RichAlign::Left,
        w::Align::Center => RichAlign::Center,
        w::Align::Right => RichAlign::Right,
        w::Align::Justify => RichAlign::Justify,
    }
}

pub(crate) fn run_out(run: &RichRun) -> w::Run {
    w::Run {
        text: run.text.as_str().to_string(),
        bold: run.formats.bold,
        italic: run.formats.italic,
        underline: run.formats.underline,
        strike: run.formats.strike,
        code: run.formats.code,
        link: text_out(&run.link).filter(|l| !l.is_empty()),
        family: text_out(&run.font.family).filter(|f| !f.is_empty()),
        half_points: run.font.half_points,
        color: color_out(&run.font.color),
        highlight: color_out(&run.font.highlight),
    }
}

fn run_in(run: &w::Run) -> RichRun {
    let formats = RichFormats { bold: run.bold, italic: run.italic, underline: run.underline, strike: run.strike, code: run.code };
    let font = RichFont {
        family: match &run.family {
            Some(f) => OptionString::Some(AzString::from(f.as_str())),
            None => OptionString::None,
        },
        half_points: run.half_points,
        color: color_in(run.color),
        highlight: color_in(run.highlight),
    };
    let mut out = RichRun::plain(run.text.as_str()).with_formats(formats).with_font(font);
    if let Some(link) = run.link.as_deref().filter(|l| !l.is_empty()) {
        out = out.with_link(AzString::from(link));
    }
    out
}

/// The document as a Word model. `picture` gives the bytes of a picture block's `src` (`None`: the app has no such file, the block
/// becomes its alternative text).
#[must_use]
pub fn to_office(doc: &RichTextDoc, title: &str, modified_unix: u64, picture: &dyn Fn(&str) -> Option<Vec<u8>>) -> w::Document {
    let mut out = w::Document { title: title.to_string(), modified_unix, ..w::Document::default() };
    for block in doc.blocks.as_slice() {
        let runs: Vec<w::Run> = block.runs.as_slice().iter().map(run_out).collect();
        let kind = match &block.kind {
            RichBlockKind::Paragraph => w::Kind::Paragraph,
            RichBlockKind::Heading(level) => w::Kind::Heading((*level).clamp(1, 6)),
            RichBlockKind::Bullet(level) => w::Kind::Bullet(*level),
            RichBlockKind::Numbered(level) => w::Kind::Numbered(*level),
            RichBlockKind::Check(check) => w::Kind::Check { indent: check.indent, checked: check.checked },
            RichBlockKind::Code(_) => w::Kind::Code,
            RichBlockKind::Rule => w::Kind::Rule,
            RichBlockKind::PageBreak => w::Kind::PageBreak,
            RichBlockKind::Image(image) => {
                let known = picture(image.src.as_str()).and_then(|bytes| w::sniff_image(&bytes).map(|(format, width_px, height_px)| (bytes, format, width_px, height_px)));
                match known {
                    Some((bytes, format, width_px, height_px)) => {
                        out.images.push(w::Image { bytes, format });
                        w::Kind::Image { index: out.images.len() - 1, alt: image.alt.as_str().to_string(), width_px, height_px }
                    }
                    None => {
                        // a picture the app cannot give: its words stay
                        let alt = image.alt.as_str();
                        let text = if alt.is_empty() { image.src.as_str() } else { alt };
                        out.blocks.push(w::Block::paragraph(text));
                        continue;
                    }
                }
            }
            RichBlockKind::Table(table) => w::Kind::Table(w::Table {
                rows: table.rows.as_slice().iter().map(|row| row.cells.as_slice().iter().map(|cell| cell.as_str().to_string()).collect()).collect(),
                header: table.has_header,
            }),
        };
        out.blocks.push(w::Block { kind, runs, align: align_out(block.align), quote_depth: block.quote_depth });
    }
    out
}

/// The pictures of a Word model, named as the image blocks of the editor name them.
#[must_use]
pub fn pictures_of(doc: &w::Document) -> Vec<Picture> {
    doc.images
        .iter()
        .enumerate()
        .map(|(i, image)| Picture { src: format!("media/image{}.{}", i + 1, image.format.extension()), bytes: image.bytes.clone() })
        .collect()
}

/// The editor's block of one block of a Word model; `None` for a table without rows, which the editor has no block for.
/// `pictures` is what [`pictures_of`] gave for the model the block is of.
#[must_use]
pub fn block_in(block: &w::Block, pictures: &[Picture]) -> Option<RichBlock> {
    let runs: Vec<RichRun> = block.runs.iter().filter(|r| !r.text.is_empty()).map(run_in).collect();
    let kind = match &block.kind {
        w::Kind::Paragraph => RichBlockKind::Paragraph,
        w::Kind::Heading(level) => RichBlockKind::Heading((*level).clamp(1, 6)),
        w::Kind::Bullet(level) => RichBlockKind::Bullet((*level).min(8)),
        w::Kind::Numbered(level) => RichBlockKind::Numbered((*level).min(8)),
        w::Kind::Check { indent, checked } => RichBlockKind::Check(RichCheck { indent: (*indent).min(8), checked: *checked }),
        w::Kind::Code => RichBlockKind::Code(AzString::from("")),
        w::Kind::Rule => RichBlockKind::Rule,
        w::Kind::PageBreak => RichBlockKind::PageBreak,
        w::Kind::Image { index, alt, .. } => match pictures.get(*index) {
            Some(p) => RichBlockKind::Image(RichImage { src: AzString::from(p.src.as_str()), alt: AzString::from(alt.as_str()) }),
            None => RichBlockKind::Paragraph,
        },
        w::Kind::Table(table) => {
            let rows: Vec<RichTableRow> = table.rows.iter().map(|row| RichTableRow::create(row.iter().map(|c| AzString::from(c.as_str())).collect::<Vec<_>>())).collect();
            if rows.is_empty() {
                return None;
            }
            RichBlockKind::Table(RichTable::create(rows, table.header))
        }
    };
    let text_less = matches!(kind, RichBlockKind::Rule | RichBlockKind::PageBreak | RichBlockKind::Image(_) | RichBlockKind::Table(_));
    let runs = if text_less { Vec::new() } else { runs };
    Some(RichBlock::create(kind, runs).with_align(align_in(block.align)).with_quote_depth(block.quote_depth))
}

/// The editor's document of `blocks`; a document of none is one empty paragraph, the caret's place.
#[must_use]
pub fn doc_of_blocks(mut blocks: Vec<RichBlock>) -> RichTextDoc {
    if blocks.is_empty() {
        blocks.push(RichBlock::create_paragraph(AzString::from("")));
    }
    RichTextDoc::create_from_blocks(blocks)
}

/// The editor's document of a Word model, and the pictures its image blocks name.
#[must_use]
pub fn from_office(doc: &w::Document) -> (RichTextDoc, Vec<Picture>) {
    let pictures = pictures_of(doc);
    let blocks: Vec<RichBlock> = doc.blocks.iter().filter_map(|block| block_in(block, &pictures)).collect();
    (doc_of_blocks(blocks), pictures)
}

#[cfg(test)]
#[path = "office_test.rs"]
mod office_test;
