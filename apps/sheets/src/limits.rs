//! The limits of what is typed or pasted into a cell. Plain Rust (no azul types), tested without a window.
//!
//! A limit is a realistic ceiling and never a crash: an input over it is cut, and the person is told in a sentence (the message bar's
//! `azsheets-limit-...` keys). The workbook's own size is limited where it comes in (`OPEN_CAP_BYTES`, `csv_tsv::MAX_ROWS`).

use crate::worker::Command;

/// The most characters one cell takes, typed or pasted: the limit of Excel's own cells, far above any number, name or sentence a person
/// writes into one, and low enough that the engine never parses a book as one formula.
pub const MAX_CELL_CHARS: usize = 32_767;

/// The most bytes of clipboard text one paste takes (16 MiB: a table of a few hundred thousand cells). More is a file, and the engine
/// would be busy with it for minutes.
pub const MAX_PASTE_BYTES: usize = 16 << 20;

/// Which limit cut an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// The text of one cell.
    Cell,
    /// The text of one paste.
    Paste,
}

impl Cut {
    /// The message bar's sentence for the cut (`azsheets-limit-...`; its `max` is the limit: characters of a cell, MiB of a paste).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cell => "azsheets-limit-cell",
            Self::Paste => "azsheets-limit-paste",
        }
    }

    /// The number the sentence names.
    #[must_use]
    pub const fn max(self) -> usize {
        match self {
            Self::Cell => MAX_CELL_CHARS,
            Self::Paste => MAX_PASTE_BYTES >> 20,
        }
    }
}

/// `text` held to [`MAX_CELL_CHARS`] characters: the first ones when it is longer, `None` when it fits.
#[must_use]
pub fn cell_text(text: &str) -> Option<String> {
    // a text of at most the limit in BYTES has at most the limit in characters: most input takes this exit without counting
    if text.len() <= MAX_CELL_CHARS {
        return None;
    }
    let end = text.char_indices().nth(MAX_CELL_CHARS).map(|(at, _)| at)?;
    Some(text[..end].to_string())
}

/// `text` held to [`MAX_PASTE_BYTES`]: the lines that fit whole (a table cut mid-row would paste a row that is not there), or the
/// bytes that fit at a character boundary when the first line alone is longer; `None` when it fits.
#[must_use]
pub fn paste_text(text: &str) -> Option<&str> {
    if text.len() <= MAX_PASTE_BYTES {
        return None;
    }
    let mut end = MAX_PASTE_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let head = &text[..end];
    Some(head.rfind('\n').map_or(head, |line_end| &head[..=line_end]))
}

/// The command with its text held to the limits, and the limit that cut it (`None`: the command is as it came).
#[must_use]
pub fn capped(command: Command) -> (Command, Option<Cut>) {
    match command {
        Command::SetInput { at, input } => match cell_text(&input) {
            Some(cut) => (Command::SetInput { at, input: cut }, Some(Cut::Cell)),
            None => (Command::SetInput { at, input }, None),
        },
        Command::Paste { at, tsv } => match paste_text(&tsv).map(str::to_string) {
            Some(cut) => (Command::Paste { at, tsv: cut }, Some(Cut::Paste)),
            None => (Command::Paste { at, tsv }, None),
        },
        other => (other, None),
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod tests;
