//! The widths the window needs in px, as plain arithmetic.
//!
//! The table's HEIGHT is never computed here: azul's DataTable holds a `VirtualView` that renders
//! its rows into the box the layout gives it, whatever the chrome around it is at the system's text
//! size (the ribbon, the status line, the Preview's pane, the keyboard). What the window still
//! needs is a WIDTH: the columns of a phone's table are set to fill it, and a chart is as wide as
//! its pane (azul's Chart takes a size in px). The kit's window shell says how wide the main
//! region is (the window less the pads and the sidebar's column); the Preview docked at the right
//! (a desktop) and the phone's rail come off it, and the result errs SMALL by a few px, never wide.

/// The width of the Preview docked at the right (a desktop) until the user drags it: the widget's
/// own default (`PREVIEW_WIDTH_DEFAULT`).
pub const PREVIEW_WIDTH: f32 = 320.0;

/// The most a pane is ever taken to be wide, px: the cap of an input that is no size (never a
/// crash, never a chart of millions of px).
pub const MAX_PX: f32 = 16_384.0;

/// The least, px: a window not measured yet still lays a table and a chart out.
pub const MIN_WIDTH: f32 = 200.0;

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

/// How wide the Preview is where it is docked at the right: what the user dragged it to (`dragged`
/// px, 0 for not dragged), else the widget's default. 0 for no Preview, and on a phone, where its
/// pane lies under the table.
#[must_use]
pub fn preview_width(dragged: f32, shown: bool, phone: bool) -> f32 {
    if !shown || phone {
        0.0
    } else if clean(dragged) > 0.0 {
        clean(dragged)
    } else {
        PREVIEW_WIDTH
    }
}

/// The width of the page's pane (the table, a chart): `main` (the main region the shell leaves
/// beside the sidebar) less `inset` (the phone's rail beside the page, 0 on a desktop) and
/// `preview` (the Preview docked at the right), less the frame's hairlines (2 px at each side).
/// Never under [`MIN_WIDTH`].
#[must_use]
pub fn pane_width(main: f32, inset: f32, preview: f32) -> f32 {
    (clean(main) - clean(inset) - clean(preview) - 4.0).max(MIN_WIDTH)
}

#[cfg(test)]
#[path = "metrics_test.rs"]
mod metrics_test;
