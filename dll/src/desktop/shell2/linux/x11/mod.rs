//! X11 shell backend for Linux (`shell2` architecture).
//!
//! [`X11Window`] implements [`PlatformWindow`] and manages the X11 display connection,
//! core/XI2 event dispatch, EGL/WebRender or CPU rendering, IME, XDND, tooltips, and GNOME menus.
//!
//! Entry points:
//! - [`X11Window::poll_event`] -- non-blocking event poll for the active loop.
//! - [`X11Window::wait_for_events`] -- blocking `poll(2)` on X11, D-Bus, and timerfds.
//! - [`X11Window::render_and_present`] -- layout update, WebRender/CPU render, and present.
//!
//! Also builds on macOS (`x11-macos` / XQuartz), where `LinuxWindow` only has the `X11` variant.
#![cfg_attr(
    not(target_os = "linux"),
    allow(unreachable_patterns, irrefutable_let_patterns)
)]


use crate::desktop::shell2::common::window_top::{MoveRefusal, WindowMenu, WindowMove};
use crate::impl_platform_window_getters;

#[cfg(target_os = "linux")]
pub mod accessibility;
/// Stub accessibility adapter for non-Linux builds (no AT-SPI bus or `accesskit_unix`).
#[cfg(not(target_os = "linux"))]
pub mod accessibility {
    #[cfg(feature = "a11y")]
    use accesskit::{ActionRequest, TreeUpdate};
    #[cfg(feature = "a11y")]
    use azul_core::dom::{AccessibilityAction, DomId, NodeId};

    /// Inert off Linux: see the module docs.
    #[derive(Debug, Clone, Copy, Default)]
    pub struct LinuxAccessibilityAdapter;

    impl LinuxAccessibilityAdapter {
        pub fn new() -> Self {
            Self
        }

        pub fn initialize(&mut self, _window_name: &str) -> Result<(), String> {
            Ok(())
        }

        #[cfg(feature = "a11y")]
        pub fn update_tree(&self, _tree_update: TreeUpdate) {}

        pub fn set_focus(&self, _has_focus: bool) {}

        pub fn set_root_window_bounds(&self, _x: f64, _y: f64, _width: f64, _height: f64) {}

        #[cfg(feature = "a11y")]
        pub fn take_pending_actions(&self) -> Vec<ActionRequest> {
            Vec::new()
        }

        #[cfg(feature = "a11y")]
        pub fn poll_action(&self) -> Option<(DomId, NodeId, AccessibilityAction)> {
            None
        }
    }
}
#[cfg(target_os = "linux")]
pub mod clipboard;
/// X11 on a macOS host: the selections through XQuartz's pasteboard bridge
/// instead of the `x11-clipboard` transport - the file says why.
#[cfg(not(target_os = "linux"))]
#[path = "clipboard_xquartz.rs"]
pub mod clipboard;
pub mod defines;
pub mod dlopen;
pub mod events;
pub mod gl;
pub mod menu;
mod shm;
pub mod tooltip;

use std::{
    cell::RefCell,
    ffi::{c_void, CStr, CString},
    os::raw::{c_char, c_int, c_long, c_uint, c_ulong},
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
};

use azul_core::{
    callbacks::LayoutCallbackInfo,
    dom::DomId,
    events::{MouseButton, ProcessEventResult},
    geom::{LogicalPosition, LogicalSize, PhysicalSize},
    gl::{GlContextPtr, OptionGlContextPtr},
    hit_test::DocumentId,
    refany::RefAny,
    resources::{AppConfig, DpiScaleFactor, IdNamespace, ImageCache, RendererResources},
    window::{
        HwAcceleration, KeyboardState, Monitor, MouseCursorType, MouseState, RawWindowHandle,
        RendererType, WindowDecorations, XlibHandle,
    },
};
use azul_css::corety::OptionU32;
use azul_layout::{
    managers::hover::InputPointId,
    window::LayoutWindow,
    window_state::{FullWindowState, WindowCreateOptions},
    ScrollbarDragState,
};
use rust_fontconfig::FcFontCache;
use webrender::Renderer as WrRenderer;

use self::{
    defines::*,
    dlopen::{Egl, Library, Xkb, Xlib},
};
use super::common::gl::GlFunctions;
use crate::desktop::shell2::common::debug_server::LogCategory;

/// `ConfigureNotify` events received; drag-resizes emit one per frame.
pub(super) static CONFIGURES_SEEN: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
use super::super::common::CSS_BREAKPOINTS;
use crate::{
    desktop::{
        shell2::common::{
            event::{self, PlatformWindow},
            WindowError,
        },
        wr_translate2::{self, AsyncHitTester, Notifier, WrRenderApi},
    },
    log_debug, log_error, log_info, log_trace, log_warn,
};

/// Fallback background color (blue) used when CPU rendering is not available.
const CPU_FALLBACK_BG_COLOR: std::os::raw::c_ulong = 0x0000FF;

/// Name of a core X11 protocol error code (`BadRequest`..`BadImplementation`),
/// or `"<extension error>"` for extension codes outside `1..=17`.
fn x11_error_name(code: u8) -> &'static str {
    match code {
        0 => "Success",
        1 => "BadRequest",
        2 => "BadValue",
        3 => "BadWindow",
        4 => "BadPixmap",
        5 => "BadAtom",
        6 => "BadCursor",
        7 => "BadFont",
        8 => "BadMatch",
        9 => "BadDrawable",
        10 => "BadAccess",
        11 => "BadAlloc",
        12 => "BadColor",
        13 => "BadGC",
        14 => "BadIDChoice",
        15 => "BadName",
        16 => "BadLength",
        17 => "BadImplementation",
        _ => "<extension error>",
    }
}

/// Name of a core X11 request opcode (opcodes above 127 belong to extensions).
fn x11_request_name(opcode: u8) -> &'static str {
    match opcode {
        1 => "CreateWindow",
        2 => "ChangeWindowAttributes",
        3 => "GetWindowAttributes",
        4 => "DestroyWindow",
        8 => "MapWindow",
        10 => "UnmapWindow",
        12 => "ConfigureWindow",
        14 => "GetGeometry",
        15 => "QueryTree",
        16 => "InternAtom",
        18 => "ChangeProperty",
        20 => "GetProperty",
        22 => "SetSelectionOwner",
        23 => "GetSelectionOwner",
        24 => "ConvertSelection",
        25 => "SendEvent",
        26 => "GrabPointer",
        28 => "GrabButton",
        31 => "GrabKeyboard",
        38 => "QueryPointer",
        42 => "SetInputFocus",
        53 => "CreatePixmap",
        54 => "FreePixmap",
        55 => "CreateGC",
        56 => "ChangeGC",
        60 => "FreeGC",
        62 => "CopyArea",
        70 => "PolyFillRectangle",
        72 => "PutImage",
        73 => "GetImage",
        93 => "CreateColormap",
        98 => "QueryExtension",
        _ if opcode >= 128 => "<extension request>",
        _ => "<core request>",
    }
}

extern "C" fn x11_error_handler(_display: *mut Display, event: *mut XErrorEvent) -> c_int {
    let error = unsafe { *event };
    log_error!(
        LogCategory::Platform,
        "[X11 Error] {} ({}) from {} (opcode {}.{}), resource {:#x}, serial {}",
        x11_error_name(error.error_code),
        error.error_code,
        x11_request_name(error.request_code),
        error.request_code,
        error.minor_code,
        error.resourceid,
        error.serial,
    );
    // Return 0 to indicate the error has been handled (don't terminate)
    0
}

/// Tracks the current rendering mode of the window.
enum RenderMode {
    Gpu(gl::GlContext, GlFunctions),
    Cpu(Option<GC>), // Option to hold the Graphics Context
    /// Teardown state: the GL context / graphics context has been released
    /// (`X11Window::release_graphics`, before the X window and display it
    /// depends on go). Set only on the way out; never rendered in this state.
    None,
}

/// Load XRandR and subscribe to screen change notifications, returning the event base.
fn try_subscribe_xrandr(display: *mut Display, root: Window) -> Option<i32> {
    use crate::desktop::shell2::{
        common::{
            dlopen::load_first_available,
            x11_host::{candidates, X11Lib},
            DynamicLibrary,
        },
        linux::x11::dlopen::Library,
    };

    type XRRQueryExtensionFn = unsafe extern "C" fn(
        *mut Display,
        *mut std::ffi::c_int,
        *mut std::ffi::c_int,
    ) -> std::ffi::c_int;
    type XRRSelectInputFn = unsafe extern "C" fn(*mut Display, Window, std::ffi::c_int);

    const RR_SCREEN_CHANGE_NOTIFY_MASK: std::ffi::c_int = 1 << 0;

    unsafe {
        let xrandr_lib = load_first_available::<Library>(candidates(X11Lib::Xrandr)).ok()?;

        let query_extension: XRRQueryExtensionFn =
            xrandr_lib.get_symbol("XRRQueryExtension").ok()?;
        let select_input: XRRSelectInputFn = xrandr_lib.get_symbol("XRRSelectInput").ok()?;

        let mut event_base: std::ffi::c_int = 0;
        let mut error_base: std::ffi::c_int = 0;
        if (query_extension)(display, &mut event_base, &mut error_base) == 0 {
            return None; // XRandR not available
        }

        // Subscribe to screen change events on the root window
        (select_input)(display, root, RR_SCREEN_CHANGE_NOTIFY_MASK);

        log_debug!(
            LogCategory::Platform,
            "[X11] XRandR screen change notifications enabled (event_base={})",
            event_base
        );

        // Keep the library loaded (leak it intentionally, we need the symbols alive)
        std::mem::forget(xrandr_lib);

        Some(event_base)
    }
}

/// Detect the initial DPI for a new window (96 = scale 1.0).
///
/// `WindowSize.dimensions` is logical while X11 wire coordinates are physical pixels (`size.dpi / 96`).
/// Priority: `Xft.dpi` from xrdb (honored even below 96 if explicit), then the monitor scale
/// factor quantized to 25% steps and floored at 1.0 (so low-DPI EDID sizes do not shrink UI), else 96.
fn detect_initial_dpi(xlib: &Xlib, display: *mut Display) -> u32 {
    // 1. Xft.dpi from the RESOURCE_MANAGER property (xrdb database).
    if let Some(dpi) = xft_dpi(xlib, display) {
        return dpi;
    }

    // 2. Monitor cache scale (mm-based estimate) — quantized to 0.25 steps.
    let monitors = crate::desktop::display::get_monitors();
    if let Some(m) = monitors
        .as_slice()
        .iter()
        .find(|m| m.is_primary_monitor)
        .or_else(|| monitors.as_slice().first())
    {
        let quantized = ((m.scale_factor * 4.0).round() / 4.0).max(1.0);
        if quantized > 0.0 {
            return (quantized * 96.0) as u32;
        }
    }

    // 3. Standard baseline.
    96
}

/// Read `Xft.dpi` from the X resource database, if set (sanity-clamped to
/// 48..=480). Returns `None` when unset, unparsable, or the (optional)
/// `XResourceManagerString` symbol is missing.
fn xft_dpi(xlib: &Xlib, display: *mut Display) -> Option<u32> {
    let resource_manager_string = xlib.XResourceManagerString?;
    let s = unsafe { resource_manager_string(display) };
    if s.is_null() {
        return None;
    }
    let txt = unsafe { CStr::from_ptr(s) }.to_str().ok()?;
    for line in txt.lines() {
        if let Some(v) = line.strip_prefix("Xft.dpi:") {
            if let Ok(dpi) = v.trim().parse::<f32>() {
                if (48.0..=480.0).contains(&dpi) {
                    return Some(dpi.round() as u32);
                }
            }
        }
    }
    None
}

/// Hostname for `WM_CLIENT_MACHINE` from `/proc/sys/kernel/hostname` (or `gethostname(3)` off-Linux).
fn client_machine_name() -> String {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|h| h.trim().to_string())
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut buf = [0 as c_char; 256];
        if unsafe { libc::gethostname(buf.as_mut_ptr(), buf.len()) } != 0 {
            return String::new();
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let bytes: Vec<u8> = buf[..len].iter().map(|&c| c as u8).collect();
        String::from_utf8_lossy(&bytes).trim().to_string()
    }
}

/// Wire bytes for an X11 window title, truncated at any interior NUL instead of failing.
fn window_title_bytes(title: &str) -> Vec<u8> {
    let end = title.find('\0').unwrap_or(title.len());
    title[..end].as_bytes().to_vec()
}

#[cfg(test)]
mod window_title_tests {
    use super::window_title_bytes;

    #[test]
    fn a_title_survives_its_non_ascii_characters() {
        // _NET_WM_NAME carries UTF-8 bytes that WM_NAME (STRING) cannot represent.
        assert_eq!(window_title_bytes("Übersicht — 日本語"), "Übersicht — 日本語".as_bytes());
    }

    #[test]
    fn an_interior_nul_truncates_instead_of_panicking() {
        assert_eq!(window_title_bytes("doc\0evil"), b"doc");
        assert!(window_title_bytes("\0").is_empty());
    }
}

/// Executable identity name from `desktop::app_identity` for `WM_CLASS` fallback.
fn current_exe_name() -> String {
    crate::desktop::app_identity::current().desktop_entry()
}

/// `WM_CLASS` property payload (`instance\0class\0`) used by taskbars, docks, and WM rules.
fn wm_class_payload(supplied: Option<(&str, &str)>, exe: &str) -> Vec<u8> {
    let (instance, class) = match supplied {
        Some((i, c)) if !i.is_empty() || !c.is_empty() => (i.to_string(), c.to_string()),
        _ => {
            let instance = if exe.is_empty() { "azul" } else { exe };
            let mut chars = instance.chars();
            let class = chars.next().map_or_else(String::new, |f| {
                f.to_uppercase().collect::<String>() + chars.as_str()
            });
            (instance.to_string(), class)
        }
    };
    let mut data = Vec::with_capacity(instance.len() + class.len() + 2);
    data.extend_from_slice(instance.as_bytes());
    data.push(0);
    data.extend_from_slice(class.as_bytes());
    data.push(0);
    data
}

#[cfg(test)]
mod wm_class_tests {
    use super::wm_class_payload;

    fn parts(data: &[u8]) -> Vec<String> {
        data.split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    }

    #[test]
    fn a_window_has_a_class_even_when_the_app_supplies_none() {
        // Always write WM_CLASS so taskbars and docks can group and iconify the window.
        let data = wm_class_payload(None, "AzWidgets");
        assert_eq!(parts(&data), vec!["AzWidgets", "AzWidgets"]);
        assert_eq!(data.last(), Some(&0), "both strings are NUL-terminated");
        assert_eq!(data.iter().filter(|b| **b == 0).count(), 2);
    }

    #[test]
    fn the_class_is_the_instance_with_an_initial_capital() {
        assert_eq!(parts(&wm_class_payload(None, "azwidgets")), vec!["azwidgets", "Azwidgets"]);
    }

    #[test]
    fn what_the_app_supplies_wins() {
        assert_eq!(
            parts(&wm_class_payload(Some(("inkscape", "Inkscape")), "AzWidgets")),
            vec!["inkscape", "Inkscape"]
        );
    }

    #[test]
    fn a_nameless_executable_still_produces_a_usable_pair() {
        // `current_exe()` can fail; the property is still owed.
        assert_eq!(parts(&wm_class_payload(None, "")), vec!["azul", "Azul"]);
        assert_eq!(parts(&wm_class_payload(Some(("", "")), "")), vec!["azul", "Azul"]);
    }
}

/// Publish `_NET_WM_ICON` in EWMH format (`[w, h, 0xAARRGGBB pixels...]`, straight alpha).
///
/// Xlib's `XChangeProperty` with `format = 32` reads `c_ulong` elements (8 bytes on LP64), not `u32`.
unsafe fn apply_net_wm_icon(
    xlib: &Xlib,
    display: *mut defines::Display,
    window: defines::Window,
    icons: &[(u32, u32, &[u8])],
) {
    use std::os::raw::c_ulong;

    if icons.is_empty() {
        return;
    }

    let mut data: Vec<c_ulong> = Vec::new();
    for (w, h, rgba) in icons {
        let (w, h) = (*w as usize, *h as usize);
        // A truncated buffer would be read past the end below; skip rather than
        // publish a half-decoded icon.
        if w == 0 || h == 0 || rgba.len() < w * h * 4 {
            continue;
        }
        data.push(w as c_ulong);
        data.push(h as c_ulong);
        for px in rgba[..w * h * 4].chunks_exact(4) {
            let (r, g, b, a) = (
                px[0] as c_ulong,
                px[1] as c_ulong,
                px[2] as c_ulong,
                px[3] as c_ulong,
            );
            data.push((a << 24) | (r << 16) | (g << 8) | b);
        }
    }
    if data.is_empty() {
        return;
    }

    let atom = (xlib.XInternAtom)(display, b"_NET_WM_ICON\0".as_ptr() as *const c_char, 0);
    if atom == 0 {
        return;
    }

    (xlib.XChangeProperty)(
        display,
        window,
        atom,
        defines::XA_CARDINAL,
        32,
        defines::PropModeReplace,
        data.as_ptr() as *const u8,
        data.len() as i32,
    );
}

/// Return the `_MOTIF_WM_HINTS` decoration bitmask for a decoration mode.
///
/// Returns `0` when client-side chrome or title hiding is requested: xfwm4, Metacity, and KWin
/// treat any border bit as a request for a full server caption. Also drives the CSD resize band.
pub(super) const fn motif_decor_bits(
    decorations: azul_core::window::WindowDecorations,
) -> std::os::raw::c_long {
    match decorations {
        // Request 0 (no frame): any border bit causes X11 WMs to draw a full titlebar.
        azul_core::window::WindowDecorations::None
        | azul_core::window::WindowDecorations::NoTitle => 0,
        // Motif hints cannot request a title without buttons, so draw the title software-side.
        azul_core::window::WindowDecorations::NoControls => 0,
        _ => 1, // Normal / NoTitleAutoInject: full WM decorations
    }
}

/// Set `_MOTIF_WM_HINTS` (no EWMH replacement exists; `format = 32` uses `c_long` fields on Xlib).
unsafe fn apply_motif_wm_hints(
    xlib: &Xlib,
    display: *mut defines::Display,
    window: defines::Window,
    decorations: azul_core::window::WindowDecorations,
) {
    use std::os::raw::c_long;

    #[repr(C)]
    struct MotifWmHints {
        flags: c_long,
        functions: c_long,
        decorations: c_long,
        input_mode: c_long,
        status: c_long,
    }
    const MWM_HINTS_DECORATIONS: c_long = 1 << 1;
    let deco_bits: c_long = motif_decor_bits(decorations);
    let hints = MotifWmHints {
        flags: MWM_HINTS_DECORATIONS,
        functions: 0,
        decorations: deco_bits,
        input_mode: 0,
        status: 0,
    };
    let atom = (xlib.XInternAtom)(display, b"_MOTIF_WM_HINTS\0".as_ptr() as *const c_char, 0);
    if atom == 0 {
        return;
    }
    (xlib.XChangeProperty)(
        display,
        window,
        atom,
        atom, // property type = the _MOTIF_WM_HINTS atom itself
        32,
        defines::PropModeReplace,
        &hints as *const MotifWmHints as *const u8,
        5,
    );
}

/// Returns: (window_handle, has_argb_visual, optional_colormap)
fn try_create_argb_window(
    xlib: &Rc<Xlib>,
    xrender: Option<&Rc<dlopen::Xrender>>,
    display: *mut Display,
    screen: std::ffi::c_int,
    root: Window,
    size: &azul_core::window::WindowSize,
    attributes: &mut XSetWindowAttributes,
    event_mask: std::ffi::c_long,
) -> Option<(Window, bool, Option<Colormap>)> {
    use defines::{
        AllocNone, CWBackPixmap, CWBorderPixel, CWColormap, CWEventMask, CWOverrideRedirect,
        InputOutput, TrueColor, XVisualInfo,
    };

    let xrender = xrender?;

    // Try to find a 32-bit TrueColor visual with alpha channel
    let mut visual_info: XVisualInfo = unsafe { std::mem::zeroed() };
    let found =
        unsafe { (xlib.XMatchVisualInfo)(display, screen, 32, TrueColor, &mut visual_info) };

    if found == 0 {
        log_debug!(
            LogCategory::Platform,
            "[X11] No 32-bit TrueColor visual found"
        );
        return None;
    }

    // Check with XRender if this visual has an alpha mask
    let pict_format = unsafe { (xrender.XRenderFindVisualFormat)(display, visual_info.visual) };

    if pict_format.is_null() {
        log_debug!(
            LogCategory::Platform,
            "[X11] XRenderFindVisualFormat returned null"
        );
        return None;
    }

    let alpha_mask = unsafe { (*pict_format).direct.alpha_mask };
    if alpha_mask == 0 {
        log_debug!(
            LogCategory::Platform,
            "[X11] Visual has no alpha mask (alphaMask=0)"
        );
        return None;
    }

    log_info!(
        LogCategory::Platform,
        "[X11] Found ARGB visual: depth={}, alphaMask={}",
        visual_info.depth,
        alpha_mask
    );

    // Create a colormap for this visual
    let colormap = unsafe { (xlib.XCreateColormap)(display, root, visual_info.visual, AllocNone) };

    if colormap == 0 {
        log_debug!(LogCategory::Platform, "[X11] XCreateColormap failed");
        return None;
    }

    // Set up window attributes for ARGB window
    attributes.colormap = colormap;
    attributes.background_pixmap = 0; // None
    attributes.border_pixel = 0;
    attributes.event_mask = event_mask;

    // Always include CWOverrideRedirect so XCreateWindow applies attributes.override_redirect.
    let attr_mask = CWColormap | CWBackPixmap | CWBorderPixel | CWEventMask | CWOverrideRedirect;

    // Create window with ARGB visual (X11 wire size in physical pixels)
    let phys_size = size.get_physical_size();
    let window = unsafe {
        (xlib.XCreateWindow)(
            display,
            root,
            0,
            0,
            phys_size.width.max(1),
            phys_size.height.max(1),
            0, // border_width
            visual_info.depth,
            InputOutput,
            visual_info.visual,
            attr_mask,
            attributes,
        )
    };

    if window == 0 {
        log_debug!(
            LogCategory::Platform,
            "[X11] XCreateWindow with ARGB visual failed"
        );
        // Clean up colormap
        unsafe { (xlib.XFreeColormap)(display, colormap) };
        return None;
    }

    log_info!(
        LogCategory::Platform,
        "[X11] Created window with ARGB visual for background transparency"
    );

    Some((window, true, Some(colormap)))
}

/// Idle timeout after the last continuous scroll event before ending a trackpad gesture.
///
/// XI2 has no scroll-stop event; 100 ms exceeds the 100-1000 Hz libinput report gap while staying responsive.
pub(super) const TRACKPAD_GESTURE_IDLE: std::time::Duration = std::time::Duration::from_millis(100);

/// Has the trackpad gesture that last scrolled at `last_scroll` gone quiet
/// long enough to call it over?
pub(super) fn trackpad_gesture_ended(
    last_scroll: Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    last_scroll.is_some_and(|t| now.saturating_duration_since(t) >= TRACKPAD_GESTURE_IDLE)
}

/// Clamp the `poll()` timeout in ms (`-1` = infinite) so a quiet trackpad gesture deadline can fire.
pub(super) fn poll_timeout_with_trackpad_deadline(
    timeout_ms: std::os::raw::c_int,
    last_scroll: Option<std::time::Instant>,
    now: std::time::Instant,
) -> std::os::raw::c_int {
    let Some(last_scroll) = last_scroll else {
        return timeout_ms;
    };
    let remaining =
        TRACKPAD_GESTURE_IDLE.saturating_sub(now.saturating_duration_since(last_scroll));
    // `.max(1)`: a deadline already reached must still let poll() return
    // immediately rather than be read as "block forever".
    let deadline_ms = (remaining.as_millis().min(i32::MAX as u128) as std::os::raw::c_int).max(1);
    if timeout_ms < 0 {
        deadline_ms
    } else {
        timeout_ms.min(deadline_ms)
    }
}

/// What a `MapNotify` owes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MapWork {
    /// The window has never been mapped: it owes its whole first frame,
    /// including the DOM.
    FirstMap,
    /// Subsequent map (unminimize, workspace switch, WM unmap/map): only a repaint is needed.
    Remap,
}

/// Record a `MapNotify` and return the work required for this mapping.
pub(super) fn record_map(has_been_mapped: &mut bool) -> MapWork {
    if *has_been_mapped {
        MapWork::Remap
    } else {
        *has_been_mapped = true;
        MapWork::FirstMap
    }
}

/// How a `ConfigureNotify` should learn the window's root-absolute origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AbsoluteOriginPlan {
    /// The event already carries it (a synthetic, WM-sent configure).
    UseEvent,
    /// Reuse the last resolved origin while another configure is still queued.
    Reuse(i32, i32),
    /// Ask the server: `XTranslateCoordinates`, one synchronous round trip.
    Translate,
}

/// Choose how to resolve root-absolute origin for a `ConfigureNotify`.
///
/// ICCCM synthetic configures carry root coordinates; real configures are parent-relative and
/// require `XTranslateCoordinates` unless superseded by another event already in `queued`.
pub(super) fn absolute_origin_plan(
    synthetic: bool,
    queued: std::os::raw::c_int,
    last_resolved: Option<(i32, i32)>,
    can_translate: bool,
) -> AbsoluteOriginPlan {
    if synthetic || !can_translate {
        return AbsoluteOriginPlan::UseEvent;
    }
    match last_resolved {
        Some((x, y)) if queued > 0 => AbsoluteOriginPlan::Reuse(x, y),
        _ => AbsoluteOriginPlan::Translate,
    }
}
/// Tablet pad ring or strip valuator and its normalization range (`Abs Wheel`/`Ring`/`Strip`).
#[derive(Debug, Clone, Copy, Default)]
struct PadAxes {
    /// `(valuator number, min, max)` of the ring or strip, if the pad has one.
    ring: Option<(i32, f64, f64)>,
}

/// XI2 valuator indices and ranges for a tablet stylus (`-1` = unsupported axis).
#[derive(Debug, Clone, Copy)]
struct PenAxes {
    /// `Abs Pressure`.
    pressure: i32,
    /// `Abs Tilt X` / `Abs Tilt Y`, already in degrees.
    tilt_x: i32,
    tilt_y: i32,
    /// Upper bound of the pressure axis, for normalising to 0..1.
    pressure_max: f64,
    /// `Abs Distance` -- tip hover distance above the surface (for hover previews).
    distance: i32,
    /// Upper bound of the distance axis, for normalising to 0..1.
    distance_max: f64,
}

impl Default for PenAxes {
    fn default() -> Self {
        Self {
            pressure: -1,
            tilt_x: -1,
            tilt_y: -1,
            // Not 0: these divide, and a device that reports an axis with no
            // usable range must not turn every sample into NaN or infinity.
            pressure_max: 1.0,
            distance: -1,
            distance_max: 1.0,
        }
    }
}

/// XI2.1 smooth-scroll valuators for one device (deltas are `(new - last) / increment`).
#[derive(Debug, Clone, Copy, Default)]
struct ScrollAxes {
    /// `(valuator number, increment)` of the vertical axis.
    vert: Option<(i32, f64)>,
    horiz: Option<(i32, f64)>,
    source: ScrollSource,
}

#[derive(Debug, Clone, Copy, Default)]
enum ScrollSource {
    #[default]
    Unknown,
    Wheel,
    Continuous,
}

impl ScrollSource {
    fn from_device(name: &str, touch: bool, methods: Option<&[u8]>) -> Self {
        if touch
            || name.contains("touchpad")
            || name.contains("trackpad")
            || name.contains("glidepoint")
        {
            return Self::Continuous;
        }
        // libinput Scroll Method Enabled lists two-finger, edge and
        // button scrolling. With all three off, wheel motion can still
        // arrive in fractions of a detent (e.g. a Logitech M705).
        match methods {
            Some([0, 0, 0]) => Self::Wheel,
            None if name.contains("mouse") => Self::Wheel,
            _ => Self::Unknown,
        }
    }
}

/// `ModN` bit masks for Alt, Super, and AltGr on the current keyboard (refreshed on `MappingNotify`).
#[derive(Debug, Clone, Copy)]
struct ModifierMasks {
    alt: c_uint,
    super_key: c_uint,
    altgr: c_uint,
}

impl Default for ModifierMasks {
    fn default() -> Self {
        Self {
            alt: MOD1_MASK,
            super_key: MOD4_MASK,
            altgr: 0,
        }
    }
}

/// Query the server modifier map for Alt, Super, and AltGr, falling back to Mod1/Mod4.
fn query_modifier_masks(xlib: &Xlib, display: *mut Display) -> ModifierMasks {
    let mut masks = ModifierMasks::default();
    let (Some(get_mapping), Some(free_mapping), Some(to_keysym)) = (
        xlib.XGetModifierMapping,
        xlib.XFreeModifiermap,
        xlib.XkbKeycodeToKeysym,
    ) else {
        return masks;
    };

    unsafe {
        let map = (get_mapping)(display);
        if map.is_null() {
            return masks;
        }
        let per_mod = (*map).max_keypermod.max(0) as usize;
        let (mut alt, mut super_key, mut altgr) = (0u32, 0u32, 0u32);
        if !(*map).modifiermap.is_null() {
            // Row order is fixed: Shift, Lock, Control, Mod1..Mod5.
            for row in 0..8usize {
                let bit = 1u32 << row;
                for slot in 0..per_mod {
                    let keycode = *(*map).modifiermap.add(row * per_mod + slot);
                    if keycode == 0 {
                        continue;
                    }
                    match (to_keysym)(display, keycode, 0, 0) as u32 {
                        XK_Alt_L | XK_Alt_R | XK_Meta_L | XK_Meta_R => alt |= bit,
                        XK_Super_L | XK_Super_R | XK_Hyper_L | XK_Hyper_R => super_key |= bit,
                        XK_ISO_Level3_Shift | XK_Mode_switch => altgr |= bit,
                        _ => {}
                    }
                }
            }
        }
        (free_mapping)(map);

        if alt != 0 {
            masks.alt = alt;
        }
        if super_key != 0 {
            masks.super_key = super_key;
        }
        masks.altgr = altgr;
    }

    masks
}

/// Read an `XIGetProperty` payload as packed wire bytes plus format (`8`/`16`/`32`;
/// libXi does not expand format-32 values to `c_long`).
unsafe fn xi_get_property_bytes(
    xlib: &Rc<Xlib>,
    xi: &dlopen::Xi,
    display: *mut Display,
    deviceid: c_int,
    prop: defines::Atom,
) -> Option<(Vec<u8>, c_int)> {
    if prop == 0 {
        return None;
    }
    let mut type_ret: defines::Atom = 0;
    let mut fmt: c_int = 0;
    let mut nitems: std::os::raw::c_ulong = 0;
    let mut after: std::os::raw::c_ulong = 0;
    let mut data: *mut u8 = std::ptr::null_mut();
    let status = (xi.XIGetProperty)(
        display,
        deviceid,
        prop,
        0,
        64,
        0,
        0, // AnyPropertyType
        &mut type_ret,
        &mut fmt,
        &mut nitems,
        &mut after,
        &mut data,
    );
    if status != 0 || data.is_null() {
        return None;
    }
    let len = (nitems as usize).saturating_mul((fmt.max(0) as usize) / 8);
    let bytes = std::slice::from_raw_parts(data, len).to_vec();
    (xlib.XFree)(data as *mut _);
    Some((bytes, fmt))
}

/// Initialize XInput2 for touch, pen/tablet, smooth scroll, and multi-seat keyboards.
///
/// Best-effort: returns empty state if libXi or the extension is absent. Enumerates tablet
/// devices into [`azul_layout::managers::gesture::TabletDeviceInfo`] using USB IDs and resolution.
fn init_xinput2(
    xlib: &Rc<Xlib>,
    display: *mut Display,
    window: Window,
) -> (
    Option<Rc<dlopen::Xi>>,
    c_int,
    std::collections::HashMap<c_int, PenAxes>,
    std::collections::HashMap<c_int, ScrollAxes>,
    std::collections::HashSet<c_int>,
    std::collections::HashMap<c_int, PadAxes>,
    Vec<azul_layout::managers::gesture::TabletDeviceInfo>,
) {
    use std::collections::HashMap;
    unsafe {
        let mut opcode = 0i32;
        let (mut first_ev, mut first_err) = (0i32, 0i32);
        if (xlib.XQueryExtension)(
            display,
            b"XInputExtension\0".as_ptr() as *const _,
            &mut opcode,
            &mut first_ev,
            &mut first_err,
        ) == 0
        {
            return (
                None,
                0,
                HashMap::new(),
                HashMap::new(),
                std::collections::HashSet::new(),
                HashMap::new(),
                Vec::new(),
            );
        }
        let xi = match dlopen::Xi::new() {
            Ok(x) => x,
            Err(e) => {
                // Only symptom otherwise: touchscreens and pens just don't
                // work (mouse still does, via core events).
                crate::plog_warn!(
                    "[X11] libXi could not be loaded ({:?}) — XInput2 disabled, touch/pen input \
                     will NOT work in this window",
                    e
                );
                return (
                    None,
                    0,
                    HashMap::new(),
                    HashMap::new(),
                    std::collections::HashSet::new(),
                    HashMap::new(),
                    Vec::new(),
                );
            }
        };
        // Negotiate XI 2.4 for touchpad gestures; older servers clamp `min` below 4.
        let (mut maj, mut min) = (2i32, 4i32);
        (xi.XIQueryVersion)(display, &mut maj, &mut min);
        let xi_has_gestures = maj > 2 || (maj == 2 && min >= 4);

        // Select Button/Motion/Touch for all master devices.
        let mut mask = [0u8; 3];
        for e in [
            defines::XI_ButtonPress,
            defines::XI_ButtonRelease,
            defines::XI_Motion,
            defines::XI_TouchBegin,
            defines::XI_TouchUpdate,
            defines::XI_TouchEnd,
            // Selected for secondary MPX keyboards; virtual core keyboard events are dropped on arrival.
            defines::XI_KeyPress,
            defines::XI_KeyRelease,
        ] {
            mask[(e >> 3) as usize] |= 1 << (e & 7);
        }
        let mut evmask = defines::XIEventMask {
            deviceid: defines::XIAllMasterDevices,
            mask_len: mask.len() as c_int,
            mask: mask.as_mut_ptr(),
        };
        (xi.XISelectEvents)(display, window, &mut evmask, 1);

        // Select hotplug on XIAllDevices so slave device additions and removals are reported.
        let mut hmask = [0u8; 3];
        hmask[(defines::XI_HierarchyChanged >> 3) as usize] |=
            1 << (defines::XI_HierarchyChanged & 7);
        let mut hevmask = defines::XIEventMask {
            deviceid: defines::XIAllDevices,
            mask_len: hmask.len() as c_int,
            mask: hmask.as_mut_ptr(),
        };
        (xi.XISelectEvents)(display, window, &mut hevmask, 1);

        // Raw motion events have no target window and must be selected on the root window.
        let mut rmask = [0u8; 3];
        rmask[(defines::XI_RawMotion >> 3) as usize] |= 1 << (defines::XI_RawMotion & 7);
        let mut revmask = defines::XIEventMask {
            deviceid: defines::XIAllMasterDevices,
            mask_len: rmask.len() as c_int,
            mask: rmask.as_mut_ptr(),
        };
        // The loader binds XRootWindow(display, screen), not the
        // XDefaultRootWindow macro — same window, explicit screen.
        let root = (xlib.XRootWindow)(display, (xlib.XDefaultScreen)(display));
        (xi.XISelectEvents)(display, root, &mut revmask, 1);

        // Touchpad gestures, XI 2.4+. Selected on master devices like the
        // pointer events they accompany — a gesture is delivered against the
        // master pointer, not the slave touchpad.
        if xi_has_gestures {
            let mut gmask = [0u8; 5];
            for e in [
                defines::XI_GesturePinchBegin,
                defines::XI_GesturePinchUpdate,
                defines::XI_GesturePinchEnd,
                defines::XI_GestureSwipeBegin,
                defines::XI_GestureSwipeUpdate,
                defines::XI_GestureSwipeEnd,
            ] {
                gmask[(e >> 3) as usize] |= 1 << (e & 7);
            }
            let mut gevmask = defines::XIEventMask {
                deviceid: defines::XIAllMasterDevices,
                mask_len: gmask.len() as c_int,
                mask: gmask.as_mut_ptr(),
            };
            (xi.XISelectEvents)(display, window, &mut gevmask, 1);
        }

        // Map deviceid -> (pressure#, tiltX#, tiltY#, pressure_max) via valuator labels.
        let p_atom = (xlib.XInternAtom)(display, b"Abs Pressure\0".as_ptr() as *const _, 0);
        let tx_atom = (xlib.XInternAtom)(display, b"Abs Tilt X\0".as_ptr() as *const _, 0);
        let ty_atom = (xlib.XInternAtom)(display, b"Abs Tilt Y\0".as_ptr() as *const _, 0);
        // How far the tip hovers above the surface. `xf86-input-wacom` reports
        // it; only pressure and tilt were being read, so Wayland had hover
        // distance and X11 did not.
        let dist_atom = (xlib.XInternAtom)(display, b"Abs Distance\0".as_ptr() as *const _, 0);
        // Pad ring / strip. `xf86-input-wacom` uses `Abs Wheel` on Intuos touch
        // rings and `Abs Ring`/`Abs Strip *` elsewhere, so all are accepted.
        let ring_atoms = [
            (xlib.XInternAtom)(display, b"Abs Wheel\0".as_ptr() as *const _, 0),
            (xlib.XInternAtom)(display, b"Abs Ring\0".as_ptr() as *const _, 0),
            (xlib.XInternAtom)(display, b"Abs Ring2\0".as_ptr() as *const _, 0),
            (xlib.XInternAtom)(display, b"Abs Strip X\0".as_ptr() as *const _, 0),
            (xlib.XInternAtom)(display, b"Abs Strip Y\0".as_ptr() as *const _, 0),
        ];
        // Device-identity sources for `TabletDeviceInfo`: position axes carry
        // the physical size (max at `resolution` units/m), rotation is the
        // Art-Pen axis, and the two device properties carry USB ids + node.
        let abs_x_atom = (xlib.XInternAtom)(display, b"Abs X\0".as_ptr() as *const _, 0);
        let abs_y_atom = (xlib.XInternAtom)(display, b"Abs Y\0".as_ptr() as *const _, 0);
        let rot_atom = (xlib.XInternAtom)(display, b"Abs Rotary Z\0".as_ptr() as *const _, 0);
        let prod_id_atom =
            (xlib.XInternAtom)(display, b"Device Product ID\0".as_ptr() as *const _, 0);
        let node_atom = (xlib.XInternAtom)(display, b"Device Node\0".as_ptr() as *const _, 0);
        let scroll_method_atom = (xlib.XInternAtom)(
            display,
            b"libinput Scroll Method Enabled\0".as_ptr() as *const _,
            1,
        );
        let mut map = HashMap::new();
        let mut scroll: HashMap<c_int, ScrollAxes> = HashMap::new();
        let mut erasers: std::collections::HashSet<c_int> = std::collections::HashSet::new();
        let mut pads: HashMap<c_int, PadAxes> = HashMap::new();
        let mut infos: Vec<azul_layout::managers::gesture::TabletDeviceInfo> = Vec::new();
        let mut ndev = 0i32;
        let devs = (xi.XIQueryDevice)(display, defines::XIAllDevices, &mut ndev);
        if !devs.is_null() {
            for i in 0..ndev as isize {
                let dev = &*devs.offset(i);
                // XI2 identifies tool kind by device name (e.g. "stylus", "eraser", "pad").
                let dev_name_raw = if dev.name.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(dev.name)
                        .to_string_lossy()
                        .into_owned()
                };
                let dev_name = dev_name_raw.to_lowercase();
                let is_eraser = dev_name.contains("eraser");
                let is_pad = dev_name.ends_with(" pad") || dev_name.contains(" pad ");
                let mut pen = PenAxes::default();
                let mut axes = ScrollAxes::default();
                let mut pad_axes = PadAxes::default();
                let mut has_touch_class = false;
                let mut num_buttons = 0u32;
                let mut has_rotation = false;
                let mut has_slider = false;
                let (mut phys_w_mm, mut phys_h_mm) = (0.0f32, 0.0f32);
                for c in 0..dev.num_classes as isize {
                    let cls = *dev.classes.offset(c);
                    if cls.is_null() {
                        continue;
                    }
                    if (*cls).type_ == defines::XITouchClass {
                        has_touch_class = true;
                        continue;
                    }
                    if (*cls).type_ == defines::XIButtonClass {
                        let b = &*(cls as *const defines::XIButtonClassInfo);
                        num_buttons = b.num_buttons.max(0) as u32;
                        continue;
                    }
                    if (*cls).type_ == defines::XIScrollClass {
                        // Decode XI2.1 smooth-scroll valuators for continuous touchpad scrolling.
                        let s = &*(cls as *const defines::XIScrollClassInfo);
                        if s.scroll_type == defines::XIScrollTypeVertical {
                            axes.vert = Some((s.number, s.increment));
                        } else if s.scroll_type == defines::XIScrollTypeHorizontal {
                            axes.horiz = Some((s.number, s.increment));
                        }
                        continue;
                    }
                    if (*cls).type_ != defines::XIValuatorClass {
                        continue;
                    }
                    let v = &*(cls as *const defines::XIValuatorClassInfo);
                    if is_pad && ring_atoms.contains(&v.label) && pad_axes.ring.is_none() {
                        // Absolute valuator with a device-specific range: keep
                        // min/max, the raw number is meaningless without them.
                        let (lo, hi) = (v.min, v.max);
                        if hi > lo {
                            pad_axes.ring = Some((v.number, lo, hi));
                        }
                        continue;
                    }
                    if v.label == p_atom {
                        pen.pressure = v.number;
                        pen.pressure_max = if v.max > 0.0 { v.max } else { 1.0 };
                    } else if v.label == tx_atom {
                        pen.tilt_x = v.number;
                    } else if v.label == ty_atom {
                        pen.tilt_y = v.number;
                    } else if v.label == dist_atom {
                        pen.distance = v.number;
                        pen.distance_max = if v.max > 0.0 { v.max } else { 1.0 };
                    } else if v.label == rot_atom {
                        has_rotation = true;
                    } else if !is_pad && v.label == ring_atoms[0] {
                        // `Abs Wheel` on a stylus tool is the airbrush wheel (W3C tangentialPressure).
                        has_slider = true;
                    } else if v.label == abs_x_atom && v.resolution > 0 && v.max > v.min {
                        // Physical size from axis range divided by `resolution` (units per meter).
                        phys_w_mm = ((v.max - v.min) / v.resolution as f64 * 1000.0) as f32;
                    } else if v.label == abs_y_atom && v.resolution > 0 && v.max > v.min {
                        phys_h_mm = ((v.max - v.min) / v.resolution as f64 * 1000.0) as f32;
                    }
                }
                // Everything tablet-shaped becomes a TabletDeviceInfo; mice
                // and keyboards (no pressure, no touch, not pad/eraser) are
                // not enumerated.
                {
                    use azul_layout::managers::gesture as gest;
                    let kind = if is_pad {
                        gest::TabletToolKind::Pad
                    } else if is_eraser {
                        gest::TabletToolKind::Eraser
                    } else if pen.pressure >= 0 {
                        gest::TabletToolKind::Stylus
                    } else if has_touch_class {
                        gest::TabletToolKind::Touch
                    } else {
                        gest::TabletToolKind::Unknown
                    };
                    if kind != gest::TabletToolKind::Unknown {
                        let (mut vid, mut pid) = (0u32, 0u32);
                        if let Some((bytes, fmt)) =
                            xi_get_property_bytes(xlib, &xi, display, dev.deviceid, prod_id_atom)
                        {
                            // Format-32, two items: vendor, product (packed
                            // u32 wire format — see xi_get_property_bytes).
                            if fmt == 32 && bytes.len() >= 8 {
                                vid = u32::from_ne_bytes(bytes[0..4].try_into().unwrap());
                                pid = u32::from_ne_bytes(bytes[4..8].try_into().unwrap());
                            }
                        }
                        let path =
                            xi_get_property_bytes(xlib, &xi, display, dev.deviceid, node_atom)
                                .filter(|(_, fmt)| *fmt == 8)
                                .map(|(bytes, _)| {
                                    String::from_utf8_lossy(
                                        bytes.split(|b| *b == 0).next().unwrap_or(&[]),
                                    )
                                    .into_owned()
                                })
                                .unwrap_or_default();
                        let mut caps = 0u32;
                        if pen.pressure >= 0 {
                            caps |= gest::TABLET_CAP_PRESSURE;
                        }
                        if pen.tilt_x >= 0 || pen.tilt_y >= 0 {
                            caps |= gest::TABLET_CAP_TILT;
                        }
                        if has_rotation {
                            caps |= gest::TABLET_CAP_ROTATION;
                        }
                        if has_slider {
                            caps |= gest::TABLET_CAP_SLIDER;
                        }
                        if pad_axes.ring.is_some() {
                            caps |= gest::TABLET_CAP_TOUCHRING;
                        }
                        infos.push(gest::TabletDeviceInfo {
                            name: dev_name_raw.clone().into(),
                            vendor_name: gest::tablet_usb_vendor_name(vid).into(),
                            vendor_id: vid,
                            product_id: pid,
                            kind,
                            // Key by slave device ID (`sourceid`) to match `PenState.device_id`.
                            device_id: dev.deviceid as u64,
                            capabilities: caps,
                            pressure_max: if pen.pressure >= 0 {
                                pen.pressure_max as f32
                            } else {
                                0.0
                            },
                            physical_width_mm: phys_w_mm,
                            physical_height_mm: phys_h_mm,
                            num_buttons,
                            path: path.into(),
                        });
                    }
                }
                if pen.pressure >= 0 || pen.tilt_x >= 0 || pen.tilt_y >= 0 || pen.distance >= 0 {
                    map.insert(dev.deviceid, pen);
                }
                if is_eraser {
                    erasers.insert(dev.deviceid);
                }
                if is_pad {
                    // Floating pad devices bypass master masks and must be selected explicitly.
                    let mut pad_mask = [0u8; 3];
                    for e in [
                        defines::XI_ButtonPress,
                        defines::XI_ButtonRelease,
                        defines::XI_Motion,
                    ] {
                        pad_mask[(e >> 3) as usize] |= 1 << (e & 7);
                    }
                    let mut pad_evmask = defines::XIEventMask {
                        deviceid: dev.deviceid,
                        mask_len: pad_mask.len() as c_int,
                        mask: pad_mask.as_mut_ptr(),
                    };
                    (xi.XISelectEvents)(display, window, &mut pad_evmask, 1);
                    pads.insert(dev.deviceid, pad_axes);
                }
                if axes.vert.is_some() || axes.horiz.is_some() {
                    let methods = xi_get_property_bytes(
                        xlib, &xi, display, dev.deviceid, scroll_method_atom,
                    )
                    .filter(|(_, format)| *format == 8)
                    .map(|(bytes, _)| bytes);
                    axes.source = ScrollSource::from_device(
                        &dev_name, has_touch_class, methods.as_deref(),
                    );
                    // Events report master `deviceid` but valuators belong to slave `sourceid`.
                    scroll.insert(dev.deviceid, axes);
                }
            }
            (xi.XIFreeDeviceInfo)(devs);
        }
        (Some(xi), opcode, map, scroll, erasers, pads, infos)
    }
}

/// Return one XI2 scroll axis delta in detents, establishing the baseline on the first sample.
unsafe fn scroll_axis_delta(
    win: &mut X11Window,
    ev: &defines::XIDeviceEvent,
    axis: Option<(i32, f64)>,
) -> Option<f64> {
    let (number, increment) = axis?;
    if increment == 0.0 {
        return None;
    }
    let value = decode_valuator(ev, number)?;
    let previous = win.scroll_last_values.insert((ev.sourceid, number), value);
    Some((value - previous?) / increment)
}

/// Decode XI2 smooth-scroll valuators into `(delta_x, delta_y, continuous)` in pixels (up/left = +1).
unsafe fn decode_smooth_scroll(
    win: &mut X11Window,
    ev: &defines::XIDeviceEvent,
) -> Option<(f32, f32, bool)> {
    let axes = *win.scroll_valuators.get(&ev.sourceid)?;
    let vert = scroll_axis_delta(win, ev, axes.vert).unwrap_or(0.0);
    let horiz = scroll_axis_delta(win, ev, axes.horiz).unwrap_or(0.0);
    let source = &mut win.scroll_valuators.get_mut(&ev.sourceid)?.source;
    smooth_scroll_pixels(horiz, vert, source)
}

/// Convert XI2 scroll valuator deltas (in detents) to pixel deltas and detect touchpad gestures.
///
/// Only infer continuous input from fractions when the source is unknown.
fn smooth_scroll_pixels(
    horiz_detents: f64,
    vert_detents: f64,
    source: &mut ScrollSource,
) -> Option<(f32, f32, bool)> {
    if vert_detents == 0.0 && horiz_detents == 0.0 {
        return None;
    }
    if matches!(source, ScrollSource::Unknown)
        && (vert_detents.fract().abs() > 1e-3 || horiz_detents.fract().abs() > 1e-3)
    {
        *source = ScrollSource::Continuous;
    }
    let px = f64::from(events::X11_SCROLL_TICK_PIXELS);
    Some((
        -(horiz_detents * px) as f32,
        -(vert_detents * px) as f32,
        matches!(source, ScrollSource::Continuous),
    ))
}

/// Decode an XI2 valuator value by valuator number. The `values` array is
/// packed (only set-mask valuators present, ascending), so the slot is the
/// count of set mask bits below `number`..
unsafe fn decode_valuator(ev: &defines::XIDeviceEvent, number: i32) -> Option<f64> {
    if number < 0 {
        return None;
    }
    let vs = &ev.valuators;
    let byte = (number >> 3) as isize;
    if vs.mask.is_null() || byte >= vs.mask_len as isize {
        return None;
    }
    if *vs.mask.offset(byte) & (1 << (number & 7)) == 0 {
        return None;
    }
    let mut idx = 0isize;
    for k in 0..number {
        if *vs.mask.offset((k >> 3) as isize) & (1 << (k & 7)) != 0 {
            idx += 1;
        }
    }
    Some(*vs.values.offset(idx))
}

/// Human-readable name for an X11 core event type (for raw-event tracing).
/// Values are the stable X11 protocol numbers.
fn x11_event_name(t: i32) -> &'static str {
    match t {
        2 => "KeyPress",
        3 => "KeyRelease",
        4 => "ButtonPress",
        5 => "ButtonRelease",
        6 => "MotionNotify",
        7 => "EnterNotify",
        8 => "LeaveNotify",
        9 => "FocusIn",
        10 => "FocusOut",
        11 => "KeymapNotify",
        12 => "Expose",
        18 => "UnmapNotify",
        19 => "MapNotify",
        21 => "ReparentNotify",
        22 => "ConfigureNotify",
        28 => "PropertyNotify",
        31 => "SelectionNotify",
        33 => "ClientMessage",
        34 => "MappingNotify",
        35 => "GenericEvent",
        _ => "Other",
    }
}

/// Whether the window manager can handle an interactive move or resize.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum MoveResizeHandoff {
    /// The WM advertises `_NET_WM_MOVERESIZE`: release the implicit grab, send
    /// the ClientMessage, and treat the pointer as the WM's from here.
    HandToWm,
    /// It does not. Keep the grab and the button state: the press the user is
    /// still holding is the only thing left to drag with.
    Unsupported,
}

/// Check whether `_NET_SUPPORTED` advertises `_NET_WM_MOVERESIZE` (ignoring atom `0` / `None`).
pub(super) fn moveresize_handoff(
    supported: &[std::os::raw::c_ulong],
    moveresize_atom: std::os::raw::c_ulong,
) -> MoveResizeHandoff {
    if moveresize_atom != 0 && supported.contains(&moveresize_atom) {
        MoveResizeHandoff::HandToWm
    } else {
        MoveResizeHandoff::Unsupported
    }
}

/// Map `_NET_WM_STATE` atoms to [`WindowFrame`] (hidden > fullscreen > both-axis maximized > normal).
fn window_frame_from_net_wm_state(
    max_vert: bool,
    max_horz: bool,
    fullscreen: bool,
    hidden: bool,
) -> azul_core::window::WindowFrame {
    use azul_core::window::WindowFrame;
    if hidden {
        WindowFrame::Minimized
    } else if fullscreen {
        WindowFrame::Fullscreen
    } else if max_vert && max_horz {
        WindowFrame::Maximized
    } else {
        WindowFrame::Normal
    }
}

const X11_WINDOW_EVENT_MASK: c_long = ExposureMask
    | KeyPressMask
    | KeyReleaseMask
    | ButtonPressMask
    | ButtonReleaseMask
    | PointerMotionMask
    | StructureNotifyMask
    | EnterWindowMask
    | LeaveWindowMask
    | FocusChangeMask
    | KeymapStateMask
    // PropertyChangeMask tracks _NET_WM_STATE changes (maximize, iconify, fullscreen).
    | PropertyChangeMask;

/// Return `true` if a focus change is caused by a grab (`NotifyGrab`/`NotifyUngrab`) or `NotifyPointer`.
fn is_grab_focus_change(ev: &defines::XFocusChangeEvent) -> bool {
    ev.mode == defines::NotifyGrab
        || ev.mode == defines::NotifyUngrab
        || ev.detail == defines::NotifyPointer
}

/// Parse an XDND `text/uri-list` payload (RFC 2483, CRLF-separated) into decoded `file://` paths.
fn parse_uri_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split("\r\n").flat_map(|l| l.split('\n')) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let path = if let Some(rest) = line.strip_prefix("file://") {
            // file://host/path — drop the (optional) host authority by taking
            // from the first '/' onward.
            match rest.find('/') {
                Some(idx) => &rest[idx..],
                None => continue,
            }
        } else if line.starts_with('/') {
            // Some sources send a bare absolute path.
            line
        } else {
            // Non-file URI (http://, etc.) — not a droppable file.
            continue;
        };
        out.push(percent_decode(path));
    }
    out
}

/// Minimal percent-decoder for `%XX` sequences in a URI path. Invalid escapes
/// are passed through unchanged.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Fetch, route, process, and free one XI2 `GenericEvent`.
///
/// Selecting XI2 button/motion events disables core pointer delivery, so this translates XI2
/// events into the core pointer handlers alongside pen/touch. Owns the single `XGetEventData` /
/// `XFreeEventData` cookie lifetime; secondary seats' `XI_KeyPress`/`Release` are also handled here.
fn handle_xi_event(win: &mut X11Window, xev: &mut defines::XEvent) {
    let cookie = unsafe { &mut xev.xcookie };
    if cookie.extension != win.xi_opcode {
        return;
    }
    if win.xi.is_none() {
        return;
    }
    // Capture display/free handles from the receiving window before routing `win` to a child.
    let display = win.display;
    let free_event_data = win.xlib.XFreeEventData;
    let own_window = win.window as u64;
    unsafe {
        if (win.xlib.XGetEventData)(win.display, cookie) == 0 {
            // No event data fetched; skip XFreeEventData.
            return;
        }
        // Split out XIHierarchyEvent before casting the payload to XIDeviceEvent.
        if cookie.evtype == defines::XI_HierarchyChanged {
            let hev = &*(cookie.data as *const defines::XIHierarchyEvent);
            if !hev.info.is_null() && hev.num_info > 0 {
                let infos = core::slice::from_raw_parts(hev.info, hev.num_info.max(0) as usize);
                for info in infos {
                    // Track Enabled/Disabled (user hotplug) rather than Added/Removed bookkeeping.
                    if info.flags & defines::XIDeviceEnabled != 0 {
                        if let Some(ref mut lw) = win.common.layout_window {
                            lw.device_event_manager.note_device(true);
                        }
                    }
                    if info.flags & defines::XIDeviceDisabled != 0 {
                        if let Some(ref mut lw) = win.common.layout_window {
                            lw.device_event_manager.note_device(false);
                        }
                    }
                }
                // Device IDs can be reused across hotplug, so clear the cached pointer-source map.
                win.pointer_source_cache.clear();
                win.master_keyboards = query_master_keyboards(win);
                win.select_master_xkb_events();
                // Drop per-seat keymaps on hotplug for the same device-ID reuse reason.
                win.drop_seat_keymaps();
            }
            (free_event_data)(display, cookie);
            return;
        }

        // Route non-primary MPX keyboard events to their paired seat; primary uses core XKeyEvent.
        if cookie.evtype == defines::XI_KeyPress || cookie.evtype == defines::XI_KeyRelease {
            let ev = &*(cookie.data as *const defines::XIDeviceEvent);
            let seat_id = win.seat_of_master_keyboard(ev.deviceid);
            if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
                let mut routed: Option<&mut X11Window> = None;
                if ev.event as u64 != own_window {
                    if let Some(wptr) = super::registry::get_window(ev.event as u64) {
                        if let super::LinuxWindow::X11(child) = &mut *wptr {
                            routed = Some(child);
                        }
                    }
                }
                let target: &mut X11Window = match routed {
                    Some(child) => child,
                    None => win,
                };
                let result = target.handle_seat_key_event(seat_id, ev);
                (free_event_data)(display, cookie);
                target.apply_event_result(result);
                return;
            }
            (free_event_data)(display, cookie);
            return;
        }

        // Raw motion: an XIRawEvent, and again not an XIDeviceEvent.
        if cookie.evtype == defines::XI_RawMotion {
            handle_xi_raw_motion(win, cookie);
            (free_event_data)(display, cookie);
            return;
        }

        // Touchpad gestures, like the hierarchy event above, carry their own
        // payload struct — XIGesturePinchEvent / XIGestureSwipeEvent, not
        // XIDeviceEvent — so they must be split off before the cast below.
        if matches!(
            cookie.evtype,
            defines::XI_GesturePinchBegin
                | defines::XI_GesturePinchUpdate
                | defines::XI_GesturePinchEnd
                | defines::XI_GestureSwipeBegin
                | defines::XI_GestureSwipeUpdate
                | defines::XI_GestureSwipeEnd
        ) {
            handle_xi_gesture_event(win, cookie);
            (free_event_data)(display, cookie);
            return;
        }

        let ev = &*(cookie.data as *const defines::XIDeviceEvent);
        // Route XI2 device events by `ev.event` (XAnyEvent.window holds the extension opcode here).
        let mut routed: Option<&mut X11Window> = None;
        if ev.event as u64 != own_window {
            if let Some(wptr) = super::registry::get_window(ev.event as u64) {
                if let super::LinuxWindow::X11(child) = &mut *wptr {
                    routed = Some(child);
                }
            }
            // Unknown / just-closed target: fall through, handle on self so
            // the event isn't lost (matches dispatch_shared_display_event).
        }
        let target: &mut X11Window = match routed {
            Some(child) => child,
            None => win,
        };

        let result = handle_xi_device_event(target, ev);
        // Free the cookie once; `ev` must not be accessed below this line.
        (free_event_data)(display, cookie);
        // The pass ran on `target`, so the redraw / incremental relayout / IME
        // resync it asked for belong to `target`. Returning the result to the
        // display owner instead would repaint the wrong window.
        target.apply_event_result(result);
        target.sync_ime_state();
    }
}

/// XKB keymap and state for a non-primary master keyboard.
pub(super) struct SeatXkb {
    pub(super) keymap: *mut defines::xkb_keymap,
    pub(super) state: *mut defines::xkb_state,
}

impl X11Window {
    /// Return or build the XKB state for master keyboard `deviceid` (`None` if libxkbcommon-x11 is unavailable).
    fn seat_xkb_state(&mut self, deviceid: c_int) -> Option<*mut defines::xkb_state> {
        if let Some(entry) = self.seat_keymaps.get(&deviceid) {
            return Some(entry.state);
        }
        let x11 = self.xkb_x11.clone()?;
        let xkb = self.xkb.clone()?;
        if self.seat_xkb_context.is_null() {
            self.seat_xkb_context = unsafe { (xkb.xkb_context_new)(0) };
            if self.seat_xkb_context.is_null() {
                return None;
            }
        }
        let (keymap, state) = unsafe {
            let conn = (x11.x_get_xcb_connection)(self.display);
            if conn.is_null() {
                return None;
            }
            let keymap =
                (x11.xkb_x11_keymap_new_from_device)(self.seat_xkb_context, conn, deviceid, 0);
            if keymap.is_null() {
                return None;
            }
            let state = (x11.xkb_x11_state_new_from_device)(keymap, conn, deviceid);
            if state.is_null() {
                (xkb.xkb_keymap_unref)(keymap);
                return None;
            }
            (keymap, state)
        };
        self.seat_keymaps
            .insert(deviceid, SeatXkb { keymap, state });
        Some(state)
    }

    /// Invalidate a master keyboard's cached XKB keymap on `XkbMapNotify` / `XkbNewKeyboardNotify`.
    fn drop_seat_keymap(&mut self, deviceid: c_int) {
        if let Some(entry) = self.seat_keymaps.remove(&deviceid) {
            // An entry exists only if libxkbcommon built it.
            let Some(xkb) = self.xkb.as_ref() else {
                return;
            };
            unsafe {
                (xkb.xkb_state_unref)(entry.state);
                (xkb.xkb_keymap_unref)(entry.keymap);
            }
        }
    }

    /// Select `XkbMapNotify` / `XkbNewKeyboardNotify` on all known master keyboards (no-op without XKB).
    fn select_master_xkb_events(&self) {
        if self.xkb_event_base < 0 {
            return;
        }
        let Some(select) = self.xlib.XkbSelectEvents else {
            return;
        };
        let mask = defines::XkbMapNotifyMask | defines::XkbNewKeyboardNotifyMask;
        for deviceid in self.master_keyboards.keys() {
            if *deviceid < 0 {
                continue;
            }
            unsafe {
                (select)(self.display, *deviceid as core::ffi::c_uint, mask, mask);
            }
        }
    }

    /// Drop every per-device keymap: device ids are reused across hotplug
    /// (`XI_HierarchyChanged`), so a cached map may describe another keyboard.
    fn drop_seat_keymaps(&mut self) {
        for (_, entry) in std::mem::take(&mut self.seat_keymaps) {
            // An entry exists only if libxkbcommon built it.
            let Some(xkb) = self.xkb.as_ref() else {
                continue;
            };
            unsafe {
                (xkb.xkb_state_unref)(entry.state);
                (xkb.xkb_keymap_unref)(entry.keymap);
            }
        }
    }
}

unsafe fn query_master_keyboards(win: &X11Window) -> std::collections::HashMap<c_int, c_int> {
    let mut map = std::collections::HashMap::new();
    let Some(xi) = win.xi.clone() else {
        return map;
    };
    let mut n: c_int = 0;
    let info = (xi.XIQueryDevice)(win.display, defines::XIAllMasterDevices, &mut n);
    if info.is_null() {
        return map;
    }
    for i in 0..n.max(0) as isize {
        let d = &*info.offset(i);
        if d.use_ == defines::XIMasterKeyboard {
            map.insert(d.deviceid, d.attachment);
        }
    }
    (xi.XIFreeDeviceInfo)(info);
    map
}

impl X11Window {
    /// Return the seat ID (paired master pointer ID) for a master keyboard, defaulting to primary.
    fn seat_of_master_keyboard(&self, deviceid: c_int) -> u64 {
        if deviceid == defines::XI_VIRTUAL_CORE_KEYBOARD {
            return azul_core::window::PRIMARY_POINTER_SEAT;
        }
        match self.master_keyboards.get(&deviceid) {
            Some(&pointer) if pointer != defines::XI_VIRTUAL_CORE_POINTER => pointer as u64,
            _ => azul_core::window::PRIMARY_POINTER_SEAT,
        }
    }

    /// Handle a key event from a non-primary MPX keyboard seat.
    ///
    /// Uses the seat's own XKB state (without XIM, compose, or repeat) and inserts text at the shared focus.
    fn handle_seat_key_event(
        &mut self,
        seat_id: u64,
        ev: &defines::XIDeviceEvent,
    ) -> ProcessEventResult {
        let is_down = ev.evtype == defines::XI_KeyPress;
        let keycode = ev.detail as u32;
        let state = ev.mods.effective as std::ffi::c_uint;

        // Use this master keyboard's own XKB keymap when available, falling back to core.
        let per_device = self.seat_xkb_state(ev.deviceid).zip(self.xkb.clone());
        let per_device = per_device.map(|(xkb_state, xkb)| {
            unsafe {
                // Derive virtual keycode from group 0 unmodified keysym; text from full modifier state.
                (xkb.xkb_state_update_mask)(
                    xkb_state,
                    0,
                    0,
                    0,
                    ev.group.base as u32,
                    ev.group.latched as u32,
                    ev.group.locked as u32,
                );
                let unmodified = (xkb.xkb_state_key_get_one_sym)(xkb_state, keycode);
                (xkb.xkb_state_update_mask)(
                    xkb_state,
                    ev.mods.base as u32,
                    ev.mods.latched as u32,
                    ev.mods.locked as u32,
                    ev.group.base as u32,
                    ev.group.latched as u32,
                    ev.group.locked as u32,
                );
                let vk = if unmodified == 0 {
                    None
                } else {
                    events::keysym_to_virtual_keycode(unmodified as defines::KeySym)
                };
                let text = if is_down {
                    // `c_char` is `i8` on x86 and `u8` on arm, riscv and powerpc, and
                    // `XLookupString` takes `*mut c_char` — typed as `i8` this only
                    // compiles where the two happen to coincide.
                    let mut buffer = [0 as core::ffi::c_char; 32];
                    let len = (xkb.xkb_state_key_get_utf8)(
                        xkb_state,
                        keycode,
                        buffer.as_mut_ptr(),
                        buffer.len(),
                    );
                    if len > 0 && (len as usize) < buffer.len() {
                        let bytes: Vec<u8> =
                            buffer[..len as usize].iter().map(|b| *b as u8).collect();
                        Some(String::from_utf8_lossy(&bytes).into_owned())
                    } else {
                        None
                    }
                } else {
                    None
                };
                (vk, text)
            }
        });

        let (vk, text) = if let Some(found) = per_device {
            found
        } else {
            let vk = self
                .unmodified_keysym(keycode)
                .and_then(events::keysym_to_virtual_keycode);

            let text = if is_down {
                let mut key_event = defines::XKeyEvent {
                    type_: defines::KeyPress,
                    serial: ev.serial,
                    send_event: 0,
                    display: self.display,
                    window: ev.event,
                    root: ev.root,
                    subwindow: 0,
                    time: ev.time,
                    x: ev.event_x as c_int,
                    y: ev.event_y as c_int,
                    x_root: ev.root_x as c_int,
                    y_root: ev.root_y as c_int,
                    state,
                    keycode,
                    same_screen: 1,
                };
                let mut keysym: defines::KeySym = 0;
                // `c_char` is `i8` on x86 and `u8` on arm, riscv and powerpc, and
                // `XLookupString` takes `*mut c_char` — typed as `i8` this only
                // compiles where the two happen to coincide.
                let mut buffer = [0 as core::ffi::c_char; 32];
                let count = unsafe {
                    (self.xlib.XLookupString)(
                        &mut key_event,
                        buffer.as_mut_ptr(),
                        buffer.len() as i32,
                        &mut keysym,
                        std::ptr::null_mut(),
                    )
                };
                if count > 0 {
                    let bytes: Vec<u8> =
                        buffer[..count as usize].iter().map(|b| *b as u8).collect();
                    Some(String::from_utf8_lossy(&bytes).into_owned())
                } else {
                    None
                }
            } else {
                None
            };
            (vk, text)
        };

        let prev_snapshot = self.common.current_window_state().clone();
        self.set_previous_window_state(prev_snapshot);

        let masks = self.modifier_masks;
        events::apply_modifier_mask_state(self.common.keyboard_seat_mut(seat_id), masks, state);

        if let Some(ref text) = text {
            if !text.is_empty() && !text.chars().all(char::is_control) {
                if let Some(ref mut layout_window) = self.common.layout_window {
                    // Insert text at this seat's focused node.
                    layout_window.record_text_input_for_seat(seat_id, text);
                }
            }
        }

        let seat_map = self.seat_pressed_key_vks.entry(seat_id).or_default();
        events::apply_key_state_change(
            self.common.keyboard_seat_mut(seat_id),
            seat_map,
            keycode,
            vk,
            is_down,
        );

        self.process_window_events(0)
    }
}

unsafe fn classify_xi_device(
    win: &mut X11Window,
    sourceid: c_int,
) -> azul_core::events::PointerSource {
    use azul_core::events::PointerSource;
    if let Some(k) = win.pointer_source_cache.get(&sourceid) {
        return *k;
    }
    let Some(xi) = win.xi.clone() else {
        return PointerSource::Unknown;
    };
    let mut n: c_int = 0;
    let info = (xi.XIQueryDevice)(win.display, sourceid, &mut n);
    let mut kind = PointerSource::Unknown;
    if !info.is_null() {
        if n > 0 {
            let d = &*info;
            if !d.name.is_null() {
                if let Ok(name) = std::ffi::CStr::from_ptr(d.name).to_str() {
                    kind = crate::desktop::shell2::common::event::pointer_source_from_device_name(
                        name,
                    );
                }
            }
        }
        (xi.XIFreeDeviceInfo)(info);
    }
    win.pointer_source_cache.insert(sourceid, kind);
    kind
}

fn handle_xi_device_event(win: &mut X11Window, ev: &defines::XIDeviceEvent) -> ProcessEventResult {
    let mut result = ProcessEventResult::DoNothing;
    unsafe {
        let evtype = ev.evtype;

        // Record the physical slave `sourceid` (master `deviceid` is not device-specific).
        let source = classify_xi_device(win, ev.sourceid);

        // Map MPX master pointer `deviceid` to its seat (`PRIMARY_POINTER_SEAT` for virtual core).
        let seat_id = if ev.deviceid == defines::XI_VIRTUAL_CORE_POINTER {
            azul_core::window::PRIMARY_POINTER_SEAT
        } else {
            ev.deviceid as u64
        };
        {
            let ms = win.common.pointer_seat_mut(seat_id);
            if source != azul_core::events::PointerSource::Unknown {
                ms.pointer_source = source;
            }
            // Record the physical slave device ID on the seat's mouse state.
            ms.pointer_device_id = ev.sourceid as u64;
        }

        // XI2 event coords are physical; touch/pen state wants logical.
        let pos = win.to_logical_pos(ev.event_x as f32, ev.event_y as f32);
        // Flush buffered motion before handling a non-motion event to preserve ordering.
        if evtype != defines::XI_Motion {
            win.flush_pending_motion();
        }
        if evtype == defines::XI_TouchBegin
            || evtype == defines::XI_TouchUpdate
            || evtype == defines::XI_TouchEnd
        {
            // Snapshot window state before mutating touch/gesture state so diffs emit TouchStart/Move/End.
            win.snapshot_window_state_baseline("x11.handle_xi_device_event.touch");

            // Touch: ev.detail = touch tracking id; merge into touch_state.
            let is_up = evtype == defines::XI_TouchEnd;
            let id = ev.detail as u64;
            // Key touch sessions by master pointer seat ID.
            let seat_id = if ev.deviceid == defines::XI_VIRTUAL_CORE_POINTER {
                azul_core::window::PRIMARY_POINTER_SEAT
            } else {
                ev.deviceid as u64
            };
            use azul_core::window::{touch_point_key, TouchPoint, TouchPointVec};
            let ts = win.common.touch_state_mut();
            let mut pts: Vec<TouchPoint> = ts.touch_points.clone().into_library_owned_vec();
            pts.retain(|p| !(p.seat_id == seat_id && p.id == id));
            if !is_up {
                pts.push(TouchPoint {
                    id,
                    seat_id,
                    position: pos,
                    force: 0.5,
                    // Contact geometry: 0.0 = not reported by this backend.
                    major: 0.0,
                    minor: 0.0,
                    orientation_rad: 0.0,
                    tool_type: azul_core::window::TouchToolType::Unknown,
                });
            }
            ts.touch_points = TouchPointVec::from_vec(pts);
            ts.num_touches = ts.touch_points.len();
            // Update per-finger gesture sessions for pinch/rotation detection.
            {
                let now = azul_core::task::Instant::from(std::time::Instant::now());
                let screen = win.to_logical_pos(ev.root_x as f32, ev.root_y as f32);
                let window_position = win.common.current_window_state().position;
                let key = touch_point_key(seat_id, id);
                if let Some(lw) = win.common.layout_window.as_mut() {
                    if evtype == defines::XI_TouchBegin {
                        lw.gesture_drag_manager
                            .touch_down(key, pos, now, window_position, screen);
                    } else if is_up {
                        lw.gesture_drag_manager.touch_up(key, pos, now, screen);
                    } else {
                        lw.gesture_drag_manager.touch_move(key, pos, now, screen);
                    }
                }
            }

            result = win.process_window_events(0);
        } else {
            // Translate XI2 pointer events into core handlers (XI2 selection suppresses core pointer events).

            // Handle tablet pad buttons/ring before pointer translation so pad input never moves the cursor.
            if let Some(&pad_axes) = win.pad_devices.get(&ev.sourceid) {
                match evtype {
                    defines::XI_ButtonPress | defines::XI_ButtonRelease => {
                        // XI2 buttons are 1-based; `express_keys` is a 0-based
                        // u32 bitset, so button 1 is bit 0. Anything past 32
                        // is dropped rather than wrapped onto another key.
                        let index = ev.detail - 1;
                        if (0..32).contains(&index) {
                            let bit = 1u32 << index;
                            if evtype == defines::XI_ButtonPress {
                                win.pad_state.express_keys |= bit;
                            } else {
                                win.pad_state.express_keys &= !bit;
                            }
                        }
                    }
                    defines::XI_Motion => {
                        if let Some((number, lo, hi)) = pad_axes.ring {
                            // Ring valuator is only present while touched; absence signals finger lift.
                            match decode_valuator(ev, number) {
                                Some(v) => {
                                    let span = hi - lo;
                                    win.pad_state.touch_ring =
                                        (((v - lo) / span) as f32).clamp(0.0, 1.0);
                                    win.pad_state.touch_ring_active = true;
                                }
                                None => win.pad_state.touch_ring_active = false,
                            }
                        }
                    }
                    _ => {}
                }
                win.pad_state.device_id = ev.sourceid as u64;
                if let Some(lw) = win.common.layout_window.as_mut() {
                    lw.gesture_drag_manager.update_pad_state(win.pad_state);
                }
                // `handle_xi_event` owns the cookie for the whole of this
                // call, so this returns rather than freeing anything.
                return result;
            }

            // Feed pen pressure/tilt from `pen_valuators` keyed by slave `sourceid`.
            if let Some(&pen) = win.pen_valuators.get(&ev.sourceid) {
                // XI2 valuators are sparse: reuse prior pen state for axes omitted from this event.
                let prev = win
                    .common
                    .layout_window
                    .as_ref()
                    .and_then(|lw| lw.gesture_drag_manager.get_pen_state().copied());
                let mut pressure = decode_valuator(ev, pen.pressure)
                    .map(|v| (v / pen.pressure_max).clamp(0.0, 1.0) as f32)
                    .or_else(|| prev.map(|s| s.pressure))
                    .unwrap_or(0.0);
                let tilt_x = decode_valuator(ev, pen.tilt_x)
                    .map(|v| v as f32)
                    .or_else(|| prev.map(|s| s.tilt.x_tilt))
                    .unwrap_or(0.0);
                let tilt_y = decode_valuator(ev, pen.tilt_y)
                    .map(|v| v as f32)
                    .or_else(|| prev.map(|s| s.tilt.y_tilt))
                    .unwrap_or(0.0);
                // Normalized hover distance (0..1), reusing prior value when absent.
                let hover_distance = decode_valuator(ev, pen.distance)
                    .map(|v| (v / pen.distance_max).clamp(0.0, 1.0) as f32)
                    .or_else(|| prev.map(|s| s.hover_distance))
                    .unwrap_or(0.0);
                // Track tip contact via button 1 because tip-up often omits the pressure valuator.
                let mut barrel = prev.is_some_and(|s| s.barrel_button_pressed);
                let mut in_contact = pressure > 0.0;
                match evtype {
                    defines::XI_ButtonPress => match ev.detail {
                        1 => in_contact = true,
                        // Barrel buttons (2/3) also fall through as middle/right clicks.
                        2 | 3 => barrel = true,
                        _ => {}
                    },
                    defines::XI_ButtonRelease => match ev.detail {
                        1 => {
                            in_contact = false;
                            pressure = 0.0;
                        }
                        2 | 3 => barrel = false,
                        _ => {}
                    },
                    _ => {}
                }
                // Key stylus state by its master pointer seat.
                let pen_seat = if ev.deviceid == defines::XI_VIRTUAL_CORE_POINTER {
                    azul_core::window::PRIMARY_POINTER_SEAT
                } else {
                    ev.deviceid as u64
                };
                if let Some(lw) = win.common.layout_window.as_mut() {
                    lw.gesture_drag_manager.update_pen_state_full_for(
                        pen_seat,
                        pos,
                        pressure,
                        (tilt_x, tilt_y),
                        in_contact,
                        win.eraser_devices.contains(&ev.sourceid),
                        barrel,
                        // Pass slave `sourceid` rather than master `deviceid`.
                        ev.sourceid as u64,
                        0.0,
                        0.0,
                        0,
                    );
                    // On X11 the eraser is a separate slave device; update both tool kind and hover distance.
                    lw.gesture_drag_manager
                        .set_pen_hover_distance_for(pen_seat, hover_distance);
                    lw.gesture_drag_manager.set_pen_tool_kind_for(
                        pen_seat,
                        if win.eraser_devices.contains(&ev.sourceid) {
                            azul_layout::managers::gesture::TabletToolKind::Eraser
                        } else {
                            azul_layout::managers::gesture::TabletToolKind::Stylus
                        },
                    );
                }
            }

            // Non-primary MPX cursors update their own seat state instead of the primary mouse state.
            if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
                return handle_secondary_seat_pointer(win, seat_id, ev, pos);
            }

            // Translate primary XI2 pointer event into the equivalent core handler with raw pixel coords.
            match evtype {
                defines::XI_ButtonPress | defines::XI_ButtonRelease => {
                    // Ignore legacy button 4-7 emulation when smooth-scroll valuators are active.
                    let emulated_wheel = ev.flags & defines::XIPointerEmulated != 0
                        && (4..=7).contains(&ev.detail)
                        && win.scroll_valuators.contains_key(&ev.sourceid);
                    if !emulated_wheel {
                        let btn = defines::XButtonEvent {
                            type_: if evtype == defines::XI_ButtonPress {
                                defines::ButtonPress
                            } else {
                                defines::ButtonRelease
                            },
                            serial: ev.serial,
                            send_event: ev.send_event,
                            display: ev.display,
                            window: ev.event,
                            root: ev.root,
                            subwindow: ev.child,
                            time: ev.time,
                            x: ev.event_x as c_int,
                            y: ev.event_y as c_int,
                            x_root: ev.root_x as c_int,
                            y_root: ev.root_y as c_int,
                            state: ev.mods.effective as u32,
                            button: ev.detail as u32,
                            same_screen: 1,
                        };
                        result = win.handle_mouse_button(&btn);
                    }
                }
                defines::XI_Motion => {
                    // Decode XI2.1 smooth-scroll valuators for continuous touchpad scrolling.
                    let scrolled = match decode_smooth_scroll(win, ev) {
                        Some((dx, dy, continuous)) => {
                            result = win.handle_scroll_input(dx, dy, pos, continuous);
                            true
                        }
                        None => false,
                    };

                    // A scroll-only event carries the unchanged pointer
                    // position; re-running the whole motion pipeline for it
                    // would double the per-event cost of every scroll.
                    let pending_xy = win.pending_motion.map(|m| (m.x, m.y));
                    let last_pos = match pending_xy {
                        Some((x, y)) => Some(win.to_logical_pos(x as f32, y as f32)),
                        None => win
                            .common
                            .current_window_state()
                            .mouse_state
                            .cursor_position
                            .get_position(),
                    };
                    let moved = last_pos.map_or(true, |p| {
                        (p.x - pos.x).abs() > 0.01 || (p.y - pos.y).abs() > 0.01
                    });

                    if !scrolled || moved {
                        // Coalesce high-rate motion events; processed at batch end by flush_pending_motion.
                        win.pending_motion = Some(defines::XMotionEvent {
                            type_: defines::MotionNotify,
                            serial: ev.serial,
                            send_event: ev.send_event,
                            display: ev.display,
                            window: ev.event,
                            root: ev.root,
                            subwindow: ev.child,
                            time: ev.time,
                            x: ev.event_x as c_int,
                            y: ev.event_y as c_int,
                            x_root: ev.root_x as c_int,
                            y_root: ev.root_y as c_int,
                            state: ev.mods.effective as u32,
                            is_hint: 0,
                            same_screen: 1,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    result
}

/// Apply a pointer event from a non-primary MPX master pointer to its own seat state.
///
/// Skips primary-only motion compression and gesture tracking; handles wheel and smooth scroll per seat.
fn handle_secondary_seat_pointer(
    win: &mut X11Window,
    seat_id: u64,
    ev: &defines::XIDeviceEvent,
    pos: LogicalPosition,
) -> ProcessEventResult {
    use azul_core::{
        events::{MouseButton, MOUSE_BUTTON_BACK, MOUSE_BUTTON_FORWARD},
        window::CursorPosition,
    };

    use crate::desktop::shell2::common::event::{apply_pointer_button_state, PlatformWindow};

    match ev.evtype {
        defines::XI_ButtonPress | defines::XI_ButtonRelease => {
            let is_down = ev.evtype == defines::XI_ButtonPress;
            let button = match ev.detail {
                1 => MouseButton::Left,
                2 => MouseButton::Middle,
                3 => MouseButton::Right,
                // Legacy wheel buttons 4-7 (skip when smooth-scroll valuators are active).
                4..=7 => {
                    if !is_down {
                        return ProcessEventResult::DoNothing;
                    }
                    let emulated_wheel = ev.flags & defines::XIPointerEmulated != 0
                        && win.scroll_valuators.contains_key(&ev.sourceid);
                    if emulated_wheel {
                        return ProcessEventResult::DoNothing;
                    }
                    let (dx, dy): (f32, f32) = match ev.detail {
                        4 => (0.0, 1.0),
                        5 => (0.0, -1.0),
                        6 => (1.0, 0.0),
                        _ => (-1.0, 0.0),
                    };
                    return win.handle_scroll_input_for_seat(
                        seat_id,
                        dx * events::X11_SCROLL_TICK_PIXELS,
                        dy * events::X11_SCROLL_TICK_PIXELS,
                        pos,
                        false,
                    );
                }
                // The thumb pair, the same decoding the core handler applies.
                8 => MouseButton::Other(MOUSE_BUTTON_BACK),
                9 => MouseButton::Other(MOUSE_BUTTON_FORWARD),
                n => MouseButton::Other(n as u8),
            };
            win.snapshot_window_state_baseline("x11.seat.button");
            apply_pointer_button_state(win.common.pointer_seat_mut(seat_id), pos, button, is_down);
            win.update_seat_hit_test_at(seat_id, pos);
            win.process_window_events(0)
        }
        defines::XI_Motion => {
            // Decode XI2.1 smooth scroll for this seat by slave `sourceid`.
            let scrolled = unsafe { decode_smooth_scroll(win, ev) }.map(|(dx, dy, continuous)| {
                win.handle_scroll_input_for_seat(seat_id, dx, dy, pos, continuous)
            });
            win.snapshot_window_state_baseline("x11.seat.motion");
            win.common.pointer_seat_mut(seat_id).cursor_position = CursorPosition::InWindow(pos);
            win.update_seat_hit_test_at(seat_id, pos);
            let moved = win.process_window_events(0);
            scrolled.map_or(moved, |s| s.max(moved))
        }
        _ => ProcessEventResult::DoNothing,
    }
}

/// XDND (X Drag-and-Drop) drop-target state (atoms and active session) for a window.
///
/// Advertised via `XdndAware` (version 5) at creation; see <https://www.freedesktop.org/wiki/Specifications/XDND/>.
struct XdndState {
    aware: Atom,
    enter: Atom,
    position: Atom,
    status: Atom,
    leave: Atom,
    drop: Atom,
    finished: Atom,
    selection: Atom,
    action_copy: Atom,
    type_list: Atom,
    /// `text/uri-list` -- the only target type we accept.
    uri_list: Atom,
    /// Private property the dropped `text/uri-list` data is written into by
    /// `XConvertSelection` and read back on `SelectionNotify`.
    drop_property: Atom,
    /// Source window XID of the in-progress drag (0 = no active drag).
    source: Window,
    /// XDND protocol version advertised by the source (from `XdndEnter`).
    source_version: c_long,
    /// True once the source has been confirmed to offer `text/uri-list`.
    type_ok: bool,
    /// Last hover position in window-local coordinates from `XdndPosition` (reused by `XdndDrop`).
    last_pos: LogicalPosition,
    /// True between `XdndDrop` and `SelectionNotify` to distinguish a drop conversion from a hover fetch.
    pending_drop: bool,
    /// Paths from the speculative hover conversion (empty if unavailable until drop); reused by `XdndPosition`.
    hover_paths: Vec<String>,
}

impl XdndState {
    fn new(xlib: &Xlib, display: *mut Display) -> Self {
        let intern = |name: &[u8]| -> Atom {
            unsafe { (xlib.XInternAtom)(display, name.as_ptr() as *const c_char, 0) }
        };
        Self {
            aware: intern(b"XdndAware\0"),
            enter: intern(b"XdndEnter\0"),
            position: intern(b"XdndPosition\0"),
            status: intern(b"XdndStatus\0"),
            leave: intern(b"XdndLeave\0"),
            drop: intern(b"XdndDrop\0"),
            finished: intern(b"XdndFinished\0"),
            selection: intern(b"XdndSelection\0"),
            action_copy: intern(b"XdndActionCopy\0"),
            type_list: intern(b"XdndTypeList\0"),
            uri_list: intern(b"text/uri-list\0"),
            drop_property: intern(b"AzulXdndDrop\0"),
            source: 0,
            source_version: 0,
            type_ok: false,
            last_pos: LogicalPosition::new(0.0, 0.0),
            pending_drop: false,
            hover_paths: Vec::new(),
        }
    }
}

pub struct X11Window {
    /// Raw pointer motion accumulated since the last event pass (coalesced to avoid per-report callbacks).
    pub pending_raw_motion: (f64, f64),
    /// Slave device that produced the accumulated motion.
    pub pending_raw_motion_device: u64,
    /// Rotation accumulated across the current XI pinch. `delta_angle` is a
    /// per-update delta in degrees, so an absolute angle only exists as a sum.
    pub pinch_accumulated_rotation: f32,
    /// An XI pinch began and has not reported an update yet: its first update
    /// carries `DetectedPinch::began` (XI's `scale` is already cumulative).
    pub pinch_began: bool,
    /// Travel accumulated across the current XI swipe; the direction is only
    /// decided at the end event.
    pub swipe_accumulated: (f32, f32),

    pub xlib: Rc<Xlib>,
    /// Always `Some` on Linux, where libEGL is required. Off Linux (XQuartz
    /// ships none) `None` means the GPU path is never tried: the window
    /// renders on the CPU, which is the default anyway.
    pub egl: Option<Rc<Egl>>,
    /// libxkbcommon handle (`None` off Linux such as XQuartz, where core `XLookupString`/XIM still works).
    pub xkb: Option<Rc<Xkb>>,
    /// `libxkbcommon-x11`, when available, for per-master-keyboard keymaps on secondary seats.
    xkb_x11: Option<Rc<dlopen::XkbX11>>,
    /// The xkbcommon context the per-device keymaps are built in (lazily).
    seat_xkb_context: *mut defines::xkb_context,
    /// XKB extension event base (`-1` if unavailable), used to match `XkbMapNotify` and drop stale seat keymaps.
    xkb_event_base: c_int,
    /// One keymap + state per non-primary master keyboard (XI device id),
    /// built on first key from that device, dropped on `XI_HierarchyChanged`.
    seat_keymaps: std::collections::HashMap<c_int, SeatXkb>,
    pub xrender: Option<Rc<dlopen::Xrender>>, // Optional XRender for ARGB visual detection
    /// Optional XShape for alpha-shaped windows (loaded on first use).
    xext: Option<Rc<dlopen::Xext>>,
    xext_probed: bool,
    /// Lazily loaded libgtk-3 IM context fallback for positioning the IME window when XIM is absent.
    gtk_im: std::cell::OnceCell<Option<super::gtk_im::GtkImFallback>>,
    pub display: *mut Display,
    /// True if this window opened `display` and owns closing and draining it.
    ///
    /// Child windows (menus/dialogs) reuse their parent's display; the owner dispatches by `XAnyEvent.window`.
    pub owns_display: bool,
    pub window: Window,
    /// Parent window registry ID (`0` for toplevels), used to position `RelativeToParentWindow` popups.
    parent_window_id: u64,
    pub is_open: bool,
    /// Whether `MapNotify` has been received (`true` after the initial map).
    has_been_mapped: bool,
    /// Last root-absolute origin resolved from a `ConfigureNotify`, reused by
    /// the configures in the middle of a drag-resize burst.
    last_absolute_origin: Option<(i32, i32)>,
    /// Timestamp of the last continuous (trackpad) scroll, used to infer gesture end (see [`TRACKPAD_GESTURE_IDLE`]).
    pub(super) last_continuous_scroll: Option<std::time::Instant>,
    wm_delete_window_atom: Atom,
    /// XDND drop-target protocol state (atoms + live drag session).
    xdnd: XdndState,
    ime_manager: Option<events::ImeManager>,
    /// Dead-key / Compose sequencer for the fallback `XLookupString` path when no XIM is active.
    compose: Option<crate::desktop::shell2::linux::common::compose::ComposeSequencer>,
    /// Whether the XIC currently holds input focus (starts `true`; synced with editable and window focus).
    ime_ic_focused: bool,
    render_mode: RenderMode,
    tooltip: Option<tooltip::TooltipWindow>,
    screensaver_inhibit_cookie: Option<u32>, // D-Bus cookie for ScreenSaver.Inhibit
    dbus_connection: Option<*mut super::dbus::DBusConnection>, // D-Bus session connection

    // ARGB visual support for true background transparency
    // See: https://stackoverflow.com/a/9215724 (inspired by datenwolf/FTB)
    pub has_argb_visual: bool, // True if window was created with 32-bit ARGB visual
    pub argb_colormap: Option<Colormap>, // Custom colormap for ARGB visual (needs cleanup)

    // XInput2 touch+pen feed (None if libXi/the extension is unavailable).
    xi: Option<Rc<dlopen::Xi>>,
    xi_opcode: c_int,
    /// deviceid -> (pressure#, tiltX#, tiltY#, pressure_max); -1 = absent valuator.
    pen_valuators: std::collections::HashMap<c_int, PenAxes>,
    /// Map from master keyboard ID to its paired master pointer (seat) ID, refreshed on `XI_HierarchyChanged`.
    master_keyboards: std::collections::HashMap<c_int, c_int>,
    /// Per-seat scancode -> keycode maps for the non-primary seats
    /// (`pressed_key_vks` is the primary's).
    seat_pressed_key_vks: std::collections::HashMap<
        u64,
        std::collections::BTreeMap<u32, azul_core::window::VirtualKeyCode>,
    >,
    /// deviceid -> smooth-scroll (XI2.1) axes of that device.
    scroll_valuators: std::collections::HashMap<c_int, ScrollAxes>,
    /// Slave device IDs identified as stylus erasers by device name.
    eraser_devices: std::collections::HashSet<c_int>,
    /// Slave device ids that are tablet PADs (ExpressKeys + ring/strip).
    pad_devices: std::collections::HashMap<c_int, PadAxes>,
    /// Accumulated pad state, published to the gesture manager on each event.
    pad_state: azul_layout::managers::gesture::TabletPadState,
    /// Enumerated tablet devices (identity and capabilities), populated at init for the gesture manager.
    tablet_device_infos: Vec<azul_layout::managers::gesture::TabletDeviceInfo>,
    /// `(deviceid, valuator number)` -> last absolute value seen. Scroll
    /// valuators accumulate, so a delta needs the previous reading.
    scroll_last_values: std::collections::HashMap<(c_int, c_int), f64>,
    /// Which `ModN` bit is Alt / Super / AltGr on the current keyboard;
    /// refreshed on `MappingNotify`.
    modifier_masks: ModifierMasks,
    /// Physical keycode -> `VirtualKeyCode` recorded on press, used on release so modifier changes
    /// (e.g. releasing AltGr mid-press) do not leave keys latched when `XkbKeycodeToKeysym` is absent.
    pressed_key_vks: std::collections::BTreeMap<u32, azul_core::window::VirtualKeyCode>,
    /// Cached XI2 slave device ID -> `PointerSource` (avoids per-motion `XIQueryDevice` round trips; cleared on hotplug).
    pointer_source_cache: std::collections::BTreeMap<c_int, azul_core::events::PointerSource>,
    /// Latest buffered `MotionNotify` in the current drain batch (see `flush_pending_motion`).
    pending_motion: Option<defines::XMotionEvent>,
    /// Focus / editing / caret identity the IME state was last synced for.
    /// Gates the (non-trivial) caret-rect recompute behind an actual change.
    ime_sync_key: ImeSyncKey,

    // Shell2 state (common fields shared with all platforms)
    pub common: event::CommonWindowState,
    new_frame_ready: Arc<(Mutex<bool>, Condvar)>,
    /// XRandR event base (if available). Screen change events have type xrandr_event_base + 0.
    pub xrandr_event_base: Option<i32>,

    // Native timers via timerfd (kqueue on off-Linux targets; see `linux/timer.rs`): TimerId -> fd.
    pub timer_fds: std::collections::BTreeMap<usize, i32>,

    /// Interned `_NET_WM_STATE` and four state atoms, cached to avoid per-`PropertyNotify` round trips.
    net_wm_state_atoms: Option<[Atom; 5]>,
    last_present_at: Option<std::time::Instant>,
    pace_fd: i32,

    // Multi-window support
    /// Pending window creation requests (for popup menus, dialogs, etc.)
    /// Processed in Phase 3 of the event loop
    pub pending_window_creates: Vec<WindowCreateOptions>,

    // GNOME native menu V2 with dlopen (no compile-time dependency)
    pub gnome_menu: Option<super::gnome_menu::GnomeMenuManager>,

    // Shared resources
    pub resources: Arc<super::AppResources>,

    /// Dynamic selector context for evaluating conditional CSS properties
    /// (viewport size, OS, theme, etc.) - updated on resize and theme change
    pub dynamic_selector_context: azul_css::dynamic_selector::DynamicSelectorContext,

    /// Shared CPU rendering backend (retained pixmap, compositor, glyph cache, damage diff, and scroll shift).
    #[cfg(feature = "cpurender")]
    cpu_backend: crate::desktop::shell2::headless::CpuBackend,
    /// Cached BGRA conversion buffer reused across CPU frames
    #[cfg(feature = "cpurender")]
    bgra_buffer: Vec<u8>,
    /// MIT-SHM upload of the CPU present (`shm.rs`): `Some` while the window
    /// uploads through a shared segment, `None` once it fell back to
    /// `XPutImage` (or before the first CPU present probed it).
    shm_upload: Option<shm::X11ShmUpload>,
    /// The MIT-SHM probe ran (once per window; its fallback is sticky).
    shm_probed: bool,

    /// Set on `Expose`/`MapNotify` so the next CPU present uploads the full retained frame even with no damage.
    os_present_requested: bool,

    /// eventfd written by the WebRender Notifier (backend thread) when a
    /// frame finishes building; polled in `wait_for_events` so the loop wakes
    /// and presents immediately instead of on the next X event.
    frame_ready_wake_fd: i32,

    /// Damage rects for incremental rendering (CPU and GPU)
    gpu_damage_rects: Vec<azul_core::geom::LogicalRect>,
    /// The WM's `_NET_SUPPORTED` list, read once (it changes only when the
    /// window manager is replaced) and consulted before handing it a drag.
    net_supported_cache: Option<Vec<std::os::raw::c_ulong>>,

    /// Latched repaint request retired by `render_and_present` (uses epochs so re-arms during render survive).
    needs_redraw: crate::desktop::shell2::common::event::LatchedRequest,

    /// The desktop's accessibility settings (the text size, the contrast, the motion ...), watched from a thread
    /// this window owns; `check_timers_and_threads` takes what it found.
    preference_watcher: super::system_style::PreferenceWatcher,

    /// True on creation for `size_to_content` windows (menus/popups), cleared after measuring and mapping.
    size_to_content_pending: bool,

    /// The window's `<webview>`s (`linux::webview::WpeWebViews`), made at
    /// the first one: an app without a web view never loads WPE WebKit.
    webviews: Option<super::webview::WpeWebViews>,

    // Accessibility
    /// Linux accessibility adapter
    #[cfg(feature = "a11y")]
    pub accessibility_adapter: accessibility::LinuxAccessibilityAdapter,
}

#[derive(Debug, Clone, Copy)]
pub enum X11Event {
    Redraw,
    Close,
    Other,
}

/// Window focus, active editing node, and caret position tracked for IME sync.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ImeSyncKey {
    window_focused: bool,
    /// `(dom index, node index)` of the editing session, if any.
    editing_node: Option<(usize, usize)>,
    cursor: Option<azul_core::selection::TextCursor>,
}

// Lifecycle methods (formerly on PlatformWindow V1 trait)
impl X11Window {
    /// Non-blocking poll for timers, D-Bus menus, pending renders, and X11 events.
    pub fn poll_event(&mut self) -> Option<X11Event> {
        // Check timers and threads before processing X11 events
        self.check_timers_and_threads();

        // Process GNOME menu DBus messages (non-blocking)
        if let Some(ref manager) = self.gnome_menu {
            manager.process_messages();
        }
        self.process_pending_menu_callbacks();

        // Measure and map unmapped size_to_content windows (menus/tooltips) before the first present.
        if self.size_to_content_pending {
            self.apply_size_to_content();
        }
        // Trigger a render when layout, VirtualView updates, or redraws are pending (compositors omit initial Expose).
        let vview_pending = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| !lw.pending_virtual_view_updates.is_empty())
            .unwrap_or(false);
        // needs_redraw is included deliberately: MapNotify, Expose and the CPU
        // shm retry all set ONLY that, and a gate that ignores it leaves those
        // events with no path to a frame at all.
        if (self.common.regeneration_pending()
            || self.common.resize_relayout_pending()
            || vview_pending
            || self.needs_redraw.pending())
            && self.pace_allows_render()
        {
            if let Err(e) = self.render_and_present() {
                log_error!(
                    LogCategory::Rendering,
                    "[X11] forced initial render_and_present failed: {:?}",
                    e
                );
            }
        }

        // Only the display owner drains the shared queue and dispatches events to child windows by XID.
        if self.owns_display {
            while unsafe { (self.xlib.XPending)(self.display) } > 0 {
                let mut event: XEvent = unsafe { std::mem::zeroed() };
                unsafe { (self.xlib.XNextEvent)(self.display, &mut event) };
                self.dispatch_shared_display_event(&mut event);
            }
            // Batch boundary: deliver the newest motion of this drain.
            self.flush_pending_motion_all();
        }

        None
    }

    /// Dispatch one dequeued `XEvent` to the window matching `XAnyEvent.window` (or self if unknown).
    ///
    /// XI2 `GenericEvent`s do not carry a window in `XAnyEvent` and are routed inside `handle_xi_event` instead.
    fn dispatch_shared_display_event(&mut self, event: &mut XEvent) {
        if unsafe { event.type_ } == defines::GenericEvent {
            // Same raw-event trace handle_event emits for every other type.
            crate::plog_trace!("[x11 ev] raw GenericEvent (#{})", defines::GenericEvent);
            handle_xi_event(self, event);
            return;
        }
        let target = unsafe { event.any.window } as u64;
        // self.window is an XID (c_ulong) = u32 on 32-bit targets, so
        // widen it to match `target: u64` (no-op on 64-bit).
        if target == self.window as u64 {
            self.handle_event(event);
        } else if let Some(wptr) = unsafe { super::registry::get_window(target) } {
            // Dispatch to the child window that owns this X window.
            match unsafe { &mut *wptr } {
                super::LinuxWindow::X11(child) => child.handle_event(event),
                _ => self.handle_event(event),
            };
        } else {
            // Unknown/just-closed target — handle on self so it isn't lost.
            self.handle_event(event);
        }
    }

    // Frame presentation goes through render_and_present so damage bookkeeping runs consistently.

    /// Process pending accessibility actions from assistive technology (e.g. Orca)
    #[cfg(feature = "a11y")]
    pub fn process_accessibility_actions(&mut self) {
        let mut actions = Vec::new();
        while let Some(action) = self.accessibility_adapter.poll_action() {
            actions.push(action);
        }
        if actions.is_empty() {
            return;
        }
        if self.resources.app_shared.settings().linux.a11y_debug {
            eprintln!(
                "[a11y] {} action(s) polled: {:?}",
                actions.len(),
                actions
                    .iter()
                    .map(|(d, n, a)| (d.inner, n.index(), format!("{:?}", a)))
                    .collect::<Vec<_>>()
            );
        }

        // Shared across backends via PlatformWindow::dispatch_accessibility_actions.
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.dispatch_accessibility_actions(actions);
        self.request_redraw();
    }

    /// Current HiDPI scale factor (`size.dpi / 96`; `1.0` at 96 DPI) converting between logical and physical pixels.
    #[inline]
    pub(crate) fn hidpi(&self) -> f32 {
        // Use exact `dpi / 96` (`frame_dpi_factor`) matching the renderer rather than rounded `get_hidpi_factor()`.
        azul_layout::window::present_geometry::frame_dpi_factor(
            self.common.current_window_state().size.dpi,
        )
    }

    /// Convert physical (X11 wire) coordinates to a logical position.
    #[inline]
    pub(crate) fn to_logical_pos(&self, x: f32, y: f32) -> LogicalPosition {
        let s = self.hidpi();
        LogicalPosition::new(x / s, y / s)
    }

    /// for incremental invalidation; otherwise sends a full-surface Expose.
    pub fn request_redraw(&mut self) {
        // Latch redraw intent and post a synthetic Expose to wake a blocking poll().
        self.needs_redraw.raise();
        // Use per-rect Expose events when damage rects available
        if !self.gpu_damage_rects.is_empty() {
            let rects: Vec<_> = self.gpu_damage_rects.drain(..).collect();
            for dr in &rects {
                let mut event: XEvent = unsafe { std::mem::zeroed() };
                let expose = unsafe { &mut event.expose };
                expose.type_ = Expose;
                expose.display = self.display;
                expose.window = self.window;
                // gpu_damage_rects are logical; Expose wire coordinates are physical.
                let s = self.hidpi();
                expose.x = (dr.origin.x * s).floor() as i32;
                expose.y = (dr.origin.y * s).floor() as i32;
                expose.width = (dr.size.width * s).ceil() as i32 + 1;
                expose.height = (dr.size.height * s).ceil() as i32 + 1;
                unsafe {
                    (self.xlib.XSendEvent)(self.display, self.window, 0, ExposureMask, &mut event);
                }
            }
            unsafe { (self.xlib.XFlush)(self.display) };
            return;
        }

        // Full-surface redraw fallback
        let mut event: XEvent = unsafe { std::mem::zeroed() };
        let expose = unsafe { &mut event.expose };
        expose.type_ = Expose;
        expose.display = self.display;
        expose.window = self.window;
        unsafe {
            (self.xlib.XSendEvent)(self.display, self.window, 0, ExposureMask, &mut event);
            (self.xlib.XFlush)(self.display);
        }
    }

    /// Destroy the X11 window, free the ARGB colormap, and close the display.
    /// Its graphics go first ([`Self::release_graphics`]), while the window
    /// and the display they depend on are alive.
    pub fn close(&mut self) {
        // The popups this window opened close with it (a popup's own popup has
        // no other parent to close it).
        PlatformWindow::close_transient_windows(self);
        self.release_graphics();
        if self.is_open {
            self.is_open = false;
            // The tooltip is a window on this display with a graphics context of its own: gone before the
            // display closes, not when this window is dropped after it.
            self.tooltip = None;
            unsafe {
                // Release a menu/popup's pointer grab on close (no-op otherwise).
                if self.common.current_window_state().flags.window_type
                    == azul_core::window::WindowType::Menu
                {
                    (self.xlib.XUngrabPointer)(self.display, defines::CurrentTime);
                }
                (self.xlib.XDestroyWindow)(self.display, self.window);
                // Free the ARGB colormap if we created one
                if let Some(colormap) = self.argb_colormap.take() {
                    (self.xlib.XFreeColormap)(self.display, colormap);
                }
                // Only close a display we OWN; child windows share a parent's.
                if self.owns_display {
                    // Transfer display ownership to a surviving child window before closing to prevent use-after-free.
                    let mut handed_over = false;
                    for wid in super::registry::get_all_window_ids() {
                        if wid == self.window as u64 {
                            continue;
                        }
                        if let Some(wptr) = super::registry::get_window(wid) {
                            if let super::LinuxWindow::X11(w) = &mut *wptr {
                                if w.display == self.display && w.is_open {
                                    w.owns_display = true;
                                    handed_over = true;
                                    break;
                                }
                            }
                        }
                    }
                    if !handed_over {
                        (self.xlib.XCloseDisplay)(self.display);
                    }
                }
            }
        }
    }

    /// Release GPU/CPU graphics resources while the X window and display remain alive.
    ///
    /// Runs once before `close()` (not in `Drop`); binds this window's GL context so WebRender and
    /// shader cleanup do not affect another window, then restores the previous context binding.
    fn release_graphics(&mut self) {
        let mut binding = None;
        if let RenderMode::Gpu(ref gl_context, _) = self.render_mode {
            binding = Some((
                gl::EglBinding::current(&gl_context.egl),
                gl_context.egl.clone(),
                gl_context.egl_context,
            ));
            gl_context.make_current();
        }
        self.common.deinit_renderer();
        if let Some(doc_id) = self.common.document_id {
            crate::desktop::gl_texture_integration::remove_document_textures(&doc_id);
        }
        self.common.gl_context_ptr = OptionGlContextPtr::None;
        // `RenderMode::Cpu(Option<GC>)` holds a bare X resource id and the enum
        // has no `Drop`: the GC is freed by hand, or the X server keeps one
        // per window for the life of the connection.
        if let RenderMode::Cpu(Some(gc)) = self.render_mode {
            unsafe {
                (self.xlib.XFreeGC)(self.display, gc);
            }
        }
        // The MIT-SHM segment: detached while the display is still open.
        if let Some(mut shm) = self.shm_upload.take() {
            unsafe { shm.destroy(&self.xlib, self.display) };
        }
        // The EGL context and surface go here (`GlContext::drop`, which also
        // unbinds whatever is current).
        self.render_mode = RenderMode::None;
        if let Some((binding, egl, closing)) = binding {
            binding.restore_unless(&egl, closing);
        }
    }

    /// Returns `true` if the window has not been closed.
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// The session ends (a logout, a shutdown: `common::session_end`): the window is asked
    /// as WM_DELETE_WINDOW asks it, and closes unless a callback holds it ("Save changes?").
    pub(crate) fn ask_to_close_for_session_end(&mut self) {
        let window_type = self.common.current_window_state().flags.window_type;
        if !self.is_open || !super::super::common::session_end::asks_before_session_end(window_type) {
            return;
        }
        let outcome = self.run_close_protocol("x11.session_end");
        // Confirmed, `close_requested` stays up and the run loop closes the
        // window this turn, as after WM_DELETE_WINDOW.
        self.apply_event_result(outcome.result);
    }

    /// Return `true` if a callback set `flags.close_requested` (the run loop converts this to `close()`).
    pub fn close_requested(&self) -> bool {
        self.common.current_window_state().flags.close_requested
    }
}

impl X11Window {
    fn ensure_layout_window_initialized(&mut self) -> Result<(), WindowError> {
        if self.common.layout_window.is_some() {
            return Ok(());
        }
        let mut layout_window =
            crate::desktop::shell2::common::layout::layout_window_sharing_fonts(
                self.resources.font_manager.as_ref(),
                &self.resources.fc_cache,
            )
            .map_err(|e| {
                WindowError::PlatformError(format!("Failed to create LayoutWindow: {:?}", e))
            })?;

        if let Some(doc_id) = self.common.document_id {
            layout_window.document_id = doc_id;
        }
        if let Some(ns_id) = self.common.id_namespace {
            layout_window.id_namespace = ns_id;
        }
        layout_window.current_window_state = self.common.current_window_state().clone();
        layout_window.renderer_type = Some(azul_core::window::RendererType::Hardware);
        layout_window.routes = self.resources.config.routes.clone();
        self.resources
            .app_shared
            .seed_window(&mut layout_window, &self.resources.config);
        layout_window.webviews.set_platform(super::webview::platform());
        if let Ok(mut guard) = layout_window.monitors.lock() {
            *guard = crate::desktop::display::get_monitors();
        }
        self.common.set_layout_window(layout_window);
        // The tablet-device list was enumerated at window creation, before
        // any layout window existed to hold it; hand it over now so
        // `CallbackInfo::get_tablet_devices` answers from the first frame.
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.gesture_drag_manager
                .set_tablet_devices(self.tablet_device_infos.clone());
        }
        Ok(())
    }

    /// Publish the window title to both UTF-8 `_NET_WM_NAME` and Latin-1 `WM_NAME`.
    fn publish_window_title(&self, title: &str) {
        let bytes = window_title_bytes(title);
        unsafe {
            let utf8 =
                (self.xlib.XInternAtom)(self.display, b"UTF8_STRING\0".as_ptr() as *const c_char, 0);
            let net_name = (self.xlib.XInternAtom)(
                self.display,
                b"_NET_WM_NAME\0".as_ptr() as *const c_char,
                0,
            );
            (self.xlib.XChangeProperty)(
                self.display,
                self.window,
                net_name,
                utf8,
                8,
                defines::PropModeReplace,
                bytes.as_ptr(),
                bytes.len() as i32,
            );
            let wm_name =
                (self.xlib.XInternAtom)(self.display, b"WM_NAME\0".as_ptr() as *const c_char, 0);
            let string_atom =
                (self.xlib.XInternAtom)(self.display, b"STRING\0".as_ptr() as *const c_char, 0);
            (self.xlib.XChangeProperty)(
                self.display,
                self.window,
                wm_name,
                string_atom,
                8,
                defines::PropModeReplace,
                bytes.as_ptr(),
                bytes.len() as i32,
            );
        }
    }

    /// Update `_NET_WM_ICON` on a live window (for `App::set_app_icon`).
    pub(crate) fn apply_app_icon(&mut self, icons: &[(u32, u32, Vec<u8>)]) {
        let refs: Vec<(u32, u32, &[u8])> = icons
            .iter()
            .map(|(w, h, bytes)| (*w, *h, bytes.as_slice()))
            .collect();
        if !refs.is_empty() {
            unsafe {
                apply_net_wm_icon(&self.xlib, self.display, self.window, &refs);
            }
        }
    }

    /// Create a new X11 window sharing font cache, app data, and system styling across windows.
    pub fn new_with_resources(
        mut options: WindowCreateOptions,
        resources: Arc<super::AppResources>,
    ) -> Result<Self, WindowError> {
        // If background_color is None and no material effect, use system window background
        // Note: When a material is set, the renderer will use transparent clear color automatically
        crate::desktop::shell2::common::resolve_initial_background_color(
            &mut options,
            &resources.system_style,
            resources.app_shared.mode(),
        );

        // Extract create_callback before consuming options
        let create_callback = options.create_callback.clone();

        // The marks of the app's start (`AZ_STARTUP=1`): a handle of its own, the window moves out of here.
        let startup = resources.app_shared.startup_handle();
        startup.mark("x11:new_begin");
        let xlib = Xlib::new()
            .map_err(|e| WindowError::PlatformError(format!("Failed to load libX11: {:?}", e)))?;
        // Skip EGL/GL init when CPU rendering is forced (AZ_BACKEND=cpu / HwAcceleration::Disabled).
        let force_cpu = matches!(
            crate::desktop::shell2::common::compositor::AzBackend::resolve(
                resources.app_shared.settings().shell.backend.as_deref(),
                options
                    .renderer
                    .as_option()
                    .map(|r| r.hw_accel)
                    .or(Some(options.window_state.renderer_options.hw_accel))
            ),
            crate::desktop::shell2::common::compositor::AzBackend::Cpu
                | crate::desktop::shell2::common::compositor::AzBackend::Headless
        );
        // EGL is optional; without it windows fall back to the CPU renderer.
        let egl = if force_cpu {
            None
        } else {
            Egl::new()
                .map_err(|e| {
                    crate::plog_info!("[X11] libEGL not loaded ({:?}) - CPU rendering only", e);
                })
                .ok()
        };
        // libxkbcommon is optional off Linux (e.g. XQuartz); core XLookupString/XIM still works.
        #[cfg(target_os = "linux")]
        let xkb = Some(Xkb::new().map_err(|e| {
            WindowError::PlatformError(format!("Failed to load libxkbcommon: {:?}", e))
        })?);
        #[cfg(not(target_os = "linux"))]
        let xkb = Xkb::new()
            .map_err(|e| {
                crate::plog_info!(
                    "[X11] libxkbcommon not loaded ({:?}) - keys go through core Xlib, no \
                     compose table without an input method",
                    e
                );
            })
            .ok();

        // Set custom X11 error handler to prevent application crashes
        // The default handler terminates the app on any X protocol error
        unsafe {
            (xlib.XSetErrorHandler)(Some(x11_error_handler));
        }
        startup.mark("x11:libs_loaded");

        // Set LC_CTYPE from the environment before XOpenDisplay/XOpenIM for dead-key and CJK IME support (keep LC_NUMERIC="C").
        {
            use std::sync::Once;
            static SET_LOCALE: Once = Once::new();
            SET_LOCALE.call_once(|| unsafe {
                libc::setlocale(libc::LC_CTYPE, b"\0".as_ptr() as *const libc::c_char);
            });
        }

        // Reuse the parent's display for child windows so one pump drains the shared connection.
        let shared_parent_display: Option<*mut Display> = if options.parent_window_id != 0 {
            unsafe {
                super::registry::get_window(options.parent_window_id).and_then(
                    |wptr| match &*wptr {
                        super::LinuxWindow::X11(parent) => Some(parent.display),
                        _ => None,
                    },
                )
            }
        } else {
            None
        };
        let (display, owns_display) = match shared_parent_display {
            Some(d) => (d, false),
            None => (unsafe { (xlib.XOpenDisplay)(std::ptr::null()) }, true),
        };
        startup.mark("x11:display_opened");
        if display.is_null() {
            return Err(WindowError::PlatformError(
                "Failed to open X display".into(),
            ));
        }

        // Enable detectable auto-repeat once on the display owner so held keys emit Press..Release without synthetic Releases.
        if owns_display {
            if let Some(set_dar) = xlib.XkbSetDetectableAutoRepeat {
                unsafe {
                    (set_dar)(display, 1, std::ptr::null_mut());
                }
            }
        }
        // Select XKB map-change events so layout switches invalidate cached per-seat keymaps.
        let xkb_event_base: c_int = match (xlib.XkbQueryExtension, xlib.XkbSelectEvents) {
            (Some(query), Some(select)) => {
                let (mut opcode, mut event_base, mut error_base) =
                    (0 as c_int, 0 as c_int, 0 as c_int);
                let (mut major, mut minor) = (1 as c_int, 0 as c_int);
                let ok = unsafe {
                    (query)(
                        display,
                        &mut opcode,
                        &mut event_base,
                        &mut error_base,
                        &mut major,
                        &mut minor,
                    )
                };
                if ok != 0 {
                    let mask = defines::XkbMapNotifyMask | defines::XkbNewKeyboardNotifyMask;
                    unsafe {
                        (select)(display, defines::XkbUseCoreKbd, mask, mask);
                    }
                    event_base
                } else {
                    -1
                }
            }
            _ => -1,
        };

        let screen = unsafe { (xlib.XDefaultScreen)(display) };
        let root = unsafe { (xlib.XRootWindow)(display, screen) };

        // Try to load XRender for ARGB visual detection (optional)
        // See: https://stackoverflow.com/a/9215724 (inspired by datenwolf/FTB)
        let xrender = match dlopen::Xrender::new() {
            Ok(x) => Some(x),
            Err(e) => {
                // Only symptom otherwise: transparent windows silently render
                // opaque (ARGB visual detection short-circuits on the None).
                crate::plog_warn!(
                    "[X11] libXrender could not be loaded ({:?}) — ARGB visual detection \
                     disabled, transparent windows will render opaque",
                    e
                );
                None
            }
        };

        let mut attributes: XSetWindowAttributes = unsafe { std::mem::zeroed() };
        let event_mask = X11_WINDOW_EVENT_MASK;

        // Override-redirect is controlled by WindowCreateOptions (popups/menus), not decorations == None (CSD windows stay WM-managed).
        if options
            .window_state
            .platform_specific_options
            .linux_options
            .x11_override_redirect
        {
            attributes.override_redirect = 1;
        }
        attributes.event_mask = event_mask;

        // Detect DPI before XCreateWindow/layout so `size.dimensions` stays logical while wire sizes are physical.
        let mut size = options.window_state.size;
        size.dpi = detect_initial_dpi(&xlib, display);
        if size.dpi != 96 {
            log_debug!(
                LogCategory::Platform,
                "[X11] initial DPI detected: {} (scale {})",
                size.dpi,
                size.dpi as f32 / 96.0
            );
        }
        let scale = size.get_hidpi_factor().inner.get();
        crate::desktop::shell2::common::opening::fit_new_window(&mut options, crate::desktop::display::get_monitors().as_ref(), |_| scale);
        size.dimensions = options.window_state.size.dimensions;
        let position = options.window_state.position;
        // Place window on the monitor specified by `window_state.monitor_id` (default 0).
        let monitor_id = options.window_state.monitor_id.into_option().unwrap_or(0);

        // Try to create window with ARGB visual for true background transparency
        // This allows background-only transparency where the background is transparent
        // but rendered content stays opaque (using glClearColor with alpha=0)
        let (window_handle, has_argb_visual, argb_colormap) = try_create_argb_window(
            &xlib,
            xrender.as_ref(),
            display,
            screen,
            root,
            &size,
            &mut attributes,
            event_mask,
        )
        .unwrap_or_else(|| {
            // Fallback to simple window without ARGB visual (wire size = physical px)
            let phys = size.get_physical_size();
            let window = unsafe {
                (xlib.XCreateSimpleWindow)(
                    display,
                    root,
                    0,
                    0,
                    phys.width.max(1),
                    phys.height.max(1),
                    1,
                    0,
                    0,
                )
            };
            (window, false, None)
        });

        unsafe { (xlib.XSelectInput)(display, window_handle, event_mask) };
        startup.mark("x11:window_created");

        // XInput2: select touch + pen/tablet events (best-effort; core events otherwise).
        let (
            xi,
            xi_opcode,
            pen_valuators,
            scroll_valuators,
            eraser_devices,
            pad_devices,
            tablet_device_infos,
        ) = init_xinput2(&xlib, display, window_handle);
        let modifier_masks = query_modifier_masks(&xlib, display);

        let wm_delete_window_atom =
            unsafe { (xlib.XInternAtom)(display, b"WM_DELETE_WINDOW\0".as_ptr() as _, 0) };
        unsafe {
            (xlib.XSetWMProtocols)(
                display,
                window_handle,
                [wm_delete_window_atom].as_mut_ptr(),
                1,
            )
        };

        // Set EWMH _NET_WM_WINDOW_TYPE so compositors apply shadows/stacking even for override-redirect popups.
        {
            use azul_core::window::WindowType;
            let type_atom_name: Option<&[u8]> = match options.window_state.flags.window_type {
                WindowType::Menu => Some(b"_NET_WM_WINDOW_TYPE_POPUP_MENU\0".as_slice()),
                WindowType::Tooltip => Some(b"_NET_WM_WINDOW_TYPE_TOOLTIP\0".as_slice()),
                WindowType::Dialog => Some(b"_NET_WM_WINDOW_TYPE_DIALOG\0".as_slice()),
                WindowType::Normal => None,
            };
            if let Some(name) = type_atom_name {
                unsafe {
                    let net_wm_window_type = (xlib.XInternAtom)(
                        display,
                        b"_NET_WM_WINDOW_TYPE\0".as_ptr() as *const c_char,
                        0,
                    );
                    let type_atom = (xlib.XInternAtom)(display, name.as_ptr() as *const c_char, 0);
                    // format=32 properties are arrays of C `long` on the wire side
                    // of Xlib (it packs to 32-bit); pass a c_long, not a u32.
                    let type_atom_long: std::os::raw::c_long = type_atom as std::os::raw::c_long;
                    (xlib.XChangeProperty)(
                        display,
                        window_handle,
                        net_wm_window_type,
                        defines::XA_ATOM,
                        32,
                        defines::PropModeReplace,
                        &type_atom_long as *const std::os::raw::c_long as *const u8,
                        1,
                    );
                }
            }
        }

        // Mark dialogs (`anchor="dialog"`) as WM_TRANSIENT_FOR their parent window.
        if options.window_state.flags.window_type == azul_core::window::WindowType::Dialog
            && options.parent_window_id != 0
        {
            // The predefined `XA_WINDOW` atom: the property holds one window id.
            const XA_WINDOW: defines::Atom = 33;
            unsafe {
                let wm_transient_for = (xlib.XInternAtom)(
                    display,
                    b"WM_TRANSIENT_FOR\0".as_ptr() as *const c_char,
                    0,
                );
                let parent = options.parent_window_id as std::os::raw::c_long;
                (xlib.XChangeProperty)(
                    display,
                    window_handle,
                    wm_transient_for,
                    XA_WINDOW,
                    32,
                    defines::PropModeReplace,
                    &parent as *const std::os::raw::c_long as *const u8,
                    1,
                );
            }
        }

        // Apply Motif decoration hints before mapping so frameless/CSD windows do not flash a WM frame.
        unsafe {
            apply_motif_wm_hints(
                &xlib,
                display,
                window_handle,
                options.window_state.flags.decorations,
            );
        }

        // Publish per-window or default app icons to _NET_WM_ICON (shared for window and taskbar on X11).
        {
            use azul_core::window::WindowIcon;

            let mut icons: Vec<(u32, u32, &[u8])> = Vec::new();
            let linux_opts = &options.window_state.platform_specific_options.linux_options;
            if let Some(icon) = linux_opts.window_icon.as_ref() {
                match icon {
                    WindowIcon::Small(i) => icons.push((16, 16, i.rgba_bytes.as_ref())),
                    WindowIcon::Large(i) => icons.push((32, 32, i.rgba_bytes.as_ref())),
                }
            }
            // Fall back to the process-wide default icon from App::set_app_icon.
            let default_icons = if icons.is_empty() {
                crate::desktop::app_icon::default_window_icons()
            } else {
                None
            };
            if let Some(ref d) = default_icons {
                for (w, h, bytes) in d.iter() {
                    icons.push((*w, *h, bytes.as_slice()));
                }
            }
            if !icons.is_empty() {
                unsafe {
                    apply_net_wm_icon(&xlib, display, window_handle, &icons);
                }
            }
        }

        // Set WM_CLASS ("instance\0class\0", type STRING) so the WM and taskbar can identify and group the window.
        {
            let classes = &options
                .window_state
                .platform_specific_options
                .linux_options
                .x11_wm_classes;
            let supplied = classes
                .as_ref()
                .first()
                .map(|pair| (pair.key.as_str(), pair.value.as_str()));
            {
                let data = wm_class_payload(supplied, &current_exe_name());
                unsafe {
                    let wm_class_atom =
                        (xlib.XInternAtom)(display, b"WM_CLASS\0".as_ptr() as *const c_char, 0);
                    let string_atom =
                        (xlib.XInternAtom)(display, b"STRING\0".as_ptr() as *const c_char, 0);
                    (xlib.XChangeProperty)(
                        display,
                        window_handle,
                        wm_class_atom,
                        string_atom,
                        8,
                        defines::PropModeReplace,
                        data.as_ptr(),
                        data.len() as i32,
                    );
                }
            }
        }

        // Set _NET_WM_PID and WM_CLIENT_MACHINE per EWMH so the WM can identify and force-quit hung windows.
        unsafe {
            let pid: std::os::raw::c_long = std::process::id() as std::os::raw::c_long;
            let pid_atom =
                (xlib.XInternAtom)(display, b"_NET_WM_PID\0".as_ptr() as *const c_char, 0);
            (xlib.XChangeProperty)(
                display,
                window_handle,
                pid_atom,
                defines::XA_CARDINAL,
                32,
                defines::PropModeReplace,
                &pid as *const std::os::raw::c_long as *const u8,
                1,
            );
            // The hostname has to be the one the WM would see, so it is read
            // from the kernel rather than from the environment.
            let host = client_machine_name();
            if !host.is_empty() {
                let machine_atom = (xlib.XInternAtom)(
                    display,
                    b"WM_CLIENT_MACHINE\0".as_ptr() as *const c_char,
                    0,
                );
                let string_atom =
                    (xlib.XInternAtom)(display, b"STRING\0".as_ptr() as *const c_char, 0);
                (xlib.XChangeProperty)(
                    display,
                    window_handle,
                    machine_atom,
                    string_atom,
                    8,
                    defines::PropModeReplace,
                    host.as_ptr(),
                    host.len() as i32,
                );
            }
        }

        // Intern XDND atoms and advertise version 5 support via XdndAware.
        let xdnd = XdndState::new(&xlib, display);
        unsafe {
            let version: std::os::raw::c_long = 5;
            (xlib.XChangeProperty)(
                display,
                window_handle,
                xdnd.aware,
                defines::XA_ATOM,
                32,
                defines::PropModeReplace,
                &version as *const std::os::raw::c_long as *const u8,
                1,
            );
        }

        let ime_manager = events::ImeManager::new(&xlib, display, window_handle);

        // Share one frame-ready Arc and eventfd (kqueue off-Linux) between WebRender and the window.
        let new_frame_ready_shared = Arc::new((Mutex::new(false), Condvar::new()));
        let frame_ready_wake_fd = super::timer::new_wake_fd();

        let (
            render_mode,
            renderer,
            render_api,
            hit_tester,
            document_id,
            id_namespace,
            gl_context_ptr,
        ) = if force_cpu {
            log_debug!(
                LogCategory::Platform,
                "[X11] CPU rendering requested (AZ_BACKEND=cpu) — skipping GL context (cpurender)"
            );
            let gc = unsafe { (xlib.XCreateGC)(display, window_handle, 0, std::ptr::null_mut()) };
            (
                RenderMode::Cpu(Some(gc)),
                None,
                None,
                None,
                None,
                None,
                None.into(),
            )
        } else {
            // A missing EGL is a GL failure like any other (a host without
            // libEGL arrives here with `egl` None): the Err arm below renders
            // on the CPU instead.
            let gl_init = match egl.as_ref() {
                Some(egl) => gl::GlContext::new(&xlib, egl, display, window_handle),
                None => Err(WindowError::PlatformError("libEGL is not loaded".into())),
            };
            match gl_init {
                Ok(gl_context) => 'gpu: {
                    gl_context.make_current();
                    gl_context.configure_vsync(options.window_state.renderer_options.vsync);
                    // Any GPU initialization failure falls back to CPU rendering for this window.
                    let gl_functions = match GlFunctions::initialize(&gl_context.egl) {
                        Ok(f) => f,
                        Err(e) => {
                            crate::plog_warn!(
                                "[X11] GL function loading failed: {:?} — falling back to CPU \
                                 rendering",
                                e
                            );
                            let gc = unsafe {
                                (xlib.XCreateGC)(display, window_handle, 0, std::ptr::null_mut())
                            };
                            break 'gpu (
                                RenderMode::Cpu(Some(gc)),
                                None,
                                None,
                                None,
                                None,
                                None,
                                None.into(),
                            );
                        }
                    };

                    let new_frame_ready = new_frame_ready_shared.clone();
                    // Signal frame_ready_wake_fd so WebRender wakes poll() when an async frame completes.
                    let wake_fd_for_notifier = frame_ready_wake_fd;
                    let (mut renderer, sender) = match webrender::create_webrender_instance(
                        gl_functions.functions.clone(),
                        Box::new(Notifier {
                            new_frame_ready: new_frame_ready.clone(),
                            wake: Some(Arc::new(move || {
                                super::timer::signal_wake_fd(wake_fd_for_notifier);
                            })),
                        }),
                        wr_translate2::default_renderer_options(
                            &options,
                            wr_translate2::create_program_cache(&gl_functions.functions),
                            // Track accumulated dirty regions across EGL buffer ages for eglSwapBuffersWithDamage.
                            Some(gl_context.wr_damage.clone()),
                        ),
                        None,
                    ) {
                        Ok(rs) => rs,
                        Err(e) => {
                            crate::plog_warn!(
                                "[X11] WebRender init failed: {:?} — falling back to CPU rendering",
                                e
                            );
                            let gc = unsafe {
                                (xlib.XCreateGC)(display, window_handle, 0, std::ptr::null_mut())
                            };
                            break 'gpu (
                                RenderMode::Cpu(Some(gc)),
                                None,
                                None,
                                None,
                                None,
                                None,
                                None.into(),
                            );
                        }
                    };

                    // Register ExternalImageHandler so WebRender can resolve paint/GL external images.
                    renderer.set_external_image_handler(Box::new(
                        crate::desktop::wr_translate2::Compositor::default(),
                    ));

                    let render_api = sender.create_api();
                    // WebRender documents and framebuffers are sized in physical pixels.
                    let phys = size.get_physical_size();
                    let framebuffer_size = webrender::api::units::DeviceIntSize::new(
                        (phys.width as i32).max(1),
                        (phys.height as i32).max(1),
                    );
                    let wr_doc_id = render_api.add_document(framebuffer_size);
                    let document_id = wr_translate2::translate_document_id_wr(wr_doc_id);
                    let id_namespace =
                        wr_translate2::translate_id_namespace_wr(render_api.get_namespace_id());
                    let hit_tester_request = render_api.request_hit_tester(wr_doc_id);
                    // Mark software GL stacks (llvmpipe/swrast) so GLSL-150 SVG/FXAA shaders are skipped.
                    let renderer_type = match crate::desktop::shell2::common::compositor::query_gpu_info(
                    &gl_functions.functions,
                ) {
                    crate::desktop::shell2::common::compositor::GpuCheckResult::Blacklisted {
                        ref info,
                        ref reason,
                    } => {
                        log_warn!(
                            LogCategory::Platform,
                            "[X11] software/blacklisted GL ({}): {} — skipping GPU SVG/FXAA shaders",
                            info.renderer,
                            reason
                        );
                        RendererType::Software
                    }
                    _ => RendererType::Hardware,
                };
                    let gl_ptr = GlContextPtr::new(renderer_type, gl_functions.functions.clone());
                    // Fall back to CPU rendering if the GL shader probe fails (is_gl_usable() == false).
                    let gl_usable = gl_ptr.is_gl_usable();
                    if matches!(renderer_type, RendererType::Hardware) && !gl_usable {
                        crate::plog_warn!(
                            "[X11] GL context unusable (shaders failed to compile at any GLSL \
                             version) — falling back to CPU rendering for this window"
                        );
                        drop(gl_ptr);
                        let gc = unsafe {
                            (xlib.XCreateGC)(display, window_handle, 0, std::ptr::null_mut())
                        };
                        (
                            RenderMode::Cpu(Some(gc)),
                            None,
                            None,
                            None,
                            None,
                            None,
                            None.into(),
                        )
                    } else {
                        let gl_context_ptr = OptionGlContextPtr::Some(gl_ptr);
                        log_debug!(
                            LogCategory::Platform,
                            "[X11] GPU rendering initialized ({}x{})",
                            framebuffer_size.width,
                            framebuffer_size.height
                        );
                        (
                            RenderMode::Gpu(gl_context, gl_functions),
                            Some(renderer),
                            Some(render_api),
                            Some(AsyncHitTester::Requested(hit_tester_request)),
                            Some(document_id),
                            Some(id_namespace),
                            gl_context_ptr,
                        )
                    }
                }
                Err(e) => {
                    log_warn!(
                        LogCategory::Platform,
                        "[X11] GL context creation failed: {:?}, falling back to CPU rendering",
                        e
                    );
                    let gc = unsafe {
                        (xlib.XCreateGC)(display, window_handle, 0, std::ptr::null_mut())
                    };
                    (
                        RenderMode::Cpu(Some(gc)),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None.into(),
                    )
                }
            }
        };

        let is_cpu_mode = matches!(render_mode, RenderMode::Cpu(_));
        startup.mark_with("render_backend", || {
            format!(
                "backend={} requested={} device=x11",
                if is_cpu_mode { "cpu" } else { "gpu" },
                if force_cpu { "cpu" } else { "auto" }
            )
        });
        let xkb_for_compose = xkb.clone();
        let mut common = event::CommonWindowState::new(
            FullWindowState {
                title: options.window_state.title.clone(),
                size, // logical dimensions + DETECTED dpi (see detect_initial_dpi above)
                position: options.window_state.position,
                flags: options.window_state.flags,
                mode: options.window_state.mode,
                debug_state: options.window_state.debug_state,
                keyboard_state: Default::default(),
                mouse_state: Default::default(),
                touch_state: Default::default(),
                ime_position: options.window_state.ime_position,
                platform_specific_options: options.window_state.platform_specific_options.clone(),
                renderer_options: options.window_state.renderer_options,
                background_color: options.window_state.background_color,
                layout_callback: options.window_state.layout_callback,
                // Seed initial monitor ID so get_current_monitor() and WindowMonitorChanged work from startup.
                monitor_id: OptionU32::Some(monitor_id as u32),
                window_id: options.window_state.window_id.clone(),
                window_focused: true,
                active_route: azul_core::resources::OptionRouteMatch::None,
                pointer_seats: azul_core::window::PointerSeatVec::from_const_slice(&[]),
                keyboard_seats: azul_core::window::KeyboardSeatVec::from_const_slice(&[]),
            },
            options.mode,
            options.background_color_light,
            options.background_color_dark,
            resources.fc_cache.clone(),
            resources.system_style.clone(),
            resources.app_data.clone(),
            resources.undo_manager.clone(),
            resources.app_shared.clone(),
        );
        common.renderer = renderer;
        common.render_api = render_api;
        common.hit_tester = hit_tester;
        // Always initialize CPU hit tester (used for pointer hit testing in both GPU and CPU modes).
        common.cpu_hit_tester = Some(azul_layout::headless::CpuHitTester::new());
        common.document_id = document_id;
        common.id_namespace = id_namespace;
        common.gl_context_ptr = gl_context_ptr;

        let mut window = Self {
            xlib,
            egl,
            xkb,
            xkb_x11: dlopen::XkbX11::new().ok(),
            seat_xkb_context: std::ptr::null_mut(),
            xkb_event_base,
            seat_keymaps: std::collections::HashMap::new(),
            xrender,
            xext: None,
            xext_probed: false,
            gtk_im: std::cell::OnceCell::new(),
            display,
            parent_window_id: options.parent_window_id,
            owns_display,
            window: window_handle,
            is_open: true,
            has_been_mapped: false,
            last_absolute_origin: None,
            last_continuous_scroll: None,
            wm_delete_window_atom,
            xdnd,
            compose: if ime_manager.is_some() {
                None
            } else {
                xkb_for_compose.and_then(|xkb| {
                    xkb.compose_fns().and_then(|fns| {
                        crate::desktop::shell2::linux::common::compose::ComposeSequencer::new(
                            fns,
                            xkb.clone(),
                            resources.app_shared.settings().platform.compose_locale(),
                        )
                    })
                })
            },
            ime_manager,
            ime_ic_focused: true,
            render_mode,
            tooltip: None,
            screensaver_inhibit_cookie: None,
            dbus_connection: None,
            has_argb_visual,
            argb_colormap,
            xi,
            xi_opcode,
            pending_raw_motion: (0.0, 0.0),
            pending_raw_motion_device: 0,
            pinch_accumulated_rotation: 0.0,
            pinch_began: false,
            swipe_accumulated: (0.0, 0.0),
            pen_valuators,
            scroll_valuators,
            eraser_devices,
            pad_devices,
            pad_state: azul_layout::managers::gesture::TabletPadState::default(),
            tablet_device_infos,
            scroll_last_values: std::collections::HashMap::new(),
            modifier_masks,
            pressed_key_vks: std::collections::BTreeMap::new(),
            master_keyboards: std::collections::HashMap::new(),
            seat_pressed_key_vks: std::collections::HashMap::new(),
            pointer_source_cache: std::collections::BTreeMap::new(),
            pending_motion: None,
            ime_sync_key: ImeSyncKey::default(),
            common,
            new_frame_ready: new_frame_ready_shared,
            xrandr_event_base: None,
            timer_fds: std::collections::BTreeMap::new(),
            net_wm_state_atoms: None,
            last_present_at: None,
            pace_fd: -1,
            pending_window_creates: Vec::new(),
            gnome_menu: None, // New dlopen-based implementation
            resources: resources.clone(),
            dynamic_selector_context: {
                let mut ctx = azul_css::dynamic_selector::DynamicSelectorContext::from_system_style(
                    &resources.system_style,
                );
                ctx.viewport_width = options.window_state.size.dimensions.width;
                ctx.viewport_height = options.window_state.size.dimensions.height;
                ctx.orientation = if ctx.viewport_width > ctx.viewport_height {
                    azul_css::dynamic_selector::OrientationType::Landscape
                } else {
                    azul_css::dynamic_selector::OrientationType::Portrait
                };
                ctx
            },
            #[cfg(feature = "cpurender")]
            cpu_backend: crate::desktop::shell2::headless::CpuBackend::for_config(&resources.config),
            #[cfg(feature = "cpurender")]
            bgra_buffer: Vec::new(),
            shm_upload: None,
            shm_probed: false,
            os_present_requested: true, // first present must be full
            frame_ready_wake_fd,
            gpu_damage_rects: Vec::new(),
            net_supported_cache: None,
            needs_redraw: crate::desktop::shell2::common::event::LatchedRequest::raised(),
            preference_watcher: super::system_style::PreferenceWatcher::start(
                &resources.app_shared.settings().platform,
                resources.app_shared.settings().desktop_answer,
            ),
            size_to_content_pending: options.size_to_content,
            webviews: None,
            #[cfg(feature = "a11y")]
            accessibility_adapter: accessibility::LinuxAccessibilityAdapter::new(),
        };
        // Query paired master keyboards for multi-seat dispatch.
        window.master_keyboards = unsafe { query_master_keyboards(&window) };
        window.select_master_xkb_events();

        // Initialize accessibility adapter
        #[cfg(feature = "a11y")]
        {
            let window_name = format!("Azul Window ({})", window.window);
            window
                .accessibility_adapter
                .initialize(&window_name)
                .map_err(|e| {
                    WindowError::PlatformError(format!("Accessibility init failed: {}", e))
                })?;
            startup.mark("x11:a11y_initialized");
        }

        // Defer mapping for size_to_content windows (menus): they are mapped in
        // apply_size_to_content() once measured + resized, so they never appear
        // at the wrong (pre-measure) size. All other windows map now.
        if !options.size_to_content {
            unsafe { (window.xlib.XMapWindow)(display, window.window) };
            unsafe { (window.xlib.XFlush)(display) };
            startup.mark("x11:window_mapped");
        }

        // Try to subscribe to XRandR screen change notifications (optional)
        window.xrandr_event_base = try_subscribe_xrandr(display, root);

        // Position window on requested monitor (or center on primary)
        // Convert u32 to MonitorId
        let monitor_id_typed = azul_core::window::MonitorId {
            index: monitor_id as usize,
            hash: 0,
        };
        window.position_window_on_monitor(
            monitor_id_typed,
            position,
            size,
            options.parent_window_id,
        );

        // Initialize GNOME native menus V2 (dlopen-based)
        // Only attempt if use_native_menus is true and GNOME is available
        if options.window_state.flags.use_native_menus
            && super::gnome_menu::should_use_gnome_menus(resources.linux(), resources.platform())
        {
            let menu_trace =
                super::gnome_menu::MenuTrace::new(resources.linux().gnome_menu_debug);
            // Get shared DBus library (loaded once, shared across all windows)
            if let Some(dbus_lib) = super::gnome_menu::get_shared_dbus_lib_traced(menu_trace) {
                let app_name = &options.window_state.title;

                match super::gnome_menu::GnomeMenuManager::new(app_name, dbus_lib, menu_trace) {
                    Ok(menu_manager) => {
                        // Try to set window properties for GNOME Shell integration
                        match menu_manager
                            .set_window_properties(window.window as u64, display as *mut _)
                        {
                            Ok(_) => {
                                menu_trace.log(&format!(
                                    "GNOME menu V2 integration enabled for window: {}",
                                    app_name
                                ));
                                window.gnome_menu = Some(menu_manager);
                            }
                            Err(e) => {
                                menu_trace.log(&format!(
                                    "Failed to set GNOME V2 window properties: {} - falling back \
                                     to CSD menus",
                                    e
                                ));
                                // Continue without GNOME menus - will use CSD fallback
                            }
                        }
                    }
                    Err(e) => {
                        menu_trace.log(&format!(
                            "Failed to create GNOME menu V2 manager: {} - using CSD fallback",
                            e
                        ));
                        // Continue without GNOME menus - will use CSD fallback
                    }
                }
            } else {
                menu_trace.log("DBus library not available - using CSD fallback");
            }
        }

        // Invoke create_callback after GL context init and before initial layout.
        if let Some(mut callback) = create_callback.into_option() {
            use azul_core::window::RawWindowHandle;

            let raw_handle = RawWindowHandle::Xlib(azul_core::window::XlibHandle {
                window: window.window as u64,
                display: window.display as *mut _,
            });

            window.ensure_layout_window_initialized()?;

            // Get mutable references needed for invoke_single_callback
            let borrows = window.common.layout_borrows();
            let layout_window = borrows
                .layout_window
                .expect("LayoutWindow should exist at this point");
            // Get app_data for callback
            let mut app_data_ref = window.resources.app_data.borrow_mut();

            let (changes, _update) = layout_window.invoke_single_callback(
                &mut callback,
                &mut *app_data_ref,
                &raw_handle,
                borrows.gl_context_ptr,
                window.resources.system_style.clone(),
                &azul_layout::callbacks::ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );

            drop(app_data_ref);
            use crate::desktop::shell2::common::event::PlatformWindow;
            for change in &changes {
                let r = window.apply_user_change(change);
                if r != azul_core::events::ProcessEventResult::DoNothing {
                    window
                        .common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                }
            }
        }

        // Always initialize LayoutWindow so rendering works even without callbacks or debug mode.
        window.ensure_layout_window_initialized()?;

        // Register debug timer is now done from run() with explicit channel + component map

        // Apply initial background material if not Opaque
        {
            use azul_core::window::WindowBackgroundMaterial;
            let initial_material = window
                .common
                .current_window_state()
                .flags
                .background_material;
            if !matches!(initial_material, WindowBackgroundMaterial::Opaque) {
                log_trace!(
                    LogCategory::Window,
                    "[X11] Applying initial background material: {:?}",
                    initial_material
                );
                window.apply_background_material(initial_material);
            }
        }

        // Apply initial window state for fields not set during window creation
        window.apply_initial_window_state();

        startup.mark("x11:new_done");
        Ok(window)
    }

    /// Return a parent window's root-space top-left origin (`None` if missing, non-X11, or unpositioned).
    fn resolve_parent_origin(parent_window_id: u64) -> Option<(i32, i32)> {
        if parent_window_id == 0 {
            return None;
        }
        unsafe {
            let wptr = super::registry::get_window(parent_window_id)?;
            match &*wptr {
                super::LinuxWindow::X11(parent) => {
                    match parent.common.current_window_state().position {
                        azul_core::window::WindowPosition::Initialized(pos) => Some((pos.x, pos.y)),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
    }

    /// Takes the dialogs that hang on this window along when it moved to `origin` (root space): a
    /// window manager keeps a transient window above the one it is for, but leaves it where it is.
    fn move_attached_dialogs(&self, origin: (i32, i32)) {
        for id in super::registry::get_all_window_ids() {
            if id == self.window as u64 {
                continue;
            }
            let Some(window) = (unsafe { super::registry::get_window(id) }) else {
                continue;
            };
            // SAFETY: a window in the registry lives until it is taken out of it, on this thread.
            let super::LinuxWindow::X11(dialog) = (unsafe { &*window }) else {
                continue;
            };
            if dialog.parent_window_id != self.window as u64 {
                continue;
            }
            let place = crate::desktop::shell2::common::transient::attached_dialog_position(
                dialog.common.current_window_state(),
            );
            if let Some(azul_core::window::WindowPosition::RelativeToParentWindow(offset)) = place {
                unsafe {
                    (self.xlib.XMoveWindow)(
                        dialog.display,
                        dialog.window,
                        origin.0 + offset.x,
                        origin.1 + offset.y,
                    );
                    (self.xlib.XFlush)(dialog.display);
                }
            }
        }
    }

    /// Position window on requested monitor, or center on primary monitor
    fn position_window_on_monitor(
        &mut self,
        monitor_id: azul_core::window::MonitorId,
        position: azul_core::window::WindowPosition,
        size: azul_core::window::WindowSize,
        parent_window_id: u64,
    ) {
        use azul_core::window::WindowPosition;

        use crate::desktop::display::get_monitors;

        // Get all available monitors
        let monitors = get_monitors();
        if monitors.len() == 0 {
            return; // No monitors available, let window manager decide
        }

        // Determine target monitor
        let target_monitor = monitors
            .as_slice()
            .iter()
            .find(|m| m.monitor_id.index == monitor_id.index)
            .or_else(|| {
                monitors
                    .as_slice()
                    .iter()
                    .find(|m| m.monitor_id.hash == monitor_id.hash && monitor_id.hash != 0)
            })
            .unwrap_or(&monitors.as_slice()[0]); // Fallback to primary

        // Calculate window position
        let (x, y) = match position {
            // a place on the whole desktop, as the window's state reports it
            WindowPosition::Initialized(pos) => (pos.x, pos.y),
            WindowPosition::Uninitialized => {
                // Center on target monitor using physical sizes (monitor geometry is in physical pixels).
                let phys = size.get_physical_size();
                let window_width = phys.width as isize;
                let window_height = phys.height as isize;

                let center_x =
                    target_monitor.position.x + (target_monitor.size.width - window_width) / 2;
                let center_y =
                    target_monitor.position.y + (target_monitor.size.height - window_height) / 2;

                (center_x as i32, center_y as i32)
            }
            WindowPosition::RelativeToParentWindow(offset) => {
                // Position child popup at parent origin + offset, falling back to monitor-relative if parent is unknown.
                match Self::resolve_parent_origin(parent_window_id) {
                    Some((px, py)) => (px + offset.x, py + offset.y),
                    None => (
                        (target_monitor.position.x + offset.x as isize) as i32,
                        (target_monitor.position.y + offset.y as isize) as i32,
                    ),
                }
            }
        };

        // Move window to calculated position
        unsafe {
            (self.xlib.XMoveWindow)(self.display, self.window, x, y);
            (self.xlib.XFlush)(self.display);
        }

        // For a relative (child) window, record the resolved absolute position so
        // it can itself act as a parent for nested popups and so later position
        // queries are consistent. A subsequent ConfigureNotify refines it.
        if matches!(position, WindowPosition::RelativeToParentWindow(_)) {
            self.common
                .update_window_state(event::WindowStateSource::Os, |ws| {
                    ws.position = WindowPosition::Initialized(
                        azul_core::geom::PhysicalPositionI32::new(x, y),
                    );
                });
        }
    }

    /// Export the root DOM menu bar to GNOME Shell via DBus (no-op if inactive or absent).
    fn update_gnome_menu(&self) {
        let manager = match self.gnome_menu.as_ref() {
            Some(m) => m,
            None => return,
        };

        let menu_opt: Option<azul_core::menu::Menu> =
            self.common.layout_window.as_ref().and_then(|lw| {
                lw.layout_results
                    .get(&azul_core::dom::DomId::ROOT_ID)
                    .and_then(|lr| {
                        lr.styled_dom
                            .node_data
                            .as_container()
                            .get(azul_core::dom::NodeId::ZERO)
                            .and_then(|n| n.get_menu_bar())
                            .map(|boxed_menu| boxed_menu.clone())
                    })
            });

        if let Some(menu) = menu_opt {
            if let Err(e) = manager.sync_menu(&menu) {
                super::gnome_menu::MenuTrace::new(self.resources.linux().gnome_menu_debug)
                    .log(&format!("Failed to sync GNOME menu: {}", e));
            }
        }
    }

    /// Drain and invoke queued GNOME DBus menu callbacks with `CallbackInfo` context.
    fn process_pending_menu_callbacks(&mut self) {
        use super::gnome_menu::drain_pending_menu_callbacks;

        let pending_callbacks = drain_pending_menu_callbacks();
        if pending_callbacks.is_empty() {
            return;
        }

        for pending in pending_callbacks {
            log_debug!(
                LogCategory::Callbacks,
                "[X11Window] Processing menu callback for action: {}",
                pending.action_name
            );

            // Convert CoreMenuCallback to layout MenuCallback
            use azul_layout::callbacks::{Callback, MenuCallback};

            let layout_callback = Callback::from_core(pending.menu_callback.callback);
            let mut menu_callback = MenuCallback {
                callback: layout_callback,
                refany: pending.menu_callback.refany,
            };

            // Get layout window
            let borrows = self.common.layout_borrows();
            let layout_window = match borrows.layout_window {
                Some(lw) => lw,
                None => {
                    log_warn!(
                        LogCategory::Callbacks,
                        "[X11Window] No layout window available for menu callback"
                    );
                    continue;
                }
            };

            use azul_core::window::RawWindowHandle;

            let raw_handle = RawWindowHandle::Xlib(azul_core::window::XlibHandle {
                display: self.display as *mut _,
                window: self.window as u64,
            });

            let (changes, update) = layout_window.invoke_single_callback(
                &mut menu_callback.callback,
                &mut menu_callback.refany,
                &raw_handle,
                borrows.gl_context_ptr,
                borrows.system_style.clone(),
                &azul_layout::callbacks::ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );

            use crate::desktop::shell2::common::event::PlatformWindow;
            let mut event_result = azul_core::events::ProcessEventResult::DoNothing;
            for change in &changes {
                event_result = event_result.max(self.apply_user_change(change));
            }
            use azul_core::callbacks::Update;
            match update {
                Update::RefreshDom => {
                    event_result = event_result.max(
                        azul_core::events::ProcessEventResult::ShouldRegenerateDomCurrentWindow,
                    );
                }
                Update::RefreshDomAllWindows => {
                    event_result = event_result
                        .max(azul_core::events::ProcessEventResult::ShouldRegenerateDomAllWindows);
                }
                Update::DoNothing => {}
            }

            // Handle the event result
            use azul_core::events::ProcessEventResult;
            match event_result {
                ProcessEventResult::ShouldRegenerateDomAllWindows => {
                    // Refresh every registered window (skipping self here to avoid aliasing &mut self).
                    for wid in super::registry::get_all_window_ids() {
                        if wid == self.window as u64 {
                            continue;
                        }
                        if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                            if let super::LinuxWindow::X11(w) = unsafe { &mut *wptr } {
                                w.common.request_regeneration(
                                    azul_core::callbacks::RelayoutReason::RefreshDom,
                                );
                                w.request_redraw();
                            }
                        }
                    }
                    self.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    self.request_redraw();
                }
                ProcessEventResult::ShouldIncrementalRelayout => {
                    // Re-run layout on the existing StyledDom (restyle / runtime
                    // edit) instead of a full regenerate_layout(). Mirrors the
                    // macOS backend's ShouldIncrementalRelayout arm.
                    let mut debug_messages = None;
                    if let Err(e) = self.incremental_relayout_dispatching(
                        crate::desktop::shell2::common::event::IncrementalRelayout::Restyle,
                        &mut debug_messages,
                    ) {
                        log_warn!(LogCategory::Layout, "Incremental relayout failed: {}", e);
                    }
                    // Mark relayout-only + redraw so render_and_present sends the transaction without re-invoking layout().
                    self.common.request_relayout_only();
                    self.request_redraw();
                }
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
                | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
                    self.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    self.request_redraw();
                }
                // ShouldUpdateDisplayListCurrentWindow: pending VirtualView updates are
                // queued in layout_window.pending_virtual_view_updates and will be processed
                // in the render path — no full layout regeneration needed.
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                | ProcessEventResult::ShouldReRenderCurrentWindow => {
                    self.request_redraw();
                }
                ProcessEventResult::DoNothing => {
                    // No action needed
                }
            }
        }
    }

    /// Block in `poll(2)` until an X11 event, timerfd, or wake fd is ready.
    pub fn wait_for_events(&mut self) -> Result<(), WindowError> {
        use std::mem;

        use super::super::common::event::PlatformWindow;

        // Drain accessibility actions on every wake-up so idle windows do not stall pending actions.
        #[cfg(feature = "a11y")]
        self.process_accessibility_actions();

        let connection_fd = unsafe { (self.xlib.XConnectionNumber)(self.display) };

        unsafe {
            // Flush pending requests first
            (self.xlib.XFlush)(self.display);

            // Drain all client-buffered Xlib events via XPending and route to child windows.
            if (self.xlib.XPending)(self.display) > 0 {
                while (self.xlib.XPending)(self.display) > 0 {
                    let mut event: XEvent = mem::zeroed();
                    (self.xlib.XNextEvent)(self.display, &mut event);
                    self.dispatch_shared_display_event(&mut event);
                }
                // Batch boundary: deliver the newest motion of this drain.
                self.flush_pending_motion_all();
                return Ok(());
            }

            // Return without blocking if a redraw, relayout, or VirtualView update is already pending.
            let vview_pending = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| !lw.pending_virtual_view_updates.is_empty())
                .unwrap_or(false);
            // Defer to the frame-pace timerfd if within one refresh interval of the last present.
            if (self.needs_redraw.pending()
                || self.common.regeneration_pending()
                || self.common.resize_relayout_pending()
                || vview_pending)
                && self.pace_allows_render()
            {
                return Ok(());
            }

            // Return immediately if app-level events (D-Bus, hotkeys, notifications, waker) are pending.
            if crate::desktop::loop_waker::must_not_park() {
                return Ok(());
            }

            // Build pollfd array: X11 connection + all timer fds
            let mut pollfds: Vec<libc::pollfd> = Vec::with_capacity(1 + self.timer_fds.len());

            // Add X11 connection fd
            pollfds.push(libc::pollfd {
                fd: connection_fd,
                events: libc::POLLIN,
                revents: 0,
            });

            // Add all timerfd's
            let timer_ids: Vec<usize> = self.timer_fds.keys().copied().collect();
            for &timer_id in &timer_ids {
                if let Some(&fd) = self.timer_fds.get(&timer_id) {
                    pollfds.push(libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    });
                }
            }

            // WebRender frame-ready wake (backend thread → eventfd)
            let frame_ready_idx = pollfds.len();
            if self.frame_ready_wake_fd >= 0 {
                pollfds.push(libc::pollfd {
                    fd: self.frame_ready_wake_fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            // Frame-pace wake (see `pace_allows_render`): fires one refresh
            // period after the last present when a render was deferred.
            let pace_idx = pollfds.len();
            if self.pace_fd >= 0 {
                pollfds.push(libc::pollfd {
                    fd: self.pace_fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            // Poll the desktop theme-change eventfd so idle windows react to light/dark switches.
            let theme_wake_idx = pollfds.len();
            let theme_wake_fd = super::system_style::theme_wake_fd(
                &self.resources.app_shared.settings().platform,
            );
            if theme_wake_fd >= 0 {
                pollfds.push(libc::pollfd {
                    fd: theme_wake_fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            // Poll app-level fds (tray/notification D-Bus, global hotkeys, loop waker).
            for fd in crate::desktop::loop_waker::wait_fds() {
                pollfds.push(libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            // Poll at 16 ms while background threads are running because their completion has no fd.
            let has_threads = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| !lw.threads.is_empty())
                .unwrap_or(false);
            let timeout_ms: i32 = if has_threads { 16 } else { -1 };
            // Clamp poll timeout to the remaining trackpad gesture idle deadline (XI2 has no axis_stop).
            let timeout_ms = poll_timeout_with_trackpad_deadline(
                timeout_ms,
                self.earliest_trackpad_deadline(),
                std::time::Instant::now(),
            );

            let result = libc::poll(
                pollfds.as_mut_ptr(),
                pollfds.len() as libc::nfds_t,
                timeout_ms,
            );

            let mut any_timer_fired = false;
            let mut theme_woke = false;
            if result > 0 {
                // Check X11 connection
                if pollfds[0].revents & libc::POLLIN != 0 {
                    // Drain fully — a single poll() wake can carry many queued
                    // events; processing one would leave the rest stuck. Route
                    // by target window — children share this display.
                    while (self.xlib.XPending)(self.display) > 0 {
                        let mut event: XEvent = mem::zeroed();
                        (self.xlib.XNextEvent)(self.display, &mut event);
                        self.dispatch_shared_display_event(&mut event);
                    }
                    // Batch boundary: deliver the newest motion of this drain.
                    self.flush_pending_motion_all();
                }

                // Check timerfd's - if any fired, invoke timer callbacks
                for (i, &timer_id) in timer_ids.iter().enumerate() {
                    let pollfd_idx = i + 1; // +1 because X11 fd is at index 0
                    if pollfd_idx < pollfds.len() && pollfds[pollfd_idx].revents & libc::POLLIN != 0
                    {
                        // Read from timerfd to acknowledge the timer
                        if let Some(&fd) = self.timer_fds.get(&timer_id) {
                            super::timer::drain_fd(fd);
                            any_timer_fired = true;
                        }
                    }
                }

                // Present immediately when WebRender's async scene build wakes the eventfd.
                if self.frame_ready_wake_fd >= 0
                    && frame_ready_idx < pollfds.len()
                    && pollfds[frame_ready_idx].revents & libc::POLLIN != 0
                {
                    super::timer::drain_fd(self.frame_ready_wake_fd);
                    let ready = {
                        let (lock, _) = &*self.new_frame_ready;
                        let mut g = lock.lock().unwrap();
                        std::mem::take(&mut *g)
                    };
                    if ready {
                        self.needs_redraw.raise();
                        if let Err(e) = self.render_and_present() {
                            log_warn!(
                                LogCategory::Rendering,
                                "[X11] frame-ready present failed: {:?}",
                                e
                            );
                        }
                    }
                }

                // Acknowledge theme wake and let check_timers_and_threads adopt the new scheme.
                if theme_wake_fd >= 0
                    && theme_wake_idx < pollfds.len()
                    && pollfds[theme_wake_idx].revents & libc::POLLIN != 0
                {
                    super::system_style::drain_theme_wake();
                    theme_woke = true;
                }

                // Pace-timer wake: drain the expiration count and fall
                // through - returning lets the main loop's render gate run,
                // and the owed work is still flagged.
                if self.pace_fd >= 0
                    && pace_idx < pollfds.len()
                    && pollfds[pace_idx].revents & libc::POLLIN != 0
                {
                    super::timer::drain_fd(self.pace_fd);
                }
            }
            // result == 0: timeout (the 16ms thread tick, or spurious)
            // result < 0: error or EINTR - ignore and continue

            // End any timed-out trackpad gestures, then run timers/threads via check_timers_and_threads.
            self.flush_trackpad_gesture_end_all();

            if any_timer_fired || has_threads || theme_woke {
                self.check_timers_and_threads();
            }
        }

        Ok(())
    }

    /// Oldest pending trackpad scroll timestamp across all windows on this display.
    fn earliest_trackpad_deadline(&self) -> Option<std::time::Instant> {
        let mut earliest = self.last_continuous_scroll;
        for wid in super::registry::get_all_window_ids() {
            if wid == self.window as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::X11(w) = unsafe { &*wptr } {
                    if let Some(t) = w.last_continuous_scroll {
                        earliest = Some(earliest.map_or(t, |e| e.min(t)));
                    }
                }
            }
        }
        earliest
    }

    /// Emit the synthetic `TrackpadEnd` on every window whose gesture has gone
    /// quiet. Children share this display, so the owner's loop drives them all
    /// (same fan-out as `flush_pending_motion_all`).
    fn flush_trackpad_gesture_end_all(&mut self) {
        let now = std::time::Instant::now();
        self.flush_trackpad_gesture_end(now);
        for wid in super::registry::get_all_window_ids() {
            if wid == self.window as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::X11(w) = unsafe { &mut *wptr } {
                    w.flush_trackpad_gesture_end(now);
                }
            }
        }
    }

    /// Emit a `TrackpadEnd` scroll input once a trackpad gesture goes quiet so overscroll spring-back runs.
    fn flush_trackpad_gesture_end(&mut self, now: std::time::Instant) {
        if !trackpad_gesture_ended(self.last_continuous_scroll, now) {
            return;
        }
        self.last_continuous_scroll = None;

        use azul_core::task::Instant;
        use azul_layout::managers::{hover::InputPointId, scroll_state::ScrollInputSource};
        if let Some(ref mut layout_window) = self.common.layout_window {
            let stamp = Instant::from(std::time::Instant::now());
            layout_window.scroll_manager.record_scroll_from_hit_test(
                0.0,
                0.0,
                ScrollInputSource::TrackpadEnd,
                azul_layout::managers::scroll_state::ScrollInputDevice::Touchpad,
                &layout_window.hover_manager,
                &InputPointId::Mouse,
                stamp,
            );
        }
        // The physics timer is still running from the TrackpadContinuous
        // inputs that produced the overshoot; the spring-back rides it out.
        // Ask for the frames it will produce.
        self.needs_redraw.raise();
    }

    fn handle_event(&mut self, event: &mut XEvent) {
        // MIT-SHM: the server finished reading the segment for this window's
        // last XShmPutImage (`shm.rs`, the segment-reuse law).
        if let Some(shm) = self.shm_upload.as_mut() {
            if unsafe { event.type_ } == shm.completion_event_type() {
                shm.on_completion();
                return;
            }
        }
        let filtered = self.ime_manager.as_ref().map(|ime| (ime.filter_event(event), ime.drain_preedit()));
        if let Some((consumed, step)) = filtered {
            if let Some((preedit, caret)) = step {
                // (XFilterEvent consumes the keys of a composition: no other pass follows this one.)
                let result = self.process_input_method_step("x11.handle_event.preedit", |lw| {
                    // No text is no composition any more.
                    lw.ime_set_preedit(preedit.unwrap_or_default(), caret, caret);
                    if let Some(dom_id) = lw.text_edit_manager.get_editing_dom_id() {
                        lw.regenerate_display_list_for_dom(dom_id);
                    }
                });
                self.apply_event_result(result);
                self.common.display_list_dirty = true;
                self.request_redraw();
            }
            if consumed {
                return;
            }
        }

        // Raw-event trace (see the main event loop).
        crate::plog_trace!(
            "[x11 ev] raw {} (#{})",
            x11_event_name(unsafe { event.type_ }),
            unsafe { event.type_ }
        );

        // Flush buffered motion before non-motion events (GenericEvent handles its own flush internally).
        match unsafe { event.type_ } {
            defines::MotionNotify | defines::GenericEvent => {}
            _ => self.flush_pending_motion(),
        }

        // Process event with V2 handlers
        let result = match unsafe { event.type_ } {
            defines::Expose => {
                // Real Expose (send_event == 0) renders immediately; synthetic self-Expose defers to the paced gate.
                let (count, synthetic) = {
                    let ex = unsafe { &event.expose };
                    (ex.count, ex.send_event != 0)
                };
                self.needs_redraw.raise();
                // Only real server Exposes require a full-frame upload; synthetic wake-ups allow partial presents.
                if !synthetic {
                    self.os_present_requested = true;
                }
                // Coalesce multi-rect Expose bursts and render once when count == 0.
                if count == 0 && !synthetic {
                    if let Err(e) = self.render_and_present() {
                        log_warn!(
                            LogCategory::Rendering,
                            "[X11] handle_event Expose render failed: {:?}",
                            e
                        );
                    }
                }
                ProcessEventResult::DoNothing
            }
            defines::ClientMessage => {
                let cm = unsafe { event.client_message };
                let msg_atom = unsafe { cm.data.l[0] } as Atom;
                let mtype = cm.message_type;
                log_debug!(
                    LogCategory::Window,
                    "[X11] handle_event: ClientMessage msg_atom={}, message_type={}, \
                     wm_delete_atom={}",
                    msg_atom,
                    mtype,
                    self.wm_delete_window_atom
                );
                if msg_atom == self.wm_delete_window_atom {
                    log_info!(
                        LogCategory::Window,
                        "[X11] handle_event: WM_DELETE_WINDOW - close requested"
                    );
                    // Run the WindowClose protocol so callbacks can cancel the close before destroying the window.
                    let outcome = self.run_close_protocol("x11.wm_delete_window");
                    if outcome.confirmed {
                        // Keep is_open = true until the run loop closes and destroys the X window.
                        log_debug!(
                            LogCategory::Window,
                            "[X11] WM_DELETE_WINDOW confirmed: the loop closes the window"
                        );
                    } else {
                        log_debug!(
                            LogCategory::Window,
                            "[X11] WM_DELETE_WINDOW cancelled by callback"
                        );
                    }
                    // Returned so a close callback that restyles (an "unsaved
                    // changes" prompt) still gets its relayout/repaint. If the
                    // close proceeds, the extra work is harmless.
                    outcome.result
                } else if mtype == self.xdnd.enter
                    || mtype == self.xdnd.position
                    || mtype == self.xdnd.leave
                    || mtype == self.xdnd.drop
                {
                    // XDND ClientMessages dispatch on message_type (`data.l[0]` is the source window XID).
                    self.handle_xdnd_client_message(&cm)
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            defines::SelectionNotify => {
                self.handle_xdnd_selection_notify(unsafe { &event.selection })
            }
            defines::PropertyNotify => {
                // Sync WM-initiated _NET_WM_STATE changes (maximize, iconify, fullscreen) into flags.frame.
                self.handle_property_notify(unsafe { &event.property })
            }
            defines::ButtonPress | defines::ButtonRelease => {
                self.handle_mouse_button(unsafe { &event.button })
            }
            defines::MotionNotify => {
                // Coalesce core MotionNotify events (fallback path when XI2 is unavailable).
                self.pending_motion = Some(unsafe { event.motion });
                ProcessEventResult::DoNothing
            }
            defines::GenericEvent => {
                // Fallback if called directly; dispatch_shared_display_event normally handles XI2 events.
                handle_xi_event(self, event);
                ProcessEventResult::DoNothing
            }
            defines::KeyPress | defines::KeyRelease => {
                self.handle_keyboard(unsafe { &mut event.key })
            }
            defines::EnterNotify | defines::LeaveNotify => {
                self.handle_mouse_crossing(unsafe { &event.crossing })
            }
            defines::FocusIn => {
                // Snapshot baseline before mutating window_focused so WindowFocusReceived diffs properly.
                if is_grab_focus_change(unsafe { &event.focus }) {
                    ProcessEventResult::DoNothing
                } else {
                    self.snapshot_window_state_baseline("x11.handle_event.focus_in");
                    self.common
                        .update_unsynced_state(|ws| ws.window_focused = true);
                    self.common.note_focus_gained();
                    self.dynamic_selector_context.window_focused = true;
                    // A dialog that is asked for from now on belongs to this window. A menu closes with the click that asks.
                    if !matches!(
                        self.common.current_window_state().flags.window_type,
                        azul_core::window::WindowType::Menu | azul_core::window::WindowType::Tooltip
                    ) {
                        super::registry::note_front_window(self.window as u64, format!("x11:{:x}", self.window));
                    }
                    // A changed wallpaper is read again for the metals.
                    if self
                        .common
                        .layout_window
                        .as_ref()
                        .is_some_and(crate::desktop::wallpaper::refresh)
                    {
                        self.request_redraw();
                    }
                    // Resync keyboard state immediately on FocusIn in case KeymapNotify is filtered.
                    self.resync_keyboard_state_from_server();
                    self.sync_ime_position_to_os();
                    self.sync_ime_focus_state();
                    // Notify the AT-SPI adapter of window focus changes.
                    #[cfg(feature = "a11y")]
                    self.accessibility_adapter.set_focus(true);
                    self.process_window_events(0)
                }
            }
            defines::FocusOut => {
                if is_grab_focus_change(unsafe { &event.focus }) {
                    ProcessEventResult::DoNothing
                } else {
                    self.snapshot_window_state_baseline("x11.handle_event.focus_out");
                    if self.common.app.settings().shell.hit_debug {
                        let f = unsafe { &event.focus };
                        eprintln!(
                            "[hit-debug] FocusOut clears buttons (mode={} detail={})",
                            f.mode, f.detail
                        );
                    }
                    self.common.update_unsynced_state(|ws| {
                        ws.window_focused = false;
                        // Clear mouse button flags on focus loss so state diffs emit MouseUp for releases sent elsewhere.
                        ws.mouse_state.left_down = false;
                        ws.mouse_state.right_down = false;
                        ws.mouse_state.middle_down = false;
                        // Clear held keys on focus loss because key-up events go to the newly focused window.
                        ws.keyboard_state.current_virtual_keycode =
                            azul_core::window::OptionVirtualKeyCode::None;
                        ws.keyboard_state.pressed_virtual_keycodes =
                            azul_core::window::VirtualKeyCodeVec::from_vec(Vec::new());
                        ws.keyboard_state.pressed_scancodes =
                            azul_core::window::ScanCodeVec::from_vec(Vec::new());
                    });

                    // Release pointer grab on real focus loss (`is_grab_focus_change` excludes our own NotifyGrab).
                    self.release_pointer_lock_on_focus_loss();

                    self.dynamic_selector_context.window_focused = false;
                    // Dismiss override-redirect menus when the owning window loses focus (grab noise already excluded).
                    self.dismiss_menu_chain(self.window as u64);
                    // Reset tablet pad/pen state on focus loss (releases go to the new focus owner).
                    self.pad_state = azul_layout::managers::gesture::TabletPadState::default();
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.gesture_drag_manager.update_pad_state(self.pad_state);
                        lw.gesture_drag_manager.clear_pen_state();
                    }
                    // Releases that happen while another window has focus are
                    // never delivered here, so anything still held would stay
                    // held forever (the classic stuck Alt after Alt-Tab).
                    self.clear_keyboard_state();
                    // Same for a half-typed compose sequence: leaving it armed
                    // makes the first keystroke after refocus complete a
                    // sequence the user started in another window.
                    if let Some(compose) = self.compose.as_mut() {
                        compose.reset();
                    }
                    #[cfg(feature = "a11y")]
                    self.accessibility_adapter.set_focus(false);
                    self.sync_ime_focus_state();
                    self.process_window_events(0)
                }
            }
            defines::KeymapNotify => {
                // Apply server keyboard state from KeymapNotify (only run a pass if state actually changed).
                let key_vector = unsafe { event.keymap.key_vector };
                let baseline = self.common.current_window_state().clone();
                self.resync_keyboard_state_from_vector(&key_vector);
                if self.common.current_window_state().keyboard_state == baseline.keyboard_state {
                    ProcessEventResult::DoNothing
                } else {
                    self.set_previous_window_state(baseline);
                    self.process_window_events(0)
                }
            }
            // Drop stale per-seat XKB keymaps on XkbMapNotify / XkbNewKeyboardNotify.
            t if self.xkb_event_base >= 0 && t == self.xkb_event_base => {
                let xe = unsafe { &*(event as *const XEvent as *const defines::XkbAnyEvent) };
                if xe.xkb_type == defines::XkbMapNotify
                    || xe.xkb_type == defines::XkbNewKeyboardNotify
                {
                    self.drop_seat_keymap(xe.device as c_int);
                }
                ProcessEventResult::DoNothing
            }
            defines::MappingNotify => {
                // Refresh client-side Xlib keymap table on MappingNotify.
                let mut mapping = unsafe { event.mapping };
                if let Some(refresh) = self.xlib.XRefreshKeyboardMapping {
                    unsafe {
                        (refresh)(&mut mapping);
                    }
                }
                if mapping.request == defines::MappingModifier
                    || mapping.request == defines::MappingKeyboard
                {
                    self.modifier_masks = query_modifier_masks(&self.xlib, self.display);
                    // Refresh core keyboard's per-seat keymap when XKB events are unavailable.
                    self.drop_seat_keymap(defines::XI_VIRTUAL_CORE_KEYBOARD);
                }
                ProcessEventResult::DoNothing
            }
            defines::MapNotify => {
                // Mark frame dirty on map; only the initial map triggers a full DOM regeneration.
                self.needs_redraw.raise();
                self.os_present_requested = true;
                match record_map(&mut self.has_been_mapped) {
                    MapWork::FirstMap => {
                        self.common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        ProcessEventResult::ShouldRegenerateDomCurrentWindow
                    }
                    // Subsequent maps (unminimize, workspace switch) only need a repaint.
                    MapWork::Remap => ProcessEventResult::ShouldReRenderCurrentWindow,
                }
            }
            defines::ConfigureNotify => {
                let ev = unsafe { &event.configure };
                // ConfigureNotify reports physical pixels; convert to logical size using the HiDPI scale.
                let (new_width, new_height) = (ev.width as u32, ev.height as u32);
                let scale = self.hidpi();
                let new_logical =
                    LogicalSize::new(new_width as f32 / scale, new_height as f32 / scale);

                // Track ConfigureNotify count for drag-resize performance diagnostics.
                crate::log_debug!(
                    LogCategory::Window,
                    "[X11 ConfigureNotify] #{} phys {}x{} logical {:.0}x{:.0} scale={} \
                     synthetic={}",
                    CONFIGURES_SEEN.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1,
                    new_width,
                    new_height,
                    new_logical.width,
                    new_logical.height,
                    scale,
                    ev.send_event != 0
                );

                // ICCCM: synthetic ConfigureNotify carries root-absolute coords; real ones are parent-relative.
                // Translate to root coords via XTranslateCoordinates only on the last queued configure in a burst.
                let queued = self
                    .xlib
                    .XEventsQueued
                    .map_or(0, |q| unsafe { (q)(self.display, defines::QueuedAlready) });
                let (abs_x, abs_y) = match absolute_origin_plan(
                    ev.send_event != 0,
                    queued,
                    self.last_absolute_origin,
                    self.xlib.XTranslateCoordinates.is_some(),
                ) {
                    AbsoluteOriginPlan::UseEvent => (ev.x, ev.y),
                    AbsoluteOriginPlan::Reuse(x, y) => (x, y),
                    AbsoluteOriginPlan::Translate => match self.xlib.XTranslateCoordinates {
                        Some(translate) => unsafe {
                            let screen = (self.xlib.XDefaultScreen)(self.display);
                            let root = (self.xlib.XRootWindow)(self.display, screen);
                            let (mut rx, mut ry) = (0i32, 0i32);
                            let mut child: Window = 0;
                            (translate)(
                                self.display,
                                self.window,
                                root,
                                0,
                                0,
                                &mut rx,
                                &mut ry,
                                &mut child,
                            );
                            (rx, ry)
                        },
                        None => (ev.x, ev.y),
                    },
                };
                self.last_absolute_origin = Some((abs_x, abs_y));

                let old_context = self.dynamic_selector_context.clone();
                let size_changed = self.common.current_window_state().size.get_physical_size()
                    != PhysicalSize::new(new_width, new_height);
                let position_changed = match self.common.current_window_state().position {
                    azul_core::window::WindowPosition::Initialized(pos) => {
                        pos.x != abs_x || pos.y != abs_y
                    }
                    _ => true,
                };

                // Snapshot window-state baseline before OS geometry updates so WindowResize/Moved emit.
                let needs_pass = size_changed || position_changed;
                if needs_pass {
                    self.snapshot_window_state_baseline("x11.handle_event.configure_notify");
                }

                if size_changed {
                    let old_logical = azul_core::geom::LogicalSize::new(
                        old_context.viewport_width,
                        old_context.viewport_height,
                    );
                    self.common
                        .update_window_state(event::WindowStateSource::Os, |ws| {
                            ws.size.dimensions = new_logical;
                        });
                    self.dynamic_selector_context.viewport_width = new_logical.width;
                    self.dynamic_selector_context.viewport_height = new_logical.height;
                    self.dynamic_selector_context.orientation = if new_width > new_height {
                        azul_css::dynamic_selector::OrientationType::Landscape
                    } else {
                        azul_css::dynamic_selector::OrientationType::Portrait
                    };
                    // Re-invoke layout() only on size-query/breakpoint changes; otherwise coalesce to one relayout per frame.
                    let full = self
                        .common
                        .request_regeneration_for_resize(old_logical, new_logical);
                    if full {
                        log_debug!(
                            LogCategory::Layout,
                            "[X11 Resize] boundary crossed ({}x{} -> {}x{}) — full regeneration",
                            old_context.viewport_width,
                            old_context.viewport_height,
                            self.dynamic_selector_context.viewport_width,
                            self.dynamic_selector_context.viewport_height
                        );
                        self.regenerate_now(azul_core::callbacks::RelayoutReason::Resize)
                            .ok();
                    }

                    // XWayland / some compositors don't send an Expose after
                    // ConfigureNotify, so request a repaint explicitly (self-Expose,
                    // coalesced) — otherwise resize relayouts but never presents.
                    crate::plog_info!(
                        "[X11] ConfigureNotify resize -> {}x{} (hidpi_factor={}): relayout + \
                         request_redraw",
                        new_width,
                        new_height,
                        self.common
                            .current_window_state()
                            .size
                            .get_hidpi_factor()
                            .inner
                            .get()
                    );
                    self.request_redraw();
                }

                crate::plog_trace!(
                    "[x11 ev] ConfigureNotify x={} y={} (abs {}/{}) w={} h={} send_event={}",
                    ev.x,
                    ev.y,
                    abs_x,
                    abs_y,
                    new_width,
                    new_height,
                    ev.send_event
                );

                // Apply OS geometry to current and os_synced_state (leaving previous_window_state for event diffing).
                let new_pos = azul_core::window::WindowPosition::Initialized(
                    azul_core::geom::PhysicalPositionI32::new(abs_x, abs_y),
                );
                let new_dims = new_logical;
                self.common.update_window_state(
                    crate::desktop::shell2::common::event::WindowStateSource::Os,
                    |ws| {
                        ws.position = new_pos;
                        if size_changed {
                            ws.size.dimensions = new_dims;
                        }
                    },
                );

                // Keep AT-SPI root bounds synced with root-absolute (abs_x, abs_y).
                #[cfg(feature = "a11y")]
                if size_changed || position_changed {
                    self.accessibility_adapter.set_root_window_bounds(
                        f64::from(abs_x),
                        f64::from(abs_y),
                        f64::from(new_width),
                        f64::from(new_height),
                    );
                }

                if position_changed && !size_changed {
                    // Root-window pixels: the screen unit the monitors are listed in.
                    let window_center = azul_layout::placement::ScreenPoint::new(
                        abs_x as f32 + new_width as f32 / 2.0,
                        abs_y as f32 + new_height as f32 / 2.0,
                    );
                    // Per-monitor DPI only applies when no global Xft.dpi is set
                    // (Xft.dpi is display-wide — moving monitors must not change it).
                    let has_xft_dpi = xft_dpi(&self.xlib, self.display).is_some();
                    if let Some(display) =
                        crate::desktop::display::get_display_at_point(window_center)
                    {
                        // Match monitor index by origin so get_current_monitor() and WindowMonitorChanged stay accurate.
                        #[allow(clippy::cast_possible_truncation)]
                        let found_index = self.common.layout_window.as_ref().and_then(|lw| {
                            let guard = lw.monitors.lock().ok()?;
                            guard
                                .as_ref()
                                .iter()
                                .find(|m| {
                                    m.position.x == display.bounds.origin.x as isize
                                        && m.position.y == display.bounds.origin.y as isize
                                })
                                .map(|m| m.monitor_id.index as u32)
                        });
                        if let Some(index) = found_index {
                            if self.common.current_window_state().monitor_id
                                != OptionU32::Some(index)
                            {
                                self.common.update_window_state(
                                    crate::desktop::shell2::common::event::WindowStateSource::Os,
                                    |ws| ws.monitor_id = OptionU32::Some(index),
                                );
                            }
                        }
                        // Apply the same 0.25-step quantization and 1.0 floor as detect_initial_dpi.
                        let new_dpi =
                            ((((display.scale_factor * 4.0).round() / 4.0).max(1.0)) * 96.0) as u32;
                        let old_dpi = self.common.current_window_state().size.dpi;
                        if !has_xft_dpi
                            && new_dpi > 0
                            && (new_dpi as i32 - old_dpi as i32).abs() > 1
                        {
                            log_debug!(
                                LogCategory::Window,
                                "[X11 DPI Change] {} -> {} (moved to different monitor)",
                                old_dpi,
                                new_dpi
                            );
                            // Keep physical size fixed and recompute logical dimensions under the new DPI.
                            let phys = self.common.current_window_state().size.get_physical_size();
                            let new_scale = new_dpi as f32 / 96.0;
                            let new_logical = LogicalSize::new(
                                phys.width as f32 / new_scale,
                                phys.height as f32 / new_scale,
                            );
                            self.common
                                .update_window_state(event::WindowStateSource::Os, |ws| {
                                    ws.size.dpi = new_dpi;
                                    ws.size.dimensions = new_logical;
                                });
                            self.dynamic_selector_context.viewport_width = new_logical.width;
                            self.dynamic_selector_context.viewport_height = new_logical.height;
                            self.regenerate_now(azul_core::callbacks::RelayoutReason::Resize)
                                .ok();
                            // Force full re-present so content re-renders at the new scale.
                            self.os_present_requested = true;
                            // Force full CPU repaint because display-list diffs compare logical coords.
                            #[cfg(feature = "cpurender")]
                            {
                                self.cpu_backend.force_full_repaint = true;
                            }
                            self.request_redraw();
                        }
                    }
                }

                if position_changed {
                    self.move_attached_dialogs((abs_x, abs_y));
                }

                // Dispatch Resized / Moved / DpiChanged callbacks.
                if needs_pass {
                    self.process_window_events(0)
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            other => {
                // Check for XRandR screen change event (dynamic event type)
                if let Some(event_base) = self.xrandr_event_base {
                    if other == event_base {
                        log_debug!(
                            LogCategory::Platform,
                            "[X11] XRandR screen change detected (handle_event), refreshing \
                             monitor cache"
                        );
                        // Refresh monitor cache and emit MonitorConnected / MonitorDisconnected from count diffs.
                        if let Some(ref mut lw) = self.common.layout_window {
                            let before = lw.monitors.lock().map(|g| g.len()).unwrap_or(0);
                            let refreshed = crate::desktop::display::refresh_monitors();
                            let after = refreshed.len();
                            if let Ok(mut guard) = lw.monitors.lock() {
                                *guard = refreshed;
                            }
                            lw.device_event_manager
                                .note_monitor_count_change(before, after);
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }
        };

        self.apply_event_result(result);

        // Focus, the editing session or the caret may have moved in that pass;
        // the XIC focus and the over-the-spot candidate position follow from
        // exactly those. Gated internally on an actual change.
        self.sync_ime_state();
    }

    /// Flush the latest coalesced `MotionNotify` at drain boundaries or before non-motion events.
    fn flush_pending_motion(&mut self) {
        let Some(motion) = self.pending_motion.take() else {
            return;
        };
        let result = self.handle_mouse_move(&motion);
        self.apply_event_result(result);
        self.sync_ime_state();
    }

    /// Flush pending `MotionNotify` for this window and any child windows sharing the display.
    fn flush_pending_motion_all(&mut self) {
        self.flush_pending_motion();
        for wid in super::registry::get_all_window_ids() {
            if wid == self.window as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::X11(w) = unsafe { &mut *wptr } {
                    w.flush_pending_motion();
                }
            }
        }
    }

    /// Apply regeneration, cross-window refresh, incremental relayout, and redraw flags after an event pass.
    fn apply_event_result(&mut self, result: ProcessEventResult) {
        // Mark self for regeneration on RefreshDom* results (including direct state changes like Undo/SwitchRoute).
        if matches!(
            result,
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
                | ProcessEventResult::ShouldRegenerateDomAllWindows
        ) {
            self.common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        }

        // Propagate RefreshDomAllWindows to other registered windows (e.g. popup callbacks updating parent).
        if result == ProcessEventResult::ShouldRegenerateDomAllWindows {
            for wid in super::registry::get_all_window_ids() {
                if wid == self.window as u64 {
                    continue;
                }
                if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                    if let super::LinuxWindow::X11(w) = unsafe { &mut *wptr } {
                        w.common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        w.request_redraw();
                    }
                }
            }
        }

        // Run incremental relayout on the existing StyledDom and mark relayout-only so render_and_present skips layout().
        if result == ProcessEventResult::ShouldIncrementalRelayout {
            let mut debug_messages = None;
            if let Err(e) = self.incremental_relayout_dispatching(
                crate::desktop::shell2::common::event::IncrementalRelayout::Restyle,
                &mut debug_messages,
            ) {
                log_warn!(LogCategory::Layout, "Incremental relayout failed: {}", e);
            }
            self.common.request_relayout_only();
        }

        // Request redraw if needed
        if result != ProcessEventResult::DoNothing {
            self.request_redraw();
        }
    }

    // XDND (drag-and-drop drop target)

    /// Translate XDND root coordinates to window-local logical coordinates (falling back to tracked origin).
    fn xdnd_root_to_local(&self, root_x: i32, root_y: i32) -> LogicalPosition {
        if let Some(translate) = self.xlib.XTranslateCoordinates {
            unsafe {
                let screen = (self.xlib.XDefaultScreen)(self.display);
                let root = (self.xlib.XRootWindow)(self.display, screen);
                let (mut wx, mut wy) = (0i32, 0i32);
                let mut child: Window = 0;
                // Returns 0 only when the windows are on different screens.
                if (translate)(
                    self.display,
                    root,
                    self.window,
                    root_x,
                    root_y,
                    &mut wx,
                    &mut wy,
                    &mut child,
                ) != 0
                {
                    return self.to_logical_pos(wx as f32, wy as f32);
                }
            }
        }
        let (ox, oy) = match self.common.current_window_state().position {
            azul_core::window::WindowPosition::Initialized(p) => (p.x, p.y),
            _ => (0, 0),
        };
        // root/window position are physical px; hit-testing wants logical.
        self.to_logical_pos((root_x - ox) as f32, (root_y - oy) as f32)
    }

    /// Send a ClientMessage to the XDND source window.
    fn xdnd_send(&self, target: Window, message_type: Atom, data: [c_long; 5]) {
        let mut ev: XEvent = unsafe { std::mem::zeroed() };
        unsafe {
            ev.client_message = XClientMessageEvent {
                type_: defines::ClientMessage,
                serial: 0,
                send_event: 1,
                display: self.display,
                window: target,
                message_type,
                format: 32,
                data: XClientMessageData { l: data },
            };
            (self.xlib.XSendEvent)(self.display, target, 0, 0, &mut ev as *mut XEvent);
            (self.xlib.XFlush)(self.display);
        }
    }

    /// Handle an XDND `ClientMessage` (Enter / Position / Leave / Drop).
    fn handle_xdnd_client_message(&mut self, cm: &XClientMessageEvent) -> ProcessEventResult {
        let data = unsafe { cm.data.l };
        let mtype = cm.message_type;

        if mtype == self.xdnd.enter {
            // data.l[0] = source XID, data.l[1] bit0 = >3 types (use XdndTypeList),
            // data.l[1]>>24 = protocol version, data.l[2..4] = first 3 types.
            let source = data[0] as Window;
            let more_than_three = (data[1] & 1) != 0;
            let version = (data[1] >> 24) & 0xFF;
            let mut type_ok = false;
            if more_than_three {
                // Bit 0 set means >3 offered types; scan the source's XdndTypeList property.
                type_ok = self.xdnd_type_list_has_uri(source);
            } else {
                for i in 2..5 {
                    if data[i] as Atom == self.xdnd.uri_list {
                        type_ok = true;
                    }
                }
            }
            self.xdnd.source = source;
            self.xdnd.source_version = version;
            self.xdnd.type_ok = type_ok;
            self.xdnd.pending_drop = false;
            self.xdnd.hover_paths.clear();
            log_debug!(
                LogCategory::Window,
                "[X11 XDND] Enter from 0x{:x} version={} uri_list_supported={}",
                source,
                version,
                type_ok
            );
            // Speculatively convert selection on Enter to expose paths during hover if the source allows it.
            if type_ok {
                unsafe {
                    (self.xlib.XConvertSelection)(
                        self.display,
                        self.xdnd.selection,
                        self.xdnd.uri_list,
                        self.xdnd.drop_property,
                        self.window,
                        defines::CurrentTime,
                    );
                    (self.xlib.XFlush)(self.display);
                }
            }
            ProcessEventResult::DoNothing
        } else if mtype == self.xdnd.position {
            // data.l[0] = source, data.l[2] = (x<<16)|y root coords,
            // data.l[3] = timestamp, data.l[4] = requested action.
            let source = data[0] as Window;
            let root_x = ((data[2] >> 16) & 0xFFFF) as i32;
            let root_y = (data[2] & 0xFFFF) as i32;
            let local = self.xdnd_root_to_local(root_x, root_y);
            self.xdnd.last_pos = local;

            // Reply with XdndStatus (required before the source sends XdndDrop).
            let accept = self.xdnd.type_ok;
            let status: [c_long; 5] = [
                self.window as c_long,
                if accept { 1 } else { 0 },
                0, // empty rect (x<<16|y) -> ask for a new XdndPosition on any move
                0, // empty rect (w<<16|h)
                self.xdnd.action_copy as c_long,
            ];
            self.xdnd_send(source, self.xdnd.status, status);

            if !accept {
                return ProcessEventResult::DoNothing;
            }

            // Drive the hover (FileHover). If the speculative Enter conversion
            // already delivered the real path(s) (`hover_paths`), hover those;
            // otherwise hover a placeholder marker so FileHover still fires.
            let hover = if self.xdnd.hover_paths.is_empty() {
                vec!["<file>".to_string()]
            } else {
                self.xdnd.hover_paths.clone()
            };
            self.handle_file_drag_entered(local, hover)
        } else if mtype == self.xdnd.leave {
            self.xdnd.source = 0;
            self.xdnd.type_ok = false;
            self.xdnd.pending_drop = false;
            self.xdnd.hover_paths.clear();
            self.handle_file_drag_exited()
        } else if mtype == self.xdnd.drop {
            // data.l[0] = source, data.l[2] = timestamp.
            let source = data[0] as Window;
            let time = data[2] as Time;
            if self.xdnd.type_ok {
                // Request selection conversion for the drop (`pending_drop = true` distinguishes it from hover).
                self.xdnd.pending_drop = true;
                unsafe {
                    (self.xlib.XConvertSelection)(
                        self.display,
                        self.xdnd.selection,
                        self.xdnd.uri_list,
                        self.xdnd.drop_property,
                        self.window,
                        time,
                    );
                    (self.xlib.XFlush)(self.display);
                }
                // XdndFinished is sent after we receive + parse the data.
            } else {
                // No acceptable URI target; notify the source that the drop finished.
                let finished: [c_long; 5] = [self.window as c_long, 0, 0, 0, 0];
                self.xdnd_send(source, self.xdnd.finished, finished);
            }
            ProcessEventResult::DoNothing
        } else {
            ProcessEventResult::DoNothing
        }
    }

    /// Handle the `SelectionNotify` that delivers the dropped `text/uri-list`.
    fn handle_xdnd_selection_notify(&mut self, sel: &XSelectionEvent) -> ProcessEventResult {
        // Only react to our own XDND drop conversion.
        if sel.selection != self.xdnd.selection || sel.property == 0 {
            return ProcessEventResult::DoNothing;
        }

        let paths = self.xdnd_read_uri_list(sel.property);

        if !self.xdnd.pending_drop {
            // Hover fetch: cache resolved paths and re-fire hover without sending XdndFinished.
            if paths.is_empty() {
                return ProcessEventResult::DoNothing;
            }
            self.xdnd.hover_paths = paths.clone();
            let pos = self.xdnd.last_pos;
            return self.handle_file_drag_entered(pos, paths);
        }

        // Drop fetch: notify the source that the transfer finished (accepted = data.l[1] bit 0).
        let source = self.xdnd.source;
        if source != 0 {
            let accepted = !paths.is_empty();
            let finished: [c_long; 5] = [
                self.window as c_long,
                if accepted { 1 } else { 0 },
                if accepted {
                    self.xdnd.action_copy as c_long
                } else {
                    0
                },
                0,
                0,
            ];
            self.xdnd_send(source, self.xdnd.finished, finished);
        }
        self.xdnd.source = 0;
        self.xdnd.type_ok = false;
        self.xdnd.pending_drop = false;
        self.xdnd.hover_paths.clear();

        if paths.is_empty() {
            return ProcessEventResult::DoNothing;
        }
        let pos = self.xdnd.last_pos;
        self.handle_file_drop(pos, paths)
    }

    /// Read + parse the `text/uri-list` data from `property` into file paths.
    fn xdnd_read_uri_list(&self, property: Atom) -> Vec<String> {
        let mut paths = Vec::new();
        unsafe {
            let mut actual_type: Atom = 0;
            let mut actual_format: c_int = 0;
            let mut nitems: c_ulong = 0;
            let mut bytes_after: c_ulong = 0;
            let mut prop_data: *mut u8 = std::ptr::null_mut();
            // Request a generous length (up to 64 KiB of paths).
            let status = (self.xlib.XGetWindowProperty)(
                self.display,
                self.window,
                property,
                0,
                0x4000,
                0, // delete = false
                defines::AnyPropertyType,
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut prop_data,
            );
            if status == 0 && !prop_data.is_null() && nitems > 0 {
                let bytes = std::slice::from_raw_parts(prop_data, nitems as usize);
                if let Ok(text) = std::str::from_utf8(bytes) {
                    paths = parse_uri_list(text);
                }
            }
            if !prop_data.is_null() {
                (self.xlib.XFree)(prop_data as *mut c_void);
            }
        }
        paths
    }

    /// Scan `XdndTypeList` on the source window for `text/uri-list` when `XdndEnter` has >3 types.
    fn xdnd_type_list_has_uri(&self, source: Window) -> bool {
        let mut found = false;
        unsafe {
            let mut actual_type: Atom = 0;
            let mut actual_format: c_int = 0;
            let mut nitems: c_ulong = 0;
            let mut bytes_after: c_ulong = 0;
            let mut prop_data: *mut u8 = std::ptr::null_mut();
            // Request up to 1024 atoms (`long_length` is in 32-bit units).
            let status = (self.xlib.XGetWindowProperty)(
                self.display,
                source,
                self.xdnd.type_list,
                0,
                1024,
                0, // delete = false
                defines::XA_ATOM,
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut prop_data,
            );
            if status == 0
                && actual_type == defines::XA_ATOM
                && actual_format == 32
                && !prop_data.is_null()
                && nitems > 0
            {
                // 32-bit-format properties are returned as an array of C `long`
                // (Atom = c_ulong), one per item, per Xlib convention.
                let atoms = std::slice::from_raw_parts(prop_data as *const Atom, nitems as usize);
                found = atoms.iter().any(|&a| a == self.xdnd.uri_list);
            }
            if !prop_data.is_null() {
                (self.xlib.XFree)(prop_data as *mut c_void);
            }
        }
        found
    }

    /// Measure the page of a `size_to_content` window, resize the window to match, and map it.
    fn apply_size_to_content(&mut self) {
        // LogicalSize is already in scope (top-of-file `geom::{LogicalSize, ...}`).
        self.size_to_content_pending = false;

        // 1. The page, and with it the fonts it needs.
        let orig = self.common.current_window_state().size;
        let _ = self.regenerate_layout();

        // 2. The size the page asks for.
        let natural = self
            .common
            .layout_window
            .as_ref()
            .and_then(LayoutWindow::size_of_the_page);

        // 3. Resize to it (≥1px). DPI handled by WindowSize's logical→physical.
        let mut final_size = orig;
        if let Some(sz) = natural {
            final_size.dimensions = LogicalSize::new(sz.width.max(1.0), sz.height.max(1.0));
            log_debug!(
                LogCategory::Window,
                "[X11] size_to_content: measured natural size {}x{}",
                sz.width,
                sz.height
            );
        }
        self.common
            .update_window_state(event::WindowStateSource::Os, |ws| ws.size = final_size);

        // Re-place menus using their measured logical size so tall menus flip above or clamp to the screen.
        if self.common.current_window_state().flags.window_type
            == azul_core::window::WindowType::Menu
        {
            let ctx = self.common.current_window_state().layout_callback.ctx.clone();
            if let Some(placed) =
                crate::desktop::menu::place_measured_menu(&ctx, final_size.dimensions)
            {
                let frame = placed.frame;
                if placed.size.height < final_size.dimensions.height {
                    final_size.dimensions.height = placed.size.height;
                    self.common
                        .update_window_state(event::WindowStateSource::Os, |ws| {
                            ws.size = final_size
                        });
                }
                #[allow(clippy::cast_possible_truncation)] // whole screen pixels
                let (nx, ny) = (frame.origin.x.round() as i32, frame.origin.y.round() as i32);
                self.common
                    .update_window_state(event::WindowStateSource::Os, |ws| {
                        ws.position = azul_core::window::WindowPosition::Initialized(
                            azul_core::geom::PhysicalPositionI32::new(nx, ny),
                        );
                    });
                unsafe {
                    (self.xlib.XMoveWindow)(self.display, self.window, nx, ny);
                }
            }
        }

        let phys = final_size.get_physical_size();
        unsafe {
            (self.xlib.XResizeWindow)(
                self.display,
                self.window,
                (phys.width as u32).max(1),
                (phys.height as u32).max(1),
            );
            // 4. Map now (deferred from creation). The render_and_present that follows in this same
            //    poll_event iteration lays out + presents at final_size, so the popup never appears
            //    at the tiny measure size.
            (self.xlib.XMapWindow)(self.display, self.window);
            // XSync so the mapped window is viewable before grabbing the pointer (avoids GrabNotViewable).
            (self.xlib.XSync)(self.display, 0);
            // Grab pointer (`owner_events = false`) so clicks outside the menu dismiss it.
            if self.common.current_window_state().flags.window_type
                == azul_core::window::WindowType::Menu
            {
                // Retry until the grab succeeds (GrabSuccess == 0): even after XSync an
                // override-redirect popup can momentarily be un-grabbable, and a
                // silently-failed grab leaves the menu impossible to dismiss.
                for _ in 0..20 {
                    let r = (self.xlib.XGrabPointer)(
                        self.display,
                        self.window,
                        0, // owner_events = False
                        (defines::ButtonPressMask
                            | defines::ButtonReleaseMask
                            | defines::PointerMotionMask) as u32,
                        defines::GrabModeAsync,
                        defines::GrabModeAsync,
                        0, // confine_to = None
                        0, // cursor = None
                        defines::CurrentTime,
                    );
                    if r == 0 {
                        break;
                    }
                    (self.xlib.XSync)(self.display, 0);
                }
            }
        }

        // 5. Re-layout at the final size (drops the scrollbars the tiny pass added).
        self.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);

        // Sync OS baseline with our resize/move (prevents echo) and seed event baseline (avoids spurious 16x16 diff).
        let settled_size = self.common.current_window_state().size;
        let settled_position = self.common.current_window_state().position;
        self.common.update_window_state(
            crate::desktop::shell2::common::event::WindowStateSource::Os,
            |ws| {
                ws.size = settled_size;
                ws.position = settled_position;
            },
        );
        self.seed_window_state_baseline("x11.apply_size_to_content");
    }

    pub fn regenerate_layout_inner(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // Take the relayout reason before borrowing layout_window.
        let relayout_reason = self.common.take_relayout_reason();

        let borrows = self.common.layout_borrows();
        let layout_window = borrows.layout_window.ok_or("No layout window")?;

        // Collect debug messages if debug server is enabled
        let debug_enabled = crate::desktop::shell2::common::debug_server::layout_trace_enabled(
            &borrows.settings.shell,
        );
        let mut debug_messages = if debug_enabled {
            Some(Vec::new())
        } else {
            None
        };

        // Call unified regenerate_layout from common module
        let result = crate::desktop::shell2::common::layout::regenerate_layout(
            layout_window,
            borrows.app_data,
            borrows.current_window_state,
            borrows.renderer_resources,
            borrows.gl_context_ptr,
            borrows.fc_cache,
            &self.resources.font_registry,
            borrows.system_style,
            &self.resources.icon_provider,
            &mut debug_messages,
            relayout_reason,
            borrows.settings,
            borrows.startup,
        )?;

        // Forward layout debug messages to the debug server's log queue
        if let Some(msgs) = debug_messages {
            for msg in msgs {
                crate::desktop::shell2::common::debug_server::log(
                    crate::desktop::shell2::common::debug_server::LogLevel::Debug,
                    crate::desktop::shell2::common::debug_server::LogCategory::Layout,
                    msg.message.as_str().to_string(),
                    None,
                );
            }
        }

        // Update accessibility tree after layout (drained by flush_a11y_tree_update at end-of-pass).
        #[cfg(feature = "a11y")]
        {
            // Scroll moved the content: throttled full rebuild into the slot
            // (bounds + scroll_x/y) before the slot is drained below.
            use crate::desktop::shell2::common::event::PlatformWindow;
            self.rebuild_a11y_after_scroll_if_due();
        }
        #[cfg(feature = "a11y")]
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            if let Some(tree_update) = layout_window.a11y_manager.take_pending() {
                self.accessibility_adapter.update_tree(tree_update);
            }
        }

        // Send frame to WebRender (GPU mode only - CPU mode reads display list directly)
        if let RenderMode::Gpu(ref gl_context, _) = self.render_mode {
            gl_context.make_current();

            if let (Some(layout_window), Some(render_api), Some(document_id)) = (
                self.common.layout_window.as_mut(),
                self.common.render_api.as_mut(),
                self.common.document_id,
            ) {
                crate::desktop::shell2::common::layout::generate_frame(
                    layout_window,
                    render_api,
                    document_id,
                    &self.common.gl_context_ptr,
                );
                render_api.flush_scene_builder();
            }
        }

        // Rebuild CPU hit tester from the new layout (used by CPU mode; no-op when cpu_hit_tester is None).
        self.common.rebuild_cpu_hit_tester_after(&result);

        // Sync IME position after layout.
        self.sync_ime_state();

        // Export the (possibly changed) application menu bar to GNOME Shell.
        // No-op unless GNOME native menus are active for this window.
        self.update_gnome_menu();

        Ok(result)
    }

    /// Update ime_position in window state from focused text cursor
    /// Called after layout to ensure IME window appears at correct position
    fn update_ime_position_from_cursor(&mut self) {
        use azul_core::window::ImePosition;

        if let Some(layout_window) = &self.common.layout_window {
            if let Some(cursor_rect) = layout_window.get_focused_cursor_rect_viewport() {
                // Successfully calculated cursor position from text layout
                self.common.update_unsynced_state(|ws| {
                    ws.ime_position = ImePosition::Initialized(cursor_rect);
                });
            }
        }
    }

    /// Stamp the frame-pacing clock and log present duration (called by both CPU and GPU paths).
    fn note_present(&mut self, present_started: std::time::Instant) {
        let now = std::time::Instant::now();
        let took = now.duration_since(present_started);
        self.last_present_at = Some(now);

        // Only a call that rendered AND presented reaches this, so it measures
        // the real thing. Behind the Window category like the rest of the X11
        // frame logging - `AZ_LOG="debug,+window"`.
        log_debug!(
            LogCategory::Window,
            "[X11] render_and_present {}x{} took={:.2}ms",
            self.common.current_window_state().size.dimensions.width as u32,
            self.common.current_window_state().size.dimensions.height as u32,
            took.as_secs_f64() * 1000.0
        );
    }

    fn pace_allows_render(&mut self) -> bool {
        if self.resources.app_shared.settings().linux.no_pace {
            return true;
        }
        let Some(last) = self.last_present_at else {
            return true;
        };
        let since = last.elapsed();
        // Pace at the current monitor's refresh rate (capped by max_frame_rate).
        let frame_interval = self.common.frame_interval();
        if since >= frame_interval {
            return true;
        }
        let remaining = frame_interval - since;
        if super::timer::arm_oneshot_timer(&mut self.pace_fd, remaining) {
            return false;
        }
        // No usable timerfd: never defer (pacing must not lose frames).
        true
    }

    pub fn render_and_present(&mut self) -> Result<(), WindowError> {
        // The first frame after a resume shows what the app made of the resume.
        let _ = self.hear_session_changes();

        // Read redraw intent without retiring it yet (retired only after an actual present) and start timing.
        let present_started = std::time::Instant::now();
        let want_redraw = self.needs_redraw.pending();
        // Track epoch so a fade re-arm raised during render_and_present is not retired.
        let redraw_epoch_seen = self.needs_redraw.epoch();

        // Skip 0-sized windows (e.g. during iconify/maximize transitions) to avoid GPU crashes.
        let phys = self.common.current_window_state().size.get_physical_size();
        if phys.width == 0 || phys.height == 0 {
            return Ok(());
        }

        // Coalesced resize fast path: perform one incremental relayout at the latest size unless full regen is pending.
        if self.common.take_resize_relayout() && !self.common.regeneration_pending() {
            let mut resize_relayout_failed = false;
            let mut debug_messages = None;
            if let Err(e) = self.incremental_relayout_dispatching(
                crate::desktop::shell2::common::event::IncrementalRelayout::Resize,
                &mut debug_messages,
            ) {
                log_warn!(
                    LogCategory::Layout,
                    "[X11] resize fast-path relayout failed: {e} — falling back to a full                          regeneration"
                );
                resize_relayout_failed = true;
            }
            if resize_relayout_failed {
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
            } else {
                self.common.request_relayout_only();
            }
        }

        // Step 1: Regenerate layout if needed, otherwise send lightweight transaction
        let layout_was_regenerated = if self.common.take_relayout_only() {
            // Capture regen epoch before rendering so requests raised by callbacks during the frame survive.
            let regen_epoch_seen = self.common.regen_epoch();
            // Relayout already updated layout_results; send the full WebRender transaction and retire the observed epoch.
            self.common
                .clear_regeneration_unless_reraised(regen_epoch_seen);
            if let RenderMode::Gpu(ref gl_context, _) = self.render_mode {
                gl_context.make_current();
            }
            if let (Some(ref mut layout_window), Some(ref mut render_api), Some(document_id)) = (
                self.common.layout_window.as_mut(),
                self.common.render_api.as_mut(),
                self.common.document_id,
            ) {
                crate::desktop::shell2::common::layout::generate_frame(
                    layout_window,
                    render_api,
                    document_id,
                    &self.common.gl_context_ptr,
                );
                render_api.flush_scene_builder();
            }
            true
        } else if self.common.regeneration_pending() {
            // Capture regen epoch before layout so requests raised inside it survive.
            let regen_epoch_seen = self.common.regen_epoch();
            if let Err(e) = self.regenerate_layout() {
                return Err(WindowError::PlatformError(format!("Layout failed: {}", e)));
            }
            // Retire ONLY the request this frame observed: a lifecycle callback
            // running inside the render above can raise a new one, and a bare
            // `= false` here would erase it.
            self.common
                .clear_regeneration_unless_reraised(regen_epoch_seen);
            true
        } else {
            false
        };

        // Sync IME position on all paths (including relayout-only fast paths).
        self.sync_ime_state();

        // Drain pending AT-SPI accessibility actions before borrowing render_mode.
        #[cfg(feature = "a11y")]
        self.process_accessibility_actions();

        // CPU rendering path: skip WebRender steps, render directly via cpurender
        if let RenderMode::Cpu(gc) = &self.render_mode {
            if let Some(gc) = gc {
                #[cfg(feature = "cpurender")]
                {
                    use std::ffi::{c_char, c_uint};

                    use azul_core::dom::DomId;

                    let mut rendered = false;

                    // Time sub-phases of the CPU present for rendering diagnostics.
                    let phase_clock = std::time::Instant::now();
                    let mut t_vview_ms = 0.0f64;
                    let mut t_prepare_ms = 0.0f64;
                    let mut t_render_ms = 0.0f64;
                    let mut t_blit_ms = 0.0f64;

                    // Synchronize window state to layout_window before rendering
                    let window_state = self.common.current_window_state().clone();
                    if let Some(ref mut layout_window) = self.common.layout_window {
                        layout_window.current_window_state = window_state;

                        // Advance easing-based scroll animations: one frame, on the engine's clock.
                        let _ = layout_window
                            .scroll_manager
                            .advance_easings(azul_core::task::Instant::now);
                    }

                    // Drain queued VirtualView re-renders and rebuild CPU hit-tester before render_frame.
                    let t0 = std::time::Instant::now();
                    self.common.drain_virtual_view_updates();
                    t_vview_ms = t0.elapsed().as_secs_f64() * 1000.0;

                    // Shared per-frame content preparation (journal clock, image
                    // callbacks through the content chokepoint, scrollbar cache).
                    // The logic lives in LayoutWindow so no backend can skip a piece.
                    let t0 = std::time::Instant::now();
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.prepare_frame_cpu();
                    }
                    t_prepare_ms = t0.elapsed().as_secs_f64() * 1000.0;

                    let mut cpu_frame_rendered = false;
                    if let Some(ref layout_window) = self.common.layout_window {
                        let dom_id = DomId { inner: 0 };
                        // render_frame looks up the layout result itself; we only
                        // need to know one exists before computing window dims.
                        if layout_window.layout_results.contains_key(&dom_id) {
                            let ws = &layout_window.current_window_state;
                            // THE factor of the window's frame (A10-17).
                            let dpi = layout_window.frame_scale();
                            // Derive logical dimensions that round back to exact physical window pixels.
                            let phys_w = azul_layout::window::present_geometry::surface_len_px(
                                ws.size.dimensions.width, dpi,
                            );
                            let phys_h = azul_layout::window::present_geometry::surface_len_px(
                                ws.size.dimensions.height, dpi,
                            );
                            let width = azul_layout::window::present_geometry::logical_len_for_px(
                                phys_w, dpi,
                            );
                            let height = azul_layout::window::present_geometry::logical_len_for_px(
                                phys_h, dpi,
                            );

                            if width > 0.0 && height > 0.0 {
                                // Render via shared CpuBackend (damage diff, scroll shift, and transparency).
                                self.cpu_backend
                                    .sync_window_flags(&layout_window.current_window_state);
                                let t0 = std::time::Instant::now();
                                self.cpu_backend.render_frame(
                                    layout_window,
                                    &layout_window.renderer_resources,
                                    width,
                                    height,
                                    dpi,
                                );
                                t_render_ms = t0.elapsed().as_secs_f64() * 1000.0;
                                cpu_frame_rendered = true;

                                // Swizzle RGBA->BGRX and upload only changed present-damage rects (or full frame if requested).
                                if let Some(ref pixmap) = self.cpu_backend.last_frame {
                                    let pw = pixmap.width() as c_uint;
                                    let ph = pixmap.height() as c_uint;
                                    let data = pixmap.data();

                                    // Warn if pixmap is smaller than window (uncovered area shows X11 background).
                                    let phys =
                                        self.common.current_window_state().size.get_physical_size();
                                    if pw != phys.width || ph != phys.height {
                                        crate::plog_warn!(
                                            "[x11 cpu] pixmap {}x{} != window {}x{} — uncovered \
                                             area will show black (R2)",
                                            pw,
                                            ph,
                                            phys.width,
                                            phys.height
                                        );
                                    }

                                    let force_full = self.os_present_requested
                                        || !self.common.display_list_initialized;
                                    self.os_present_requested = false;
                                    let present_rects = self
                                        .cpu_backend
                                        .last_present_damage
                                        .to_present_rects_physical(dpi, pw, ph, force_full);

                                    let t_blit0 = std::time::Instant::now();
                                    if let Some(rects) = present_rects {
                                        unsafe {
                                            let screen = (self.xlib.XDefaultScreen)(self.display);
                                            // Match the window's 32-bit visual for XCreateImage (XMatchVisualInfo is client-side).
                                            let visual = if self.has_argb_visual {
                                                let mut vinfo: defines::XVisualInfo =
                                                    std::mem::zeroed();
                                                if (self.xlib.XMatchVisualInfo)(
                                                    self.display,
                                                    screen,
                                                    32,
                                                    defines::TrueColor,
                                                    &mut vinfo,
                                                ) != 0
                                                {
                                                    vinfo.visual
                                                } else {
                                                    (self.xlib.XDefaultVisual)(self.display, screen)
                                                }
                                            } else {
                                                (self.xlib.XDefaultVisual)(self.display, screen)
                                            };
                                            // Match the window's actual depth (32 for ARGB) so XPutImage avoids BadMatch.
                                            let depth: c_uint = if self.has_argb_visual {
                                                32
                                            } else {
                                                (self.xlib.XDefaultDepth)(self.display, screen)
                                                    as c_uint
                                            };

                                            // Try MIT-SHM first (probed once per window); fall back permanently to XPutImage on failure.
                                            if !self.shm_probed {
                                                self.shm_probed = true;
                                                match shm::X11ShmUpload::probe(
                                                    self.display,
                                                    &self.resources.app_shared.settings().linux,
                                                    &self.resources.app_shared.settings().platform,
                                                ) {
                                                    Ok(up) => self.shm_upload = Some(up),
                                                    Err(why) => log_debug!(
                                                        LogCategory::Rendering,
                                                        "[X11] CPU present uploads with \
                                                         XPutImage: {:?}",
                                                        why
                                                    ),
                                                }
                                            }
                                            let mut uploaded = false;
                                            if let Some(up) = self.shm_upload.as_mut() {
                                                uploaded = up.upload(
                                                    &self.xlib,
                                                    self.display,
                                                    self.window,
                                                    *gc,
                                                    visual as *mut c_void,
                                                    depth,
                                                    data,
                                                    pw,
                                                    ph,
                                                    &rects,
                                                );
                                            }
                                            if !uploaded {
                                                if let Some(mut dead) = self.shm_upload.take() {
                                                    dead.destroy(&self.xlib, self.display);
                                                    log_debug!(
                                                        LogCategory::Rendering,
                                                        "[X11] CPU present uploads with \
                                                         XPutImage: {:?}",
                                                        crate::desktop::shell2::common::x11_host::PutImageWhy::AttachFailed
                                                    );
                                                }
                                            }
                                            // Skip XPutImage loop if MIT-SHM already uploaded all damage rects.
                                            let rects = if uploaded { Vec::new() } else { rects };

                                            for (rx, ry, rw, rh) in rects {
                                                // Pack + swizzle ONLY this rect's rows
                                                // (RGBA → BGRA) into the reused buffer;
                                                // bytes_per_line = rw*4 for the packed rect.
                                                let rect_bytes = (rw as usize) * (rh as usize) * 4;
                                                self.bgra_buffer.resize(rect_bytes, 0);
                                                let src_stride = (pw as usize) * 4;
                                                for row in 0..rh as usize {
                                                    let src_off = (ry as usize + row) * src_stride
                                                        + (rx as usize) * 4;
                                                    let dst_off = row * (rw as usize) * 4;
                                                    let src_row =
                                                        &data[src_off..src_off + (rw as usize) * 4];
                                                    let dst_row = &mut self.bgra_buffer
                                                        [dst_off..dst_off + (rw as usize) * 4];
                                                    for (s, d) in src_row
                                                        .chunks_exact(4)
                                                        .zip(dst_row.chunks_exact_mut(4))
                                                    {
                                                        d[0] = s[2]; // B
                                                        d[1] = s[1]; // G
                                                        d[2] = s[0]; // R
                                                        d[3] = s[3]; // A
                                                    }
                                                }

                                                let ximage = (self.xlib.XCreateImage)(
                                                    self.display,
                                                    visual as *mut c_void,
                                                    depth as c_uint,
                                                    2, // ZPixmap
                                                    0,
                                                    self.bgra_buffer.as_mut_ptr() as *mut c_char,
                                                    rw as c_uint,
                                                    rh as c_uint,
                                                    32, // bitmap_pad
                                                    0,  // bytes_per_line (0 = auto: rw*4)
                                                );

                                                if !ximage.is_null() {
                                                    (self.xlib.XPutImage)(
                                                        self.display,
                                                        self.window,
                                                        *gc,
                                                        ximage,
                                                        0,
                                                        0,
                                                        rx as i32,
                                                        ry as i32,
                                                        rw as c_uint,
                                                        rh as c_uint,
                                                    );
                                                    (*ximage).data = std::ptr::null_mut();
                                                    (self.xlib.XDestroyImage)(ximage);
                                                }
                                            }
                                        }
                                    }
                                    t_blit_ms = t_blit0.elapsed().as_secs_f64() * 1000.0;
                                    // FrameDamage::None leaves the retained frame valid; still mark rendered.
                                    rendered = true;
                                }
                                // (previous-display-list tracking now lives inside
                                // CpuBackend::render_frame.)
                            }
                        }
                    }

                    // The frame goes on the window's frame report (the frames since the last counter reset and the
                    // damage): the e2e counters read it, not the backend (`CpuBackend::record_last_frame_on`).
                    if cpu_frame_rendered {
                        if let Some(lw) = self.common.layout_window.as_mut() {
                            self.cpu_backend.record_last_frame_on(lw);
                        }
                    }

                    let t_total_ms = phase_clock.elapsed().as_secs_f64() * 1000.0;
                    log_debug!(
                        LogCategory::Rendering,
                        "[X11 cpu present] total={:.2}ms | render={:.2}ms blit={:.2}ms \
                         prepare={:.2}ms vview={:.2}ms other={:.2}ms",
                        t_total_ms,
                        t_render_ms,
                        t_blit_ms,
                        t_prepare_ms,
                        t_vview_ms,
                        t_total_ms - t_render_ms - t_blit_ms - t_prepare_ms - t_vview_ms
                    );

                    if !rendered {
                        // Paint solid fallback background if no pixmap was produced.
                        crate::plog_warn!(
                            "[x11 cpu] no rendered pixmap — painting solid fallback bg instead of \
                             content (R2 flicker suspect)"
                        );
                        // Fallback to solid rectangle if CPU rendering not yet available
                        unsafe {
                            (self.xlib.XSetForeground)(self.display, *gc, CPU_FALLBACK_BG_COLOR);
                            let physical_size =
                                self.common.current_window_state().size.get_physical_size();
                            (self.xlib.XFillRectangle)(
                                self.display,
                                self.window,
                                *gc,
                                0,
                                0,
                                physical_size.width,
                                physical_size.height,
                            );
                        }
                    }
                }

                #[cfg(not(feature = "cpurender"))]
                unsafe {
                    let physical_size = self.common.current_window_state().size.get_physical_size();
                    (self.xlib.XSetForeground)(self.display, *gc, CPU_FALLBACK_BG_COLOR);
                    (self.xlib.XFillRectangle)(
                        self.display,
                        self.window,
                        *gc,
                        0,
                        0,
                        physical_size.width,
                        physical_size.height,
                    );
                }
            }
            unsafe { (self.xlib.XFlush)(self.display) };

            // A shaped window: hand XShape the frame's alpha outline when it changed.
            if let Some(rects) = self.cpu_backend.take_changed_shape() {
                self.apply_window_shape(&rects);
            }

            self.common.display_list_initialized = true;

            // The startup timeline (`AZ_STARTUP=1`): the first frame is on its way to the screen.
            self.common.app.startup().mark_first_present(|| String::from("x11 cpu"));

            // CI testing: Exit successfully after first frame render if env var is set
            if self.common.app.settings().shell.exit_after_first_frame {
                log_debug!(
                    LogCategory::General,
                    "[CI] AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER set - exiting"
                );
                std::process::exit(0);
            }

            // Re-arm for an active scrollbar fade (same as the GPU tail below)
            // so the fade animation keeps getting frames on the CPU backend too.
            let needs_fade_frame = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| lw.gpu_state_manager.frames_owed())
                .unwrap_or(false);
            if needs_fade_frame {
                self.request_redraw();
            }

            // Retire the redraw request serviced by this CPU frame (preserving newer epochs).
            self.needs_redraw.retire_unless_reraised(redraw_epoch_seen);

            // Same close-out as the GPU tail: the pacer only ever saw GPU
            // presents, so it did not pace this path at all.
            self.note_present(present_started);

            return Ok(());
        }

        // GPU rendering path: Steps 2-6 use WebRender

        // Step 2: Make sure we have required components
        let renderer = match self.common.renderer.as_mut() {
            Some(r) => r,
            None => {
                return Err(WindowError::PlatformError("No renderer available".into()));
            }
        };

        // Step 3: Make GL context current (for GPU rendering)
        if let RenderMode::Gpu(ref gl_context, _) = self.render_mode {
            gl_context.make_current();
        }

        // Step 3.5: Send lightweight transaction if layout was not regenerated.
        if !layout_was_regenerated {
            // Early-return optimization: if the display list is already initialized
            // and layout wasn't regenerated, check if there's any visual change at all.
            // If not, skip the entire WebRender render cycle to save GPU work.
            if self.common.display_list_initialized {
                let scroll_active = self
                    .common
                    .layout_window
                    .as_ref()
                    .map(|lw| {
                        lw.scroll_manager.has_active_animations() || lw.needs_animation_frame()
                    })
                    .unwrap_or(false);
                let scrollbar_fade = self
                    .common
                    .layout_window
                    .as_ref()
                    .map(|lw| lw.gpu_state_manager.frames_owed())
                    .unwrap_or(false);
                let virtual_view_pending = self
                    .common
                    .layout_window
                    .as_ref()
                    .map(|lw| !lw.pending_virtual_view_updates.is_empty())
                    .unwrap_or(false);
                if !want_redraw && !scroll_active && !scrollbar_fade && !virtual_view_pending {
                    log_trace!(
                        LogCategory::Rendering,
                        "[X11] No redraw requested and no animation active — skipping GPU render"
                    );
                    return Ok(());
                }
            }

            if let (Some(layout_window), Some(render_api)) = (
                self.common.layout_window.as_mut(),
                self.common.render_api.as_mut(),
            ) {
                // Advance easing-based scroll animations: one frame, on the engine's clock.
                let _ = layout_window
                    .scroll_manager
                    .advance_easings(azul_core::task::Instant::now);

                // Process pending VirtualView updates (queued by ScrollTo ->
                // check_and_queue_virtual_view_reinvoke). If present, we need a
                // full display list rebuild rather than lightweight.
                let has_virtual_view_updates =
                    !layout_window.pending_virtual_view_updates.is_empty();
                // Full rebuild when display_list_dirty is set (caret/selection/undo/IME), bypassing lightweight skip.
                let display_list_dirty = self.common.display_list_dirty;
                self.common.display_list_dirty = false;
                if has_virtual_view_updates || display_list_dirty {
                    if let Some(document_id) = self.common.document_id {
                        crate::desktop::shell2::common::layout::generate_frame(
                            layout_window,
                            render_api,
                            document_id,
                            &self.common.gl_context_ptr,
                        );
                        render_api.flush_scene_builder();
                    }
                } else if let Some(document_id) = self.common.document_id {
                    // No-op when unchanged (see common::layout::submit_lightweight_frame).
                    let _sent = crate::desktop::shell2::common::layout::submit_lightweight_frame(
                        layout_window,
                        render_api,
                        document_id,
                        &self.common.gl_context_ptr,
                        true,
                        "X11",
                    );
                }
            }
        }

        // Read framebuffer size before mutably borrowing renderer.
        let physical_size = self.common.current_window_state().size.get_physical_size();
        // Sync GL clear color with window mode.
        self.common.sync_renderer_clear_color();

        // Step 4: Update WebRender (re-borrow renderer after layout_window borrow)
        let renderer = match self.common.renderer.as_mut() {
            Some(r) => r,
            None => {
                return Err(WindowError::PlatformError("No renderer available".into()));
            }
        };
        renderer.update();
        // Clamp to >= 1x1 because WMs may emit 0-size ConfigureNotify during iconify/maximize.
        let framebuffer_size = webrender::api::units::DeviceIntSize::new(
            (physical_size.width as i32).max(1),
            (physical_size.height as i32).max(1),
        );

        // Query EGL_EXT_buffer_age for partial WebRender renders (0 degrades to full render).
        let buffer_age = match &self.render_mode {
            RenderMode::Gpu(gl_context, _) => gl_context.buffer_age(),
            _ => 0,
        };

        match renderer.render(framebuffer_size, buffer_age) {
            Ok(results) => {
                // Store WebRender's dirty rects for per-rect Expose invalidation.
                let dpi_scale = self.common.current_window_state().size.dpi as f32 / 96.0;
                self.gpu_damage_rects = results
                    .dirty_rects
                    .iter()
                    .map(|dr| azul_core::geom::LogicalRect {
                        origin: azul_core::geom::LogicalPosition {
                            x: dr.min.x as f32 / dpi_scale,
                            y: dr.min.y as f32 / dpi_scale,
                        },
                        size: azul_core::geom::LogicalSize {
                            width: dr.width() as f32 / dpi_scale,
                            height: dr.height() as f32 / dpi_scale,
                        },
                    })
                    .collect();
                // The frame goes on the window's frame report, with what WebRender says it drew: the e2e
                // counters read the report (`LayoutWindow::record_frame`).
                let damage = azul_layout::window::FrameDamage::of_gpu_frame(
                    results.stats.total_draw_calls > 0,
                    &self.gpu_damage_rects,
                );
                if let Some(lw) = self.common.layout_window.as_mut() {
                    lw.record_frame(damage.clone(), damage);
                }
            }
            Err(errors) => {
                log_warn!(LogCategory::Rendering, "[X11] Render errors: {:?}", errors);
                return Err(WindowError::PlatformError(format!(
                    "Render failed: {:?}",
                    errors
                )));
            }
        }

        self.common.display_list_initialized = true;

        // Step 6: Swap buffers with buffer-age damage (force full swap on Expose/MapNotify).
        if let RenderMode::Gpu(gl_context, _) = &self.render_mode {
            let force_full = self.os_present_requested;
            self.os_present_requested = false;
            let fb_w = framebuffer_size.width.max(0) as u32;
            let fb_h = framebuffer_size.height.max(0) as u32;
            let damage = if force_full {
                let _ = gl_context.wr_damage.take(); // drop stale region
                None
            } else {
                gl_context
                    .wr_damage
                    .take()
                    .map(|rects| wr_translate2::device_rects_to_present_rects(&rects, fb_w, fb_h))
            };
            let swap_result = match damage {
                Some(rects) => gl_context.swap_buffers_with_damage(&rects, fb_h),
                // No reported region / forced full ⇒ full swap (present must
                // never silently shrink — DAMAGE_REGION_PLAN §3).
                None => gl_context.swap_buffers(),
            };
            if let Err(e) = swap_result {
                return Err(e);
            }
        }

        // Clean up old-epoch GL textures after render() and buffer swap.
        if let Some(ref layout_window) = self.common.layout_window {
            crate::desktop::gl_texture_integration::remove_old_gl_textures(
                &layout_window.document_id,
                layout_window.epoch,
            );
        }

        // If any scrollbar is actively fading (0 < opacity < 1), schedule
        // another frame so the fade-out animation runs to completion.
        let needs_fade_frame = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.gpu_state_manager.frames_owed())
            .unwrap_or(false);
        if needs_fade_frame {
            self.request_redraw();
        }

        // The startup timeline (`AZ_STARTUP=1`): the first frame is on its way to the screen.
        self.common.app.startup().mark_first_present(|| String::from("x11 gpu"));

        // CI testing: Exit successfully after first frame render if env var is set
        if self.common.app.settings().shell.exit_after_first_frame {
            log_debug!(
                LogCategory::General,
                "[CI] AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER set - exiting"
            );
            std::process::exit(0);
        }

        // Retire redraw intent only after a successful present (keeping any re-armed epoch).
        self.needs_redraw.retire_unless_reraised(redraw_epoch_seen);

        // Frame-pacing stamp + the cost of this present (see `note_present`).
        self.note_present(present_started);

        Ok(())
    }

    /// Apply initial window state fields not set during window creation, then seed baselines.
    fn apply_initial_window_state(&mut self) {
        use std::ffi::CString;

        use azul_core::window::WindowFrame;

        // Title — XStoreName is NOT called in new(), so we must apply it here
        self.publish_window_title(self.common.current_window_state().title.as_str());

        // Apply frame state (maximized/minimized/fullscreen) after XMapWindow via _NET_WM_STATE.
        match self.common.current_window_state().flags.frame {
            WindowFrame::Maximized => unsafe {
                self.send_wm_state_change(
                    1,
                    b"_NET_WM_STATE_MAXIMIZED_VERT\0",
                    Some(b"_NET_WM_STATE_MAXIMIZED_HORZ\0"),
                );
            },
            WindowFrame::Fullscreen => unsafe {
                self.send_wm_state_change(1, b"_NET_WM_STATE_FULLSCREEN\0", None);
            },
            WindowFrame::Minimized => unsafe {
                self.send_wm_iconify();
            },
            WindowFrame::Normal => {} // Already in normal state
        }

        // Always-on-top
        if self.common.current_window_state().flags.is_always_on_top {
            unsafe {
                self.send_wm_state_change(1, b"_NET_WM_STATE_ABOVE\0", None);
            }
        }

        // is_top_level
        if self.common.current_window_state().flags.is_top_level {
            self.set_is_top_level(true);
        }

        // prevent_system_sleep
        if self
            .common
            .current_window_state()
            .flags
            .prevent_system_sleep
        {
            self.set_prevent_system_sleep(true);
        }

        // Flush all X11 commands
        unsafe {
            (self.xlib.XFlush)(self.display);
        }

        // Seed BOTH baselines: the event-diff one (so the first pass has
        // something to diff against) and the OS-sync one — everything above is
        // now applied on the window, so sync_window_state() must not re-push it.
        self.seed_window_state_baseline("x11.apply_initial_window_state");
        self.common.mark_os_synced();
    }

    /// Top-left window origin in root-space physical pixels (cached configure, state position, or `XTranslateCoordinates`).
    fn root_origin_physical(&self) -> (f32, f32) {
        if let Some((x, y)) = self.last_absolute_origin {
            return (x as f32, y as f32);
        }
        match self.common.current_window_state().position {
            azul_core::window::WindowPosition::Initialized(pos) => (pos.x as f32, pos.y as f32),
            azul_core::window::WindowPosition::Uninitialized
            | azul_core::window::WindowPosition::RelativeToParentWindow(_) => {
                match self.xlib.XTranslateCoordinates {
                    Some(translate) => unsafe {
                        let screen = (self.xlib.XDefaultScreen)(self.display);
                        let root = (self.xlib.XRootWindow)(self.display, screen);
                        let (mut rx, mut ry) = (0i32, 0i32);
                        let mut child: Window = 0;
                        (translate)(
                            self.display,
                            self.window,
                            root,
                            0,
                            0,
                            &mut rx,
                            &mut ry,
                            &mut child,
                        );
                        (rx as f32, ry as f32)
                    },
                    None => (0.0, 0.0),
                }
            }
        }
    }

    /// Lock/confine the pointer via `XGrabPointer` (`owner_events = true`) so `XI_RawMotion` sends unbounded deltas.
    fn handle_set_pointer_lock(&mut self, locked: bool) -> bool {
        let display = self.display;
        let window = self.window;
        if display.is_null() || window == 0 {
            return false;
        }
        unsafe {
            if !locked {
                (self.xlib.XUngrabPointer)(display, defines::CurrentTime);
                (self.xlib.XFlush)(display);
                return false;
            }
            let status = (self.xlib.XGrabPointer)(
                display,
                window,
                1, // owner_events: ordinary events keep flowing to us
                (defines::PointerMotionMask | defines::ButtonPressMask | defines::ButtonReleaseMask)
                    as c_uint,
                defines::GrabModeAsync,
                defines::GrabModeAsync,
                window, // confine_to — THE lock
                0,      // no cursor override
                defines::CurrentTime,
            );
            (self.xlib.XFlush)(display);
            // Report actual grab outcome because RawMouseMotion is gated on the pointer lock state.
            status == defines::GrabSuccess
        }
    }

    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        let pointer = self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
            .get_position();
        let Some(LogicalPosition { x, y }) = pointer else {
            return WindowMove::Refused(MoveRefusal::NoPress);
        };
        // Convert window-relative logical cursor to root-space physical coordinates for the WM.
        let s = self.hidpi();
        let (ox, oy) = self.root_origin_physical();
        let handed_over = self.begin_net_wm_moveresize(
            (x * s + ox) as std::os::raw::c_long,
            (y * s + oy) as std::os::raw::c_long,
            8, // _NET_WM_MOVERESIZE_MOVE
        );
        if handed_over {
            WindowMove::BySystem
        } else {
            // The WM never took the pointer, so it is still ours and the user is still holding the button.
            WindowMove::Refused(MoveRefusal::NoSystemMove)
        }
    }

    /// `_GTK_SHOW_WINDOW_MENU`: the window manager opens its own menu of the window (Mutter, KWin, Xfwm).
    fn show_window_menu(&mut self, at: LogicalPosition) -> WindowMenu {
        const MASTER_POINTER: std::os::raw::c_long = 2;
        let atom = unsafe {
            (self.xlib.XInternAtom)(
                self.display,
                c"_GTK_SHOW_WINDOW_MENU".as_ptr(),
                0,
            )
        };
        if atom == 0 || !self.net_supported().contains(&atom) {
            return WindowMenu::None;
        }
        let s = self.hidpi();
        let (ox, oy) = self.root_origin_physical();
        unsafe {
            // The menu grabs the pointer, so ours has to go first.
            (self.xlib.XUngrabPointer)(self.display, defines::CurrentTime);
            let screen = (self.xlib.XDefaultScreen)(self.display);
            let root = (self.xlib.XRootWindow)(self.display, screen);
            let mut event: defines::XClientMessageEvent = std::mem::zeroed();
            event.type_ = defines::ClientMessage;
            event.window = self.window;
            event.message_type = atom;
            event.format = 32;
            event.data.l[0] = MASTER_POINTER;
            event.data.l[1] = (at.x * s + ox) as std::os::raw::c_long;
            event.data.l[2] = (at.y * s + oy) as std::os::raw::c_long;
            (self.xlib.XSendEvent)(
                self.display,
                root,
                0,
                defines::SubstructureNotifyMask | defines::SubstructureRedirectMask,
                (&raw mut event).cast::<defines::XEvent>(),
            );
            (self.xlib.XFlush)(self.display);
        }
        WindowMenu::Shown
    }

    /// Sync WM-driven `_NET_WM_STATE` changes as `WindowStateSource::Os` so `sync_window_state` does not echo them.
    fn handle_property_notify(&mut self, ev: &defines::XPropertyEvent) -> ProcessEventResult {
        let atoms = *self.net_wm_state_atoms.get_or_insert_with(|| {
            let intern = |name: &[u8]| -> Atom {
                unsafe { (self.xlib.XInternAtom)(self.display, name.as_ptr().cast(), 0) }
            };
            [
                intern(b"_NET_WM_STATE\0"),
                intern(b"_NET_WM_STATE_MAXIMIZED_VERT\0"),
                intern(b"_NET_WM_STATE_MAXIMIZED_HORZ\0"),
                intern(b"_NET_WM_STATE_FULLSCREEN\0"),
                intern(b"_NET_WM_STATE_HIDDEN\0"),
            ]
        });
        let wm_state = atoms[0];
        // The cheap rejection, and the reason the atoms are cached: almost
        // every PropertyNotify is about something else.
        if wm_state == 0 || ev.atom != wm_state {
            return ProcessEventResult::DoNothing;
        }

        let (max_v, max_h, full, hidden) = {
            let wanted: [Atom; 4] = [atoms[1], atoms[2], atoms[3], atoms[4]];
            let mut found = [false; 4];
            unsafe {
                let mut actual_type: Atom = 0;
                let mut actual_format: c_int = 0;
                let mut nitems: c_ulong = 0;
                let mut bytes_after: c_ulong = 0;
                let mut data: *mut u8 = std::ptr::null_mut();
                let status = (self.xlib.XGetWindowProperty)(
                    self.display,
                    self.window,
                    wm_state,
                    0,
                    1024,
                    0,
                    defines::AnyPropertyType,
                    &mut actual_type,
                    &mut actual_format,
                    &mut nitems,
                    &mut bytes_after,
                    &mut data,
                );
                if status == 0 && !data.is_null() {
                    // format 32 comes back as an array of C `long`, upper bytes
                    // padded — reading it as u32 is the classic 64-bit trap.
                    if actual_format == 32 {
                        let atoms = std::slice::from_raw_parts(
                            data.cast::<std::os::raw::c_long>(),
                            nitems as usize,
                        );
                        for a in atoms {
                            for (i, w) in wanted.iter().enumerate() {
                                if *w != 0 && *a as Atom == *w {
                                    found[i] = true;
                                }
                            }
                        }
                    }
                    (self.xlib.XFree)(data.cast());
                }
            }
            (found[0], found[1], found[2], found[3])
        };

        let frame = window_frame_from_net_wm_state(max_v, max_h, full, hidden);
        if self.common.current_window_state().flags.frame == frame {
            return ProcessEventResult::DoNothing;
        }

        log_debug!(
            LogCategory::Window,
            "[X11] _NET_WM_STATE -> {:?} (was {:?}) — WM-driven, adopting",
            frame,
            self.common.current_window_state().flags.frame
        );
        self.common
            .snapshot_window_state_baseline("x11.property_notify");
        self.common.update_window_state(
            crate::desktop::shell2::common::event::WindowStateSource::Os,
            |ws| ws.flags.frame = frame,
        );
        ProcessEventResult::DoNothing
    }

    fn sync_window_state(&mut self) {
        use std::ffi::CString;

        // Diff against the OS-sync baseline so WM-reported geometry is not echoed back.
        let Some((previous, current)) = self.common.take_os_sync_diff() else {
            return; // first frame: skip sync
        };

        // Re-apply Motif decoration hints if decorations changed at runtime.
        if previous.flags.decorations != current.flags.decorations {
            unsafe {
                apply_motif_wm_hints(
                    &self.xlib,
                    self.display,
                    self.window,
                    current.flags.decorations,
                );
            }
        }

        // Title changed?
        if previous.title != current.title {
            self.publish_window_title(current.title.as_str());
        }

        // Size changed?
        if previous.size.dimensions != current.size.dimensions {
            // Programmatic (user-state) resize: dimensions are logical,
            // XResizeWindow takes physical px.
            let phys = current.size.get_physical_size();
            unsafe {
                (self.xlib.XResizeWindow)(
                    self.display,
                    self.window,
                    phys.width.max(1),
                    phys.height.max(1),
                );
            }
        }

        // Position changed?
        if previous.position != current.position {
            match current.position {
                azul_core::window::WindowPosition::Initialized(pos) => unsafe {
                    (self.xlib.XMoveWindow)(self.display, self.window, pos.x, pos.y);
                },
                // A popup's offset from its parent changed (a
                // `<transient-window>` following its anchor, or its tear-off
                // drag): re-place it against the parent's live position.
                azul_core::window::WindowPosition::RelativeToParentWindow(offset) => {
                    if let Some((px, py)) = Self::resolve_parent_origin(self.parent_window_id) {
                        unsafe {
                            (self.xlib.XMoveWindow)(
                                self.display,
                                self.window,
                                px + offset.x,
                                py + offset.y,
                            );
                            (self.xlib.XFlush)(self.display);
                        }
                    }
                }
                // Uninitialized lets the WM decide.
                azul_core::window::WindowPosition::Uninitialized => {}
            }
        }

        // Visibility changed?
        if previous.flags.is_visible != current.flags.is_visible {
            unsafe {
                if current.flags.is_visible {
                    (self.xlib.XMapWindow)(self.display, self.window);
                } else {
                    (self.xlib.XUnmapWindow)(self.display, self.window);
                }
            }
        }

        // Window frame state changed? (Minimize/Maximize/Normal)
        if previous.flags.frame != current.flags.frame {
            use azul_core::window::WindowFrame;
            match current.flags.frame {
                WindowFrame::Minimized => unsafe {
                    self.send_wm_iconify();
                },
                WindowFrame::Maximized => unsafe {
                    self.send_wm_state_change(
                        1,
                        b"_NET_WM_STATE_MAXIMIZED_VERT\0",
                        Some(b"_NET_WM_STATE_MAXIMIZED_HORZ\0"),
                    );
                },
                WindowFrame::Normal => unsafe {
                    if previous.flags.frame == WindowFrame::Maximized {
                        self.send_wm_state_change(
                            0,
                            b"_NET_WM_STATE_MAXIMIZED_VERT\0",
                            Some(b"_NET_WM_STATE_MAXIMIZED_HORZ\0"),
                        );
                    }
                    if previous.flags.frame == WindowFrame::Fullscreen {
                        self.send_wm_state_change(0, b"_NET_WM_STATE_FULLSCREEN\0", None);
                    }
                    if previous.flags.frame == WindowFrame::Minimized {
                        (self.xlib.XMapWindow)(self.display, self.window);
                    }
                },
                WindowFrame::Fullscreen => unsafe {
                    if previous.flags.frame == WindowFrame::Maximized {
                        self.send_wm_state_change(
                            0,
                            b"_NET_WM_STATE_MAXIMIZED_VERT\0",
                            Some(b"_NET_WM_STATE_MAXIMIZED_HORZ\0"),
                        );
                    }
                    self.send_wm_state_change(1, b"_NET_WM_STATE_FULLSCREEN\0", None);
                },
            }
        }

        // Always-on-top changed?
        if previous.flags.is_always_on_top != current.flags.is_always_on_top {
            let action = if current.flags.is_always_on_top { 1 } else { 0 };
            unsafe {
                self.send_wm_state_change(action, b"_NET_WM_STATE_ABOVE\0", None);
            }
        }

        // Background material changed? (transparency/blur effects)
        if previous.flags.background_material != current.flags.background_material {
            self.apply_background_material(current.flags.background_material);
        }

        // Check window flags for is_top_level
        if previous.flags.is_top_level != current.flags.is_top_level {
            self.set_is_top_level(current.flags.is_top_level);
        }

        // Check window flags for prevent_system_sleep
        if previous.flags.prevent_system_sleep != current.flags.prevent_system_sleep {
            self.set_prevent_system_sleep(current.flags.prevent_system_sleep);
        }

        // Flush X11 commands
        unsafe {
            (self.xlib.XFlush)(self.display);
        }
    }

    /// Apply window background material (32-bit ARGB clear-color transparency or `_NET_WM_WINDOW_OPACITY`).
    ///
    /// Uses ~88% opacity as a fallback blur hint since X11 has no standard blur protocol.
    fn apply_background_material(&mut self, material: azul_core::window::WindowBackgroundMaterial) {
        use azul_core::window::WindowBackgroundMaterial;

        if self.has_argb_visual {
            // ARGB visual mode: background transparency is handled by the OpenGL clear color
            // The actual transparency is achieved when rendering clears with alpha=0
            // Here we just log the state - the actual glClearColor call happens in the renderer
            match material {
                WindowBackgroundMaterial::Opaque => {
                    log_debug!(
                        LogCategory::Platform,
                        "[X11/ARGB] Background material: Opaque (renderer should use alpha=1.0)"
                    );
                }
                WindowBackgroundMaterial::Transparent => {
                    log_debug!(
                        LogCategory::Platform,
                        "[X11/ARGB] Background material: Transparent (renderer should use \
                         alpha=0.0)"
                    );
                }
                _ => {
                    // For blur types, we could potentially set a hint opacity too
                    log_debug!(
                        LogCategory::Platform,
                        "[X11/ARGB] Background material: {:?} (semi-transparent, renderer uses \
                         alpha<1.0)",
                        material
                    );
                }
            }
            // Note: We don't set _NET_WM_WINDOW_OPACITY here because that would
            // make the entire window (including content) transparent, which defeats
            // the purpose of ARGB visual transparency.
            return;
        }

        // Non-ARGB mode: Use _NET_WM_WINDOW_OPACITY for whole-window transparency
        // Map material to opacity value (32-bit cardinal, 0xFFFFFFFF = fully opaque)
        let opacity: u32 = match material {
            WindowBackgroundMaterial::Opaque => 0xFFFFFFFF,
            WindowBackgroundMaterial::Transparent => 0x00000000,
            // ~88% opaque for blur/translucent types (compositor-dependent blur)
            WindowBackgroundMaterial::Sidebar
            | WindowBackgroundMaterial::Menu
            | WindowBackgroundMaterial::HUD
            | WindowBackgroundMaterial::Titlebar
            | WindowBackgroundMaterial::MicaAlt => 0xE0000000,
        };

        unsafe {
            // Get the _NET_WM_WINDOW_OPACITY atom
            let opacity_atom = (self.xlib.XInternAtom)(
                self.display,
                b"_NET_WM_WINDOW_OPACITY\0".as_ptr() as *const c_char,
                0, // create if doesn't exist
            );

            let cardinal_atom =
                (self.xlib.XInternAtom)(self.display, b"CARDINAL\0".as_ptr() as *const c_char, 0);

            // Set the opacity property
            (self.xlib.XChangeProperty)(
                self.display,
                self.window,
                opacity_atom,
                cardinal_atom,
                32, // format (32-bit)
                0,  // PropModeReplace
                &opacity as *const u32 as *const u8,
                1, // nelements
            );

            log_debug!(
                LogCategory::Platform,
                "[X11/Opacity] Applied background material {:?} (whole-window opacity: 0x{:08X})",
                material,
                opacity
            );
        }
    }

    /// Set the mouse cursor for this window
    fn set_cursor(&mut self, cursor_type: azul_core::window::MouseCursorType) {
        use defines::*;

        // Map MouseCursorType to X11 cursor constants
        let cursor_id = match cursor_type {
            azul_core::window::MouseCursorType::Default
            | azul_core::window::MouseCursorType::Arrow => XC_left_ptr,
            azul_core::window::MouseCursorType::Crosshair => XC_crosshair,
            azul_core::window::MouseCursorType::Hand => XC_hand2,
            azul_core::window::MouseCursorType::Move => XC_fleur,
            azul_core::window::MouseCursorType::Text => XC_xterm,
            azul_core::window::MouseCursorType::Wait => XC_watch,
            azul_core::window::MouseCursorType::Progress => XC_watch,
            azul_core::window::MouseCursorType::NotAllowed => XC_X_cursor,
            azul_core::window::MouseCursorType::EResize => XC_right_side,
            azul_core::window::MouseCursorType::NResize => XC_top_side,
            azul_core::window::MouseCursorType::NeResize => XC_top_right_corner,
            azul_core::window::MouseCursorType::NwResize => XC_top_left_corner,
            azul_core::window::MouseCursorType::SResize => XC_bottom_side,
            azul_core::window::MouseCursorType::SeResize => XC_bottom_right_corner,
            azul_core::window::MouseCursorType::SwResize => XC_bottom_left_corner,
            azul_core::window::MouseCursorType::WResize => XC_left_side,
            azul_core::window::MouseCursorType::EwResize => XC_sb_h_double_arrow,
            azul_core::window::MouseCursorType::NsResize => XC_sb_v_double_arrow,
            azul_core::window::MouseCursorType::NeswResize => XC_sizing,
            azul_core::window::MouseCursorType::NwseResize => XC_sizing,
            azul_core::window::MouseCursorType::ColResize => XC_sb_h_double_arrow,
            azul_core::window::MouseCursorType::RowResize => XC_sb_v_double_arrow,
            // Additional cursor types that may not have exact X11 equivalents
            azul_core::window::MouseCursorType::Help => XC_left_ptr, // No help cursor in X11
            azul_core::window::MouseCursorType::ContextMenu => XC_left_ptr,
            azul_core::window::MouseCursorType::Cell => XC_crosshair,
            azul_core::window::MouseCursorType::VerticalText => XC_xterm,
            azul_core::window::MouseCursorType::Alias => XC_hand2,
            azul_core::window::MouseCursorType::Copy => XC_hand2,
            azul_core::window::MouseCursorType::NoDrop => XC_X_cursor,
            azul_core::window::MouseCursorType::Grab => XC_hand2,
            azul_core::window::MouseCursorType::Grabbing => XC_fleur,
            azul_core::window::MouseCursorType::AllScroll => XC_fleur,
            azul_core::window::MouseCursorType::ZoomIn => XC_left_ptr,
            azul_core::window::MouseCursorType::ZoomOut => XC_left_ptr,
        };

        unsafe {
            let cursor = (self.xlib.XCreateFontCursor)(self.display, cursor_id);
            (self.xlib.XDefineCursor)(self.display, self.window, cursor);
            (self.xlib.XFreeCursor)(self.display, cursor);
        }
    }
}

// PlatformWindow Trait Implementation

impl PlatformWindow for X11Window {
    fn capture_screen_for_eyedropper(&mut self) -> Option<crate::desktop::eyedropper::Screenshot> {
        crate::desktop::eyedropper::x11::capture(self)
    }

    /// WPE WebKit, composited (`linux::webview`), made at the first call.
    fn webview_backend(
        &mut self,
    ) -> Option<&mut dyn crate::desktop::shell2::common::webview::WebViewBackend> {
        let scale = self
            .common
            .current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get();
        let views = self
            .webviews
            .get_or_insert_with(|| {
                super::webview::WpeWebViews::new(
                    scale,
                    &self.resources.app_shared.settings().platform,
                )
            });
        views.set_scale(scale);
        Some(views as &mut dyn crate::desktop::shell2::common::webview::WebViewBackend)
    }

    /// Run the event pass on an override-redirect popup that received forwarded keys from its parent.
    fn deliver_forwarded_keys(&mut self) {
        let own = self.window as u64;
        for wid in super::registry::get_all_window_ids() {
            if wid == own {
                continue;
            }
            let Some(wptr) = (unsafe { super::registry::get_window(wid) }) else {
                continue;
            };
            if let super::LinuxWindow::X11(popup) = unsafe { &mut *wptr } {
                if crate::desktop::shell2::common::transient::has_forwarded_keys(
                    popup.common.current_window_state(),
                ) {
                    let r = popup.process_window_events(0);
                    popup.apply_event_result(r);
                }
            }
        }
    }

    /// XShape: the bounding (drawn) and input shapes both follow the frame's
    /// alpha. Rects arrive y-then-x sorted and non-overlapping (`YXBanded`).
    fn apply_window_shape(&mut self, rects: &[azul_layout::cpurender::ShapeRect]) {
        use defines::{ShapeBounding, ShapeInput, ShapeSet, XRectangle, YXBanded};
        if !self.xext_probed {
            self.xext_probed = true;
            self.xext = match dlopen::Xext::new() {
                Ok(x) => Some(x),
                Err(e) => {
                    crate::plog_warn!(
                        "[X11] libXext could not be loaded ({:?}) - shaped windows stay \
                         rectangular",
                        e
                    );
                    None
                }
            };
        }
        let Some(xext) = self.xext.clone() else {
            return;
        };
        let mut xrects: Vec<XRectangle> = rects
            .iter()
            .map(|r| XRectangle {
                x: r.x.min(i16::MAX as u32) as i16,
                y: r.y.min(i16::MAX as u32) as i16,
                width: r.width.min(u16::MAX as u32) as u16,
                height: r.height.min(u16::MAX as u32) as u16,
            })
            .collect();
        if xrects.is_empty() {
            return;
        }
        unsafe {
            let (mut ev, mut err) = (0, 0);
            if (xext.XShapeQueryExtension)(self.display, &mut ev, &mut err) == 0 {
                return;
            }
            let n = xrects.len().min(c_int::MAX as usize) as c_int;
            for kind in [ShapeBounding, ShapeInput] {
                (xext.XShapeCombineRectangles)(
                    self.display,
                    self.window,
                    kind,
                    0,
                    0,
                    xrects.as_mut_ptr(),
                    n,
                    ShapeSet,
                    YXBanded,
                );
            }
            (self.xlib.XFlush)(self.display);
        }
    }

    fn regenerate_layout_once(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // The single pass. The bounded lifecycle loop lives in the trait
        // default `regenerate_layout`, which is what frame paths call.
        self.regenerate_layout_inner()
    }

    impl_platform_window_getters!(common);

    fn get_raw_window_handle(&self) -> RawWindowHandle {
        RawWindowHandle::Xlib(XlibHandle {
            window: self.window as u64,
            display: self.display as *mut c_void,
        })
    }

    fn prepare_callback_invocation(&mut self) -> event::InvokeSingleCallbackBorrows {
        let borrows = self.common.layout_borrows();

        event::InvokeSingleCallbackBorrows {
            layout_window: borrows
                .layout_window
                .expect("Layout window must exist for callback invocation"),
            window_handle: RawWindowHandle::Xlib(XlibHandle {
                window: self.window as u64,
                display: self.display as *mut c_void,
            }),
            gl_context_ptr: borrows.gl_context_ptr,
            fc_cache_clone: (**borrows.fc_cache).clone(),
            system_style: borrows.system_style.clone(),
            previous_window_state: borrows.previous_window_state,
            current_window_state: borrows.current_window_state,
            renderer_resources: borrows.renderer_resources,
        }
    }

    // Timer Management (X11 Implementation - uses timerfd for native OS timer support)

    fn flush_a11y_tree_update(&mut self) {
        // Flush incremental accessibility tree updates parked by the event pass.
        #[cfg(feature = "a11y")]
        {
            let pending = self
                .common
                .layout_window
                .as_mut()
                .and_then(|lw| lw.a11y_manager.take_pending());
            if let Some(update) = pending {
                self.accessibility_adapter.update_tree(update);
            }
        }
    }

    fn start_timer(&mut self, timer_id: usize, timer: azul_layout::timer::Timer) {
        let interval_ms = timer.tick_millis();
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .insert(azul_core::task::TimerId { id: timer_id }, timer);
        }
        super::timer::start_timerfd(&mut self.timer_fds, timer_id, interval_ms, "X11");
    }

    fn stop_timer(&mut self, timer_id: usize) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .remove(&azul_core::task::TimerId { id: timer_id });
        }
        super::timer::stop_timerfd(&mut self.timer_fds, timer_id, "X11");
    }

    // Thread Management (X11 Implementation - Stored in LayoutWindow)

    fn start_thread_poll_timer(&mut self) {
        // No timer, and no request: the loop polls on a 16 ms tick for as long as `layout_window.threads` is not
        // empty and reads that at every turn (the `has_threads` of its `poll` timeout), so the thread this
        // follows is polled from the next turn on. This used to mark the DOM for regeneration "to start
        // checking": the app's whole `layout()` and a whole solve, for the first thread of every start that has
        // one (a map's tile fetches and a camera's capture thread are started by the AfterMount of the page's
        // widgets), a second full layout right after the first picture (E76).
    }

    fn stop_thread_poll_timer(&mut self) {
        // No-op for X11 - thread checking stops automatically when
        // layout_window.threads becomes empty
    }

    fn add_threads(
        &mut self,
        threads: std::collections::BTreeMap<azul_core::task::ThreadId, azul_layout::thread::Thread>,
    ) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            for (thread_id, thread) in threads {
                layout_window.threads.insert(thread_id, thread);
            }
        }
        // No request for a rebuild: the loop polls threads while there are any (see `start_thread_poll_timer`).
    }

    fn remove_threads(
        &mut self,
        thread_ids: &std::collections::BTreeSet<azul_core::task::ThreadId>,
    ) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            for thread_id in thread_ids {
                drop(layout_window.remove_thread(thread_id));
            }
        }
    }

    fn request_regeneration_all_windows(&mut self) {
        for wid in super::registry::get_all_window_ids() {
            if wid == self.window as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::X11(w) = unsafe { &mut *wptr } {
                    w.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    w.request_redraw();
                }
            }
        }
    }

    fn adopt_app_mode_in_other_windows(&mut self) {
        // The same registry walk as above; each window adopts the app's
        // mode through its own trigger (restyle, or a rebuild where its
        // `layout()` read the mode).
        for wid in super::registry::get_all_window_ids() {
            if wid == self.window as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::X11(w) = unsafe { &mut *wptr } {
                    if w.adopt_app_mode() {
                        w.request_redraw();
                    }
                }
            }
        }
    }

    fn adopt_app_light_in_other_windows(&mut self) {
        for wid in super::registry::get_all_window_ids() {
            if wid == self.window as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::X11(w) = unsafe { &mut *wptr } {
                    let changed = w
                        .common
                        .layout_window
                        .as_mut()
                        .is_some_and(azul_layout::window::LayoutWindow::adopt_app_light);
                    if changed {
                        w.request_redraw();
                    }
                }
            }
        }
    }

    fn queue_window_create(&mut self, options: azul_layout::window_state::WindowCreateOptions) {
        self.pending_window_creates.push(options);
    }

    // Menu Display

    fn show_menu_from_callback(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: azul_core::geom::LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        // Check if native menus are enabled (GNOME menus on Linux)
        if self
            .common
            .current_window_state()
            .flags
            .use_native_context_menus
        {
            // TODO: Show GNOME native menu via DBus
            log_debug!(
                LogCategory::Window,
                "[X11] Native GNOME menu at ({}, {}) - not yet implemented, using fallback",
                position.x,
                position.y
            );
            self.show_fallback_menu(menu, position, anchor);
        } else {
            // Show fallback DOM-based menu
            self.show_fallback_menu(menu, position, anchor);
        }
    }

    // Tooltip Methods (X11 Implementation)

    fn show_tooltip_window(&mut self, tip: &azul_layout::tooltip::TooltipView) {
        self.show_tooltip(tip);
    }

    fn fade_tooltip_window(&mut self, opacity: f32) {
        if let Some(tooltip) = self.tooltip.as_mut() {
            tooltip.set_opacity(opacity);
        }
    }

    fn hide_tooltip_window(&mut self) {
        self.hide_tooltip();
    }

    fn window_to_screen(&self) -> Option<azul_layout::placement::WindowToScreen> {
        Some(self.screen_mapping())
    }

    fn sync_window_state(&mut self) {
        X11Window::sync_window_state(self);
    }

    /// Forward interactive move to `X11Window::handle_begin_interactive_move`.
    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        X11Window::handle_begin_interactive_move(self)
    }

    fn show_window_menu(&mut self, at: LogicalPosition) -> WindowMenu {
        X11Window::show_window_menu(self, at)
    }
}

impl X11Window {
    /// Every live menu window of this app, as the registry knows it, for
    /// [`crate::desktop::menu::menus_to_dismiss`].
    fn menu_chain_links(&self) -> Vec<crate::desktop::menu::MenuChainLink> {
        let own = self.window as u64;
        // OUR OWN link comes from `self`, never from the registry: the
        // registry holds a raw pointer to this very window, and taking a
        // reference through it while `&mut self` is live would alias it.
        let mut links = alloc::vec![crate::desktop::menu::MenuChainLink {
            id: own,
            parent: self.parent_window_id,
            is_menu: self.common.current_window_state().flags.window_type
                == azul_core::window::WindowType::Menu,
        }];
        for wid in super::registry::get_all_window_ids() {
            if wid == own {
                continue;
            }
            let Some(wptr) = (unsafe { super::registry::get_window(wid) }) else {
                continue;
            };
            if let super::LinuxWindow::X11(w) = unsafe { &*wptr } {
                if !w.is_open {
                    continue;
                }
                links.push(crate::desktop::menu::MenuChainLink {
                    id: wid,
                    parent: w.parent_window_id,
                    is_menu: w.common.current_window_state().flags.window_type
                        == azul_core::window::WindowType::Menu,
                });
            }
        }
        links
    }

    /// Dismiss the entire menu chain if this window is a menu (e.g. after item activation).
    pub(super) fn dismiss_chain_if_menu(&mut self) {
        if self.common.current_window_state().flags.window_type
            == azul_core::window::WindowType::Menu
        {
            self.dismiss_menu_chain(self.window as u64);
        }
    }

    pub(super) fn dismiss_menu_chain(&mut self, from: u64) {
        let doomed = crate::desktop::menu::menus_to_dismiss(&self.menu_chain_links(), from);
        if doomed.is_empty() {
            return;
        }
        log_debug!(
            LogCategory::Window,
            "[X11] dismissing the menu chain reached from {:#x}: {} window(s)",
            from,
            doomed.len()
        );
        let own = self.window as u64;
        let mut close_self = false;
        for wid in doomed {
            if wid == own {
                // Last, and not through the registry: `self` is already
                // borrowed here, and `&mut *wptr` would alias it.
                close_self = true;
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::X11(menu) = unsafe { &mut *wptr } {
                    if menu.is_open {
                        menu.close();
                    }
                }
            }
        }
        if close_self && self.is_open {
            self.close();
        }
    }
}

impl X11Window {
    /// Show a fallback window-based menu at the given position
    fn show_fallback_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: azul_core::geom::LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        // `position` and `anchor` are this window's logical px; the menu is
        // placed in them and reaches the root window through the window's
        // mapping.
        let mut menu_options = crate::desktop::menu::show_menu(
            menu.clone(),
            self.common.system_style.clone(),
            Some(self.screen_mapping()),
            anchor,         // The node the menu was opened for (drives min-width)
            Some(position), // Position for menu
            None,           // No parent menu
            // Activated menu items dispatch in this window (see run_menu_picks).
            self.common.menu_picks.clone(),
        );
        // Parent the menu to this window to share the X display and position relative to it.
        menu_options.parent_window_id = self.window as u64;

        // Queue window creation request
        log_debug!(
            LogCategory::Window,
            "[X11] Queuing fallback menu window at ({}, {}) - will be created in event loop",
            position.x,
            position.y
        );

        self.pending_window_creates.push(menu_options);
    }
}

// Private helper methods for X11Window
impl X11Window {
    /// How this window's content lies on the screen: its top-left in root
    /// window (physical) pixels, the unit XRandR lists monitors in, and the
    /// window's DPI scale.
    pub(crate) fn screen_mapping(&self) -> azul_layout::placement::WindowToScreen {
        let (x, y) = self.root_origin_physical();
        azul_layout::placement::WindowToScreen::new(
            azul_layout::placement::ScreenPoint::new(x, y),
            self.hidpi(),
        )
    }

    /// Show `tip`, placed in this window's logical coordinates (X11 implementation)
    fn show_tooltip(&mut self, tip: &azul_layout::tooltip::TooltipView) {
        // Create tooltip window if needed
        if self.tooltip.is_none() {
            match tooltip::TooltipWindow::new(
                self.xlib.clone(),
                self.display,
            ) {
                Ok(tooltip_window) => {
                    self.tooltip = Some(tooltip_window);
                }
                Err(e) => {
                    log_error!(
                        LogCategory::Window,
                        "[X11] Failed to create tooltip window: {}",
                        e
                    );
                    return;
                }
            }
        }

        // Show tooltip
        let mapping = self.screen_mapping();
        let fonts = self.common.layout_window.as_ref().map(|lw| &lw.font_manager);
        if let (Some(tooltip), Some(fonts)) = (self.tooltip.as_mut(), fonts) {
            tooltip.set_opacity(tip.opacity);
            if let Err(e) = tooltip.show(tip, fonts, mapping) {
                log_error!(LogCategory::Window, "[X11] Failed to show tooltip: {}", e);
            }
        }
    }

    /// Hide the tooltip (X11 implementation)
    fn hide_tooltip(&mut self) {
        if let Some(tooltip) = self.tooltip.as_mut() {
            let _ = tooltip.hide();
        }
    }
}

impl Drop for X11Window {
    fn drop(&mut self) {
        self.drop_seat_keymaps();
        if !self.seat_xkb_context.is_null() {
            // Only ever created through libxkbcommon, so it is loaded.
            if let Some(xkb) = self.xkb.as_ref() {
                unsafe { (xkb.xkb_context_unref)(self.seat_xkb_context) };
            }
            self.seat_xkb_context = std::ptr::null_mut();
        }
        // Close all timerfd's
        if self.pace_fd >= 0 {
            unsafe { libc::close(self.pace_fd) };
            self.pace_fd = -1;
        }
        for (_timer_id, fd) in std::mem::take(&mut self.timer_fds) {
            unsafe {
                libc::close(fd);
            }
        }
        if self.frame_ready_wake_fd >= 0 {
            unsafe {
                libc::close(self.frame_ready_wake_fd);
            }
        }

        // Unregister from global registry before closing
        super::registry::unregister_window(self.window as u64);

        // Release graphics before destroying the X window and display.
        self.release_graphics();
        self.close();
    }
}

// IME Position Management

impl X11Window {
    /// Keep XIC input focus synced with `(window_focused && has_active_editing)`.
    pub fn sync_ime_focus_state(&mut self) {
        let want = self.common.current_window_state().window_focused
            && self
                .common
                .layout_window
                .as_ref()
                .is_some_and(|lw| lw.text_edit_manager.has_active_editing());
        if want != self.ime_ic_focused {
            if let Some(ime) = &self.ime_manager {
                ime.set_ic_focused(want);
            }
            self.ime_ic_focused = want;
        }
    }

    /// Sync XIC focus and IME spot position when window focus, editing node, or caret changes.
    pub(super) fn sync_ime_state(&mut self) {
        let key = {
            let lw = self.common.layout_window.as_ref();
            ImeSyncKey {
                window_focused: self.common.current_window_state().window_focused,
                editing_node: lw.and_then(|lw| {
                    let dom = lw.text_edit_manager.get_editing_dom_id()?;
                    let node = lw.text_edit_manager.get_editing_node_id()?;
                    Some((dom.inner, node.index()))
                }),
                cursor: lw.and_then(|lw| lw.text_edit_manager.get_primary_cursor()),
            }
        };

        // Cheap: diffs against `ime_ic_focused` internally.
        self.sync_ime_focus_state();

        if key != self.ime_sync_key {
            self.ime_sync_key = key;
            self.update_ime_position_from_cursor();
            self.sync_ime_position_to_os();
        }
    }

    /// Resync keyboard state from the server via `XQueryKeymap` (fallback if `KeymapNotify` is filtered).
    pub(super) fn resync_keyboard_state_from_server(&mut self) {
        let Some(query) = self.xlib.XQueryKeymap else {
            self.clear_keyboard_state();
            return;
        };
        let mut key_vector = [0 as c_char; 32];
        unsafe {
            (query)(self.display, key_vector.as_mut_ptr());
        }
        self.resync_keyboard_state_from_vector(&key_vector);
    }

    pub fn sync_ime_position_to_os(&self) {
        use azul_core::window::ImePosition;
        use defines::XPoint;

        if let ImePosition::Initialized(rect) = self.common.current_window_state().ime_position {
            // Convert logical ime_position to window-relative physical pixels.
            let scale = self.hidpi();
            // Use XIM if available (preferred over GTK)
            if let Some(ref ime_mgr) = self.ime_manager {
                let spot = XPoint {
                    x: (rect.origin.x * scale) as i16,
                    y: (rect.origin.y * scale) as i16,
                };

                // Wrap XNSpotLocation in XNPreeditAttributes as required by the XIM spec.
                unsafe {
                    let xic = ime_mgr.get_xic();
                    let nested = (self.xlib.XVaCreateNestedList)(
                        0,
                        defines::XN_SPOT_LOCATION.as_ptr() as *const c_char,
                        &spot as *const XPoint,
                        std::ptr::null::<i8>(),
                    );
                    if !nested.is_null() {
                        (self.xlib.XSetICValues)(
                            xic,
                            defines::XN_PREEDIT_ATTRIBUTES.as_ptr() as *const c_char,
                            nested,
                            std::ptr::null::<i8>(),
                        );
                        (self.xlib.XFree)(nested);
                    }
                }
                return;
            }

            // Fallback to GTK IM context if XIM not available (loaded now, the first time: see `gtk_im`)
            if let Some(fallback) = self
                .gtk_im
                .get_or_init(|| super::gtk_im::load(self.common.app.startup(), "X11"))
            {
                let gdk_rect = dlopen::GdkRectangle {
                    x: (rect.origin.x * scale) as i32,
                    y: (rect.origin.y * scale) as i32,
                    width: (rect.size.width * scale).ceil() as i32,
                    height: (rect.size.height * scale).ceil() as i32,
                };

                unsafe {
                    (fallback.gtk.gtk_im_context_set_cursor_location)(fallback.context, &gdk_rect);
                }
            }
        }
    }
}

impl X11Window {
    /// Iconify the window via `WM_CHANGE_STATE` (`IconicState`, ICCCM 4.1.4; `XUnmapWindow` withdraws it).
    unsafe fn send_wm_iconify(&self) {
        let screen = (self.xlib.XDefaultScreen)(self.display);
        let root = (self.xlib.XRootWindow)(self.display, screen);

        let mut event: defines::XClientMessageEvent = std::mem::zeroed();
        event.type_ = defines::ClientMessage;
        event.window = self.window;
        event.message_type = (self.xlib.XInternAtom)(
            self.display,
            b"WM_CHANGE_STATE\0".as_ptr() as *const c_char,
            0,
        );
        event.format = 32;
        event.data.l[0] = 3; // IconicState (ICCCM)

        (self.xlib.XSendEvent)(
            self.display,
            root,
            0,
            defines::SubstructureNotifyMask | defines::SubstructureRedirectMask,
            &mut event as *mut _ as *mut defines::XEvent,
        );
    }

    unsafe fn send_wm_state_change(
        &self,
        action: std::os::raw::c_long,
        atom1_name: &[u8],
        atom2_name: Option<&[u8]>,
    ) {
        let screen = (self.xlib.XDefaultScreen)(self.display);
        let root = (self.xlib.XRootWindow)(self.display, screen);

        let mut event: defines::XClientMessageEvent = std::mem::zeroed();
        event.type_ = defines::ClientMessage;
        event.window = self.window;
        event.message_type = (self.xlib.XInternAtom)(
            self.display,
            b"_NET_WM_STATE\0".as_ptr() as *const c_char,
            0,
        );
        event.format = 32;
        event.data.l[0] = action;
        event.data.l[1] =
            (self.xlib.XInternAtom)(self.display, atom1_name.as_ptr() as *const c_char, 0)
                as std::os::raw::c_long;
        if let Some(a2) = atom2_name {
            event.data.l[2] = (self.xlib.XInternAtom)(self.display, a2.as_ptr() as *const c_char, 0)
                as std::os::raw::c_long;
        }
        event.data.l[3] = 1;

        (self.xlib.XSendEvent)(
            self.display,
            root,
            0,
            defines::SubstructureNotifyMask | defines::SubstructureRedirectMask,
            &mut event as *mut _ as *mut defines::XEvent,
        );
    }

    /// Return and cache the WM's `_NET_SUPPORTED` atom list from the root window.
    fn net_supported(&mut self) -> &[std::os::raw::c_ulong] {
        if self.net_supported_cache.is_none() {
            let mut list: Vec<std::os::raw::c_ulong> = Vec::new();
            unsafe {
                let screen = (self.xlib.XDefaultScreen)(self.display);
                let root = (self.xlib.XRootWindow)(self.display, screen);
                let net_supported = (self.xlib.XInternAtom)(
                    self.display,
                    b"_NET_SUPPORTED\0".as_ptr() as *const c_char,
                    0,
                );
                if net_supported != 0 {
                    let mut actual_type: Atom = 0;
                    let mut actual_format: c_int = 0;
                    let mut nitems: c_ulong = 0;
                    let mut bytes_after: c_ulong = 0;
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let status = (self.xlib.XGetWindowProperty)(
                        self.display,
                        root,
                        net_supported,
                        0,
                        4096,
                        0,
                        defines::AnyPropertyType,
                        &mut actual_type,
                        &mut actual_format,
                        &mut nitems,
                        &mut bytes_after,
                        &mut data,
                    );
                    if status == 0 && !data.is_null() {
                        // format 32 comes back as an array of C `long`, upper
                        // bytes padded - reading it as u32 is the classic
                        // 64-bit trap (same note as the _NET_WM_STATE reader).
                        if actual_format == 32 {
                            let atoms = std::slice::from_raw_parts(
                                data.cast::<std::os::raw::c_long>(),
                                nitems as usize,
                            );
                            list.extend(atoms.iter().map(|a| *a as std::os::raw::c_ulong));
                        }
                        (self.xlib.XFree)(data.cast());
                    }
                }
            }
            log_debug!(
                LogCategory::Window,
                "[X11] _NET_SUPPORTED: {} atoms advertised by the WM",
                list.len()
            );
            self.net_supported_cache = Some(list);
        }
        self.net_supported_cache.as_deref().unwrap_or(&[])
    }

    /// Hand an interactive drag/resize to the WM; returns `false` if unsupported (keeping our grab).
    pub(super) fn begin_net_wm_moveresize(
        &mut self,
        x_root: std::os::raw::c_long,
        y_root: std::os::raw::c_long,
        direction: std::os::raw::c_long,
    ) -> bool {
        let moveresize_atom = unsafe {
            (self.xlib.XInternAtom)(
                self.display,
                b"_NET_WM_MOVERESIZE\0".as_ptr() as *const c_char,
                0,
            )
        };
        // Probe _NET_SUPPORTED before releasing our grab or clearing button state.
        if moveresize_handoff(self.net_supported(), moveresize_atom)
            == MoveResizeHandoff::Unsupported
        {
            log_warn!(
                LogCategory::Window,
                "[X11] the WM does not advertise _NET_WM_MOVERESIZE - keeping the pointer grab \
                 instead of handing over a drag nobody will take"
            );
            return false;
        }

        unsafe {
            (self.xlib.XUngrabPointer)(self.display, 0 /* CurrentTime */);

            let screen = (self.xlib.XDefaultScreen)(self.display);
            let root = (self.xlib.XRootWindow)(self.display, screen);

            let mut event: defines::XClientMessageEvent = std::mem::zeroed();
            event.type_ = defines::ClientMessage;
            event.window = self.window;
            event.message_type = moveresize_atom;
            event.format = 32;
            event.data.l[0] = x_root;
            event.data.l[1] = y_root;
            event.data.l[2] = direction;
            event.data.l[3] = 1; // button 1
            event.data.l[4] = 1; // source: normal application

            (self.xlib.XSendEvent)(
                self.display,
                root,
                0,
                defines::SubstructureNotifyMask | defines::SubstructureRedirectMask,
                &mut event as *mut _ as *mut defines::XEvent,
            );
            (self.xlib.XFlush)(self.display);
        }
        true
    }

    /// Run expired timers, thread callbacks, and theme updates; mark redraw if any caused visual changes.
    fn check_timers_and_threads(&mut self) {
        use super::super::common::event::PlatformWindow;
        // Mark redraw without a synthetic Expose because the loop's render gate runs right after.
        if self.process_timers_and_threads() {
            self.needs_redraw.raise();
        }

        // Adopt runtime light/dark theme changes signaled by the D-Bus watcher thread's eventfd.
        if let Some(new_style) = super::system_style::adopt_observed_theme(&mut self.common) {
            let _ = self.process_window_events(0);
            // Reload theme icons before relayout so the new palette matches the updated icons.
            super::system_icons::refresh_system_icons(
                &self.resources.icon_provider,
                &new_style,
                &self.resources.app_shared.settings().platform,
            );
            // Full rebuild or restyle, decided from what the app's `layout()`
            // declared it reads — see `PlatformWindow::adopt_system_style`.
            if self.adopt_system_style(new_style) {
                // The adoption raised the notice: the pass that tells the window's
                // `SystemStyleChanged` listeners (the one above ran before it).
                let _ = self.process_window_events(0);
            }
            self.needs_redraw.raise();
        }

        // The desktop's accessibility settings (the text size, the contrast, the motion ...): what the watcher
        // thread found since the last turn. The adoption restyles, and the pass tells the window's listeners.
        if let Some(reported) = self.preference_watcher.newest() {
            if self.adopt_reported_preferences_and_tell(reported.preferences).is_some() {
                self.needs_redraw.raise();
            }
            // Another accent or selection colour, or the answer that was not there at the start.
            match reported.palette {
                super::system_style::PaletteNews::Same => {}
                super::system_style::PaletteNews::Moved(style) => {
                    let style = super::system_style::in_the_language_of(&self.common, *style);
                    self.snapshot_window_state_baseline("linux.palette_moved");
                    if self.adopt_system_style(style) {
                        let _ = self.process_window_events(0); // drop: the window is drawn again below in any case
                        self.needs_redraw.raise();
                    }
                }
            }
        }
    }

    /// Set the window to always be on top (X11 implementation using _NET_WM_STATE_ABOVE)
    fn set_is_top_level(&mut self, is_top_level: bool) {
        // Update _NET_WM_STATE via ClientMessage to root (mapped changes must use messages and format=32 uses c_long).
        unsafe {
            self.send_wm_state_change(
                if is_top_level { 1 } else { 0 },
                b"_NET_WM_STATE_ABOVE\0",
                None,
            );
            (self.xlib.XFlush)(self.display);
        }
    }

    /// Prevent the system from sleeping (X11 implementation using D-Bus ScreenSaver inhibit)
    fn set_prevent_system_sleep(&mut self, prevent: bool) {
        use std::ffi::CString;

        use super::dbus;

        if prevent {
            // Already inhibited?
            if self.screensaver_inhibit_cookie.is_some() {
                return;
            }

            // Get shared D-Bus library (loaded once, shared across all windows)
            let dbus_lib = match super::gnome_menu::get_shared_dbus_lib() {
                Some(lib) => lib,
                None => {
                    log_warn!(LogCategory::Platform, "[X11] Failed to load D-Bus library");
                    log_warn!(
                        LogCategory::Platform,
                        "[X11] System sleep prevention not available"
                    );
                    return;
                }
            };

            // Connect to session bus if not already connected
            if self.dbus_connection.is_none() {
                unsafe {
                    let mut error: dbus::DBusError = std::mem::zeroed();
                    (dbus_lib.dbus_error_init)(&mut error);

                    let conn = (dbus_lib.dbus_bus_get)(dbus::DBUS_BUS_SESSION, &mut error);
                    if (dbus_lib.dbus_error_is_set)(&error) != 0 {
                        log_error!(
                            LogCategory::Platform,
                            "[X11] Failed to connect to D-Bus session bus"
                        );
                        (dbus_lib.dbus_error_free)(&mut error);
                        return;
                    }

                    self.dbus_connection = Some(conn);
                }
            }

            let conn = match self.dbus_connection {
                Some(c) => c,
                None => return,
            };

            unsafe {
                // Create method call: org.freedesktop.ScreenSaver.Inhibit(app_name, reason)
                let destination = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let path = CString::new("/org/freedesktop/ScreenSaver").unwrap();
                let interface = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let method = CString::new("Inhibit").unwrap();

                let msg = (dbus_lib.dbus_message_new_method_call)(
                    destination.as_ptr(),
                    path.as_ptr(),
                    interface.as_ptr(),
                    method.as_ptr(),
                );

                if msg.is_null() {
                    log_error!(
                        LogCategory::Platform,
                        "[X11] Failed to create D-Bus method call"
                    );
                    return;
                }

                // Append arguments: app_name (string), reason (string)
                let app_name = CString::new("Azul GUI Application").unwrap();
                let reason = CString::new("Video playback or presentation mode").unwrap();

                let mut iter: dbus::DBusMessageIter = std::mem::zeroed();
                (dbus_lib.dbus_message_iter_init_append)(msg, &mut iter);

                let app_name_ptr = app_name.as_ptr();
                (dbus_lib.dbus_message_iter_append_basic)(
                    &mut iter,
                    dbus::DBUS_TYPE_STRING,
                    &app_name_ptr as *const _ as *const c_void,
                );

                let reason_ptr = reason.as_ptr();
                (dbus_lib.dbus_message_iter_append_basic)(
                    &mut iter,
                    dbus::DBUS_TYPE_STRING,
                    &reason_ptr as *const _ as *const c_void,
                );

                // Send with reply and wait for cookie
                let mut error: dbus::DBusError = std::mem::zeroed();
                (dbus_lib.dbus_error_init)(&mut error);

                let reply = (dbus_lib.dbus_connection_send_with_reply_and_block)(
                    conn, msg, -1, // default timeout
                    &mut error,
                );

                (dbus_lib.dbus_message_unref)(msg);

                if (dbus_lib.dbus_error_is_set)(&error) != 0 {
                    log_error!(
                        LogCategory::Platform,
                        "[X11] D-Bus ScreenSaver.Inhibit failed"
                    );
                    (dbus_lib.dbus_error_free)(&mut error);
                    return;
                }

                if reply.is_null() {
                    log_error!(
                        LogCategory::Platform,
                        "[X11] D-Bus ScreenSaver.Inhibit returned no reply"
                    );
                    return;
                }

                // Parse reply to get the cookie (uint32)
                let mut reply_iter: dbus::DBusMessageIter = std::mem::zeroed();
                if (dbus_lib.dbus_message_iter_init)(reply, &mut reply_iter) == 0 {
                    log_error!(LogCategory::Platform, "[X11] D-Bus reply has no arguments");
                    (dbus_lib.dbus_message_unref)(reply);
                    return;
                }

                let arg_type = (dbus_lib.dbus_message_iter_get_arg_type)(&mut reply_iter);
                if arg_type != dbus::DBUS_TYPE_UINT32 {
                    log_error!(
                        LogCategory::Platform,
                        "[X11] D-Bus reply has wrong type: expected uint32"
                    );
                    (dbus_lib.dbus_message_unref)(reply);
                    return;
                }

                let mut cookie: u32 = 0;
                (dbus_lib.dbus_message_iter_get_basic)(
                    &mut reply_iter,
                    &mut cookie as *mut _ as *mut c_void,
                );

                self.screensaver_inhibit_cookie = Some(cookie);
                (dbus_lib.dbus_message_unref)(reply);

                log_info!(
                    LogCategory::Platform,
                    "[X11] System sleep prevented (cookie: {})",
                    cookie
                );
            }
        } else {
            // Remove inhibit
            let cookie = match self.screensaver_inhibit_cookie.take() {
                Some(c) => c,
                None => return, // Not inhibited
            };

            let conn = match self.dbus_connection {
                Some(c) => c,
                None => return,
            };

            // Get shared D-Bus library
            let dbus_lib = match super::gnome_menu::get_shared_dbus_lib() {
                Some(lib) => lib,
                None => {
                    log_warn!(LogCategory::Platform, "[X11] Failed to load D-Bus library");
                    return;
                }
            };

            unsafe {
                // Create method call: org.freedesktop.ScreenSaver.UnInhibit(cookie)
                let destination = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let path = CString::new("/org/freedesktop/ScreenSaver").unwrap();
                let interface = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let method = CString::new("UnInhibit").unwrap();

                let msg = (dbus_lib.dbus_message_new_method_call)(
                    destination.as_ptr(),
                    path.as_ptr(),
                    interface.as_ptr(),
                    method.as_ptr(),
                );

                if msg.is_null() {
                    log_error!(
                        LogCategory::Platform,
                        "[X11] Failed to create D-Bus method call"
                    );
                    return;
                }

                // Append argument: cookie (uint32)
                let mut iter: dbus::DBusMessageIter = std::mem::zeroed();
                (dbus_lib.dbus_message_iter_init_append)(msg, &mut iter);
                (dbus_lib.dbus_message_iter_append_basic)(
                    &mut iter,
                    dbus::DBUS_TYPE_UINT32,
                    &cookie as *const _ as *const c_void,
                );

                // Send (no reply needed)
                let mut error: dbus::DBusError = std::mem::zeroed();
                (dbus_lib.dbus_error_init)(&mut error);

                let reply = (dbus_lib.dbus_connection_send_with_reply_and_block)(
                    conn, msg, -1, // default timeout
                    &mut error,
                );

                (dbus_lib.dbus_message_unref)(msg);

                if (dbus_lib.dbus_error_is_set)(&error) != 0 {
                    log_error!(
                        LogCategory::Platform,
                        "[X11] D-Bus ScreenSaver.UnInhibit failed"
                    );
                    (dbus_lib.dbus_error_free)(&mut error);
                    return;
                }

                if !reply.is_null() {
                    (dbus_lib.dbus_message_unref)(reply);
                }

                log_info!(
                    LogCategory::Platform,
                    "[X11] System sleep allowed (cookie: {})",
                    cookie
                );
            }
        }
    }
}

#[cfg(test)]
mod moveresize_handoff_tests {
    use super::{moveresize_handoff, MoveResizeHandoff};

    /// Verify that `begin_net_wm_moveresize` keeps the pointer grab if `_NET_WM_MOVERESIZE` is unsupported.
    #[test]
    fn a_wm_that_does_not_advertise_moveresize_keeps_its_grab() {
        const MOVERESIZE: u64 = 412;

        // Advertised: hand it over.
        assert_eq!(
            moveresize_handoff(&[300, MOVERESIZE, 500], MOVERESIZE),
            MoveResizeHandoff::HandToWm
        );

        // Not advertised: keep the grab, keep the buttons, do not send.
        assert_eq!(
            moveresize_handoff(&[300, 500], MOVERESIZE),
            MoveResizeHandoff::Unsupported
        );

        // `_NET_SUPPORTED` absent or unreadable (a bare WM, or the read
        // failed): an empty list is NOT permission.
        assert_eq!(
            moveresize_handoff(&[], MOVERESIZE),
            MoveResizeHandoff::Unsupported
        );
    }

    /// Verify that atom `0` (`None` from `XInternAtom`) never matches `_NET_SUPPORTED`.
    #[test]
    fn the_none_atom_is_never_supported() {
        assert_eq!(
            moveresize_handoff(&[0, 300], 0),
            MoveResizeHandoff::Unsupported
        );
        assert_eq!(moveresize_handoff(&[], 0), MoveResizeHandoff::Unsupported);
    }
}

#[cfg(test)]
mod net_wm_state_readback_tests {
    use azul_core::window::WindowFrame;

    use super::window_frame_from_net_wm_state;

    /// Verify `_NET_WM_STATE` atom combinations map to the expected [`WindowFrame`].
    #[test]
    fn the_state_atoms_decide_the_frame() {
        // Both maximize axes = maximized. EWMH sets them as a pair.
        assert_eq!(
            window_frame_from_net_wm_state(true, true, false, false),
            WindowFrame::Maximized
        );
        // ONE axis is not "maximized" - a vertically-maximized window still
        // has left and right edges to drag.
        assert_eq!(
            window_frame_from_net_wm_state(true, false, false, false),
            WindowFrame::Normal
        );
        assert_eq!(
            window_frame_from_net_wm_state(false, true, false, false),
            WindowFrame::Normal
        );
        // Fullscreen outranks maximize: it is the more specific state and the
        // one with no edges at all.
        assert_eq!(
            window_frame_from_net_wm_state(true, true, true, false),
            WindowFrame::Fullscreen
        );
        // HIDDEN is EWMH's spelling of iconified.
        assert_eq!(
            window_frame_from_net_wm_state(false, false, false, true),
            WindowFrame::Minimized
        );
        // Minimized outranks maximized: a maximized window that is then
        // iconified is minimized, and both atoms are present.
        assert_eq!(
            window_frame_from_net_wm_state(true, true, false, true),
            WindowFrame::Minimized
        );
        assert_eq!(
            window_frame_from_net_wm_state(false, false, false, false),
            WindowFrame::Normal
        );
    }
}

#[cfg(test)]
mod error_decode_tests {
    use super::{x11_error_name, x11_request_name};

    /// Verify `x11_error_name` and `x11_request_name` decode core X11 error and opcode numbers.
    #[test]
    fn x11_errors_and_requests_decode_to_names() {
        assert_eq!(x11_error_name(3), "BadWindow");
        assert_eq!(x11_error_name(9), "BadDrawable");
        assert_eq!(x11_error_name(11), "BadAlloc");
        assert_eq!(x11_error_name(17), "BadImplementation");
        // Outside the core 1..=17 range: extension errors carry their own
        // numbering and must not be mislabelled as a core error.
        assert_eq!(x11_error_name(150), "<extension error>");

        assert_eq!(x11_request_name(1), "CreateWindow");
        assert_eq!(x11_request_name(55), "CreateGC");
        assert_eq!(x11_request_name(72), "PutImage");
        assert_eq!(x11_request_name(130), "<extension request>");

        // Every core code has a distinct name — a table that mapped two
        // codes to one string would quietly mislead.
        let names: std::collections::BTreeSet<_> = (1u8..=17).map(x11_error_name).collect();
        assert_eq!(names.len(), 17, "core error names must be distinct");
    }
}

#[cfg(test)]
mod trackpad_gesture_end_tests {
    use std::time::{Duration, Instant};

    use super::{
        poll_timeout_with_trackpad_deadline, trackpad_gesture_ended, TRACKPAD_GESTURE_IDLE,
    };

    /// Verify trackpad gesture end is inferred only after the idle timeout elapses.
    #[test]
    fn a_gesture_ends_only_after_the_scroll_goes_quiet() {
        let start = Instant::now();
        assert!(!trackpad_gesture_ended(Some(start), start));
        assert!(!trackpad_gesture_ended(
            Some(start),
            start + TRACKPAD_GESTURE_IDLE - Duration::from_millis(1)
        ));
        assert!(trackpad_gesture_ended(
            Some(start),
            start + TRACKPAD_GESTURE_IDLE
        ));
        assert!(trackpad_gesture_ended(
            Some(start),
            start + Duration::from_secs(5)
        ));
    }

    /// Verify idle check stays inactive when no continuous gesture is in flight.
    #[test]
    fn nothing_ends_when_no_gesture_is_armed() {
        assert!(!trackpad_gesture_ended(None, Instant::now()));
    }

    /// Verify an active trackpad gesture shortens an infinite `poll(-1)` timeout.
    #[test]
    fn an_armed_gesture_stops_the_loop_parking_forever() {
        let now = Instant::now();
        let scrolled_at = now - Duration::from_millis(40);

        let clamped = poll_timeout_with_trackpad_deadline(-1, Some(scrolled_at), now);
        assert!(
            clamped > 0,
            "poll() must not block indefinitely with a gesture end pending"
        );
        assert!(
            clamped <= TRACKPAD_GESTURE_IDLE.as_millis() as i32,
            "and must wake inside the idle budget, not after it"
        );
    }

    /// Verify an expired gesture deadline clamps `poll()` timeout to `0`, not `-1`.
    #[test]
    fn an_expired_deadline_never_becomes_an_infinite_park() {
        let now = Instant::now();
        let long_ago = now - Duration::from_secs(10);
        assert_eq!(
            poll_timeout_with_trackpad_deadline(-1, Some(long_ago), now),
            1
        );
    }

    /// Verify trackpad deadline clamping never lengthens an already shorter `poll()` timeout.
    #[test]
    fn the_clamp_never_lengthens_an_existing_timeout() {
        let now = Instant::now();
        assert_eq!(
            poll_timeout_with_trackpad_deadline(16, Some(now), now),
            16,
            "a 16ms tick is already shorter than the idle budget"
        );
        assert_eq!(
            poll_timeout_with_trackpad_deadline(16, None, now),
            16,
            "no gesture, no change"
        );
        assert_eq!(
            poll_timeout_with_trackpad_deadline(-1, None, now),
            -1,
            "no gesture, still allowed to block forever"
        );
    }
}

#[cfg(test)]
mod map_and_configure_tests {
    use super::{absolute_origin_plan, record_map, AbsoluteOriginPlan, MapWork};

    /// Verify only the initial map triggers DOM regeneration, while subsequent remaps only repaint.
    #[test]
    fn only_the_first_map_owes_a_dom_rebuild() {
        let mut mapped = false;
        assert_eq!(record_map(&mut mapped), MapWork::FirstMap);
        assert_eq!(record_map(&mut mapped), MapWork::Remap);
        assert_eq!(record_map(&mut mapped), MapWork::Remap);
    }

    /// Verify `ConfigureNotify` bursts reuse cached origins until the final queued event translates.
    #[test]
    fn a_resize_burst_costs_one_round_trip_not_one_per_event() {
        let mut resolved = None;
        let mut translations = 0;

        // 40 configures, 39 of them with successors already queued.
        for index in 0..40 {
            let queued = if index < 39 { 7 } else { 0 };
            match absolute_origin_plan(false, queued, resolved, true) {
                AbsoluteOriginPlan::Translate => {
                    translations += 1;
                    resolved = Some((100, 200));
                }
                AbsoluteOriginPlan::Reuse(x, y) => {
                    assert_eq!((x, y), (100, 200));
                    resolved = Some((x, y));
                }
                AbsoluteOriginPlan::UseEvent => panic!("a real configure carries no origin"),
            }
        }

        assert_eq!(
            translations, 2,
            "one round trip to seed the cache and one for the last configure of the burst — \
             nothing in between"
        );
    }

    /// The last configure of a burst must resolve for real, or a drag-resize
    /// that also moves the window (from the top-left corner) leaves the
    /// position permanently wrong.
    #[test]
    fn the_final_configure_of_a_burst_always_asks() {
        assert_eq!(
            absolute_origin_plan(false, 0, Some((5, 6)), true),
            AbsoluteOriginPlan::Translate
        );
    }

    /// Verify ICCCM synthetic `ConfigureNotify` events use their root-absolute coordinates directly.
    #[test]
    fn a_synthetic_configure_never_round_trips() {
        assert_eq!(
            absolute_origin_plan(true, 0, None, true),
            AbsoluteOriginPlan::UseEvent
        );
        assert_eq!(
            absolute_origin_plan(true, 9, Some((1, 2)), true),
            AbsoluteOriginPlan::UseEvent
        );
    }

    /// Verify the first `ConfigureNotify` translates origin when no cached position exists.
    #[test]
    fn the_first_configure_of_the_session_asks() {
        assert_eq!(
            absolute_origin_plan(false, 99, None, true),
            AbsoluteOriginPlan::Translate
        );
    }

    /// Verify fallback to event coordinates when `XTranslateCoordinates` is unavailable.
    #[test]
    fn a_server_without_translate_coordinates_uses_the_event() {
        assert_eq!(
            absolute_origin_plan(false, 0, Some((1, 2)), false),
            AbsoluteOriginPlan::UseEvent
        );
    }
}

#[cfg(test)]
mod x11_seam_tests {
    use super::{
        defines, is_grab_focus_change, smooth_scroll_pixels, x11_event_name, ScrollSource,
        X11_WINDOW_EVENT_MASK,
    };

    fn focus_event(
        mode: std::os::raw::c_int,
        detail: std::os::raw::c_int,
    ) -> defines::XFocusChangeEvent {
        defines::XFocusChangeEvent {
            type_: 9,
            serial: 0,
            send_event: 0,
            display: std::ptr::null_mut(),
            window: 0,
            mode,
            detail,
        }
    }

    /// Verify grab-induced focus changes (`NotifyGrab`/`NotifyUngrab`/`NotifyPointer`) are ignored.
    #[test]
    fn a_grab_is_not_a_focus_change() {
        assert!(is_grab_focus_change(&focus_event(
            defines::NotifyGrab,
            defines::NotifyNormal
        )));
        assert!(is_grab_focus_change(&focus_event(
            defines::NotifyUngrab,
            defines::NotifyNormal
        )));
        assert!(is_grab_focus_change(&focus_event(
            defines::NotifyNormal,
            defines::NotifyPointer
        )));
    }

    /// Verify real focus changes (`NotifyNormal`) are not treated as grab noise.
    #[test]
    fn a_real_focus_change_is_still_one() {
        assert!(!is_grab_focus_change(&focus_event(
            defines::NotifyNormal,
            defines::NotifyNormal
        )));
    }

    /// Verify `X11_WINDOW_EVENT_MASK` selects `KeymapStateMask` so focus gains receive `KeymapNotify`.
    #[test]
    fn the_window_selects_keymap_notify() {
        assert_ne!(
            X11_WINDOW_EVENT_MASK & defines::KeymapStateMask,
            0,
            "without KeymapStateMask a key released while another window had focus stays held \
             forever"
        );
        // The rest of the mask is what makes the window usable at all.
        for (bit, what) in [
            (defines::KeyPressMask, "KeyPress"),
            (defines::KeyReleaseMask, "KeyRelease"),
            (defines::ButtonPressMask, "ButtonPress"),
            (defines::ButtonReleaseMask, "ButtonRelease"),
            (defines::PointerMotionMask, "MotionNotify"),
            (defines::StructureNotifyMask, "ConfigureNotify"),
            (defines::EnterWindowMask, "EnterNotify"),
            (defines::LeaveWindowMask, "LeaveNotify"),
            (defines::FocusChangeMask, "FocusIn/Out"),
            (defines::ExposureMask, "Expose"),
        ] {
            assert_ne!(X11_WINDOW_EVENT_MASK & bit, 0, "{what} must be selected");
        }
    }

    /// The raw-event trace has to name the event the stuck-key fix rides on.
    #[test]
    fn keymap_and_mapping_notify_have_names() {
        assert_eq!(x11_event_name(11), "KeymapNotify");
        assert_eq!(x11_event_name(34), "MappingNotify");
    }

    /// Verify a discrete wheel detent (`+/-1`) produces a 20 px upward/downward scroll delta.
    #[test]
    fn one_wheel_detent_is_one_scroll_tick_upward() {
        let mut source = ScrollSource::Unknown;
        let (dx, dy, continuous) = smooth_scroll_pixels(0.0, 1.0, &mut source).unwrap();
        assert_eq!(dx, 0.0);
        assert_eq!(dy, -20.0);
        assert!(!continuous, "whole detents are a ratcheting wheel");

        let (_, up, _) = smooth_scroll_pixels(0.0, -1.0, &mut source).unwrap();
        assert_eq!(up, 20.0);

        let (left, _, _) = smooth_scroll_pixels(-1.0, 0.0, &mut source).unwrap();
        assert_eq!(left, 20.0, "button 6 (left) = +1");
    }

    #[test]
    fn split_wheel_detents_keep_the_wheel_glide_and_full_distance() {
        for mut source in [
            ScrollSource::from_device("logitech m705", false, Some(&[0, 0, 0])),
            ScrollSource::from_device("usb mouse", false, None),
        ] {
            let mut total = 0.0;
            for _ in 0..8 {
                let (_, dy, continuous) = smooth_scroll_pixels(0.0, 0.125, &mut source).unwrap();
                assert!(!continuous);
                total += dy;
            }
            assert_eq!(total, -20.0);
            assert_eq!(
                smooth_scroll_pixels(-0.125, -1.0, &mut source),
                Some((2.5, 20.0, false))
            );
        }
    }

    #[test]
    fn ambiguous_input_keeps_fractional_precision_and_latches_continuous() {
        let mut source = ScrollSource::from_device("mouse", false, Some(&[0, 0, 1]));
        let (_, dy, continuous) = smooth_scroll_pixels(0.0, 0.25, &mut source).unwrap();
        assert_eq!(
            dy, -5.0,
            "a quarter detent is a quarter tick, not a whole one"
        );
        assert!(continuous);
        assert!(smooth_scroll_pixels(0.0, 1.0, &mut source).unwrap().2);
    }

    /// Verify a latched continuous touchpad device stays continuous on occasional whole-detent events.
    #[test]
    fn a_latched_touchpad_stays_continuous_on_a_whole_detent() {
        for mut source in [
            ScrollSource::from_device("touchpad", false, None),
            ScrollSource::from_device("pointer", true, Some(&[0, 0, 0])),
        ] {
            assert!(smooth_scroll_pixels(0.0, 1.0, &mut source).unwrap().2);
        }
    }

    /// Verify zero valuator movement produces no scroll delta.
    #[test]
    fn no_valuator_movement_is_no_scroll() {
        assert!(smooth_scroll_pixels(0.0, 0.0, &mut ScrollSource::Unknown).is_none());
        assert!(smooth_scroll_pixels(0.0, 0.0, &mut ScrollSource::Continuous).is_none());
    }
}

/// Convert an XI 2.4 touchpad gesture (pinch/swipe) into an injected native gesture.
unsafe fn handle_xi_gesture_event(win: &mut X11Window, cookie: &defines::XGenericEventCookie) {
    use azul_layout::managers::gesture::{
        DetectedLongPress, DetectedPinch, DetectedRotation, GestureDirection, NativeGestureEvent,
    };

    /// Pinch distances are synthesized from `scale`: X11 reports the ratio,
    /// not the finger separation, so the engine's `DetectedPinch` gets a
    /// nominal base that makes `current / initial == scale`.
    const PINCH_NOMINAL_DISTANCE: f32 = 100.0;
    /// Minimum travel before an ended swipe counts, in logical px.
    const SWIPE_MIN_TRAVEL: f32 = 40.0;

    match cookie.evtype {
        defines::XI_GesturePinchBegin => {
            win.pinch_accumulated_rotation = 0.0;
            win.pinch_began = true;
        }
        defines::XI_GesturePinchUpdate => {
            let ev = &*(cookie.data as *const defines::XIGesturePinchEvent);
            let center = win.to_logical_pos(ev.event_x as f32, ev.event_y as f32);
            let scale = ev.scale as f32;
            win.pinch_accumulated_rotation += ev.delta_angle as f32;
            let rotation = win.pinch_accumulated_rotation;
            let Some(ref mut lw) = win.common.layout_window else {
                return;
            };
            // Both are injected: two fingers can pinch and rotate at once, and
            // the protocol reports both on the same event.
            if (scale - 1.0).abs() > f32::EPSILON {
                // XI's `scale` is relative to the begin: cumulative, as
                // `DetectedPinch` is defined; the first update reported begins it.
                let began = core::mem::replace(&mut win.pinch_began, false);
                lw.gesture_drag_manager
                    .inject_native_gesture(NativeGestureEvent::Pinch(DetectedPinch {
                        scale,
                        center,
                        initial_distance: PINCH_NOMINAL_DISTANCE,
                        current_distance: PINCH_NOMINAL_DISTANCE * scale,
                        duration_ms: 0,
                        began,
                        ended: false,
                    }));
            }
            if rotation.abs() > f32::EPSILON {
                lw.gesture_drag_manager
                    .inject_native_gesture(NativeGestureEvent::Rotation(DetectedRotation {
                        angle_radians: rotation.to_radians(),
                        center,
                        duration_ms: 0,
                    }));
            }
        }
        defines::XI_GesturePinchEnd => {
            let ev = &*(cookie.data as *const defines::XIGesturePinchEvent);
            // A pinch that ends with no scale change and no rotation is a
            // two-finger tap-and-hold, which is the touchpad long press —
            // the same reading Wayland's hold gesture makes explicit.
            let was_cancelled = ev.flags & defines::XIGesturePinchEventCancelled != 0;
            let moved = (ev.scale as f32 - 1.0).abs() > f32::EPSILON
                || win.pinch_accumulated_rotation.abs() > f32::EPSILON;
            win.pinch_accumulated_rotation = 0.0;
            if was_cancelled || moved {
                return;
            }
            let position = win.to_logical_pos(ev.event_x as f32, ev.event_y as f32);
            if let Some(ref mut lw) = win.common.layout_window {
                lw.gesture_drag_manager
                    .inject_native_gesture(NativeGestureEvent::LongPress(DetectedLongPress {
                        position,
                        duration_ms: 0,
                        callback_invoked: false,
                        session_id: 0,
                    }));
            }
        }
        defines::XI_GestureSwipeBegin => {
            win.swipe_accumulated = (0.0, 0.0);
        }
        defines::XI_GestureSwipeUpdate => {
            let ev = &*(cookie.data as *const defines::XIGestureSwipeEvent);
            win.swipe_accumulated.0 += ev.delta_x as f32;
            win.swipe_accumulated.1 += ev.delta_y as f32;
        }
        defines::XI_GestureSwipeEnd => {
            let ev = &*(cookie.data as *const defines::XIGestureSwipeEvent);
            let (dx, dy) = win.swipe_accumulated;
            win.swipe_accumulated = (0.0, 0.0);
            // Cancelled means the driver or WM claimed the gesture; acting on
            // it too would double-handle a workspace switch.
            if ev.flags & defines::XIGestureSwipeEventCancelled != 0 {
                return;
            }
            if dx.abs().max(dy.abs()) < SWIPE_MIN_TRAVEL {
                return;
            }
            let dir = if dx.abs() > dy.abs() {
                if dx > 0.0 {
                    GestureDirection::Right
                } else {
                    GestureDirection::Left
                }
            } else if dy > 0.0 {
                GestureDirection::Down
            } else {
                GestureDirection::Up
            };
            if let Some(ref mut lw) = win.common.layout_window {
                lw.gesture_drag_manager
                    .inject_native_gesture(NativeGestureEvent::Swipe(dir));
            }
        }
        _ => {}
    }
}

/// Emit `EventType::RawMouseMotion` from `XI_RawMotion` only while the pointer is locked.
unsafe fn handle_xi_raw_motion(win: &mut X11Window, cookie: &defines::XGenericEventCookie) {
    if !win
        .common
        .current_window_state()
        .mouse_state
        .is_cursor_locked
    {
        return;
    }
    let ev = &*(cookie.data as *const defines::XIRawEvent);
    if ev.raw_values.is_null() {
        return;
    }

    // XI2 valuators are sparse: read `raw_values` in order of set bits in `mask`, not by axis index.
    let mask =
        core::slice::from_raw_parts(ev.valuators.mask, ev.valuators.mask_len.max(0) as usize);
    let is_set = |axis: usize| -> bool {
        mask.get(axis >> 3)
            .is_some_and(|b| b & (1 << (axis & 7)) != 0)
    };

    let mut packed = 0usize;
    let mut dx = 0.0f64;
    let mut dy = 0.0f64;
    for axis in 0..2usize {
        if is_set(axis) {
            let v = *ev.raw_values.add(packed);
            if axis == 0 {
                dx = v;
            } else {
                dy = v;
            }
            packed += 1;
        }
    }
    if dx == 0.0 && dy == 0.0 {
        return;
    }

    win.pending_raw_motion.0 += dx;
    win.pending_raw_motion.1 += dy;
    // Pass slave `sourceid` (physical device) rather than master `deviceid`.
    win.pending_raw_motion_device = ev.sourceid as u64;

    // Hand it to the manager that turns it into an event. Kept on the window
    // too so a backend that batches across several raw events before running
    // an event pass does not lose any.
    if let Some(ref mut lw) = win.common.layout_window {
        lw.device_event_manager
            .note_raw_motion(dx, dy, ev.sourceid as u64);
    }
}

#[cfg(test)]
mod motif_decoration_tests {
    //! Tests for `_MOTIF_WM_HINTS` decoration bitmasks.
    //!
    //! X11 WMs (xfwm4, Metacity, KWin) treat any border bit as a full server caption, so
    //! `WindowDecorations::NoTitle` requests `0` bits and relies on client-side controls and resize edges.

    use azul_core::window::WindowDecorations;

    use super::motif_decor_bits;

    /// `NoTitle` must not ask for a server frame, because every WM that reads
    /// the hint answers a request for one with the caption included.
    #[test]
    fn a_no_title_window_asks_for_no_server_frame() {
        assert_eq!(
            motif_decor_bits(WindowDecorations::NoTitle),
            0,
            "NoTitle asked the WM for BORDER|RESIZEH and got a 36px caption \
             with it; the only request that leaves no caption is none at all"
        );
    }

    /// Asking for no frame is also what turns the software resize band on -
    /// one fact, read in both places, so a window can never be left with
    /// neither the WM's edges nor ours.
    #[test]
    fn a_window_with_no_server_frame_resizes_itself() {
        // Client-drawn chrome modes request 0 frame bits because Motif hints cannot suppress only the titlebar.
        assert_eq!(motif_decor_bits(WindowDecorations::None), 0);
        assert_eq!(motif_decor_bits(WindowDecorations::NoTitle), 0);
        assert_eq!(motif_decor_bits(WindowDecorations::NoControls), 0);

        // These keep the WM's frame, and with it its resize handles.
        assert_ne!(motif_decor_bits(WindowDecorations::Normal), 0);
        assert_ne!(motif_decor_bits(WindowDecorations::NoTitleAutoInject), 0);
    }
}
