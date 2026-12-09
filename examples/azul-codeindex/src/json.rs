//! A small, tolerant JSON reader.
//!
//! It reads from a byte slice with one index. It allocates only for the values it returns, never per
//! byte. A string without escapes is one copy of the slice. Bad input gives a `JsonError` with the
//! byte offset, never a panic.
//!
//! The reader is tolerant in these places:
//! - a UTF-8 byte order mark at the start is skipped,
//! - a trailing comma in an array or object is accepted,
//! - raw control characters inside a string are accepted,
//! - a lone surrogate in a `\u` escape becomes U+FFFD,
//! - a number is any run of `0-9 + - . e E` that `f64` reads (so `01` and `1.` pass).
//!
//! Every limit is a constant below. A document over a limit is an error value, not a crash.

/// The largest document `parse` reads (bytes). A larger one gives `JsonError::TooLarge`.
pub const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// The deepest nesting of arrays and objects. A deeper one gives `JsonError::TooDeep`.
pub const MAX_DEPTH: usize = 128;
/// The longest string (bytes, after the escapes are decoded). A longer one gives `StringTooLong`.
pub const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;
/// The most values one document holds (every array item and every object value counts).
pub const MAX_NODES: usize = 4_000_000;
/// The longest number token (bytes).
const MAX_NUMBER_BYTES: usize = 1024;

/// A JSON value. An object keeps the order of its members and its duplicate keys.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

/// Why a document could not be read. `at` is a byte offset into the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonError {
    /// The text ended inside a value.
    Eof { at: usize },
    /// A character that does not fit here. `found` is the character at `at`.
    Unexpected { at: usize, found: char },
    /// A backslash escape that is not valid, or a `\u` without four hex digits.
    BadEscape { at: usize },
    /// A number token that `f64` cannot read, or that is too long or not finite.
    BadNumber { at: usize },
    /// Arrays and objects are nested deeper than `MAX_DEPTH`.
    TooDeep { at: usize },
    /// The document is longer than `MAX_INPUT_BYTES`. `len` is its length.
    TooLarge { len: usize },
    /// A string is longer than `MAX_STRING_BYTES`.
    StringTooLong { at: usize },
    /// The document holds more than `MAX_NODES` values.
    TooMany { at: usize },
}

impl JsonError {
    /// The byte offset of the error (0 for `TooLarge`).
    pub fn at(&self) -> usize {
        match *self {
            JsonError::Eof { at }
            | JsonError::Unexpected { at, .. }
            | JsonError::BadEscape { at }
            | JsonError::BadNumber { at }
            | JsonError::TooDeep { at }
            | JsonError::StringTooLong { at }
            | JsonError::TooMany { at } => at,
            JsonError::TooLarge { .. } => 0,
        }
    }
}

impl Json {
    /// The first member of an object with this key. `None` for other values.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The item of an array. `None` for other values and for an index out of range.
    pub fn at(&self, index: usize) -> Option<&Json> {
        match self {
            Json::Arr(items) => items.get(index),
            _ => None,
        }
    }

    /// Follows a path of object keys.
    pub fn path(&self, keys: &[&str]) -> Option<&Json> {
        let mut cur = self;
        for key in keys {
            cur = cur.get(key)?;
        }
        Some(cur)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// A whole number from 0 up to 2^53 (the largest `f64` that is exact). Else `None`.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Num(n) if *n >= 0.0 && n.fract() == 0.0 && *n <= 9_007_199_254_740_992.0 => Some(*n as u64),
            _ => None,
        }
    }

    /// A whole number within +-2^53. Else `None`.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Num(n) if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_992.0 => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Obj(members) => Some(members.as_slice()),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Json::Null)
    }

    /// `get(key)` then `as_str`.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }

    /// `get(key)` then `as_u64`.
    pub fn get_u64(&self, key: &str) -> Option<u64> {
        self.get(key)?.as_u64()
    }

    /// `get(key)` then `as_bool`.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key)?.as_bool()
    }

    /// `get(key)` then `as_arr`.
    pub fn get_arr(&self, key: &str) -> Option<&[Json]> {
        self.get(key)?.as_arr()
    }
}

/// Reads one document. The whole text must be one value (spaces around it are fine).
pub fn parse(text: &str) -> Result<Json, JsonError> {
    let (value, _) = run(text, true)?;
    Ok(value)
}

/// Reads one value from the start of the text and returns it with the offset where it ends. The text
/// after the value is not looked at. A byte order mark and spaces before the value are skipped.
pub fn parse_prefix(text: &str) -> Result<(Json, usize), JsonError> {
    run(text, false)
}

/// Reads JSON Lines. It gives the 0-based line index and the result of each line that starts with
/// `{` (after spaces). Empty lines and other lines are skipped, but they count in the index.
pub fn parse_lines(text: &str) -> impl Iterator<Item = (usize, Result<Json, JsonError>)> + '_ {
    text.split('\n').enumerate().filter_map(|(index, line)| {
        let line = line.trim_start_matches(|c| c == ' ' || c == '\t' || c == '\r');
        if line.starts_with('{') {
            Some((index, parse(line)))
        } else {
            None
        }
    })
}

fn run(text: &str, whole: bool) -> Result<(Json, usize), JsonError> {
    if text.len() > MAX_INPUT_BYTES {
        return Err(JsonError::TooLarge { len: text.len() });
    }
    let mut reader = Reader { text, b: text.as_bytes(), i: 0, nodes: 0 };
    if text.starts_with('\u{feff}') {
        reader.i = 3;
    }
    let value = reader.value(0)?;
    if whole {
        reader.skip_ws();
        if reader.i < reader.b.len() {
            return Err(reader.unexpected(reader.i));
        }
    }
    Ok((value, reader.i))
}

struct Reader<'a> {
    text: &'a str,
    b: &'a [u8],
    i: usize,
    nodes: usize,
}

fn char_at(text: &str, at: usize) -> char {
    text.get(at..).and_then(|t| t.chars().next()).unwrap_or('\u{fffd}')
}

impl<'a> Reader<'a> {
    fn eof(&self) -> JsonError {
        JsonError::Eof { at: self.b.len() }
    }

    fn unexpected(&self, at: usize) -> JsonError {
        JsonError::Unexpected { at, found: char_at(self.text, at) }
    }

    fn skip_ws(&mut self) {
        while let Some(&c) = self.b.get(self.i) {
            if c == b' ' || c == b'\n' || c == b'\t' || c == b'\r' {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, JsonError> {
        self.skip_ws();
        let c = match self.b.get(self.i) {
            Some(&c) => c,
            None => return Err(self.eof()),
        };
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(JsonError::TooMany { at: self.i });
        }
        match c {
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b'"' => Ok(Json::Str(self.string()?)),
            b't' => self.literal(b"true", Json::Bool(true)),
            b'f' => self.literal(b"false", Json::Bool(false)),
            b'n' => self.literal(b"null", Json::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(self.unexpected(self.i)),
        }
    }

    fn literal(&mut self, word: &[u8], value: Json) -> Result<Json, JsonError> {
        for (k, &want) in word.iter().enumerate() {
            match self.b.get(self.i + k) {
                None => return Err(self.eof()),
                Some(&got) if got != want => return Err(self.unexpected(self.i + k)),
                Some(_) => {}
            }
        }
        self.i += word.len();
        Ok(value)
    }

    fn number(&mut self) -> Result<Json, JsonError> {
        let start = self.i;
        let mut j = start;
        while let Some(&c) = self.b.get(j) {
            match c {
                b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E' => j += 1,
                _ => break,
            }
        }
        if j - start > MAX_NUMBER_BYTES {
            return Err(JsonError::BadNumber { at: start });
        }
        let token = match self.text.get(start..j) {
            Some(t) => t,
            None => return Err(JsonError::BadNumber { at: start }),
        };
        match token.parse::<f64>() {
            Ok(n) if n.is_finite() => {
                self.i = j;
                Ok(Json::Num(n))
            }
            _ => Err(JsonError::BadNumber { at: start }),
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, JsonError> {
        if depth >= MAX_DEPTH {
            return Err(JsonError::TooDeep { at: self.i });
        }
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.b.get(self.i) {
                None => return Err(self.eof()),
                Some(&b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                Some(_) => {}
            }
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            match self.b.get(self.i) {
                None => return Err(self.eof()),
                Some(&b',') => self.i += 1,
                Some(&b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                Some(_) => return Err(self.unexpected(self.i)),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, JsonError> {
        if depth >= MAX_DEPTH {
            return Err(JsonError::TooDeep { at: self.i });
        }
        self.i += 1;
        let mut members: Vec<(String, Json)> = Vec::new();
        loop {
            self.skip_ws();
            match self.b.get(self.i) {
                None => return Err(self.eof()),
                Some(&b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(members));
                }
                Some(&b'"') => {}
                Some(_) => return Err(self.unexpected(self.i)),
            }
            let key = self.string()?;
            self.skip_ws();
            match self.b.get(self.i) {
                None => return Err(self.eof()),
                Some(&b':') => self.i += 1,
                Some(_) => return Err(self.unexpected(self.i)),
            }
            let value = self.value(depth + 1)?;
            members.push((key, value));
            self.skip_ws();
            match self.b.get(self.i) {
                None => return Err(self.eof()),
                Some(&b',') => self.i += 1,
                Some(&b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(members));
                }
                Some(_) => return Err(self.unexpected(self.i)),
            }
        }
    }

    /// Reads a string. `self.i` is at the opening quote.
    fn string(&mut self) -> Result<String, JsonError> {
        let open = self.i;
        let start = open + 1;
        let mut j = start;
        while let Some(&c) = self.b.get(j) {
            if c == b'"' || c == b'\\' {
                break;
            }
            j += 1;
        }
        match self.b.get(j) {
            None => return Err(self.eof()),
            Some(&b'"') => {
                if j - start > MAX_STRING_BYTES {
                    return Err(JsonError::StringTooLong { at: open });
                }
                let s = self.text.get(start..j).ok_or_else(|| self.unexpected(start))?;
                self.i = j + 1;
                return Ok(s.to_owned());
            }
            Some(_) => {}
        }
        // The slow path: the string has escapes.
        let mut out = String::with_capacity((j - start).saturating_add(16).min(MAX_STRING_BYTES));
        let mut seg = start;
        loop {
            // `j` is at a backslash or a quote, `seg..j` is plain text.
            if out.len().saturating_add(j - seg) > MAX_STRING_BYTES {
                return Err(JsonError::StringTooLong { at: open });
            }
            out.push_str(self.text.get(seg..j).ok_or_else(|| self.unexpected(seg))?);
            match self.b.get(j) {
                None => return Err(self.eof()),
                Some(&b'"') => {
                    self.i = j + 1;
                    return Ok(out);
                }
                Some(_) => {
                    let (ch, next) = self.escape(j)?;
                    out.push(ch);
                    j = next;
                    seg = next;
                }
            }
            while let Some(&c) = self.b.get(j) {
                if c == b'"' || c == b'\\' {
                    break;
                }
                j += 1;
            }
            if j >= self.b.len() {
                return Err(self.eof());
            }
        }
    }

    /// Decodes the escape that starts at the backslash `at`. Gives the character and the index after
    /// the escape.
    fn escape(&self, at: usize) -> Result<(char, usize), JsonError> {
        let c = match self.b.get(at + 1) {
            Some(&c) => c,
            None => return Err(self.eof()),
        };
        let simple = match c {
            b'"' => Some('"'),
            b'\\' => Some('\\'),
            b'/' => Some('/'),
            b'b' => Some('\u{8}'),
            b'f' => Some('\u{c}'),
            b'n' => Some('\n'),
            b'r' => Some('\r'),
            b't' => Some('\t'),
            _ => None,
        };
        if let Some(ch) = simple {
            return Ok((ch, at + 2));
        }
        if c != b'u' {
            return Err(JsonError::BadEscape { at });
        }
        let unit = self.hex4(at + 2)?;
        let mut next = at + 6;
        if (0xD800..0xDC00).contains(&unit) {
            // A high surrogate: a low surrogate escape must follow.
            if self.b.get(next) == Some(&b'\\') && self.b.get(next + 1) == Some(&b'u') {
                if let Ok(low) = self.hex4(next + 2) {
                    if (0xDC00..0xE000).contains(&low) {
                        next += 6;
                        let cp = 0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
                        return Ok((char::from_u32(cp).unwrap_or('\u{fffd}'), next));
                    }
                }
            }
            return Ok(('\u{fffd}', next));
        }
        if (0xDC00..0xE000).contains(&unit) {
            return Ok(('\u{fffd}', next));
        }
        Ok((char::from_u32(unit).unwrap_or('\u{fffd}'), next))
    }

    fn hex4(&self, at: usize) -> Result<u32, JsonError> {
        let mut v = 0u32;
        for k in 0..4 {
            let c = match self.b.get(at + k) {
                Some(&c) => c,
                None => return Err(self.eof()),
            };
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => return Err(JsonError::BadEscape { at: at + k }),
            };
            v = v * 16 + d as u32;
        }
        Ok(v)
    }
}

#[cfg(test)]
#[path = "json_test.rs"]
mod tests;
