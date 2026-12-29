//! Thread-local Linux window registry mapping platform window IDs (`u64` X11 Window ID or
//! `wl_surface` pointer) to `*mut LinuxWindow` for multi-window event dispatch.

use std::{cell::RefCell, collections::HashMap};

use super::LinuxWindow;

/// Opaque window identifier used as a registry key.
pub type LinuxWindowId = u64;

thread_local! {
    /// Thread-local registry of all active windows (window ID -> raw pointer)
    ///
    /// SAFETY: Pointers are valid for the lifetime of the window.
    /// Windows are created and destroyed on the same thread.
    static WINDOW_REGISTRY: RefCell<WindowRegistry> = RefCell::new(WindowRegistry {
        windows: HashMap::new(),
        front: None,
    });
}

struct WindowRegistry {
    windows: HashMap<LinuxWindowId, *mut LinuxWindow>,
    /// The window that had the keyboard last, and the name that the desktop portal knows it by.
    front: Option<(LinuxWindowId, String)>,
}

/// Register a Linux window in the global registry.
///
/// # Safety
/// The window pointer must remain valid until it is unregistered.
pub unsafe fn register_window(window_id: LinuxWindowId, window_ptr: *mut LinuxWindow) {
    WINDOW_REGISTRY.with(|registry| {
        registry.borrow_mut().windows.insert(window_id, window_ptr);
    });
}

/// Unregister a Linux window from the global registry.
///
/// Returns the window pointer if it was found.
pub fn unregister_window(window_id: LinuxWindowId) -> Option<*mut LinuxWindow> {
    WINDOW_REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        if registry.front.as_ref().is_some_and(|(id, _)| *id == window_id) {
            registry.front = None;
        }
        registry.windows.remove(&window_id)
    })
}

/// Notes the window that has the keyboard now, with the name that the desktop portal knows it by: `x11:3a00007` for the X11 window
/// with this number in hex, `wayland:HANDLE` with the handle that the compositor gave out for it.
pub fn note_front_window(window_id: LinuxWindowId, portal_name: String) {
    WINDOW_REGISTRY.with(|registry| registry.borrow_mut().front = Some((window_id, portal_name)));
}

/// The portal's name of the window that a dialog belongs to. Empty if there is none; the dialog then belongs to no window.
pub fn front_window() -> String {
    WINDOW_REGISTRY.with(|registry| registry.borrow().front.as_ref().map(|(_, name)| name.clone()).unwrap_or_default())
}

/// Get window pointer for a window ID.
///
/// # Safety
/// The returned pointer is only valid if the window is still registered
/// and has not been dropped.
pub unsafe fn get_window(window_id: LinuxWindowId) -> Option<*mut LinuxWindow> {
    WINDOW_REGISTRY.with(|registry| registry.borrow().windows.get(&window_id).copied())
}

/// Get all registered window IDs.
pub fn get_all_window_ids() -> Vec<LinuxWindowId> {
    WINDOW_REGISTRY.with(|registry| registry.borrow().windows.keys().copied().collect())
}

/// Get count of registered windows.
pub fn window_count() -> usize {
    WINDOW_REGISTRY.with(|registry| registry.borrow().windows.len())
}
