//! `CALL az_HANDLE(1, 'a', ?)`: the text by which PHP names an approved statement, read into the handle and its values.
//!
//! The values are read the way MySQL reads them, because a driver wrote them for MySQL (PDO puts them into the text itself unless it is told
//! not to). Nothing is decided here: the handle and the values go to the one gate, and what runs is the approved text with the values bound.
//! A text that is read in another way than its writer meant is a wrong value, never another statement.

use crate::relay::backend::BindValue;

/// The most values of a call: what `POST /_azl/sql` takes.
pub const MOST_VALUES: usize = 1_024;

/// A statement by its handle. A value that is `None` comes with the execution.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub handle: String,
    pub values: Vec<Option<BindValue>>,
}

impl Call {
    /// The memory that it takes: each value has a place of its own, however short it is written.
    #[must_use]
    pub fn size(&self) -> usize {
        let text = |value: &Option<BindValue>| match value {
            Some(BindValue::Text(text) | BindValue::Decimal(text)) => text.capacity(),
            Some(BindValue::Blob(bytes)) => bytes.capacity(),
            _ => 0,
        };
        self.handle.capacity() + self.values.capacity() * std::mem::size_of::<Option<BindValue>>() + self.values.iter().map(text).sum::<usize>()
    }

    /// How many values come with the execution.
    #[must_use]
    pub fn open(&self) -> usize {
        self.values.iter().filter(|value| value.is_none()).count()
    }

    /// The values with `given` in the open places; `None` when they are not as many as the places.
    #[must_use]
    pub fn filled(&self, given: Vec<BindValue>) -> Option<Vec<BindValue>> {
        if given.len() != self.open() {
            return None;
        }
        let mut given = given.into_iter();
        self.values.iter().map(|value| value.clone().or_else(|| given.next())).collect()
    }
}

struct Text<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Text<'a> {
    fn space(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// Goes over `byte`, after spaces.
    fn mark(&mut self, byte: u8) -> bool {
        self.space();
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self) -> &'a [u8] {
        let from = self.at;
        while self.peek().is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
            self.at += 1;
        }
        &self.bytes[from..self.at]
    }

    /// A text in quotes; the place is on the first quote.
    fn quoted(&mut self) -> Option<Vec<u8>> {
        let quote = self.peek()?;
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let byte = self.peek()?;
            self.at += 1;
            if byte == quote {
                if self.peek() != Some(quote) {
                    // It may be kept for long: no more memory than it needs.
                    out.shrink_to_fit();
                    return Some(out);
                }
                self.at += 1;
                out.push(quote);
            } else if byte == b'\\' {
                let next = self.peek()?;
                self.at += 1;
                match next {
                    b'0' => out.push(0),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'Z' => out.push(26),
                    // For LIKE these stay as they are.
                    b'%' | b'_' => out.extend_from_slice(&[b'\\', next]),
                    other => out.push(other),
                }
            } else {
                out.push(byte);
            }
        }
    }

    fn number(&mut self) -> Option<BindValue> {
        let from = self.at;
        if matches!(self.peek(), Some(b'-' | b'+')) {
            self.at += 1;
        }
        let digits = |text: &mut Text<'_>| {
            let start = text.at;
            while text.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                text.at += 1;
            }
            text.at - start
        };
        let mut found = digits(self);
        let mut whole = true;
        if self.peek() == Some(b'.') {
            self.at += 1;
            whole = false;
            found += digits(self);
        }
        if found == 0 {
            return None;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            whole = false;
            if matches!(self.peek(), Some(b'-' | b'+')) {
                self.at += 1;
            }
            if digits(self) == 0 {
                return None;
            }
        }
        let text = std::str::from_utf8(&self.bytes[from..self.at]).ok()?.trim_start_matches('+');
        match text.parse::<i64>() {
            Ok(number) if whole => Some(BindValue::Int(number)),
            _ => Some(BindValue::Decimal(text.to_string())),
        }
    }

    fn value(&mut self) -> Option<Option<BindValue>> {
        self.space();
        let bytes = |bytes: Vec<u8>| Some(Some(as_value(bytes)));
        match self.peek()? {
            b'?' => {
                self.at += 1;
                Some(None)
            }
            b'\'' | b'"' => bytes(self.quoted()?),
            b'0'..=b'9' if self.bytes[self.at..].starts_with(b"0x") => {
                self.at += 2;
                let digits = self.word();
                bytes(hex(digits)?)
            }
            b'0'..=b'9' | b'.' | b'-' | b'+' => self.number().map(Some),
            _ => {
                let word = self.word().to_ascii_lowercase();
                match (word.as_slice(), self.peek()) {
                    (b"null", _) => Some(Some(BindValue::Null)),
                    (b"true", _) => Some(Some(BindValue::Int(1))),
                    (b"false", _) => Some(Some(BindValue::Int(0))),
                    // What PDO writes before bytes and before a national text.
                    (b"_binary" | b"n", Some(b'\'')) => bytes(self.quoted()?),
                    (b"x", Some(b'\'')) => bytes(hex(&self.quoted()?)?),
                    _ => None,
                }
            }
        }
    }
}

fn hex(digits: &[u8]) -> Option<Vec<u8>> {
    let digit = |byte: u8| char::from(byte).to_digit(16).and_then(|digit| u8::try_from(digit).ok());
    if digits.is_empty() || digits.len() % 2 != 0 {
        return None;
    }
    digits.chunks_exact(2).map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?)).collect()
}

/// Bytes as a value: a text when they are one.
#[must_use]
pub fn as_value(bytes: Vec<u8>) -> BindValue {
    match String::from_utf8(bytes) {
        Ok(text) => BindValue::Text(text),
        Err(error) => BindValue::Blob(error.into_bytes()),
    }
}

/// Whether a text calls an approved statement at all.
#[must_use]
pub fn is_call(text: &[u8]) -> bool {
    let mut text = Text { bytes: text, at: 0 };
    text.space();
    let call = text.word().eq_ignore_ascii_case(b"CALL");
    text.space();
    call && text.word().get(..3).is_some_and(|start| start.eq_ignore_ascii_case(b"az_"))
}

/// Reads a call; `None` for a text that is not exactly one.
#[must_use]
pub fn read(text: &[u8]) -> Option<Call> {
    let mut text = Text { bytes: text, at: 0 };
    text.space();
    if !text.word().eq_ignore_ascii_case(b"CALL") {
        return None;
    }
    text.space();
    let name = std::str::from_utf8(text.word()).ok()?;
    let handle = name.get(..3).filter(|start| start.eq_ignore_ascii_case("az_")).and_then(|_| name.get(3..))?;
    if handle.is_empty() || handle.len() > 64 || !handle.bytes().all(|byte| byte.is_ascii_alphanumeric()) || !text.mark(b'(') {
        return None;
    }
    let mut values = Vec::new();
    if !text.mark(b')') {
        loop {
            if values.len() >= MOST_VALUES {
                return None;
            }
            values.push(text.value()?);
            if text.mark(b')') {
                break;
            }
            if !text.mark(b',') {
                return None;
            }
        }
    }
    values.shrink_to_fit();
    text.mark(b';');
    text.space();
    (text.at == text.bytes.len()).then(|| Call { handle: handle.to_string(), values })
}

#[cfg(test)]
#[path = "callsql_test.rs"]
mod tests;
