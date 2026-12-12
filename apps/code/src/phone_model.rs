//! AzCode on a phone: the editor is the screen. Where the window is narrower than [`COMPACT_WIDTH`]
//! or shorter than [`COMPACT_HEIGHT`] (a phone upright, a phone on its side) the window is not the
//! desktop's workbench but a compact one: a top bar (the drawer's button, the file tabs, the
//! command palette), the editor, a key row above the soft keyboard, a status bar of one line, the
//! explorer / search / source control / run as a DRAWER from the left over a scrim, and the bottom
//! panel (terminal, problems, output) as a SHEET from the bottom that is dragged between its
//! detents (azul's `BottomSheet`).
//!
//! This file has the plain part (the state, the numbers: no azul types, tested without a window); the
//! window is built by `phone.rs`, which re-exports everything here.

/// A window narrower than this many px (dp, pt) is a phone's.
pub const COMPACT_WIDTH: f32 = 600.0;
/// A window shorter than this many px is a phone turned on its side.
pub const COMPACT_HEIGHT: f32 = 500.0;
/// The size the desktop's window opens at, px: what the layout takes for the window's size while it does not read the real one
/// (only the phone's window computes with the exact size, and the engine builds the layout again for each size that was read).
pub const DESKTOP_WIDTH: f32 = 1280.0;
/// See [`DESKTOP_WIDTH`].
pub const DESKTOP_HEIGHT: f32 = 800.0;
/// The smallest touch target, px: Android's 48 dp (iOS asks for 44 pt, which this covers).
pub const TOUCH: f32 = 48.0;
/// The top bar's height, px: a finger's 48 under the hairline that ends it (the device audit measured 47 in a bar of 48).
pub const TOP_BAR: f32 = 49.0;
/// The code view's font size and line height at the system's text size 1.0, px (what the widget draws by default; the editor always sets both).
pub const EDITOR_FONT: f32 = 13.0;
/// See [`EDITOR_FONT`].
pub const EDITOR_LINE: f32 = 19.0;
/// How far the editor's text follows the system's text size up: the largest steps of the phones' settings (Android 2.0, iOS about 3.1) would
/// leave a phone's width 14 columns of code.
pub const EDITOR_SCALE_MAX: f32 = 2.0;
/// How far the phone's chrome (the bars, the tabs, the drawer, the sheet, the key row) follows the system's text size up: as far as the editor
/// does, twice the default, which is what WCAG 1.4.4 asks. The bars are boxes of fixed px: at the largest accessibility sizes of iOS (about 3.1)
/// their icons and labels ran out of them (the iPhone Simulator at that size: the drawer button cut off at the window's edge, the three
/// dots of the menu piled over the bar's foot, the status bar's text clipped at its right end).
pub const CHROME_SCALE_MAX: f32 = EDITOR_SCALE_MAX;
/// The key row's height, px: its keys are a finger tall ([`TOUCH`]) with a little air above and below.
pub const KEY_ROW: f32 = 56.0;
/// The status bar's height, px: its segments are touch targets (Android asks 48 dp, iOS 44 pt) under the hairline that opens it.
pub const STATUS_BAR: f32 = 49.0;
/// The drawer's share of the window's width, and its limits, px.
pub const DRAWER_SHARE: f32 = 0.84;
/// The drawer is at least this wide, px.
pub const DRAWER_MIN: f32 = 280.0;
/// The drawer is at most this wide, px.
pub const DRAWER_MAX: f32 = 380.0;
/// The room the sheet leaves above it at its full detent, px (the top bar).
pub const SHEET_TOP_MARGIN: f32 = TOP_BAR;
/// The sheet's collapsed height, px: the grip and the panel's tabs.
pub const SHEET_COLLAPSED: f32 = 76.0;

/// Whether a window `width` x `height` px is a phone's: narrow, or short. A size that is no number
/// is a phone's too (the layout that fits every screen).
///
/// The window's layout asks the same two questions of the engine (`window_width_less_than` and
/// `window_height_less_than`, which the engine RECORDS: a resize that flips none of the answers does not
/// rebuild the window) and keeps the answer in `AppState::compact`; this is the rule as a plain function.
#[must_use]
pub fn is_compact(width: f32, height: f32) -> bool {
    !(width.is_finite() && height.is_finite()) || width < COMPACT_WIDTH || height < COMPACT_HEIGHT
}

/// The factor the editor's font size and line height follow the system's text size by. The code view and the terminal lay their text on
/// a grid of px boxes and pin the engine's own text scale (text twice as tall as its row would overlap the rows around it), so the size
/// of the code is the app's to give: the user's text size, never smaller than the default (the code is laid on px rows) and at most
/// [`EDITOR_SCALE_MAX`]; none known, or one that is no number, is 1.
#[must_use]
pub fn editor_scale(system_text_scale: Option<f32>) -> f32 {
    match system_text_scale {
        Some(scale) if scale.is_finite() => scale.clamp(1.0, EDITOR_SCALE_MAX),
        _ => 1.0,
    }
}

/// The declaration that caps the engine's text scale for a subtree (`--azul-text-scale-max`, a custom property that inherits), at
/// [`CHROME_SCALE_MAX`]: what the phone's window root says, so every bar, row and label under it takes the user's text size up to there.
#[must_use]
pub fn chrome_scale_css() -> String {
    format!("--azul-text-scale-max: {CHROME_SCALE_MAX};")
}

/// The drawer's width in a window `window_width` px wide: [`DRAWER_SHARE`] of it between
/// [`DRAWER_MIN`] and [`DRAWER_MAX`], never wider than the window less a strip of scrim to tap.
#[must_use]
pub fn drawer_width(window_width: f32) -> f32 {
    let wide = if window_width.is_finite() { window_width.max(0.0) } else { 0.0 };
    (wide * DRAWER_SHARE).clamp(DRAWER_MIN, DRAWER_MAX).min((wide - 40.0).max(0.0))
}

/// Whether the key row shows: on a phone, with a file in front, once the editor was touched or the
/// keyboard is up (a keyboard's height is the proof, a touch is what a window without a real
/// keyboard - a desktop window the size of a phone - has).
#[must_use]
pub fn key_row_visible(compact: bool, has_file: bool, editing: bool, keyboard: f32) -> bool {
    compact && has_file && (editing || keyboard > 0.0)
}

/// The panel's sheet as the phone's state keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Detent {
    /// The grip and the tabs only.
    Collapsed,
    /// A few lines.
    Peek,
    /// Half of the window.
    #[default]
    Half,
    /// The window less the top bar.
    Full,
}

/// What the phone's window keeps between builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PhoneState {
    /// The drawer is open (over a scrim).
    pub drawer: bool,
    /// Where the panel's sheet rests.
    pub sheet: Detent,
    /// The editor was touched: the key row shows (see [`key_row_visible`]).
    pub editing: bool,
    /// The keyboard has been up since the editor was touched (see [`PhoneState::observe`]).
    pub keyboard_seen: bool,
}

impl PhoneState {
    /// The drawer opens or closes; opening it leaves the editor (no key row over the drawer).
    pub fn toggle_drawer(&mut self) {
        self.drawer = !self.drawer;
        if self.drawer {
            self.editing = false;
        }
    }

    /// The keyboard's height as the layout saw it now: once it has been up and is gone (the user
    /// dismissed it), the editor is no longer being typed into and the key row goes with it.
    pub fn observe(&mut self, keyboard: f32) {
        if keyboard > 0.0 {
            self.keyboard_seen = true;
        } else if self.keyboard_seen {
            self.keyboard_seen = false;
            self.editing = false;
        }
    }
}

#[cfg(test)]
#[path = "phone_model_test.rs"]
mod tests;
