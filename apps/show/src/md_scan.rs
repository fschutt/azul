//! A Markdown file of slides as lines: the front matter, the blocks between the separators, and
//! inside a block the fenced divs (`::: name` ... `:::`, Pandoc's form) and the comments. This is
//! what Markdown itself does not know; the text between is read by `md_read.rs`. Plain Rust (no
//! azul types); every loop is bounded by the number of lines, every nesting by [`MAX_DIV_DEPTH`].

use crate::{
    limits::{MAX_DIV_DEPTH, MAX_FRONT_MATTER_LINES},
    md_text::{looks_like_key_value, read_yaml_value},
};

/// What the front matter said, as written: the keys and their raw values, in order.
pub type Pairs = Vec<(String, String)>;

/// One slide's text: its lines, and the keys of the YAML block of its own that another tool
/// (Slidev) puts between two separators before the slide.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Block {
    pub lines: Vec<String>,
    pub yaml: Pairs,
}

/// A file split into its front matter and its slide blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scanned {
    /// The front matter's keys, in order; `None` when the file has none.
    pub front: Option<Pairs>,
    /// The front matter had more lines than [`MAX_FRONT_MATTER_LINES`]; the rest was left out.
    pub front_cut: bool,
    pub blocks: Vec<Block>,
    /// The file has at least one separator line between its blocks.
    pub has_separators: bool,
}

/// Whether `line` is a slide separator: three or more `-`, `*` or `_` (blanks between them
/// allowed) and nothing else, indented by at most three blanks.
#[must_use]
pub fn is_separator(line: &str) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return false;
    }
    let trimmed = line.trim();
    let Some(first) = trimmed.chars().next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut count = 0;
    for c in trimmed.chars() {
        if c == first {
            count += 1;
        } else if c != ' ' && c != '\t' {
            return false;
        }
    }
    count >= 3
}

/// The marker and length of a code fence that opens at `line` (three or more backticks or tildes).
fn fence_of(line: &str) -> Option<(char, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start_matches(' ');
    let marker = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let count = rest.chars().take_while(|c| *c == marker).count();
    // a backtick fence's info string has no backtick (else it is a code span)
    if count >= 3 && !(marker == '`' && rest[count..].contains('`')) {
        Some((marker, count))
    } else {
        None
    }
}

/// Whether `line` closes the fence `(marker, len)`.
fn closes_fence(line: &str, fence: (char, usize)) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return false;
    }
    let rest = line.trim();
    let count = rest.chars().take_while(|c| *c == fence.0).count();
    count >= fence.1 && rest.chars().all(|c| c == fence.0)
}

/// Whether `line` starts an HTML comment the way CommonMark does (an HTML block of its type 2):
/// `<!--` after at most three blanks. A `<!--` further in a line is text.
pub(crate) fn starts_comment(line: &str) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    indent <= 3 && line[indent..].starts_with("<!--")
}

/// Whether a comment is still open after `line`, given whether one was open before it: it ends at
/// the first line that holds `-->`.
pub(crate) fn comment_after(line: &str, open: bool) -> bool {
    if open {
        !line.contains("-->")
    } else {
        starts_comment(line) && !line.contains("-->")
    }
}

/// The lines between the separators of `lines`, which a code fence or a comment can hold without
/// being split.
fn split_blocks(lines: &[&str]) -> Vec<Vec<String>> {
    let mut blocks: Vec<Vec<String>> = vec![Vec::new()];
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;
    for &line in lines {
        if let Some(open) = fence {
            if closes_fence(line, open) {
                fence = None;
            }
        } else if in_comment {
            in_comment = comment_after(line, true);
        } else if let Some(open) = fence_of(line) {
            fence = Some(open);
        } else if is_separator(line) {
            blocks.push(Vec::new());
            continue;
        } else {
            in_comment = comment_after(line, false);
        }
        if let Some(last) = blocks.last_mut() {
            last.push(line.to_string());
        }
    }
    blocks
}

/// The `key: value` lines at the left margin of YAML lines: the pairs, or `None` when a line is
/// neither blank, nor a mapping line, nor a continuation (an indented line, a list item).
#[must_use]
pub fn yaml_pairs(lines: &[impl AsRef<str>]) -> Option<Pairs> {
    let mut out = Pairs::new();
    for line in lines {
        let line = line.as_ref();
        let text = line.trim_end();
        if text.trim().is_empty() {
            continue;
        }
        if text.starts_with([' ', '\t']) || text.trim_start().starts_with("- ") || text.trim_start() == "-" {
            continue;
        }
        if !looks_like_key_value(text) {
            return None;
        }
        let colon = text.find(':')?;
        out.push((text[..colon].trim().to_string(), read_yaml_value(&text[colon + 1..])));
    }
    Some(out)
}

/// The keys a block's own YAML (Slidev) or a comment may carry; a block whose lines are all
/// `key: value` and that has at least one of these is such a YAML block.
const SLIDE_KEYS: [&str; 11] = [
    "layout",
    "background",
    "backgroundcolor",
    "transition",
    "hide",
    "hidden",
    "section",
    "class",
    "clicks",
    "paginate",
    "image",
];

/// Whether `key` is a key of a slide's own YAML (compared without case, `_` and `-`).
#[must_use]
pub fn is_slide_key(key: &str) -> bool {
    let key: String = key.chars().filter(|c| *c != '_' && *c != '-').collect::<String>().to_ascii_lowercase();
    SLIDE_KEYS.contains(&key.as_str())
}

/// The file's front matter, when it starts with one: the lines between a first line `---` and the
/// next line `---`, all of them YAML. Returns the index of the first line after it.
fn front_matter(lines: &[&str]) -> Option<(Pairs, bool, usize)> {
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return None;
    }
    let close = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| matches!(l.trim_end(), "---" | "..."))
        .map(|(i, _)| i)?;
    let inner = &lines[1..close];
    let cut = inner.len() > MAX_FRONT_MATTER_LINES;
    let kept = &inner[..inner.len().min(MAX_FRONT_MATTER_LINES)];
    // a block of YAML with at least one key; a slide that happens to sit between two rules is no front matter
    let pairs = yaml_pairs(kept)?;
    if pairs.is_empty() && inner.iter().any(|l| !l.trim().is_empty()) {
        return None;
    }
    Some((pairs, cut, close + 1))
}

/// Splits a file: the front matter, then the blocks between the separators. Blank blocks at the
/// edges of the file are no slides; a blank block between two separators is an empty slide. A block
/// that is YAML of slide keys only (Slidev) belongs to the block after it.
#[must_use]
pub fn scan(text: &str) -> Scanned {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let (front, front_cut, start) = match front_matter(&lines) {
        Some((pairs, cut, next)) => (Some(pairs), cut, next),
        None => (None, false, 0),
    };
    let mut blocks: Vec<Vec<String>> = split_blocks(&lines[start..]);
    let has_separators = blocks.len() > 1;
    let blank = |b: &Vec<String>| b.iter().all(|l| l.trim().is_empty());
    let leading = blocks.iter().take_while(|b| blank(b)).count();
    blocks.drain(..leading);
    while blocks.last().is_some_and(blank) {
        blocks.pop();
    }
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    let mut carried: Pairs = Pairs::new();
    let count = blocks.len();
    for (i, lines) in blocks.into_iter().enumerate() {
        let pairs = yaml_pairs(&lines).filter(|p| !p.is_empty() && p.iter().any(|(k, _)| is_slide_key(k)));
        if let Some(pairs) = pairs.filter(|_| i + 1 < count && has_separators) {
            carried.extend(pairs);
            continue;
        }
        out.push(Block {
            lines,
            yaml: core::mem::take(&mut carried),
        });
    }
    Scanned {
        front,
        front_cut,
        blocks: out,
        has_separators,
    }
}

// ==== attributes ====

/// The attributes of a fenced div or a heading: `{.class #id key=value key="quoted value"}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attrs {
    pub classes: Vec<String>,
    pub id: Option<String>,
    pub pairs: Pairs,
}

impl Attrs {
    /// The value of `key`, compared without case.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }

    #[must_use]
    pub fn has_class(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c.eq_ignore_ascii_case(class))
    }
}

/// Reads the inside of `{...}` (without the braces).
#[must_use]
pub fn parse_attrs(inner: &str) -> Attrs {
    let mut attrs = Attrs::default();
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let mut quoted = false;
        while i < chars.len() && (quoted || !chars[i].is_whitespace()) {
            if chars[i] == '"' {
                quoted = !quoted;
            }
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        if let Some(class) = word.strip_prefix('.') {
            if !class.is_empty() {
                attrs.classes.push(class.to_string());
            }
        } else if let Some(id) = word.strip_prefix('#') {
            if !id.is_empty() {
                attrs.id = Some(id.to_string());
            }
        } else if let Some((key, value)) = word.split_once('=') {
            let value = value.trim_matches('"');
            if !key.is_empty() {
                attrs.pairs.push((key.to_string(), value.to_string()));
            }
        } else if !word.is_empty() {
            attrs.classes.push(word);
        }
    }
    attrs
}

// ==== fenced divs ====

/// A fenced div: its attributes and what is inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Div {
    pub attrs: Attrs,
    pub children: Vec<Seg>,
}

/// A piece of a block: lines of Markdown, or a fenced div.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seg {
    Lines(Vec<String>),
    Div(Div),
}

/// What a line is as far as fenced divs are concerned.
enum Fence {
    /// `::: name` or `::: {attrs}`.
    Open(Attrs),
    /// `:::` alone.
    Close,
}

fn div_fence(line: &str) -> Option<Fence> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim();
    let colons = rest.chars().take_while(|c| *c == ':').count();
    if colons < 3 {
        return None;
    }
    let after = rest[colons..].trim();
    // a closing run of colons may follow the attributes (`::: {.a} :::`): drop it
    let after = after.trim_end_matches(':').trim();
    if after.is_empty() {
        return Some(Fence::Close);
    }
    if let Some(inner) = after.strip_prefix('{').and_then(|a| a.strip_suffix('}')) {
        return Some(Fence::Open(parse_attrs(inner)));
    }
    if after.contains(char::is_whitespace) {
        return None;
    }
    Some(Fence::Open(Attrs {
        classes: vec![after.to_string()],
        ..Attrs::default()
    }))
}

/// Whether `line` opens a fenced div (`Some(true)`), closes one (`Some(false)`), or is neither.
pub(crate) fn div_fence_kind(line: &str) -> Option<bool> {
    div_fence(line).map(|f| matches!(f, Fence::Open(_)))
}

/// How many fenced divs a block had to cut to stay within [`MAX_DIV_DEPTH`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DivCuts(pub usize);

/// A block's lines as pieces: lines of Markdown and fenced divs, nested to [`MAX_DIV_DEPTH`]. A div
/// that is never closed ends with the block; a `:::` with nothing open is a line of text; a div
/// opened deeper than the cap is read as part of the div around it (its closing line is taken too).
#[must_use]
pub fn split_divs(lines: &[String]) -> (Vec<Seg>, DivCuts) {
    // the stack: the pieces of the block, then of each open div
    struct Open {
        attrs: Option<Attrs>,
        segs: Vec<Seg>,
    }
    fn push_line(segs: &mut Vec<Seg>, line: &str) {
        if let Some(Seg::Lines(last)) = segs.last_mut() {
            last.push(line.to_string());
        } else {
            segs.push(Seg::Lines(vec![line.to_string()]));
        }
    }
    let mut stack: Vec<Open> = vec![Open {
        attrs: None,
        segs: Vec::new(),
    }];
    let mut cuts = 0usize;
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;
    for line in lines {
        let verbatim = if let Some(open) = fence {
            if closes_fence(line, open) {
                fence = None;
            }
            true
        } else if in_comment {
            in_comment = comment_after(line, true);
            true
        } else if let Some(open) = fence_of(line) {
            fence = Some(open);
            true
        } else {
            false
        };
        if verbatim {
            if let Some(top) = stack.last_mut() {
                push_line(&mut top.segs, line);
            }
            continue;
        }
        match div_fence(line) {
            Some(Fence::Open(attrs)) => {
                if stack.len() > MAX_DIV_DEPTH {
                    // too deep: a placeholder that keeps the closing line in step
                    cuts += 1;
                    stack.push(Open {
                        attrs: None,
                        segs: Vec::new(),
                    });
                } else {
                    stack.push(Open {
                        attrs: Some(attrs),
                        segs: Vec::new(),
                    });
                }
            }
            Some(Fence::Close) if stack.len() > 1 => {
                if let Some(done) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        match done.attrs {
                            Some(attrs) => parent.segs.push(Seg::Div(Div {
                                attrs,
                                children: done.segs,
                            })),
                            // a cut div: its content joins the div around it
                            None => parent.segs.extend(done.segs),
                        }
                    }
                }
            }
            _ => {
                in_comment = comment_after(line, false);
                if let Some(top) = stack.last_mut() {
                    push_line(&mut top.segs, line);
                }
            }
        }
    }
    while stack.len() > 1 {
        if let Some(done) = stack.pop() {
            if let Some(parent) = stack.last_mut() {
                match done.attrs {
                    Some(attrs) => parent.segs.push(Seg::Div(Div {
                        attrs,
                        children: done.segs,
                    })),
                    None => parent.segs.extend(done.segs),
                }
            }
        }
    }
    let segs = stack.pop().map(|o| o.segs).unwrap_or_default();
    (segs, DivCuts(cuts))
}

// ==== comments ====

/// A piece of HTML that Markdown handed over: a comment (its inside, without `<!--` and `-->`), or
/// other HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Html {
    Comment(String),
    Other(String),
}

/// Splits the text of HTML blocks into its comments and the rest. A comment that is never closed
/// runs to the end of the text.
#[must_use]
pub fn split_html(html: &str) -> Vec<Html> {
    let mut out = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        match rest.find("<!--") {
            Some(at) => {
                let before = &rest[..at];
                if !before.trim().is_empty() {
                    out.push(Html::Other(before.trim().to_string()));
                }
                let after = &rest[at + 4..];
                match after.find("-->") {
                    Some(end) => {
                        out.push(Html::Comment(after[..end].to_string()));
                        rest = &after[end + 3..];
                    }
                    None => {
                        out.push(Html::Comment(after.to_string()));
                        rest = "";
                    }
                }
            }
            None => {
                if !rest.trim().is_empty() {
                    out.push(Html::Other(rest.trim().to_string()));
                }
                rest = "";
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "md_scan_test.rs"]
mod md_scan_test;
