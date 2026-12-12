//! The marks in the gutter: which lines of a file hold an error, a warning or a note that a tool (cargo, go) found.
//! They come from the problems list, are kept with the file's text, and move with the lines when text is
//! inserted or deleted above them (a mark that stayed on its line number would point at the wrong line after the
//! first Enter). Plain Rust; the window draws them.

use crate::diagnostics::{Problem, Severity};

/// The most marked lines a file keeps (the first ones in the file).
pub const MAX_MARKS: usize = 2000;

/// How bad a severity is (a line with two problems shows the worse).
const fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Error => 3,
        Severity::Warning => 2,
        Severity::Info => 1,
    }
}

/// The marked lines of one file: sorted by line, one entry per line (the worst problem of the line).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineMarks {
    items: Vec<(u32, Severity)>,
}

/// The marks of the problems that are about one file: `is_this_file(problem.file)` says whether a problem is.
/// A problem without a line has no mark.
#[must_use]
pub fn marks_of<'a>(problems: impl IntoIterator<Item = &'a Problem>, is_this_file: impl Fn(&str) -> bool) -> Vec<(u32, Severity)> {
    let mut found: Vec<(u32, Severity)> = problems
        .into_iter()
        .filter_map(|p| {
            let line = u32::try_from(p.line?).ok()?;
            let file = p.file.as_deref()?;
            is_this_file(file).then_some((line, p.severity))
        })
        .collect();
    // By line; the worst of a line first, so the dedup keeps it.
    found.sort_by(|a, b| a.0.cmp(&b.0).then(rank(b.1).cmp(&rank(a.1))));
    found.dedup_by_key(|(line, _)| *line);
    found.truncate(MAX_MARKS);
    found
}

impl LineMarks {
    /// The marks replaced by `marks` (any order; the worst of a line wins; [`MAX_MARKS`] at most).
    pub fn set(&mut self, mut marks: Vec<(u32, Severity)>) {
        marks.sort_by(|a, b| a.0.cmp(&b.0).then(rank(b.1).cmp(&rank(a.1))));
        marks.dedup_by_key(|(line, _)| *line);
        marks.truncate(MAX_MARKS);
        self.items = marks;
    }

    /// The mark of `line` (counted from 0).
    #[must_use]
    pub fn at(&self, line: u32) -> Option<Severity> {
        self.items.binary_search_by_key(&line, |(l, _)| *l).ok().map(|i| self.items[i].1)
    }

    /// How many lines are marked.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether no line is marked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The marked lines with their severity, by line.
    #[must_use]
    pub fn items(&self) -> &[(u32, Severity)] {
        &self.items
    }

    /// The text changed: line `first` and the `removed` lines after it became `first` and `added` lines after it
    /// (as the highlighter is told). A line that is still there keeps its mark (the error is probably still there
    /// until the next run), a line that was cut loses it, the lines below move by what was added or removed.
    pub fn edited(&mut self, first: usize, removed: usize, added: usize) {
        let first = u32::try_from(first).unwrap_or(u32::MAX);
        let removed = u32::try_from(removed).unwrap_or(u32::MAX);
        let added = u32::try_from(added).unwrap_or(u32::MAX);
        let kept_to = first.saturating_add(removed.min(added));
        let old_end = first.saturating_add(removed);
        self.items.retain_mut(|(line, _)| {
            if *line <= kept_to {
                true
            } else if *line <= old_end {
                false
            } else {
                *line = (*line - removed).saturating_add(added);
                true
            }
        });
    }

    /// Every mark dropped (a run was cleared, the file was replaced).
    pub fn clear(&mut self) {
        self.items.clear();
    }
}

#[cfg(test)]
#[path = "marks_test.rs"]
mod tests;
