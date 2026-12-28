//! Linux windowing backend selector (X11 vs. Wayland).
//!
//! Selects between X11 and Wayland at runtime or via environment variables
//! ([`BackendType`], [`LinuxWindow::select_backend`]). When built with `x11-macos` (`az_x11`
//! on macOS for XQuartz via `AZ_BACKEND=x11`), only the X11 variant is compiled and `system_style`
//! and D-Bus modules act as inert stubs.

pub mod common;
/// libgtk-3's input method context, loaded when a text field first has a caret to hand over (not at window creation).
pub(crate) mod gtk_im;
/// The switches of the Linux shell, typed (read once at the start of the app).
pub mod linux_settings;
pub mod registry;
pub mod resources;
pub(crate) mod system_icons;
#[cfg(target_os = "linux")]
pub(crate) mod system_style;
pub mod timer;

/// Stub `system_style` for X11 on macOS: keeps the startup `SystemStyle` without GNOME/KDE portal watchers.
#[cfg(not(target_os = "linux"))]
pub(crate) mod system_style {
    /// Returns `-1` (no portal wake fd on macOS).
    pub(crate) fn theme_wake_fd(_env: &crate::desktop::platform_settings::PlatformEnv) -> i32 {
        -1
    }

    /// No-op on macOS.
    pub(crate) fn drain_theme_wake() {}

    /// The desktop theme is never observed changing.
    pub(crate) fn adopt_observed_theme(
        _common: &mut crate::desktop::shell2::common::event::CommonWindowState,
    ) -> Option<std::sync::Arc<azul_css::system::SystemStyle>> {
        None
    }

    /// The desktop's accessibility settings are not watched on macOS: a watcher that never says anything (the
    /// settings are read at the start only), so the X11 window has the same field and the same calls everywhere.
    pub(crate) struct PreferenceWatcher;

    impl PreferenceWatcher {
        /// Nothing to watch.
        pub(crate) fn start(
            _env: &crate::desktop::platform_settings::PlatformEnv,
            _at_the_start: crate::desktop::shell2::common::style_discovery::DesktopAnswer,
        ) -> Self {
            Self
        }

        /// Never finds a change.
        pub(crate) fn newest(&self) -> Option<SettingsReport> {
            None
        }
    }

    /// As in the Linux module: what a watcher reports.
    pub(crate) struct SettingsReport {
        pub(crate) preferences: azul_css::accessibility::AccessibilityPreferences,
        pub(crate) palette: PaletteNews,
    }

    /// As in the Linux module: whether the accent or the selection colour moved, and the style then.
    #[allow(dead_code)] // nobody reports here, the X11 window matches on both
    pub(crate) enum PaletteNews {
        Same,
        Moved(Box<azul_css::system::SystemStyle>),
    }

    /// The style stays the one of the start.
    pub(crate) fn in_the_language_of(
        common: &crate::desktop::shell2::common::event::CommonWindowState,
        _style: azul_css::system::SystemStyle,
    ) -> std::sync::Arc<azul_css::system::SystemStyle> {
        std::sync::Arc::clone(&common.system_style)
    }
}

/// D-Bus dynamic loader (used by GNOME menus).
pub mod dbus;

/// GNOME native menu integration via D-Bus (`dlopen`).
pub mod gnome_menu;

/// Wayland implementation
#[cfg(target_os = "linux")]
pub mod wayland;
/// X11 implementation
pub mod x11;

/// `<webview>`: WPE WebKit through dlopen (X11 and Wayland alike).
pub mod webview;
#[cfg(test)]
mod webview_test;
#[cfg(test)]
mod x11_libs_test;
/// WPE WebKit's libraries and functions, loaded with dlopen.
pub mod wpe;
/// The thread WPE WebKit runs on.
mod wpe_thread;

use std::{cell::RefCell, sync::Arc};

use azul_core::refany::RefAny;
use azul_layout::window_state::WindowCreateOptions;
pub use resources::AppResources;

use super::common::{debug_server::LogCategory, event::SharedUndoManager, WindowError};
use crate::{desktop::platform_settings::PlatformEnv, log_info, log_warn};

/// Linux window - supports both X11 and Wayland
pub enum LinuxWindow {
    X11(x11::X11Window),
    #[cfg(target_os = "linux")]
    Wayland(wayland::WaylandWindow),
}

/// The event type for Linux windows.
#[derive(Debug, Clone, Copy)]
pub enum LinuxEvent {
    X11(x11::X11Event),
    #[cfg(target_os = "linux")]
    Wayland(wayland::WaylandEvent),
}

/// Transfers app threads and keyring operations from `closing` (already removed from the registry) to the first remaining window.
///
/// # Safety
///
/// Every pointer in the registry is a live window, and `closing` is not one of them.
pub(crate) unsafe fn hand_over_background_work(closing: &mut LinuxWindow) {
    use super::common::{event::PlatformWindow, thread_handover};

    fn hand_to<H: PlatformWindow>(closing: &mut LinuxWindow, heir: &mut H) -> bool {
        match closing {
            LinuxWindow::X11(w) => thread_handover::hand_over_background_work(w, heir),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => thread_handover::hand_over_background_work(w, heir),
        }
    }

    for wid in registry::get_all_window_ids() {
        let Some(heir) = (unsafe { registry::get_window(wid) }) else {
            continue;
        };
        if core::ptr::eq(heir.cast_const(), &*closing as *const LinuxWindow) {
            continue;
        }
        // SAFETY: a registered pointer is a live window, and not `closing`.
        let heir = unsafe { &mut *heir };
        let handed = match heir {
            LinuxWindow::X11(h) => hand_to(closing, h),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(h) => hand_to(closing, h),
        };
        if handed {
            return;
        }
    }
}

// Lifecycle methods (formerly on PlatformWindow V1 trait)
impl LinuxWindow {
    /// The session ends: the window is asked to close (`common::session_end`).
    pub(crate) fn ask_to_close_for_session_end(&mut self) {
        match self {
            LinuxWindow::X11(w) => w.ask_to_close_for_session_end(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.ask_to_close_for_session_end(),
        }
    }

    pub fn poll_event(&mut self) -> Option<LinuxEvent> {
        match self {
            LinuxWindow::X11(w) => w.poll_event().map(LinuxEvent::X11),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.poll_event().map(LinuxEvent::Wayland),
        }
    }

    // No generic `present()` here: X11 (`render_and_present`) and Wayland (`generate_frame_if_needed`) manage frame-callback latches and damage tracking separately.

    pub fn is_open(&self) -> bool {
        match self {
            LinuxWindow::X11(w) => w.is_open(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.is_open(),
        }
    }

    /// `true` if a callback requested this window close (`flags.close_requested`).
    pub fn close_requested(&self) -> bool {
        match self {
            LinuxWindow::X11(w) => w.close_requested(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.close_requested(),
        }
    }

    /// Runs `PlatformWindow::confirm_app_close` for app-initiated close requests (`CloseRequested` callbacks may veto and keep `close_requested` false).
    pub fn confirm_app_close(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        match self {
            LinuxWindow::X11(w) => {
                let _ = PlatformWindow::confirm_app_close(w, "x11.app_close");
            }
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => {
                let _ = PlatformWindow::confirm_app_close(w, "wayland.app_close");
            }
        }
    }

    /// Pumps `<webview>` placements, ops, input, reports, and frames when any web view exists or has pending work.
    pub fn pump_webviews(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        let busy = |lw: &azul_layout::window::LayoutWindow| {
            !lw.webviews.views().is_empty() || lw.webviews.has_pending_work()
        };
        match self {
            LinuxWindow::X11(w) => {
                if w.common.layout_window.as_ref().is_some_and(busy)
                    && PlatformWindow::pump_webviews(w)
                        != azul_core::events::ProcessEventResult::DoNothing
                {
                    w.request_redraw();
                }
            }
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => {
                if w.common.layout_window.as_ref().is_some_and(busy)
                    && PlatformWindow::pump_webviews(w)
                        != azul_core::events::ProcessEventResult::DoNothing
                {
                    w.request_redraw();
                }
            }
        }
    }

    /// Before closing a window that asked to close: if it is a menu, take
    /// the rest of its chain with it. Wayland's popups are dismissed through
    /// their own path.
    pub fn dismiss_chain_if_menu(&mut self) {
        match self {
            LinuxWindow::X11(w) => w.dismiss_chain_if_menu(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(_) => {}
        }
    }

    pub fn close(&mut self) {
        match self {
            LinuxWindow::X11(w) => w.close(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.close(),
        }
    }

    /// Executes pending menu picks once per turn after event dispatch and requests a redraw so follow-up actions (e.g., Quit) wake the loop.
    pub fn run_menu_picks(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        match self {
            LinuxWindow::X11(w) => {
                if !w.common.menu_picks.is_empty() {
                    let _ = PlatformWindow::run_menu_picks(w);
                    w.request_redraw();
                }
            }
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => {
                if !w.common.menu_picks.is_empty() {
                    let _ = PlatformWindow::run_menu_picks(w);
                    w.request_redraw();
                }
            }
        }
    }

    #[cfg(feature = "a11y")]
    pub fn process_accessibility_actions(&mut self) {
        match self {
            LinuxWindow::X11(w) => w.process_accessibility_actions(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.process_accessibility_actions(),
        }
    }

    pub fn request_redraw(&mut self) {
        match self {
            LinuxWindow::X11(w) => w.request_redraw(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.request_redraw(),
        }
    }
}

impl LinuxWindow {
    /// Create a new Linux window with shared resources.
    ///
    /// Allows sharing font cache, app data, and system styling across windows.
    pub fn new_with_resources(
        options: WindowCreateOptions,
        app_data: Arc<std::cell::RefCell<RefAny>>,
        undo_manager: SharedUndoManager,
        resources: Arc<AppResources>,
    ) -> Result<Self, WindowError> {
        // Clone resources and update app_data + undo_manager so every window
        // created from these resources shares the App's owned manager.
        let mut updated = (*resources).clone();
        updated.app_data = app_data;
        updated.undo_manager = undo_manager;
        let resources = Arc::new(updated);

        let settings = resources.app_shared.settings();
        match Self::select_backend(
            settings.shell.window.as_deref(),
            settings.shell.backend.as_deref(),
            &settings.platform,
        )? {
            BackendType::X11 => Ok(LinuxWindow::X11(x11::X11Window::new_with_resources(
                options, resources,
            )?)),
            #[cfg(target_os = "linux")]
            BackendType::Wayland => {
                // Fall back to X11 if Wayland initialization fails unless Wayland was explicitly requested.
                match wayland::WaylandWindow::new(options.clone(), resources.clone()) {
                    Ok(w) => Ok(LinuxWindow::Wayland(w)),
                    Err(e) => {
                        let forced = settings
                            .shell
                            .window
                            .as_deref()
                            .or(settings.shell.backend.as_deref())
                            .is_some_and(|b| b.eq_ignore_ascii_case("wayland"));
                        if forced {
                            return Err(e);
                        }
                        log_warn!(
                            LogCategory::Platform,
                            "[Linux] Wayland init failed ({:?}); falling back to X11",
                            e
                        );
                        Ok(LinuxWindow::X11(x11::X11Window::new_with_resources(
                            options, resources,
                        )?))
                    }
                }
            }
            // Only an explicit AZ_WINDOW=wayland reaches this off Linux: there
            // is no Wayland backend in the build, and no compositor to talk to.
            #[cfg(not(target_os = "linux"))]
            BackendType::Wayland => Err(WindowError::NoBackendAvailable),
        }
    }

    /// Selects the windowing backend (`X11` vs. `Wayland`), independent of the render backend in `AZ_BACKEND`.
    ///
    /// Priority: `AZ_WINDOW=x11|wayland|auto` > legacy `AZ_BACKEND=x11|wayland` > auto-detect
    /// (`WAYLAND_DISPLAY` -> Wayland, `DISPLAY` -> X11).
    pub fn select_backend(
        window: Option<&str>,
        backend: Option<&str>,
        env: &PlatformEnv,
    ) -> Result<BackendType, WindowError> {
        // Windowing preference: AZ_WINDOW takes precedence over legacy AZ_BACKEND=x11|wayland.
        let win_pref = window.or_else(|| {
            backend.filter(|b| matches!(b.to_lowercase().as_str(), "x11" | "wayland"))
        });
        if let Some(pref) = win_pref {
            match pref.to_lowercase().as_str() {
                "x11" => return Ok(BackendType::X11),
                "wayland" => return Ok(BackendType::Wayland),
                "auto" => {} // explicit auto-detect → fall through
                other => log_warn!(
                    LogCategory::Platform,
                    "Warning: Invalid AZ_WINDOW='{}', auto-detecting",
                    other
                ),
            }
        }

        // Try Wayland first (check for WAYLAND_DISPLAY)
        if env.wayland_display.is_some() {
            log_info!(
                LogCategory::Platform,
                "[Linux] Detected Wayland session, using Wayland backend"
            );
            return Ok(BackendType::Wayland);
        }

        // Use X11
        if env.display.is_some() {
            log_info!(LogCategory::Platform, "[Linux] Using X11 backend");
            return Ok(BackendType::X11);
        }

        Err(WindowError::NoBackendAvailable)
    }

    pub fn wait_for_events(&mut self) -> Result<(), WindowError> {
        match self {
            LinuxWindow::X11(w) => w.wait_for_events(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(w) => w.wait_for_events(),
        }
    }
}

/// Which display server protocol to use on Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackendType {
    X11,
    Wayland,
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
