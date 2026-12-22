//! The HTML of a note (iCloud, Notion) and plain text, as the Markdown AzNotes reads.
//!
//! A small reader of its own: it knows the elements notes are made of, keeps the TEXT of everything else, and drops scripts, styles and
//! comments. It never fails: broken HTML gives the text it holds. Nothing is loaded.

use std::iter::Peekable;
use std::str::CharIndices;

/// The deepest nesting of lists and quotes that is kept; deeper is written at this depth.
const MAX_DEPTH: usize = 8;

/// What the caller makes of an `<img>` or a link to a file: `(address, name)` in, the address to write out.
pub type OnFile<'a> = &'a mut dyn FnMut(&str, &str) -> String;

/// `text` with every character Markdown would read as syntax escaped, line by line: what was plain text at the service stays the same
/// text here. `#word` stays: AzNotes reads it as the tag it was.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 16);
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        out.push_str(&escape_line(line));
    }
    out
}

/// One line escaped: the inline marks everywhere, the block marks at its start.
fn escape_line(line: &str) -> String {
    let body = line.trim_start();
    let mut out = String::with_capacity(line.len() + 8);
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let after = body.get(digits..).unwrap_or_default();
    if digits > 0 && digits < 10 && (after.starts_with(". ") || after.starts_with(") ") || after == "." || after == ")") {
        // "1. x" is text here, not a list: the mark after the number is escaped
        out.push_str(body.get(..digits).unwrap_or_default());
        out.push('\\');
        push_inline(&mut out, after);
        return out;
    }
    let heading = body.starts_with('#') && body.trim_start_matches('#').starts_with([' ', '\t']) || !body.is_empty() && body.chars().all(|c| c == '#');
    let rule = body.len() >= 3 && ["-", "=", "+"].iter().any(|m| body.trim_end().trim_matches(|c| m.starts_with(c)).trim().is_empty());
    let mark = body.starts_with(['>', '+', '-', '|']) && (body.len() == 1 || body.starts_with('>') || body.starts_with('|') || body[1..].starts_with([' ', '\t']));
    if heading || rule || mark {
        out.push('\\');
    }
    push_inline(&mut out, body);
    out
}

fn push_inline(out: &mut String, text: &str) {
    for c in text.chars() {
        if matches!(c, '\\' | '*' | '_' | '`' | '[' | ']' | '~' | '<' | '&') {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Plain text as paragraphs, one per line (blank lines only separate), escaped.
#[must_use]
pub fn paragraphs(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8 + 1);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&escape_line(line.trim_end()));
    }
    out
}

/// A link's address as it can stand in `(...)`: spaces and brackets as percent codes.
#[must_use]
pub fn address(url: &str) -> String {
    url.trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\u{1}')
        .map(|c| match c {
            ' ' => String::from("%20"),
            '(' => String::from("%28"),
            ')' => String::from("%29"),
            '<' => String::from("%3C"),
            '>' => String::from("%3E"),
            c => c.to_string(),
        })
        .collect()
}

/// The characters of `&amp;`, `&#228;`, `&#xE4;` and the names notes use; an unknown name stays as it is written.
#[must_use]
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let found = end.and_then(|end| {
            let name = &rest[1..end];
            let c = if let Some(number) = name.strip_prefix('#') {
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse().ok(),
                };
                // a NUL or a control character is no text
                code.and_then(char::from_u32).filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))?
            } else {
                named(name)?
            };
            Some((c, end + 1))
        });
        match found {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "shy" => '\u{ad}',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "sbquo" => '\u{201a}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "bdquo" => '\u{201e}',
        "laquo" => '\u{ab}',
        "raquo" => '\u{bb}',
        "bull" => '\u{2022}',
        "middot" => '\u{b7}',
        "euro" => '\u{20ac}',
        "pound" => '\u{a3}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "deg" => '\u{b0}',
        "times" => '\u{d7}',
        "auml" => 'ä',
        "ouml" => 'ö',
        "uuml" => 'ü',
        "Auml" => 'Ä',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        "eacute" => 'é',
        "egrave" => 'è',
        "agrave" => 'à',
        "ccedil" => 'ç',
        _ => return None,
    })
}

/// A piece of the page.
#[derive(Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Open { name: String, attrs: Vec<(String, String)>, closed: bool },
    Close(String),
}

impl Piece {
    fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
        attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// The tags and texts of `html`, in order.
fn pieces(html: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut chars = html.char_indices().peekable();
    let mut text_from = 0usize;
    while let Some((at, c)) = chars.next() {
        if c != '<' {
            continue;
        }
        let rest = &html[at..];
        let begins = rest[1..].chars().next().is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?'));
        if !begins {
            continue; // a "<" that is text
        }
        if at > text_from {
            out.push(Piece::Text(unescape(&html[text_from..at])));
        }
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map_or(html.len(), |i| at + i + 3)
        } else {
            let (end, piece) = tag(html, at);
            // the inside of a script or a style is no text
            let skip = match &piece {
                Some(Piece::Open { name, closed: false, .. }) if matches!(name.as_str(), "script" | "style" | "template" | "head" | "noscript") => {
                    let close = format!("</{name}");
                    let lower = html[end..].to_ascii_lowercase();
                    Some(lower.find(&close).map_or(html.len(), |i| end + i))
                }
                _ => None,
            };
            if let Some(skip) = skip {
                skip
            } else {
                out.extend(piece);
                end
            }
        };
        text_from = end;
        while chars.peek().is_some_and(|(i, _)| *i < end) {
            chars.next();
        }
    }
    if text_from < html.len() {
        out.push(Piece::Text(unescape(&html[text_from..])));
    }
    out
}

/// The tag at `at` (a `<`): where it ends and what it is.
fn tag(html: &str, at: usize) -> (usize, Option<Piece>) {
    let mut chars = html[at + 1..].char_indices().peekable();
    let base = at + 1;
    let closing = chars.next_if(|(_, c)| *c == '/').is_some();
    let name = word(&mut chars).to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut closed = false;
    loop {
        match chars.peek().copied() {
            None => return (html.len(), None), // a tag that never ends
            Some((i, '>')) => {
                let end = base + i + 1;
                if name.is_empty() {
                    return (end, None);
                }
                let piece = if closing { Piece::Close(name) } else { Piece::Open { name, attrs, closed } };
                return (end, Some(piece));
            }
            Some((_, '/')) => {
                closed = true;
                chars.next();
            }
            Some((_, c)) if c.is_whitespace() || matches!(c, '"' | '\'' | '=' | '<') => {
                chars.next();
            }
            Some(_) => {
                closed = false;
                let key = word(&mut chars).to_ascii_lowercase();
                if key.is_empty() {
                    chars.next();
                    continue;
                }
                while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
                if chars.next_if(|(_, c)| *c == '=').is_none() {
                    attrs.push((key, String::new()));
                    continue;
                }
                while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
                let quote = chars.next_if(|(_, c)| matches!(c, '"' | '\'')).map(|(_, c)| c);
                let mut value = String::new();
                while let Some((_, c)) = chars.next_if(|(_, c)| match quote {
                    Some(q) => *c != q,
                    None => !c.is_whitespace() && *c != '>',
                }) {
                    value.push(c);
                }
                if quote.is_some() {
                    chars.next();
                }
                attrs.push((key, unescape(&value)));
            }
        }
    }
}

fn word(chars: &mut Peekable<CharIndices<'_>>) -> String {
    let mut out = String::new();
    while let Some((_, c)) = chars.next_if(|(_, c)| c.is_alphanumeric() || matches!(c, '-' | '_' | ':')) {
        out.push(c);
    }
    out
}

/// What is being written.
struct Writer {
    out: String,
    /// The paragraph so far, Markdown already.
    line: String,
    /// What the paragraph begins with (`# `, `- `), once.
    lead: String,
    /// One entry per open list: the number of its next item, or `None` for bullets.
    lists: Vec<Option<u64>>,
    quote: usize,
    /// The table being read: rows of cells.
    table: Option<Vec<Vec<String>>>,
    pre: Option<String>,
    /// The last block was a list item: the next item follows without a blank line.
    tight: bool,
    /// The open inline marks: the mark, and where in the paragraph its text begins.
    marks: Vec<(&'static str, usize)>,
    /// Where a mark was closed last: a mark opened right there goes on instead of ending and beginning (`**a****b**` is no bold).
    closed: Option<(usize, &'static str)>,
    /// How many paragraphs were ended: a link that began in another one is told by it.
    ended: usize,
}

impl Writer {
    /// Ends the paragraph and writes it. An inline mark that is still open ends with it and begins again in the next one.
    fn flush(&mut self) {
        let open: Vec<&'static str> = self.marks.iter().map(|(mark, _)| *mark).collect();
        for mark in open.iter().rev() {
            self.close_mark(mark);
        }
        self.write_paragraph();
        self.closed = None;
        self.ended += 1;
        for mark in open {
            self.open_mark(mark);
        }
    }

    fn write_paragraph(&mut self) {
        let text = std::mem::take(&mut self.line);
        let text = text.trim();
        let lead = std::mem::take(&mut self.lead);
        if text.is_empty() && lead.trim().is_empty() {
            return;
        }
        if let Some(cell) = self.table.as_mut().and_then(|rows| rows.last_mut()).and_then(|row| row.last_mut()) {
            if !cell.is_empty() && !text.is_empty() {
                cell.push(' ');
            }
            cell.push_str(text);
            return;
        }
        let item = lead.trim_start().starts_with(['-', '*']) || lead.trim_start().starts_with(|c: char| c.is_ascii_digit());
        if !self.out.is_empty() {
            self.out.push_str(if item && self.tight { "\n" } else { "\n\n" });
        }
        self.tight = item;
        let quote = "> ".repeat(self.quote.min(MAX_DEPTH));
        self.out.push_str(&quote);
        self.out.push_str(&lead);
        self.out.push_str(text);
    }

    /// Text of the page: white space is one space, as a browser shows it.
    fn text(&mut self, text: &str) {
        if let Some(pre) = &mut self.pre {
            pre.push_str(text);
            return;
        }
        let begins = text.starts_with(char::is_whitespace);
        let ends = text.ends_with(char::is_whitespace);
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            if begins && !self.line.is_empty() && !self.line.ends_with([' ', '\n']) {
                self.line.push(' ');
            }
            return;
        }
        if begins && !self.line.is_empty() && !self.line.ends_with([' ', '\n']) {
            self.line.push(' ');
        }
        let joined = words.join(" ");
        if self.line.is_empty() && self.lead.is_empty() {
            self.line.push_str(&escape_line(&joined));
        } else {
            push_inline(&mut self.line, &joined);
        }
        if ends {
            self.line.push(' ');
        }
    }

    fn open_mark(&mut self, mark: &'static str) {
        if self.pre.is_some() {
            return;
        }
        if self.closed == Some((self.line.len(), mark)) {
            self.line.truncate(self.line.len() - end_of(mark).len());
            self.marks.push((mark, 0));
        } else {
            self.line.push_str(mark);
            self.marks.push((mark, self.line.len()));
        }
        self.closed = None;
    }

    /// Ends the innermost `mark`. It must touch the word it marks, so the space before it moves behind it; a mark with nothing in it goes.
    fn close_mark(&mut self, mark: &'static str) {
        let Some(at) = self.marks.iter().rposition(|(m, _)| *m == mark) else { return };
        let (_, from) = self.marks.remove(at);
        if from > 0 && self.line.get(from..).is_none_or(|inside| inside.trim().is_empty()) {
            self.line.truncate(from.saturating_sub(mark.len()));
            return;
        }
        let spaces = self.line.ends_with(' ');
        while self.line.ends_with(' ') {
            self.line.pop();
        }
        self.line.push_str(end_of(mark));
        self.closed = Some((self.line.len(), mark));
        if spaces {
            self.line.push(' ');
        }
    }

    fn write_table(&mut self) {
        let Some(rows) = self.table.take() else { return };
        let rows: Vec<Vec<String>> = rows.into_iter().filter(|r| r.iter().any(|c| !c.trim().is_empty())).collect();
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return;
        }
        let mut text = String::new();
        for (n, row) in rows.iter().enumerate() {
            text.push('|');
            for i in 0..width {
                let cell = row.get(i).map_or("", String::as_str).replace('|', "\\|").replace('\n', " ");
                text.push_str(&format!(" {} |", cell.trim()));
            }
            text.push('\n');
            if n == 0 {
                text.push('|');
                text.push_str(&" --- |".repeat(width));
                text.push('\n');
            }
        }
        if !self.out.is_empty() {
            self.out.push_str("\n\n");
        }
        self.tight = false;
        self.out.push_str(text.trim_end());
    }
}

/// What ends an inline mark.
fn end_of(mark: &'static str) -> &'static str {
    if mark == "<u>" {
        "</u>"
    } else {
        mark
    }
}

/// The page or note body `html` as Markdown. `on_file` decides what an image's address becomes (an asset's mark, or the address).
#[must_use]
pub fn to_markdown(html: &str, on_file: OnFile<'_>) -> String {
    let mut w = Writer { out: String::new(), line: String::new(), lead: String::new(), lists: Vec::new(), quote: 0, table: None, pre: None, tight: false, marks: Vec::new(), closed: None, ended: 0 };
    // one entry per open link: where its text begins and its address
    let mut links: Vec<Option<(usize, usize, String, bool)>> = Vec::new();
    for piece in pieces(html) {
        match piece {
            Piece::Text(text) => w.text(&text),
            Piece::Open { name, attrs, closed } => match name.as_str() {
                "p" | "div" | "section" | "article" | "header" | "footer" | "figure" | "figcaption" | "body" | "address" | "details" | "summary" | "dl" | "dt" | "dd" => {
                    if w.lead.is_empty() || !w.line.trim().is_empty() {
                        w.flush();
                    }
                }
                "br" => {
                    if let Some(pre) = &mut w.pre {
                        pre.push('\n');
                    } else if w.table.is_some() {
                        w.line.push(' ');
                    } else {
                        w.flush();
                    }
                }
                "hr" => {
                    w.flush();
                    if w.table.is_none() {
                        w.out.push_str(if w.out.is_empty() { "---" } else { "\n\n---" });
                        w.tight = false;
                    }
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    w.flush();
                    let level = name[1..].parse().unwrap_or(1usize);
                    w.lead = format!("{} ", "#".repeat(level));
                }
                "ul" | "ol" => {
                    w.flush();
                    let start = Piece::attr(&attrs, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
                    if !closed && w.lists.len() < 64 {
                        w.lists.push((name == "ol").then_some(start));
                    }
                }
                "li" => {
                    w.flush();
                    let depth = w.lists.len().clamp(1, MAX_DEPTH) - 1;
                    let checked = Piece::attr(&attrs, "aria-checked").or_else(|| Piece::attr(&attrs, "data-checked"));
                    let class = Piece::attr(&attrs, "class").unwrap_or_default();
                    let mark = match (w.lists.last_mut(), checked) {
                        (_, Some(on)) => format!("- [{}] ", if on == "true" { 'x' } else { ' ' }),
                        (Some(Some(n)), None) => {
                            let mark = format!("{n}. ");
                            *n = n.saturating_add(1);
                            mark
                        }
                        _ if class.split_whitespace().any(|c| c == "checked") => String::from("- [x] "),
                        _ if class.split_whitespace().any(|c| c == "unchecked") => String::from("- [ ] "),
                        _ => String::from("- "),
                    };
                    w.lead = format!("{}{mark}", "    ".repeat(depth));
                }
                "input" => {
                    if Piece::attr(&attrs, "type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox")) {
                        let mark = if Piece::attr(&attrs, "checked").is_some() { "[x] " } else { "[ ] " };
                        if w.lead.trim_end().ends_with('-') && w.line.trim().is_empty() {
                            w.lead.push_str(mark);
                        }
                    }
                }
                "blockquote" => {
                    w.flush();
                    w.quote += 1;
                }
                "b" | "strong" => w.open_mark("**"),
                "i" | "em" => w.open_mark("*"),
                "s" | "del" | "strike" => w.open_mark("~~"),
                "u" => w.open_mark("<u>"),
                "pre" => {
                    w.flush();
                    w.pre = Some(String::new());
                }
                "table" => {
                    w.flush();
                    if w.table.is_none() {
                        w.table = Some(Vec::new());
                    }
                }
                "tr" => {
                    w.flush();
                    if let Some(rows) = &mut w.table {
                        rows.push(Vec::new());
                    }
                }
                "td" | "th" => {
                    w.flush();
                    if let Some(rows) = &mut w.table {
                        if rows.is_empty() {
                            rows.push(Vec::new());
                        }
                        if let Some(row) = rows.last_mut() {
                            row.push(String::new());
                        }
                    }
                }
                "a" => {
                    let href = Piece::attr(&attrs, "href").unwrap_or_default().to_string();
                    let file = Piece::attr(&attrs, "download").map(str::to_string);
                    if w.pre.is_some() || href.is_empty() {
                        links.push(None);
                    } else {
                        let to = match &file {
                            Some(name) => on_file(&href, name),
                            None => href,
                        };
                        // an address that is none a note may open ("javascript:") stays out; the words stay
                        let open = to.starts_with('\u{1}') || ["http://", "https://", "mailto:", "tel:"].iter().any(|p| to.to_ascii_lowercase().starts_with(p));
                        links.push(Some((w.ended, w.line.len(), to, open)));
                    }
                }
                // a film, a sound, an embedded file: a file of the note; an embedded page: a link
                "video" | "audio" | "source" | "embed" | "object" | "iframe" => {
                    let src = Piece::attr(&attrs, if name == "object" { "data" } else { "src" }).unwrap_or_default();
                    let called = ["title", "aria-label"].iter().find_map(|a| Piece::attr(&attrs, a)).unwrap_or_default();
                    let to = if src.is_empty() || name == "iframe" { src.to_string() } else { on_file(src, called) };
                    if to.starts_with('\u{1}') || to.starts_with("http://") || to.starts_with("https://") {
                        let last = src.split(['?', '#']).next().and_then(|s| s.rsplit('/').next()).unwrap_or_default();
                        let mut said = String::new();
                        push_inline(&mut said, if !called.is_empty() { called } else if src.starts_with("blob:") || src.starts_with("data:") || last.is_empty() { name.as_str() } else { last });
                        w.line.push_str(&format!("[{said}]({})", address(&to)));
                    }
                }
                "img" => {
                    let src = Piece::attr(&attrs, "src").unwrap_or_default();
                    let alt = Piece::attr(&attrs, "alt").unwrap_or_default();
                    if !src.is_empty() {
                        let to = on_file(src, Piece::attr(&attrs, "download").filter(|d| !d.is_empty()).unwrap_or(alt));
                        if !to.is_empty() {
                            let mut said = String::new();
                            push_inline(&mut said, alt);
                            w.line.push_str(&format!("![{said}]({})", address(&to)));
                        }
                    }
                }
                _ => {}
            },
            Piece::Close(name) => match name.as_str() {
                "p" | "div" | "section" | "article" | "header" | "footer" | "figure" | "figcaption" | "body" | "address" | "details" | "summary" | "dt" | "dd" | "dl" => {
                    if w.table.is_none() {
                        w.flush();
                    } else if !w.line.is_empty() {
                        w.line.push(' ');
                    }
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "td" | "th" => w.flush(),
                "ul" | "ol" => {
                    w.flush();
                    w.lists.pop();
                    if w.lists.is_empty() {
                        w.tight = false;
                    }
                }
                "blockquote" => {
                    w.flush();
                    w.quote = w.quote.saturating_sub(1);
                }
                "b" | "strong" => w.close_mark("**"),
                "i" | "em" => w.close_mark("*"),
                "s" | "del" | "strike" => w.close_mark("~~"),
                "u" => w.close_mark("<u>"),
                "pre" => {
                    if let Some(code) = w.pre.take() {
                        let fence = if code.contains("```") { "~~~~" } else { "```" };
                        if !w.out.is_empty() {
                            w.out.push_str("\n\n");
                        }
                        w.out.push_str(&format!("{fence}\n{}\n{fence}", code.trim_matches('\n')));
                        w.tight = false;
                    }
                }
                "table" => {
                    w.flush();
                    w.write_table();
                }
                "a" => {
                    if let Some(Some((ended, from, to, true))) = links.pop() {
                        if ended != w.ended {
                            // a link over two paragraphs: its words are written already, the address follows them
                            w.line.push_str(&format!(" ({})", escape(&to).replace('\u{1}', "")));
                        } else if w.line.is_char_boundary(from) && from <= w.line.len() {
                            let said = w.line.split_off(from);
                            let said = if said.trim().is_empty() { escape(&to).replace('\u{1}', "") } else { said.trim().to_string() };
                            w.line.push_str(&format!("[{said}]({})", address(&to)));
                        }
                    }
                }
                _ => {}
            },
        }
    }
    if let Some(code) = w.pre.take() {
        w.text(&code);
    }
    w.flush();
    w.write_table();
    w.out
}

#[cfg(test)]
#[path = "html_test.rs"]
mod html_test;
