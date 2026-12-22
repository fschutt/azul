//! The flow blocks of `flow.rs` as the document the shared rich-text editor edits (a `RichTextDoc`),
//! and back. One document gives one caret across the slides, one selection, one undo history.
//!
//! - A rule is a `Rule` block; the title a `Heading(1)`, a column heading a `Heading(2)`; a paragraph or
//!   a bullet of a slide is a `Paragraph` or a `Bullet(level)`.
//! - A setting of a slide (its layout, its section, its background ...) and the start of the second column are the
//!   editor's own image block as well, `src` = `azshow:set:<key>=<value>` and `azshow:column`: the app draws them as
//!   small labels in plain words, Backspace takes one away. A paragraph typed as the Markdown file writes them
//!   (`<!-- layout: two-content -->`) is a setting too.
//! - An object is the editor's own image block, `src` = `azshow:<element id>` (`:free` after it for an
//!   element that stands where its frame says) and `alt` = the kind and what the element is. The editor
//!   draws the picture when the app gave it one under that `src` and a dashed box with the `alt` else; it
//!   keeps the block as one unit (undo, copy and paste move it).
//! - What the editor can make that a slide has no place for comes back as text: a numbered or check item is a
//!   bullet, a block of code a paragraph; a table, a page break and a picture that is none of the deck's
//!   are left out. A paragraph that is only `---` (or `***`, `___`) is a rule: typing it splits the slide. One that is text of the deck
//!   already stays text ([`mark_of`]).

use azul::{
    option::OptionString,
    str::String as AzString,
    widgets::{RichAlign, RichBlock, RichBlockKind, RichImage, RichRun, RichTextDoc},
};

use crate::{
    flow::{directive_text, is_rule_text, parse_directive_text, FlowBlock},
    model::{ObjectKind, Paragraph},
    text::{model_align, rich_align, runs_from_rich, runs_to_rich, MAX_LEVEL},
};

/// The start of the `src` of an object's block.
pub const OBJECT_SCHEME: &str = "azshow:";

/// The start of the `src` of a setting's block, the key and the value of the setting after it (`azshow:set:layout=blank`).
const SETTING_SCHEME: &str = "azshow:set:";

/// The `src` of the block that starts the second column.
const COLUMN_SRC: &str = "azshow:column";

/// What a paragraph that starts the second column says when it is typed.
pub const COLUMN_TEXT: &str = "<!-- column -->";

/// The font a paragraph of the deck carries in the document when its text only looks like a mark (a line of `___` to sign on): it is the
/// document's own font, so nothing shows, and it says that the line is text. A line typed in the flow has no font of its own.
const LITERAL_FONT: &str = "Calmet UI";

/// What a paragraph of the document stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// The line between two slides.
    Rule,
    /// The start of the second column.
    Column,
    /// A line of the slide's settings.
    Setting(String, String),
    /// Text of the slide.
    Text,
}

/// Reads the text of a paragraph.
fn mark_of_text(text: &str) -> Mark {
    if is_rule_text(text) {
        Mark::Rule
    } else if text.trim() == COLUMN_TEXT {
        Mark::Column
    } else if let Some((key, value)) = parse_directive_text(text) {
        Mark::Setting(key, value)
    } else {
        Mark::Text
    }
}

/// Reads a block: a rule or a setting the editor holds as one, a paragraph typed as a mark, text (an object of the slide counts as text here).
#[must_use]
pub fn mark_of(block: &RichBlock) -> Mark {
    match &block.kind {
        RichBlockKind::Rule => Mark::Rule,
        RichBlockKind::Image(image) if image.src.as_str() == COLUMN_SRC => Mark::Column,
        RichBlockKind::Image(image) => {
            parse_setting_src(image.src.as_str()).map_or(Mark::Text, |(key, value)| Mark::Setting(key, value))
        }
        RichBlockKind::Paragraph | RichBlockKind::Code(_) => {
            let literal = block.runs.as_ref().iter().any(|r| {
                !r.text.as_str().is_empty() && matches!(&r.font.family, OptionString::Some(family) if family.as_str() == LITERAL_FONT)
            });
            if literal {
                Mark::Text
            } else {
                mark_of_text(&text_of(block))
            }
        }
        _ => Mark::Text,
    }
}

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

/// A block that is one unit for the editor and holds no text of its own.
fn unit_block(src: String, alt: String) -> RichBlock {
    RichBlock {
        kind: RichBlockKind::Image(RichImage { src: AzString::from(src), alt: AzString::from(alt) }),
        runs: Vec::<RichRun>::new().into(),
        align: RichAlign::Left,
        quote_depth: 0,
    }
}

/// The unit a paragraph typed or pasted as a setting (`<!-- section: Intro -->`) or as the column marker becomes; `None` for any other block.
#[must_use]
pub fn unit_of(block: &RichBlock) -> Option<RichBlock> {
    if !matches!(block.kind, RichBlockKind::Paragraph | RichBlockKind::Code(_)) {
        return None;
    }
    match mark_of(block) {
        Mark::Setting(key, value) => Some(setting_block(&key, &value)),
        Mark::Column => Some(column_block()),
        Mark::Rule | Mark::Text => None,
    }
}

fn setting_block(key: &str, value: &str) -> RichBlock {
    unit_block(format!("{SETTING_SCHEME}{key}={value}"), directive_text(key, value))
}

fn column_block() -> RichBlock {
    unit_block(COLUMN_SRC.to_string(), COLUMN_TEXT.to_string())
}

/// The key and the value of the setting a block with this `src` stands for.
fn parse_setting_src(src: &str) -> Option<(String, String)> {
    let (key, value) = src.strip_prefix(SETTING_SCHEME)?.split_once('=')?;
    (!key.is_empty()).then(|| (key.to_string(), value.to_string()))
}

fn paragraph_block(kind: RichBlockKind, paragraph: &Paragraph) -> RichBlock {
    RichBlock {
        kind,
        runs: runs_to_rich(&paragraph.runs).into(),
        align: rich_align(paragraph.align),
        quote_depth: 0,
    }
}

/// Marks the text of `block` as the deck's own ([`LITERAL_FONT`]).
fn literal(mut block: RichBlock) -> RichBlock {
    let mut runs: Vec<RichRun> = block.runs.as_ref().to_vec();
    for run in &mut runs {
        run.font.family = OptionString::Some(AzString::from(LITERAL_FONT));
    }
    block.runs = runs.into();
    block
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
            FlowBlock::Directive { key, value } => setting_block(key, value),
            FlowBlock::Column => column_block(),
            FlowBlock::Heading { level, paragraph } => paragraph_block(RichBlockKind::Heading((*level).clamp(1, 2)), paragraph),
            FlowBlock::Text(paragraph) if !paragraph.bullet && mark_of_text(&paragraph.text()) != Mark::Text => {
                literal(paragraph_block(RichBlockKind::Paragraph, paragraph))
            }
            FlowBlock::Text(paragraph) => paragraph_block(
                if paragraph.bullet {
                    RichBlockKind::Bullet(paragraph.level.min(MAX_LEVEL))
                } else {
                    RichBlockKind::Paragraph
                },
                paragraph,
            ),
            FlowBlock::Object { element, kind, free, detail } => {
                unit_block(object_src(*element, *free), object_alt(&words(*kind), detail))
            }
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
            RichBlockKind::Paragraph | RichBlockKind::Code(_) => out.push(match mark_of(block) {
                Mark::Rule => FlowBlock::Rule,
                Mark::Column => FlowBlock::Column,
                Mark::Setting(key, value) => FlowBlock::Directive { key, value },
                Mark::Text => FlowBlock::Text(paragraph_of(block, false, 0)),
            }),
            RichBlockKind::Image(image) => match mark_of(block) {
                Mark::Column => out.push(FlowBlock::Column),
                Mark::Setting(key, value) => out.push(FlowBlock::Directive { key, value }),
                Mark::Rule | Mark::Text => {
                    if let Some((element, free)) = parse_object_src(image.src.as_str()) {
                        out.push(FlowBlock::Object { element, kind: None, free, detail: String::new() });
                    }
                }
            },
            RichBlockKind::PageBreak | RichBlockKind::Table(_) => {}
        }
    }
    out
}

#[cfg(test)]
#[path = "flow_doc_test.rs"]
mod flow_doc_test;
