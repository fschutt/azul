//! What the sidebar's slide list is and how its rows are told apart: the tag of a row, which slide
//! a tag stands for, how many rows the list shows, what a row says. Plain Rust (no azul types),
//! tested without a window; `ui_sidebar` turns it into the sidebar's rows.
//!
//! The open decks' rows and their tags are azlin-appkit's (`azul_appkit::docs`); the slide rows
//! start at its `APP_TAG_BASE`, in a range of their own that nothing else uses.

use azul_appkit::docs::{shown_name, APP_TAG_BASE};

/// The tag of the first slide row; the n-th is `SLIDE_BASE + n`.
pub const SLIDE_BASE: usize = APP_TAG_BASE;

/// The most slide rows the sidebar lists: a deck of thousands of slides shows the first ones and
/// says how many it leaves out (the thumbnails and the sorter reach the rest).
pub const MAX_SLIDE_ROWS: usize = 500;

/// The tag of the row of slide `index` (0-based).
#[must_use]
pub const fn slide_tag(index: usize) -> usize {
    SLIDE_BASE + index
}

/// The slide (0-based) a tag names; `None` for any other tag.
#[must_use]
pub const fn slide_of_tag(tag: usize) -> Option<usize> {
    match tag.checked_sub(SLIDE_BASE) {
        Some(index) if index < MAX_SLIDE_ROWS => Some(index),
        _ => None,
    }
}

/// How many rows the list of `slides` slides shows, and how many slides it leaves out.
#[must_use]
pub const fn rows_for(slides: usize) -> (usize, usize) {
    if slides > MAX_SLIDE_ROWS {
        (MAX_SLIDE_ROWS, slides - MAX_SLIDE_ROWS)
    } else {
        (slides, 0)
    }
}

/// What the row of slide `number` (1-based) says: its number and its title, the title cut to the
/// width of a row; `untitled` (the words of a slide without a title) after the number when the
/// slide has none.
#[must_use]
pub fn row_label(number: usize, title: &str, untitled: &str) -> String {
    let title = shown_name(title, "");
    if title.is_empty() {
        format!("{number} {untitled}")
    } else {
        format!("{number} {title}")
    }
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod nav_test;
