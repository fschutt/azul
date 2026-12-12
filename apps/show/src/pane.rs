//! The pane that comes on demand (the slide notes, and the Find pane while one is open) and the
//! room the slide has beside the sidebar, the thumbnails and the pane. Plain Rust (no azul types),
//! tested without a window.
//!
//! The pane is azul's `Preview`, opt-in and closed by default: the APP owns whether it shows
//! (`AppState::notes_open`) and the size the person dragged it to, and the widget only reports
//! the size. On a desktop it stands at the right of the slide and takes some of its width, on a
//! phone it is the bottom pane (its height does not change the slide, which fits the width).

/// The width of the right-hand pane before the person drags it: the Preview's own default.
pub const PANE_WIDTH_DEFAULT: f32 = 320.0;

/// The narrowest the right-hand pane gets (the Preview's own floor).
pub const PANE_WIDTH_MIN: f32 = 200.0;

/// The widest share of the room the right-hand pane takes (the Preview's own ceiling).
pub const PANE_WIDTH_SHARE: f32 = 0.6;

/// The margin round the slide on the canvas on a desktop, each side, px.
pub const CANVAS_MARGIN: f32 = 24.0;

/// The same on a phone, where every pixel of the slide's width counts.
pub const PHONE_CANVAS_MARGIN: f32 = 12.0;

/// The width of one thumbnail in the column beside the slide, px.
pub const THUMB_WIDTH: f32 = 128.0;

/// What the column's own chrome takes of its width, px: the strip's padding (6 and 6), an item's
/// padding (2 and 6), the number column (24) with its gap (6), the 2 px frame of a thumbnail on
/// each side, and the 1 px separator line of the column.
pub const THUMBS_CHROME: f32 = 55.0;

/// The width of the column of thumbnails beside the slide: a thumbnail with everything round it.
pub const THUMBS_WIDTH: f32 = 184.0;

const _: () = assert!(THUMB_WIDTH + THUMBS_CHROME <= THUMBS_WIDTH, "a thumbnail must fit its column");

/// The least width of the main view, in pixels, for the status bar to show the document language as well. A narrower window, a phone
/// in landscape with its sidebar open for one, keeps the room for the slide number, the notes toggle, the views and the zoom.
pub const STATUS_ROOM_FOR_LANGUAGE: f32 = 760.0;

/// Whether the status bar of a main view `main_width` pixels wide shows the document language.
#[must_use]
pub fn status_shows_language(main_width: f32) -> bool {
    main_width >= STATUS_ROOM_FOR_LANGUAGE
}

/// The width of a thumbnail in the grid under a phone's slide. Three of them with their gaps fit the width beside the rail.
pub const PHONE_THUMB_WIDTH: f32 = 112.0;

/// The width of the outline's column beside the slide in the outline view.
pub const OUTLINE_WIDTH: f32 = 300.0;

/// What a desktop window keeps for itself above and below the slide: the tab row and its band,
/// and the status bar, px.
pub const DESKTOP_CHROME: f32 = 170.0;

/// The smallest and the largest scale of the slide on the canvas (px per slide unit).
pub const MIN_SCALE: f32 = 0.05;
pub const MAX_SCALE: f32 = 4.0;

/// Whether the pane shows: the notes were asked for (not on the notes page, which holds them
/// itself) or a Find is open.
#[must_use]
pub const fn shown(notes_open: bool, find_open: bool, notes_page: bool) -> bool {
    holds_notes(notes_open, notes_page) || find_open
}

/// Whether the pane holds the notes field.
#[must_use]
pub const fn holds_notes(notes_open: bool, notes_page: bool) -> bool {
    notes_open && !notes_page
}

/// The size the app keeps of a pane the person dragged: what the Preview reported when that is a
/// finite size above 0, else 0 (the default size).
#[must_use]
pub fn kept_size(reported: f32) -> f32 {
    if reported.is_finite() && reported > 0.0 {
        reported
    } else {
        0.0
    }
}

/// The width the right-hand pane has in a window `room` px wide: the size kept (0: the default),
/// held between the floor and its share of the room.
#[must_use]
pub fn pane_width(kept: f32, room: f32) -> f32 {
    let wanted = if kept > 0.0 { kept } else { PANE_WIDTH_DEFAULT };
    let widest = (room * PANE_WIDTH_SHARE).max(PANE_WIDTH_MIN);
    wanted.clamp(PANE_WIDTH_MIN, widest)
}

/// The room the slide has on the canvas, px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub width: f32,
    pub height: f32,
}

/// The room of the canvas in a main view `main_width` px wide of a window `window_height` px
/// tall, with `beside` px of the width taken by what stands beside the slide (the thumbnails,
/// the outline, the right-hand pane).
#[must_use]
pub fn canvas_room(main_width: f32, window_height: f32, beside: f32, phone: bool) -> Room {
    let margin = if phone { PHONE_CANVAS_MARGIN } else { CANVAS_MARGIN };
    Room {
        width: (main_width - beside - 2.0 * margin).max(1.0),
        height: (window_height - DESKTOP_CHROME - 2.0 * margin).max(1.0),
    }
}

/// The scale at which a `slide_w` x `slide_h` slide fits `room`: both ways on a desktop; on a
/// phone the width alone (the slide is wide and short, the canvas scrolls and the keyboard takes
/// the height).
#[must_use]
pub fn fit_scale(room: Room, slide_w: f32, slide_h: f32, phone: bool) -> f32 {
    let by_width = room.width / slide_w.max(1.0);
    let scale = if phone {
        by_width
    } else {
        by_width.min(room.height / slide_h.max(1.0))
    };
    scale.clamp(MIN_SCALE, MAX_SCALE)
}

/// A scale as the status bar's zoom says it, in whole percent.
#[must_use]
pub fn percent_of(scale: f32) -> f32 {
    (scale * 100.0).round()
}

/// The scale a zoom of `percent` is.
#[must_use]
pub fn scale_of(percent: f32) -> f32 {
    if percent.is_finite() {
        (percent / 100.0).clamp(MIN_SCALE, MAX_SCALE)
    } else {
        1.0
    }
}

#[cfg(test)]
#[path = "pane_test.rs"]
mod pane_test;
