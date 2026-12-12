//! Colours for the languages the grammar set of syntect does not have: TOML (and `Cargo.lock`), Dockerfile,
//! `go.mod` and `go.work`, Protocol Buffers and Helm templates (YAML with `{{ }}` actions).
//!
//! One small scanner per language, in plain std, by line: a line is coloured from the state the line above
//! left (a block comment, a multi-line string, an action that goes on, a Dockerfile line that is continued).
//! The state is `Copy + Eq`, so the highlighter keeps its checkpoints and converges after an edit exactly as
//! it does with syntect's states.
//!
//! The scanners never split a character: every run starts at an ASCII byte and ends at an ASCII byte or at the
//! end of the line. A line longer than [`MAX_LINE`] bytes is coloured up to there only.

use crate::highlight::{CodeSpan, TokenKind};

/// The most bytes of a line that are coloured.
pub const MAX_LINE: usize = 10_000;

/// A language of this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Toml,
    Dockerfile,
    GoMod,
    Proto,
    Helm,
}

/// Every language, in the order their ids follow the grammars of syntect.
pub static ALL: [Lang; 5] = [Lang::Toml, Lang::Dockerfile, Lang::GoMod, Lang::Proto, Lang::Helm];

impl Lang {
    /// The name the status bar shows.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Lang::Toml => "TOML",
            Lang::Dockerfile => "Dockerfile",
            Lang::GoMod => "Go Module",
            Lang::Proto => "Protocol Buffers",
            Lang::Helm => "Helm Template",
        }
    }

    /// The language of a file by its path (the folders count for Helm: `templates/`), if it is one of these.
    #[must_use]
    pub fn for_path(path: &str) -> Option<Lang> {
        let path = path.replace('\\', "/");
        let mut parts: Vec<&str> = path.split('/').collect();
        let file = parts.pop().unwrap_or("").to_ascii_lowercase();
        let ext = file.rsplit_once('.').map_or("", |(_, e)| e);
        if file == "go.mod" || file == "go.work" {
            return Some(Lang::GoMod);
        }
        if file == "dockerfile" || file == "containerfile" || file.starts_with("dockerfile.") || ext == "dockerfile" {
            return Some(Lang::Dockerfile);
        }
        if ext == "proto" {
            return Some(Lang::Proto);
        }
        if ext == "tpl" {
            return Some(Lang::Helm);
        }
        if matches!(ext, "yaml" | "yml" | "txt") && parts.iter().any(|p| p.eq_ignore_ascii_case("templates")) {
            return Some(Lang::Helm);
        }
        if ext == "toml" || file == "cargo.lock" || file == "rust-toolchain" || file == "pipfile" || file == "poetry.lock" {
            return Some(Lang::Toml);
        }
        None
    }
}

/// What a line leaves for the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Normal,
    /// Inside a `/* */` comment (Protocol Buffers).
    Block,
    /// Inside a `"""` or `'''` string (TOML); the quote.
    Triple(u8),
    /// Inside a `{{ }}` action that goes on (Helm).
    Action,
    /// Inside a `{{/* */}}` comment that goes on (Helm).
    ActionComment,
    /// The line before ended in a backslash (Dockerfile).
    Continued,
}

/// The state at the start (or the end) of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    mode: Mode,
}

/// The runs of a line coloured, in order and apart from each other.
struct Out(Vec<CodeSpan>);

impl Out {
    /// A run added (merged into the one before when it continues it; plain runs are not kept).
    fn add(&mut self, start: usize, end: usize, kind: TokenKind) {
        if kind == TokenKind::Plain || start >= end {
            return;
        }
        let start = u32::try_from(start).unwrap_or(u32::MAX);
        let end = u32::try_from(end).unwrap_or(u32::MAX);
        if let Some(last) = self.0.last_mut() {
            if last.kind == kind && last.end == start {
                last.end = end;
                return;
            }
        }
        self.0.push(CodeSpan { start, end, kind });
    }
}

/// The line `text` of language `lang`, coloured, from the state the line above left; and the state it leaves.
#[must_use]
pub fn lex_line(lang: Lang, state: State, text: &str) -> (Vec<CodeSpan>, State) {
    let mut cut = text.len().min(MAX_LINE);
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let text = &text[..cut];
    let mut out = Out(Vec::new());
    let mode = match lang {
        Lang::Toml => toml(text, state.mode, &mut out),
        Lang::Dockerfile => dockerfile(text, state.mode, &mut out),
        Lang::GoMod => {
            gomod(text, &mut out);
            Mode::Normal
        }
        Lang::Proto => proto(text, state.mode, &mut out),
        Lang::Helm => helm(text, state.mode, &mut out),
    };
    (out.0, State { mode })
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    i
}

/// The end of the run of word bytes (and the `extra` ones) at `i`.
fn word_end(b: &[u8], mut i: usize, extra: &[u8]) -> usize {
    while i < b.len() && (is_word(b[i]) || extra.contains(&b[i])) {
        i += 1;
    }
    i
}

/// `b[s..e]` as text (empty when the bounds are not a character's).
fn slice(text: &str, s: usize, e: usize) -> &str {
    text.get(s..e).unwrap_or("")
}

/// The end of the string whose quote is at `i`: after the closing quote, or the end of the line.
fn string_end(b: &[u8], i: usize, quote: u8, escapes: bool) -> usize {
    let mut j = i + 1;
    while j < b.len() {
        if escapes && b[j] == b'\\' {
            j += 2;
        } else if b[j] == quote {
            return j + 1;
        } else {
            j += 1;
        }
    }
    b.len()
}

/// The first place of `pattern` at or after `from`.
fn find(b: &[u8], from: usize, pattern: &[u8]) -> Option<usize> {
    if from >= b.len() {
        return None;
    }
    b[from..].windows(pattern.len()).position(|w| w == pattern).map(|p| p + from)
}

/// The end of the number at `i`; `datetime` lets `:`, `-` and `+` between digits belong to it (TOML dates).
fn number_end(b: &[u8], i: usize, datetime: bool) -> usize {
    let mut j = i;
    if matches!(b.get(j), Some(b'+' | b'-')) {
        j += 1;
    }
    while j < b.len() {
        let c = b[j];
        let digit_next = b.get(j + 1).is_some_and(u8::is_ascii_digit);
        let exponent = j > i && matches!(b[j - 1], b'e' | b'E');
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || (matches!(c, b':' | b'-' | b'+') && digit_next && (datetime || exponent)) {
            j += 1;
        } else {
            break;
        }
    }
    j
}

// ---------------------------------------------------------------------------------------------- TOML

/// The end of a table header (`[a.b]`, `[[c]]`) whose first bracket is at `i`, if the line is one.
fn toml_header(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'[') {
        return None;
    }
    let mut j = i;
    while b.get(j) == Some(&b'[') {
        j += 1;
    }
    let opened = j - i;
    while let Some(&c) = b.get(j) {
        match c {
            b'"' => j = string_end(b, j, b'"', true),
            b'\'' => j = string_end(b, j, b'\'', false),
            b']' => break,
            c if is_word(c) || matches!(c, b'-' | b'.' | b' ' | b'\t') => j += 1,
            _ => return None,
        }
    }
    let mut closed = 0;
    while b.get(j) == Some(&b']') && closed < opened {
        j += 1;
        closed += 1;
    }
    if closed == 0 {
        return None;
    }
    let rest = skip_ws(b, j);
    (rest >= b.len() || b[rest] == b'#').then_some(j)
}

/// A (dotted, maybe quoted) key at `i` that an `=` follows: where the key ends and where the `=` is.
fn toml_key(b: &[u8], i: usize) -> Option<(usize, usize)> {
    let mut j = i;
    loop {
        match *b.get(j)? {
            b'"' => j = string_end(b, j, b'"', true),
            b'\'' => j = string_end(b, j, b'\'', false),
            b'=' => return (j > i).then_some((j, j)),
            b' ' | b'\t' => {
                let k = skip_ws(b, j);
                match *b.get(k)? {
                    b'=' => return (j > i).then_some((j, k)),
                    b'.' => j = k,
                    _ => return None,
                }
            }
            c if is_word(c) || c == b'-' || c == b'.' => j += 1,
            _ => return None,
        }
    }
}

/// The end (after the three quotes) of a multi-line string whose closing quotes are at or after `from`.
fn triple_end(b: &[u8], from: usize, quote: u8) -> Option<usize> {
    let mut j = from;
    while j + 3 <= b.len() {
        if b[j] == b'\\' && quote == b'"' {
            j += 2;
        } else if b[j] == quote && b[j + 1] == quote && b[j + 2] == quote {
            return Some(j + 3);
        } else {
            j += 1;
        }
    }
    None
}

fn toml(text: &str, mode: Mode, out: &mut Out) -> Mode {
    let b = text.as_bytes();
    let mut i = 0;
    if let Mode::Triple(q) = mode {
        match triple_end(b, 0, q) {
            Some(end) => {
                out.add(0, end, TokenKind::StringLiteral);
                i = end;
            }
            None => {
                out.add(0, b.len(), TokenKind::StringLiteral);
                return mode;
            }
        }
    } else {
        let first = skip_ws(b, 0);
        if let Some(end) = toml_header(b, first) {
            out.add(first, end, TokenKind::Heading);
            i = end;
        }
    }
    while i < b.len() {
        let c = b[i];
        if c == b'#' {
            out.add(i, b.len(), TokenKind::Comment);
            break;
        }
        if c == b'"' || c == b'\'' || is_word(c) || c == b'-' {
            if let Some((end, eq)) = toml_key(b, i) {
                out.add(i, end, TokenKind::Tag);
                out.add(eq, eq + 1, TokenKind::Operator);
                i = eq + 1;
                continue;
            }
        }
        match c {
            b'"' | b'\'' => {
                if b.get(i + 1) == Some(&c) && b.get(i + 2) == Some(&c) {
                    if let Some(end) = triple_end(b, i + 3, c) {
                        out.add(i, end, TokenKind::StringLiteral);
                        i = end;
                    } else {
                        out.add(i, b.len(), TokenKind::StringLiteral);
                        return Mode::Triple(c);
                    }
                } else {
                    let end = string_end(b, i, c, c == b'"');
                    out.add(i, end, TokenKind::StringLiteral);
                    i = end;
                }
            }
            b'=' => {
                out.add(i, i + 1, TokenKind::Operator);
                i += 1;
            }
            b',' | b'{' | b'}' | b'[' | b']' => {
                out.add(i, i + 1, TokenKind::Punctuation);
                i += 1;
            }
            c if c.is_ascii_digit() || (matches!(c, b'+' | b'-') && b.get(i + 1).is_some_and(u8::is_ascii_digit)) => {
                let end = number_end(b, i, true);
                out.add(i, end, TokenKind::Number);
                i = end;
            }
            c if is_word(c) => {
                let end = word_end(b, i, &[]);
                if matches!(slice(text, i, end), "true" | "false" | "inf" | "nan") {
                    out.add(i, end, TokenKind::Constant);
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    Mode::Normal
}

// ------------------------------------------------------------------------------------------ Dockerfile

/// The instructions of a Dockerfile.
static DOCKER_INSTRUCTIONS: [&str; 18] = [
    "FROM",
    "RUN",
    "CMD",
    "LABEL",
    "MAINTAINER",
    "EXPOSE",
    "ENV",
    "ADD",
    "COPY",
    "ENTRYPOINT",
    "VOLUME",
    "USER",
    "WORKDIR",
    "ARG",
    "ONBUILD",
    "STOPSIGNAL",
    "HEALTHCHECK",
    "SHELL",
];

fn is_instruction(word: &str) -> bool {
    DOCKER_INSTRUCTIONS.iter().any(|k| k.eq_ignore_ascii_case(word))
}

fn dockerfile(text: &str, mode: Mode, out: &mut Out) -> Mode {
    let b = text.as_bytes();
    let continued = mode == Mode::Continued;
    let mut i = skip_ws(b, 0);
    if i >= b.len() {
        return mode;
    }
    if b[i] == b'#' {
        out.add(i, b.len(), TokenKind::Comment);
        return mode;
    }
    let mut from_line = false;
    if !continued {
        let end = word_end(b, i, &[]);
        let word = slice(text, i, end);
        if is_instruction(word) {
            out.add(i, end, TokenKind::Keyword);
            from_line = word.eq_ignore_ascii_case("FROM");
            i = end;
            if word.eq_ignore_ascii_case("ONBUILD") {
                let next = skip_ws(b, i);
                let e = word_end(b, next, &[]);
                if is_instruction(slice(text, next, e)) {
                    out.add(next, e, TokenKind::Keyword);
                    i = e;
                }
            }
        }
    }
    while i < b.len() {
        let c = b[i];
        let at_token = i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'=' | b'[' | b',');
        match c {
            b'"' | b'\'' => {
                let end = string_end(b, i, c, c == b'"');
                out.add(i, end, TokenKind::StringLiteral);
                i = end;
            }
            b'$' => {
                let end = if b.get(i + 1) == Some(&b'{') {
                    b[i..].iter().position(|x| *x == b'}').map_or(b.len(), |p| i + p + 1)
                } else {
                    word_end(b, i + 1, &[])
                };
                out.add(i, end.max(i + 1), TokenKind::Variable);
                i = end.max(i + 1);
            }
            b'-' if at_token && b.get(i + 1) == Some(&b'-') => {
                let end = (i..b.len()).find(|j| matches!(b[*j], b' ' | b'\t' | b'=')).unwrap_or(b.len());
                out.add(i, end, TokenKind::Attribute);
                i = end;
            }
            c if c.is_ascii_digit() && at_token => {
                let end = word_end(b, i, b".");
                let whole = b.get(end).is_none_or(|x| matches!(x, b' ' | b'\t' | b'/' | b',' | b']'));
                if whole {
                    out.add(i, end, TokenKind::Number);
                }
                i = end;
            }
            c if is_word(c) => {
                let end = word_end(b, i, &[]);
                if from_line && slice(text, i, end).eq_ignore_ascii_case("as") && at_token {
                    out.add(i, end, TokenKind::Keyword);
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    if text.trim_end().ends_with('\\') {
        Mode::Continued
    } else {
        Mode::Normal
    }
}

// ---------------------------------------------------------------------------------------- go.mod, go.work

/// The directives of `go.mod` and `go.work`.
static GO_DIRECTIVES: [&str; 11] = [
    "module",
    "go",
    "toolchain",
    "require",
    "replace",
    "exclude",
    "retract",
    "use",
    "godebug",
    "ignore",
    "tool",
];

fn gomod(text: &str, out: &mut Out) {
    let b = text.as_bytes();
    let mut i = skip_ws(b, 0);
    let mut first = true;
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' => i += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => {
                out.add(i, b.len(), TokenKind::Comment);
                break;
            }
            b'"' | b'`' => {
                let end = string_end(b, i, c, c == b'"');
                out.add(i, end, TokenKind::StringLiteral);
                i = end;
                first = false;
            }
            b'(' | b')' => {
                out.add(i, i + 1, TokenKind::Punctuation);
                i += 1;
            }
            b'=' if b.get(i + 1) == Some(&b'>') => {
                out.add(i, i + 2, TokenKind::Operator);
                i += 2;
                first = false;
            }
            _ => {
                let end = (i..b.len()).find(|j| matches!(b[*j], b' ' | b'\t' | b'(' | b')' | b'"' | b'`')).unwrap_or(b.len());
                let end = end.max(i + 1);
                let word = slice(text, i, end);
                let version = word.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    || (word.len() > 1 && word.starts_with('v') && word.as_bytes()[1].is_ascii_digit())
                    || (word.len() > 2 && word.starts_with("go") && word.as_bytes()[2].is_ascii_digit());
                if first && GO_DIRECTIVES.contains(&word) {
                    out.add(i, end, TokenKind::Keyword);
                } else if version {
                    out.add(i, end, TokenKind::Number);
                }
                i = end;
                first = false;
            }
        }
    }
}

// ------------------------------------------------------------------------------------- Protocol Buffers

/// The keywords of `.proto` files.
static PROTO_KEYWORDS: [&str; 28] = [
    "syntax",
    "edition",
    "package",
    "import",
    "option",
    "message",
    "enum",
    "service",
    "rpc",
    "returns",
    "stream",
    "extend",
    "extensions",
    "reserved",
    "oneof",
    "map",
    "repeated",
    "optional",
    "required",
    "group",
    "to",
    "max",
    "public",
    "weak",
    "export",
    "local",
    "default",
    "json_name",
];

/// The scalar types of `.proto` files.
static PROTO_TYPES: [&str; 15] = [
    "double", "float", "int32", "int64", "uint32", "uint64", "sint32", "sint64", "fixed32", "fixed64", "sfixed32", "sfixed64", "bool",
    "string", "bytes",
];

fn proto(text: &str, mode: Mode, out: &mut Out) -> Mode {
    let b = text.as_bytes();
    let mut i = 0;
    if mode == Mode::Block {
        match find(b, 0, b"*/") {
            Some(p) => {
                out.add(0, p + 2, TokenKind::Comment);
                i = p + 2;
            }
            None => {
                out.add(0, b.len(), TokenKind::Comment);
                return Mode::Block;
            }
        }
    }
    // The keyword before the word at hand (what the name after `message` or `rpc` is).
    let mut before = "";
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' => i += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => {
                out.add(i, b.len(), TokenKind::Comment);
                break;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => match find(b, i + 2, b"*/") {
                Some(p) => {
                    out.add(i, p + 2, TokenKind::Comment);
                    i = p + 2;
                }
                None => {
                    out.add(i, b.len(), TokenKind::Comment);
                    return Mode::Block;
                }
            },
            b'"' | b'\'' => {
                let end = string_end(b, i, c, true);
                out.add(i, end, TokenKind::StringLiteral);
                i = end;
                before = "";
            }
            b'=' => {
                out.add(i, i + 1, TokenKind::Operator);
                i += 1;
            }
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b'<' | b'>' | b',' | b';' | b':' => {
                out.add(i, i + 1, TokenKind::Punctuation);
                i += 1;
            }
            c if c.is_ascii_digit() => {
                let end = number_end(b, i, false);
                out.add(i, end, TokenKind::Number);
                i = end;
                before = "";
            }
            c if is_word(c) || c == b'.' => {
                let end = word_end(b, i, b".").max(i + 1);
                let word = slice(text, i, end);
                let after = skip_ws(b, end);
                let kind = if PROTO_KEYWORDS.contains(&word) {
                    TokenKind::Keyword
                } else if PROTO_TYPES.contains(&word) {
                    TokenKind::Type
                } else if matches!(word, "true" | "false" | "inf" | "nan") {
                    TokenKind::Constant
                } else if matches!(before, "message" | "enum" | "service" | "extend") {
                    TokenKind::Type
                } else if before == "rpc" {
                    TokenKind::Function
                } else if before == "package" {
                    TokenKind::Plain
                } else if b.get(after) == Some(&b'=') {
                    if word.bytes().all(|x| x.is_ascii_uppercase() || x.is_ascii_digit() || x == b'_') {
                        TokenKind::Constant
                    } else {
                        TokenKind::Plain
                    }
                } else if word.as_bytes()[0].is_ascii_uppercase() || word.contains('.') || b.get(after).is_some_and(|x| is_word(*x)) {
                    TokenKind::Type
                } else {
                    TokenKind::Plain
                };
                out.add(i, end, kind);
                before = if kind == TokenKind::Keyword { word } else { "" };
                i = end;
            }
            _ => i += 1,
        }
    }
    Mode::Normal
}

// --------------------------------------------------------------------------------------- Helm templates

/// The keywords of a template action.
static HELM_KEYWORDS: [&str; 10] = ["if", "else", "end", "range", "with", "define", "template", "block", "break", "continue"];

/// How a template action ended on this line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    /// `}}` closed it.
    Closed,
    /// It goes on in the next line.
    Code,
    /// A `/* */` comment in it goes on.
    Comment,
}

impl Open {
    fn mode(self) -> Mode {
        match self {
            Open::Closed => Mode::Normal,
            Open::Code => Mode::Action,
            Open::Comment => Mode::ActionComment,
        }
    }
}

/// The action at `start` (its `{{`, or the line's start when `resume` is a comment that goes on), to its `}}`
/// or the end of the line: its end and how it ended.
fn action(b: &[u8], start: usize, resume: Option<Mode>, out: &mut Out) -> (usize, Open) {
    let mut i = start;
    match resume {
        None => {
            let mut e = start + 2;
            if b.get(e) == Some(&b'-') && matches!(b.get(e + 1), Some(b' ' | b'\t')) {
                e += 1;
            }
            out.add(start, e, TokenKind::Macro);
            i = e;
        }
        Some(Mode::ActionComment) => match find(b, i, b"*/") {
            Some(p) => {
                out.add(i, p + 2, TokenKind::Comment);
                i = p + 2;
            }
            None => {
                out.add(i, b.len(), TokenKind::Comment);
                return (b.len(), Open::Comment);
            }
        },
        Some(_) => {}
    }
    loop {
        i = skip_ws(b, i);
        let Some(&c) = b.get(i) else {
            return (b.len(), Open::Code);
        };
        if b[i..].starts_with(b"}}") {
            out.add(i, i + 2, TokenKind::Macro);
            return (i + 2, Open::Closed);
        }
        if c == b'-' && b[i + 1..].starts_with(b"}}") {
            out.add(i, i + 3, TokenKind::Macro);
            return (i + 3, Open::Closed);
        }
        if b[i..].starts_with(b"/*") {
            match find(b, i + 2, b"*/") {
                Some(p) => {
                    out.add(i, p + 2, TokenKind::Comment);
                    i = p + 2;
                }
                None => {
                    out.add(i, b.len(), TokenKind::Comment);
                    return (b.len(), Open::Comment);
                }
            }
            continue;
        }
        match c {
            b'"' | b'\'' | b'`' => {
                let end = string_end(b, i, c, c != b'`');
                out.add(i, end, TokenKind::StringLiteral);
                i = end;
            }
            b'$' => {
                let end = word_end(b, i + 1, &[]).max(i + 1);
                out.add(i, end, TokenKind::Variable);
                i = end;
            }
            b'.' => {
                let end = word_end(b, i + 1, b".");
                out.add(i, end, TokenKind::Variable);
                i = end;
            }
            b'|' | b':' | b'=' => {
                out.add(i, i + 1, TokenKind::Operator);
                i += 1;
            }
            b'(' | b')' => {
                out.add(i, i + 1, TokenKind::Punctuation);
                i += 1;
            }
            c if c.is_ascii_digit() => {
                let end = number_end(b, i, false);
                out.add(i, end, TokenKind::Number);
                i = end;
            }
            c if is_word(c) => {
                let end = word_end(b, i, &[]);
                let word = std::str::from_utf8(&b[i..end]).unwrap_or("");
                let kind = if HELM_KEYWORDS.contains(&word) {
                    TokenKind::Keyword
                } else if matches!(word, "true" | "false" | "nil") {
                    TokenKind::Constant
                } else {
                    TokenKind::Function
                };
                out.add(i, end, kind);
                i = end;
            }
            _ => i += 1,
        }
    }
}

/// The key of a YAML line at `i`: where its `:` is, if a key is there.
fn yaml_key(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i;
    if matches!(b.get(j), Some(b'"' | b'\'')) {
        j = string_end(b, j, b[j], b[j] == b'"');
        return (b.get(j) == Some(&b':') && b.get(j + 1).is_none_or(|c| matches!(c, b' ' | b'\t'))).then_some(j);
    }
    while j < b.len() {
        match b[j] {
            b':' if b.get(j + 1).is_none_or(|c| matches!(c, b' ' | b'\t')) => return (j > i).then_some(j),
            b'#' | b'{' | b'}' | b'[' | b']' | b',' | b'|' | b'>' | b'&' | b'*' | b'!' | b'%' | b'@' | b'`' | b' ' | b'\t' => return None,
            _ => j += 1,
        }
    }
    None
}

/// A quoted string of a template at `i`: the actions in it are coloured as actions. Where the string ended
/// and what is left open.
fn helm_string(b: &[u8], i: usize, quote: u8, out: &mut Out) -> (usize, Option<Mode>) {
    let mut j = i + 1;
    let mut from = i;
    while j < b.len() {
        if b[j] == b'{' && b.get(j + 1) == Some(&b'{') {
            out.add(from, j, TokenKind::StringLiteral);
            let (end, open) = action(b, j, None, out);
            if open != Open::Closed {
                return (b.len(), Some(open.mode()));
            }
            j = end;
            from = end;
        } else if quote == b'"' && b[j] == b'\\' {
            j += 2;
        } else if b[j] == quote {
            j += 1;
            out.add(from, j, TokenKind::StringLiteral);
            return (j, None);
        } else {
            j += 1;
        }
    }
    out.add(from, b.len(), TokenKind::StringLiteral);
    (b.len(), None)
}

fn helm(text: &str, mode: Mode, out: &mut Out) -> Mode {
    let b = text.as_bytes();
    let mut i;
    if matches!(mode, Mode::Action | Mode::ActionComment) {
        let (end, open) = action(b, 0, Some(mode), out);
        if open != Open::Closed {
            return open.mode();
        }
        i = end;
    } else {
        i = skip_ws(b, 0);
        // `- ` list markers, then a key.
        while b.get(i) == Some(&b'-') && matches!(b.get(i + 1), Some(b' ' | b'\t')) {
            out.add(i, i + 1, TokenKind::Punctuation);
            i = skip_ws(b, i + 1);
        }
        if b[i.min(b.len())..].starts_with(b"---") && b.len() <= i + 3 {
            out.add(i, b.len(), TokenKind::Punctuation);
            return Mode::Normal;
        }
        if let Some(colon) = yaml_key(b, i) {
            out.add(i, colon, TokenKind::Tag);
            out.add(colon, colon + 1, TokenKind::Punctuation);
            i = colon + 1;
        }
    }
    while i < b.len() {
        let c = b[i];
        if c == b'{' && b.get(i + 1) == Some(&b'{') {
            let (end, open) = action(b, i, None, out);
            if open != Open::Closed {
                return open.mode();
            }
            i = end;
            continue;
        }
        match c {
            b'#' if i == 0 || matches!(b[i - 1], b' ' | b'\t') => {
                out.add(i, b.len(), TokenKind::Comment);
                break;
            }
            b'"' | b'\'' => {
                let (end, open) = helm_string(b, i, c, out);
                if let Some(mode) = open {
                    return mode;
                }
                i = end;
            }
            b'&' | b'*' if b.get(i + 1).is_some_and(|x| is_word(*x)) => {
                let end = word_end(b, i + 1, b"-");
                out.add(i, end, TokenKind::Variable);
                i = end;
            }
            b'|' | b'>' if b[i + 1..].iter().all(|x| matches!(x, b' ' | b'\t' | b'-' | b'+')) => {
                out.add(i, b.len(), TokenKind::Operator);
                break;
            }
            c if c.is_ascii_digit() && (i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'[' | b',' | b':')) => {
                let end = number_end(b, i, false);
                let whole = b.get(end).is_none_or(|x| matches!(x, b' ' | b'\t' | b',' | b']' | b'}'));
                if whole {
                    out.add(i, end, TokenKind::Number);
                }
                i = end;
            }
            c if is_word(c) => {
                let end = word_end(b, i, b".-");
                let word = slice(text, i, end);
                let alone = (i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'[' | b',' | b':')) && b.get(end).is_none_or(|x| matches!(x, b' ' | b'\t' | b',' | b']' | b'}' | b'#'));
                if alone && matches!(word, "true" | "false" | "null" | "yes" | "no" | "True" | "False" | "Null") {
                    out.add(i, end, TokenKind::Constant);
                }
                i = end;
            }
            b'~' => {
                out.add(i, i + 1, TokenKind::Constant);
                i += 1;
            }
            _ => i += 1,
        }
    }
    Mode::Normal
}

#[cfg(test)]
#[path = "simple_test.rs"]
mod tests;
