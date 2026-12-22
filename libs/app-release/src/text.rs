//! The texts that are signed: lines of `key value`, in a fixed order, in one spelling only. A text that says the same in another
//! spelling is no text, so what a client reads is what the signer read.
//!
//! - UTF-8, every line ends in a line feed (the last one too), no other control character, no empty line, no space at an end;
//! - the first line is the kind and its number (`azlin-app-list 1`). A higher number is a newer form ([`Why::Newer`]);
//! - a number is decimal without a leading zero, bytes are lower-case hex.

use crate::refusal::{refuse, Refusal, Why};

/// The largest text that is read. A list of 30 apps for four systems is about 40 KB.
pub const TEXT_MAX: usize = 512 * 1024;

/// A line longer than this is none of ours (the longest holds a public key as hex, 5,250 characters under suite 3).
const LINE_MAX: usize = 16 * 1024;

/// `text` as a number: decimal, no sign, no leading zero, at most 15 digits.
#[must_use]
pub fn number(text: &str) -> Option<u64> {
    let canonical = !text.is_empty()
        && text.len() <= 15
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    canonical.then(|| text.parse().ok()).flatten()
}

/// `bytes` as lower-case hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

/// The bytes of lower-case hex.
#[must_use]
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    text.as_bytes()
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

/// The 48 bytes of a SHA-384 written as 96 digits.
#[must_use]
pub fn sha384_from_hex(text: &str) -> Option<[u8; 48]> {
    from_hex(text)?.try_into().ok()
}

/// A word: 1 to `max` of `[A-Za-z0-9._+-]`, starting with a letter or a digit. Such a word is safe in a file name and in an address.
#[must_use]
pub fn is_word(text: &str, max: usize) -> bool {
    (1..=max).contains(&text.len())
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

/// The lines of a text, read one after the other.
pub struct Lines<'a> {
    kind: &'a str,
    lines: std::iter::Peekable<std::str::Lines<'a>>,
}

impl<'a> Lines<'a> {
    /// Opens `text` as a text of the kind `kind` in form 1.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`] for another kind or a spelling that is not ours, [`Why::Newer`] for a higher form.
    pub fn open(text: &'a str, kind: &'a str) -> Result<Lines<'a>, Refusal> {
        if text.len() > TEXT_MAX {
            return refuse(
                Why::Unreadable,
                format!("the {kind} has {} bytes, over {TEXT_MAX}", text.len()),
            );
        }
        if !text.ends_with('\n') || text.chars().any(|c| c != '\n' && c.is_control()) {
            return refuse(Why::Unreadable, format!("the {kind} is not lines of text"));
        }
        for line in text[..text.len() - 1].split('\n') {
            if line.is_empty() || line.len() > LINE_MAX || line.trim() != line {
                return refuse(
                    Why::Unreadable,
                    format!(
                        "the {kind} has a line that is empty, too long or has a space at an end"
                    ),
                );
            }
        }
        let mut lines = text.lines().peekable();
        let first = lines.next().unwrap_or_default();
        match first.split_once(' ') {
            Some((name, "1")) if name == kind => Ok(Lines { kind, lines }),
            Some((name, form)) if name == kind && number(form).is_some_and(|n| n > 1) => {
                refuse(Why::Newer, format!("the {kind} is written in form {form}"))
            }
            _ => refuse(
                Why::Unreadable,
                format!("the text does not start with {kind} 1"),
            ),
        }
    }

    /// The value of the next line, which has to be the one of `key`.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`]: another line, or none.
    pub fn take(&mut self, key: &str) -> Result<&'a str, Refusal> {
        match self.take_if(key) {
            Some(value) => Ok(value),
            None => refuse(
                Why::Unreadable,
                format!("the {} has no line {key:?} where it belongs", self.kind),
            ),
        }
    }

    /// The value of the next line when it is one of `key`.
    pub fn take_if(&mut self, key: &str) -> Option<&'a str> {
        let value = self.lines.peek()?.strip_prefix(key)?.strip_prefix(' ')?;
        self.lines.next();
        Some(value)
    }

    /// The next line as a number.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`].
    pub fn take_number(&mut self, key: &str) -> Result<u64, Refusal> {
        let value = self.take(key)?;
        number(value).ok_or_else(|| {
            Refusal::new(
                Why::Unreadable,
                format!("the {key} of the {} is no number", self.kind),
            )
        })
    }

    /// Nothing may follow.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`]: a line nobody asked for.
    pub fn end(mut self) -> Result<(), Refusal> {
        match self.lines.next() {
            None => Ok(()),
            Some(line) => {
                let start: String = line.chars().take(40).collect();
                refuse(
                    Why::Unreadable,
                    format!(
                        "the {} has a line that does not belong there: {start:?}",
                        self.kind
                    ),
                )
            }
        }
    }
}

#[cfg(test)]
#[path = "text_test.rs"]
mod tests;
