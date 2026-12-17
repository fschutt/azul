//! Lines of Markdown read into the items of a slide: headings, paragraphs, list items at their
//! levels, pictures, tables, code blocks, comments. pulldown-cmark does the CommonMark; what a slide
//! has no place for (other HTML, a quote mark, a link's address) is counted in a [`Tally`] and
//! kept as text. Plain Rust (no azul types).

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};

use crate::{
    limits::{MAX_LIST_LEVEL, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS},
    md_scan::{parse_attrs, split_html, Attrs, Html},
    model::{Paragraph, Run},
};

/// What reading left out or turned into plain text, for the report at the end of an import.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Parts read as plain text: other HTML, a quote, a link's address, a code span.
    pub plain: usize,
    /// List items deeper than [`MAX_LIST_LEVEL`], read at that level.
    pub level_cut: usize,
    /// Table rows past [`MAX_TABLE_ROWS`] and cells past [`MAX_TABLE_COLUMNS`] per row, left out.
    pub rows_cut: usize,
    pub cells_cut: usize,
}

/// One thing of a slide's Markdown, in the order of the text.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A heading of `level` (1 to 6); a line break in it starts another paragraph.
    Heading { level: u8, paragraphs: Vec<Paragraph>, attrs: Attrs },
    /// A paragraph that is no list item.
    Para(Paragraph),
    /// A list item: `bullet`, at its `level`.
    Bullet(Paragraph),
    /// A picture on its own or inside a text.
    Image { src: String, alt: String },
    /// A link to another Az document: `[text](azlin:writer/<id>)`.
    Embed { app: String, key: String },
    Table { rows: Vec<Vec<String>>, header: bool },
    Code { lang: String, text: String },
    /// The inside of an HTML comment.
    Comment(String),
}

/// The marks on text that is being read.
#[derive(Debug, Clone, Copy, Default)]
struct Marks {
    bold: u32,
    italic: u32,
    strike: u32,
    underline: u32,
}

/// What is open while reading.
enum Open {
    Paragraph,
    Heading(u8),
    Item,
    Quote,
    Cell,
    Link(String, usize),
    Image(String, String),
}

struct Reader<'t> {
    items: Vec<Item>,
    tally: &'t mut Tally,
    stack: Vec<Open>,
    marks: Marks,
    runs: Vec<Run>,
    /// The heading's paragraphs before the one being read.
    heading: Vec<Vec<Run>>,
    list_depth: usize,
    code: Option<(String, String)>,
    html: String,
    table: Option<Table>,
    cell: String,
    /// A link to another document just read: app, key, where its text starts and ends.
    embed: Option<(String, String, usize, usize)>,
    /// The heading that ends now has attributes in its source: its line ends in an unescaped `}`.
    heading_attrs: bool,
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<String>>,
    row: Vec<String>,
    header: Option<Vec<String>>,
    in_head: bool,
}

/// Merges neighbours of one format, trims the text at both ends and drops what is empty.
pub(crate) fn clean(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last)
                if last.bold == run.bold
                    && last.italic == run.italic
                    && last.underline == run.underline
                    && last.strike == run.strike =>
            {
                last.text.push_str(&run.text);
            }
            _ => out.push(run),
        }
    }
    // blank runs at the ends go, and the text of the run that is then first or last is trimmed
    let lead = out.iter().take_while(|r| r.text.trim().is_empty()).count();
    out.drain(..lead);
    while out.last().is_some_and(|r| r.text.trim().is_empty()) {
        out.pop();
    }
    if let Some(first) = out.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = out.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    out
}

fn is_blank(runs: &[Run]) -> bool {
    runs.iter().all(|r| r.text.trim().is_empty())
}

/// Takes `bytes` bytes of text off the end of the runs.
fn cut_tail(runs: &mut Vec<Run>, mut bytes: usize) {
    while bytes > 0 {
        let Some(last) = runs.last_mut() else {
            return;
        };
        if last.text.len() <= bytes {
            bytes -= last.text.len();
            runs.pop();
        } else {
            let keep = last.text.len() - bytes;
            last.text.truncate(keep);
            return;
        }
    }
}

impl Reader<'_> {
    fn push_text(&mut self, text: &str) {
        if let Some(Open::Image(_, alt)) = self.stack.last_mut() {
            alt.push_str(text);
            return;
        }
        if self.table.is_some() && self.stack.iter().any(|o| matches!(o, Open::Cell)) {
            self.cell.push_str(text);
            return;
        }
        if text.is_empty() {
            return;
        }
        self.runs.push(Run {
            text: text.to_string(),
            bold: self.marks.bold > 0,
            italic: self.marks.italic > 0,
            underline: self.marks.underline > 0,
            strike: self.marks.strike > 0,
        });
    }

    fn level(&mut self) -> u8 {
        let level = self.list_depth.saturating_sub(1);
        if level > usize::from(MAX_LIST_LEVEL) {
            self.tally.level_cut += 1;
            MAX_LIST_LEVEL
        } else {
            level as u8
        }
    }

    /// The text read so far as a paragraph, or a list item inside a list.
    fn flush_paragraph(&mut self) {
        let runs = clean(core::mem::take(&mut self.runs));
        if is_blank(&runs) {
            return;
        }
        if self.list_depth > 0 {
            let level = self.level();
            self.items.push(Item::Bullet(Paragraph {
                runs,
                bullet: true,
                level,
                ..Paragraph::default()
            }));
        } else {
            self.items.push(Item::Para(Paragraph {
                runs,
                ..Paragraph::default()
            }));
        }
    }

    fn flush_html(&mut self) {
        if self.html.is_empty() {
            return;
        }
        let html = core::mem::take(&mut self.html);
        for piece in split_html(&html) {
            match piece {
                Html::Comment(inside) => self.items.push(Item::Comment(inside)),
                Html::Other(text) => {
                    self.tally.plain += 1;
                    let runs = clean(vec![Run::plain(&text.replace('\n', " "))]);
                    if !is_blank(&runs) {
                        self.items.push(Item::Para(Paragraph {
                            runs,
                            ..Paragraph::default()
                        }));
                    }
                }
            }
        }
    }

    fn inline_html(&mut self, tag: &str) {
        let t = tag.trim().to_ascii_lowercase();
        match t.as_str() {
            "<u>" => self.marks.underline += 1,
            "</u>" => self.marks.underline = self.marks.underline.saturating_sub(1),
            "<b>" | "<strong>" => self.marks.bold += 1,
            "</b>" | "</strong>" => self.marks.bold = self.marks.bold.saturating_sub(1),
            "<i>" | "<em>" => self.marks.italic += 1,
            "</i>" | "</em>" => self.marks.italic = self.marks.italic.saturating_sub(1),
            "<s>" | "<del>" | "<strike>" => self.marks.strike += 1,
            "</s>" | "</del>" | "</strike>" => self.marks.strike = self.marks.strike.saturating_sub(1),
            "<br>" | "<br/>" | "<br />" => self.hard_break(),
            _ => {
                if !t.starts_with("<!--") {
                    self.tally.plain += 1;
                }
            }
        }
    }

    fn hard_break(&mut self) {
        if matches!(self.stack.last(), Some(Open::Heading(_))) {
            let runs = clean(core::mem::take(&mut self.runs));
            if !is_blank(&runs) {
                self.heading.push(runs);
            }
        } else if self.table.is_some() {
            self.cell.push(' ');
        } else if matches!(self.stack.last(), Some(Open::Paragraph | Open::Item)) {
            self.flush_paragraph();
        }
    }

    fn in_text(&self) -> bool {
        self.stack
            .iter()
            .any(|o| matches!(o, Open::Paragraph | Open::Heading(_) | Open::Cell | Open::Item))
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => self.stack.push(Open::Paragraph),
            Tag::Heading(level, _, _) => {
                self.heading.clear();
                self.stack.push(Open::Heading(level as u8));
            }
            Tag::BlockQuote => {
                self.tally.plain += 1;
                self.stack.push(Open::Quote);
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.split_whitespace().next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(_) => {
                // the text of the item before a nested list is an item of its own
                self.flush_paragraph();
                self.list_depth += 1;
            }
            Tag::Item => self.stack.push(Open::Item),
            Tag::Table(_) => self.table = Some(Table::default()),
            Tag::TableHead => {
                if let Some(t) = self.table.as_mut() {
                    t.in_head = true;
                    t.row.clear();
                }
            }
            Tag::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    t.row.clear();
                }
            }
            Tag::TableCell => {
                self.cell.clear();
                self.stack.push(Open::Cell);
            }
            Tag::Emphasis => self.marks.italic += 1,
            Tag::Strong => self.marks.bold += 1,
            Tag::Strikethrough => self.marks.strike += 1,
            Tag::Link(_, dest, _) => self.stack.push(Open::Link(dest.to_string(), self.text_len())),
            Tag::Image(_, dest, _) => self.stack.push(Open::Image(dest.to_string(), String::new())),
            Tag::FootnoteDefinition(_) => {}
        }
    }

    fn text_len(&self) -> usize {
        self.runs.iter().map(|r| r.text.len()).sum()
    }

    fn end(&mut self, tag: &Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                self.stack.pop();
                if let Some((app, key, from, end)) = self.embed.take() {
                    // alone in its paragraph: the block; else a link in a text, which keeps its text
                    if from == 0 && end == self.text_len() {
                        self.runs.clear();
                        self.items.push(Item::Embed { app, key });
                        return;
                    }
                    self.tally.plain += 1;
                }
                self.flush_paragraph();
            }
            Tag::Heading(..) => {
                let level = match self.stack.pop() {
                    Some(Open::Heading(level)) => level,
                    _ => 1,
                };
                let last = clean(core::mem::take(&mut self.runs));
                let mut parts = core::mem::take(&mut self.heading);
                if !is_blank(&last) {
                    parts.push(last);
                }
                let mut attrs = Attrs::default();
                if let Some(runs) = parts.last_mut().filter(|_| self.heading_attrs) {
                    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
                    if let Some((cut, found)) = trailing_attrs(&text) {
                        attrs = found;
                        cut_tail(runs, cut);
                        let cleaned = clean(core::mem::take(runs));
                        *runs = cleaned;
                    }
                }
                parts.retain(|r| !is_blank(r));
                if !parts.is_empty() {
                    self.items.push(Item::Heading {
                        level,
                        paragraphs: parts
                            .into_iter()
                            .map(|runs| Paragraph {
                                runs,
                                ..Paragraph::default()
                            })
                            .collect(),
                        attrs,
                    });
                }
            }
            Tag::BlockQuote => {
                self.stack.pop();
            }
            Tag::CodeBlock(_) => {
                if let Some((lang, mut text)) = self.code.take() {
                    while text.ends_with('\n') {
                        text.pop();
                    }
                    self.items.push(Item::Code { lang, text });
                }
            }
            Tag::List(_) => {
                self.flush_paragraph();
                self.list_depth = self.list_depth.saturating_sub(1);
            }
            Tag::Item => {
                self.flush_paragraph();
                self.stack.pop();
            }
            Tag::Table(_) => {
                if let Some(t) = self.table.take() {
                    let mut rows = t.rows;
                    // a header row of empty cells is no header: GFM has no headless table
                    let header = match t.header {
                        Some(head) if head.iter().any(|c| !c.trim().is_empty()) => {
                            rows.insert(0, head);
                            true
                        }
                        _ => false,
                    };
                    if rows.len() > MAX_TABLE_ROWS {
                        self.tally.rows_cut += rows.len() - MAX_TABLE_ROWS;
                        rows.truncate(MAX_TABLE_ROWS);
                    }
                    self.items.push(Item::Table { rows, header });
                }
            }
            Tag::TableHead => {
                if let Some(t) = self.table.as_mut() {
                    t.in_head = false;
                    t.header = Some(core::mem::take(&mut t.row));
                }
            }
            Tag::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    let row = core::mem::take(&mut t.row);
                    if t.rows.len() <= MAX_TABLE_ROWS {
                        t.rows.push(row);
                    } else {
                        self.tally.rows_cut += 1;
                    }
                }
            }
            Tag::TableCell => {
                self.stack.pop();
                let cell = core::mem::take(&mut self.cell).trim().to_string();
                if let Some(t) = self.table.as_mut() {
                    if t.row.len() < MAX_TABLE_COLUMNS {
                        t.row.push(cell);
                    } else {
                        self.tally.cells_cut += 1;
                    }
                }
            }
            Tag::Emphasis => self.marks.italic = self.marks.italic.saturating_sub(1),
            Tag::Strong => self.marks.bold = self.marks.bold.saturating_sub(1),
            Tag::Strikethrough => self.marks.strike = self.marks.strike.saturating_sub(1),
            Tag::Link(..) => {
                if let Some(Open::Link(dest, from)) = self.stack.pop() {
                    self.finish_link(&dest, from);
                }
            }
            Tag::Image(..) => {
                if let Some(Open::Image(src, alt)) = self.stack.pop() {
                    // a picture inside a text ends the text before it
                    if self.list_depth == 0 || !is_blank(&self.runs) {
                        self.flush_paragraph();
                    }
                    self.items.push(Item::Image { src, alt });
                }
            }
            Tag::FootnoteDefinition(_) => {}
        }
    }

    /// A link's text stays; its address is added in brackets when the text is not the address; a
    /// link to another Az document is an embedded block when it stands alone.
    fn finish_link(&mut self, dest: &str, from: usize) {
        if let Some(rest) = dest.strip_prefix("azlin:") {
            if let Some((app, key)) = rest.split_once('/') {
                if !app.is_empty() && !key.is_empty() && self.embed.is_none() {
                    self.embed = Some((app.to_string(), key.to_string(), from, self.text_len()));
                    return;
                }
            }
        }
        if dest.is_empty() {
            return;
        }
        let mut seen = 0;
        let mut text = String::new();
        for run in &self.runs {
            if seen >= from {
                text.push_str(&run.text);
            }
            seen += run.text.len();
        }
        let bare = dest.strip_prefix("mailto:").unwrap_or(dest);
        if text.trim() != dest && text.trim() != bare {
            self.tally.plain += 1;
            self.push_text(&format!(" ({dest})"));
        }
    }

    fn event(&mut self, event: Event<'_>) {
        if !matches!(event, Event::Html(_)) {
            self.flush_html();
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(&tag),
            Event::Text(text) => {
                if let Some((_, buf)) = self.code.as_mut() {
                    buf.push_str(&text);
                } else {
                    self.push_text(&text);
                }
            }
            Event::Code(text) => {
                self.tally.plain += 1;
                self.push_text(&text);
            }
            Event::Html(html) => {
                let tag = html.trim();
                let inline_mark = matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "<u>" | "</u>"
                        | "<b>" | "</b>" | "<strong>" | "</strong>"
                        | "<i>" | "</i>" | "<em>" | "</em>"
                        | "<s>" | "</s>" | "<del>" | "</del>" | "<strike>" | "</strike>"
                        | "<br>" | "<br/>" | "<br />"
                );
                // (a tag on a line of its own outside a text belongs to an HTML block: a comment's text)
                if self.in_text() && (inline_mark || !tag.starts_with("<!--")) {
                    self.inline_html(tag);
                } else if self.in_text() {
                    // a comment inside a text: dropped
                } else {
                    self.html.push_str(&html);
                }
            }
            Event::SoftBreak => {
                if self.table.is_some() {
                    self.cell.push(' ');
                } else {
                    self.push_text(" ");
                }
            }
            Event::HardBreak => self.hard_break(),
            Event::FootnoteReference(_) | Event::Rule | Event::TaskListMarker(_) => {}
        }
    }
}

/// Whether the source of a heading ends in a `}` of its own: one that no backslash escapes.
fn source_ends_in_brace(source: &str) -> bool {
    let line = source.trim_end().trim_end_matches('#').trim_end();
    let Some(head) = line.strip_suffix('}') else {
        return false;
    };
    head.chars().rev().take_while(|c| *c == '\\').count() % 2 == 0
}

/// The attributes at the end of a heading's text (`Title {.class key="value"}`): how many bytes
/// they take (with the blank before them) and what they say. `None` when the text ends in no
/// braces that hold attributes.
pub(crate) fn trailing_attrs(text: &str) -> Option<(usize, Attrs)> {
    let trimmed = text.trim_end();
    if !trimmed.ends_with('}') {
        return None;
    }
    let open = trimmed.rfind(" {")?;
    let inner = &trimmed[open + 2..trimmed.len() - 1];
    let first = inner.trim_start().chars().next()?;
    if !(first == '#' || first == '.' || inner.contains('=')) {
        return None;
    }
    Some((text.len() - open, parse_attrs(inner)))
}

/// Reads the lines of one piece of a slide's Markdown into its items.
#[must_use]
pub fn read(lines: &[String], tally: &mut Tally) -> Vec<Item> {
    let text = lines.join("\n");
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut reader = Reader {
        items: Vec::new(),
        tally,
        stack: Vec::new(),
        marks: Marks::default(),
        runs: Vec::new(),
        heading: Vec::new(),
        list_depth: 0,
        code: None,
        html: String::new(),
        table: None,
        cell: String::new(),
        embed: None,
        heading_attrs: false,
    };
    for (event, range) in Parser::new_ext(&text, options).into_offset_iter() {
        if matches!(event, Event::End(Tag::Heading(..))) {
            reader.heading_attrs = source_ends_in_brace(&text[range]);
        }
        reader.event(event);
    }
    reader.flush_html();
    reader.flush_paragraph();
    reader.items
}

#[cfg(test)]
#[path = "md_read_test.rs"]
mod md_read_test;
