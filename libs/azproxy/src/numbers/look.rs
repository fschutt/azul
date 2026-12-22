//! Looks at the head of an answer that an app writes: when it began, and what kind of answer it is. The bytes go on unchanged.

use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

/// The most bytes of a head that are looked at.
const MOST_HEAD: usize = 8 * 1024;

/// A writer that remembers the start of what goes through it.
pub struct Look<W> {
    inner: W,
    head: Vec<u8>,
    started: Instant,
    first: Option<Duration>,
    closed: bool,
}

/// The value of `Content-Type` in the head of an answer.
#[must_use]
pub fn kind_of(answer: &[u8]) -> Option<&str> {
    let text = |line: &'_ [u8]| -> Option<(usize, usize)> {
        let at = line.iter().position(|byte| *byte == b':')?;
        line[..at].eq_ignore_ascii_case(b"content-type").then_some((at + 1, line.len()))
    };
    let mut rest = &answer[..answer.len().min(MOST_HEAD)];
    while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
        let line = rest[..end].strip_suffix(b"\r").unwrap_or(&rest[..end]);
        if line.is_empty() {
            return None;
        }
        if let Some((from, to)) = text(line) {
            return std::str::from_utf8(&line[from..to]).ok().map(str::trim);
        }
        rest = &rest[end + 1..];
    }
    None
}

impl<W: Write> Look<W> {
    /// `started` is when the request came.
    pub fn new(inner: W, started: Instant) -> Look<W> {
        Look { inner, head: Vec::new(), started, first: None, closed: false }
    }

    /// The time from the request to the first byte of its answer; to now when there was none.
    #[must_use]
    pub fn made_in(&self) -> Duration {
        self.first.unwrap_or_else(|| self.started.elapsed())
    }

    #[must_use]
    pub fn kind(&self) -> Option<&str> {
        kind_of(&self.head)
    }
}

impl<W: Write> Write for Look<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // `100 Continue` is not the answer yet.
        let looks = !self.closed && !(self.head.is_empty() && bytes.starts_with(b"HTTP/1.1 100 "));
        if looks {
            self.first.get_or_insert_with(|| self.started.elapsed());
        }
        let count = self.inner.write(bytes)?;
        if looks {
            let taken = &bytes[..count.min(bytes.len())];
            self.head.extend_from_slice(&taken[..taken.len().min(MOST_HEAD - self.head.len())]);
            self.closed = self.head.len() >= MOST_HEAD || self.head.windows(4).any(|four| four == b"\r\n\r\n");
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
#[path = "look_test.rs"]
mod tests;
