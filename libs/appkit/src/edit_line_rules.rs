//! The rules of the edit line that need no engine (plain Rust, tested without libazul): the sizes of its three
//! forms and the CSS of its two parts. `crate::edit_line` (feature `azul`) builds the widget from them.

/// How big the line reads. Small is a caption (an address, a path), medium a name, big the thing the band is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditLineSize {
    Small,
    Medium,
    Big,
}

/// The pixel sizes of one form of the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    /// The font size of the text.
    pub font_px: u32,
    /// The least height of the line, so that a finger can take it.
    pub min_height_px: u32,
    /// The size of the pencil beside the text.
    pub pencil_px: u32,
}

/// The sizes of a line on a phone or elsewhere. A phone's are larger, as the rest of its chrome is.
#[must_use]
pub const fn metrics(size: EditLineSize, phone: bool) -> Metrics {
    let (font_px, min_height_px, pencil_px) = match (size, phone) {
        (EditLineSize::Small, true) => (20, 24, 18),
        (EditLineSize::Medium, true) => (28, 34, 22),
        (EditLineSize::Big, true) => (30, 38, 26),
        (EditLineSize::Small, false) => (13, 20, 14),
        (EditLineSize::Medium, false) => (20, 28, 18),
        (EditLineSize::Big, false) => (26, 34, 22),
    };
    Metrics { font_px, min_height_px, pencil_px }
}

/// The CSS of the line's container. It replaces the widget's own container style, so it keeps what a field needs (the position the
/// caret is painted in, the text cursor, the box sizing, the growth) and leaves out its face: no box, no border, no background.
#[must_use]
pub fn container_css(m: Metrics, monospace: bool, accent: bool, weight: u32) -> String {
    let family = if monospace { " font-family: monospace;" } else { "" };
    let color = if accent { "system:accent" } else { "system:text" };
    format!(
        "position: relative; cursor: text; box-sizing: border-box; min-height: {}px; min-width: 0px; flex-grow: 1; \
         background: transparent; border: none; padding: 0px 2px; font-size: {}px; font-weight: {weight}; color: {color};{family}",
        m.min_height_px, m.font_px
    )
}

/// How many buttons the grid of a band holds: two by two.
pub const GRID_BUTTONS: usize = 4;

/// Whether a band is the compact form: the text column (the lines and the bar) beside the quadrant of four buttons, over the band's whole height.
/// A phone's form and a touch platform have it; a desktop's band keeps the lines over the buttons and the bar under them all.
#[must_use]
pub const fn band_is_compact(phone: bool, touch_platform: bool) -> bool {
    phone || touch_platform
}

/// Whether the lines of a band have a pencil: a desktop's do. A phone's and a touch platform's do not: the pencil is a button of 18 px that no
/// finger takes, and a tap on the text of a line puts the caret in it, as in any field.
#[must_use]
pub const fn band_has_pencils(phone: bool, touch_platform: bool) -> bool {
    !band_is_compact(phone, touch_platform)
}

/// The height of the band of a Home tab, in dp: every tab's band has it (`TAB_BAND_PX` of the ribbon).
pub const BAND_PX: u32 = 106;

/// The cell of one button of the quadrant in a compact band, in dp: the touch area. Material asks 48 dp and Apple 44 pt, so 48 keeps both.
pub const BAND_CELL_PX: u32 = 48;

/// The drawn button inside its cell, in dp: a little smaller than the cell, so that the four buttons stand apart and the engine's touch
/// hit-slop (`azul_layout::hit_slop`) still takes a finger anywhere in the 48 dp cell. At twice the text size the button grows with its icon
/// and the cell with it.
pub const BAND_FACE_PX: u32 = 40;

/// The room of the quadrant of a compact band beside the text column, in dp: two cells wide and the gap to the text.
pub const BAND_QUADRANT_PX: u32 = 2 * BAND_CELL_PX + BAND_QUADRANT_GAP_PX;

/// The gap between the text column and the quadrant, in dp.
pub const BAND_QUADRANT_GAP_PX: u32 = 8;

/// The side padding of a compact band, in dp.
pub const BAND_SIDE_PX: u32 = 12;

/// The width of the rail on a phone, in dp (azul's `RAIL_WIDTH_PHONE`): it stands left of the band, so the band is this much narrower than
/// the window.
pub const PHONE_RAIL_PX: u32 = 29;

/// What a compact band leaves its text column when the band is `width` dp wide: the width, less the padding on both sides and the quadrant.
#[must_use]
pub const fn band_text_room(width: u32) -> u32 {
    width.saturating_sub(2 * BAND_SIDE_PX + BAND_QUADRANT_PX)
}

/// What a phone window `window` dp wide leaves the title: the band is the window less the rail, 255 dp on a 412 dp phone (not the 280 dp of
/// the picture, which left the rail out).
#[must_use]
pub const fn phone_text_room(window: u32) -> u32 {
    band_text_room(window.saturating_sub(PHONE_RAIL_PX))
}

/// The height of the quadrant of a compact band, in dp: two cells.
pub const BAND_QUADRANT_HEIGHT_PX: u32 = 2 * BAND_CELL_PX;

/// The height of the search bar of a phone's band, in dp (`command_bar`'s least height on a phone).
pub const BAND_SEARCH_PX: u32 = 40;

/// The line height of a title that wraps, in percent of its font: tight enough that two lines and the search bar fit the band.
pub const TITLE_LINE_HEIGHT_PERCENT: u32 = 115;

/// How many lines the title of a compact band may take before it ends in an ellipsis: two (it wraps like text in a text area). With a small
/// line over it (`has_context`: a first name over the last name, a folder over a mail's title) it keeps one, so that the lines and the
/// search bar still fit the band ([`text_column_px`]).
#[must_use]
pub const fn title_lines(has_context: bool) -> u32 {
    if has_context {
        1
    } else {
        2
    }
}

/// The height of `lines` lines of a title set in `font_px`, in dp (rounded up).
#[must_use]
pub const fn title_height_px(font_px: u32, lines: u32) -> u32 {
    (font_px * TITLE_LINE_HEIGHT_PERCENT * lines).div_ceil(100)
}

/// The height the text column of a compact band takes at the most, in dp: the small line (when there is one), the title at its most lines,
/// and the search bar. It has to be within [`BAND_PX`].
#[must_use]
pub const fn text_column_px(has_context: bool) -> u32 {
    let context = if has_context { metrics(EditLineSize::Small, false).min_height_px } else { 0 };
    context + title_height_px(metrics(EditLineSize::Big, false).font_px, title_lines(has_context)) + BAND_SEARCH_PX
}

/// Where `n` commands of a band go: up to four, each in its own slot of the quadrant; more than four, three in their slots and the rest
/// in the menu that is the fourth slot ([`BandSlots`]).
#[must_use]
pub const fn band_slots(n: usize) -> BandSlots {
    if n <= GRID_BUTTONS {
        BandSlots { direct: n, in_menu: 0 }
    } else {
        BandSlots { direct: GRID_BUTTONS - 1, in_menu: n - (GRID_BUTTONS - 1) }
    }
}

/// How the commands of a band are shared between its slots ([`band_slots`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BandSlots {
    /// Commands that have a slot of their own, from the first slot on.
    pub direct: usize,
    /// Commands in the menu, which takes the fourth slot (the bottom right of the quadrant). `0` when no menu is needed.
    pub in_menu: usize,
}

/// The slot of the quadrant that holds the menu when there is one, counted from 0 in the order top left, top right, bottom left, bottom
/// right: the bottom right. A menu of commands that are mostly settings has a gear for its icon, otherwise "more".
pub const MENU_SLOT: usize = GRID_BUTTONS - 1;

/// How many of `n` buttons the grid shows. The rest is left out, whatever an app hands in.
#[must_use]
pub const fn grid_cells(n: usize) -> usize {
    if n < GRID_BUTTONS {
        n
    } else {
        GRID_BUTTONS
    }
}

/// The CSS of the line's text. It replaces the widget's own, so it keeps what lets a long text scroll sideways on one line.
pub const LABEL_CSS: &str = "display: block; flex-grow: 0; position: relative; overflow-x: auto; overflow-y: hidden; \
                             scrollbar-width: none; white-space: pre;";

#[cfg(test)]
#[path = "edit_line_rules_test.rs"]
mod edit_line_rules_test;
