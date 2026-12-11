//! Unified window-based menu system across desktop platforms (`WindowType::Menu`, `size_to_content`).
//!
//! Menu windows render `StyledDom` via `RefAny` state; picked items are forwarded to the opening
//! window's [`MenuPicks`] mailbox so callbacks execute in the owner's context rather than the
//! closing menu window.

use alloc::{boxed::Box, sync::Arc, vec::Vec};

use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    menu::{CoreMenuCallback, Menu, MenuPopupPosition},
    refany::RefAny,
    window::WindowPosition,
};
use azul_css::system::SystemStyle;
use azul_layout::{
    placement::{
        floating_frame, screen_for_anchor, AxisRule, FloatingPlacement, ScreenPoint, ScreenRect,
        ScreenRects, WindowToScreen,
    },
    window_state::WindowCreateOptions,
};

use crate::{
    desktop::{display::desktop_screens, shell2::common::debug_server::LogCategory},
    log_debug,
};

/// Mailbox of picked menu items forwarded to the opening window.
///
/// Window-drawn menus ([`show_menu`], Wayland `xdg_popup`, headless) close immediately on
/// selection, so callbacks must execute on the opening window (`PlatformWindow::run_menu_picks`)
/// rather than the menu window itself. One mailbox per owner window (`CommonWindowState::menu_picks`),
/// shared across its entire menu/submenu chain.
#[derive(Debug, Clone, Default)]
pub struct MenuPicks {
    picks: Arc<std::sync::Mutex<Vec<CoreMenuCallback>>>,
}

impl MenuPicks {
    /// A menu's item was picked: its callback is the owner's to run.
    pub fn post(&self, callback: CoreMenuCallback) {
        if let Ok(mut picks) = self.picks.lock() {
            picks.push(callback);
        }
    }

    /// Everything picked since the last call, in the order it was picked.
    #[must_use]
    pub fn take(&self) -> Vec<CoreMenuCallback> {
        self.picks
            .lock()
            .map(|mut picks| core::mem::take(&mut *picks))
            .unwrap_or_default()
    }

    /// Returns `true` when no menu item has been picked since the last [`Self::take`].
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self.picks.lock() {
            Ok(picks) => picks.is_empty(),
            Err(_) => true,
        }
    }
}

/// Menu window data stored in RefAny
#[derive(Debug, Clone)]
pub struct MenuWindowData {
    /// The menu structure to render
    pub menu: Menu,
    /// System style for native look
    pub system_style: Arc<SystemStyle>,
    /// Mapping from the opener window's logical px to screen coordinates; `None` on backends
    /// without global coordinates (Wayland), where the compositor positions via [`Self::placement`].
    pub opener: Option<WindowToScreen>,
    /// The control the menu was opened for, in the opener's logical px
    pub trigger_rect: Option<LogicalRect>,
    /// The pointer when the menu was opened, in the opener's logical px (used
    /// for AutoCursor positioning)
    pub cursor_position: Option<LogicalPosition>,
    /// Parent menu window ID (for submenus) - used to close parent when submenu closes
    pub parent_menu_id: Option<u64>,
    /// This menu window's ID (assigned after creation)
    pub menu_window_id: Option<u64>,
    /// All child submenu IDs spawned from this menu
    pub child_menu_ids: Arc<std::sync::Mutex<Vec<u64>>>,
    /// Index of the item whose submenu is currently open, shared across all item callbacks of this
    /// menu to avoid spawning duplicate submenu windows on repeated hover events (see [`should_open_submenu`]).
    pub open_submenu: Arc<std::sync::Mutex<Option<usize>>>,
    /// Where this menu's picks go: the mailbox of the window that opened it, which its
    /// submenus share. See [`MenuPicks`].
    pub picks: MenuPicks,
}

impl MenuWindowData {
    /// Computes the [`FloatingPlacement`] in the opener's logical px from strategy, pointer, and trigger.
    /// Zero-sized trigger rects are treated as point cursors rather than control bounds.
    pub(crate) fn placement(&self) -> FloatingPlacement {
        let (trigger, point) = match self.trigger_rect {
            Some(rect) if rect.size.width > 0.0 || rect.size.height > 0.0 => (Some(rect), None),
            Some(rect) => (None, Some(rect.origin)),
            None => (None, None),
        };
        let cursor = self.cursor_position.or(point);
        menu_placement(
            resolve_position_strategy(self.menu.position, trigger.is_some()),
            cursor,
            trigger,
            LogicalPosition::zero(),
        )
    }

    /// The screens around the opener, in its logical px; none without a screen.
    fn screens(&self) -> Vec<ScreenRects> {
        self.opener
            .map_or_else(Vec::new, |opener| opener.screens(&desktop_screens()))
    }
}

/// A window-drawn menu placed for the size its content measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlacedMenu {
    /// The menu window's size in logical px, cut to the screen where it was taller.
    pub size: LogicalSize,
    /// Its frame on the screen, in screen units.
    pub frame: ScreenRect,
}

/// Resolves `Auto*` menu strategies to `AutoHitRect` (with trigger rect) or `AutoCursor` (without),
/// preserving explicit placement strategies such as `RightOfHitRect` for submenus.
#[must_use]
pub(crate) fn resolve_position_strategy(
    requested: MenuPopupPosition,
    has_trigger_rect: bool,
) -> MenuPopupPosition {
    match requested {
        MenuPopupPosition::AutoCursor | MenuPopupPosition::AutoHitRect => {
            if has_trigger_rect {
                MenuPopupPosition::AutoHitRect
            } else {
                MenuPopupPosition::AutoCursor
            }
        }
        explicit => explicit,
    }
}

/// Resolves the anchor point in window-local logical px when a callback opens a menu.
///
/// Uses `requested` if given (`open_menu_at`, `open_menu_for_node`); otherwise falls back by
/// strategy (`*OfCursor` prefers `cursor` then `anchor`, `*OfHitRect` prefers `anchor` then `cursor`),
/// defaulting to `(0, 0)` only if neither exists.
#[must_use]
pub(crate) fn resolve_open_menu_position(
    requested: Option<LogicalPosition>,
    strategy: MenuPopupPosition,
    cursor: Option<LogicalPosition>,
    anchor: Option<LogicalRect>,
) -> LogicalPosition {
    if let Some(position) = requested {
        return position;
    }
    let below_anchor =
        anchor.map(|r| LogicalPosition::new(r.origin.x, r.origin.y + r.size.height));
    let point = match strategy {
        MenuPopupPosition::AutoHitRect
        | MenuPopupPosition::BottomOfHitRect
        | MenuPopupPosition::TopOfHitRect
        | MenuPopupPosition::LeftOfHitRect
        | MenuPopupPosition::RightOfHitRect => below_anchor.or(cursor),
        MenuPopupPosition::AutoCursor
        | MenuPopupPosition::BottomLeftOfCursor
        | MenuPopupPosition::BottomRightOfCursor
        | MenuPopupPosition::TopLeftOfCursor
        | MenuPopupPosition::TopRightOfCursor => cursor.or(below_anchor),
    };
    point.unwrap_or(LogicalPosition::new(0.0, 0.0))
}

/// Translates a [`MenuPopupPosition`] into an `azul_layout::placement::FloatingPlacement`.
///
/// Missing `cursor` or `trigger` falls back to the other (or `fallback` if neither exists).
/// Control-anchored menus align left edges below the control and flip above if clipped; submenus
/// open beside their item and flip horizontally; context menus open at the pointer; explicit
/// `*OfCursor` modes keep their requested corner and only clamp to screen bounds.
#[must_use]
pub(crate) fn menu_placement(
    strategy: MenuPopupPosition,
    cursor: Option<LogicalPosition>,
    trigger: Option<LogicalRect>,
    fallback: LogicalPosition,
) -> FloatingPlacement {
    let reference = cursor
        .or_else(|| {
            trigger.map(|r| {
                LogicalPosition::new(
                    r.origin.x + r.size.width / 2.0,
                    r.origin.y + r.size.height / 2.0,
                )
            })
        })
        .unwrap_or(fallback);
    let point = LogicalRect::new(cursor.unwrap_or(reference), LogicalSize::zero());
    let control = trigger.unwrap_or_else(|| LogicalRect::new(reference, LogicalSize::zero()));
    let (anchor, x, y) = match strategy {
        MenuPopupPosition::AutoCursor => (point, AxisRule::after(true), AxisRule::after(true)),
        MenuPopupPosition::BottomRightOfCursor => {
            (point, AxisRule::after(false), AxisRule::after(false))
        }
        MenuPopupPosition::BottomLeftOfCursor => {
            (point, AxisRule::before(false), AxisRule::after(false))
        }
        MenuPopupPosition::TopRightOfCursor => {
            (point, AxisRule::after(false), AxisRule::before(false))
        }
        MenuPopupPosition::TopLeftOfCursor => {
            (point, AxisRule::before(false), AxisRule::before(false))
        }
        MenuPopupPosition::AutoHitRect => (
            control,
            AxisRule::start_aligned(true),
            AxisRule::after(true),
        ),
        MenuPopupPosition::BottomOfHitRect => (
            control,
            AxisRule::start_aligned(false),
            AxisRule::after(true),
        ),
        MenuPopupPosition::TopOfHitRect => (
            control,
            AxisRule::start_aligned(false),
            AxisRule::before(true),
        ),
        MenuPopupPosition::RightOfHitRect => (
            control,
            AxisRule::after(true),
            AxisRule::start_aligned(false),
        ),
        MenuPopupPosition::LeftOfHitRect => (
            control,
            AxisRule::before(true),
            AxisRule::start_aligned(false),
        ),
    };
    FloatingPlacement::new(anchor, x, y.with_resize())
}

/// The `RelativeToParentWindow` position of a menu whose top-left is `origin` in the
/// logical px of the window `opener` maps onto the screen: the offset from the
/// opener's content origin, in screen units - logical px without a screen.
#[must_use]
pub(crate) fn menu_offset(
    opener: Option<WindowToScreen>,
    origin: LogicalPosition,
) -> WindowPosition {
    let opener = opener.unwrap_or_else(|| WindowToScreen::new(ScreenPoint::new(0.0, 0.0), 1.0));
    WindowPosition::RelativeToParentWindow(opener.offset_from_content(opener.point(origin)))
}

/// The placement rule of a window-drawn menu's create options - its
/// [`MenuWindowData`], whichever backend made it - in its opener's logical px;
/// `None` for any other window.
#[must_use]
pub(crate) fn menu_placement_of(options: &WindowCreateOptions) -> Option<FloatingPlacement> {
    let azul_core::refany::OptionRefAny::Some(refany) = &options.window_state.layout_callback.ctx
    else {
        return None;
    };
    let mut probe = refany.clone();
    let placement = probe.downcast_ref::<MenuWindowData>()?.placement();
    Some(placement)
}

/// The screens with their numbers taken as they are, for a menu placed in desktop
/// coordinates ([`calculate_menu_position`]).
fn desktop_screens_as_is() -> Vec<ScreenRects> {
    WindowToScreen::new(ScreenPoint::new(0.0, 0.0), 1.0).screens(&desktop_screens())
}

/// [`menu_frame`] against an explicit list of screens.
fn frame_among(
    placement: &FloatingPlacement,
    size: LogicalSize,
    screens: &[ScreenRects],
) -> LogicalRect {
    match screen_for_anchor(placement.anchor, screens) {
        Some(work_area) => floating_frame(placement, size, work_area),
        None => LogicalRect::new(placement.preferred_origin(size), size),
    }
}

/// Calculate the menu position for a `MenuPopupPosition` strategy, in desktop
/// coordinates: [`menu_placement`] against the screens as they are. `cursor_pos` is on
/// the screen, `trigger_rect` in the parent window at `parent_window_pos`.
pub(crate) fn calculate_menu_position(
    position_strategy: MenuPopupPosition,
    cursor_pos: Option<LogicalPosition>,
    trigger_rect: Option<LogicalRect>,
    menu_size: LogicalSize,
    parent_window_pos: LogicalPosition,
) -> LogicalPosition {
    let trigger_abs = trigger_rect.map(|r| {
        LogicalRect::new(
            LogicalPosition::new(
                parent_window_pos.x + r.origin.x,
                parent_window_pos.y + r.origin.y,
            ),
            r.size,
        )
    });
    let placement = menu_placement(position_strategy, cursor_pos, trigger_abs, parent_window_pos);
    frame_among(&placement, menu_size, &desktop_screens_as_is()).origin
}

/// Re-places a window-drawn menu after layout using its measured size (in logical px), flipping
/// or clamping to screen bounds; returns `None` for non-menus or compositor-positioned backends.
#[must_use]
pub(crate) fn place_measured_menu(
    ctx: &azul_core::refany::OptionRefAny,
    measured: LogicalSize,
) -> Option<PlacedMenu> {
    let azul_core::refany::OptionRefAny::Some(refany) = ctx else {
        return None;
    };
    let mut probe = refany.clone();
    let data = probe.downcast_ref::<MenuWindowData>()?;
    if data.opener.is_none() {
        return None;
    }
    Some(measured_menu_frame(&data, measured, &data.screens()))
}

/// [`place_measured_menu`] for a menu's data, against an explicit list of screens in
/// the opener's logical px.
fn measured_menu_frame(
    data: &MenuWindowData,
    measured: LogicalSize,
    screens: &[ScreenRects],
) -> PlacedMenu {
    let frame = frame_among(&data.placement(), measured, screens);
    let opener = data
        .opener
        .unwrap_or_else(|| WindowToScreen::new(ScreenPoint::new(0.0, 0.0), 1.0));
    PlacedMenu {
        size: frame.size,
        frame: opener.rect(frame),
    }
}

/// Layout callback for menu windows
extern "C" fn menu_layout_callback(_data: RefAny, info: LayoutCallbackInfo) -> azul_core::dom::Dom {
    // `MenuWindowData` lives in `info.get_ctx()`, whereas `data` holds the shared app state.
    let menu_refany = match info.get_ctx().into_option() {
        Some(r) => r,
        None => {
            crate::log_debug!(
                LogCategory::Callbacks,
                "[menu_layout_callback] menu window has no ctx (MenuWindowData)"
            );
            return azul_core::dom::Dom::create_body();
        }
    };
    let mut probe = menu_refany.clone();
    let (menu, picks) = match probe.downcast_ref::<MenuWindowData>() {
        Some(d) => (d.menu.clone(), d.picks.clone()),
        None => {
            crate::log_debug!(
                LogCategory::Callbacks,
                "[menu_layout_callback] ctx is not MenuWindowData"
            );
            return azul_core::dom::Dom::create_body();
        }
    };

    let system_style = &*info.get_system_style();
    crate::desktop::menu_renderer::create_menu_dom_with_css(
        &menu,
        system_style,
        menu_refany,
        &picks,
    )
}

/// Show a menu at a specific position by creating a new menu window.
///
/// Main entry point for context menus, dropdown menus, etc.
/// Returns `WindowCreateOptions` to pass to `CallbackInfo::create_window()`.
///
/// `picks` is the mailbox of the window that opens the menu (`CommonWindowState::menu_picks`;
/// a submenu passes its parent menu's): the items picked in the menu run there.
pub fn show_menu(
    menu: Menu,
    system_style: Arc<SystemStyle>,
    opener: Option<WindowToScreen>,
    trigger_rect: Option<LogicalRect>,
    cursor_position: Option<LogicalPosition>,
    parent_menu_id: Option<u64>,
    picks: MenuPicks,
) -> WindowCreateOptions {
    // Create the menu using an estimated size; the backend re-places it with `place_measured_menu`
    // after layout (on Wayland, the compositor uses `MenuWindowData::placement` directly).
    let estimated_size = crate::desktop::menu_renderer::MenuMetrics::from_system_style(
        &system_style,
    )
    .estimate_menu_size(&menu);
    let menu_data = MenuWindowData {
        menu,
        system_style,
        opener,
        trigger_rect,
        cursor_position,
        parent_menu_id,
        menu_window_id: None,
        child_menu_ids: Arc::new(std::sync::Mutex::new(Vec::new())),
        open_submenu: Arc::new(std::sync::Mutex::new(None)),
        picks,
    };
    let frame = frame_among(&menu_data.placement(), estimated_size, &menu_data.screens());

    // Shared popup builder (also used by `<transient-window>`): borderless, topmost, parent-relative.
    let mut window_state = crate::desktop::shell2::common::transient::popup_window_state(
        "Menu",
        "azul-menu",
        frame.size,
        menu_offset(opener, frame.origin),
    );
    window_state.layout_callback = LayoutCallback {
        cb: menu_layout_callback,
        // Carry the per-window MenuWindowData to menu_layout_callback via the callback
        // ctx (read with info.get_ctx()); the callback's `data` arg is the shared app
        // data, so the menu data cannot travel that way.
        ctx: azul_core::refany::OptionRefAny::Some(RefAny::new(menu_data)),
    };

    WindowCreateOptions {
        window_state,
        size_to_content: true,
        renderer: None.into(),
        mode: None.into(),
        create_callback: None.into(),
        hot_reload: false,
        owned: false,
        // Submenus must set `parent_window_id` to their parent menu so relative offsets resolve against
        // the parent menu origin (not the monitor) and X11 shares the parent's display connection and
        // pointer grab. Top-level menus receive their opener ID from the caller.
        parent_window_id: parent_menu_id.unwrap_or(0),
        background_color_light: azul_css::props::basic::OptionColorU::None,
        background_color_dark: azul_css::props::basic::OptionColorU::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // NOTE: These tests require the main thread on macOS and real display hardware
    // because calculate_menu_position reads the display list.
    // They are marked as #[ignore] for regular unit testing.

    #[test]
    #[ignore = "Requires main thread and real display hardware"]
    fn test_menu_position_auto_cursor_default() {
        let cursor_pos = LogicalPosition::new(100.0, 100.0);
        let menu_size = LogicalSize::new(150.0, 200.0);
        let parent_pos = LogicalPosition::new(0.0, 0.0);

        let pos = calculate_menu_position(
            MenuPopupPosition::AutoCursor,
            Some(cursor_pos),
            None,
            menu_size,
            parent_pos,
        );

        // Should be at cursor position (right-bottom default)
        assert_eq!(pos.x, 100.0);
        assert_eq!(pos.y, 100.0);
    }

    #[test]
    #[ignore = "Requires main thread and real display hardware"]
    fn test_menu_position_auto_hit_rect_default() {
        let trigger_rect = LogicalRect::new(
            LogicalPosition::new(100.0, 100.0),
            LogicalSize::new(200.0, 30.0),
        );
        let menu_size = LogicalSize::new(150.0, 200.0);
        let parent_pos = LogicalPosition::new(0.0, 0.0);

        let pos = calculate_menu_position(
            MenuPopupPosition::AutoHitRect,
            None,
            Some(trigger_rect),
            menu_size,
            parent_pos,
        );

        // Should be at right-bottom of trigger
        assert_eq!(pos.x, 300.0); // 100 + 200
        assert_eq!(pos.y, 130.0); // 100 + 30
    }

    #[test]
    #[ignore = "Requires main thread and real display hardware"]
    fn test_menu_position_overflow_right() {
        let trigger_rect = LogicalRect::new(
            LogicalPosition::new(1800.0, 100.0),
            LogicalSize::new(100.0, 30.0),
        );
        let menu_size = LogicalSize::new(150.0, 200.0);
        let parent_pos = LogicalPosition::new(0.0, 0.0);

        let pos = calculate_menu_position(
            MenuPopupPosition::AutoHitRect,
            None,
            Some(trigger_rect),
            menu_size,
            parent_pos,
        );

        // Should flip to left side (exact value depends on display bounds)
        assert!(pos.x < 1800.0);
    }

    #[test]
    #[ignore = "Requires main thread and real display hardware"]
    fn test_menu_position_overflow_bottom() {
        let trigger_rect = LogicalRect::new(
            LogicalPosition::new(100.0, 1000.0),
            LogicalSize::new(100.0, 30.0),
        );
        let menu_size = LogicalSize::new(150.0, 200.0);
        let parent_pos = LogicalPosition::new(0.0, 0.0);

        let pos = calculate_menu_position(
            MenuPopupPosition::AutoHitRect,
            None,
            Some(trigger_rect),
            menu_size,
            parent_pos,
        );

        // Should flip to top (exact value depends on display bounds)
        assert!(pos.y < 1000.0);
    }

    #[test]
    #[ignore = "Requires main thread and real display hardware"]
    fn test_submenu_positioning_right() {
        let trigger_rect = LogicalRect::new(
            LogicalPosition::new(100.0, 50.0),
            LogicalSize::new(200.0, 30.0),
        );
        let menu_size = LogicalSize::new(150.0, 200.0);
        let parent_pos = LogicalPosition::new(0.0, 0.0);

        let pos = calculate_menu_position(
            MenuPopupPosition::RightOfHitRect,
            None,
            Some(trigger_rect),
            menu_size,
            parent_pos,
        );

        // Should be to the right of the menu item
        assert_eq!(pos.x, 300.0); // 100 + 200
        assert_eq!(pos.y, 50.0); // Aligned with menu item top
    }
}

/// The placement laws a menu obeys on every backend that places its own popup
/// (X11, Windows' and macOS' fallback menus). Pure geometry: an explicit work
/// area, no display query, so these run headless.
#[cfg(test)]
mod placement_tests {
    use super::*;

    fn work_area() -> LogicalRect {
        LogicalRect::new(
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(1920.0, 1080.0),
        )
    }

    /// Where a menu of `size` opened for `control` (screen coordinates) opens on the one
    /// 1920x1080 screen.
    fn menu_origin(
        strategy: MenuPopupPosition,
        control: LogicalRect,
        size: LogicalSize,
    ) -> LogicalPosition {
        let placement = menu_placement(strategy, None, Some(control), LogicalPosition::zero());
        floating_frame(&placement, size, work_area()).origin
    }

    /// Verifies control-anchored menus align with the control's left edge below it (matching `<select>`).
    #[test]
    fn a_menu_anchored_to_a_control_opens_below_its_left_edge() {
        let pos = menu_origin(
            MenuPopupPosition::AutoHitRect,
            LogicalRect::new(
                LogicalPosition::new(100.0, 100.0),
                LogicalSize::new(200.0, 30.0),
            ),
            LogicalSize::new(150.0, 200.0),
        );
        assert_eq!(
            (pos.x, pos.y),
            (100.0, 130.0),
            "the menu's left edge belongs on the control's left edge, not one control width right \
             of it"
        );
    }

    /// Verifies a menu without room below flips above its trigger rather than sliding over it.
    #[test]
    fn a_menu_that_would_leave_the_bottom_flips_above_its_trigger() {
        let pos = menu_origin(
            MenuPopupPosition::BottomOfHitRect,
            LogicalRect::new(
                LogicalPosition::new(100.0, 1000.0),
                LogicalSize::new(120.0, 30.0),
            ),
            LogicalSize::new(150.0, 200.0),
        );
        assert_eq!(
            pos.y, 800.0,
            "a menu with no room below its trigger opens above it (trigger top 1000 - menu height \
             200), never slid down over it"
        );
    }

    /// Verifies explicit strategies (e.g. `RightOfHitRect` for submenus) are preserved while `Auto*` adapts.
    #[test]
    fn a_menu_opens_where_it_asked_to() {
        assert_eq!(
            resolve_position_strategy(MenuPopupPosition::RightOfHitRect, true),
            MenuPopupPosition::RightOfHitRect,
            "a submenu's stated placement must survive"
        );
        assert_eq!(
            resolve_position_strategy(MenuPopupPosition::AutoCursor, true),
            MenuPopupPosition::AutoHitRect,
            "`Auto` with a trigger rect means: anchor to the trigger"
        );
        assert_eq!(
            resolve_position_strategy(MenuPopupPosition::AutoHitRect, false),
            MenuPopupPosition::AutoCursor,
            "`Auto` with no trigger rect means: at the pointer"
        );
    }

    /// The mirror law, already held: a submenu with no room on the right
    /// opens on the left of its item. Kept as the guard for the flip above.
    #[test]
    fn a_submenu_that_would_leave_the_right_edge_flips_to_the_left_of_its_item() {
        let pos = menu_origin(
            MenuPopupPosition::RightOfHitRect,
            LogicalRect::new(
                LogicalPosition::new(1700.0, 100.0),
                LogicalSize::new(180.0, 24.0),
            ),
            LogicalSize::new(200.0, 150.0),
        );
        assert_eq!((pos.x, pos.y), (1500.0, 100.0));
    }

    /// Verifies post-layout placement (`measured_menu_frame`) flips above the control when taller than the initial estimate.
    #[test]
    fn a_menu_measured_taller_than_its_estimate_opens_above_its_control() {
        let screen = ScreenRects {
            bounds: work_area(),
            work_area: work_area(),
        };
        let data = MenuWindowData {
            menu: Menu {
                items: azul_core::menu::MenuItemVec::from_vec(vec![
                    azul_core::menu::MenuItem::String(azul_core::menu::StringMenuItem::create(
                        "Open".to_string().into(),
                    )),
                ]),
                position: MenuPopupPosition::AutoHitRect,
                context_mouse_btn: azul_core::window::ContextMenuMouseButton::Right,
            },
            system_style: Arc::new(azul_css::system::defaults::kde_breeze_light()),
            opener: Some(WindowToScreen::new(ScreenPoint::new(0.0, 0.0), 1.0)),
            trigger_rect: Some(LogicalRect::new(
                LogicalPosition::new(100.0, 900.0),
                LogicalSize::new(120.0, 30.0),
            )),
            cursor_position: None,
            parent_menu_id: None,
            menu_window_id: None,
            child_menu_ids: Arc::new(std::sync::Mutex::new(Vec::new())),
            open_submenu: Arc::new(std::sync::Mutex::new(None)),
            picks: MenuPicks::default(),
        };
        let placed = measured_menu_frame(&data, LogicalSize::new(180.0, 300.0), &[screen]);
        let frame = placed.frame;
        assert_eq!(
            (frame.origin.x, frame.origin.y),
            (100.0, 600.0),
            "300 tall does not fit below the control (930..1080) but does above it"
        );
        assert!(
            frame.origin.y + frame.size.height <= 900.0,
            "the menu must not cover the control at 900..930: {frame:?}"
        );
    }

    /// Verifies menu offsets from scaled windows convert logical coordinates into screen pixels.
    #[test]
    fn a_menu_opened_from_a_scaled_window_is_offset_in_its_screen_pixels() {
        let opener = WindowToScreen::new(ScreenPoint::new(500.0, 300.0), 2.0);
        let cursor = opener.window_point_from_content_offset(20.0, 40.0);
        assert_eq!(cursor, LogicalPosition::new(10.0, 20.0));
        let opts = show_menu(
            Menu {
                items: azul_core::menu::MenuItemVec::from_vec(vec![
                    azul_core::menu::MenuItem::String(azul_core::menu::StringMenuItem::create(
                        "Open".to_string().into(),
                    )),
                ]),
                position: MenuPopupPosition::AutoCursor,
                context_mouse_btn: azul_core::window::ContextMenuMouseButton::Right,
            },
            Arc::new(azul_css::system::defaults::kde_breeze_light()),
            Some(opener),
            None,
            Some(cursor),
            None,
            MenuPicks::default(),
        );
        assert_eq!(
            opts.window_state.position,
            WindowPosition::RelativeToParentWindow(azul_core::geom::PhysicalPositionI32::new(
                20, 40
            ))
        );
    }
}

/// Window registry entry tracking parent links used to walk and dismiss active menu chains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuChainLink {
    /// The registry key (X11: the window id; Windows: the HWND; macOS: the
    /// NSWindow).
    pub id: u64,
    /// The registry key of the window this one was opened from, `0` for a
    /// toplevel.
    pub parent: u64,
    /// `true` for a `WindowType::Menu` window.
    pub is_menu: bool,
}

/// Returns all menu window IDs to close when dismissing from `from`, ordered deepest-first.
///
/// Climbs from `from` (either the owning toplevel or any menu in the chain) to the root window,
/// then collects all descendant menu windows so click-away or focus loss tears down the entire chain.
#[must_use]
pub(crate) fn menus_to_dismiss(links: &[MenuChainLink], from: u64) -> Vec<u64> {
    let link_of = |id: u64| links.iter().find(|l| l.id == id).copied();

    // Walk up to the owning non-menu window, using `seen` to guard against cycles.
    let mut root = from;
    let mut seen = Vec::new();
    while let Some(link) = link_of(root) {
        if !link.is_menu || seen.contains(&root) {
            break;
        }
        seen.push(root);
        root = link.parent;
    }

    // Collect descendant menus breadth-first and reverse so submenus close before their parents.
    let mut out: Vec<u64> = Vec::new();
    let mut frontier = alloc::vec![root];
    while let Some(parent) = frontier.pop() {
        for link in links.iter().filter(|l| l.is_menu && l.parent == parent) {
            if out.contains(&link.id) {
                continue;
            }
            out.push(link.id);
            frontier.push(link.id);
        }
    }
    out.reverse();
    out
}

/// Returns `true` if hovering `item` should open its submenu (guards against duplicate popups on re-hover).
#[must_use]
pub(crate) fn should_open_submenu(open: Option<usize>, item: usize) -> bool {
    open != Some(item)
}

/// Extracts the window registry key from a `RawWindowHandle` (matching `PlatformWindow::registry_window_id`).
#[must_use]
pub(crate) fn registry_window_id(handle: &azul_core::window::RawWindowHandle) -> u64 {
    use azul_core::window::RawWindowHandle;
    #[allow(clippy::cast_possible_truncation)]
    match handle {
        RawWindowHandle::MacOS(h) => h.ns_window as usize as u64,
        RawWindowHandle::Windows(h) => h.hwnd as usize as u64,
        RawWindowHandle::Xlib(h) => h.window,
        RawWindowHandle::Wayland(h) => h.surface as usize as u64,
        _ => 0,
    }
}

/// Headless tests for menu chain ownership, submenu deduplication, and dismissal ordering.
#[cfg(test)]
mod chain_tests {
    use alloc::vec;

    use azul_core::{
        menu::{MenuItem, MenuItemVec, MenuPopupPosition, StringMenuItem},
        window::ContextMenuMouseButton,
    };

    use super::*;

    /// Representative X11/XFCE window IDs (toplevel, popup menu, submenu).
    const TOPLEVEL: u64 = 0x0420_0001;
    const MENU: u64 = 0x0420_1050;
    const SUBMENU: u64 = 0x0440_0002;

    fn chain() -> Vec<MenuChainLink> {
        vec![
            MenuChainLink {
                id: TOPLEVEL,
                parent: 0,
                is_menu: false,
            },
            MenuChainLink {
                id: MENU,
                parent: TOPLEVEL,
                is_menu: true,
            },
            MenuChainLink {
                id: SUBMENU,
                parent: MENU,
                is_menu: true,
            },
        ]
    }

    fn one_item_menu() -> Menu {
        Menu {
            items: MenuItemVec::from_vec(vec![MenuItem::String(StringMenuItem::create(
                "Delete".to_string().into(),
            ))]),
            position: MenuPopupPosition::RightOfHitRect,
            context_mouse_btn: ContextMenuMouseButton::Right,
        }
    }

    /// Verifies submenus set `parent_window_id` to their opening menu so parent-relative offsets resolve properly.
    #[test]
    fn a_submenu_names_the_menu_it_was_opened_from_as_its_parent_window() {
        let opts = show_menu(
            one_item_menu(),
            Arc::new(azul_css::system::defaults::kde_breeze_light()),
            Some(WindowToScreen::new(ScreenPoint::new(962.0, 451.0), 1.0)),
            Some(LogicalRect::new(
                LogicalPosition::new(0.0, 94.0),
                LogicalSize::new(160.0, 22.0),
            )),
            None,
            Some(MENU),
            MenuPicks::default(),
        );
        assert_eq!(
            opts.parent_window_id, MENU,
            "a menu opened FROM a menu is placed against that menu; without the parent id its \
             parent-relative offset is resolved against the monitor instead"
        );
    }

    /// Verifies menu picks route to the owning window's shared mailbox across the entire chain.
    #[test]
    fn a_menus_picks_go_to_the_window_that_opened_it() {
        use azul_core::{callbacks::CoreCallback, refany::OptionRefAny};

        let opener = MenuPicks::default();
        let opts = show_menu(
            one_item_menu(),
            Arc::new(azul_css::system::defaults::kde_breeze_light()),
            Some(WindowToScreen::new(ScreenPoint::new(962.0, 451.0), 1.0)),
            Some(LogicalRect::new(
                LogicalPosition::new(0.0, 94.0),
                LogicalSize::new(160.0, 22.0),
            )),
            None,
            Some(MENU),
            opener.clone(),
        );
        let OptionRefAny::Some(mut ctx) = opts.window_state.layout_callback.ctx.clone() else {
            panic!("a menu window carries its MenuWindowData in its layout callback's ctx");
        };
        let menus_mailbox = ctx
            .downcast_ref::<MenuWindowData>()
            .map(|d| d.picks.clone())
            .expect("the ctx is the menu's MenuWindowData");

        menus_mailbox.post(CoreMenuCallback {
            refany: RefAny::new(()),
            callback: CoreCallback {
                cb: 0,
                ctx: OptionRefAny::None,
            },
        });
        assert!(
            !opener.is_empty(),
            "the pick reached the window that opened the menu"
        );
        assert_eq!(opener.take().len(), 1, "one pick, run once");
        assert!(opener.is_empty(), "a pick is taken once");
    }

    /// Verifies `RightOfHitRect` places a submenu at the right edge of its parent item.
    #[test]
    fn a_submenu_opens_at_its_items_right_edge_in_screen_coordinates() {
        let parent_menu = WindowToScreen::new(ScreenPoint::new(962.0, 451.0), 1.0);
        let placement = menu_placement(
            MenuPopupPosition::RightOfHitRect,
            None,
            Some(LogicalRect::new(
                LogicalPosition::new(0.0, 94.0),
                LogicalSize::new(160.0, 22.0),
            )),
            LogicalPosition::zero(),
        );
        let screen = parent_menu.window_rect(ScreenRect::new(
            ScreenPoint::new(0.0, 0.0),
            azul_layout::placement::ScreenSize::new(1920.0, 1080.0),
        ));
        let frame =
            azul_layout::placement::floating_frame(&placement, LogicalSize::new(160.0, 54.0), screen);
        let pos = parent_menu.point(frame.origin);
        assert_eq!((pos.x, pos.y), (1122.0, 545.0));
    }

    /// Verifies dismissing from the owning toplevel closes the entire menu chain deepest-first.
    #[test]
    fn dismissing_a_chain_takes_every_menu_in_it_deepest_first() {
        assert_eq!(
            menus_to_dismiss(&chain(), TOPLEVEL),
            vec![SUBMENU, MENU],
            "the toplevel losing focus dismisses every menu it owns, submenu before parent"
        );
    }

    /// Verifies dismissing from a submenu also closes its parent menu.
    #[test]
    fn dismissing_from_inside_the_chain_still_takes_the_whole_chain() {
        assert_eq!(menus_to_dismiss(&chain(), SUBMENU), vec![SUBMENU, MENU]);

        // Close-requested menu windows must also dismiss their full chain via `dismiss_chain_if_menu`.
        let run = include_str!("shell2/run.rs");
        let close_site = run
            .split_once("if window.close_requested() {")
            .expect("the shell honours close_requested")
            .1;
        let close_site = &close_site[..close_site.find("}\n").unwrap_or(close_site.len())];
        assert!(
            close_site.contains("dismiss_chain_if_menu"),
            "closing a menu must take its chain with it, not just itself"
        );
    }

    /// Verifies chain dismissal never includes the owning toplevel window.
    #[test]
    fn a_dismissal_never_names_the_window_that_owns_the_chain() {
        for from in [TOPLEVEL, MENU, SUBMENU] {
            assert!(
                !menus_to_dismiss(&chain(), from).contains(&TOPLEVEL),
                "dismissing from {from:#x} must not close the toplevel"
            );
        }
    }

    /// Verifies dismissing an empty or non-menu chain is a no-op.
    #[test]
    fn dismissing_an_already_empty_chain_is_a_no_op() {
        let alone = vec![MenuChainLink {
            id: TOPLEVEL,
            parent: 0,
            is_menu: false,
        }];
        assert!(menus_to_dismiss(&alone, TOPLEVEL).is_empty());
        assert!(menus_to_dismiss(&[], TOPLEVEL).is_empty());
    }

    /// Verifies hovering the same parent item does not open a duplicate submenu while switching items does.
    #[test]
    fn a_hover_opens_one_submenu_and_re_hovering_the_same_item_opens_none() {
        assert!(
            should_open_submenu(None, 3),
            "nothing open yet: the hover opens the submenu"
        );
        assert!(
            !should_open_submenu(Some(3), 3),
            "item 3's submenu is already on screen; this hover must not open a second window"
        );
        assert!(
            should_open_submenu(Some(3), 5),
            "a different parent item opens its own submenu"
        );
    }
}

/// Where a menu a callback opened appears when the callback named no
/// position (`CallbackInfo::open_menu`, `TimerCallbackInfo::open_menu`).
/// Pure: the cursor and the anchor are handed in, so these run headless.
#[cfg(test)]
mod open_position_tests {
    use super::*;

    fn cursor() -> Option<LogicalPosition> {
        Some(LogicalPosition::new(300.0, 200.0))
    }

    /// Verifies `open_menu` without an explicit position opens at the cursor for cursor-relative strategies.
    #[test]
    fn a_menu_opened_without_a_position_opens_at_the_cursor() {
        let pos =
            resolve_open_menu_position(None, MenuPopupPosition::AutoCursor, cursor(), None);
        assert_eq!((pos.x, pos.y), (300.0, 200.0));
        // Every cursor-relative strategy starts from the pointer too; the
        // backend decides the side.
        for strategy in [
            MenuPopupPosition::BottomLeftOfCursor,
            MenuPopupPosition::BottomRightOfCursor,
            MenuPopupPosition::TopLeftOfCursor,
            MenuPopupPosition::TopRightOfCursor,
        ] {
            let pos = resolve_open_menu_position(None, strategy, cursor(), None);
            assert_eq!((pos.x, pos.y), (300.0, 200.0), "{strategy:?}");
        }
    }

    /// A position the callback named (`open_menu_at`, `open_menu_for_node`)
    /// is where the menu opens, whatever the menu's own strategy and
    /// wherever the pointer is.
    #[test]
    fn a_menu_opened_at_an_explicit_position_keeps_it() {
        let named = Some(LogicalPosition::new(40.0, 60.0));
        for strategy in [
            MenuPopupPosition::AutoCursor,
            MenuPopupPosition::AutoHitRect,
            MenuPopupPosition::BottomOfHitRect,
        ] {
            let pos = resolve_open_menu_position(named, strategy, cursor(), None);
            assert_eq!((pos.x, pos.y), (40.0, 60.0), "{strategy:?}");
        }
    }

    /// A hit-rect strategy hangs the menu off the anchor's bottom-left
    /// corner, as `open_menu_for_node` does; without an anchor it falls back
    /// to the pointer rather than to the window's corner.
    #[test]
    fn a_hit_rect_menu_without_a_position_hangs_off_its_anchor_or_the_cursor() {
        let anchor = Some(LogicalRect::new(
            LogicalPosition::new(100.0, 50.0),
            LogicalSize::new(120.0, 24.0),
        ));
        let pos =
            resolve_open_menu_position(None, MenuPopupPosition::AutoHitRect, cursor(), anchor);
        assert_eq!((pos.x, pos.y), (100.0, 74.0));
        let pos =
            resolve_open_menu_position(None, MenuPopupPosition::BottomOfHitRect, cursor(), None);
        assert_eq!((pos.x, pos.y), (300.0, 200.0));
    }

    /// Verifies menu placement falls back to `(0, 0)` when neither cursor nor anchor is available.
    #[test]
    fn a_menu_with_nothing_to_open_at_opens_at_the_origin() {
        let pos = resolve_open_menu_position(None, MenuPopupPosition::AutoCursor, None, None);
        assert_eq!((pos.x, pos.y), (0.0, 0.0));
    }
}
