//! Reading the small texts of this crate: lines of the form `word value`, in one fixed order, each with one spelling.

/// The lines of a text whose first line is `head`. Every text here ends with a line break and has at most `max` bytes.
pub(crate) struct Lines<'a> {
    rest: &'a str,
}

/// The text is not one that this crate wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NotOurs;

impl<'a> Lines<'a> {
    pub(crate) fn of(bytes: &'a [u8], head: &str, max: usize) -> Result<Lines<'a>, NotOurs> {
        if bytes.len() > max {
            return Err(NotOurs);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| NotOurs)?;
        let mut lines = Lines { rest: text };
        if lines.line()? == head {
            Ok(lines)
        } else {
            Err(NotOurs)
        }
    }

    fn line(&mut self) -> Result<&'a str, NotOurs> {
        let (line, rest) = self.rest.split_once('\n').ok_or(NotOurs)?;
        self.rest = rest;
        Ok(line)
    }

    /// The value of the next line, which has to begin with `word`.
    pub(crate) fn value(&mut self, word: &str) -> Result<&'a str, NotOurs> {
        self.line()?
            .strip_prefix(word)
            .and_then(|rest| rest.strip_prefix(' '))
            .ok_or(NotOurs)
    }

    /// A number in the next line, written without a sign and without zeros before it.
    pub(crate) fn number(&mut self, word: &str) -> Result<u64, NotOurs> {
        let text = self.value(word)?;
        let number: u64 = text.parse().map_err(|_| NotOurs)?;
        if number.to_string() == text {
            Ok(number)
        } else {
            Err(NotOurs)
        }
    }

    /// Nothing may stand behind the last line.
    pub(crate) fn end(self) -> Result<(), NotOurs> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(NotOurs)
        }
    }
}

pub(crate) fn hex<'a>(bytes: impl IntoIterator<Item = &'a u8>) -> String {
    let digit = |nibble: u8| char::from_digit(u32::from(nibble), 16).unwrap_or('0');
    bytes
        .into_iter()
        .flat_map(|byte| [digit(byte >> 4), digit(byte & 15)])
        .collect()
}

/// The bytes of hexadecimal digits in lower case; `None` for any other text.
pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut pairs = text.as_bytes().chunks_exact(2);
    let bytes = pairs
        .by_ref()
        .map(|pair| match pair {
            [high, low] => Some((digit(*high)? << 4) | digit(*low)?),
            _ => None,
        })
        .collect::<Option<Vec<u8>>>();
    if pairs.remainder().is_empty() {
        bytes
    } else {
        None
    }
}
