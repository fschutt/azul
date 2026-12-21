//! Runtime application, dock, and window icons resolved from an icon-registry spec.
//!
//! Specs render through the icon registry pipeline to RGBA, supporting registered, SVG, or
//! emoji icons. Operations return [`IconOutcome`] because platforms differ in what is settable:
//!
//! - Windows: EXE resources cannot be updated at runtime without invalidating Authenticode; only
//!   live/unpinned window icons are settable. A window without an icon shows the program's own (resource 1).
//! - macOS: windows have no runtime icon (only document proxy icons), so window icons are no-ops;
//!   `NSApplication.applicationIconImage` is process-local and temporary across launches.
//! - Wayland: without `xdg-toplevel-icon-v1` (unsupported by Mutter/GNOME), window icons come
//!   from the `.desktop` file matched by `app_id`, not runtime pixels.

/// What a platform managed to do with an icon request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconOutcome {
    /// The icon is now showing.
    Applied,
    /// The platform has no such slot at all (a macOS window icon, a Wayland
    /// window icon with no `xdg-toplevel-icon-v1`). Not an error.
    Unsupported,
    /// The spec produced no icon, or no icon registry is registered.
    NotFound,
}

/// Sets the application icon (macOS Dock tile, or process-wide default window icon elsewhere).
///
/// `spec` is an icon-registry spec matching `<icon>`.
pub fn set_app_icon(
    spec: &str,
    provider: &azul_core::icon::SharedIconProvider,
    font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
) -> IconOutcome {
    #[cfg(target_os = "macos")]
    {
        macos::set_app_icon(spec, provider, font_manager)
    }
    #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
    {
        linux::set_app_icon(spec, provider, font_manager)
    }
    #[cfg(target_os = "windows")]
    {
        windows::set_app_icon(spec, provider, font_manager)
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        all(target_os = "linux", not(target_arch = "wasm32"))
    )))]
    {
        let _ = (spec, provider, font_manager);
        IconOutcome::Unsupported
    }
}

/// Sets the Dock or taskbar badge (`NSDockTile.badgeLabel` on macOS; `None` clears it).
///
/// Reports `Unsupported` on Windows and Linux.
pub fn set_badge(label: Option<&str>) -> IconOutcome {
    #[cfg(target_os = "macos")]
    {
        macos::set_badge(label)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = label;
        IconOutcome::Unsupported
    }
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
pub(crate) use linux::default_window_icons;
#[cfg(target_os = "windows")]
pub(crate) use windows::default_window_icons;

/// `spec` at each of `sizes`, as `(width, height, RGBA8)`. The sizes that cannot be drawn are left out.
#[cfg(any(target_os = "windows", all(target_os = "linux", not(target_arch = "wasm32"))))]
fn rendered(
    spec: &str,
    sizes: &[u32],
    provider: &azul_core::icon::SharedIconProvider,
    font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
) -> Vec<(u32, u32, Vec<u8>)> {
    sizes
        .iter()
        .filter_map(|size| crate::desktop::tray::render_named_icon(spec, *size, provider, font_manager))
        .map(|r| (r.width, r.height, r.rgba))
        .collect()
}

#[cfg(target_os = "windows")]
mod windows {
    use std::sync::{Arc, Mutex};

    use super::IconOutcome;

    /// The app icon for windows created after `set_app_icon`, as on X11.
    static DEFAULT_ICONS: Mutex<Option<Arc<Vec<(u32, u32, Vec<u8>)>>>> = Mutex::new(None);

    pub(crate) fn default_window_icons() -> Option<Arc<Vec<(u32, u32, Vec<u8>)>>> {
        DEFAULT_ICONS.lock().ok().and_then(|g| g.clone())
    }

    /// Renders `spec` for the title bar (16) and the taskbar (32), for live and future windows.
    pub(super) fn set_app_icon(
        spec: &str,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> IconOutcome {
        let icons = super::rendered(spec, &[16, 32], provider, font_manager);
        if icons.is_empty() {
            return IconOutcome::NotFound;
        }
        let icons = Arc::new(icons);
        if let Ok(mut g) = DEFAULT_ICONS.lock() {
            *g = Some(icons.clone());
        }
        crate::desktop::shell2::windows::set_icons_of_live_windows(&icons);
        IconOutcome::Applied
    }
}

/// Returns `None` on non-Linux X11 hosts (`x11-macos`).
///
/// `App::set_app_icon` does not populate `_NET_WM_ICON` on macOS because XQuartz owns X11 window Dock tiles.
#[cfg(all(az_x11, not(target_os = "linux")))]
pub(crate) fn default_window_icons() -> Option<std::sync::Arc<Vec<(u32, u32, Vec<u8>)>>> {
    None
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
mod linux {
    use std::sync::{Arc, Mutex};

    use super::IconOutcome;

    /// Rendered app icon (`(width, height, RGBA8)` per size) for windows created after `set_app_icon`.
    ///
    /// X11 window creation falls back to this when window options carry no icon.
    static DEFAULT_ICONS: Mutex<Option<Arc<Vec<(u32, u32, Vec<u8>)>>>> = Mutex::new(None);

    /// The process-default window icon (set via `App::set_app_icon`), for the
    /// X11 backend to apply at window creation.
    pub(crate) fn default_window_icons() -> Option<Arc<Vec<(u32, u32, Vec<u8>)>>> {
        DEFAULT_ICONS.lock().ok().and_then(|g| g.clone())
    }

    /// Renders `spec` at standard `_NET_WM_ICON` sizes (16, 32, 48, 128) for live and future X11 windows.
    ///
    /// Leaves Wayland windows untouched because pixel icons require `xdg-toplevel-icon-v1` (absent on KWin < 6.1 and Mutter).
    pub(super) fn set_app_icon(
        spec: &str,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> IconOutcome {
        let icons = super::rendered(spec, &[16, 32, 48, 128], provider, font_manager);
        if icons.is_empty() {
            return IconOutcome::NotFound;
        }
        let icons = Arc::new(icons);
        if let Ok(mut g) = DEFAULT_ICONS.lock() {
            *g = Some(icons.clone());
        }

        // Apply to every live X11 window now; count what actually took it.
        let mut applied = 0usize;
        let mut saw_wayland = false;
        for id in crate::desktop::shell2::linux::registry::get_all_window_ids() {
            let Some(ptr) = (unsafe { crate::desktop::shell2::linux::registry::get_window(id) })
            else {
                continue;
            };
            match unsafe { &mut *ptr } {
                crate::desktop::shell2::linux::LinuxWindow::X11(w) => {
                    w.apply_app_icon(&icons);
                    applied += 1;
                }
                crate::desktop::shell2::linux::LinuxWindow::Wayland(_) => {
                    saw_wayland = true;
                }
            }
        }
        if applied > 0 || !saw_wayland {
            // Applied to live windows, or parked for the windows to come on
            // an X11 session that has none open yet.
            IconOutcome::Applied
        } else {
            IconOutcome::Unsupported
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    use super::IconOutcome;

    /// Rendered at 1024 px (512 pt) so Mission Control, the About panel, and 128 pt Dock tiles never upscale.
    const APP_ICON_PIXELS: u32 = 1024;
    const APP_ICON_POINTS: u32 = 512;

    pub(super) fn set_app_icon(
        spec: &str,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> IconOutcome {
        let Some(mtm) = MainThreadMarker::new() else {
            return IconOutcome::Unsupported;
        };
        let Some(rendered) =
            crate::desktop::tray::render_named_icon(spec, APP_ICON_PIXELS, provider, font_manager)
        else {
            return IconOutcome::NotFound;
        };
        let Some(image) = crate::desktop::tray::macos::nsimage_from_rgba(
            &rendered.rgba,
            rendered.width,
            rendered.height,
            APP_ICON_POINTS,
            mtm,
        ) else {
            return IconOutcome::NotFound;
        };

        let app = NSApplication::sharedApplication(mtm);
        // Full-color image (not a template image, so AppKit never tints it).
        // macOS 26 enforces a squircle on bundle icons only, leaving runtime applicationIconImage unclipped.
        unsafe { app.setApplicationIconImage(Some(&image)) };
        IconOutcome::Applied
    }

    pub(super) fn set_badge(label: Option<&str>) -> IconOutcome {
        let Some(mtm) = MainThreadMarker::new() else {
            return IconOutcome::Unsupported;
        };
        let app = NSApplication::sharedApplication(mtm);
        let tile = unsafe { app.dockTile() };
        unsafe {
            match label {
                Some(l) => tile.setBadgeLabel(Some(&NSString::from_str(l))),
                None => tile.setBadgeLabel(None),
            }
            // Required: NSDockTile does not redraw automatically after setBadgeLabel.
            tile.display();
        }
        IconOutcome::Applied
    }
}
