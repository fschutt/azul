//! The limits of AzShow's inputs: how many decks are open, how many slides a deck holds, how long a
//! title and a note may be. Plain Rust (no azul types), tested without a window.
//!
//! A limit is a realistic ceiling for one person's work and never a crash: an input over it is cut
//! or refused, and the person is told in a sentence (`azshow-...` keys in the status bar).

/// The most decks open at once. A deck keeps its pictures decoded and an undo history of its own,
/// so a heavy deck costs more than a text document: fewer than the kit's `docs::MAX_OPEN_DOCS`.
pub const MAX_OPEN_DECKS: usize = 8;

/// The most slides one deck holds (a talk of a thousand slides is a book); a file with more is
/// refused, and "new slide" and "duplicate" stop here.
pub const MAX_SLIDES: usize = 1_000;

/// The most bytes of pictures one `.show` file carries. The file holds them as base64, a third larger, and the kit opens a file up to
/// 64 MiB (`azul_appkit::docs::MAX_OPEN_BYTES`): 40 MiB of pictures are 54 MiB of text and the deck's own JSON fits in what is left. A deck
/// with more pictures is not exported (the person is told), and a file with more has the pictures past the limit left out (a placeholder
/// is drawn in their place).
pub const MAX_FILE_PICTURE_BYTES: usize = 40 << 20;

/// The most characters of a deck's title.
pub const MAX_TITLE_CHARS: usize = 100;

/// The most characters of one slide's notes (about 3 500 words).
pub const MAX_NOTES_CHARS: usize = 20_000;

/// The most characters of a slide's title or body text typed in the outline view.
pub const MAX_OUTLINE_CHARS: usize = 20_000;

/// The most a position or a size of an object may be, in slide units: ten slides wide.
pub const MAX_FRAME: f32 = 20_000.0;

/// A typed position, size or rotation as an object's frame takes it: a number that is no number
/// is 0, any other is held to plus or minus [`MAX_FRAME`].
#[must_use]
pub fn frame_value(typed: f32) -> f32 {
    if typed.is_finite() {
        typed.clamp(-MAX_FRAME, MAX_FRAME)
    } else {
        0.0
    }
}

/// Whether one more deck may be opened while `open` decks are open.
#[must_use]
pub const fn can_open_more(open: usize) -> bool {
    open < MAX_OPEN_DECKS
}

/// Whether a deck of `count` slides may take `adding` more.
#[must_use]
pub const fn can_add_slides(count: usize, adding: usize) -> bool {
    count.saturating_add(adding) <= MAX_SLIDES
}

/// What a typed title is made into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Title {
    /// The title as typed, trimmed, on one line.
    Kept(String),
    /// The title cut to [`MAX_TITLE_CHARS`] characters.
    Cut(String),
    /// Nothing but blanks: the title the deck has stays.
    Blank,
}

/// A typed title as the deck takes it: its first line that is not blank, trimmed, cut to
/// [`MAX_TITLE_CHARS`] characters.
#[must_use]
pub fn clean_title(typed: &str) -> Title {
    let line = typed.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    if line.is_empty() {
        return Title::Blank;
    }
    match over(line, MAX_TITLE_CHARS) {
        Some(cut) => Title::Cut(cut.trim_end().to_string()),
        None => Title::Kept(line.to_string()),
    }
}

/// The first `max` characters of `text` when it has more than `max`; `None` when it fits.
#[must_use]
pub fn over(text: &str, max: usize) -> Option<&str> {
    text.char_indices().nth(max).map(|(at, _)| &text[..at])
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
