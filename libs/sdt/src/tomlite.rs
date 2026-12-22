//! The reader of `sdt.toml` (section 2.1 of the design): the part of TOML the file needs, read in one linear pass, with the line of
//! every key for the diagnostics.
//!
//! Read: comments, bare and quoted keys, dotted keys, `[table]`, `[[array of tables]]`, strings in `"..."` (with the escapes of TOML)
//! and `'...'`, whole numbers (with `_` between digits), `true` and `false`, arrays (also over several lines, also holding tables) and
//! inline tables `{ a = 1 }`. An array of tables written as `[[x]]` and one written as `x = [{ ... }]` give the same data.
//!
//! Refused with a sentence that names the line: a key written twice, a table written twice, text that is no value of the subset
//! (floats, dates, hexadecimal numbers, strings over several lines), nesting deeper than [`MAX_DEPTH`], a string over [`MAX_STRING_BYTES`],
//! a key over [`MAX_KEY_BYTES`]. The input is checked as UTF-8 once, by being a `&str`, and every character is looked at once.

use std::collections::HashMap;

/// The most levels of tables and arrays inside each other.
pub const MAX_DEPTH: usize = 12;
/// The most bytes of one string.
pub const MAX_STRING_BYTES: usize = 64 * 1024;
/// The most bytes of one key.
pub const MAX_KEY_BYTES: usize = 4096;

/// A refusal: the line (counted from 1) and one sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TomlError {
    pub line: u32,
    pub what: String,
}

/// A value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Bool(bool),
    Arr(Vec<Value>),
    Table(Table),
}

impl Value {
    /// The word for the kind of value, for a sentence.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Str(_) => "text",
            Value::Int(_) => "a whole number",
            Value::Bool(_) => "true or false",
            Value::Arr(_) => "a list",
            Value::Table(_) => "a table",
        }
    }
}

/// One key of a table.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    /// The line of the key.
    pub line: u32,
    pub value: Value,
    /// Made by `[[name]]`: a later `[[name]]` adds a row.
    appendable: bool,
}

/// A table: its keys in the order of the file.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Table {
    pub entries: Vec<Entry>,
    /// The line where the table starts (0 for the root).
    pub line: u32,
    index: HashMap<String, usize>,
    /// Written by its own `[header]` or as an inline table (a table made on the way to a longer name is not).
    defined: bool,
}

impl Table {
    /// The entry of a key.
    #[must_use]
    pub fn entry(&self, key: &str) -> Option<&Entry> {
        self.index.get(key).map(|at| &self.entries[*at])
    }

    /// The value of a key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entry(key).map(|entry| &entry.value)
    }

    /// An empty table that starts at `line`, for a reader of another form that makes the same tree.
    #[must_use]
    pub(crate) fn at(line: u32) -> Table {
        Table { line, defined: true, ..Table::default() }
    }

    /// Adds a key.
    pub(crate) fn put(&mut self, key: String, line: u32, value: Value) -> Result<(), TomlError> {
        self.insert(key, line, value, false)
    }

    /// Gives a key that is there another value.
    pub(crate) fn set(&mut self, key: &str, value: Value) {
        if let Some(entry) = self.entry_mut(key) {
            entry.value = value;
        }
    }

    /// The value of a key, to change it.
    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.entry_mut(key).map(|entry| &mut entry.value)
    }

    fn entry_mut(&mut self, key: &str) -> Option<&mut Entry> {
        let at = *self.index.get(key)?;
        Some(&mut self.entries[at])
    }

    fn insert(&mut self, key: String, line: u32, value: Value, appendable: bool) -> Result<(), TomlError> {
        if let Some(at) = self.index.get(&key) {
            let first = self.entries[*at].line;
            return Err(TomlError { line, what: format!("the key {key} is written twice (first on line {first})") });
        }
        self.index.insert(key.clone(), self.entries.len());
        self.entries.push(Entry { key, line, value, appendable });
        Ok(())
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    at: usize,
    line: u32,
}

fn err<T>(line: u32, what: impl Into<String>) -> Result<T, TomlError> {
    Err(TomlError { line, what: what.into() })
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn here(&self) -> String {
        match self.text[self.at..].chars().next() {
            None => "the end of the file".to_string(),
            Some('\n') => "the end of the line".to_string(),
            Some(ch) => format!("{ch:?}"),
        }
    }

    /// Blanks and tabs.
    fn blank(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.at += 1;
        }
    }

    fn comment(&mut self) {
        if self.peek() == Some(b'#') {
            while !matches!(self.peek(), None | Some(b'\n')) {
                self.at += 1;
            }
        }
    }

    /// Blanks, comments and line ends, for the places where the text may go on in the next line.
    fn space(&mut self) {
        loop {
            self.blank();
            self.comment();
            match self.peek() {
                Some(b'\n') => {
                    self.line += 1;
                    self.at += 1;
                }
                Some(b'\r') if self.bytes.get(self.at + 1) == Some(&b'\n') => self.at += 1,
                _ => return,
            }
        }
    }

    /// The rest of a line must be blank or a comment.
    fn end_of_line(&mut self) -> Result<(), TomlError> {
        self.blank();
        self.comment();
        match self.peek() {
            None => Ok(()),
            Some(b'\n') => {
                self.line += 1;
                self.at += 1;
                Ok(())
            }
            Some(b'\r') if self.bytes.get(self.at + 1) == Some(&b'\n') => {
                self.at += 2;
                self.line += 1;
                Ok(())
            }
            Some(_) => err(self.line, format!("after the value comes {}, and a line holds one key and one value", self.here())),
        }
    }

    fn key_part(&mut self) -> Result<String, TomlError> {
        self.blank();
        match self.peek() {
            Some(b'"') => self.basic_string(),
            Some(b'\'') => self.literal_string(),
            Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' => {
                let start = self.at;
                while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
                    self.at += 1;
                }
                Ok(self.text[start..self.at].to_string())
            }
            _ => err(self.line, format!("a key was expected, found {}", self.here())),
        }
    }

    fn key_path(&mut self) -> Result<Vec<String>, TomlError> {
        let mut path = vec![self.key_part()?];
        loop {
            self.blank();
            if self.peek() == Some(b'.') {
                self.at += 1;
                path.push(self.key_part()?);
                if path.len() > MAX_DEPTH {
                    return err(self.line, format!("the key has more than {MAX_DEPTH} parts"));
                }
            } else {
                break;
            }
        }
        for part in &path {
            if part.len() > MAX_KEY_BYTES {
                return err(self.line, format!("a key is longer than {MAX_KEY_BYTES} bytes"));
            }
        }
        Ok(path)
    }

    fn basic_string(&mut self) -> Result<String, TomlError> {
        let start_line = self.line;
        if self.bytes[self.at..].starts_with(b"\"\"\"") {
            return err(start_line, "a text over several lines (\"\"\") is not read: write the text in one line, with \\n for a line break");
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(byte) = self.peek() else { return err(start_line, "the text is not closed (it needs a closing \")") };
            match byte {
                b'"' => {
                    self.at += 1;
                    return Ok(out);
                }
                b'\n' => return err(start_line, "the text is not closed in its line (it needs a closing \")"),
                b'\\' => {
                    self.at += 1;
                    let Some(escape) = self.peek() else { return err(start_line, "the text ends after a backslash") };
                    self.at += 1;
                    match escape {
                        b'b' => out.push('\u{8}'),
                        b't' => out.push('\t'),
                        b'n' => out.push('\n'),
                        b'f' => out.push('\u{c}'),
                        b'r' => out.push('\r'),
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'u' | b'U' => {
                            let digits = if escape == b'u' { 4 } else { 8 };
                            let hex = self.text.get(self.at..self.at + digits).filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()));
                            let Some(hex) = hex else { return err(start_line, format!("\\{} needs {digits} hexadecimal digits", escape as char)) };
                            let code = u32::from_str_radix(hex, 16).unwrap_or(u32::MAX);
                            let Some(ch) = char::from_u32(code) else { return err(start_line, format!("\\{}{hex} is no character", escape as char)) };
                            out.push(ch);
                            self.at += digits;
                        }
                        other => return err(start_line, format!("\\{} is no escape of TOML (they are \\b \\t \\n \\f \\r \\\" \\\\ \\uXXXX \\UXXXXXXXX)", other as char)),
                    }
                }
                0x00..=0x08 | 0x0a..=0x1f | 0x7f => return err(start_line, "a control character is in the text: write it as an escape"),
                _ => {
                    let ch = self.text[self.at..].chars().next().unwrap_or('\u{fffd}');
                    out.push(ch);
                    self.at += ch.len_utf8();
                }
            }
            if out.len() > MAX_STRING_BYTES {
                return err(start_line, format!("a text is longer than {MAX_STRING_BYTES} bytes"));
            }
        }
    }

    fn literal_string(&mut self) -> Result<String, TomlError> {
        let start_line = self.line;
        if self.bytes[self.at..].starts_with(b"'''") {
            return err(start_line, "a text over several lines (''') is not read: write the text in one line");
        }
        self.at += 1;
        let start = self.at;
        loop {
            match self.peek() {
                None | Some(b'\n') => return err(start_line, "the text is not closed in its line (it needs a closing ')"),
                Some(b'\'') => {
                    let out = self.text[start..self.at].to_string();
                    self.at += 1;
                    return Ok(out);
                }
                Some(0x00..=0x08 | 0x0a..=0x1f | 0x7f) => return err(start_line, "a control character is in the text"),
                Some(_) => self.at += 1,
            }
            if self.at - start > MAX_STRING_BYTES {
                return err(start_line, format!("a text is longer than {MAX_STRING_BYTES} bytes"));
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, TomlError> {
        if depth > MAX_DEPTH {
            return err(self.line, format!("the lists and tables are nested deeper than {MAX_DEPTH} levels"));
        }
        self.blank();
        match self.peek() {
            Some(b'"') => Ok(Value::Str(self.basic_string()?)),
            Some(b'\'') => Ok(Value::Str(self.literal_string()?)),
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.space();
                    if self.peek() == Some(b']') {
                        self.at += 1;
                        return Ok(Value::Arr(items));
                    }
                    items.push(self.value(depth + 1)?);
                    self.space();
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {}
                        _ => return err(self.line, format!("in a list a , or ] was expected, found {}", self.here())),
                    }
                }
            }
            Some(b'{') => {
                let line = self.line;
                self.at += 1;
                let mut table = Table { line, defined: true, ..Table::default() };
                loop {
                    self.space();
                    if self.peek() == Some(b'}') {
                        self.at += 1;
                        return Ok(Value::Table(table));
                    }
                    let path_line = self.line;
                    let path = self.key_path()?;
                    self.blank();
                    if self.peek() != Some(b'=') {
                        return err(self.line, format!("after the key {} comes {}, and = was expected", path.join("."), self.here()));
                    }
                    self.at += 1;
                    let value = self.value(depth + 1)?;
                    put_dotted(&mut table, &path, path_line, value)?;
                    self.space();
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {}
                        _ => return err(self.line, format!("in an inline table a , or }} was expected, found {}", self.here())),
                    }
                }
            }
            Some(b't') if self.bytes[self.at..].starts_with(b"true") && !word_continues(self.bytes, self.at + 4) => {
                self.at += 4;
                Ok(Value::Bool(true))
            }
            Some(b'f') if self.bytes[self.at..].starts_with(b"false") && !word_continues(self.bytes, self.at + 5) => {
                self.at += 5;
                Ok(Value::Bool(false))
            }
            Some(byte) if byte.is_ascii_digit() || byte == b'+' || byte == b'-' => self.number(),
            None | Some(b'\n') => err(self.line, "a value was expected after the = and the line ends"),
            Some(byte) if byte.is_ascii_alphabetic() => {
                let start = self.at;
                while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')) {
                    self.at += 1;
                }
                let word = &self.text[start..self.at];
                err(self.line, format!("{word} is no value: text is written in quotes (\"{word}\"); the other values are whole numbers, true, false, lists and tables"))
            }
            Some(_) => err(self.line, format!("{} is no value that sdt.toml reads (text in \"quotes\", a whole number, true, false, a list or a table)", self.here())),
        }
    }

    fn number(&mut self) -> Result<Value, TomlError> {
        let start = self.at;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'_' | b'.' | b':')) {
            self.at += 1;
        }
        let word = &self.text[start..self.at];
        let digits = word.strip_prefix(['+', '-']).unwrap_or(word);
        let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || b == b'_') && !digits.starts_with('_') && !digits.ends_with('_') && !digits.contains("__");
        if !plain {
            let why = if word.contains(':') || word.get(4..5) == Some("-") {
                "a date or a time"
            } else if word.starts_with("0x") || word.starts_with("0o") || word.starts_with("0b") {
                "a number in base 16, 8 or 2"
            } else if word.contains(['.', 'e', 'E']) {
                "a number with a fraction or an exponent"
            } else {
                "text that is no number"
            };
            return err(self.line, format!("{word} is {why}, which sdt.toml does not read: write a whole number in digits, or put the text in \"quotes\""));
        }
        if digits.len() > 1 && digits.starts_with('0') {
            return err(self.line, format!("{word} has a leading zero: write the number without it, or put the text in \"quotes\""));
        }
        let clean: String = word.chars().filter(|ch| *ch != '_').collect();
        match clean.parse::<i64>() {
            Ok(number) => Ok(Value::Int(number)),
            Err(_) => err(self.line, format!("{word} is larger than a whole number of 63 bits")),
        }
    }
}

fn word_continues(bytes: &[u8], at: usize) -> bool {
    bytes.get(at).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

/// Puts `value` at the dotted `path` below `table`, making the tables on the way.
fn put_dotted(table: &mut Table, path: &[String], line: u32, value: Value) -> Result<(), TomlError> {
    let (last, parents) = path.split_last().ok_or(TomlError { line, what: "an empty key".to_string() })?;
    let mut current = table;
    for part in parents {
        if current.entry(part).is_none() {
            current.insert(part.clone(), line, Value::Table(Table { line, ..Table::default() }), false)?;
        }
        let Some(entry) = current.entry_mut(part) else { return err(line, "a table is missing") };
        let kind = entry.value.kind();
        match &mut entry.value {
            Value::Table(inner) if !inner.defined => current = inner,
            Value::Table(_) => return err(line, format!("{part} is a table written on its own and cannot be added to by a dotted key")),
            _ => return err(line, format!("{part} is {kind}, so a key cannot be written below it")),
        }
    }
    current.insert(last.clone(), line, value, false)
}

/// The table a header names, made on the way where it is missing.
fn walk<'t>(root: &'t mut Table, path: &[String], line: u32) -> Result<&'t mut Table, TomlError> {
    let mut current = root;
    for part in path {
        if current.entry(part).is_none() {
            current.insert(part.clone(), line, Value::Table(Table { line, ..Table::default() }), false)?;
        }
        let Some(entry) = current.entry_mut(part) else { return err(line, "a table is missing") };
        let kind = entry.value.kind();
        let appendable = entry.appendable;
        match &mut entry.value {
            Value::Table(inner) => current = inner,
            Value::Arr(rows) if appendable => match rows.last_mut() {
                Some(Value::Table(inner)) => current = inner,
                _ => return err(line, format!("{part} has no row to put a table in")),
            },
            _ => return err(line, format!("{part} is {kind}, so a table cannot be written below it")),
        }
    }
    Ok(current)
}

/// The value that `text` starts with, and how many bytes of it it takes.
pub(crate) fn value_at(text: &str) -> Option<(Value, usize)> {
    let mut parser = Parser { bytes: text.as_bytes(), text, at: 0, line: 1 };
    parser.value(0).ok().map(|value| (value, parser.at))
}

/// Reads the text of an `sdt.toml`.
///
/// # Errors
///
/// A [`TomlError`] with the line of the first problem.
pub fn parse(text: &str) -> Result<Table, TomlError> {
    let mut parser = Parser { bytes: text.as_bytes(), text, at: 0, line: 1 };
    let mut root = Table { defined: true, ..Table::default() };
    let mut header: Vec<String> = Vec::new();
    loop {
        parser.space();
        let Some(byte) = parser.peek() else { return Ok(root) };
        if byte == b'[' {
            let line = parser.line;
            let rows = parser.bytes[parser.at..].starts_with(b"[[");
            parser.at += if rows { 2 } else { 1 };
            let path = parser.key_path()?;
            parser.blank();
            let closing: &[u8] = if rows { b"]]" } else { b"]" };
            if !parser.bytes[parser.at..].starts_with(closing) {
                return err(line, format!("the header {} is not closed with {}", path.join("."), String::from_utf8_lossy(closing)));
            }
            parser.at += closing.len();
            parser.end_of_line()?;
            let (last, parents) = path.split_last().ok_or(TomlError { line, what: "an empty header".to_string() })?;
            let parent = walk(&mut root, parents, line)?;
            if rows {
                match parent.entry_mut(last) {
                    None => parent.insert(last.clone(), line, Value::Arr(vec![Value::Table(Table { line, defined: true, ..Table::default() })]), true)?,
                    Some(entry) if entry.appendable => {
                        if let Value::Arr(items) = &mut entry.value {
                            items.push(Value::Table(Table { line, defined: true, ..Table::default() }));
                        }
                    }
                    Some(entry) => return err(line, format!("[[{}]] is written after {} was written as {} (line {})", path.join("."), last, entry.value.kind(), entry.line)),
                }
            } else {
                match parent.entry_mut(last) {
                    None => parent.insert(last.clone(), line, Value::Table(Table { line, defined: true, ..Table::default() }), false)?,
                    Some(entry) => match &mut entry.value {
                        Value::Table(table) if !table.defined => {
                            table.defined = true;
                            table.line = line;
                        }
                        _ => return err(line, format!("[{}] is written twice (first on line {})", path.join("."), entry.line)),
                    },
                }
            }
            header = path;
        } else {
            let line = parser.line;
            let path = parser.key_path()?;
            parser.blank();
            if parser.peek() != Some(b'=') {
                return err(line, format!("after the key {} comes {}, and = was expected", path.join("."), parser.here()));
            }
            parser.at += 1;
            let value = parser.value(0)?;
            parser.end_of_line()?;
            let table = walk(&mut root, &header, line)?;
            put_dotted(table, &path, line, value)?;
        }
    }
}

#[cfg(test)]
#[path = "tomlite_test.rs"]
mod tests;
