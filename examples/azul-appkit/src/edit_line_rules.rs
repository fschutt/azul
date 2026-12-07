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

/// Whether a band keeps its four buttons in ONE row and leaves out the pencils of its lines: on a phone's form and on a touch platform. A
/// button is 48 dp (Android) or 44 pt (iOS) tall at the least there, and two rows of buttons or two lines with a pencil, with the search
/// bar under them, are more than the 106 px of the band hold (on the Pixel 8 emulator the second row lay over the bar). A tap on the text
/// of a line puts the caret in it, as in any field: the pencil is for a pointer.
#[must_use]
pub const fn band_in_one_row(phone: bool, touch_platform: bool) -> bool {
    phone || touch_platform
}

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
