//! The flow blocks of `flow.rs` as the document the shared rich-text editor edits (a `RichTextDoc`),
//! and back. One document gives one caret across the slides, one selection, one undo history.
//!
//! - A rule is a `Rule` block; the title a `Heading(1)`, a column heading a `Heading(2)`; a paragraph or
//!   a bullet of a slide is a `Paragraph` or a `Bullet(level)`.
//! - A directive line (`<!-- layout: two-content -->`) and the start of the second column
//!   (`<!-- column -->`) are paragraphs of one italic run: the person edits them as text, and a paragraph
//!   that reads so is a directive again.
//! - An object is the editor's own image block, `src` = `azshow:<element id>` (`:free` after it for an
//!   element that stands where its frame says) and `alt` = the kind and what the element is. The editor
//!   draws the picture when the app gave it one under that `src` and a dashed box with the `alt` else; it
//!   keeps the block as one unit (undo, copy and paste move it).
//! - What the editor can make that a slide has no place for comes back as text: a numbered or check item is a
//!   bullet, a block of code a paragraph; a table, a page break and a picture that is none of the deck's
//!   are left out. A paragraph that is only `---` (or `***`, `___`) is a rule: typing it splits the slide.

use azul::{
    str::String as AzString,
    widgets::{RichAlign, RichBlock, RichBlockKind, RichFont, RichFormats, RichImage, RichRun, RichTextDoc},
};

use crate::{
    flow::{directive_text, is_rule_text, parse_directive_text, FlowBlock},
    model::{ObjectKind, Paragraph},
    text::{model_align, rich_align, runs_from_rich, runs_to_rich, MAX_LEVEL},
};

/// The start of the `src` of an object's block.
pub const OBJECT_SCHEME: &str = "azshow:";

/// What the paragraph that starts the second column says.
pub const COLUMN_TEXT: &str = "<!-- column -->";

/// The `src` of the block of element `element`.
#[must_use]
pub fn object_src(element: u64, free: bool) -> String {
    if free {
        format!("{OBJECT_SCHEME}{element}:free")
    } else {
        format!("{OBJECT_SCHEME}{element}")
    }
}

/// The element and whether it is free, from the `src` of a block; `None` for a picture of any other kind.
#[must_use]
pub fn parse_object_src(src: &str) -> Option<(u64, bool)> {
    let rest = src.strip_prefix(OBJECT_SCHEME)?;
    let (number, free) = match rest.strip_suffix(":free") {
        Some(number) => (number, true),
        None => (rest, false),
    };
    Some((number.parse().ok()?, free))
}

/// What the block of an object says of it: `word` is the kind in the window's language ("Picture"), `detail` the
/// file name, the chart title, the size of the table.
#[must_use]
pub fn object_alt(word: &str, detail: &str) -> String {
    if detail.is_empty() {
        word.to_string()
    } else {
        format!("{word}: {detail}")
    }
}

fn italic_paragraph(text: &str) -> RichBlock {
    let run = RichRun {
        text: AzString::from(text),
        link: azul::option::OptionString::None,
        formats: RichFormats {
            bold: false,
            italic: true,
            underline: false,
            strike: false,
            code: false,
        },
        font: RichFont::create(),
    };
    RichBlock {
        kind: RichBlockKind::Paragraph,
        runs: vec![run].into(),
        align: RichAlign::Left,
        quote_depth: 0,
    }
}

fn paragraph_block(kind: RichBlockKind, paragraph: &Paragraph) -> RichBlock {
    RichBlock {
        kind,
        runs: runs_to_rich(&paragraph.runs).into(),
        align: rich_align(paragraph.align),
        quote_depth: 0,
    }
}

/// The flow blocks as the editor's document. `words` says the kind of an object in the window's language.
#[must_use]
pub fn to_rich(blocks: &[FlowBlock], words: &dyn Fn(Option<ObjectKind>) -> String) -> RichTextDoc {
    let rich: Vec<RichBlock> = blocks
        .iter()
        .map(|block| match block {
            FlowBlock::Rule => RichBlock {
                kind: RichBlockKind::Rule,
                runs: Vec::<RichRun>::new().into(),
                align: RichAlign::Left,
                quote_depth: 0,
            },
            FlowBlock::Directive { key, value } => italic_paragraph(&directive_text(key, value)),
            FlowBlock::Column => italic_paragraph(COLUMN_TEXT),
            FlowBlock::Heading { level, paragraph } => paragraph_block(RichBlockKind::Heading((*level).clamp(1, 2)), paragraph),
            FlowBlock::Text(paragraph) => paragraph_block(
                if paragraph.bullet {
                    RichBlockKind::Bullet(paragraph.level.min(MAX_LEVEL))
                } else {
                    RichBlockKind::Paragraph
                },
                paragraph,
            ),
            FlowBlock::Object { element, kind, free, detail } => RichBlock {
                kind: RichBlockKind::Image(RichImage {
                    src: AzString::from(object_src(*element, *free)),
                    alt: AzString::from(object_alt(&words(*kind), detail)),
                }),
                runs: Vec::<RichRun>::new().into(),
                align: RichAlign::Left,
                quote_depth: 0,
            },
        })
        .collect();
    RichTextDoc::create_from_blocks(rich)
}

/// The text of a block: its runs one after the other.
fn text_of(block: &RichBlock) -> String {
    block.runs.as_ref().iter().map(|r| r.text.as_str()).collect()
}

/// The paragraph a block of text is.
fn paragraph_of(block: &RichBlock, bullet: bool, level: u8) -> Paragraph {
    Paragraph {
        runs: runs_from_rich(block.runs.as_ref()),
        align: model_align(block.align),
        bullet,
        level: level.min(MAX_LEVEL),
    }
}

/// The editor's document back as flow blocks. A block that stands for an object keeps the kind and the detail
/// empty (the deck knows them); [`crate::flow::sync`] needs the element's id only.
#[must_use]
pub fn from_rich(doc: &RichTextDoc) -> Vec<FlowBlock> {
    let mut out = Vec::new();
    for block in doc.blocks.as_ref() {
        match &block.kind {
            RichBlockKind::Rule => out.push(FlowBlock::Rule),
            RichBlockKind::Heading(level) => out.push(FlowBlock::Heading {
                level: if *level <= 1 { 1 } else { 2 },
                paragraph: paragraph_of(block, false, 0),
            }),
            RichBlockKind::Bullet(level) | RichBlockKind::Numbered(level) => {
                out.push(FlowBlock::Text(paragraph_of(block, true, *level)));
            }
            RichBlockKind::Check(check) => out.push(FlowBlock::Text(paragraph_of(block, true, check.indent))),
            RichBlockKind::Paragraph | RichBlockKind::Code(_) => {
                let text = text_of(block);
                if is_rule_text(&text) {
                    out.push(FlowBlock::Rule);
                } else if text.trim() == COLUMN_TEXT {
                    out.push(FlowBlock::Column);
                } else if let Some((key, value)) = parse_directive_text(&text) {
                    out.push(FlowBlock::Directive { key, value });
                } else {
                    out.push(FlowBlock::Text(paragraph_of(block, false, 0)));
                }
            }
            RichBlockKind::Image(image) => {
                if let Some((element, free)) = parse_object_src(image.src.as_str()) {
                    out.push(FlowBlock::Object {
                        element,
                        kind: None,
                        free,
                        detail: String::new(),
                    });
                }
            }
            RichBlockKind::PageBreak | RichBlockKind::Table(_) => {}
        }
    }
    out
}

#[cfg(test)]
#[path = "flow_doc_test.rs"]
mod flow_doc_test;
