//! Lines and line ends.

use core::ops::Range;

/// The bytes with every line end as CR LF: a LF without a CR before it gets one. A CR alone stays a
/// character of its line. Mail travels with CR LF, and a signature is made over that; a copy that
/// lost its CRs on the way through a disk is the same message.
#[must_use]
pub fn crlf(bytes: &[u8]) -> Vec<u8> {
    let bare = bytes.iter().filter(|b| **b == b'\n').count();
    let mut out = Vec::with_capacity(bytes.len() + bare);
    let mut before = 0u8;
    for &b in bytes {
        if b == b'\n' && before != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        before = b;
    }
    out
}

/// The lines of a text, without their line ends (LF or CR LF), each with where it is.
pub(crate) struct Lines<'a> {
    text: &'a [u8],
    at: usize,
}

/// One line: its bytes without the line end, and the range with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line<'a> {
    pub bytes: &'a [u8],
    pub range: Range<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a [u8]) -> Lines<'a> {
        Lines { text, at: 0 }
    }

    /// The lines from the byte `at` on.
    pub fn from(text: &'a [u8], at: usize) -> Lines<'a> {
        Lines { text, at }
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = Line<'a>;

    fn next(&mut self) -> Option<Line<'a>> {
        let rest = self.text.get(self.at..).filter(|rest| !rest.is_empty())?;
        let start = self.at;
        let (line, taken) = match rest.iter().position(|b| *b == b'\n') {
            Some(lf) => (rest.get(..lf).unwrap_or_default(), lf + 1),
            None => (rest, rest.len()),
        };
        self.at = start + taken;
        Some(Line { bytes: line.strip_suffix(b"\r").unwrap_or(line), range: start..self.at })
    }
}

/// The line without the spaces and tabs at its end.
pub(crate) fn trim_end(line: &[u8]) -> &[u8] {
    let kept = line.iter().rposition(|b| !matches!(b, b' ' | b'\t' | b'\r')).map_or(0, |last| last + 1);
    line.get(..kept).unwrap_or(line)
}

/// Whether the line has nothing but spaces and tabs.
pub(crate) fn is_blank(line: &[u8]) -> bool {
    trim_end(line).is_empty()
}

/// The first `max` characters of a text from outside, without control characters and without the
/// characters that turn the direction of writing (a name must not rearrange the line it is shown in).
#[must_use]
pub fn shown(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' | '\u{feff}')
        })
        .take(max)
        .collect()
}

#[cfg(test)]
#[path = "text_test.rs"]
mod text_test;
