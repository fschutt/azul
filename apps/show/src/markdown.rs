//! A deck as a Markdown file and back: the file form of the slide structure (`structure.rs`).
//!
//! One file is the deck: a front matter (`title`, `size`, `template`, `lang`), then one block per
//! slide, separated by a line `---`. A block is plain CommonMark where the structure can say it
//! (`# Title`, paragraphs, `- ` items at two blanks per level, `![](media/x.png)`, pipe tables)
//! and Pandoc-style fenced divs (`::: columns`, `::: {.pinned x=120 ...}`) where it needs
//! attributes; the directives of a slide are one-line HTML comments (`<!-- layout: two-content -->`)
//! and its notes are one comment at the end. The reader also takes what Marp, reveal.js, Slidev and
//! Pandoc write, as far as the model has the element (`md_dialect.rs`).
//!
//! Both directions go through [`SlideDoc`], the slide as the file shows it: the exporter makes one
//! from [`structure::parts`] and writes it, the importer reads one and builds the slide from it, so
//! what one writes the other reads back. Plain Rust (no azul types), tested without a window.
//!
//! - [`export`] writes a deck: the text, the media files it names, the number of text overrides
//!   (sizes, inks, fonts) that stay in the deck file only.
//! - [`import`] reads a text: the deck, the template it names, the media paths, and a report of
//!   what was read as plain text, left out or cut (no input makes it fail).

use crate::{
    limits::{MAX_NOTES_CHARS, MAX_OUTLINE_CHARS, MAX_TITLE_CHARS},
    model::{Align, Background, Deck, Element, ImageFit, LayoutKind, Paragraph, Theme, Transition},
    structure::Hints,
};

pub use crate::{md_export::export, md_import::import};

/// A paragraph of the file: its text, and its alignment when it is not the layout's.
#[derive(Debug, Clone, PartialEq)]
pub struct Para {
    pub p: Paragraph,
    pub align: Option<Align>,
}

impl Para {
    #[must_use]
    pub fn new(p: Paragraph) -> Self {
        Self { p, align: None }
    }
}

/// One thing of a column, in the order of the text.
#[derive(Debug, Clone, PartialEq)]
pub enum Flow {
    /// The heading a column starts with.
    Heading(Vec<Para>),
    Para(Para),
    /// A picture, chart, table, video, embedded block or block of code anchored here (its id is 0
    /// until a slide is built from it).
    Object(Element),
}

/// A slide as the file shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlideDoc {
    /// The layout a directive names; `None` = the layout the content infers.
    pub layout: Option<LayoutKind>,
    pub section: Option<String>,
    pub hidden: bool,
    pub transition: Option<Transition>,
    pub background: Option<Background>,
    /// The key of a picture behind the slide and how it fills it.
    pub background_image: Option<(String, ImageFit)>,
    pub title: Vec<Para>,
    /// One column, or two.
    pub columns: Vec<Vec<Flow>>,
    /// What stands where its frame says (ids 0 until a slide is built from it).
    pub free: Vec<Element>,
    pub notes: String,
}

impl SlideDoc {
    /// A slide with one empty column.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            columns: vec![Vec::new()],
            ..Self::default()
        }
    }
}

/// What the content of a slide says about its layout (see [`structure::infer_layout`]). A heading
/// that starts a column is a column heading when there are two columns, else a plain paragraph.
#[must_use]
pub fn hints_of(doc: &SlideDoc, first_slide: bool) -> Hints {
    let mut hints = Hints {
        first_slide,
        title: !doc.title.is_empty(),
        columns: doc.columns.len() > 1,
        ..Hints::default()
    };
    for (c, flow) in doc.columns.iter().enumerate() {
        for (i, item) in flow.iter().enumerate() {
            match item {
                Flow::Heading(_) if hints.columns && i == 0 => hints.column_headings = true,
                Flow::Heading(_) | Flow::Para(_) if c == 0 => {
                    let bullet = matches!(item, Flow::Para(p) if p.p.bullet);
                    if bullet {
                        hints.bullets += 1;
                    } else {
                        hints.plain += 1;
                    }
                }
                Flow::Object(_) if c == 0 => hints.objects += 1,
                _ => {}
            }
        }
    }
    hints
}

/// The most characters of one text on a slide read from a file.
pub const MAX_TEXT_CHARS: usize = MAX_OUTLINE_CHARS;
/// The most characters of the notes of one slide read from a file.
pub const MAX_NOTE_CHARS: usize = MAX_NOTES_CHARS;
/// The most characters of the deck's title read from a file.
pub const MAX_DECK_TITLE_CHARS: usize = MAX_TITLE_CHARS;

/// What the importer needs to know.
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// The id of the deck made (its folder name).
    pub id: String,
    pub theme: Theme,
    /// The title of a deck whose file names none and whose first slide has none (said in the
    /// window's language).
    pub default_title: String,
}

/// What an import cut or left out: for the one line at the end of an import, and the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diag {
    /// The file was longer than the cap: the first `read` bytes of `whole` were read.
    FileCut { read: usize, whole: usize },
    /// The file held `found` slides; the first `kept` were read.
    SlidesCut { kept: usize, found: usize },
    /// The front matter had more lines than the cap.
    FrontMatterCut,
    /// List items deeper than the cap were read at the deepest level.
    ListLevelCut(usize),
    /// Table rows past the cap, and cells of a row past the cap, were left out.
    TableCut { rows: usize, cells: usize },
    /// Fenced divs deeper than the cap were read as part of the div around them.
    DivDepthCut(usize),
    /// A slide had more parts than the cap: the others were left out.
    PartsCut { slide: usize, left_out: usize },
    /// A text was longer than the cap and was cut (a title, a paragraph, notes).
    TextCut(usize),
    /// A picture path that leaves the folder, is absolute, or is too long.
    MediaRefused(usize),
    /// A picture on the web or in the file: it stays a link line and an empty picture.
    MediaRemote(usize),
    /// A directive with a value or a name this app does not know.
    DirectiveIgnored(usize),
}

/// The report of an import.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Parts read as plain text (other HTML, quotes, links' addresses, code spans).
    pub plain_parts: usize,
    pub diagnostics: Vec<Diag>,
}

/// A deck read from a Markdown file.
#[derive(Debug, Clone)]
pub struct Import {
    pub deck: Deck,
    /// The template the file names (`template:`, else `theme:`); the app looks for one of that name.
    pub template: Option<String>,
    /// The language the file names.
    pub lang: Option<String>,
    /// The pictures and videos the deck names by their path beside the file, in the order of
    /// the text, each once. The deck's elements hold these paths as their media keys.
    pub media: Vec<String>,
    pub report: ImportReport,
}

/// What the exporter writes into the front matter beside what the deck holds.
#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    pub lang: Option<String>,
    pub template: Option<String>,
}

/// What an export leaves in the deck file only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportReport {
    /// Texts whose size, ink, font or vertical alignment is not the layout's.
    pub text_overrides: usize,
}

/// A deck written as Markdown.
#[derive(Debug, Clone)]
pub struct Export {
    pub markdown: String,
    /// The media keys the text names (`media/x.png`): the files to copy beside it, each once.
    pub media: Vec<String>,
    pub report: ExportReport,
}

#[cfg(test)]
#[path = "markdown_test.rs"]
mod markdown_test;
