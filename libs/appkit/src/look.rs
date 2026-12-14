//! The look of the settings page (feature `look`): Outlook 2010's Options dialog in pieces -
//! the category list on the left, the header line, the sections (a band, the rows indented
//! under it), OK / Cancel under both. The kit's page (`ui::settings_page`) is built from them,
//! and so is the settings screen of an app that cannot take the kit's `azul` feature (AzMeet
//! links azul statically on android / ios; `look` names no link mode).
//!
//! ```text
//! +--------------+---------------------------------------------------+
//! | Devices      | (icon) General options for working with AzMeet.   |  header_line
//! |--------------|                                                   |
//! |##General#####| Appearance                                        |  section: band
//! | Shortcuts    |    Theme      [ Flat | Flora ]                    |           rows
//! |--------------|                                                   |
//! | About        |                                                   |
//! +--------------+---------------------------------------------------+
//!                                                      [ OK ] [ Cancel ]  dialog_buttons
//! ```
//!
//! The colours are the theme's (`system:` colours), named here so a palette - Office 2010's
//! silver and orange, or any other - can be swapped in without touching a page. Under flora
//! (`@theme(flora)` blocks, after the flat values) the dialog is flora's: the two panes are
//! leaves (`system:window-background`, flora's `--fl-sur`) on the desk, a section's band is
//! flora's label (`.fl-label`: capitals in the label ink over a hairline, no fill), the
//! header's glyph is brass and the category items take the house radius.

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

/// The dialog's own surface: around the two panes and under OK / Cancel.
pub const DIALOG_BG: &str = "system:window-background";
/// The category list's and the options pane's surface (Outlook's white panes).
pub const PANE_BG: &str = "system:control-background";
/// The frame of the two panes, and the rules between the groups of categories.
pub const PANE_EDGE: &str = "system:separator";
/// The selected category (Outlook 2010: the orange bar).
pub const SELECTED_BG: &str = "system:selection-background";
/// The selected category's text.
pub const SELECTED_TEXT: &str = "system:selection-text";
/// A category under the pointer.
pub const HOVER_BG: &str = "system:selection-background-inactive";
/// A section's band (Outlook's grey "User Interface options" bar over the rows).
pub const BAND_BG: &str = "system:window-background";
/// The header line's text ("General options for working with AzNotes.") and a row's note.
pub const QUIET_TEXT: &str = "system:secondary-text";
/// The header line's icon.
pub const HEADER_ICON: &str = "system:accent";
/// The least width of the category list: it is as wide as its longest name needs (the names grow with the system's text size, a fixed
/// width cut 'Navigation' to 'Navigati' at twice the size) up to 45 % of the dialog.
pub const CATEGORY_WIDTH: &str = "180px";
/// The window width below which the settings dialog stacks: the categories on top as a row that wraps, the options pane under them
/// across the window, each row's label over its control (a 360 dp phone has no room for a list beside a pane, and a segmented
/// control of four choices does not fit in what is left of it).
pub const NARROW: &str = "@media (max-width: 599px)";
/// The width below which a window is narrow ([`NARROW`]'s other half, for the code that chooses what to build).
pub const NARROW_WIDTH: f32 = 600.0;

/// Whether a window `width` px wide is narrow: the settings dialog stacks. A width that is not a number is narrow (the layout that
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
             min-width: 0px; {NARROW} {{ flex-direction: column; align-items: flex-start; }}"
        ))
        .with_child(
            Dom::create_div()
                .with_css(format!(
                    "width: {LABEL_WIDTH}; flex-shrink: 1; min-width: 72px; padding-right: 8px; \
                     font-size: 13px; {NARROW} {{ width: auto; padding-bottom: 2px; }}"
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
                .with_css("padding: 6px 4px 4px 20px; min-width: 0px;")
                .with_child(content),
        ],
    )
}

/// The line over a category's sections: a big icon (a name of azul's icon set) and what the
/// category is for ("General options for working with AzNotes."), `line` (its words, a span).
#[must_use]
pub fn header_line(id: &str, icon: &str, line: Dom) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css(
            "display: flex; flex-direction: row; align-items: center; padding: 2px 0px 6px \
             0px; flex-shrink: 0;",
        )
        .with_child(Dom::create_icon(icon).with_css(format!(
            "font-size: 32px; color: {HEADER_ICON}; margin-right: 12px; flex-shrink: 0; \
             @theme(flora) {{ color: system:link; }}"
        )))
        .with_child(
            Dom::create_div()
                .with_css(format!(
                    "flex-grow: 1; min-width: 0px; font-size: 15px; color: {QUIET_TEXT};"
                ))
                .with_child(line),
        )
}

/// One category of the list.
pub struct CategoryItem<'a> {
    /// Its name in the list: a key or plain words ([`label`]).
    pub name: &'a str,
    /// Its DOM id, for scripts.
    pub id: String,
    /// A rule above it: it starts a group (Outlook's "Customize Ribbon", "Add-Ins").
    pub rule_before: bool,
}

/// The category list's style: at least [`CATEGORY_WIDTH`] wide, as wide as its longest name needs up to 45 % of the dialog; in a narrow
/// window ([`NARROW`]) the row of the stacked form.
fn category_list_css() -> String {
    format!(
        "width: auto; min-width: {CATEGORY_WIDTH}; max-width: 45%; flex-shrink: 0; min-height: 0px; \
         padding: 4px 0px; background: {PANE_BG}; border: 1px solid {PANE_EDGE}; \
         overflow-y: auto; overflow-x: hidden; @theme(flora) {{ background: \
         system:window-background; }} {NARROW} {{ width: auto; min-width: 0px; max-width: 100%; flex-shrink: 0; \
         flex-direction: row; flex-wrap: wrap; }}"
    )
}

/// The category list: `items` top to bottom, the `chosen` one on the selection's colour. A
/// click on an item - or Enter / Space on it focused - calls `on_pick` with `data(index)`. A
/// screen reader hears the items as tabs, the chosen one selected.
#[must_use]
pub fn category_list(
    id: &str,
    items: &[CategoryItem<'_>],
    chosen: usize,
    data: &dyn Fn(usize) -> RefAny,
    on_pick: CallbackType,
) -> Dom {
    let item_css = "padding: 6px 12px; margin: 1px 4px; font-size: 13px; border-radius: 2px; \
                    cursor: pointer; flex-shrink: 0; @theme(flora) { border-radius: 3px; }";
    let mut children = Vec::with_capacity(items.len() + 2);
    for (index, item) in items.iter().enumerate() {
        if item.rule_before {
            // (a divider between the groups of a list; in the wrapping row of a narrow window it is not drawn)
            children.push(Dom::create_div().with_css(format!(
                "height: 1px; margin: 5px 8px; background: {PANE_EDGE}; flex-shrink: 0; {NARROW} {{ display: none; }}"
            )));
        }
        let css = if index == chosen {
            format!("{item_css} background: {SELECTED_BG}; color: {SELECTED_TEXT};")
        } else {
            format!("{item_css} color: system:text; :hover {{ background: {HOVER_BG}; }}")
        };
        // A category switches the pane beside the list, as a tab does; the shown one says so.
        let mut item_dom = Dom::create_div()
            .with_id(item.id.as_str())
            .with_css(css)
            .with_child(text(label(item.name)));
        // The other categories are told as not selected.
        let states = vec![if index == chosen {
            AccessibilityState::Selected
        } else {
            AccessibilityState::Unselected
        }];
        item_dom = item_dom.with_accessibility_info(AccessibilityInfo {
            states: AccessibilityStateVec::from_vec(states),
            ..AccessibilityInfo::default()
        });
        children.push(item_dom.clickable_as(
            item.name,
            AccessibilityRole::PageTab,
            data(index),
            on_pick,
        ));
    }
    column(&category_list_css(), children).with_id(id)
}

/// The options pane right of the list: it scrolls, and holds `children` in one column that
/// does not shrink - a long category scrolls instead of squeezing its rows.
#[must_use]
pub fn options_pane(id: &str, children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css(format!(
            "display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: \
             0px; min-height: 0px; margin-left: 8px; background: {PANE_BG}; border: 1px solid \
             {PANE_EDGE}; overflow-y: auto; overflow-x: hidden; @theme(flora) {{ background: \
             system:window-background; }} {NARROW} {{ margin-left: 0px; margin-top: 8px; }}"
        ))
        .with_child(column(
            "flex-shrink: 0; min-width: 0px; padding: 12px 18px 18px 18px;",
            children,
        ))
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

/// The row under the panes: `notice` on the left (a problem to tell, `None` = none), then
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

/// The dialog: the category list beside the options pane, over the buttons, on the dialog's
/// surface; `id` on its root.
#[must_use]
pub fn dialog(id: &str, categories: Dom, pane: Dom, buttons: Dom) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css(format!(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: \
             0px; background: {DIALOG_BG}; color: system:text; @theme(flora) {{ background: \
             system:under-page-background; }}"
        ))
        .with_child(
            Dom::create_div()
                .with_css(format!(
                    "display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; \
                     min-width: 0px; padding: 10px 10px 0px 10px; {NARROW} {{ flex-direction: column; }}"
                ))
                .with_child(categories)
                .with_child(pane),
        )
        .with_child(buttons)
}

#[cfg(test)]
#[path = "look_test.rs"]
mod look_test;
