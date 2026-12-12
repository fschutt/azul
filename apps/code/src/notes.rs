//! Marker words in comments (`TODO`, `FIXME`, `NOTE`) in colours of their own: a comment's run is cut at the word, and the
//! word gets the colour of a mistake (a thing still to do) or of a heading (a thing to know).

use crate::highlight::{CodeSpan, TokenKind};

/// The words that stand out in a comment and the colour of each.
static MARKERS: [(&str, TokenKind); 7] = [
    ("TODO", TokenKind::Invalid),
    ("FIXME", TokenKind::Invalid),
    ("XXX", TokenKind::Invalid),
    ("HACK", TokenKind::Invalid),
    ("BUG", TokenKind::Invalid),
    ("NOTE", TokenKind::Heading),
    ("SAFETY", TokenKind::Heading),
];

/// A marker found in a line: where it is, how long, its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Found {
    at: usize,
    len: usize,
    kind: TokenKind,
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The markers inside `text[start..end]`, in order. A marker is a whole word: `DEBUG` has no `BUG` in it.
fn find_markers(text: &str, start: usize, end: usize) -> Vec<Found> {
    let Some(body) = text.get(start..end) else {
        return Vec::new();
    };
    let bytes = text.as_bytes();
    let mut found: Vec<Found> = Vec::new();
    for (word, kind) in &MARKERS {
        for (i, _) in body.match_indices(word) {
            let at = start + i;
            let after = at + word.len();
            let clear_before = at == 0 || !is_word_byte(bytes[at - 1]);
            let clear_after = after >= bytes.len() || !is_word_byte(bytes[after]);
            if clear_before && clear_after {
                found.push(Found { at, len: word.len(), kind: *kind });
            }
        }
    }
    found.sort_by_key(|f| f.at);
    found
}

/// `spans` of the line `text` with the markers in its comments cut out as spans of their own.
#[must_use]
pub fn mark(text: &str, spans: Vec<CodeSpan>) -> Vec<CodeSpan> {
    if !spans.iter().any(|s| s.kind == TokenKind::Comment) {
        return spans;
    }
    let mut out: Vec<CodeSpan> = Vec::with_capacity(spans.len() + 2);
    for span in spans {
        if span.kind != TokenKind::Comment {
            out.push(span);
            continue;
        }
        let (start, end) = (span.start as usize, span.end as usize);
        let mut at = start;
        for f in find_markers(text, start, end) {
            if f.at > at {
                out.push(CodeSpan { start: to_u32(at), end: to_u32(f.at), kind: TokenKind::Comment });
            }
            out.push(CodeSpan { start: to_u32(f.at), end: to_u32(f.at + f.len), kind: f.kind });
            at = f.at + f.len;
        }
        if at < end {
            out.push(CodeSpan { start: to_u32(at), end: span.end, kind: TokenKind::Comment });
        }
    }
    out
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
#[path = "notes_test.rs"]
mod tests;
