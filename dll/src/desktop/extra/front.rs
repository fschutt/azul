//! Which program the person is at: what the system says of the one in front, for `CallbackInfo::get_away_ms`
//! (`azul_layout::managers::away`).
//!
//! - macOS: this program is the active one and shows a window, a panel or a menu of its own. A file panel and the menus leave it the
//!   active one; a window in the Dock and a hidden program show nothing.
//! - Windows: the window in front belongs to this process. The file dialogs, the menus and the message boxes do.
//! - Linux: X11 and Wayland do not say it in one way. The focus of the app's windows does.
//! - A phone tells of its background (`SessionChange::Suspended`), and the notifications that the person pulls down are no other app:
//!   there it is always this one.
//! - A run of tests has no desktop: the focus that its script gives and takes.

use azul_layout::managers::away::{ForeignDialog, InFront};

/// What the system says now. On the thread of the event loop.
#[must_use]
pub fn ask() -> InFront {
    if crate::desktop::extra::sensors::headless_run() {
        return InFront::NotSaid;
    }
    platform()
}

/// Whether a file dialog of another program is open for this one.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[must_use]
pub fn dialog() -> ForeignDialog {
    if azul_layout::desktop::file_picker::is_open() { ForeignDialog::Open } else { ForeignDialog::None }
}

/// The desktop's picker module (`azul_layout::desktop::file_picker`) is left out here. The phone's own picker is
/// `extra/file_picker`, and this does not ask it.
#[cfg(any(target_os = "android", target_os = "ios"))]
#[must_use]
pub const fn dialog() -> ForeignDialog {
    ForeignDialog::None
}

#[cfg(target_os = "macos")]
fn platform() -> InFront {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSWindow};

    let Some(mtm) = MainThreadMarker::new() else { return InFront::NotSaid };
    let app = NSApplication::sharedApplication(mtm);
    // a panel or a menu of the program is the key or the modal window
    let shows = || {
        app.modalWindow().is_some()
            || app.keyWindow().is_some()
            || crate::desktop::shell2::macos::registry::all_ns_windows().into_iter().any(|window| {
                // SAFETY: a registered pointer is valid until `windowWillClose` takes it out, on this thread.
                let window: &NSWindow = unsafe { &*window.cast::<NSWindow>() };
                window.isVisible() && !window.isMiniaturized()
            })
    };
    if app.isActive() && shows() { InFront::ThisProgram } else { InFront::AnotherProgram }
}

#[cfg(target_os = "windows")]
fn platform() -> InFront {
    let Some(win32) = crate::desktop::shell2::windows::dlopen::Win32Libraries::shared() else { return InFront::NotSaid };
    // SAFETY: both take any window, and one that is gone answers with no process.
    let owner = unsafe {
        let window = (win32.user32.GetForegroundWindow)();
        let mut owner = 0_u32;
        let _thread = (win32.user32.GetWindowThreadProcessId)(window, &mut owner);
        owner
    };
    if owner == std::process::id() { InFront::ThisProgram } else { InFront::AnotherProgram }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
const fn platform() -> InFront {
    InFront::ThisProgram
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "android", target_os = "ios")))]
const fn platform() -> InFront {
    InFront::NotSaid
}
