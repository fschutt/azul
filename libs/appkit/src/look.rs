//! The look of the settings page (feature `look`), in pieces: the categories as a row of tabs, the sections (a heading, the rows under it),
//! OK / Cancel under both. The kit's page (`ui::settings_page`) is built from them, and it lies in the page of the app that shows it: no
//! box of its own round it, no ground of its own.
//!
//! ```text
//!  General   Data   Shortcuts   About              category_list
//! ----------------------------------------------
//!  APPEARANCE                                      section
//!    Theme      [ Flat | Flora ]                   row
//!    Mode       [ System | Light | Dark ]
//!
//!                            [ OK ] [ Cancel ]     dialog_buttons
//! ```
//!
//! The colours are the theme's (`system:` colours). Under flora (`@theme(flora)` blocks, after the flat values) a section's heading is
//! flora's label (`.fl-label`: capitals in the label ink over a hairline, no fill).

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackType},
    dom::{AccessibilityInfo, AccessibilityRole, AccessibilityState},
    prelude::*,
    vec::AccessibilityStateVec,
    widgets::ButtonType,
};

use crate::{
    l10n::label,
    pieces::{column, text, Clickable},
};

/// The hairline under the row of categories.
pub const PANE_EDGE: &str = "system:separator";
/// The chosen row of a list that takes the selection's colour (the menus of other pages use it too).
pub const SELECTED_BG: &str = "system:selection-background";
/// Its text.
pub const SELECTED_TEXT: &str = "system:selection-text";
/// A category under the pointer.
pub const HOVER_BG: &str = "system:selection-background-inactive";
/// A section's band (Outlook's grey "User Interface options" bar over the rows).
pub const BAND_BG: &str = "system:window-background";
/// The text of a row's note, and of a category that is not chosen.
pub const QUIET_TEXT: &str = "system:secondary-text";
/// The window width below which each row's label stands over its control, in a phone's letters (a segmented control of four choices does
/// not fit beside a label on a 360 dp phone).
pub const NARROW: &str = "@media (max-width: 599px)";
/// The width below which a window is narrow ([`NARROW`]'s other half, for the code that chooses what to build).
pub const NARROW_WIDTH: f32 = 600.0;

/// Whether a window `width` px wide is narrow: a row's label stands over its control. A width that is not a number is narrow (the layout that
/// fits every screen).
#[must_use]
pub fn narrow(width: f32) -> bool {
    !(width.is_finite() && width >= NARROW_WIDTH)
}
/// The width of a row's label column (it gives way down to 72 px).
pub const LABEL_WIDTH: &str = "160px";

/// A settings row: a label column and the control (Outlook's "Color scheme: [Silver]").
///
/// The label names the control for a screen reader, the way `<label for>` does: without it a
/// check box in a row is announced as "check box" and nothing else.
#[must_use]
pub fn row(label_text: &str, control: Dom) -> Dom {
    row_with_label(text(label(label_text)), label_text, control)
}

/// [`row`] with the label column drawn by `label_cell` (a row of keys, say, whose symbols are
/// icons) and `label_text` the words that name the control for a screen reader.
#[must_use]
pub fn row_with_label(label_cell: Dom, label_text: &str, control: Dom) -> Dom {
    let control = if label_text.is_empty() {
        control
    } else {
        control.with_accessibility_name(label(label_text))
    };
    Dom::create_div()
        .with_class("appkit-row")
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; padding: 4px 0px; \
             min-width: 0px; {NARROW} {{ flex-direction: column; align-items: flex-start; padding: 8px 0px; }}"
        ))
        .with_child(
            Dom::create_div()
                .with_css(format!(
                    "width: {LABEL_WIDTH}; flex-shrink: 1; min-width: 72px; padding-right: 8px; \
                     font-size: 13px; {NARROW} {{ width: 100%; padding-bottom: 6px; font-size: 16px; }}"
                ))
                .with_child(label_cell),
        )
        .with_child(control)
}

/// A line of secondary text under a section's rows.
#[must_use]
pub fn note(content: &str) -> Dom {
    Dom::create_div()
        // A path or an address is one long word: it breaks where the pane ends instead of running
        // out of it (a phone's pane cut "/data/user/0/com.azul.AzCalculator/files/..." there).
        .with_css(format!(
            "padding: 4px 0px; font-size: 12px; color: {QUIET_TEXT}; overflow-wrap: anywhere; \
             min-width: 0px;"
        ))
        .with_child(text(label(content)))
}

/// A section's band: its title in bold on Outlook's grey bar.
#[must_use]
pub fn band(title: &str) -> Dom {
    Dom::create_div()
        .with_class("appkit-band")
        .with_css(format!(
            "padding: 4px 8px; margin-top: 12px; background: {BAND_BG}; font-size: 13px; \
             font-weight: bold; @theme(flora) {{ background: transparent; font-size: 11px; \
             text-transform: uppercase; letter-spacing: 0.12em; color: system:secondary-text; \
             border-bottom: 1px solid system:grid; padding: 4px 0px; }}"
        ))
        .with_child(text(label(title)))
}

/// A section: its band over its rows, the rows indented under it.
#[must_use]
pub fn section(title: &str, content: Dom) -> Dom {
    column(
        "flex-shrink: 0; min-width: 0px;",
        vec![
            band(title),
            Dom::create_div()
                .with_css(format!("padding: 6px 4px 4px 12px; min-width: 0px; {NARROW} {{ padding: 6px 0px 4px 0px; }}"))
                .with_child(content),
        ],
    )
}

/// One category of the list.
pub struct CategoryItem<'a> {
    /// Its name in the list: a key or plain words ([`label`]).
    pub name: &'a str,
    /// Its DOM id, for scripts.
    pub id: String,
    /// Which category it is, for `data` of [`category_list`]: a list may leave some out.
    pub index: usize,
}

/// The CSS of the row of categories: it wraps when the names are long or large.
fn category_list_css() -> String {
    format!("flex-direction: row; flex-wrap: wrap; flex-shrink: 0; min-width: 0px; border-bottom: 1px solid {PANE_EDGE};")
}

/// The CSS of a category: the chosen one has the accent under it.
fn category_css(chosen: bool) -> String {
    let look = if chosen {
        "color: system:text; border-bottom: 2px solid system:accent;".to_string()
    } else {
        format!("color: {QUIET_TEXT}; border-bottom: 2px solid transparent; :hover {{ background: {HOVER_BG}; }}")
    };
    format!(
        "padding: 8px 12px 6px 12px; font-size: 14px; white-space: nowrap; flex-shrink: 0; cursor: pointer; {look} \
         {NARROW} {{ padding: 12px 12px 10px 12px; font-size: 16px; }}"
    )
}

/// The categories as a row of tabs, the one with the index `chosen` marked. A click on an item - or Enter / Space on it focused - calls
/// `on_pick` with `data(index)`. A screen reader hears the items as tabs, the chosen one selected.
#[must_use]
pub fn category_list(
    id: &str,
    items: &[CategoryItem<'_>],
    chosen: usize,
    data: &dyn Fn(usize) -> RefAny,
    on_pick: CallbackType,
) -> Dom {
    let mut children = Vec::with_capacity(items.len());
    for item in items {
        let states = vec![if item.index == chosen {
            AccessibilityState::Selected
        } else {
            AccessibilityState::Unselected
        }];
        children.push(
            Dom::create_div()
                .with_id(item.id.as_str())
                .with_css(category_css(item.index == chosen))
                .with_child(text(label(item.name)))
                .with_accessibility_info(AccessibilityInfo {
                    states: AccessibilityStateVec::from_vec(states),
                    ..AccessibilityInfo::default()
                })
                .clickable_as(item.name, AccessibilityRole::PageTab, data(item.index), on_pick),
        );
    }
    column(&category_list_css(), children).with_id(id)
}

/// The options under the categories: they scroll, and hold `children` in one column that
/// does not shrink - a long category scrolls instead of squeezing its rows.
#[must_use]
pub fn options_pane(id: &str, children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: 0px; min-height: 0px; overflow-y: auto; \
             overflow-x: hidden;",
        )
        .with_child(column("flex-shrink: 0; min-width: 0px; padding: 8px 12px 16px 12px;", children))
}

/// A dialog button: `label`, `id` for scripts, `on_click` called with `data`; OK is the
/// primary (default) one.
#[must_use]
pub fn dialog_button(
    label_text: &str,
    primary: bool,
    id: &str,
    data: &RefAny,
    on_click: ButtonOnClickCallbackType,
) -> Dom {
    let button = Button::create(crate::l10n::label(label_text));
    let button = if primary {
        button.with_button_type(ButtonType::Primary)
    } else {
        button
    };
    // The minimum width is the button's own: the Button is inline-flex, so in a
    // wider wrapper it keeps its text's width (as in Chrome) and a short "OK"
    // would sit at the left of an empty slot, far from Cancel. The spacing
    // stays on a wrapper: a widget's own root keeps the properties it sets.
    Dom::create_div().with_css("margin-left: 8px;").with_child(
        button
            .with_on_click(data.clone(), on_click)
            .dom()
            .with_id(id)
            .with_css("min-width: 88px;"),
    )
}

/// The row under the options: `notice` on the left (a problem to tell, `None` = none), then
/// the buttons (OK, Cancel) on the right.
#[must_use]
pub fn dialog_buttons(id: &str, notice: Option<Dom>, buttons: Vec<Dom>) -> Dom {
    let mut row = Dom::create_div().with_id(id).with_css(
        "display: flex; flex-direction: row; align-items: center; padding: 10px; flex-shrink: 0;",
    );
    row.add_child(match notice {
        Some(notice) => Dom::create_div()
            .with_css(format!(
                "flex-grow: 1; min-width: 0px; padding-right: 12px; font-size: 12px; color: \
                 {QUIET_TEXT};"
            ))
            .with_child(notice),
        None => Dom::create_div().with_css("flex-grow: 1;"),
    });
    for button in buttons {
        row.add_child(button);
    }
    row
}

/// The page: the categories over the options, the buttons under them; `id` on its root.
#[must_use]
pub fn dialog(id: &str, categories: Dom, pane: Dom, buttons: Dom) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px; color: system:text;")
        .with_child(categories)
        .with_child(pane)
        .with_child(buttons)
}

#[cfg(test)]
#[path = "look_test.rs"]
mod look_test;
