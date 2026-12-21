//! The text fields: a line or a few of plain text on the ground they stand on, without a box of their own (the box around is the
//! place's). The kit's bare styles keep every theme's paper off them.

use azul::widgets::{TextArea, TextInput};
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

/// A field that grows with its text, up to half a dozen lines; then it scrolls.
pub(crate) fn lines(s: &ChatApp, typed: &str, hint: azul::str::String) -> TextArea {
    let (ink, pale) = inks(s.dark);
    let rem = 0.9375;
    TextArea::create()
        .with_text(typed)
        .with_placeholder(hint.clone())
        .with_accessibility_name(hint)
        .with_container_style(bare_style(&format!(
            "{BARE} box-sizing: border-box; padding: 11px 6px 11px 6px; flex-grow: 1; min-width: 0px; min-height: 46px; max-height: 172px; height: auto; overflow-y: auto; \
             white-space: pre-wrap; {}",
            letters(ink, rem)
        )))
        .with_label_style(bare_style_with_hint(&format!("white-space: pre-wrap; {}", letters(ink, rem)), &format!("color: {pale};")))
}
