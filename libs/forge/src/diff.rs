//! A unified diff (what a host sends as a file's `patch`) as rows with their line numbers, and
//! the row a review thread belongs under. Pure text work: no forge, no window.
//!
//! The parser is forgiving on purpose. A host's patch for a binary or a huge file is missing
//! (the caller has `None`), and a hunk header whose counts do not match its lines is read by its
//! start numbers only. Nothing here panics on any text.

use crate::model::Side;

/// The most rows one file's diff keeps; the rest is left out and [`Parsed::cut`] says so.
pub const MAX_ROWS: usize = 20_000;
/// The longest line kept, in characters.
pub const MAX_LINE_CHARS: usize = 2_000;

/// What a row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// `@@ -41,7 +41,10 @@ func ...`
    Hunk,
    Context,
    Add,
    Delete,
    /// `\ No newline at end of file`
    Note,
}

/// One row of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    /// The line number in the old file (not on an added row, a header or a note).
    pub old: Option<u32>,
    /// The line number in the new file (not on a deleted row, a header or a note).
    pub new: Option<u32>,
    /// The line without its `+`, `-` or space; a hunk header and a note keep their whole text.
    pub text: String,
}

/// The rows of one patch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    pub rows: Vec<Row>,
    /// More rows than [`MAX_ROWS`].
    pub cut: bool,
}

impl Parsed {
    /// How many rows were added and how many deleted.
    #[must_use]
    pub fn counts(&self) -> (u32, u32) {
        let count = |kind: RowKind| u32::try_from(self.rows.iter().filter(|r| r.kind == kind).count()).unwrap_or(u32::MAX);
        (count(RowKind::Add), count(RowKind::Delete))
    }

    /// The index of the row a thread on `line` of `side` sits under: the new side matches a
    /// context or added row, the old side a context or deleted row. `None` when the line is not
    /// in the diff (the thread is outdated, or the diff was cut).
    #[must_use]
    pub fn row_of(&self, side: Side, line: u32) -> Option<usize> {
        self.rows.iter().position(|r| match side {
            Side::New => r.new == Some(line) && r.kind != RowKind::Delete,
            Side::Old => r.old == Some(line) && r.kind != RowKind::Add,
        })
    }
}

/// `@@ -a[,b] +c[,d] @@` as the two start numbers.
fn hunk_starts(header: &str) -> Option<(u32, u32)> {
    let rest = header.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let new = rest.split(' ').next()?;
    let start = |range: &str| range.split(',').next()?.parse::<u32>().ok();
    Some((start(old)?, start(new)?))
}

fn cut_line(text: &str) -> String {
    if text.chars().count() <= MAX_LINE_CHARS {
        return text.to_string();
    }
    let mut short: String = text.chars().take(MAX_LINE_CHARS).collect();
    short.push('\u{2026}');
    short
}

/// The rows of `patch`. Text before the first hunk header is ignored.
#[must_use]
pub fn parse_patch(patch: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut counters: Option<(u32, u32)> = None;
    for line in patch.lines() {
        if out.rows.len() >= MAX_ROWS {
            out.cut = true;
            break;
        }
        if line.starts_with("@@") {
            if let Some(starts) = hunk_starts(line) {
                counters = Some(starts);
            } else if counters.is_none() {
                counters = Some((1, 1));
            }
            out.rows.push(Row { kind: RowKind::Hunk, old: None, new: None, text: cut_line(line) });
            continue;
        }
        let Some((old, new)) = counters.as_mut() else {
            continue;
        };
        let (kind, text) = match line.chars().next() {
            Some('+') => (RowKind::Add, &line[1..]),
            Some('-') => (RowKind::Delete, &line[1..]),
            Some('\\') => {
                out.rows.push(Row { kind: RowKind::Note, old: None, new: None, text: cut_line(line) });
                continue;
            }
            Some(' ') => (RowKind::Context, &line[1..]),
            // An empty line inside a hunk is an empty context line some tools strip the space from.
            None => (RowKind::Context, ""),
            Some(_) => (RowKind::Context, line),
        };
        let row = match kind {
            RowKind::Add => Row { kind, old: None, new: Some(*new), text: cut_line(text) },
            RowKind::Delete => Row { kind, old: Some(*old), new: None, text: cut_line(text) },
            _ => Row { kind, old: Some(*old), new: Some(*new), text: cut_line(text) },
        };
        if kind != RowKind::Add {
            *old = old.saturating_add(1);
        }
        if kind != RowKind::Delete {
            *new = new.saturating_add(1);
        }
        out.rows.push(row);
    }
    out
}

#[cfg(test)]
#[path = "diff_test.rs"]
mod diff_test;
