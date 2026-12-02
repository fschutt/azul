//! The widths the window needs in px, as plain arithmetic.
//!
//! The table's HEIGHT is never computed here: azul's DataTable holds a `VirtualView` that renders
//! its rows into the box the layout gives it, whatever the chrome around it is at the system's text
//! size (the ribbon, the status line, the Preview's pane, the keyboard). What the window still
//! needs is a WIDTH: the columns of a phone's table are set to fill it, and a chart is as wide as
//! its pane (azul's Chart takes a size in px). The window knows what it is made of - the family's
//! sidebar at the left, the Preview docked at the right of the table (a desktop), the phone's rail
//! - and the numbers are the widgets' own (the 18 px rail, the Preview's default width); the result
//! errs SMALL by a few px, never wide.

/// The width of a phone's rail, which stands beside the whole main region under the tab row.
pub const RAIL: f32 = 18.0;

/// The width of the Preview docked at the right (a desktop) until the user drags it: the widget's
/// own default (`PREVIEW_WIDTH_DEFAULT`).
pub const PREVIEW_WIDTH: f32 = 320.0;

/// The most a pane is ever taken to be wide, px: the cap of an input that is no size (never a
/// crash, never a chart of millions of px).
pub const MAX_PX: f32 = 16_384.0;

/// The least, px: a window not measured yet still lays a table and a chart out.
pub const MIN_WIDTH: f32 = 200.0;

/// What the window is made of beside the page's pane, as far as its width goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    /// The root's width, px: the window less the system's bars (`Insets::root_size`).
    pub root_width: f32,
    /// Whether the window is a phone's.
    pub phone: bool,
    /// How wide the sidebar's column is beside the main region (a desktop's expanded sidebar or
    /// its rail); 0 where it stands over the region (a phone's rail has its own inset) or pushes it
    /// aside (a phone's open drawer).
    pub sidebar: f32,
    /// The Preview's width docked at the right (a desktop); 0 for no Preview, and on a phone, where
    /// its pane lies under the table.
    pub preview: f32,
}

/// The least and the most the window follows the system's text size by (the engine's own bounds:
/// a scale outside them is capped there, with a diagnostic).
pub const SCALE_MIN: f32 = 0.5;
/// See [`SCALE_MIN`].
pub const SCALE_MAX: f32 = 4.0;

/// The text scale the window lays out under: what the system reported, within [`SCALE_MIN`] and
/// [`SCALE_MAX`]; 1.0 where it reported nothing or something that is no scale.
///
/// The engine multiplies every font size by it once (`px`, `em` and `rem` follow) and leaves a box
/// sized in `px` alone. The DataTable is virtualised in whole `px` rows, so the window hands it
/// the factor (`DataTable::with_text_scale`) and the table makes its rows, header and columns as
/// large as the text needs; the window itself needs it for the widths it fills.
#[must_use]
pub fn text_scale_of(reported: Option<f32>) -> f32 {
    match reported {
        Some(scale) if scale.is_finite() && scale > 0.0 => scale.clamp(SCALE_MIN, SCALE_MAX),
        _ => 1.0,
    }
}

/// A size that is a number of px: finite and positive, held to [`MAX_PX`]; anything else is 0.
#[must_use]
pub fn clean(px: f32) -> f32 {
    if px.is_finite() && px > 0.0 {
        px.min(MAX_PX)
    } else {
        0.0
    }
}

/// The width of the page's pane (the table, a chart): the root less the sidebar's column and, on a
/// phone, the rail beside it, or, on a desktop, the Preview at the right; less the frame's
/// hairlines (2 px at each side). Never under [`MIN_WIDTH`].
#[must_use]
pub fn pane_width(room: &Room) -> f32 {
    let mut width = clean(room.root_width) - clean(room.sidebar);
    if room.phone {
        width -= RAIL;
    } else {
        width -= clean(room.preview);
    }
    (width - 4.0).max(MIN_WIDTH)
}

#[cfg(test)]
#[path = "metrics_test.rs"]
mod metrics_test;
