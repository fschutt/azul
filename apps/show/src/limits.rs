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

/// The most characters of one text on a slide (its title, its body) read from a file or typed in the flow.
pub const MAX_OUTLINE_CHARS: usize = 20_000;

/// The most bytes of one Markdown file (4 MiB, about 700,000 words): a file with more is cut at a
/// line, the slides before the cut are read and the person is told.
/// [`MAX_OUTLINE_CHARS`] is the cap of one text on a slide.
pub const MAX_MARKDOWN_BYTES: usize = 4 << 20;

/// The most lines of a front matter block (a deck's `title`, `size`, `template`, `lang` and the
/// keys other tools add): the lines past it are left out.
pub const MAX_FRONT_MATTER_LINES: usize = 200;

/// The deepest list level a paragraph takes (PowerPoint's five levels, counted from 0); a deeper
/// nested item is read at this level. The text editor's own cap is `text::MAX_LEVEL`.
pub const MAX_LIST_LEVEL: u8 = 4;

/// The deepest nesting of fenced divs (a group inside a group, a column inside columns); a deeper
/// one is read as part of the div that holds it.
pub const MAX_DIV_DEPTH: usize = 8;

/// The most rows and the most columns a table read from Markdown takes; the cells past it are left out.
pub const MAX_TABLE_ROWS: usize = 500;
/// See [`MAX_TABLE_ROWS`].
pub const MAX_TABLE_COLUMNS: usize = 50;

/// The most parts (paragraphs and objects) one slide takes from a Markdown file; the parts past it are left out.
pub const MAX_SLIDE_PARTS: usize = 2_000;

/// The most characters of a picture's path or of a directive's value in a Markdown file.
pub const MAX_MARKDOWN_VALUE_CHARS: usize = 1_000;

/// The most pictures and videos one Markdown file names (about two per slide at the slide cap): the files beside the file that
/// are read for a deck, each within the bytes of [`MAX_FILE_PICTURE_BYTES`] together.
pub const MAX_MARKDOWN_PICTURES: usize = 2_000;

/// The most bytes of one template file (`.azshowtpl`, the JSON and its pictures as base64): 32 MiB, half of
/// what the kit opens. A larger file is refused with its size told.
pub const MAX_TEMPLATE_BYTES: usize = 32 << 20;

/// The most pictures (logos, ground pictures) a template takes; the others are left out.
pub const MAX_TEMPLATE_MEDIA: usize = 64;

/// The most bytes of one picture of a template; a larger one is left out.
pub const MAX_TEMPLATE_PICTURE_BYTES: usize = 8 << 20;

/// The most fixed elements (a logo, a footer, a slide number) one layout of a template takes.
pub const MAX_TEMPLATE_FIXED: usize = 16;

/// The most placeholders, and the most object slots, one layout of a template takes.
pub const MAX_TEMPLATE_SPECS: usize = 16;

/// The font sizes a placeholder of a template takes, in slide units.
pub const MIN_TEXT_SIZE: f32 = 4.0;
/// See [`MIN_TEXT_SIZE`].
pub const MAX_TEXT_SIZE: f32 = 1_000.0;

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

/// The part of a Markdown text that is read: the whole text when it has at most
/// [`MAX_MARKDOWN_BYTES`] bytes, else its first lines that fit (the cut falls after a line end, or
/// between two characters in a text whose first line is longer than the cap). The second value
/// is the size of the whole text when it was cut.
#[must_use]
pub fn markdown_head(text: &str) -> (&str, Option<usize>) {
    if text.len() <= MAX_MARKDOWN_BYTES {
        return (text, None);
    }
    let mut at = MAX_MARKDOWN_BYTES;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let head = &text[..at];
    let kept = match head.rfind('\n') {
        Some(end) => &head[..=end],
        None => head,
    };
    (kept, Some(text.len()))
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
