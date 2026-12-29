//! Platform lifecycle event delivery (`Paused`, `Resumed`, `LowMemory`, `WillTerminate`).
//!
//! Shells on the window's thread call [`raise`]; off-thread callbacks (e.g., Android's Java UI
//! thread) call [`queue`] to wake the event loop, which invokes [`deliver`] on the loop thread.
//! Handlers receive the active event via `CallbackInfo::get_lifecycle_event`, and any requested
//! updates are applied through standard callback regeneration.

use azul_core::{events::ProcessEventResult, lifecycle::LifecycleEvent};
use azul_layout::managers::{
    lifecycle::{route_lifecycle_events, LifecycleDelivery},
    suspend::Cover,
};

use super::{
    process_app,
    shell2::common::event::{MenuInvocation, PlatformWindow, WindowStateSource},
};

/// Tell the app of `event`: queue it and run the app's handler against `window` now. Returns the strongest result the
/// handler asked for (`DoNothing` when the app has no handler or `window` has no layout yet).
pub fn raise<W: PlatformWindow + ?Sized>(window: &mut W, event: LifecycleEvent) -> ProcessEventResult {
    let Some(services) = window.get_layout_window().map(|lw| lw.app_services.clone()) else {
        return ProcessEventResult::DoNothing;
    };
    if !services.lifecycle.queue_lifecycle_event(event) {
        crate::plog_warn!("[lifecycle] {event:?} dropped: the mailbox of waiting events is full");
    }
    deliver(window)
}

/// A phone's app left the screen (`holds`) or is back on it: a suspension like a lock or a sleep is on
/// a desktop. The app hears it now, before the system stops the process or shows it again.
pub fn background<W: PlatformWindow + ?Sized>(window: &mut W, holds: bool) -> ProcessEventResult {
    let Some(session) = window.get_layout_window().map(|lw| lw.app_services.session.clone()) else {
        return ProcessEventResult::DoNothing;
    };
    session.suspend(azul_layout::managers::suspend::SuspendCause::Background, holds);
    window.hear_session_changes()
}

/// Android stopped the app's activity: something covers all of it. The file picker is an activity of the system, so the app
/// is also stopped while the person looks for a file for it. The request that waits for its answer tells the two apart.
/// The same goes for the browser with a sign-in that the app began.
///
/// Not for iOS: its picker is a sheet inside the app, and an app that goes to the background there was left, picker or not.
pub fn stopped<W: PlatformWindow + ?Sized>(window: &mut W) -> ProcessEventResult {
    let Some(services) = window.get_layout_window().map(|lw| lw.app_services.clone()) else {
        return ProcessEventResult::DoNothing;
    };
    let cover = if !services.pickers.is_empty() {
        Cover::OwnPicker
    } else if services.session.is_signing_in() {
        Cover::OwnSignIn
    } else {
        Cover::AnythingElse
    };
    services.session.left_the_screen(cover);
    window.hear_session_changes()
}

/// The person is at this app (`in_front`), or at something else: another app, the notification shade, a dialog of the
/// system. A phone's window has no title bar to lose the focus with, and its state said "focused" from the start to the
/// end of the process: an app in the background took itself for used, announced no message and counted it as read.
///
/// It goes the way the activation of a desktop window goes: the state, then a pass that tells `WindowFocusReceived` /
/// `WindowFocusLost`. Nothing when nothing changed.
pub fn in_front<W: PlatformWindow + ?Sized>(window: &mut W, in_front: bool) -> ProcessEventResult {
    if window.get_current_window_state().window_focused == in_front {
        return ProcessEventResult::DoNothing;
    }
    window.snapshot_window_state_baseline("lifecycle.in_front");
    let common = window.get_common_mut();
    common.update_window_state(WindowStateSource::Os, |ws| {
        ws.window_focused = in_front;
        ws.flags.has_focus = in_front;
    });
    if in_front {
        common.note_focus_gained();
    }
    window.process_window_events(0)
}

/// Queue `event` from a non-window thread and wake the loop for the next [`deliver`] pass.
/// Drops the event if no app has registered services yet.
pub fn queue(event: LifecycleEvent) {
    if let Some(services) = process_app::services() {
        if services.lifecycle.queue_lifecycle_event(event) {
            super::loop_waker::wake();
        }
    }
}

/// Deliver all queued lifecycle events to `window` in FIFO order; drops events if no handler is set.
pub fn deliver<W: PlatformWindow + ?Sized>(window: &mut W) -> ProcessEventResult {
    let Some(events) = window
        .get_layout_window()
        .map(|lw| lw.app_services.lifecycle.clone())
    else {
        return ProcessEventResult::DoNothing;
    };
    let queued = events.drain_lifecycle_events();
    if queued.is_empty() {
        return ProcessEventResult::DoNothing;
    }
    let handler = events.lifecycle_handler();
    if handler.as_ref().is_none() {
        crate::plog_debug!(
            "[lifecycle] {} event(s) dropped: the app set no handler (CallbackInfo::set_lifecycle_handler)",
            queued.len()
        );
    }
    let mut result = ProcessEventResult::DoNothing;
    for LifecycleDelivery { callback, event } in route_lifecycle_events(queued, &handler) {
        // Installed for the call, so the handler can ask `CallbackInfo::get_lifecycle_event` which event it runs for.
        let run = || window.invoke_menu_callback(callback, MenuInvocation::Native { site: "lifecycle" });
        result = result.max(events.with_current_lifecycle_event(&event, run));
    }
    if result != ProcessEventResult::DoNothing {
        // What the handler asked for (a rebuild) reaches the window the way a create callback's does.
        window
            .get_common_mut()
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
    }
    result
}
