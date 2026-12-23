//! The parts every drawer (azul's `Preview`: at the right of a desktop window, at the bottom of a phone) is built from, the same in every
//! app: the cross that closes it, a line of an option, and the button that deletes what the drawer shows.

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
    widgets::{Button, ButtonType},
};

use crate::{edit_line::bare_icon_button, l10n::label};

/// The side of the cross's cell, in px: a pointer's on a desktop, a finger's on a phone.
#[must_use]
pub const fn close_cell_px(phone: bool) -> u32 {
    if phone { 48 } else { 34 }
}

/// The height of a line of an option, in px.
#[must_use]
pub const fn row_px(phone: bool) -> u32 {
    if phone { 48 } else { 40 }
}

/// The cross that closes a drawer: a bare glyph at the right end of the header. `name` is the key of its accessible name.
#[must_use]
pub fn close_button(name: &str, data: RefAny, callback: ButtonOnClickCallbackType, phone: bool) -> Dom {
    let cell = close_cell_px(phone);
    bare_icon_button(
        "close",
        label(name),
        data,
        callback,
        None,
        None,
        20,
        &format!("flex-grow: 0; flex-shrink: 0; margin-left: 4px; min-width: {cell}px; min-height: {cell}px;"),
    )
}

/// The style of a line of an option: the name at the left, the control at the right end.
#[must_use]
pub fn option_row_css(phone: bool) -> String {
    format!(
        "display: flex; flex-direction: row; align-items: center; justify-content: space-between; flex-shrink: 0; \
         min-height: {}px; box-sizing: border-box; border-bottom: 1px solid system:separator;",
        row_px(phone)
    )
}

/// A line of an option: its name (the key `name`) at the left, its control at the right end, both on the middle
/// of the line (a switch of several words says `align-self: start` for the column it stands in elsewhere).
#[must_use]
pub fn option_row(name: &str, control: Dom, phone: bool) -> Dom {
    Dom::create_div()
        .with_css(option_row_css(phone))
        .with_child(
            Dom::create_p_with_text(label(name))
                .with_css("margin: 0px 12px 0px 0px; flex-shrink: 1; min-width: 0px; font-size: 14px; color: system:text;"),
        )
        .with_child(control.with_css("align-self: center;"))
}

/// The button that deletes what the drawer shows: the theme's danger button with the word alone, at the left under the options.
#[must_use]
pub fn delete_button(name: &str, data: RefAny, callback: ButtonOnClickCallbackType) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-start; flex-shrink: 0; margin-top: 16px;")
        .with_child(Button::create(label(name)).with_button_type(ButtonType::Danger).with_on_click(data, callback).dom())
}

#[cfg(test)]
#[path = "drawer_test.rs"]
mod drawer_test;
