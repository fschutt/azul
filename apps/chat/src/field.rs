//! The text fields: a line or a few of plain text on the ground they stand on, without a box of their own (the box around is the
//! place's). The kit's bare styles keep every theme's paper off them.

use azul::{prelude::*, widgets::{TextArea, TextInput}};
use azul_appkit::{
    edit_line::{bare_style, bare_style_with_hint},
    l10n::label,
};

use crate::{look::LETTERS, ui::ChatApp};

/// The ink of what is typed and of the hint, by the mode.
fn inks(dark: bool) -> (&'static str, &'static str) {
    if dark {
        ("#e8eaed", "#868a94")
    } else {
        ("#1f2126", "#7d818b")
    }
}

const BARE: &str = "background: transparent; border: none; box-shadow: none; outline: none; padding: 0px; margin: 0px; cursor: text;";

fn letters(ink: &str, rem: f32) -> String {
    format!("font-family: {LETTERS}; font-size: {rem}rem; color: {ink}; line-height: 1.6;")
}

/// A field of one line.
pub(crate) fn line(s: &ChatApp, typed: &str, hint: &str, rem: f32) -> TextInput {
    let (ink, pale) = inks(s.dark);
    TextInput::create()
        .with_text(typed)
        .with_placeholder(label(hint))
        .with_accessibility_name(label(hint))
        .with_container_style(bare_style(&format!(
            "{BARE} display: flex; flex-direction: column; justify-content: center; flex-grow: 1; min-width: 0px; height: 28px; overflow: hidden; {}",
            letters(ink, rem)
        )))
        .with_label_style(bare_style_with_hint(&letters(ink, rem), &format!("color: {pale};")))
}

/// What Shift+Enter puts in a field: the line break, and a mark that takes no room. The engine takes a caret on an empty last line for one
/// at the very start and would put the next letter there; behind the mark the line is not empty. The mark never leaves the field
/// ([`without_marks`]).
pub(crate) const NEW_LINE: &str = "\n\u{200b}";

/// What was typed, without the marks of [`NEW_LINE`].
pub(crate) fn without_marks(typed: &str) -> String {
    typed.replace('\u{200b}', "")
}

/// The least and the most a field of several lines is tall, px, and what of it is not text (over and under it).
const TALL: (f32, f32) = (46.0, 190.0);
const AROUND: f32 = 22.0;
const LINES_REM: f32 = 0.9375;

/// How tall the field for `typed` is where it is `width` px wide: as tall as its text, up to seven lines; then it scrolls.
pub(crate) fn height_for(info: &CallbackInfo, typed: &str, width: f32) -> f32 {
    // an empty last line is a line: the caret stands in it
    let shown = if typed.ends_with('\n') || typed.is_empty() { format!("{typed}x") } else { typed.to_string() };
    let css = format!("white-space: pre-wrap; overflow-wrap: anywhere; {}", letters("#000000", LINES_REM));
    let text = Dom::create_div().with_css(css).with_child(Dom::create_span_with_text(shown));
    let measured = info.measure_dom(text, LogicalSize::create((width - 12.0).max(40.0), f32::INFINITY));
    (measured.height + AROUND).clamp(TALL.0, TALL.1).round()
}

/// A field `height` px tall ([`height_for`]) for several lines.
pub(crate) fn lines(s: &ChatApp, typed: &str, hint: azul::str::String, height: f32) -> TextArea {
    let (ink, pale) = inks(s.dark);
    let rem = LINES_REM;
    let height = height.clamp(TALL.0, TALL.1);
    TextArea::create()
        .with_text(typed)
        .with_placeholder(hint.clone())
        .with_accessibility_name(hint)
        .with_container_style(bare_style(&format!(
            "{BARE} box-sizing: border-box; padding: 11px 6px 11px 6px; flex-grow: 1; min-width: 0px; height: {height}px; overflow-x: hidden; overflow-y: auto; \
             scrollbar-width: thin; \
             white-space: pre-wrap; {}",
            letters(ink, rem)
        )))
        .with_label_style(bare_style_with_hint(&format!("white-space: pre-wrap; {}", letters(ink, rem)), &format!("color: {pale};")))
}

#[cfg(test)]
#[path = "field_test.rs"]
mod field_test;
