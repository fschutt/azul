//! The safety code and the safety words as blocks (CRYPTO-43e).
//!
//! A safety code of version 2 is 52 characters in 13 groups of four, so 64 characters with the
//! spaces. As one line of text it broke at any space and ran over the edge of a narrow column. Here
//! every group is a block of its own. A block never breaks inside. The blocks wrap as a row of
//! boxes does, so a line always ends on a group boundary. The face is monospace, so two people can
//! compare the groups character by character, and the text can be selected.
//!
//! The geometry is plain Rust ([`rows`], [`overflows`]) and does not need a window. The same
//! numbers make the style of the blocks, so the layout test checks what the window gets.

use super::*;

use crate::ui;

/// The pixels of one rem: the root font size of the window.
#[cfg(test)]
pub(crate) const ROOT_PX: f32 = 16.0;
/// The width of one character of the monospace face, in em. Menlo, DejaVu Sans Mono and Courier
/// are 0.60. Consolas is 0.55. A little more than the widest is taken.
#[cfg(test)]
pub(crate) const MONO_EM: f32 = 0.62;
/// The width of a character of a proportional face at its widest, in em: for blocks of words.
#[cfg(test)]
pub(crate) const WORD_EM: f32 = 0.62;
/// The gap between two blocks, in pixels, along the row and between rows.
pub(crate) const GAP_PX: f32 = 8.0;
/// The size of this device's own code, in rem.
pub(crate) const OWN_REM: f32 = 0.9375;
/// The size of a code in a list row, in rem.
pub(crate) const ROW_REM: f32 = 0.75;
/// The words of one block of safety words.
pub(crate) const WORDS_PER_BLOCK: usize = 4;
/// The no-break space: the words of one block do not part.
pub(crate) const NO_BREAK: char = '\u{a0}';

/// The blocks of a safety code: its groups, in order. A code of version 1 has four groups of five
/// digits, a code of version 2 thirteen groups of four characters.
#[must_use]
pub(crate) fn blocks_of_code(code: &str) -> Vec<String> {
    code.split_whitespace().map(str::to_string).collect()
}

/// The blocks of a list of safety words: every [`WORDS_PER_BLOCK`] words, joined by no-break
/// spaces, so the line ends between two blocks and never inside one.
#[must_use]
pub(crate) fn blocks_of_words(words: &str) -> Vec<String> {
    let all: Vec<&str> = words.split_whitespace().collect();
    all.chunks(WORDS_PER_BLOCK)
        .map(|group| group.join(&NO_BREAK.to_string()))
        .collect()
}

/// The words as one text that wraps between blocks only: the blocks, joined by plain spaces.
#[must_use]
pub(crate) fn words_text(words: &str) -> String {
    blocks_of_words(words).join(" ")
}

/// The width in pixels of a block of `chars` characters of a monospace face of `rem` rem.
#[cfg(test)]
#[must_use]
pub(crate) fn mono_px(chars: usize, rem: f32) -> f32 {
    chars as f32 * MONO_EM * rem * ROOT_PX
}

/// The width in pixels of a block of `chars` characters of a proportional face of `rem` rem, at
/// its widest.
#[cfg(test)]
#[must_use]
pub(crate) fn word_px(chars: usize, rem: f32) -> f32 {
    chars as f32 * WORD_EM * rem * ROOT_PX
}

/// How many blocks each line holds when blocks of the widths `widths` (pixels) wrap in a line
/// `line_px` wide with [`GAP_PX`] between them. A block wider than the line stands alone on one.
#[cfg(test)]
#[must_use]
pub(crate) fn rows(widths: &[f32], line_px: f32) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut count = 0usize;
    let mut used = 0.0f32;
    for width in widths {
        let next = if count == 0 { *width } else { used + GAP_PX + *width };
        if count > 0 && next > line_px {
            lines.push(count);
            count = 1;
            used = *width;
        } else {
            count += 1;
            used = next;
        }
    }
    if count > 0 {
        lines.push(count);
    }
    lines
}

/// Whether a block is wider than the line: the one thing that runs over the edge.
#[cfg(test)]
#[must_use]
pub(crate) fn overflows(widths: &[f32], line_px: f32) -> bool {
    widths.iter().any(|w| *w > line_px)
}

/// The style of the box that holds the blocks: a row that wraps between blocks.
#[must_use]
pub(crate) fn container_css() -> String {
    format!(
        "display: flex; flex-direction: row; flex-wrap: wrap; gap: {GAP_PX}px; min-width: 0px; \
         user-select: text;"
    )
}

/// The style of one block of a code: monospace, never broken, selectable.
#[must_use]
pub(crate) fn block_css(rem: f32, bold: bool) -> String {
    let weight = if bold { " font-weight: bold;" } else { "" };
    format!(
        "font-family: monospace; font-size: {rem}rem; white-space: nowrap; user-select: text;{weight}"
    )
}

/// A code in blocks, `rem` rem tall: a box that wraps between groups. The caller gives the box
/// its id.
pub(crate) fn code_dom(code: &str, rem: f32, bold: bool) -> Dom {
    let css = block_css(rem, bold);
    blocks_of_code(code)
        .iter()
        .fold(Dom::create_div().with_css(container_css().as_str()), |row, block| {
            row.with_child(ui::text(block, css.as_str()))
        })
}

/// Safety words with their label over them, `words` as [`words_text`] has them. For a row of a list.
pub(crate) fn labelled_words(g: &crate::ui_parts::Ground, words: &str) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 2px; min-width: 0px;")
        .with_child(ui::text(&t("azmeet-safety-words-label"), &g.note()))
        .with_child(ui::text(words, &format!("font-size: {ROW_REM}rem; line-height: 1.5; user-select: text;")))
}

/// A code with its label over it: "Safety code", then the blocks. For a row of a list.
pub(crate) fn labelled(g: &crate::ui_parts::Ground, code: &str) -> Dom {
    if code.trim().is_empty() {
        return Dom::create_div();
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 2px; min-width: 0px;")
        .with_child(ui::text(&t("azmeet-safety-label"), &g.note()))
        .with_child(code_dom(code, ROW_REM, false))
}

#[cfg(test)]
#[path = "code_blocks_test.rs"]
mod code_blocks_test;
