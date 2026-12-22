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

/// The weight of the headings and of the small lines of words in a band: Calmet UI's Regular. The face has no bold, so a heavier weight
/// would be drawn as a synthesized one.
pub const HEADING_WEIGHT: u32 = 400;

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

/// Whether the lines of a band have a pencil: every band's do. The pencil stands IN FRONT of the text of a line that can be changed, on a
/// desktop and on a phone, so that it is clear at a glance that the text is editable; a tap on the text puts the caret in it as well.
#[must_use]
pub const fn band_has_pencils(_phone: bool, _touch_platform: bool) -> bool {
    true
}

/// The height of the band of a Home tab, in dp: every tab's band has it (`TAB_BAND_PX` of the ribbon).
pub const BAND_PX: u32 = 106;

/// The cell of one button of the quadrant in a compact band, in dp: the touch area. Material asks 48 dp and Apple 44 pt, so 48 keeps both.
pub const BAND_CELL_PX: u32 = 48;

/// The drawn button inside its cell, in dp: a little smaller than the cell, so that the four buttons stand apart and the engine's touch
/// hit-slop (`azul_layout::hit_slop`) still takes a finger anywhere in the 48 dp cell. At twice the text size the button grows with its icon
/// and the cell with it.
pub const BAND_FACE_PX: u32 = 40;

/// The glyph of a button of the quadrant, in dp.
pub const BAND_GLYPH_PX: u32 = 22;

/// The room of the quadrant of a compact band beside the text column, in dp: two cells wide and the gap to the text.
pub const BAND_QUADRANT_PX: u32 = 2 * BAND_CELL_PX + BAND_QUADRANT_GAP_PX;

/// The gap between the text column and the quadrant, in dp.
pub const BAND_QUADRANT_GAP_PX: u32 = 8;

/// The side padding of a compact band, in dp.
pub const BAND_SIDE_PX: u32 = 12;

/// The column of the icon in front of a line of the band (the pencil, the magnifier), in px, and the gap to the text after it. Every
/// line has the same column, so the first letters of the three lines stand under each other.
pub const BAND_ICON_COLUMN_PX: u32 = 30;
pub const BAND_ICON_GAP_PX: u32 = 6;

/// The width of the rail on a phone, in dp (azul's `RAIL_WIDTH_PHONE`): it stands under the band, beside the body, so the body is this much
/// narrower than the window and the band is not.
pub const PHONE_RAIL_PX: u32 = 48;

/// What a compact band leaves its text column when the band is `width` dp wide: the width, less the padding on both sides and the quadrant.
#[must_use]
pub const fn band_text_room(width: u32) -> u32 {
    width.saturating_sub(2 * BAND_SIDE_PX + BAND_QUADRANT_PX)
}

/// What a phone window `window` dp wide leaves the title: the band spans the window (the rail stands under it), 284 dp on a 412 dp phone.
#[must_use]
pub const fn phone_text_room(window: u32) -> u32 {
    band_text_room(window)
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

/// The face of the search line and of the hints: italic, under Flora Calmet UI and the stack of the apps, in the flat theme its own face
/// (`typeface::HINT_TEXT_CSS` says the same).
pub const SEARCH_FONT_CSS: &str =
    "font-style: italic; @theme(flora) { font-family: \"Calmet UI\", \"EB Garamond\", \"Hoefler Text\", Georgia, serif; }";

/// The sizes of the search line: the text 14 px on a desktop and 16 px on a phone, the line as tall as the band's third row (30 px, 40 px
/// on a phone, where the finger needs the room).
#[must_use]
pub const fn search_metrics(phone: bool) -> Metrics {
    if phone {
        Metrics { font_px: 16, min_height_px: 40, pencil_px: 0 }
    } else {
        Metrics { font_px: 14, min_height_px: 30, pencil_px: 0 }
    }
}

/// The CSS of the search line's field: a line of italic text on the band, no box, no border, no background, in the size of the
/// small line over the title. It keeps what a field needs (the caret's position, the text cursor, the growth).
#[must_use]
pub fn search_css(m: Metrics) -> String {
    // one line of text, 1.2 em tall: the room over it is half of what the line leaves of the field's height
    let pad_top = m.min_height_px.saturating_sub(m.font_px * 6 / 5) / 2;
    format!(
        "position: relative; cursor: text; box-sizing: border-box; min-height: {}px; min-width: 0px; flex-grow: 1; \
         background: transparent; border: none; padding: {pad_top}px 2px 0px 2px; line-height: 1.2; font-size: {}px; color: system:text; \
         {SEARCH_FONT_CSS}",
        m.min_height_px, m.font_px
    )
}

/// The arm of the small cross at the centre of the quadrant, in px, and its gold: the thin lines that tell the four buttons are one group
/// (`#d9b866`, the gold of the golden line under the band, at 80 percent). Each line is shaded as the golden line is: full gold at the
/// centre, fading out to its two ends ([`cross_arm_background`]).
pub const CROSS_ARM_PX: u32 = 12;
pub const CROSS_GOLD: &str = "rgba(217, 184, 102, 0.8)";

/// The background of one line of the cross, `to right` (the across line) or `to bottom` (the down line): clear at the ends, the gold
/// in the middle.
#[must_use]
pub fn cross_arm_background(direction: &str) -> String {
    format!("linear-gradient({direction}, rgba(217, 184, 102, 0) 0%, {CROSS_GOLD} 50%, rgba(217, 184, 102, 0) 100%)")
}

/// The CSS of the line's text. It replaces the widget's own, so it keeps what lets a long text scroll sideways on one line.
pub const LABEL_CSS: &str = "display: block; flex-grow: 0; position: relative; overflow-x: auto; overflow-y: hidden; \
                             scrollbar-width: none; white-space: pre;";

/// The navigation counter of line 1 of the band: where the person is, of how many, with the unit behind it and no spaces (`2:5pp` is
/// page 2 of 5). `current` counts from 1 (R-036).
#[must_use]
pub fn counter(current: usize, total: usize, unit: &str) -> String {
    format!("{current}:{total}{unit}")
}

/// A measure that follows the counter after one space (`220W` is 220 words).
#[must_use]
pub fn measure(count: usize, unit: &str) -> String {
    format!("{count}{unit}")
}

#[cfg(test)]
#[path = "edit_line_rules_test.rs"]
mod edit_line_rules_test;
