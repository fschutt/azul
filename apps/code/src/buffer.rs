//! The text of an open file: a PIECE TABLE.
//!
//! The file as it was read is kept once (`original`, never copied or
//! moved); everything typed or pasted is appended to `added`. The text is
//! the list of pieces - runs of either buffer - in order. Both buffers know
//! where their line breaks are, and every piece knows how many it holds,
//! so the start of line N is found by a binary search over the pieces and
//! one over the buffer's breaks: a million-line file costs its bytes plus
//! a `usize` per line, and an edit costs O(pieces), not O(text).
//!
//! Edits are CodeView's: "replace `start..end` with `text`" in (line, byte)
//! positions, several at once (one per cursor, last in the text first).
//! One call is ONE undo step; consecutive typing (single characters, each
//! after the last) merges into one step. Line endings are read as they
//! are (LF or CRLF, what most breaks are decides), kept as LF inside,
//! written back as found; a UTF-8 byte-order mark is kept too.
//!
//! WHAT IS SAVED is told by a revision, not by how many undo steps there
//! are: every step - and every key merged into one - gives the text a new
//! revision, an undo gives the old one back. A key typed while a save is
//! on its way to the disk is a text the disk does not have, whether it made
//! a step of its own or joined the last one.

/// How the file breaks its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

/// A place in the text: a line and a byte offset into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pos {
    pub line: usize,
    pub column: usize,
}

impl Pos {
    #[must_use]
    pub const fn new(line: usize, column: usize) -> Pos {
        Pos { line, column }
    }
}

/// One replacement: `start..end` (positions before the edit) becomes `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub start: Pos,
    pub end: Pos,
    pub text: String,
}

impl Edit {
    #[must_use]
    pub fn new(start: Pos, end: Pos, text: &str) -> Edit {
        Edit {
            start,
            end,
            text: text.to_string(),
        }
    }
}

/// What an edit did to the lines (what a highlighter invalidates): line
/// `first` and the `removed` lines after it became `first` and `added`
/// lines after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineChange {
    pub first: usize,
    pub removed: usize,
    pub added: usize,
}

/// What an undo or a redo did: where the caret goes, and the lines it
/// changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub caret: Pos,
    pub changes: Vec<LineChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Original,
    Added,
}

/// A run of one buffer: `len` bytes from `start`, holding `breaks` line
/// breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Piece {
    source: Source,
    start: usize,
    len: usize,
    breaks: usize,
}

/// One replacement as the history keeps it: at byte `offset`, `removed`
/// was replaced by `inserted`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    offset: usize,
    removed: String,
    inserted: String,
}

/// One undo step: its replacements, and the revision of the text after them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    steps: Vec<Step>,
    revision: u64,
}

/// The text. See the module documentation.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    original: String,
    added: String,
    /// Byte offsets of the `\n`s of `original` / `added`.
    original_breaks: Vec<usize>,
    added_breaks: Vec<usize>,
    pieces: Vec<Piece>,
    /// Bytes and breaks before piece `i` (rebuilt after every edit).
    bytes_before: Vec<usize>,
    breaks_before: Vec<usize>,
    len: usize,
    breaks: usize,
    ending: LineEnding,
    bom: bool,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// The last undo step may take more typing.
    typing: bool,
    /// The revision given out last (0: the text as it was read).
    last_revision: u64,
    /// The revision that is on the disk.
    saved: u64,
}

impl TextBuffer {
    /// A buffer holding `text` as a file has it.
    #[must_use]
    pub fn from_text(text: &str) -> TextBuffer {
        let (bom, text) = match text.strip_prefix('\u{feff}') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let ending = ending_of(text);
        let original = normalized(text);
        let original_breaks = break_offsets(&original, 0);
        let pieces = if original.is_empty() {
            Vec::new()
        } else {
            vec![Piece {
                source: Source::Original,
                start: 0,
                len: original.len(),
                breaks: original_breaks.len(),
            }]
        };
        let mut b = TextBuffer {
            original,
            added: String::new(),
            original_breaks,
            added_breaks: Vec::new(),
            pieces,
            bytes_before: Vec::new(),
            breaks_before: Vec::new(),
            len: 0,
            breaks: 0,
            ending,
            bom,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            last_revision: 0,
            saved: 0,
        };
        b.reindex();
        b
    }

    /// How many lines there are (an empty text has one).
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.breaks + 1
    }

    /// The text's length in bytes (LF breaks).
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// How the file broke its lines.
    #[must_use]
    pub fn line_ending(&self) -> LineEnding {
        self.ending
    }

    /// The line endings the text is written with from now on (the file on the disk has these).
    pub fn set_line_ending(&mut self, ending: LineEnding) {
        self.ending = ending;
    }

    /// How many pieces the text is made of.
    #[must_use]
    pub fn piece_count(&self) -> usize {
        self.pieces.len()
    }

    /// Line `line`'s text without its break ("" past the end).
    #[must_use]
    pub fn line(&self, line: usize) -> String {
        if line > self.breaks {
            return String::new();
        }
        let (start, end) = self.line_range(line);
        self.slice(start, end)
    }

    /// The bytes of line `line` (without its break); `line` must exist.
    fn line_range(&self, line: usize) -> (usize, usize) {
        let start = self.line_start(line);
        let end = if line < self.breaks {
            self.line_start(line + 1) - 1
        } else {
            self.len
        };
        (start, end)
    }

    /// The byte line `line` starts at (the text's end past the last line).
    fn line_start(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        if line > self.breaks {
            return self.len;
        }
        // The line-th break (1-based) ends the line before.
        let p = self.breaks_before.partition_point(|&x| x < line) - 1;
        let piece = self.pieces[p];
        let j = line - self.breaks_before[p];
        let breaks = self.source_breaks(piece.source);
        let first = breaks.partition_point(|&x| x < piece.start);
        let at = breaks[first + j - 1];
        self.bytes_before[p] + (at - piece.start) + 1
    }

    fn source(&self, source: Source) -> &str {
        match source {
            Source::Original => &self.original,
            Source::Added => &self.added,
        }
    }

    fn source_breaks(&self, source: Source) -> &[usize] {
        match source {
            Source::Original => &self.original_breaks,
            Source::Added => &self.added_breaks,
        }
    }

    /// The breaks of `source` in its bytes `start..end`.
    fn breaks_in(&self, source: Source, start: usize, end: usize) -> usize {
        let breaks = self.source_breaks(source);
        breaks.partition_point(|&x| x < end) - breaks.partition_point(|&x| x < start)
    }

    /// The piece holding byte `offset` (the last piece for the end).
    fn piece_at(&self, offset: usize) -> usize {
        self.bytes_before.partition_point(|&x| x <= offset).saturating_sub(1)
    }

    /// The prefix sums after the pieces changed.
    fn reindex(&mut self) {
        self.bytes_before.clear();
        self.breaks_before.clear();
        let (mut bytes, mut breaks) = (0, 0);
        for p in &self.pieces {
            self.bytes_before.push(bytes);
            self.breaks_before.push(breaks);
            bytes += p.len;
            breaks += p.breaks;
        }
        self.len = bytes;
        self.breaks = breaks;
    }

    /// `text` (LF breaks) inserted at byte `offset`.
    fn insert_raw(&mut self, offset: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        let start = self.added.len();
        let new_breaks = break_offsets(text, start);
        let count = new_breaks.len();
        self.added_breaks.extend(new_breaks);
        self.added.push_str(text);
        // Typing on: the piece that ends here and ends the add buffer grows.
        if offset > 0 && !self.pieces.is_empty() {
            let i = self.piece_at(offset - 1);
            let p = self.pieces[i];
            if self.bytes_before[i] + p.len == offset && p.source == Source::Added && p.start + p.len == start {
                self.pieces[i].len += text.len();
                self.pieces[i].breaks += count;
                self.reindex();
                return;
            }
        }
        let new = Piece {
            source: Source::Added,
            start,
            len: text.len(),
            breaks: count,
        };
        if offset >= self.len {
            self.pieces.push(new);
        } else {
            let i = self.piece_at(offset);
            let p = self.pieces[i];
            let within = offset - self.bytes_before[i];
            if within == 0 {
                self.pieces.insert(i, new);
            } else {
                let left_breaks = self.breaks_in(p.source, p.start, p.start + within);
                let left = Piece {
                    len: within,
                    breaks: left_breaks,
                    ..p
                };
                let right = Piece {
                    start: p.start + within,
                    len: p.len - within,
                    breaks: p.breaks - left_breaks,
                    ..p
                };
                self.pieces[i] = left;
                self.pieces.insert(i + 1, new);
                self.pieces.insert(i + 2, right);
            }
        }
        self.reindex();
    }

    /// Bytes `from..to` removed.
    fn delete_raw(&mut self, from: usize, to: usize) {
        if from >= to {
            return;
        }
        let mut kept = Vec::with_capacity(self.pieces.len() + 1);
        for (i, p) in self.pieces.iter().enumerate() {
            let ps = self.bytes_before[i];
            let pe = ps + p.len;
            if pe <= from || ps >= to {
                kept.push(*p);
                continue;
            }
            if ps < from {
                let keep = from - ps;
                kept.push(Piece {
                    len: keep,
                    breaks: self.breaks_in(p.source, p.start, p.start + keep),
                    ..*p
                });
            }
            if pe > to {
                let cut = to - ps;
                kept.push(Piece {
                    start: p.start + cut,
                    len: p.len - cut,
                    breaks: self.breaks_in(p.source, p.start + cut, p.start + p.len),
                    ..*p
                });
            }
        }
        self.pieces = kept;
        self.reindex();
    }

    /// Bytes `from..to` replaced by `text`; what it did to the lines.
    fn replace_raw(&mut self, from: usize, to: usize, text: &str) -> LineChange {
        let start = self.pos_of(from);
        let end = self.pos_of(to);
        self.delete_raw(from, to);
        self.insert_raw(from, text);
        LineChange {
            first: start.line,
            removed: end.line - start.line,
            added: newlines(text),
        }
    }

    /// One more undo step (merged into the last when both are typing).
    fn record(&mut self, mut steps: Vec<Step>) {
        let typing = steps.len() == 1
            && steps[0].removed.is_empty()
            && steps[0].inserted.chars().count() == 1
            && !steps[0].inserted.contains('\n');
        self.last_revision += 1;
        let revision = self.last_revision;
        if typing && self.typing && self.redo.is_empty() && self.is_dirty() {
            if let Some(group) = self.undo.last_mut() {
                let follows = group
                    .steps
                    .last()
                    .is_some_and(|prev| prev.offset + prev.inserted.len() == steps[0].offset);
                if follows {
                    group.steps.append(&mut steps);
                    group.revision = revision;
                    return;
                }
            }
        }
        self.redo.clear();
        self.undo.push(Group { steps, revision });
        self.typing = typing;
    }

    /// The whole text, LF breaks.
    #[must_use]
    pub fn text(&self) -> String {
        self.slice(0, self.len)
    }

    /// The whole text as the file has it: its line endings, its BOM.
    #[must_use]
    pub fn to_file_text(&self) -> String {
        let text = self.text();
        let text = match self.ending {
            LineEnding::Lf => text,
            LineEnding::CrLf => text.replace('\n', "\r\n"),
        };
        if self.bom {
            format!("\u{feff}{text}")
        } else {
            text
        }
    }

    /// Bytes `from..to` of the text.
    #[must_use]
    pub fn slice(&self, from: usize, to: usize) -> String {
        let to = to.min(self.len);
        if from >= to {
            return String::new();
        }
        let mut out = String::with_capacity(to - from);
        let mut i = self.piece_at(from);
        while i < self.pieces.len() && self.bytes_before[i] < to {
            let p = self.pieces[i];
            let ps = self.bytes_before[i];
            let a = from.max(ps) - ps;
            let b = to.min(ps + p.len) - ps;
            out.push_str(&self.source(p.source)[p.start + a..p.start + b]);
            i += 1;
        }
        out
    }

    /// The byte offset of `at` (clamped into the text, never inside a character: a column of another
    /// text - an old search result, a typed `line:column` - may name the middle of one).
    #[must_use]
    pub fn offset_of(&self, at: Pos) -> usize {
        let (start, end) = self.line_range(at.line.min(self.breaks));
        let mut offset = start + at.column.min(end - start);
        while offset > start && !self.is_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    /// Whether a character starts at byte `offset` (or the text ends there).
    fn is_boundary(&self, offset: usize) -> bool {
        if offset >= self.len {
            return true;
        }
        let i = self.piece_at(offset);
        let p = self.pieces[i];
        self.source(p.source).is_char_boundary(p.start + (offset - self.bytes_before[i]))
    }

    /// The position of byte `offset`.
    #[must_use]
    pub fn pos_of(&self, offset: usize) -> Pos {
        let offset = offset.min(self.len);
        let line = if self.pieces.is_empty() {
            0
        } else {
            let i = self.piece_at(offset);
            let p = self.pieces[i];
            let within = (offset - self.bytes_before[i]).min(p.len);
            self.breaks_before[i] + self.breaks_in(p.source, p.start, p.start + within)
        };
        Pos::new(line, offset - self.line_start(line))
    }

    /// Applies `edits` in order (CodeView's order: last in the text first)
    /// as ONE undo step; returns what each did to the lines.
    pub fn apply(&mut self, edits: &[Edit]) -> Vec<LineChange> {
        let mut steps = Vec::with_capacity(edits.len());
        let mut changes = Vec::with_capacity(edits.len());
        for e in edits {
            let text = normalized(&e.text);
            let from = self.offset_of(e.start);
            let to = self.offset_of(e.end).max(from);
            let removed = self.slice(from, to);
            if removed.is_empty() && text.is_empty() {
                continue;
            }
            changes.push(self.replace_raw(from, to, &text));
            steps.push(Step {
                offset: from,
                removed,
                inserted: text,
            });
        }
        if !steps.is_empty() {
            self.record(steps);
        }
        changes
    }

    /// Takes back the last step; `None` when there is none.
    pub fn undo(&mut self) -> Option<Undone> {
        let group = self.undo.pop()?;
        let steps = &group.steps;
        self.typing = false;
        let mut changes = Vec::with_capacity(steps.len());
        for s in steps.iter().rev() {
            changes.push(self.replace_raw(s.offset, s.offset + s.inserted.len(), &s.removed));
        }
        let first = steps.iter().min_by_key(|s| s.offset)?;
        let caret = self.pos_of(first.offset + first.removed.len());
        self.redo.push(group);
        Some(Undone { caret, changes })
    }

    /// Does again the last step taken back.
    pub fn redo(&mut self) -> Option<Undone> {
        let group = self.redo.pop()?;
        let steps = &group.steps;
        self.typing = false;
        let mut changes = Vec::with_capacity(steps.len());
        for s in steps {
            changes.push(self.replace_raw(s.offset, s.offset + s.removed.len(), &s.inserted));
        }
        let first = steps.iter().min_by_key(|s| s.offset)?;
        let caret = self.pos_of(first.offset + first.inserted.len());
        self.undo.push(group);
        Some(Undone { caret, changes })
    }

    /// The text differs from what was last saved (or read).
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.revision() != self.saved
    }

    /// The text as it is now was saved.
    pub fn mark_saved(&mut self) {
        self.mark_saved_at(self.revision());
    }

    /// The revision of the text as it is now (what a save or a formatter in flight remembers): two
    /// texts of one buffer with the same revision are the same text.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.undo.last().map_or(0, |group| group.revision)
    }

    /// The text as it was at `revision` reached the disk (a save that started
    /// there finished; edits made since keep it dirty).
    pub fn mark_saved_at(&mut self, revision: u64) {
        self.saved = revision;
        if revision == self.revision() {
            self.typing = false;
        }
    }
}

/// The line endings most breaks of `text` are (LF when there are as many of each).
fn ending_of(text: &str) -> LineEnding {
    let bytes = text.as_bytes();
    let (mut lf, mut crlf) = (0_usize, 0_usize);
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            if i > 0 && bytes[i - 1] == b'\r' {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
    }
    if crlf > lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

/// `text` with its CRLF and lone CR breaks as LF.
fn normalized(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_string()
    }
}

/// The offsets of the `\n`s of `text`, plus `base`.
fn break_offsets(text: &str, base: usize) -> Vec<usize> {
    text.bytes()
        .enumerate()
        .filter(|(_, b)| *b == b'\n')
        .map(|(i, _)| base + i)
        .collect()
}

/// How many line breaks `text` has.
fn newlines(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

#[cfg(test)]
#[path = "buffer_test.rs"]
mod tests;
