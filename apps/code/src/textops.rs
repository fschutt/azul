//! The editing commands that are not typing: motion by line, buffer and blank line, select and duplicate
//! a line, kill a word or the rest of a line, upper / lower / capitalize a word,
//! move a line, toggle a comment, fill a paragraph, re-indent. Plain Rust over the lines of the file in
//! front, as [`crate::keyrow`] is: what a command does as the edits the buffer takes
//! ([`crate::buffer::Edit`], positions before them, the last in the text first), where the selection
//! goes afterwards, and the text a kill took (for the clipboard). The window's side is
//! [`crate::app::Doc::run_text`].
//!
//! Columns are BYTE offsets into a line, as everywhere in AzCode. A word is letters, digits and `_`, the
//! way the code view's own word jumps count. Every scan across lines is capped ([`SCAN_LINES`]), so a
//! file of a million blank lines never makes a command slow.

use crate::buffer::{Edit, Pos};

/// The most lines one command looks across (a blank-line search, a word that is lines away).
pub const SCAN_LINES: usize = 20_000;

/// The most lines a paragraph is filled over.
pub const FILL_LINES: usize = 2_000;

/// The columns a paragraph is filled to when the settings do not say.
pub const FILL_COLUMN: usize = 80;

/// What a command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCommand {
    /// One character left (at a line's start, to the end of the line before).
    CharLeft,
    /// One character right (at a line's end, to the start of the next).
    CharRight,
    /// One line up, to the same character column.
    LineUp,
    /// One line down, to the same character column.
    LineDown,
    /// To the start of the line.
    LineStart,
    /// To the end of the line.
    LineEnd,
    /// To the start of the file.
    BufferStart,
    /// To the end of the file.
    BufferEnd,
    /// To the nearest line above that holds only white space.
    BlankLineUp,
    /// To the nearest line below that holds only white space.
    BlankLineDown,
    /// One word left.
    WordLeft,
    /// One word right.
    WordRight,
    /// The caret's line selected (without its break).
    SelectLine,
    /// The whole file selected.
    SelectAll,
    /// The caret's line, or the lines the selection touches, copied under themselves.
    DuplicateLine,
    /// The word after the caret removed.
    KillWord,
    /// The word before the caret removed.
    KillWordBack,
    /// The rest of the line removed; at its end, the break.
    KillLine,
    /// The word after the caret in upper case, the caret after it.
    UpcaseWord,
    /// The word after the caret in lower case, the caret after it.
    DowncaseWord,
    /// The word after the caret with a capital first letter, the caret after it.
    CapitalizeWord,
    /// The lines the selection touches one line up.
    MoveLineUp,
    /// The lines the selection touches one line down.
    MoveLineDown,
    /// The lines the selection touches commented, or uncommented when all are.
    ToggleComment,
    /// The comment block or paragraph at the caret wrapped to the fill column.
    FillParagraph,
    /// The lines the selection touches indented by their neighbours and braces.
    Reindent,
}

impl TextCommand {
    /// Its id (`line-start`): what the keymap and the palette name it by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            TextCommand::CharLeft => "char-left",
            TextCommand::CharRight => "char-right",
            TextCommand::LineUp => "line-up",
            TextCommand::LineDown => "line-down",
            TextCommand::LineStart => "line-start",
            TextCommand::LineEnd => "line-end",
            TextCommand::BufferStart => "buffer-start",
            TextCommand::BufferEnd => "buffer-end",
            TextCommand::BlankLineUp => "blank-line-up",
            TextCommand::BlankLineDown => "blank-line-down",
            TextCommand::WordLeft => "word-left",
            TextCommand::WordRight => "word-right",
            TextCommand::SelectLine => "select-line",
            TextCommand::SelectAll => "select-all",
            TextCommand::DuplicateLine => "duplicate-line",
            TextCommand::KillWord => "kill-word",
            TextCommand::KillWordBack => "kill-word-back",
            TextCommand::KillLine => "kill-line",
            TextCommand::UpcaseWord => "upcase-word",
            TextCommand::DowncaseWord => "downcase-word",
            TextCommand::CapitalizeWord => "capitalize-word",
            TextCommand::MoveLineUp => "move-line-up",
            TextCommand::MoveLineDown => "move-line-down",
            TextCommand::ToggleComment => "toggle-comment",
            TextCommand::FillParagraph => "fill-paragraph",
            TextCommand::Reindent => "reindent",
        }
    }

    /// Whether it moves the caret and changes nothing (a mark extends it).
    #[must_use]
    pub const fn is_motion(self) -> bool {
        matches!(
            self,
            TextCommand::CharLeft
                | TextCommand::CharRight
                | TextCommand::LineUp
                | TextCommand::LineDown
                | TextCommand::LineStart
                | TextCommand::LineEnd
                | TextCommand::BufferStart
                | TextCommand::BufferEnd
                | TextCommand::BlankLineUp
                | TextCommand::BlankLineDown
                | TextCommand::WordLeft
                | TextCommand::WordRight
        )
    }
}

/// Every command, in the order the command palette lists them.
pub static ALL: &[TextCommand] = &[
    TextCommand::CharLeft,
    TextCommand::CharRight,
    TextCommand::LineUp,
    TextCommand::LineDown,
    TextCommand::LineStart,
    TextCommand::LineEnd,
    TextCommand::BufferStart,
    TextCommand::BufferEnd,
    TextCommand::BlankLineUp,
    TextCommand::BlankLineDown,
    TextCommand::WordLeft,
    TextCommand::WordRight,
    TextCommand::SelectLine,
    TextCommand::SelectAll,
    TextCommand::DuplicateLine,
    TextCommand::KillWord,
    TextCommand::KillWordBack,
    TextCommand::KillLine,
    TextCommand::UpcaseWord,
    TextCommand::DowncaseWord,
    TextCommand::CapitalizeWord,
    TextCommand::MoveLineUp,
    TextCommand::MoveLineDown,
    TextCommand::ToggleComment,
    TextCommand::FillParagraph,
    TextCommand::Reindent,
];

/// The extension of a file name, lower case (`Makefile` and `Dockerfile` count as their own).
fn kind_of(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    if lower.starts_with("dockerfile") || lower.starts_with("containerfile") {
        return "dockerfile".to_string();
    }
    match lower.rsplit_once('.') {
        Some((_, ext)) => ext.to_string(),
        None => lower,
    }
}

/// The line comment of the file's language (`//`, `#`, `--`); empty for a language that is not known.
#[must_use]
pub fn comment_for(file_name: &str) -> &'static str {
    match kind_of(file_name).as_str() {
        "rs" | "go" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "java" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "kt" | "swift"
        | "proto" | "mod" | "work" | "zig" | "scala" | "cs" | "dart" | "php" | "gradle" | "groovy" | "v" | "odin" | "m" | "mm" => "//",
        "py" | "sh" | "bash" | "zsh" | "yaml" | "yml" | "toml" | "rb" | "pl" | "mk" | "makefile" | "dockerfile" | "conf" | "tf" | "r"
        | "nim" | "cr" | "gitignore" | "env" | "tpl" | "lock" => "#",
        "lua" | "sql" | "hs" | "elm" | "ada" | "adb" | "ads" => "--",
        _ => "",
    }
}

/// Whether the file's language is indented with tabs (Go, Makefile, TSV): no tab of it is turned into
/// spaces, and the first level of indentation is a tab.
#[must_use]
pub fn tabs_for(file_name: &str) -> bool {
    matches!(kind_of(file_name).as_str(), "go" | "mk" | "makefile" | "tsv" | "tab" | "gomod" | "mod" | "sum")
}

/// Whether a block of plain lines may be filled in the file (text and Markdown, not code).
#[must_use]
pub fn fill_plain_for(file_name: &str) -> bool {
    matches!(kind_of(file_name).as_str(), "txt" | "md" | "markdown" | "rst" | "text")
}

/// The most lines [`untabify`] changes at once.
pub const UNTABIFY_LINES: usize = 50_000;

/// `text` (one line) with every tab turned into spaces up to the next tab stop of `tab` columns.
#[must_use]
pub fn untabify_line(text: &str, tab: usize) -> String {
    let tab = tab.max(1);
    let mut out = String::with_capacity(text.len() + 8);
    let mut column = 0usize;
    for c in text.chars() {
        if c == '\t' {
            let spaces = tab - column % tab;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(c);
            column += 1;
        }
    }
    out
}

/// The edits that turn every tab of the file into spaces up to the next tab stop of `tab` columns (the
/// last in the text first), and whether the cap [`UNTABIFY_LINES`] stopped it.
#[must_use]
pub fn untabify(lines: &dyn Fn(usize) -> String, count: usize, tab: usize) -> (Vec<Edit>, bool) {
    let mut edits = Vec::new();
    let mut capped = false;
    for l in 0..count {
        let text = lines(l);
        if !text.contains('\t') {
            continue;
        }
        if edits.len() >= UNTABIFY_LINES {
            capped = true;
            break;
        }
        edits.push(Edit::new(Pos::new(l, 0), Pos::new(l, text.len()), &untabify_line(&text, tab)));
    }
    edits.reverse();
    (edits, capped)
}

/// What a command needs to know of the file and the settings.
pub struct Ctx<'a> {
    /// Line `i` of the file, without its break.
    pub lines: &'a dyn Fn(usize) -> String,
    /// How many lines the file has.
    pub count: usize,
    /// The columns between two tab stops.
    pub tab: usize,
    /// A file that is indented with tabs (Go, Makefile): the first level of indentation is a tab.
    pub tabs: bool,
    /// The line comment of the file's language (`//`, `#`), empty when it has none.
    pub comment: &'a str,
    /// The columns a paragraph is filled to.
    pub fill_column: usize,
    /// Whether a paragraph of plain lines (no comment mark) may be filled (text and Markdown files).
    pub fill_plain: bool,
}

/// What a command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// The edits, as the buffer takes them (positions before, the last in the text first).
    pub edits: Vec<Edit>,
    /// Where the selection starts afterwards.
    pub anchor: Pos,
    /// Where the caret is afterwards.
    pub head: Pos,
    /// The text a kill took, for the clipboard.
    pub killed: Option<String>,
}

impl Done {
    fn at(head: Pos, anchor: Pos) -> Done {
        Done { edits: Vec::new(), anchor, head, killed: None }
    }

    fn edit(edits: Vec<Edit>, anchor: Pos, head: Pos) -> Done {
        Done { edits, anchor, head, killed: None }
    }
}

/// Whether `c` is part of a word.
#[must_use]
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `column` moved back onto a character boundary of `line`, and no further than its end.
fn on_boundary(line: &str, column: usize) -> usize {
    let mut c = column.min(line.len());
    while c > 0 && !line.is_char_boundary(c) {
        c -= 1;
    }
    c
}

/// Whether `line` holds nothing but white space.
fn blank(line: &str) -> bool {
    line.chars().all(char::is_whitespace)
}

/// The white space a line starts with.
fn indent_of(line: &str) -> &str {
    let n = line.len() - line.trim_start_matches([' ', '\t']).len();
    &line[..n]
}

/// One level of indentation after `line`'s own: a tab where the line is indented with tabs (or the
/// file is), else `tab` spaces.
fn unit_after(line: &str, tab: usize, tabs: bool) -> String {
    if line.starts_with('\t') || (tabs && !line.starts_with(' ')) {
        "\t".to_string()
    } else {
        " ".repeat(tab.max(1))
    }
}

/// The text from `from` to `to` (`from <= to`).
fn text_between(ctx: &Ctx, from: Pos, to: Pos) -> String {
    if from.line == to.line {
        let line = (ctx.lines)(from.line);
        return line[on_boundary(&line, from.column)..on_boundary(&line, to.column)].to_string();
    }
    let mut out = String::new();
    let first = (ctx.lines)(from.line);
    out.push_str(&first[on_boundary(&first, from.column)..]);
    for l in from.line + 1..to.line.min(ctx.count) {
        out.push('\n');
        out.push_str(&(ctx.lines)(l));
    }
    out.push('\n');
    let last = (ctx.lines)(to.line);
    out.push_str(&last[..on_boundary(&last, to.column)]);
    out
}

/// The end of line `line`.
fn line_end(ctx: &Ctx, line: usize) -> Pos {
    Pos::new(line, (ctx.lines)(line).len())
}

/// The end of the file.
fn buffer_end(ctx: &Ctx) -> Pos {
    line_end(ctx, ctx.count.saturating_sub(1))
}

/// The first word at or after `from`: its start and its end (looking over at most [`SCAN_LINES`] lines).
fn word_after(ctx: &Ctx, from: Pos) -> Option<(Pos, Pos)> {
    let last = ctx.count.saturating_sub(1);
    for line in from.line..from.line.saturating_add(SCAN_LINES) {
        if line > last {
            return None;
        }
        let column = if line == from.line { from.column } else { 0 };
        let text = (ctx.lines)(line);
        let start_at = on_boundary(&text, column);
        let rest = &text[start_at..];
        if let Some(offset) = rest.find(is_word) {
            let begin = start_at + offset;
            let tail = &text[begin..];
            let len = tail.find(|c: char| !is_word(c)).unwrap_or(tail.len());
            return Some((Pos::new(line, begin), Pos::new(line, begin + len)));
        }
    }
    None
}

/// The last word that starts before `from`: its start and its end.
fn word_before(ctx: &Ctx, from: Pos) -> Option<(Pos, Pos)> {
    let mut line = from.line.min(ctx.count.saturating_sub(1));
    let mut column = from.column;
    for _ in 0..SCAN_LINES {
        let text = (ctx.lines)(line);
        let upto = on_boundary(&text, column);
        let head = &text[..upto];
        if let Some(end_char) = head.char_indices().rev().find(|(_, c)| is_word(*c)) {
            let end = end_char.0 + end_char.1.len_utf8();
            let start = head[..end]
                .char_indices()
                .rev()
                .take_while(|(_, c)| is_word(*c))
                .last()
                .map_or(end, |(i, _)| i);
            return Some((Pos::new(line, start), Pos::new(line, end)));
        }
        if line == 0 {
            return None;
        }
        line -= 1;
        column = usize::MAX;
    }
    None
}

/// The lines a selection covers: its first to its last, the last left out when the selection ends at its
/// very start.
fn covered(start: Pos, end: Pos) -> (usize, usize) {
    if end.line > start.line && end.column == 0 {
        (start.line, end.line - 1)
    } else {
        (start.line, end.line)
    }
}

/// `p` moved by the signed `delta` columns when it lies on `line` at or after `from`.
fn shifted(p: Pos, line: usize, from: usize, delta: isize) -> Pos {
    if p.line == line && p.column >= from {
        Pos::new(p.line, p.column.saturating_add_signed(delta))
    } else {
        p
    }
}

/// `p` one character to the left (over a line break at a line's start; the file's start stays).
fn char_left(ctx: &Ctx, p: Pos) -> Pos {
    let line = (ctx.lines)(p.line);
    let column = on_boundary(&line, p.column);
    if column > 0 {
        let prev = line[..column].char_indices().next_back().map_or(0, |(i, _)| i);
        Pos::new(p.line, prev)
    } else if p.line > 0 {
        Pos::new(p.line - 1, (ctx.lines)(p.line - 1).len())
    } else {
        p
    }
}

/// `p` one character to the right (over a line break at a line's end; the file's end stays).
fn char_right(ctx: &Ctx, p: Pos) -> Pos {
    let line = (ctx.lines)(p.line);
    let column = on_boundary(&line, p.column);
    if column < line.len() {
        let width = line[column..].chars().next().map_or(1, char::len_utf8);
        Pos::new(p.line, column + width)
    } else if p.line + 1 < ctx.count {
        Pos::new(p.line + 1, 0)
    } else {
        p
    }
}

/// `p` one line down (or up) at the same character column, or the line's end when it is shorter; on
/// the first line up goes to its start, on the last line down to its end.
fn line_step(ctx: &Ctx, p: Pos, down: bool) -> Pos {
    let line = (ctx.lines)(p.line);
    let chars = line[..on_boundary(&line, p.column)].chars().count();
    let target = if down {
        if p.line + 1 >= ctx.count {
            return line_end(ctx, p.line);
        }
        p.line + 1
    } else {
        if p.line == 0 {
            return Pos::new(0, 0);
        }
        p.line - 1
    };
    let text = (ctx.lines)(target);
    let column = text.char_indices().nth(chars).map_or(text.len(), |(i, _)| i);
    Pos::new(target, column)
}

/// Runs `cmd` with `anchor` and `head` the selection. `extend` keeps the anchor on a motion (a mark is
/// set). `None` when it does nothing.
#[must_use]
pub fn run(cmd: TextCommand, ctx: &Ctx, anchor: Pos, head: Pos, extend: bool) -> Option<Done> {
    if ctx.count == 0 {
        return None;
    }
    let last = ctx.count - 1;
    let head = Pos::new(head.line.min(last), head.column);
    let anchor = Pos::new(anchor.line.min(last), anchor.column);
    let (start, end) = if anchor <= head { (anchor, head) } else { (head, anchor) };
    let go = |to: Pos| Some(Done::at(to, if extend { anchor } else { to }));
    match cmd {
        TextCommand::CharLeft => go(char_left(ctx, head)),
        TextCommand::CharRight => go(char_right(ctx, head)),
        TextCommand::LineUp => go(line_step(ctx, head, false)),
        TextCommand::LineDown => go(line_step(ctx, head, true)),
        TextCommand::LineStart => go(Pos::new(head.line, 0)),
        TextCommand::LineEnd => go(line_end(ctx, head.line)),
        TextCommand::BufferStart => go(Pos::new(0, 0)),
        TextCommand::BufferEnd => go(buffer_end(ctx)),
        TextCommand::BlankLineUp => {
            let from = head.line.saturating_sub(SCAN_LINES);
            let found = (from..head.line).rev().find(|l| blank(&(ctx.lines)(*l)));
            go(Pos::new(found.unwrap_or(0), 0))
        }
        TextCommand::BlankLineDown => {
            let to = (head.line + 1 + SCAN_LINES).min(ctx.count);
            let found = (head.line + 1..to).find(|l| blank(&(ctx.lines)(*l)));
            match found {
                Some(l) => go(Pos::new(l, 0)),
                None => go(buffer_end(ctx)),
            }
        }
        TextCommand::WordLeft => match word_before(ctx, head) {
            Some((s, _)) => go(s),
            None => go(Pos::new(0, 0)),
        },
        TextCommand::WordRight => match word_after(ctx, head) {
            Some((_, e)) => go(e),
            None => go(buffer_end(ctx)),
        },
        TextCommand::SelectLine => {
            let to = line_end(ctx, head.line);
            Some(Done::at(to, Pos::new(head.line, 0)))
        }
        TextCommand::SelectAll => Some(Done::at(buffer_end(ctx), Pos::new(0, 0))),
        TextCommand::DuplicateLine => {
            let (first, tail) = covered(start, end);
            let tail = tail.min(last);
            let mut copy = String::new();
            for l in first..=tail {
                copy.push('\n');
                copy.push_str(&(ctx.lines)(l));
            }
            let at = line_end(ctx, tail);
            Some(Done::edit(vec![Edit::new(at, at, &copy)], anchor, head))
        }
        TextCommand::KillWord => {
            let (_, e) = word_after(ctx, head)?;
            let killed = text_between(ctx, head, e);
            Some(Done { edits: vec![Edit::new(head, e, "")], anchor: head, head, killed: Some(killed) })
        }
        TextCommand::KillWordBack => {
            let (s, _) = word_before(ctx, head)?;
            let killed = text_between(ctx, s, head);
            Some(Done { edits: vec![Edit::new(s, head, "")], anchor: s, head: s, killed: Some(killed) })
        }
        TextCommand::KillLine => {
            let text = (ctx.lines)(head.line);
            let column = on_boundary(&text, head.column);
            let (to, killed) = if column < text.len() {
                (Pos::new(head.line, text.len()), text[column..].to_string())
            } else if head.line < last {
                (Pos::new(head.line + 1, 0), "\n".to_string())
            } else {
                return None;
            };
            let at = Pos::new(head.line, column);
            Some(Done { edits: vec![Edit::new(at, to, "")], anchor: at, head: at, killed: Some(killed) })
        }
        TextCommand::UpcaseWord | TextCommand::DowncaseWord | TextCommand::CapitalizeWord => {
            let (s, e) = word_after(ctx, head)?;
            let text = (ctx.lines)(s.line);
            let from = s.column;
            let word = &text[from..e.column];
            let changed: String = match cmd {
                TextCommand::UpcaseWord => word.to_uppercase(),
                TextCommand::DowncaseWord => word.to_lowercase(),
                _ => {
                    let mut chars = word.chars();
                    match chars.next() {
                        Some(c) => c.to_uppercase().chain(chars.as_str().to_lowercase().chars()).collect(),
                        None => String::new(),
                    }
                }
            };
            let edits = if changed == word { Vec::new() } else { vec![Edit::new(Pos::new(s.line, from), e, &changed)] };
            let after = Pos::new(e.line, from + changed.len());
            Some(Done::edit(edits, after, after))
        }
        TextCommand::MoveLineUp => {
            let (first, tail) = covered(start, end);
            let tail = tail.min(last);
            if first == 0 {
                return None;
            }
            let above = (ctx.lines)(first - 1);
            let mut text = String::new();
            for l in first..=tail {
                text.push_str(&(ctx.lines)(l));
                text.push('\n');
            }
            text.push_str(&above);
            let edit = Edit::new(Pos::new(first - 1, 0), line_end(ctx, tail), &text);
            let up = |p: Pos| Pos::new(p.line.saturating_sub(1), p.column);
            Some(Done::edit(vec![edit], up(anchor), up(head)))
        }
        TextCommand::MoveLineDown => {
            let (first, tail) = covered(start, end);
            let tail = tail.min(last);
            if tail >= last {
                return None;
            }
            let below = (ctx.lines)(tail + 1);
            let mut text = below;
            for l in first..=tail {
                text.push('\n');
                text.push_str(&(ctx.lines)(l));
            }
            let edit = Edit::new(Pos::new(first, 0), line_end(ctx, tail + 1), &text);
            let down = |p: Pos| Pos::new(p.line + 1, p.column);
            Some(Done::edit(vec![edit], down(anchor), down(head)))
        }
        TextCommand::ToggleComment => toggle_comment(ctx, anchor, head, start, end),
        TextCommand::FillParagraph => fill_paragraph(ctx, head),
        TextCommand::Reindent => reindent(ctx, anchor, head, start, end),
    }
}

/// The lines of a selection commented with the language's line comment, or uncommented when every
/// non-blank one is.
fn toggle_comment(ctx: &Ctx, anchor: Pos, head: Pos, start: Pos, end: Pos) -> Option<Done> {
    let mark = ctx.comment;
    if mark.is_empty() {
        return None;
    }
    let (first, tail) = covered(start, end);
    let tail = tail.min(ctx.count - 1);
    let lines: Vec<String> = (first..=tail).map(|l| (ctx.lines)(l)).collect();
    let live: Vec<&String> = lines.iter().filter(|l| !blank(l)).collect();
    if live.is_empty() {
        return None;
    }
    let has_mark = |l: &str| l[indent_of(l).len()..].starts_with(mark);
    let all = live.iter().all(|l| has_mark(l));
    let column = live.iter().map(|l| indent_of(l).len()).min().unwrap_or(0);
    let mut edits = Vec::new();
    let (mut a, mut h) = (anchor, head);
    for (i, text) in lines.iter().enumerate().rev() {
        let l = first + i;
        if blank(text) {
            continue;
        }
        if all {
            let at = indent_of(text).len();
            let after = &text[at + mark.len()..];
            let take = mark.len() + usize::from(after.starts_with(' '));
            edits.push(Edit::new(Pos::new(l, at), Pos::new(l, at + take), ""));
            let delta = -(take as isize);
            a = shifted(a, l, at + take, delta);
            h = shifted(h, l, at + take, delta);
        } else {
            let added = format!("{mark} ");
            edits.push(Edit::new(Pos::new(l, column), Pos::new(l, column), &added));
            let delta = added.len() as isize;
            a = shifted(a, l, column, delta);
            h = shifted(h, l, column, delta);
        }
    }
    Some(Done::edit(edits, a, h))
}

/// The comment mark a line starts with after its indent (`///`, `//!`, `//`, a lone `*` of a block
/// comment, or `#` where that is the language's comment) and the space after it: the whole prefix, kept
/// on every filled line.
fn comment_prefix(line: &str, comment: &str) -> Option<String> {
    let indent = indent_of(line);
    let rest = &line[indent.len()..];
    let marks: &[&str] = if comment == "#" { &["#"] } else { &["///", "//!", "//", "*"] };
    let found = marks.iter().find(|m| {
        rest.starts_with(**m) && (**m != "*" || rest.len() == 1 || rest[1..].starts_with(' '))
    })?;
    let after = &rest[found.len()..];
    let gap = after.len() - after.trim_start_matches(' ').len();
    Some(format!("{indent}{found}{}", &after[..gap.min(1)]))
}

/// The paragraph at the caret wrapped to the fill column: a block of comment lines with the same
/// prefix, or (where allowed) a block of plain lines.
fn fill_paragraph(ctx: &Ctx, head: Pos) -> Option<Done> {
    let text = (ctx.lines)(head.line);
    let prefix = comment_prefix(&text, ctx.comment);
    let body = |line: &str| -> Option<String> {
        match &prefix {
            Some(p) => {
                let same = comment_prefix(line, ctx.comment).as_deref() == Some(p.as_str());
                (same && !line[p.len().min(line.len())..].trim().is_empty()).then(|| line[p.len()..].trim().to_string())
            }
            None => (ctx.fill_plain && !blank(line) && comment_prefix(line, ctx.comment).is_none()).then(|| line.trim().to_string()),
        }
    };
    body(&text)?;
    let mut top = head.line;
    while top > 0 && head.line - top < FILL_LINES && body(&(ctx.lines)(top - 1)).is_some() {
        top -= 1;
    }
    let mut bottom = head.line;
    while bottom + 1 < ctx.count && bottom - head.line < FILL_LINES && body(&(ctx.lines)(bottom + 1)).is_some() {
        bottom += 1;
    }
    let lead = prefix.clone().unwrap_or_else(|| indent_of(&text).to_string());
    let width = ctx.fill_column.max(lead.len() + 10);
    let mut words: Vec<String> = Vec::new();
    for l in top..=bottom {
        if let Some(b) = body(&(ctx.lines)(l)) {
            words.extend(b.split_whitespace().map(str::to_string));
        }
    }
    let mut out = String::new();
    let mut line = lead.clone();
    let mut fresh = true;
    for word in &words {
        let need = word.chars().count() + usize::from(!fresh);
        if !fresh && line.chars().count() + need > width {
            out.push_str(line.trim_end());
            out.push('\n');
            line = lead.clone();
            fresh = true;
        }
        if !fresh {
            line.push(' ');
        }
        line.push_str(word);
        fresh = false;
    }
    out.push_str(line.trim_end());
    let from = Pos::new(top, 0);
    let to = line_end(ctx, bottom);
    let old = text_between(ctx, from, to);
    if old == out {
        return Some(Done::at(to, to));
    }
    let end_line = top + out.matches('\n').count();
    let end_col = out.rsplit('\n').next().map_or(0, str::len);
    let at = Pos::new(end_line, end_col);
    Some(Done::edit(vec![Edit::new(from, to, &out)], at, at))
}

/// The lines of a selection indented by the line above them and the braces around: one level deeper
/// after a line that ends with an opening brace, one back for a line that starts with a closing one.
fn reindent(ctx: &Ctx, anchor: Pos, head: Pos, start: Pos, end: Pos) -> Option<Done> {
    let (first, tail) = covered(start, end);
    let tail = tail.min(ctx.count - 1);
    // The reference: the nearest non-blank line above the first one.
    let mut above = first;
    let mut reference: Option<String> = None;
    while above > 0 && first - above < SCAN_LINES {
        above -= 1;
        let l = (ctx.lines)(above);
        if !blank(&l) {
            reference = Some(l);
            break;
        }
    }
    let mut edits = Vec::new();
    let (mut a, mut h) = (anchor, head);
    for l in first..=tail {
        let text = (ctx.lines)(l);
        if blank(&text) {
            continue;
        }
        let mut want = match &reference {
            Some(r) if r.trim_end().ends_with(['{', '(', '[']) => format!("{}{}", indent_of(r), unit_after(r, ctx.tab, ctx.tabs)),
            Some(r) => indent_of(r).to_string(),
            None => String::new(),
        };
        if text.trim_start().starts_with(['}', ')', ']']) {
            // One level back: take a tab, or up to `tab` spaces, off the indent.
            let drop = if want.ends_with('\t') { 1 } else { want.len().min(ctx.tab.max(1)) };
            want.truncate(want.len() - drop);
        }
        let have = indent_of(&text);
        if have != want {
            let delta = want.len() as isize - have.len() as isize;
            edits.push(Edit::new(Pos::new(l, 0), Pos::new(l, have.len()), &want));
            a = shifted(a, l, have.len(), delta);
            h = shifted(h, l, have.len(), delta);
        }
        reference = Some(format!("{want}{}", text.trim_start()));
    }
    if edits.is_empty() {
        return None;
    }
    edits.reverse();
    Some(Done::edit(edits, a, h))
}

#[cfg(test)]
#[path = "textops_test.rs"]
mod tests;
