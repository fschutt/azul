//! The reader of `azproxy.json`: JSON as the standard writes it (RFC 8259), read in one pass, with the place of every key and value for the
//! diagnostics. It is for a file that a person writes, so a refusal says what to do: a comment, a comma too many, a key without quotes
//! and a single quote each have their sentence, with the line and the column.
//!
//! Refused besides broken JSON: a key written twice, `null` (a key that is not wanted is left out), numbers that are no whole numbers of
//! 63 bits, a text over [`MAX_STRING_BYTES`], a key over [`MAX_KEY_BYTES`], nesting deeper than [`MAX_DEPTH`], a file over [`MAX_FILE_BYTES`]
//! or of more than [`MAX_VALUES`] values. (`json.rs` reads the manifest of the old container: another set of rules, and no lines.)

use std::collections::HashSet;

pub use crate::tomlite::{MAX_DEPTH, MAX_KEY_BYTES, MAX_STRING_BYTES};

/// The most bytes of the file.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// The most values in the file, lists and objects counted.
pub const MAX_VALUES: usize = 100_000;

/// A refusal: the byte it is about and one sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonError {
    pub at: usize,
    pub what: String,
}

/// A value and the byte it starts at.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub at: usize,
    pub node: Node,
}

/// A value.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<Spot>),
    /// The members in the order of the file.
    Obj(Vec<Member>),
}

/// A key and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub key: String,
    /// The byte of the key.
    pub at: usize,
    pub value: Spot,
}

/// The line and the column of a byte, both counted from 1, the column in characters.
#[must_use]
pub fn line_column(text: &str, at: usize) -> (usize, usize) {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = &text[..at];
    let start = before.rfind('\n').map_or(0, |end| end + 1);
    (before.bytes().filter(|byte| *byte == b'\n').count() + 1, before[start..].chars().count() + 1)
}

struct Reader<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    values: usize,
}

fn err<T>(at: usize, what: impl Into<String>) -> Result<T, JsonError> {
    Err(JsonError { at, what: what.into() })
}

/// Reads the text of the file.
///
/// # Errors
///
/// A [`JsonError`] for the first problem.
pub fn parse(text: &str) -> Result<Spot, JsonError> {
    if text.len() > MAX_FILE_BYTES {
        return err(0, format!("the file is {} bytes and the most is {MAX_FILE_BYTES}", text.len()));
    }
    // Some editors start a file with a byte order mark; it is no part of the text.
    let start = if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 };
    let mut reader = Reader { text, bytes: text.as_bytes(), at: start, values: 0 };
    reader.space()?;
    if reader.peek().is_none() {
        return err(reader.at, "the file is empty: it starts with { and ends with }");
    }
    let value = reader.value(0)?;
    reader.space()?;
    if reader.at != text.len() {
        return err(reader.at, format!("after the last }} comes {}", reader.here()));
    }
    Ok(value)
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn here(&self) -> String {
        match self.text[self.at..].chars().next() {
            None => "the end of the file".to_string(),
            Some('\n' | '\r') => "the end of the line".to_string(),
            Some(ch) => format!("{ch:?}"),
        }
    }

    fn space(&mut self) -> Result<(), JsonError> {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
        match self.peek() {
            Some(b'/' | b'#') => err(self.at, "JSON has no comments: remove it (an editor that knows the $schema shows what each key means)"),
            _ => Ok(()),
        }
    }

    /// `depth` is the number of lists and objects around this value.
    fn value(&mut self, depth: usize) -> Result<Spot, JsonError> {
        let at = self.at;
        self.values += 1;
        if self.values > MAX_VALUES {
            return err(at, format!("the file has more than {MAX_VALUES} values"));
        }
        let node = match self.peek() {
            Some(b'{' | b'[') if depth >= MAX_DEPTH => return err(at, format!("the lists and objects are nested deeper than {MAX_DEPTH} levels")),
            Some(b'{') => Node::Obj(self.object(depth)?),
            Some(b'[') => Node::Arr(self.array(depth)?),
            Some(b'"') => Node::Str(self.string(MAX_STRING_BYTES, "a text")?),
            Some(b'0'..=b'9' | b'-' | b'+' | b'.') => Node::Int(self.number()?),
            Some(b'\'') => return err(at, "text is written in \"double quotes\""),
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$' => {
                let word = self.word();
                match word {
                    "true" => Node::Bool(true),
                    "false" => Node::Bool(false),
                    "null" => return err(at, "null is no value here: leave the key out"),
                    _ => return err(at, format!("{word} is no value: text is written in quotes (\"{word}\"); the other values are whole numbers, true, false, lists and objects")),
                }
            }
            _ => return err(at, format!("a value was expected, found {}", self.here())),
        };
        Ok(Spot { at, node })
    }

    /// The letters from here on, for a sentence. At most 40 of them.
    fn word(&mut self) -> &str {
        let start = self.at;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'$')) {
            self.at += 1;
        }
        &self.text[start..self.at.min(start + 40)]
    }

    fn array(&mut self, depth: usize) -> Result<Vec<Spot>, JsonError> {
        let open = self.at;
        self.at += 1;
        let mut items = Vec::new();
        self.space()?;
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(items);
        }
        loop {
            self.space()?;
            items.push(self.value(depth + 1)?);
            self.space()?;
            match self.peek() {
                Some(b',') => {
                    let comma = self.at;
                    self.at += 1;
                    self.space()?;
                    if self.peek() == Some(b']') {
                        return err(comma, "a comma stands before ]: remove it (JSON has no comma after the last item)");
                    }
                }
                Some(b']') => {
                    self.at += 1;
                    return Ok(items);
                }
                None => return err(open, "the list that starts here is not closed with ]"),
                _ => return err(self.at, format!("in a list a , or ] was expected, found {}", self.here())),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Vec<Member>, JsonError> {
        let open = self.at;
        self.at += 1;
        let mut members: Vec<Member> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        self.space()?;
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(members);
        }
        loop {
            self.space()?;
            let at = self.at;
            let key = match self.peek() {
                Some(b'"') => self.string(MAX_KEY_BYTES, "a key")?,
                Some(b'\'') => return err(at, "a key is written in \"double quotes\""),
                Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$' => {
                    let word = self.word();
                    return err(at, format!("the key {word} is written in quotes: \"{word}\""));
                }
                None => return err(open, "the object that starts here is not closed with }"),
                _ => return err(at, format!("a key in quotes was expected, found {}", self.here())),
            };
            if !seen.insert(key.clone()) {
                let first = members.iter().find(|member| member.key == key).map_or(0, |member| member.at);
                return err(at, format!("the key {key:?} is written twice (first on line {})", line_column(self.text, first).0));
            }
            self.space()?;
            if self.peek() != Some(b':') {
                return err(self.at, format!("after the key {key:?} comes {}, and : was expected", self.here()));
            }
            self.at += 1;
            self.space()?;
            let value = self.value(depth + 1)?;
            members.push(Member { key, at, value });
            self.space()?;
            match self.peek() {
                Some(b',') => {
                    let comma = self.at;
                    self.at += 1;
                    self.space()?;
                    if self.peek() == Some(b'}') {
                        return err(comma, "a comma stands before }: remove it (JSON has no comma after the last key)");
                    }
                }
                Some(b'}') => {
                    self.at += 1;
                    return Ok(members);
                }
                None => return err(open, "the object that starts here is not closed with }"),
                Some(b'"') => return err(self.at, "a comma is missing before this key"),
                _ => return err(self.at, format!("in an object a , or }} was expected, found {}", self.here())),
            }
        }
    }

    fn number(&mut self) -> Result<i64, JsonError> {
        let at = self.at;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.' | b'_')) {
            self.at += 1;
        }
        let word = &self.text[at..self.at];
        let digits = word.strip_prefix('-').unwrap_or(word);
        let shown: String = word.chars().take(40).collect();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return err(at, format!("{shown} is no whole number: write it in digits, or put the text in \"quotes\""));
        }
        if digits.len() > 1 && digits.starts_with('0') {
            return err(at, format!("{shown} has a leading zero: write the number without it, or put the text in \"quotes\""));
        }
        word.parse::<i64>().or_else(|_| err(at, format!("{shown} is larger than a whole number of 63 bits")))
    }

    /// A text with its escapes resolved, at most `most` bytes after that.
    fn string(&mut self, most: usize, what: &str) -> Result<String, JsonError> {
        let open = self.at;
        self.at += 1;
        let mut out = String::new();
        loop {
            // A run of plain characters is taken in one piece.
            let start = self.at;
            while matches!(self.peek(), Some(b) if b != b'"' && b != b'\\' && b >= 0x20 && b != 0x7f) {
                self.at += 1;
            }
            out.push_str(&self.text[start..self.at]);
            if out.len() > most {
                return err(open, format!("{what} is longer than {most} bytes"));
            }
            match self.peek() {
                None => return err(open, "the text that starts here is not closed (it needs a closing \")"),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => out.push(self.escape()?),
                Some(b'\n' | b'\r') => return err(open, "the text is not closed in its line (it needs a closing \"; a line break in a text is \\n)"),
                Some(_) => return err(self.at, "a control character is in the text: write it as an escape (\\t, \\n, \\u001b)"),
            }
        }
    }

    fn escape(&mut self) -> Result<char, JsonError> {
        let at = self.at;
        self.at += 1;
        let byte = self.peek();
        self.at += 1;
        Ok(match byte {
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'/') => '/',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => {
                let lone = || JsonError { at, what: "a \\u escape is half of a character: a character over \\uffff is written as two of them".to_string() };
                let first = self.hex4(at)?;
                let code = if (0xd800..0xdc00).contains(&first) {
                    if !self.bytes.get(self.at..).is_some_and(|rest| rest.starts_with(b"\\u")) {
                        return Err(lone());
                    }
                    self.at += 2;
                    let second = self.hex4(at)?;
                    if !(0xdc00..0xe000).contains(&second) {
                        return Err(lone());
                    }
                    0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00)
                } else {
                    first
                };
                char::from_u32(code).ok_or_else(lone)?
            }
            _ => return err(at, "a backslash starts an escape, and this is none of \\\" \\\\ \\/ \\b \\f \\n \\r \\t \\uXXXX (a backslash itself is \\\\)"),
        })
    }

    fn hex4(&mut self, at: usize) -> Result<u32, JsonError> {
        let digits = self.text.get(self.at..self.at + 4).filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()));
        let Some(code) = digits.and_then(|hex| u32::from_str_radix(hex, 16).ok()) else { return err(at, "\\u needs 4 hexadecimal digits") };
        self.at += 4;
        Ok(code)
    }
}

/// The most characters of a line that [`pretty`] fills before it breaks a list or an object.
const LINE_WIDTH: usize = 120;

/// A value in one line: `{ "match": "/", "render": "5m" }`.
#[must_use]
pub fn inline(node: &Node) -> String {
    let mut out = String::new();
    write_inline(node, &mut out);
    out
}

fn write_text(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_inline(node: &Node, out: &mut String) {
    match node {
        Node::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Node::Int(number) => out.push_str(&number.to_string()),
        Node::Str(text) => write_text(text, out),
        Node::Arr(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                write_inline(&item.node, out);
            }
            out.push(']');
        }
        Node::Obj(members) => {
            out.push('{');
            for (at, member) in members.iter().enumerate() {
                out.push_str(if at > 0 { ", " } else { " " });
                write_text(&member.key, out);
                out.push_str(": ");
                write_inline(&member.value.node, out);
            }
            out.push_str(if members.is_empty() { "}" } else { " }" });
        }
    }
}

fn write_lines(node: &Node, indent: usize, column: usize, top: bool, out: &mut String) {
    let short = inline(node);
    if !top && column + short.chars().count() < LINE_WIDTH {
        out.push_str(&short);
        return;
    }
    let space = " ".repeat(indent + 2);
    match node {
        Node::Arr(items) if !items.is_empty() => {
            out.push_str("[\n");
            for (at, item) in items.iter().enumerate() {
                out.push_str(&space);
                write_lines(&item.node, indent + 2, indent + 2, false, out);
                out.push_str(if at + 1 < items.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push(']');
        }
        Node::Obj(members) if !members.is_empty() => {
            out.push_str("{\n");
            for (at, member) in members.iter().enumerate() {
                out.push_str(&space);
                let mut key = String::new();
                write_text(&member.key, &mut key);
                key.push_str(": ");
                out.push_str(&key);
                write_lines(&member.value.node, indent + 2, indent + 2 + key.chars().count(), false, out);
                out.push_str(if at + 1 < members.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push('}');
        }
        _ => out.push_str(&short),
    }
}

/// The text of a file: one key in a line, and what is short in one line. The same value gives the same text.
#[must_use]
pub fn pretty(node: &Node) -> String {
    let mut out = String::new();
    write_lines(node, 0, 0, true, &mut out);
    out.push('\n');
    out
}

#[cfg(test)]
#[path = "jsontree_test.rs"]
mod tests;
