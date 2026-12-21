//! Unified app-level event collector for tray menu clicks, tray icon events,
//! and native-notification events. (Global hotkeys are routed per-window by
//! `desktop::global_hotkey::pump_*`.)
//!
//! Run loops call their platform's `deliver_to_*_windows` (or [`deliver_to`]),
//! which services sources (`loop_waker::service_sources`), drains all
//! process-wide mailboxes, and dispatches via `invoke_menu_callback` against
//! the window chosen by `azul_layout::managers::app_target` (most recently
//! focused, else oldest).

use azul_core::{events::ProcessEventResult, menu::CoreMenuCallback};
use azul_layout::managers::{
    app_target::{pick_app_target, AppTargetCandidate},
    notification::NotificationDelivery,
    open_files::OpenDelivery,
    tray_event::TrayDelivery,
};

use crate::desktop::shell2::common::event::{CommonWindowState, MenuInvocation, PlatformWindow};

/// Everything the app-level sources owe the app since the last collection.
#[derive(Debug, Default)]
pub(crate) struct AppEvents {
    /// Tray menu items that carry a callback.
    tray_menu: Vec<CoreMenuCallback>,
    /// Every other tray event (a click on the icon, a middle click, a
    /// scroll, a menu item without a callback), routed to the tray's own
    /// callback.
    tray: Vec<TrayDelivery>,
    /// Notification events, routed to their notification's callback.
    notifications: Vec<NotificationDelivery>,
    /// What the system asked the app to open (a file shared to it, "Open with"), for the app's open handler.
    open: Vec<OpenDelivery>,
    /// `AZ_RICING=watch` saw a rice file change (`azul_css::rice::poll_watch`,
    /// on the watcher thread): every window rebuilds with the reloaded rice.
    rice_reloaded: bool,
    /// The debug server queued a request (`azul_layout::e2e::
    /// announce_debug_request` woke the loop): the window re-arms its debug
    /// poll at the busy rate instead of waiting for the idle safety net.
    debug_request: bool,
}

impl AppEvents {
    /// Service the sources (acknowledge the loop waker, drain D-Bus, read
    /// the hotkey grab connection into the App's sink) and take every
    /// mailbox. Event-loop thread.
    #[must_use]
    pub(crate) fn collect() -> Self {
        crate::desktop::loop_waker::service_sources();
        Self {
            // First: on macOS the tray pump also files callback-less menu
            // items and icon clicks into the tray event mailbox, which the
            // next field drains.
            tray_menu: crate::desktop::tray::pump_tray(),
            tray: crate::desktop::tray::take_tray_deliveries(),
            notifications: crate::desktop::notifications::pump_notifications(),
            open: crate::desktop::extra::open_files::take_deliveries(),
            rice_reloaded: azul_css::rice::take_reload_signal(),
            #[cfg(feature = "debug-server")]
            debug_request: azul_layout::e2e::take_debug_request_wake(),
            #[cfg(not(feature = "debug-server"))]
            debug_request: false,
        }
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.tray_menu.is_empty()
            && self.tray.is_empty()
            && self.notifications.is_empty()
            && self.open.is_empty()
            && !self.rice_reloaded
            && !self.debug_request
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.tray_menu.len()
            + self.tray.len()
            + self.notifications.len()
            + self.open.len()
            + usize::from(self.rice_reloaded)
            + usize::from(self.debug_request)
    }

    /// Run everything against `window`, in the order the sources were
    /// collected. Returns the strongest result any callback asked for.
    pub(crate) fn invoke<W: PlatformWindow>(self, window: &mut W) -> ProcessEventResult {
        let Self {
            tray_menu,
            tray,
            notifications,
            open,
            rice_reloaded,
            debug_request,
        } = self;
        if debug_request {
            window.rearm_debug_poll();
        }
        let mut result = ProcessEventResult::DoNothing;
        if rice_reloaded {
            // The app-theme rebuild: this window now, the others through the
            // registry walk; each adopts the reloaded rice in
            // `regenerate_layout` (its rice generation lags).
            result = result.max(window.rebuild_all_windows_for_app_theme());
        }
        for callback in tray_menu {
            result = result.max(window.invoke_menu_callback(
                callback,
                MenuInvocation::Native { site: "tray_menu" },
            ));
        }
        // The window's handle on the App's tray events: the slot its callbacks read.
        let tray_events = window
            .get_layout_window()
            .map(|lw| lw.app_services.tray.clone());
        for delivery in tray {
            let TrayDelivery { callback, event } = delivery;
            // Installed for the call, so the callback can ask
            // `CallbackInfo::get_tray_event` which event it runs for.
            let run = || {
                window.invoke_menu_callback(callback, MenuInvocation::Native { site: "tray" })
            };
            result = result.max(match &tray_events {
                Some(slot) => slot.with_current_tray_event(&event, run),
                None => run(),
            });
        }
        if !notifications.is_empty()
            && crate::desktop::notifications::invoke_deliveries(window, notifications)
        {
            result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
        }
        if !open.is_empty() {
            result = result.max(crate::desktop::extra::open_files::invoke_deliveries(window, open));
        }
        result
    }
}

/// Collect and run against a window the caller already has - the tray-only
/// app's headless stub, which is the only window such an app has.
pub(crate) fn deliver_to<W: PlatformWindow>(window: &mut W) -> ProcessEventResult {
    let events = AppEvents::collect();
    let heard = window.hear_session_changes();
    if events.is_empty() {
        return heard;
    }
    events.invoke(window).max(heard)
}

/// One turn of the loop tells `window` what happened to the app's session (a lock, a sleep, a
/// resume). Every window hears it for itself, so this is no [`AppEvents`] of one target.
fn hear_session<W: PlatformWindow>(window: &mut W) -> bool {
    window.hear_session_changes() != ProcessEventResult::DoNothing
}

/// Describe one window for [`pick_app_target`]. Menus and tooltips are
/// transient: a target only when no other window is open.
fn candidate<K: Copy>(key: K, common: &CommonWindowState) -> AppTargetCandidate<K> {
    use azul_core::window::WindowType;
    AppTargetCandidate {
        key,
        order: common.app_order,
        transient: matches!(
            common.current_window_state().flags.window_type,
            WindowType::Menu | WindowType::Tooltip
        ),
    }
}

/// Logs undeliverable events when no window exists. Notification deliveries
/// are deferred (`notifications::defer_deliveries`) until a window is created
/// so launch-time taps are not lost.
fn report_undelivered(events: AppEvents) {
    // A rice reload or debug request with no open window is a no-op; newly created
    // windows pick up the active rice config and register their own debug poll.
    let AppEvents {
        tray_menu,
        tray,
        notifications,
        open,
        rice_reloaded: _,
        debug_request: _,
    } = events;
    if !notifications.is_empty() {
        crate::desktop::notifications::defer_deliveries(notifications);
    }
    // the request that started the app arrives before its first window: kept for the next pump that has one
    crate::desktop::extra::open_files::defer_deliveries(open);
    let dropped = tray_menu.len() + tray.len();
    if dropped > 0 {
        crate::plog_debug!("[app-events] {dropped} tray event(s) had no window to run against");
    }
}

/// macOS: the RunForever drain timer and both points of the manual loop (the
/// top, and right before `runMode:beforeDate:` parks).
#[cfg(target_os = "macos")]
pub(crate) fn deliver_to_macos_windows() {
    use crate::desktop::shell2::macos::registry;

    let events = AppEvents::collect();
    for wptr in registry::get_all_window_ptrs() {
        // Safe: as below. A callback may close a window of the list: the registry says who is left.
        if !wptr.is_null() && registry::get_all_window_ptrs().contains(&wptr) {
            let window = unsafe { &mut *wptr };
            if hear_session(window) {
                window.request_redraw();
            }
        }
    }
    if events.is_empty() {
        return;
    }
    let candidates: Vec<AppTargetCandidate<*mut crate::desktop::shell2::macos::MacOSWindow>> =
        registry::get_all_window_ptrs()
            .into_iter()
            .filter(|p| !p.is_null())
            .map(|p| candidate(p, unsafe { &(*p).common }))
            .collect();
    let Some(wptr) = pick_app_target(&candidates) else {
        report_undelivered(events);
        return;
    };
    // Safe: registry pointers stay valid while registered, and this runs on
    // the main thread between event dispatches, with no other borrow live.
    let window = unsafe { &mut *wptr };
    if !matches!(events.invoke(window), ProcessEventResult::DoNothing) {
        window.request_redraw();
    }
}

/// Win32: after the thread-queue drain, which ran the `WM_HOTKEY` and
/// notify-window procedures that filled the mailboxes.
#[cfg(target_os = "windows")]
pub(crate) fn deliver_to_win32_windows() {
    use crate::desktop::shell2::windows::registry;

    let events = AppEvents::collect();
    for handle in registry::get_all_window_handles() {
        // Asked by handle each time: a callback may close a window of the list.
        if let Some(wptr) = registry::get_window(handle) {
            // Safe: as below.
            let window = unsafe { &mut *wptr };
            if hear_session(window) {
                window.request_redraw();
            }
        }
    }
    if events.is_empty() {
        return;
    }
    let candidates: Vec<AppTargetCandidate<*mut crate::desktop::shell2::windows::Win32Window>> =
        registry::get_all_window_handles()
            .into_iter()
            .filter_map(registry::get_window)
            .map(|p| candidate(p, unsafe { &(*p).common }))
            .collect();
    let Some(wptr) = pick_app_target(&candidates) else {
        report_undelivered(events);
        return;
    };
    // Safe: see the macOS twin; the Win32 loop runs this outside any window
    // procedure.
    let window = unsafe { &mut *wptr };
    if !matches!(events.invoke(window), ProcessEventResult::DoNothing) {
        window.request_redraw();
    }
}

/// X11 / Wayland collector run at the top of each loop iteration after `wait_fds`.
///
/// Consumes any `ActivationToken` emitted before a notification click's
/// `ActionInvoked` D-Bus signal and applies `xdg_activation_v1.activate` on
/// Wayland so focus raises without an input serial (dropped on X11).
#[cfg(az_x11)]
pub(crate) fn deliver_to_linux_windows() {
    use crate::desktop::shell2::linux::{registry, LinuxWindow};

    let events = AppEvents::collect();
    for id in registry::get_all_window_ids() {
        // Asked by id each time: a callback may close a window of the list.
        // Safe: as below.
        match unsafe { registry::get_window(id).map(|p| &mut *p) } {
            Some(LinuxWindow::X11(w)) => {
                if hear_session(w) {
                    w.request_redraw();
                }
            }
            #[cfg(target_os = "linux")]
            Some(LinuxWindow::Wayland(w)) => {
                if hear_session(w) {
                    w.request_redraw();
                }
            }
            None => {}
        }
    }
    let activation_token = crate::desktop::notifications::take_activation_token();
    if events.is_empty() && activation_token.is_none() {
        return;
    }
    let candidates: Vec<AppTargetCandidate<*mut LinuxWindow>> = registry::get_all_window_ids()
        .into_iter()
        .filter_map(|id| unsafe { registry::get_window(id) })
        .map(|p| {
            let common = match unsafe { &*p } {
                LinuxWindow::X11(w) => &w.common,
                #[cfg(target_os = "linux")]
                LinuxWindow::Wayland(w) => &w.common,
            };
            candidate(p, common)
        })
        .collect();
    let Some(wptr) = pick_app_target(&candidates) else {
        report_undelivered(events);
        return;
    };
    // Safe: see the macOS twin; the Linux loop runs this before it polls its
    // windows, with no window borrowed.
    match unsafe { &mut *wptr } {
        LinuxWindow::X11(w) => {
            if !matches!(events.invoke(w), ProcessEventResult::DoNothing) {
                w.request_redraw();
            }
        }
        #[cfg(target_os = "linux")]
        LinuxWindow::Wayland(w) => {
            // Raise first, so what the callback shows is in front.
            if let Some(token) = activation_token.as_deref() {
                if !w.activate_with_token(token) {
                    crate::plog_debug!(
                        "[notifications] the activation token of a notification click could \
                         not be spent: the compositor has no xdg_activation_v1"
                    );
                }
            }
            if !matches!(events.invoke(w), ProcessEventResult::DoNothing) {
                w.request_redraw();
            }
        }
    }
}
