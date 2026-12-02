//! Transfers background threads and in-flight keyring operations when a window closes while
//! others remain open.
//!
//! Closing a window hands its threads and keyring ops to a remaining window so app threads
//! keep running, callbacks continue receiving write-backs, and node workers retire cleanly
//! without blocking the closing UI thread. Keyring replies are untagged, so the heir must
//! inherit the in-flight count to match pending replies.

use azul_core::window::WindowType;

use super::event::PlatformWindow;

/// Whether a window of `window_type` may take over another window's work. A menu or a tooltip
/// goes away again at once, so it never does.
#[must_use]
pub const fn can_inherit_work(window_type: WindowType) -> bool {
    !matches!(window_type, WindowType::Menu | WindowType::Tooltip)
}

/// Transfers `closing`'s background threads and in-flight keyring count to `heir`, syncing its
/// poll timers. Returns `false` if `heir` cannot inherit work (for example, a menu or tooltip).
pub fn hand_over_background_work<C: PlatformWindow, H: PlatformWindow>(
    closing: &mut C,
    heir: &mut H,
) -> bool {
    if !can_inherit_work(heir.get_current_window_state().flags.window_type) {
        return false;
    }
    let was_needed = heir.thread_poll_needed();
    let Some(from) = closing.get_layout_window_mut() else {
        return true;
    };
    let Some(to) = heir.get_layout_window_mut() else {
        // No layout yet: cannot run write-backs here.
        return false;
    };
    let threads = from.take_threads_for_heir();
    let keyring_ops = core::mem::take(&mut from.keyring_manager.in_flight);
    to.keyring_manager.mark_requests_dispatched(keyring_ops);
    if to.adopt_handed_over_threads(threads) {
        heir.sync_thread_poll_timer(was_needed);
    }
    if keyring_ops > 0 {
        heir.sync_capability_pump_timer();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_or_a_tooltip_never_inherits_work_but_a_normal_window_or_a_dialog_does() {
        assert!(can_inherit_work(WindowType::Normal));
        assert!(can_inherit_work(WindowType::Dialog));
        assert!(!can_inherit_work(WindowType::Menu));
        assert!(!can_inherit_work(WindowType::Tooltip));
    }
}
