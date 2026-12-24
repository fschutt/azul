//! The board: work in columns, a card for each piece of it. One for every app that shows how far things are.
//!
//! On a desktop the columns stand beside each other, and a card is dragged onto another column. With more columns than the window has room
//! for, the board scrolls sideways. On a phone ONE column fills the screen: a switch over it names the columns (a drop-down when there are
//! more than [`SWITCH`]), and a swipe steps to the next one.
//!
//! The app builds what is on a card and hears everything; the board owns nothing.

use azul::{
    callbacks::{CallbackType, DropDownOnChoiceChangeCallbackType, SegmentedOnChangeCallbackType},
    dom::{AttributeType, TabIndex},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{Card, DropDown, Segmented},
};

/// As many columns a phone's switch has names for beside each other.
pub const SWITCH: usize = 4;

const BOARD: &str = "display: flex; flex-direction: row; align-items: stretch; flex-grow: 1; \
                     min-height: 0px; gap: 10px; padding: 4px 16px 12px 16px; overflow-x: auto;";
// Under flora (`@theme(flora)` after the flat values): a column is a leaf at flora's 5px, a selected card lies on the theme's selection.
const COLUMN: &str = "display: flex; flex-direction: column; flex-grow: 1; flex-basis: 0px; \
                      min-width: 160px; min-height: 0px; gap: 6px; padding: 8px; border-radius: \
                      8px; background: system:control-background; overflow-x: hidden; \
                      overflow-y: auto; @theme(flora) { border-radius: 5px; }";
const COLUMN_HEAD: &str = "display: flex; flex-direction: row; align-items: center; gap: 6px; \
                           flex-shrink: 0; padding: 0px 2px 4px 2px; user-select: none;";
const COLUMN_TITLE: &str = "font-size: 0.75rem; font-weight: bold; letter-spacing: 0.5px; min-width: 0px; overflow-wrap: anywhere;";
const COLUMN_COUNT: &str = "font-size: 0.75rem; color: system:secondary-text;";
const COLUMN_EMPTY: &str = "font-size: 0.75rem; color: system:tertiary-text; padding: 8px 2px; user-select: none;";
const CARD_BODY: &str = "display: flex; flex-direction: column; gap: 4px; min-width: 0px;";
/// The selected card has the selection's ground as a whole: a `Card` keeps its own colour, so what it holds goes out to its edges (its
/// padding is 12px, 14px in Flora).
const CARD_BODY_PICKED: &str = "display: flex; flex-direction: column; gap: 4px; min-width: 0px; margin: -12px; padding: 12px; \
                                border-radius: 7px; background: var(--az-accent-soft, #e1e6e1); @media \
                                (prefers-color-scheme: dark) { background: var(--az-accent-soft, #2f4c39); } @theme(flora) { \
                                margin: -14px; padding: 14px; border-radius: 4px; background: system:selection-background; }";
const PHONE_BOARD: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; gap: 8px; \
                           padding: 4px 12px 8px 12px;";
const PHONE_COLUMN: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; gap: 6px; \
                            padding: 8px; border-radius: 8px; background: system:control-background; \
                            overflow-x: hidden; overflow-y: auto; @theme(flora) { border-radius: 5px; }";

/// The title on a card.
pub const TITLE: &str = "font-size: 0.8125rem; min-width: 0px; overflow-wrap: anywhere;";
/// The title of something that is done.
pub const TITLE_DONE: &str = "font-size: 0.8125rem; min-width: 0px; overflow-wrap: anywhere; color: system:secondary-text; \
                              text-decoration: line-through;";
/// A line of small things on a card.
pub const LINE: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: \
                        center; gap: 6px; font-size: 0.6875rem; color: system:secondary-text;";

/// A column.
pub struct Column {
    /// Its id in the window.
    pub id: AzString,
    /// What it is called.
    pub title: String,
    /// What it says while it has no card.
    pub empty: AzString,
    /// Its cards ([`card`]).
    pub cards: Vec<Dom>,
    /// What the app hears a drop on the column with.
    pub data: RefAny,
}

/// How a phone's board steps from column to column.
pub struct Steps {
    /// The id of the switch.
    pub id: AzString,
    /// What the switch is for.
    pub name: AzString,
    /// The column that is shown.
    pub shown: usize,
    /// What the app hears all of these with.
    pub data: RefAny,
    /// A column was chosen in the switch.
    pub on_switch: SegmentedOnChangeCallbackType,
    /// A column was chosen in the drop-down.
    pub on_choice: DropDownOnChoiceChangeCallbackType,
    /// A swipe to the left: the column at the right.
    pub on_left: CallbackType,
    /// A swipe to the right: the column at the left.
    pub on_right: CallbackType,
}

fn head(column: &Column) -> Dom {
    Dom::create_div()
        .with_css(COLUMN_HEAD)
        .with_child(Dom::create_span_with_text(column.title.to_uppercase()).with_css(COLUMN_TITLE))
        .with_child(Dom::create_span_with_text(column.cards.len().to_string()).with_css(COLUMN_COUNT))
}

fn filled(column: Column, css: &str) -> Dom {
    let head = head(&column);
    let mut out = Dom::create_div()
        .with_id(column.id)
        .with_css(css)
        .with_accessibility_name(column.title.as_str())
        .with_child(head);
    if column.cards.is_empty() {
        out.add_child(Dom::create_span_with_text(column.empty).with_css(COLUMN_EMPTY));
    }
    for card in column.cards {
        out.add_child(card);
    }
    out
}

/// The board of a desktop. `on_drop` hears a drop on a column with the column's data.
#[must_use]
pub fn board(id: AzString, name: &str, columns: Vec<Column>, on_drop: CallbackType) -> Dom {
    let mut out = Dom::create_div().with_id(id).with_css(BOARD).with_accessibility_name(name);
    for column in columns {
        let data = column.data.clone();
        out.add_child(
            filled(column, COLUMN)
                .with_callback(EventFilter::Hover(HoverEventFilter::DragOver), data.clone(), on_drag_over)
                .with_callback(EventFilter::Hover(HoverEventFilter::Drop), data, on_drop),
        );
    }
    out
}

/// The board of a phone: the switch, and the column that is shown.
#[must_use]
pub fn phone_board(id: AzString, name: &str, columns: Vec<Column>, steps: Steps) -> Dom {
    let names: Vec<AzString> = columns.iter().map(|column| AzString::from(column.title.as_str())).collect();
    let shown = steps.shown.min(columns.len().saturating_sub(1));
    let names_of_all = StringVec::from_vec(names);
    let switch = if columns.len() <= SWITCH {
        Segmented::create(names_of_all)
            .with_selected_index(shown)
            .with_on_change(steps.data.clone(), steps.on_switch)
            .dom()
    } else {
        DropDown::create(names_of_all)
            .with_selected(shown)
            .with_on_choice_change(steps.data.clone(), steps.on_choice)
            .dom()
    };
    let mut out = Dom::create_div()
        .with_id(id)
        .with_css(PHONE_BOARD)
        .with_accessibility_name(name)
        .with_child(switch.with_id(steps.id).with_accessibility_name(steps.name));
    if let Some(column) = columns.into_iter().nth(shown) {
        out.add_child(filled(column, PHONE_COLUMN));
    }
    out.with_callback(EventFilter::Hover(HoverEventFilter::SwipeLeft), steps.data.clone(), steps.on_left)
        .with_callback(EventFilter::Hover(HoverEventFilter::SwipeRight), steps.data, steps.on_right)
}

/// A card with `lines` on it, one under the other. The app adds what it hears: a press, a long press, the start of a drag.
#[must_use]
pub fn card(id: AzString, class: AzString, name: &str, lines: Vec<Dom>, is_picked: bool) -> Dom {
    let mut body = Dom::create_div().with_css(if is_picked { CARD_BODY_PICKED } else { CARD_BODY });
    for line in lines {
        body.add_child(line);
    }
    Card::create(body)
        .dom()
        .with_id(id)
        .with_class(class)
        .with_css("flex-shrink: 0; cursor: pointer;")
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_name(name)
        .with_attribute(AttributeType::draggable(true))
}

/// The column that a step of `by` leads to from `current` among `len`: the first and the last one stop the swipe, the columns are no ring.
#[must_use]
pub fn step(current: usize, by: i32, len: usize) -> usize {
    let last = len.saturating_sub(1);
    let to = i64::try_from(current.min(last)).unwrap_or(0) + i64::from(by);
    usize::try_from(to.max(0)).unwrap_or(0).min(last)
}

extern "C" fn on_drag_over(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    Update::DoNothing
}

#[cfg(test)]
#[path = "board_test.rs"]
mod tests;
