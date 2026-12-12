//! The boxes of the popup: the list of completions and the card of a hover, set over the window at the caret (they
//! are children of the window's root, which is positioned). What they hold and where they stand is
//! [`crate::popup`]; the clicks on a row are answered here, the keys by [`crate::popup_ops`].

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole},
    prelude::*,
    str::String as AzString,
};
use azul_appkit::{
    l10n::{self, t_args, Arg},
    look::{SELECTED_BG, SELECTED_TEXT},
};

use crate::{
    app::AppState,
    commands, ids, popup,
    popup::{Anchor, Card, Item, List, Popup},
    popup_ops, ui,
};

/// The id of the list's box.
pub const LIST_ID: &str = "__azcode_popup-list";
/// The id of the card's box.
pub const CARD_ID: &str = "__azcode_popup-card";

/// The height of a row of the list, px: a finger's on a phone.
const ROW_PX: f32 = 22.0;
const PHONE_ROW_PX: f32 = 40.0;
/// The width of the list and of the card, px (a phone's are the window less a margin).
const LIST_WIDTH: f32 = 400.0;
const CARD_WIDTH: f32 = 480.0;
const MARGIN: f32 = 8.0;
/// The room kept under a box that stands under the line: the status bar's.
const RESERVE: f32 = 28.0;
/// The px a column of the card's text is wide, about (for guessing how far a line wraps).
const CARD_CELL: f32 = 7.0;
/// The px a line of the card is high.
const CARD_LINE_PX: f32 = 18.0;

/// The id of row `i`.
fn row_id(i: usize) -> AzString {
    AzString::from(format!("__azcode_popup-row-{i}"))
}

/// The popup over the window while one is shown for the file in front.
#[must_use]
pub fn overlay(app: &RefAny, st: &AppState) -> Option<Dom> {
    let shown = st.popup.shown.as_ref()?;
    if st.tabs.active().is_none_or(|d| d.ident != shown.ident()) {
        return None;
    }
    Some(match shown {
        Popup::List(list) => list_box(app, st, list),
        Popup::Card(card) => card_box(app, card),
    })
}

/// `width` px, less where the area is narrower (a phone).
fn wide(anchor: &Anchor, width: f32) -> f32 {
    width.min((anchor.area_width - 2.0 * MARGIN).max(160.0))
}

/// The `left` and `top` or `bottom` of a box of `width` and `height` px at `anchor`.
fn place(anchor: &Anchor, width: f32, height: f32) -> String {
    let left = popup::horizontal_place(anchor, width);
    let (v, below) = popup::vertical_place(anchor, height, RESERVE);
    format!("left: {left}px; {}: {v}px;", if below { "top" } else { "bottom" })
}

const SURFACE: &str = "position: absolute; display: flex; flex-direction: column; box-sizing: border-box; \
     background: system:window-background; color: system:text; border: 1px solid rgba(128, 128, 128, 0.45); \
     border-radius: 4px; box-shadow: 0px 4px 14px rgba(0, 0, 0, 0.35);";

fn list_box(app: &RefAny, st: &AppState, list: &List) -> Dom {
    let row = if st.compact { PHONE_ROW_PX } else { ROW_PX };
    let width = wide(&list.anchor, LIST_WIDTH);
    let height = list.visible() as f32 * row + 2.0;
    let mut dom = Dom::create_div()
        .with_id(AzString::from(LIST_ID))
        .with_css(format!("{SURFACE} {} width: {width}px; max-height: {height}px; overflow-y: auto;", place(&list.anchor, width, height)))
        .with_accessibility_info(AccessibilityInfo::named(l10n::label("azcode-popup-completions"), AccessibilityRole::List));
    for (i, item) in list.items.iter().enumerate() {
        dom.add_child(row_of(app, item, i, i == list.selected, row));
    }
    dom
}

/// What a click on a row acts on.
struct RowRef {
    app: RefAny,
    index: usize,
}

fn row_of(app: &RefAny, item: &Item, index: usize, selected: bool, height: f32) -> Dom {
    let colours = if selected { format!("background: {SELECTED_BG}; color: {SELECTED_TEXT};") } else { String::new() };
    let mut name = item.label.clone();
    if !item.container.is_empty() {
        name = format!("{name}, {}", item.container);
    }
    let mut row = ui::clickable(
        row_id(index),
        &format!(
            "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; height: {height}px; padding: 0px 8px; \
             font-size: 13px; white-space: nowrap; overflow: hidden; cursor: pointer; {colours}"
        ),
        &name,
        AccessibilityRole::ListItem,
        RefAny::new(RowRef { app: app.clone(), index }),
        on_row,
    )
    .with_child(Dom::create_icon(item.icon).with_css("font-size: 15px; padding-right: 8px; flex-shrink: 0; opacity: 0.85;"))
    .with_child(ui::label(&item.label, "flex-shrink: 0; font-family: monospace;"));
    if !item.container.is_empty() {
        row.add_child(ui::label(&item.container, "flex-shrink: 0; padding-left: 10px; font-size: 12px; opacity: 0.65;"));
    }
    if !item.detail.is_empty() {
        row.add_child(ui::label(&item.detail, "min-width: 0px; padding-left: 12px; font-size: 12px; opacity: 0.65; font-family: monospace; overflow: hidden;"));
    }
    row
}

extern "C" fn on_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<RowRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    ui::with_state(&mut app, &mut info, |st, info, _| popup_ops::accept(st, info, Some(index)))
}

/// What a tap on the card acts on.
struct CardRef {
    app: RefAny,
}

/// A tap on the card puts it away: a phone has no pointer to move off it.
extern "C" fn on_card(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<CardRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    ui::with_state(&mut app, &mut info, |st, info, _| {
        st.popup.dismiss();
        commands::focus_soon(info, ids::EDITOR.as_str());
    })
}

fn card_box(app: &RefAny, card: &Card) -> Dom {
    let width = wide(&card.anchor, CARD_WIDTH);
    let columns = ((width - 24.0) / CARD_CELL) as usize;
    let height = card.lines_estimate(columns) as f32 * CARD_LINE_PX + 20.0;
    let mut dom = Dom::create_div()
        .with_id(AzString::from(CARD_ID))
        .with_css(format!(
            "{SURFACE} {} width: {width}px; max-height: {}px; overflow: hidden; padding: 8px 12px; font-size: 13px;",
            place(&card.anchor, width, height),
            (card.anchor.area_height * 0.5).max(120.0)
        ))
        .with_accessibility_info(AccessibilityInfo::named(l10n::label("azcode-popup-documentation"), AccessibilityRole::Tooltip))
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseUp), RefAny::new(CardRef { app: app.clone() }), on_card);
    let mut head = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-shrink: 0; padding-bottom: 4px;")
        .with_child(Dom::create_icon(card.icon).with_css("font-size: 15px; padding-right: 8px; flex-shrink: 0; opacity: 0.85;"))
        .with_child(ui::label(&card.name, "font-weight: bold; font-family: monospace;"));
    if !card.container.is_empty() {
        head.add_child(ui::label(&card.container, "padding-left: 10px; font-size: 12px; opacity: 0.65;"));
    }
    dom.add_child(head);
    dom.add_child(ui::label(
        &card.signature,
        "flex-shrink: 0; font-family: monospace; font-size: 12px; white-space: normal; padding: 4px 6px; background: rgba(128, 128, 128, 0.14); border-radius: 3px;",
    ));
    for line in &card.doc {
        let css = if line.is_empty() { "flex-shrink: 0; height: 6px;" } else { "flex-shrink: 0; white-space: normal; padding-top: 2px;" };
        dom.add_child(if line.is_empty() { Dom::create_div().with_css(css) } else { ui::label(line, css) });
    }
    dom.add_child(ui::label(
        &t_args("azcode-popup-defined", &[("place", Arg::from(card.place.clone()))]),
        "flex-shrink: 0; padding-top: 6px; font-size: 11px; opacity: 0.6;",
    ));
    dom
}
