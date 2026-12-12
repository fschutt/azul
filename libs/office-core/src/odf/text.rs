//! An OpenDocument text file (`.odt`, `.ott`) read into [`crate::docx::Document`], and written as a Word package.
//!
//! What is read: paragraphs and headings (by their outline level or their style), lists (bullets and numbers, nested), tables of text,
//! pictures (PNG, JPEG, GIF), the text of text boxes, page breaks, links, and the looks the model has (bold, italic, underline, strike,
//! colour, highlight, font, size, alignment). What is not: page layout, the styles of the template as such, notes, comments, tracked
//! changes (the text that stands in the body is read), fields other than their shown text, drawings and charts.
//!
//! The inline reader and the table reader are free functions: the presentations ([`super::slides`]) read the text of their shapes the same way.

use roxmltree::Node;

use super::{attr, elements, is, part, parse, Pictures, Props, Styles, MAX_DEPTH, NS_DRAW, NS_OFFICE, NS_SVG, NS_TABLE, NS_TEXT, NS_XLINK};
use crate::{
    docx::{self, Align, Block, Document, Kind, Run, Table},
    package::{self, Limits, Refusal},
};

/// The most blocks one file converts to; the rest is left out. A book of a thousand pages has about thirty thousand.
pub const MAX_BLOCKS: usize = 100_000;
/// The most rows and columns of one table that are read.
const MAX_ROWS: usize = 5_000;
const MAX_COLUMNS: usize = 200;
/// A space that the file wrote as `<text:s/>`: it is kept when the spaces of the text around it are folded into one.
const KEPT_SPACE: char = '\u{E000}';

/// The fonts that are monospace: a run in one is inline code.
static MONOSPACE: [&str; 10] = [
    "courier", "courier new", "consolas", "menlo", "monaco", "lucida console", "source code pro", "dejavu sans mono", "liberation mono", "fira code",
];

/// The document of the OpenDocument text file at `bytes`.
///
/// # Errors
/// A [`Refusal`] when a part is over a limit or its XML cannot be read.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Document, Refusal> {
    let content = part(bytes, "content.xml", limits)?.ok_or_else(|| Refusal::Unreadable("the file has no content.xml".to_string()))?;
    let styles_text = part(bytes, "styles.xml", limits)?;
    let content_doc = parse(&content, "content.xml")?;
    let styles_doc = styles_text.as_deref().map(|t| parse(t, "styles.xml")).transpose()?;
    let mut sources = Vec::new();
    sources.extend(styles_doc.as_ref());
    sources.push(&content_doc);
    let styles = Styles::read(&sources);
    let body = elements(content_doc.root_element())
        .find(|n| is(*n, NS_OFFICE, "body"))
        .and_then(|body| elements(body).find(|n| is(*n, NS_OFFICE, "text")))
        .ok_or_else(|| Refusal::Unreadable("the file has no text".to_string()))?;
    let mut reader = Reader { styles: &styles, blocks: Vec::new(), pictures: Pictures::new(bytes, limits) };
    reader.blocks(body, None, 0);
    let mut blocks = reader.blocks;
    drop_body_look(&mut blocks);
    Ok(Document { title: super::title(bytes, limits), blocks, images: reader.pictures.images, modified_unix: 0 })
}

/// The Word package of the OpenDocument text file at `bytes`.
///
/// # Errors
/// A [`Refusal`] when the file is over a limit or cannot be read.
pub fn convert(bytes: &[u8], limits: &Limits) -> Result<Vec<u8>, Refusal> {
    // the zip is counted first: a part that inflates to more than it may is refused before anything reads it
    package::open(bytes, limits)?;
    let document = read(bytes, limits)?;
    let made = docx::write(&document).map_err(Refusal::Unreadable)?;
    package::open(&made, limits)?;
    Ok(made)
}

/// A paragraph that is the first of a list item: the list's level and whether its items are numbered.
#[derive(Clone, Copy)]
struct Mark {
    level: usize,
    numbered: bool,
}

/// The list the walker is in: its style and its level.
#[derive(Clone, Copy)]
struct ListAt<'s> {
    style: Option<&'s str>,
    level: usize,
}

struct Reader<'a> {
    styles: &'a Styles,
    blocks: Vec<Block>,
    pictures: Pictures<'a>,
}

impl Reader<'_> {
    fn full(&self) -> bool {
        self.blocks.len() >= MAX_BLOCKS
    }

    /// The blocks that are the children of `parent`.
    fn blocks<'n, 'i>(&mut self, parent: Node<'n, 'i>, list: Option<ListAt<'n>>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for node in elements(parent) {
            if self.full() {
                return;
            }
            if node.tag_name().namespace() == Some(NS_TEXT) {
                match node.tag_name().name() {
                    "p" | "h" => self.paragraph(node, None),
                    "list" => self.list(node, list, depth),
                    // the parts of a document that hold more blocks
                    "section" | "index-body" | "table-of-content" | "illustration-index" | "alphabetical-index" | "user-index" | "bibliography" | "object-index"
                    | "table-index" | "index-title" => self.blocks(node, list, depth + 1),
                    _ => {}
                }
            } else if is(node, NS_TABLE, "table") {
                if let Some(table) = read_table(self.styles, node, depth) {
                    self.blocks.push(Block::new(Kind::Table(table), Vec::new()));
                }
            } else if is(node, NS_DRAW, "frame") {
                self.frame(node, depth);
            }
        }
    }

    fn list<'n, 'i>(&mut self, node: Node<'n, 'i>, parent: Option<ListAt<'n>>, depth: usize) {
        let style = attr(node, NS_TEXT, "style-name").or_else(|| parent.and_then(|p| p.style));
        let here = ListAt { style, level: parent.map_or(0, |p| p.level + 1) };
        for item in elements(node) {
            if !(is(item, NS_TEXT, "list-item") || is(item, NS_TEXT, "list-header")) {
                continue;
            }
            let mut first = true;
            for child in elements(item) {
                if self.full() || depth + 1 > MAX_DEPTH {
                    return;
                }
                if child.tag_name().namespace() == Some(NS_TEXT) && matches!(child.tag_name().name(), "p" | "h") {
                    let numbered = style.and_then(|s| self.styles.list_level(s, here.level)).is_some_and(|l| l.numbered);
                    self.paragraph(child, first.then_some(Mark { level: here.level, numbered }));
                    first = false;
                } else if is(child, NS_TEXT, "list") {
                    self.list(child, Some(here), depth + 1);
                } else if is(child, NS_TABLE, "table") {
                    if let Some(table) = read_table(self.styles, child, depth + 1) {
                        self.blocks.push(Block::new(Kind::Table(table), Vec::new()));
                    }
                }
            }
        }
    }

    fn paragraph<'n, 'i>(&mut self, node: Node<'n, 'i>, mark: Option<Mark>) {
        let heading_tag = node.tag_name().name() == "h";
        let style_name = attr(node, NS_TEXT, "style-name").unwrap_or("");
        let style_props = self.styles.props("paragraph", style_name);
        let level = if heading_tag {
            Some(attr(node, NS_TEXT, "outline-level").and_then(|l| l.parse::<u8>().ok()).unwrap_or(1))
        } else {
            self.heading_of_style(style_name)
        };
        let code = !heading_tag && self.styles.called("paragraph", style_name, &["preformatted text", "source code", "source text", "code"]);
        // a heading says its looks with its level, a code block with its font
        let base = if level.is_some() || code { Props::default() } else { style_props.clone() };
        let mut runs: Vec<Run> = Vec::new();
        let mut pending: Vec<Node<'n, 'i>> = Vec::new();
        inlines(self.styles, node, &base, None, &mut runs, &mut pending, 0);
        let runs = tidy(runs);
        if style_props.page_break == Some(true) {
            self.blocks.push(Block::new(Kind::PageBreak, Vec::new()));
        }
        let align = match style_props.align {
            Some(1) => Align::Center,
            Some(2) => Align::Right,
            Some(3) => Align::Justify,
            _ => Align::Left,
        };
        let kind = if let (Some(level), true) = (level, mark.is_none() || heading_tag) {
            Kind::Heading(level.clamp(1, 6))
        } else if let Some(mark) = mark {
            let level = u8::try_from(mark.level.min(8)).unwrap_or(0);
            if mark.numbered {
                Kind::Numbered(level)
            } else {
                Kind::Bullet(level)
            }
        } else if code {
            Kind::Code
        } else {
            Kind::Paragraph
        };
        let runs: Vec<Run> = if code { runs.into_iter().map(|r| Run { code: true, ..r }).collect() } else { runs };
        if runs.is_empty() && !pending.is_empty() && kind == Kind::Paragraph {
            // a paragraph that holds only a picture is the picture
        } else if code && matches!(self.blocks.last(), Some(Block { kind: Kind::Code, .. })) {
            // the lines of one listing are one block
            if let Some(last) = self.blocks.last_mut() {
                last.runs.push(Run { code: true, ..Run::plain("\n") });
                last.runs.extend(runs);
            }
        } else {
            let mut block = Block::new(kind, runs);
            block.align = align;
            block.quote_depth = u8::from(self.styles.called("paragraph", style_name, &["quotations", "quote"]));
            self.blocks.push(block);
        }
        for frame in pending {
            if self.full() {
                return;
            }
            self.frame(frame, 0);
        }
    }

    /// The level of a heading that a paragraph style says: `Title`, `Heading 2`.
    fn heading_of_style(&self, style_name: &str) -> Option<u8> {
        for (display, _) in self.styles.chain("paragraph", style_name) {
            if display == "title" {
                return Some(1);
            }
            if let Some(n) = display.strip_prefix("heading ").and_then(|n| n.trim().parse::<u8>().ok()) {
                return Some(n);
            }
        }
        None
    }

    /// A frame: its picture, and the blocks of its text box.
    fn frame<'n, 'i>(&mut self, node: Node<'n, 'i>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for child in elements(node) {
            if is(child, NS_DRAW, "image") {
                if let Some(block) = self.picture(node, child) {
                    self.blocks.push(block);
                }
            } else if is(child, NS_DRAW, "text-box") {
                self.blocks(child, None, depth + 1);
            }
        }
    }

    fn picture(&mut self, frame: Node<'_, '_>, image: Node<'_, '_>) -> Option<Block> {
        let index = self.pictures.get(attr(image, NS_XLINK, "href")?)?;
        let (width_px, height_px) = self.pictures.size_px(index, attr(frame, NS_SVG, "width"), attr(frame, NS_SVG, "height"))?;
        let alt = elements(frame)
            .find(|n| is(*n, NS_SVG, "title") || is(*n, NS_SVG, "desc"))
            .and_then(|n| n.text())
            .or_else(|| attr(frame, NS_DRAW, "name"))
            .unwrap_or("")
            .trim()
            .to_string();
        Some(Block::new(Kind::Image { index, alt, width_px, height_px }, Vec::new()))
    }
}

/// The runs of the inline content of `node`, with the looks of `look` laid under what the spans say. The frames in it (a picture anchored
/// in the text) are put in `frames`, to be read after the paragraph.
pub(super) fn inlines<'n, 'i>(styles: &Styles, node: Node<'n, 'i>, look: &Props, link: Option<&str>, runs: &mut Vec<Run>, frames: &mut Vec<Node<'n, 'i>>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for child in node.children() {
        if child.is_text() {
            push(runs, &fold(child.text().unwrap_or("")), look, link);
        } else if child.is_element() {
            if child.tag_name().namespace() == Some(NS_TEXT) {
                match child.tag_name().name() {
                    "span" => {
                        let mut inner = look.clone();
                        if let Some(name) = attr(child, NS_TEXT, "style-name") {
                            inner.over(&styles.props("text", name));
                        }
                        inlines(styles, child, &inner, link, runs, frames, depth + 1);
                    }
                    "a" => {
                        let href = attr(child, NS_XLINK, "href").filter(|h| !h.is_empty() && !h.starts_with('#'));
                        inlines(styles, child, look, href.or(link), runs, frames, depth + 1);
                    }
                    "s" => {
                        let count = attr(child, NS_TEXT, "c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).clamp(1, 1_000);
                        push(runs, &KEPT_SPACE.to_string().repeat(count), look, link);
                    }
                    "tab" => push(runs, "\t", look, link),
                    "line-break" => push(runs, "\n", look, link),
                    // what the model has no place for, and markers that hold no text
                    "note" | "soft-page-break" | "change" | "change-start" | "change-end" | "bookmark" | "bookmark-start" | "bookmark-end" => {}
                    _ => inlines(styles, child, look, link, runs, frames, depth + 1),
                }
            } else if is(child, NS_DRAW, "frame") {
                frames.push(child);
            }
        }
    }
}

/// The runs of one paragraph or heading element as the model keeps them.
pub(super) fn paragraph_runs(styles: &Styles, node: Node<'_, '_>, look: &Props) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut frames = Vec::new();
    inlines(styles, node, look, None, &mut runs, &mut frames, 0);
    tidy(runs)
}

/// The table at `node` as text, `None` when it has no cell.
pub(super) fn read_table(styles: &Styles, node: Node<'_, '_>, depth: usize) -> Option<Table> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut header = false;
    read_rows(styles, node, false, &mut rows, &mut header, depth);
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return None;
    }
    for row in &mut rows {
        row.resize(width, String::new());
    }
    Some(Table { rows, header })
}

fn read_rows(styles: &Styles, node: Node<'_, '_>, in_header: bool, rows: &mut Vec<Vec<String>>, header: &mut bool, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for child in elements(node) {
        if child.tag_name().namespace() != Some(NS_TABLE) || rows.len() >= MAX_ROWS {
            continue;
        }
        match child.tag_name().name() {
            "table-row" => {
                let mut cells: Vec<String> = Vec::new();
                for cell in elements(child) {
                    if !(is(cell, NS_TABLE, "table-cell") || is(cell, NS_TABLE, "covered-table-cell")) {
                        continue;
                    }
                    let text = if cell.tag_name().name() == "table-cell" { cell_text(styles, cell, depth) } else { String::new() };
                    let repeat = attr(cell, NS_TABLE, "number-columns-repeated").and_then(|r| r.parse::<usize>().ok()).unwrap_or(1);
                    // a repeated empty cell is the sheet's own width, not content
                    let times = if text.is_empty() { repeat.min(1) } else { repeat.min(MAX_COLUMNS) };
                    for _ in 0..times {
                        if cells.len() < MAX_COLUMNS {
                            cells.push(text.clone());
                        }
                    }
                }
                while cells.last().is_some_and(String::is_empty) && cells.len() > 1 {
                    cells.pop();
                }
                if rows.is_empty() && in_header {
                    *header = true;
                }
                let repeat = attr(child, NS_TABLE, "number-rows-repeated").and_then(|r| r.parse::<usize>().ok()).unwrap_or(1);
                let times = if cells.iter().all(String::is_empty) { repeat.min(1) } else { repeat.min(50) };
                for _ in 0..times {
                    if rows.len() < MAX_ROWS {
                        rows.push(cells.clone());
                    }
                }
            }
            "table-header-rows" => read_rows(styles, child, true, rows, header, depth + 1),
            "table-row-group" | "table-rows" => read_rows(styles, child, in_header, rows, header, depth + 1),
            _ => {}
        }
    }
}

/// The text of a cell: its paragraphs, one to a line.
fn cell_text(styles: &Styles, cell: Node<'_, '_>, depth: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    cell_lines(styles, cell, &mut lines, depth);
    lines.join("\n")
}

fn cell_lines(styles: &Styles, node: Node<'_, '_>, lines: &mut Vec<String>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for child in elements(node) {
        if child.tag_name().namespace() == Some(NS_TEXT) && matches!(child.tag_name().name(), "p" | "h") {
            lines.push(paragraph_runs(styles, child, &Props::default()).into_iter().map(|r| r.text).collect());
        } else if is(child, NS_TABLE, "table") {
            // a table in a cell: the lines of its cells follow
            for row in elements(child).filter(|n| is(*n, NS_TABLE, "table-row")) {
                for cell in elements(row).filter(|n| is(*n, NS_TABLE, "table-cell")) {
                    cell_lines(styles, cell, lines, depth + 1);
                }
            }
        } else {
            cell_lines(styles, child, lines, depth + 1);
        }
    }
}

/// `text` with every run of white space folded into one space (the file's line breaks and indentation are not text).
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

/// Adds `text` in the look `look` to `runs`; a run next to one of the same look joins it.
fn push(runs: &mut Vec<Run>, text: &str, look: &Props, link: Option<&str>) {
    if text.is_empty() {
        return;
    }
    let family = look.family.clone();
    let code = family.as_deref().is_some_and(|f| {
        let f = f.to_ascii_lowercase();
        MONOSPACE.iter().any(|m| f == *m || f.starts_with(&format!("{m} ")))
    });
    let run = Run {
        text: text.to_string(),
        bold: look.bold.unwrap_or(false),
        italic: look.italic.unwrap_or(false),
        underline: look.underline.unwrap_or(false),
        strike: look.strike.unwrap_or(false),
        code,
        link: link.map(str::to_string),
        family: family.filter(|_| !code),
        half_points: look.half_points.unwrap_or(0),
        color: look.color.filter(|c| *c != [0, 0, 0]),
        highlight: look.highlight,
    };
    match runs.last_mut() {
        Some(last) if last.same_look(&run) => last.text.push_str(&run.text),
        _ => runs.push(run),
    }
}

/// The runs of a paragraph as the model keeps them: no space folded twice across two runs, none at either end, and the spaces the file
/// wrote out as spaces.
fn tidy(mut runs: Vec<Run>) -> Vec<Run> {
    let mut previous_ends_in_space = true;
    for run in &mut runs {
        if previous_ends_in_space && run.text.starts_with(' ') {
            run.text.remove(0);
        }
        previous_ends_in_space = run.text.ends_with(' ') || (run.text.is_empty() && previous_ends_in_space);
    }
    if let Some(last) = runs.iter_mut().rev().find(|r| !r.text.is_empty()) {
        if last.text.ends_with(' ') {
            last.text.pop();
        }
    }
    runs.retain(|r| !r.text.is_empty());
    for run in &mut runs {
        if run.text.contains(KEPT_SPACE) {
            run.text = run.text.replace(KEPT_SPACE, " ");
        }
    }
    // runs that came to have the same look because the empty one between them went
    let mut merged: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        match merged.last_mut() {
            Some(last) if last.same_look(&run) => last.text.push_str(&run.text),
            _ => merged.push(run),
        }
    }
    merged
}

/// A run keeps a font or a size only where it differs from the body of the document, the font and size most characters have: a document
/// in Liberation Serif 12 is not frozen into it in the editor.
fn drop_body_look(blocks: &mut [Block]) {
    let mut families: Vec<(Option<String>, usize)> = Vec::new();
    let mut sizes: Vec<(u16, usize)> = Vec::new();
    for block in blocks.iter() {
        if matches!(block.kind, Kind::Code | Kind::Table(_) | Kind::Image { .. }) {
            continue;
        }
        for run in &block.runs {
            let weight = run.text.chars().count();
            match families.iter_mut().find(|(f, _)| *f == run.family) {
                Some((_, n)) => *n += weight,
                None => families.push((run.family.clone(), weight)),
            }
            match sizes.iter_mut().find(|(s, _)| *s == run.half_points) {
                Some((_, n)) => *n += weight,
                None => sizes.push((run.half_points, weight)),
            }
        }
    }
    let family = families.into_iter().max_by_key(|(_, n)| *n).and_then(|(f, _)| f);
    let size = sizes.into_iter().max_by_key(|(_, n)| *n).map_or(0, |(s, _)| s);
    for block in blocks.iter_mut() {
        for run in &mut block.runs {
            if family.is_some() && run.family == family {
                run.family = None;
            }
            if size != 0 && run.half_points == size {
                run.half_points = 0;
            }
        }
    }
}

#[cfg(test)]
#[path = "text_test.rs"]
mod text_test;
