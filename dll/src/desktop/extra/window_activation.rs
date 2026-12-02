//! Per-platform window raising (`raise_window`), drained from `azul_layout::managers::window_activation`.
//!
//! - macOS: `activateIgnoringOtherApps:` + `makeKeyAndOrderFront:`.
//! - Windows: `SetForegroundWindow` (only succeeds if already foreground; returns `false` otherwise).
//! - X11: `_NET_ACTIVE_WINDOW` EWMH client message (honored by mainstream WMs).
//! - Wayland: unsupported (`xdg_activation_v1` requires a recent input serial unavailable to background callers).

/// Raises the window named by `handle`, returning `false` if the platform policy disallows it.
pub fn raise_window(handle: azul_core::window::RawWindowHandle) -> bool {
    use azul_core::window::RawWindowHandle;

    match handle {
        #[cfg(target_os = "macos")]
        RawWindowHandle::MacOS(h) => raise_macos(h.ns_window),
        #[cfg(target_os = "windows")]
        RawWindowHandle::Windows(h) => raise_windows(h.hwnd),
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xlib(h) => raise_x11(h.display, h.window),
        #[cfg(target_os = "linux")]
        RawWindowHandle::Wayland(_) => {
            // `xdg_activation_v1` requires a token from a recent input serial, which background/D-Bus
            // callers cannot obtain; callers needing attention on Wayland must use an urgency hint instead.
            static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            if WARNED.set(()).is_ok() {
                crate::plog_info!(
                    "[window] raise ignored on Wayland: xdg_activation needs an input \\
                     serial, which a request from another process cannot have"
                );
            }
            false
        }
        _ => false,
    }
}

/// Activates the app and orders `ns_window` front; both calls are required so background apps also raise.
#[cfg(target_os = "macos")]
fn raise_macos(ns_window: *mut core::ffi::c_void) -> bool {
    if ns_window.is_null() {
        return false;
    }
    unsafe {
        use objc2::{msg_send, runtime::AnyObject};

        let Some(app_cls) = std::ffi::CString::new("NSApplication")
            .ok()
            .as_deref()
            .and_then(objc2::runtime::AnyClass::get)
        else {
            return false;
        };
        let app: *mut AnyObject = msg_send![app_cls, sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
        }
        let window = ns_window.cast::<AnyObject>();
        let _: () = msg_send![window, makeKeyAndOrderFront: core::ptr::null::<AnyObject>()];
        true
    }
}

/// Restores a minimized window via `ShowWindow(SW_RESTORE)` and calls `SetForegroundWindow`.
///
/// Windows rejects foreground focus changes unless the process already owns focus, returning `false`.
#[cfg(target_os = "windows")]
fn raise_windows(hwnd: *mut core::ffi::c_void) -> bool {
    use crate::desktop::shell2::windows::dlopen::Win32Libraries;
    const SW_RESTORE: i32 = 9;

    if hwnd.is_null() {
        return false;
    }
    let Some(win32) = Win32Libraries::shared() else {
        return false;
    };
    let user32 = &win32.user32;
    unsafe {
        if (user32.IsIconic)(hwnd) != 0 {
            (user32.ShowWindow)(hwnd, SW_RESTORE);
        }
        (user32.SetForegroundWindow)(hwnd) != 0
    }
}

/// Sends an EWMH `_NET_ACTIVE_WINDOW` client message (`data[0] = 2`, external/pager source) to the root window.
#[cfg(target_os = "linux")]
fn raise_x11(display: *mut core::ffi::c_void, window: u64) -> bool {
    use crate::desktop::shell2::linux::x11::{
        defines::{
            ClientMessage, SubstructureNotifyMask, SubstructureRedirectMask, XClientMessageData,
            XClientMessageEvent, XEvent,
        },
        dlopen::Xlib,
    };

    if display.is_null() || window == 0 {
        return false;
    }
    let Ok(xlib) = Xlib::new() else {
        return false;
    };
    unsafe {
        let display = display.cast();
        let atom = (xlib.XInternAtom)(
            display,
            b"_NET_ACTIVE_WINDOW\0".as_ptr().cast(),
            // `only_if_exists = 0`: intern it either way, so a bare WM that has
            // never used the atom still receives a well-formed message.
            0,
        );
        if atom == 0 {
            return false;
        }
        let screen = (xlib.XDefaultScreen)(display);
        let root = (xlib.XRootWindow)(display, screen);

        let mut data = XClientMessageData { l: [0; 5] };
        // `data[0]` = 2 indicates a pager/external request rather than direct user interaction (1).
        data.l[0] = 2;
        let mut event = XEvent {
            client_message: XClientMessageEvent {
                type_: ClientMessage,
                serial: 0,
                send_event: 1,
                display,
                // XID is `c_ulong` — 32 bits on i686, so the u64 handle
                // narrows here (an XID never exceeds 32 bits anyway).
                window: window as _,
                message_type: atom,
                // EWMH specifies 32-bit longs (five elements).
                format: 32,
                data,
            },
        };
        // Root window WM event mask required for EWMH client message delivery.
        (xlib.XSendEvent)(
            display,
            root,
            0,
            SubstructureNotifyMask | SubstructureRedirectMask,
            &raw mut event,
        );
        (xlib.XFlush)(display);
    }
    true
}
