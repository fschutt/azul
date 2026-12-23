//! The cell styles in the window: the chips of the Home tab's Styles group (Text, Number, Money, Percent, Date, Heading, Total, in two
//! rows of four, the style of the cell under the cursor lit, and "All styles" in the eighth place) and the drawer of all styles that
//! item opens (azul's `Preview` at the right of the grid, the pane that opens on demand): one style per 40 px row, each name set in its
//! own look. A chip or a row sets the style on the selected cells (`Action::ApplyStyle`, the styles of `cell_styles`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
    str::String as AzString,
};
use azul_appkit::{edit_line::plain_toggle, l10n::label};

use crate::{
    action_ref,
    cell_styles::{self, CHIPS, NAMES, SAMPLES},
    ids, on_action, Action, AppState,
};

/// A chip is at least this wide and this tall, px; a longer word widens it.
pub(crate) const CHIP_W: u32 = 44;
pub(crate) const CHIP_H: u32 = 28;

/// The style of a chip: no tile; the lit one in the accent with a 2 px accent line under it, the others in the secondary ink that the
/// pointer turns into the text's.
#[must_use]
pub(crate) fn chip_css(lit: bool) -> String {
    let (ink, line) = if lit { ("system:accent", "system:accent") } else { ("system:secondary-text", "transparent") };
    format!(
        "display: flex; align-items: center; justify-content: center; box-sizing: border-box; height: {CHIP_H}px; min-width: {CHIP_W}px; \
         flex-shrink: 0; margin: 0px; padding: 0px 8px; background: transparent; border: none; border-bottom: 2px solid {line}; \
         border-radius: 0px; color: {ink}; font-size: 13px; :hover {{ color: system:text; }}"
    )
}

/// One chip: the short name of a style, the style of the cursor's cell (`lit`) marked.
fn chip(app: &RefAny, index: usize, lit: bool) -> Dom {
    plain_toggle(
        &chip_css(lit),
        label(NAMES[index]),
        Some(lit),
        action_ref(app, Action::ApplyStyle(index)),
        on_action as ButtonOnClickCallbackType,
        vec![Dom::create_span_with_text(label(NAMES[index]))],
    )
}

/// The eighth place: "All styles", the glyph that opens the drawer.
fn all_styles(app: &RefAny) -> Dom {
    plain_toggle(
        &format!("{} color: system:secondary-text;", chip_css(false)),
        label("azsheets-all-styles"),
        None,
        action_ref(app, Action::AllStyles),
        on_action as ButtonOnClickCallbackType,
        vec![Dom::create_icon(AzString::from("expand_more")).with_css("font-size: 18px;")],
    )
}

/// The chips of the Styles group: two rows of four, the seven styles and then "All styles". A column of the grid is two cells, so a long
/// word widens its column and not one row. `lit` is the style of the cell under the cursor.
#[must_use]
pub(crate) fn chips(app: &RefAny, lit: Option<usize>) -> Dom {
    let mut grid = Dom::create_div()
        .with_id(ids::STYLE_CHIPS)
        .with_css("display: flex; flex-direction: row; align-items: stretch; margin: 0px 4px;");
    for first in 0..4 {
        let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; justify-content: center; align-items: stretch;");
        for index in [first, first + 4] {
            column.add_child(if index < CHIPS { chip(app, index, lit == Some(index)) } else { all_styles(app) });
        }
        grid.add_child(column);
    }
    grid
}

/// The look a row of the drawer sets its name in: the weight, the size (never past 20 px) and the colors of the style.
#[must_use]
pub(crate) const fn look_css(index: usize) -> &'static str {
    match index {
        5 => "font-size: 15px; font-weight: bold;",
        6 => "font-weight: bold;",
        7 => "color: #006100; background: #C6EFCE; padding: 2px 8px; border-radius: 3px;",
        8 => "color: #9C0006; background: #FFC7CE; padding: 2px 8px; border-radius: 3px;",
        _ => "",
    }
}

/// The style of a row of the drawer: the name at the left, a sample of its format at the right; the row of the cursor's style on the
/// selection's ground.
#[must_use]
pub(crate) fn row_css(height: u32, lit: bool) -> String {
    let ground = if lit { "background: system:selection-background-inactive;" } else { "background: transparent;" };
    format!(
        "display: flex; flex-direction: row; align-items: center; justify-content: space-between; box-sizing: border-box; \
         height: {height}px; min-height: {height}px; padding: 0px 16px; margin: 0px; border: none; border-radius: 0px; \
         color: system:text; border-bottom: 1px solid system:separator; {ground} :hover {{ background: rgba(127, 127, 127, 0.14); }}"
    )
}

/// The body of the drawer of all styles: one row per style, the style of the cursor's cell marked.
#[must_use]
pub(crate) fn drawer(s: &AppState, app: &RefAny) -> Dom {
    let lit = cell_styles::lit(&s.active_style());
    let height = azul_appkit::drawer::row_px(s.phone);
    let mut content = Dom::create_div()
        .with_id(ids::SIDE_PANEL)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; padding: 4px 0px 12px 0px; overflow-y: auto;");
    for (index, name) in NAMES.iter().enumerate() {
        let mut children = vec![Dom::create_span_with_text(label(name)).with_css(look_css(index))];
        if !SAMPLES[index].is_empty() {
            let sample = if s.cache.snapshot.decimal_comma { crate::csv_tsv::swapped(SAMPLES[index], '.') } else { None };
            children.push(Dom::create_span_with_text(AzString::from(sample.as_deref().unwrap_or(SAMPLES[index]))).with_css("color: system:secondary-text; font-size: 13px;"));
        }
        content.add_child(plain_toggle(
            &row_css(height, lit == Some(index)),
            label(name),
            Some(lit == Some(index)),
            action_ref(app, Action::ApplyStyle(index)),
            on_action as ButtonOnClickCallbackType,
            children,
        ));
    }
    content
}

#[cfg(test)]
#[path = "ui_styles_test.rs"]
mod ui_styles_test;
