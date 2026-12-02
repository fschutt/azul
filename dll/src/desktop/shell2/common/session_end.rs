//! OS session-end handling (logout, restart, shutdown).
//!
//! Turns platform termination notifications (`applicationShouldTerminate:` on macOS,
//! `WM_QUERYENDSESSION`/`WM_ENDSESSION` on Windows, `SIGTERM`/`SIGHUP` on Unix) into
//! close requests on each window so unsaved-work prompts can run or veto exit.

use azul_core::window::WindowType;

/// Whether a window of `window_type` is asked before the session ends. A menu or a tooltip
/// holds no work of its own and closes with its owner.
#[must_use]
pub const fn asks_before_session_end(window_type: WindowType) -> bool {
    !matches!(window_type, WindowType::Menu | WindowType::Tooltip)
}

#[cfg(unix)]
mod signals {
    use core::sync::atomic::{AtomicBool, Ordering};

    /// Set by the async-signal-safe handler and consumed by the run loop.
    static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

    extern "C" fn on_quit_signal(_signal: libc::c_int) {
        QUIT_REQUESTED.store(true, Ordering::SeqCst);
    }

    /// Installs `SIGTERM` and `SIGHUP` handlers (if still `SIG_DFL`) to raise a quit request
    /// and interrupt the run loop's `poll(2)`.
    pub fn install_quit_signal_handlers() {
        for signal in [libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: plain sigaction calls with zeroed, then filled structs; the handler only
            // stores to an atomic, which is async-signal-safe.
            unsafe {
                let mut old: libc::sigaction = core::mem::zeroed();
                if libc::sigaction(signal, core::ptr::null(), &mut old) != 0
                    || old.sa_sigaction != libc::SIG_DFL
                {
                    continue;
                }
                let mut action: libc::sigaction = core::mem::zeroed();
                action.sa_sigaction = on_quit_signal as extern "C" fn(libc::c_int) as usize;
                libc::sigemptyset(&mut action.sa_mask);
                let _ = libc::sigaction(signal, &action, core::ptr::null_mut());
            }
        }
    }

    /// Whether a quit was requested since the last call.
    pub fn take_quit_request() -> bool {
        QUIT_REQUESTED.swap(false, Ordering::SeqCst)
    }

    /// Raises the request as the handler does (for tests).
    #[cfg(test)]
    pub fn request_quit() {
        on_quit_signal(libc::SIGTERM);
    }
}

#[cfg(unix)]
pub use signals::{install_quit_signal_handlers, take_quit_request};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_or_a_tooltip_is_not_asked_before_the_session_ends_but_every_other_window_is() {
        assert!(asks_before_session_end(WindowType::Normal));
        assert!(asks_before_session_end(WindowType::Dialog));
        assert!(!asks_before_session_end(WindowType::Menu));
        assert!(!asks_before_session_end(WindowType::Tooltip));
    }

    #[cfg(unix)]
    #[test]
    fn a_quit_signal_is_taken_once_by_the_run_loop() {
        let _ = take_quit_request();
        signals::request_quit();
        assert!(take_quit_request(), "the loop sees the request");
        assert!(!take_quit_request(), "and only once");
    }
}
