//! Where a new window opens: on a screen that is there, and no larger than its usable part (without the menu bar,
//! the Dock and the task bar). Every desktop shell that places its windows itself (macOS, Windows, X11) asks here
//! before it makes one; a Wayland compositor places and sizes them alone.

use azul_core::{
    geom::{LogicalSize, PhysicalPositionI32},
    window::{Monitor, WindowPosition, WindowType},
};
use azul_layout::window_state::WindowCreateOptions;

/// The share of the usable part that a window gets in a direction in which it had no room: one can see that it is
/// a window.
const SHARE: f32 = 0.92;
/// Room for the title bar of a window that nobody has placed yet, in logical px.
const TITLE_BAR: f32 = 40.0;

/// The usable part of a screen, in the units of a window's position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usable {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// How many of these units one logical px takes.
    pub scale: f32,
    pub primary: bool,
}

/// The size (logical px) and the top-left of a window of `size` that was at `position`, on `screens`; `wanted`: the
/// screen a window without a position asks for. A window that was placed keeps its place, and its size as far as it
/// is on the screen, unless the middle of its top edge is on no screen (a monitor that is gone): that one, and one
/// without a position, opens in the middle. `None`: the system names no screen.
#[must_use]
pub fn opening(size: (f32, f32), position: Option<(i32, i32)>, wanted: Option<usize>, screens: &[Usable]) -> Option<((f32, f32), (i32, i32))> {
    let is_one = |s: &&Usable| s.width >= 1.0 && s.height >= 1.0 && s.scale > 0.0;
    #[allow(clippy::cast_precision_loss)] // a place on a desktop
    let place = position.map(|(x, y)| (x as f32, y as f32));
    let there = place.and_then(|at| screens.iter().filter(is_one).find(|s| holds(s, size, at)).map(|s| (*s, at)));
    let wanted = wanted.and_then(|index| screens.get(index)).filter(is_one);
    let screen = match there {
        Some((screen, _)) => screen,
        None => *wanted.or_else(|| screens.iter().filter(is_one).find(|s| s.primary)).or_else(|| screens.iter().find(is_one))?,
    };
    let room = (screen.width / screen.scale, screen.height / screen.scale);
    let bar = if there.is_some() { 0.0 } else { TITLE_BAR };
    let fits = (
        if size.0 > room.0 { (room.0 * SHARE).floor() } else { size.0 },
        if size.1 + bar > room.1 { (room.1 * SHARE - bar).floor() } else { size.1 },
    );
    let is_cut = size.0 > room.0 || size.1 + bar > room.1;
    let (x, y) = match there {
        Some((_, at)) if !is_cut => at,
        _ => (
            screen.x + (screen.width - fits.0 * screen.scale) / 2.0,
            screen.y + (screen.height - fits.1 * screen.scale) / 2.0,
        ),
    };
    #[allow(clippy::cast_possible_truncation)] // a place on a desktop
    Some((fits, (x.round() as i32, y.round() as i32)))
}

/// Whether the middle of the top edge, what a window is taken by, is on `screen`.
fn holds(screen: &Usable, size: (f32, f32), (x, y): (f32, f32)) -> bool {
    let grip = x + size.0 * screen.scale / 2.0;
    grip >= screen.x && grip < screen.x + screen.width && y >= screen.y - 1.0 && y < screen.y + screen.height
}

/// Puts the window that `options` describes on one of `monitors`: its size and its position, which is the one on the
/// whole desktop from then on. `scale` answers how many units of a position one logical px takes on a monitor. Menus,
/// dialogs and windows that take the size of their content are placed by whoever opens them.
pub fn fit_new_window(options: &mut WindowCreateOptions, monitors: &[Monitor], scale: impl Fn(&Monitor) -> f32) {
    let state = &options.window_state;
    if options.parent_window_id != 0 || options.size_to_content || state.flags.window_type != WindowType::Normal {
        return;
    }
    #[allow(clippy::cast_precision_loss)] // the size of a screen
    let usable = |monitor: &Monitor| Usable {
        x: monitor.work_area.origin.x as f32,
        y: monitor.work_area.origin.y as f32,
        width: monitor.work_area.size.width as f32,
        height: monitor.work_area.size.height as f32,
        scale: scale(monitor),
        primary: monitor.is_primary_monitor,
    };
    let screens: Vec<Usable> = monitors.iter().map(usable).collect();
    let position = match state.position {
        WindowPosition::Initialized(at) => Some((at.x, at.y)),
        WindowPosition::Uninitialized => None,
        WindowPosition::RelativeToParentWindow(_) => return,
    };
    let wanted = state.monitor_id.into_option().and_then(|index| usize::try_from(index).ok());
    let size = state.size.dimensions;
    if let Some((size, (x, y))) = opening((size.width, size.height), position, wanted, &screens) {
        options.window_state.size.dimensions = LogicalSize::new(size.0, size.1);
        options.window_state.position = WindowPosition::Initialized(PhysicalPositionI32::new(x, y));
    }
}

#[cfg(test)]
#[path = "opening_test.rs"]
mod opening_test;
