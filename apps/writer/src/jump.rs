//! The first line of the band: where the reader is, and a way to go somewhere else by typing it.
//!
//! The line shows the page of the caret (`2:5pp`). What a person types in it is one of
//!
//! - a page: `3`, `p3`, `p. 3`, `page 3` (the count after it, `:5pp` or `/ 5`, is ignored);
//! - a heading by its number in the outline: `#2`;
//! - a heading by its words: `#budget` (the first heading that has them);
//! - a block by its number, the way a text editor counts lines: `:40`, `l40`, `line 40`.
//!
//! [`parse`] reads the text and [`target`] finds the block it names; the callers scroll to it.

use azul::widgets::RichTextDoc;

use crate::{model::UNTITLED, nav};

/// Where a person asked to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Jump {
    /// A page, counted from 1.
    Page(usize),
    /// A heading of the outline, counted from 1.
    Heading(usize),
    /// The first heading that has these words, whatever the case.
    Words(String),
    /// A block, counted from 1.
    Line(usize),
}

/// The number at the start of `text` (after spaces), if there is one.
fn number(text: &str) -> Option<usize> {
    let text = text.trim_start();
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|n| *n >= 1)
}

/// What `text` asks for; `None` when it is none of the forms above.
#[must_use]
pub fn parse(text: &str) -> Option<Jump> {
    let lower = text.trim().to_lowercase();
    if let Some(rest) = lower.strip_prefix('#') {
        let rest = rest.trim();
        return match number(rest) {
            Some(n) if rest.chars().all(|c| c.is_ascii_digit()) => Some(Jump::Heading(n)),
            _ if rest.is_empty() => None,
            _ => Some(Jump::Words(rest.to_string())),
        };
    }
    if let Some(rest) = lower.strip_prefix(':') {
        return number(rest).map(Jump::Line);
    }
    for prefix in ["line", "l"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if let Some(n) = number(rest) {
                return Some(Jump::Line(n));
            }
        }
    }
    // only the page form carries the count after it, the way the line shows the place (`2:5pp`, and `2 / 5` as people type it): it is
    // cut there
    let before_slash = lower.split(['/', ':']).next().unwrap_or("").trim();
    let rest = ["page", "p.", "p"].iter().find_map(|prefix| before_slash.strip_prefix(prefix)).unwrap_or(before_slash);
    number(rest).filter(|_| rest.trim().chars().all(|c| c.is_ascii_digit())).map(Jump::Page)
}

/// The block that `jump` names in `doc`, whose pages start with `starts`; `None` when the document has no such place.
#[must_use]
pub fn target(doc: &RichTextDoc, starts: &[(u32, u32)], jump: &Jump) -> Option<usize> {
    match jump {
        Jump::Page(n) => n.checked_sub(1).and_then(|index| nav::page_block(starts, index)),
        Jump::Heading(n) => {
            let index = n.checked_sub(1)?;
            nav::outline(doc, UNTITLED).rows.get(index).map(|row| row.block)
        }
        Jump::Words(words) => nav::outline(doc, UNTITLED)
            .rows
            .iter()
            .find(|row| row.text.to_lowercase().contains(words.as_str()))
            .map(|row| row.block),
        Jump::Line(n) => n.checked_sub(1).filter(|index| *index < doc.block_count()),
    }
}

/// What the first line shows when the caret is on page `page` (counted from 0) of `pages`: `2:5pp`.
#[must_use]
pub fn place_text(page: usize, pages: usize) -> String {
    azul_appkit::edit_line_rules::counter(page + 1, pages.max(1), "pp")
}

#[cfg(test)]
#[path = "jump_test.rs"]
mod jump_test;
