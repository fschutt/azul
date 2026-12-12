//! A small TOML reader: only what `Cargo.toml` needs. Tables and arrays of tables with dotted
//! names, strings (basic, literal, multi-line), booleans, integers, arrays and inline tables.
//! It never fails: what it cannot read is skipped up to the end of the line. Dotted keys
//! (`serde.workspace = true`) stay one key with the dots in it.

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Bool(bool),
    Int(i64),
    Arr(Vec<Value>),
    /// An inline table `{ a = 1 }`.
    Table(Vec<(String, Value)>),
    /// A float, a date or something not read.
    Other,
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Value]> {
        match self {
            Value::Arr(a) => Some(a),
            _ => None,
        }
    }

    /// The value of `key` when this is an inline table.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Table(t) => t.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// `[a.b]` (or `[[a.b]]` with `array_item`): the name and the keys in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub path: Vec<String>,
    pub array_item: bool,
    pub entries: Vec<(String, Value)>,
}

impl Table {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(|v| v.as_str())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toml {
    /// The tables in file order. The keys before the first header are in the table with an empty path.
    pub tables: Vec<Table>,
}

impl Toml {
    /// The first table with exactly this path (`["package"]`).
    pub fn table(&self, path: &[&str]) -> Option<&Table> {
        self.tables.iter().find(|t| t.path.len() == path.len() && t.path.iter().zip(path).all(|(a, b)| a == b))
    }

    /// Every table with this path (`["bin"]` for the `[[bin]]` entries).
    pub fn all(&self, path: &[&str]) -> Vec<&Table> {
        self.tables.iter().filter(|t| t.path.len() == path.len() && t.path.iter().zip(path).all(|(a, b)| a == b)).collect()
    }
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

const MAX_DEPTH: u32 = 32;

impl<'a> P<'a> {
    fn peek(&self) -> u8 {
        self.b.get(self.i).copied().unwrap_or(0)
    }

    fn eof(&self) -> bool {
        self.i >= self.b.len()
    }

    fn skip_ws(&mut self) {
        while !self.eof() && matches!(self.peek(), b' ' | b'\t' | b'\r') {
            self.i += 1;
        }
    }

    fn skip_to_eol(&mut self) {
        while !self.eof() && self.peek() != b'\n' {
            self.i += 1;
        }
    }

    /// Whitespace, newlines and comments.
    fn skip_all(&mut self) {
        loop {
            self.skip_ws();
            match self.peek() {
                b'\n' => self.i += 1,
                b'#' => self.skip_to_eol(),
                _ => break,
            }
        }
    }

    fn key_part(&mut self) -> Option<String> {
        self.skip_ws();
        match self.peek() {
            b'"' => self.basic_string(),
            b'\'' => self.literal_string(),
            c if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' => {
                let s = self.i;
                while !self.eof() && (self.peek().is_ascii_alphanumeric() || matches!(self.peek(), b'_' | b'-')) {
                    self.i += 1;
                }
                Some(String::from_utf8_lossy(&self.b[s..self.i]).into_owned())
            }
            _ => None,
        }
    }

    /// A dotted key: the parts.
    fn dotted(&mut self) -> Option<Vec<String>> {
        let mut parts = vec![self.key_part()?];
        loop {
            self.skip_ws();
            if self.peek() == b'.' {
                self.i += 1;
                parts.push(self.key_part()?);
            } else {
                return Some(parts);
            }
        }
    }

    fn basic_string(&mut self) -> Option<String> {
        // at the opening quote
        if self.b[self.i..].starts_with(b"\"\"\"") {
            self.i += 3;
            let mut out: Vec<u8> = Vec::new();
            while !self.eof() {
                if self.b[self.i..].starts_with(b"\"\"\"") {
                    self.i += 3;
                    return Some(String::from_utf8_lossy(&out).into_owned());
                }
                if self.peek() == b'\\' {
                    self.i += 1;
                    self.escape(&mut out);
                    continue;
                }
                out.push(self.peek());
                self.i += 1;
            }
            return Some(String::from_utf8_lossy(&out).into_owned());
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        while !self.eof() {
            match self.peek() {
                b'"' => {
                    self.i += 1;
                    return Some(String::from_utf8_lossy(&out).into_owned());
                }
                b'\n' => return None,
                b'\\' => {
                    self.i += 1;
                    self.escape(&mut out);
                }
                c => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
        None
    }

    fn escape(&mut self, out: &mut Vec<u8>) {
        let c = self.peek();
        self.i += 1;
        match c {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'"' => out.push(b'"'),
            b'\\' => out.push(b'\\'),
            b'u' | b'U' => {
                let n = if c == b'u' { 4 } else { 8 };
                let mut v = 0u32;
                for _ in 0..n {
                    let d = (self.peek() as char).to_digit(16);
                    match d {
                        Some(d) => {
                            v = v.wrapping_mul(16).wrapping_add(d);
                            self.i += 1;
                        }
                        None => break,
                    }
                }
                let ch = char::from_u32(v).unwrap_or('\u{fffd}');
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            b'\n' => {
                // a line-ending backslash in a multi-line string: the whitespace after it goes
                while !self.eof() && matches!(self.peek(), b' ' | b'\t' | b'\n' | b'\r') {
                    self.i += 1;
                }
            }
            other => out.push(other),
        }
    }

    fn literal_string(&mut self) -> Option<String> {
        if self.b[self.i..].starts_with(b"'''") {
            self.i += 3;
            let s = self.i;
            while !self.eof() {
                if self.b[self.i..].starts_with(b"'''") {
                    let r = String::from_utf8_lossy(&self.b[s..self.i]).into_owned();
                    self.i += 3;
                    return Some(r);
                }
                self.i += 1;
            }
            return Some(String::from_utf8_lossy(&self.b[s..]).into_owned());
        }
        self.i += 1;
        let s = self.i;
        while !self.eof() && self.peek() != b'\'' && self.peek() != b'\n' {
            self.i += 1;
        }
        if self.peek() != b'\'' {
            return None;
        }
        let r = String::from_utf8_lossy(&self.b[s..self.i]).into_owned();
        self.i += 1;
        Some(r)
    }

    fn value(&mut self, depth: u32) -> Option<Value> {
        self.skip_ws();
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek() {
            b'"' => self.basic_string().map(Value::Str),
            b'\'' => self.literal_string().map(Value::Str),
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    self.skip_all();
                    match self.peek() {
                        b']' => {
                            self.i += 1;
                            return Some(Value::Arr(v));
                        }
                        b',' => self.i += 1,
                        0 if self.eof() => return Some(Value::Arr(v)),
                        _ => {
                            let before = self.i;
                            match self.value(depth + 1) {
                                Some(x) => v.push(x),
                                None => {
                                    if self.i == before {
                                        self.i += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut t = Vec::new();
                loop {
                    self.skip_all();
                    match self.peek() {
                        b'}' => {
                            self.i += 1;
                            return Some(Value::Table(t));
                        }
                        b',' => self.i += 1,
                        0 if self.eof() => return Some(Value::Table(t)),
                        _ => {
                            let before = self.i;
                            if let Some(k) = self.dotted() {
                                self.skip_ws();
                                if self.peek() == b'=' {
                                    self.i += 1;
                                    if let Some(v) = self.value(depth + 1) {
                                        t.push((k.join("."), v));
                                    }
                                }
                            }
                            if self.i == before {
                                self.i += 1;
                            }
                        }
                    }
                }
            }
            b't' if self.b[self.i..].starts_with(b"true") => {
                self.i += 4;
                Some(Value::Bool(true))
            }
            b'f' if self.b[self.i..].starts_with(b"false") => {
                self.i += 5;
                Some(Value::Bool(false))
            }
            c if c.is_ascii_digit() || c == b'-' || c == b'+' => {
                let s = self.i;
                while !self.eof() && !matches!(self.peek(), b',' | b']' | b'}' | b'\n' | b'#' | b' ' | b'\t' | b'\r') {
                    self.i += 1;
                }
                let t = String::from_utf8_lossy(&self.b[s..self.i]).replace('_', "");
                match t.parse::<i64>() {
                    Ok(n) => Some(Value::Int(n)),
                    Err(_) => Some(Value::Other),
                }
            }
            b'\n' | 0 => None,
            _ => {
                // inf, nan, dates, junk: skip the token
                while !self.eof() && !matches!(self.peek(), b',' | b']' | b'}' | b'\n' | b'#') {
                    self.i += 1;
                }
                Some(Value::Other)
            }
        }
    }
}

/// Reads `text`. Never fails.
pub fn parse(text: &str) -> Toml {
    let mut p = P { b: text.as_bytes(), i: 0 };
    if p.b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        p.i = 3;
    }
    let mut out = Toml { tables: vec![Table { path: Vec::new(), array_item: false, entries: Vec::new() }] };
    let mut guard = 0usize;
    while !p.eof() {
        guard += 1;
        if guard > 4_000_000 {
            break;
        }
        p.skip_all();
        if p.eof() {
            break;
        }
        let start = p.i;
        if p.peek() == b'[' {
            let array = p.b[p.i..].starts_with(b"[[");
            p.i += if array { 2 } else { 1 };
            let path = p.dotted();
            p.skip_ws();
            let closed = if array { p.b[p.i..].starts_with(b"]]") } else { p.peek() == b']' };
            if closed {
                p.i += if array { 2 } else { 1 };
            }
            if let (Some(path), true) = (path, closed) {
                out.tables.push(Table { path, array_item: array, entries: Vec::new() });
            }
            p.skip_to_eol();
        } else if let Some(k) = p.dotted() {
            p.skip_ws();
            if p.peek() == b'=' {
                p.i += 1;
                if let Some(v) = p.value(0) {
                    if let Some(t) = out.tables.last_mut() {
                        t.entries.push((k.join("."), v));
                    }
                }
            }
            p.skip_to_eol();
        } else {
            p.skip_to_eol();
        }
        if p.i == start {
            p.i += 1;
        }
    }
    out
}

#[cfg(test)]
#[path = "toml_test.rs"]
mod tests;
