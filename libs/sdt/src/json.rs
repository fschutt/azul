//! The manifest's JSON, read strictly (section 2.8, "Limits and parser rules", and rule 15 of 2.14).
//!
//! A manifest comes from a builder, but a reader must also survive a hostile container, so this is
//! not a general JSON parser. It refuses, with the number of the rule and the byte it stopped at:
//!
//! - more than 12 levels of nesting (checked before it recurses, so a nesting of 100,000 costs the stack
//!   of 13 calls),
//! - a duplicate key in any object, and the keys `__proto__`, `constructor` and `prototype`,
//! - a number that is not an integer from 0 to 2^53 - 1: no sign, so no `-0`, no fraction, no exponent,
//!   no leading zero,
//! - invalid UTF-8, a lone surrogate, and a control character other than tab and newline (NUL included),
//! - a string over 4 KiB and a member name over 64 bytes,
//! - anything after the value.
//!
//! The writer ([`write`]) is the other half: it prints a value in one fixed way (compact, members in the
//! order they were made), so that the same inputs give the same bytes on every platform.

use std::collections::HashSet;

use crate::error::{Result, SdtError};

/// The deepest nesting a manifest may have.
pub const MAX_DEPTH: usize = 12;
/// The longest string, in bytes.
pub const MAX_STRING_BYTES: usize = 4096;
/// The longest member name, in bytes.
pub const MAX_NAME_BYTES: usize = 64;
/// The largest integer: 2^53 - 1.
pub const MAX_INT: u64 = (1 << 53) - 1;

/// A value of the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(u64),
    Str(String),
    Arr(Vec<Json>),
    /// The members in the order they were written.
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// The member `name` of an object.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Obj(members) => members.iter().find(|(key, _)| key == name).map(|(_, value)| value),
            _ => None,
        }
    }

    /// The text of a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(text) => Some(text),
            _ => None,
        }
    }

    /// The number of an integer.
    #[must_use]
    pub fn as_int(&self) -> Option<u64> {
        match self {
            Json::Int(number) => Some(*number),
            _ => None,
        }
    }

    /// The truth of a boolean.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The items of an array.
    #[must_use]
    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items),
            _ => None,
        }
    }

    /// The members of an object.
    #[must_use]
    pub fn as_obj(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Obj(members) => Some(members),
            _ => None,
        }
    }
}

fn refuse(code: &'static str, at: usize, what: &str) -> SdtError {
    SdtError::reject(15, code, format!("{what} (at byte {at} of the manifest)"))
}

/// Reads a manifest.
///
/// # Errors
///
/// Rule 15 of section 2.14 for every refusal above (`sdt-reject-json-*`), and `sdt-too-large` when the
/// text is longer than `max_bytes`.
pub fn parse(bytes: &[u8], max_bytes: usize) -> Result<Json> {
    if bytes.len() > max_bytes {
        return Err(SdtError::too_large("manifest-bytes", "the manifest", bytes.len() as u64, max_bytes as u64));
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err(refuse("sdt-reject-json-utf8", 0, "the manifest is not valid UTF-8"));
    }
    let mut reader = Reader { bytes, at: 0 };
    reader.space();
    let value = reader.value(0)?;
    reader.space();
    if reader.at != bytes.len() {
        return Err(refuse("sdt-reject-json-trailing", reader.at, "there is more after the value"));
    }
    Ok(value)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn expect(&mut self, byte: u8, what: &str) -> Result<()> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(refuse("sdt-reject-json-syntax", self.at, what))
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(refuse("sdt-reject-json-syntax", self.at, "this is no JSON value"))
        }
    }

    /// `depth` is the number of containers around this value.
    fn value(&mut self, depth: usize) -> Result<Json> {
        match self.peek() {
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => Ok(Json::Str(self.string(MAX_STRING_BYTES, "sdt-reject-json-string")?)),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'0'..=b'9' | b'-') => self.number(),
            _ => Err(refuse("sdt-reject-json-syntax", self.at, "a value was expected")),
        }
    }

    fn enter(&self, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            Err(refuse("sdt-reject-json-depth", self.at, &format!("the nesting is deeper than {MAX_DEPTH} levels")))
        } else {
            Ok(())
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json> {
        self.enter(depth)?;
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            self.space();
            items.push(self.value(depth)?);
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err(refuse("sdt-reject-json-syntax", self.at, "a comma or the end of the array was expected")),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json> {
        self.enter(depth)?;
        self.at += 1;
        let mut members: Vec<(String, Json)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Json::Obj(members));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return Err(refuse("sdt-reject-json-syntax", self.at, "a member name was expected"));
            }
            let name_at = self.at;
            let name = self.string(MAX_NAME_BYTES, "sdt-reject-json-name")?;
            if matches!(name.as_str(), "__proto__" | "constructor" | "prototype") {
                return Err(refuse("sdt-reject-json-reserved", name_at, &format!("the member name {name} is reserved")));
            }
            let duplicate = if members.len() < 16 {
                members.iter().any(|(key, _)| *key == name)
            } else {
                if seen.is_empty() {
                    seen.extend(members.iter().map(|(key, _)| key.clone()));
                }
                !seen.insert(name.clone())
            };
            if duplicate {
                return Err(refuse("sdt-reject-json-duplicate", name_at, &format!("the member {name} is there twice")));
            }
            self.space();
            self.expect(b':', "a colon was expected")?;
            self.space();
            let value = self.value(depth)?;
            members.push((name, value));
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Obj(members));
                }
                _ => return Err(refuse("sdt-reject-json-syntax", self.at, "a comma or the end of the object was expected")),
            }
        }
    }

    fn number(&mut self) -> Result<Json> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            return Err(refuse("sdt-reject-json-number", start, "a number with a sign is refused (integers from 0 up, no -0)"));
        }
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        let digits = &self.bytes[start..self.at];
        if digits.len() > 1 && digits[0] == b'0' {
            return Err(refuse("sdt-reject-json-number", start, "a number with a leading zero is refused"));
        }
        if matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
            return Err(refuse("sdt-reject-json-number", self.at, "a fraction or an exponent is refused (integers only)"));
        }
        if digits.len() > 16 {
            return Err(refuse("sdt-reject-json-number", start, "the number is over 2^53 - 1"));
        }
        let mut number: u64 = 0;
        for digit in digits {
            number = number * 10 + u64::from(digit - b'0');
        }
        if number > MAX_INT {
            return Err(refuse("sdt-reject-json-number", start, "the number is over 2^53 - 1"));
        }
        Ok(Json::Int(number))
    }

    /// A string, with the escapes resolved, at most `max` bytes after that.
    fn string(&mut self, max: usize, too_long: &'static str) -> Result<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(byte) = self.peek() else {
                return Err(refuse("sdt-reject-json-syntax", self.at, "the string is not closed"));
            };
            match byte {
                b'"' => {
                    self.at += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.at += 1;
                    let escaped = self.peek().ok_or_else(|| refuse("sdt-reject-json-syntax", self.at, "the string is not closed"))?;
                    self.at += 1;
                    let ch = match escaped {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'n' => '\n',
                        b't' => '\t',
                        b'b' | b'f' | b'r' => return Err(refuse("sdt-reject-json-control", self.at - 1, "a control character is refused (tab and newline only)")),
                        b'u' => self.unicode()?,
                        _ => return Err(refuse("sdt-reject-json-syntax", self.at - 1, "this escape is no JSON escape")),
                    };
                    out.push(ch);
                }
                0x00..=0x1f => return Err(refuse("sdt-reject-json-control", self.at, "a control character is refused (tab and newline only, written as escapes)")),
                _ => {
                    // the input is valid UTF-8 (checked once in `parse`): take the whole character from a window of four bytes
                    let window = &self.bytes[self.at..(self.at + 4).min(self.bytes.len())];
                    let valid = match std::str::from_utf8(window) {
                        Ok(text) => text,
                        Err(error) => std::str::from_utf8(&window[..error.valid_up_to()]).map_err(|_| refuse("sdt-reject-json-utf8", self.at, "the manifest is not valid UTF-8"))?,
                    };
                    let ch = valid.chars().next().ok_or_else(|| refuse("sdt-reject-json-utf8", self.at, "the manifest is not valid UTF-8"))?;
                    if ch.is_control() {
                        return Err(refuse("sdt-reject-json-control", self.at, "a control character is refused (tab and newline only)"));
                    }
                    out.push(ch);
                    self.at += ch.len_utf8();
                }
            }
            if out.len() > max {
                return Err(refuse(too_long, self.at, &format!("the text is longer than {max} bytes")));
            }
        }
    }

    fn hex4(&mut self) -> Result<u32> {
        let mut value = 0u32;
        for _ in 0..4 {
            let digit = self.peek().and_then(|b| char::from(b).to_digit(16)).ok_or_else(|| refuse("sdt-reject-json-syntax", self.at, "\\u needs four hexadecimal digits"))?;
            value = value * 16 + digit;
            self.at += 1;
        }
        Ok(value)
    }

    fn unicode(&mut self) -> Result<char> {
        let first_at = self.at - 2;
        let first = self.hex4()?;
        let code = match first {
            0xD800..=0xDBFF => {
                if self.bytes[self.at..].starts_with(b"\\u") {
                    self.at += 2;
                    let second = self.hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&second) {
                        return Err(refuse("sdt-reject-json-surrogate", first_at, "a lone surrogate is refused"));
                    }
                    0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                } else {
                    return Err(refuse("sdt-reject-json-surrogate", first_at, "a lone surrogate is refused"));
                }
            }
            0xDC00..=0xDFFF => return Err(refuse("sdt-reject-json-surrogate", first_at, "a lone surrogate is refused")),
            other => other,
        };
        let ch = char::from_u32(code).ok_or_else(|| refuse("sdt-reject-json-surrogate", first_at, "this is no character"))?;
        if ch.is_control() && ch != '\t' && ch != '\n' {
            return Err(refuse("sdt-reject-json-control", first_at, "a control character is refused (tab and newline only)"));
        }
        Ok(ch)
    }
}

/// Prints a value: compact, members in their order, strings with the escapes JSON needs.
pub fn write(value: &Json, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Int(number) => out.push_str(&number.to_string()),
        Json::Str(text) => write_string(text, out),
        Json::Arr(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Json::Obj(members) => {
            out.push('{');
            for (index, (name, item)) in members.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(name, out);
                out.push(':');
                write(item, out);
            }
            out.push('}');
        }
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The compact text of a value.
#[must_use]
pub fn to_text(value: &Json) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

#[cfg(test)]
#[path = "json_test.rs"]
mod tests;
