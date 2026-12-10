//! Where a review thread is after the code changed: the anchor of the day the comment was made
//! (a file, lines of that commit, and the text of the lines) carried to a newer commit through
//! the diff between the two. Pure line arithmetic over [`crate::diff::Parsed`]; no forge, no
//! file reads.
//!
//! The rules:
//!
//! - A line outside every hunk moves by the lines the hunks above it added or took away.
//! - A line inside a hunk moves with its context row, and is gone when its row is a deleted one.
//! - A thread on the OLD side of a diff (the base file) does not move when the head moves.
//! - A thread whose lines are gone is looked for by the text it carried: found once in the
//!   changed text, it follows the text; found twice or not at all, it is outdated. Never a guess.

use crate::diff::{Parsed, Row, RowKind};
use crate::model::{Anchor, Side, Thread};

/// The most lines of one anchor that are carried one by one; a longer range is carried by its
/// two ends.
pub const MAX_RANGE: u32 = 500;

/// Where an anchor is after the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remap {
    /// The lines are where they were.
    Same,
    /// The lines moved to `start..=end` of the new file.
    Moved { start: u32, end: u32 },
    /// The lines are gone but their text is in the changed text, once: it is at `start..=end`.
    Found { start: u32, end: u32 },
    /// The lines are gone and the text is not found, or is found more than once.
    Outdated,
}

impl Remap {
    /// The lines now, when there are any.
    #[must_use]
    pub fn lines(self, was: (u32, u32)) -> Option<(u32, u32)> {
        match self {
            Remap::Same => Some(was),
            Remap::Moved { start, end } | Remap::Found { start, end } => Some((start, end)),
            Remap::Outdated => None,
        }
    }
}

/// One hunk: its rows and where its old lines are.
struct Hunk<'a> {
    rows: &'a [Row],
    /// The first old line the hunk covers (for an insertion: the line after the insertion point).
    first: u32,
    /// One past the last old line the hunk covers.
    end: u32,
    /// Lines added minus lines deleted.
    delta: i64,
}

/// `@@ -a[,b] +c[,d] @@` as `a`.
fn old_start(header: &str) -> Option<u32> {
    let rest = header.strip_prefix("@@ -")?;
    rest.split([',', ' ']).next()?.parse().ok()
}

fn hunks(diff: &Parsed) -> Vec<Hunk<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < diff.rows.len() {
        if diff.rows[at].kind != RowKind::Hunk {
            at += 1;
            continue;
        }
        let mut stop = at + 1;
        while stop < diff.rows.len() && diff.rows[stop].kind != RowKind::Hunk {
            stop += 1;
        }
        let rows = &diff.rows[at + 1..stop];
        let olds = rows.iter().filter_map(|r| r.old);
        let (low, high) = (olds.clone().min(), olds.max());
        let (first, end) = match (low, high) {
            (Some(low), Some(high)) => (low, high.saturating_add(1)),
            _ => {
                // An insertion: the header's start is the line before it.
                let after = old_start(&diff.rows[at].text).unwrap_or(0).saturating_add(1);
                (after, after)
            }
        };
        let count = |kind: RowKind| i64::try_from(rows.iter().filter(|r| r.kind == kind).count()).unwrap_or(i64::MAX);
        out.push(Hunk { rows, first, end, delta: count(RowKind::Add) - count(RowKind::Delete) });
        at = stop;
    }
    out
}

/// Where old line `line` is in the new file; `None` when the line was deleted.
fn carry(hunks: &[Hunk<'_>], line: u32) -> Option<u32> {
    let mut delta: i64 = 0;
    for hunk in hunks {
        if line < hunk.first {
            break;
        }
        if line < hunk.end {
            let row = hunk.rows.iter().find(|r| r.old == Some(line))?;
            return if row.kind == RowKind::Context { row.new } else { None };
        }
        delta = delta.saturating_add(hunk.delta);
    }
    u32::try_from(i64::from(line).saturating_add(delta)).ok().filter(|n| *n >= 1)
}

/// The lines of `context` found once, in order, in the new-side text of the diff.
fn find_text(diff: &Parsed, context: &[String]) -> Option<(u32, u32)> {
    let wanted: Vec<&str> = context.iter().map(String::as_str).collect();
    if wanted.is_empty() || wanted.iter().all(|l| l.trim().is_empty()) {
        return None;
    }
    let new_side: Vec<(&Row, u32)> = diff
        .rows
        .iter()
        .filter(|r| matches!(r.kind, RowKind::Context | RowKind::Add))
        .filter_map(|r| r.new.map(|n| (r, n)))
        .collect();
    let mut found: Option<(u32, u32)> = None;
    for window in new_side.windows(wanted.len()) {
        let contiguous = window.windows(2).all(|pair| pair[1].1 == pair[0].1.saturating_add(1));
        if contiguous && window.iter().zip(&wanted).all(|((row, _), text)| row.text == *text) {
            if found.is_some() {
                return None;
            }
            found = Some((window[0].1, window[wanted.len() - 1].1));
        }
    }
    found
}

/// Carries `anchor` through `diff`, the diff of the anchor's file from the anchor's commit to the
/// newer one.
#[must_use]
pub fn remap(anchor: &Anchor, diff: &Parsed) -> Remap {
    if anchor.side == Side::Old {
        return Remap::Same;
    }
    let Some(start) = anchor.start_line.or(anchor.end_line) else {
        // A comment on the file as a whole.
        return Remap::Same;
    };
    let end = anchor.end_line.unwrap_or(start).max(start);
    let hunks = hunks(diff);
    let carried = if end - start < MAX_RANGE {
        (start..=end).map(|line| carry(&hunks, line)).collect::<Option<Vec<u32>>>()
    } else {
        carry(&hunks, start).zip(carry(&hunks, end)).map(|(a, b)| vec![a, b])
    };
    if let Some(lines) = carried {
        // A range with lines added inside is carried by its two ends: the extra lines are inside it.
        let (new_start, new_end) = (lines[0], lines[lines.len() - 1]);
        if new_end >= new_start {
            return if (new_start, new_end) == (start, end) {
                Remap::Same
            } else {
                Remap::Moved { start: new_start, end: new_end }
            };
        }
    }
    match find_text(diff, &anchor.context) {
        Some((start, end)) => Remap::Found { start, end },
        None => Remap::Outdated,
    }
}

/// Puts a thread where `diff` says it is now: `anchor` becomes the carried place of `origin`, and
/// `outdated` is set. A thread without an origin keeps what it has.
pub fn apply(thread: &mut Thread, diff: &Parsed) {
    let Some(origin) = &thread.origin else {
        return;
    };
    let was = (
        origin.start_line.or(origin.end_line).unwrap_or(0),
        origin.end_line.or(origin.start_line).unwrap_or(0),
    );
    match remap(origin, diff) {
        Remap::Outdated => {
            thread.outdated = Some(true);
        }
        moved => {
            let mut anchor = origin.clone();
            if let Some((start, end)) = moved.lines(was) {
                anchor.start_line = origin.start_line.map(|_| start);
                anchor.end_line = Some(end);
            }
            thread.anchor = Some(anchor);
            thread.outdated = Some(false);
        }
    }
}

#[cfg(test)]
#[path = "remap_test.rs"]
mod remap_test;
