//! The small text files of azproxy (the config, the place, a proxy record): a header line with the
//! format and its version, then one `name value` pair a line, in a fixed order. They are read strictly:
//! a header of another version, a line out of order, an unknown line, or a line over the cap is
//! refused with a sentence, never skipped. The same shape as the key files of `azlin-sdt`.

use azdrive_cli::tools::exit::Failure;

/// The most bytes of one of these files.
pub const MAX_BYTES: usize = 16 * 1024;

/// A reader of one such file.
pub struct Lines<'a> {
    what: &'static str,
    rest: std::str::Lines<'a>,
    number: usize,
    peeked: Option<&'a str>,
}

impl<'a> Lines<'a> {
    /// Starts reading `text`, which must begin with `header`.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is too long, has no header, or has one of another version.
    pub fn new(what: &'static str, text: &'a str, header: &str) -> Result<Lines<'a>, Failure> {
        if text.len() > MAX_BYTES {
            return Err(Failure::config("file-too-big", format!("{what} is over {MAX_BYTES} bytes")));
        }
        let mut rest = text.lines();
        let first = rest.next().unwrap_or("");
        if first != header {
            let family = header.rsplit_once(' ').map_or(header, |(name, _)| name);
            let code = if first.starts_with(family) { "file-version" } else { "file-kind" };
            let why = if code == "file-version" { "is of another version than this program reads" } else { "is not a file of this kind" };
            return Err(Failure::config(code, format!("{what} {why} (line 1 should be {header:?})")));
        }
        Ok(Lines { what, rest, number: 1, peeked: None })
    }

    fn next_line(&mut self) -> Option<&'a str> {
        self.peeked.take().or_else(|| self.rest.next())
    }

    fn split(&mut self, line: &'a str, name: &str) -> Result<&'a str, Failure> {
        let (word, value) = line.split_once(' ').ok_or_else(|| Failure::config("file-line", format!("{} line {}: expected {name:?} and a value", self.what, self.number)))?;
        if word != name {
            return Err(Failure::config("file-line", format!("{} line {}: expected {name:?}, found {word:?}", self.what, self.number)));
        }
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err(Failure::config("file-line", format!("{} line {}: the value of {name} is empty or has a control character", self.what, self.number)));
        }
        Ok(value)
    }

    /// The value of the next line, which must be `name value`.
    ///
    /// # Errors
    ///
    /// A config failure (78) when the line is another one or is missing.
    pub fn line(&mut self, name: &str) -> Result<&'a str, Failure> {
        self.number += 1;
        let line = self.next_line().ok_or_else(|| Failure::config("file-line", format!("{} ends before its line {name:?}", self.what)))?;
        self.split(line, name)
    }

    /// The value of the next line when it is `name value`, else `None` and the line stays.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a line `name` with no usable value.
    pub fn optional(&mut self, name: &str) -> Result<Option<&'a str>, Failure> {
        let Some(line) = self.next_line() else { return Ok(None) };
        if line.split_once(' ').map(|(word, _)| word) == Some(name) {
            self.number += 1;
            return self.split(line, name).map(Some);
        }
        self.peeked = Some(line);
        Ok(None)
    }

    /// The end of the file: no line is left.
    ///
    /// # Errors
    ///
    /// A config failure (78) when a line is left over.
    pub fn end(&mut self) -> Result<(), Failure> {
        match self.next_line() {
            None => Ok(()),
            Some(_) => Err(Failure::config("file-line", format!("{} line {} is one this program does not know", self.what, self.number + 1))),
        }
    }
}

#[cfg(test)]
#[path = "strict_test.rs"]
mod tests;
