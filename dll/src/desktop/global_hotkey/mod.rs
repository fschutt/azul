//! Platform dispatch and run-loop integration for system-wide global hotkeys.
//!
//! - Backends: macOS Carbon `RegisterEventHotKey`, Windows `RegisterHotKey` (`WM_HOTKEY`), Linux
//!   X11 `XGrabKey` on a dedicated connection, Linux Wayland `GlobalShortcuts` portal (`D-Bus`),
//!   and headless simulation (`SharedGlobalHotkeys::simulate`). Unsupported on iOS/Android/web.
//! - Per-turn pumps (`pump_macos_windows`, `pump_win32_windows`, `pump_linux_windows`, `pump_headless`)
//!   sync declarations against `process_app` services, dispatch presses via
//!   `PlatformWindow::invoke_menu_callback` to the declaring window (or most recently focused window
//!   for `AppConfig` hotkeys), and trigger relayouts on status changes.

use azul_core::events::ProcessEventResult;
use azul_layout::managers::global_hotkey::{
    self as manager, GlobalHotkeyBackend, GlobalHotkeyProbe, HotkeyDelivery, HotkeySink,
    HotkeyTurn, SharedGlobalHotkeys, WindowSeq,
};

use crate::desktop::shell2::common::event::{MenuInvocation, PlatformWindow};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod portal;
/// The portal backend's batch planner - pure, so it is tested on every host.
mod portal_plan;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

/// Creates the platform hotkey backend lazily on first accelerator sync (`None` on iOS/Android).
///
/// On Linux, checks `WAYLAND_DISPLAY` rather than the window backend because X11 grabs under
/// XWayland only observe events when an XWayland window is focused.
#[must_use]
pub fn platform_backend(sink: HotkeySink) -> Option<Box<dyn GlobalHotkeyBackend>> {
    #[cfg(target_os = "macos")]
    let backend: Box<dyn GlobalHotkeyBackend> = Box::new(macos::CarbonBackend::new(sink));
    #[cfg(target_os = "windows")]
    let backend: Box<dyn GlobalHotkeyBackend> = Box::new(windows::Win32Backend::new(sink));
    #[cfg(target_os = "linux")]
    let backend: Box<dyn GlobalHotkeyBackend> = if wayland_session() {
        Box::new(portal::PortalBackend::new(sink))
    } else {
        Box::new(x11::X11Backend::new(sink))
    };
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        Some(backend)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = sink;
        None
    }
}

#[cfg(target_os = "linux")]
fn wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
}

/// The hotkey manager of the App that runs in this process (`App::run` registers it,
/// [`crate::desktop::process_app`]).
#[must_use]
pub fn app() -> Option<SharedGlobalHotkeys> {
    crate::desktop::process_app::services().map(|services| services.hotkeys)
}

/// Registers [`platform_backend`] as the pending backend factory without initializing it yet,
/// allowing headless runs to substitute the simulated backend before touching OS APIs.
pub fn choose_platform_backend() {
    if let Some(app) = app() {
        app.set_pending_backend(platform_backend);
    }
}

/// Swap in the headless simulation. Called when a run turns out headless.
pub fn install_simulated_backend() {
    if let Some(app) = app() {
        app.install_simulated_backend();
        crate::plog_debug!(
            "[global-hotkey] headless run: simulated backend installed, nothing is grabbed at \
             the OS"
        );
    }
}

/// Returns `true` if any active backend requires periodic loop polling because no wake fd or
/// `LoopWaker` is attached.
#[must_use]
pub fn needs_loop_polling() -> bool {
    app().is_some_and(|app| app.needs_loop_polling())
}

/// Attaches a cross-thread `LoopWaker` to the app's hotkey sink so backend events wake the loop.
///
/// Set `watches_wake_fds = true` only if the loop also polls every fd from [`wake_fds`],
/// allowing [`needs_loop_polling`] to return `false` so the loop can block indefinitely.
pub fn attach_loop_waker(waker: manager::LoopWaker, watches_wake_fds: bool) {
    if let Some(app) = app() {
        app.attach_loop_waker(waker, watches_wake_fds);
    }
}

/// The fds a Linux loop should poll so a hotkey press wakes it: X11's grab
/// connection once it is open (empty for every other backend, and before
/// the first grab).
#[must_use]
pub fn wake_fds() -> Vec<i32> {
    app().and_then(|app| app.wake_fd()).into_iter().collect()
}

/// Returns `true` if hotkey events are buffered in the sink or Xlib queue (e.g. after `XSync`)
/// and would not wake [`wake_fds`]; checked before parking a Linux event loop.
#[must_use]
pub fn has_buffered_input() -> bool {
    app().is_some_and(|app| app.has_buffered_input())
}

/// Probes global-hotkey availability for [`crate::desktop::extra::capability`] without
/// installing a backend (queries the active app backend if already installed).
#[must_use]
pub fn probe() -> GlobalHotkeyProbe {
    if let Some(app) = app() {
        if app.backend_name().is_some() {
            return app.probe();
        }
    }
    platform_probe()
}

fn probe_result(backend: &'static str, result: Result<(), String>) -> GlobalHotkeyProbe {
    match result {
        Ok(()) => GlobalHotkeyProbe {
            available: true,
            backend,
            reason: String::new(),
        },
        Err(reason) => GlobalHotkeyProbe {
            available: false,
            backend,
            reason,
        },
    }
}

fn platform_probe() -> GlobalHotkeyProbe {
    #[cfg(target_os = "macos")]
    {
        probe_result(macos::NAME, macos::probe())
    }
    #[cfg(target_os = "windows")]
    {
        probe_result(windows::NAME, windows::probe())
    }
    #[cfg(target_os = "linux")]
    {
        if wayland_session() {
            probe_result(portal::NAME, portal::probe())
        } else {
            probe_result(x11::NAME, x11::probe())
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = probe_result;
        GlobalHotkeyProbe {
            available: false,
            backend: "none",
            reason: String::from("no global-hotkey backend exists on this platform"),
        }
    }
}

/// The sequence number a window declares its global hotkeys under (0, which
/// no window ever gets, for one still without a layout window).
fn seq_of<W: PlatformWindow>(window: &W) -> WindowSeq {
    window
        .get_layout_window()
        .map_or(0, |lw| lw.global_hotkeys.seq())
}

/// Presses with no live window to run against are reported, never run
/// against some other window.
fn report_undeliverable(turn: &HotkeyTurn) {
    for delivery in &turn.undeliverable {
        crate::plog_debug!(
            "[global-hotkey] {} pressed, but its window is gone (or no window exists): dropped",
            delivery.event.hotkey.to_display_string().as_str()
        );
    }
}

/// Executes one hotkey turn against `count` windows, delivering presses, scheduling relayouts, and
/// invoking `after` for windows requesting redraw/regeneration.
///
/// `still_there` gives the window of an index. It is asked before each use: the callback of a hotkey may close a window of the turn.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn run_turn<W: PlatformWindow>(
    app: &SharedGlobalHotkeys,
    turn: HotkeyTurn,
    count: usize,
    still_there: impl Fn(usize) -> Option<*mut W>,
    mut after: impl FnMut(&mut W, ProcessEventResult),
) {
    report_undeliverable(&turn);
    let mut results = vec![ProcessEventResult::DoNothing; count];
    for (index, delivery) in turn.deliveries {
        let Some(ptr) = still_there(index) else {
            continue;
        };
        // SAFETY: the registry knows the window now; one window is borrowed at a time.
        let window = unsafe { &mut *ptr };
        results[index] = results[index].max(deliver(window, app, delivery));
    }
    for index in turn.relayout {
        let Some(ptr) = still_there(index) else {
            continue;
        };
        // SAFETY: as above.
        let window = unsafe { &mut *ptr };
        window.request_regeneration(azul_core::callbacks::RelayoutReason::Other);
        results[index] =
            results[index].max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
    }
    for (index, result) in results.into_iter().enumerate() {
        if matches!(result, ProcessEventResult::DoNothing) {
            continue;
        }
        if let Some(ptr) = still_there(index) {
            // SAFETY: as above.
            after(unsafe { &mut *ptr }, result);
        }
    }
}

/// Dispatches one hotkey press against `window` with `CallbackInfo::get_global_hotkey_event` active.
///
/// App-level hotkeys that return a non-no-op result mark app state dirty and trigger regeneration
/// across all windows.
pub(crate) fn deliver<W: PlatformWindow>(
    window: &mut W,
    app: &SharedGlobalHotkeys,
    delivery: HotkeyDelivery,
) -> ProcessEventResult {
    crate::plog_debug!(
        "[global-hotkey] {} pressed",
        delivery.event.hotkey.to_display_string().as_str()
    );
    let app_level = delivery.target == manager::HotkeySource::App;
    let callback = delivery.callback;
    let result = app.with_delivered_event(delivery.event, || {
        window.invoke_menu_callback(
            callback,
            MenuInvocation::Native {
                site: "global_hotkey",
            },
        )
    });
    if app_level && !matches!(result, ProcessEventResult::DoNothing) {
        app.mark_app_dirty();
        if matches!(
            result,
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
                | ProcessEventResult::ShouldRegenerateDomAllWindows
        ) {
            window.request_regeneration_all_windows();
        }
    }
    result
}

/// Runs one headless hotkey turn on `window`'s own manager (independent of `process_app`).
pub fn pump_headless(
    window: &mut crate::desktop::shell2::headless::HeadlessWindow,
) -> ProcessEventResult {
    let Some(shared) = window
        .get_layout_window()
        .map(|lw| lw.global_hotkeys.shared().clone())
    else {
        return ProcessEventResult::DoNothing;
    };
    let turn = shared.begin_turn(&[seq_of(&*window)]);
    report_undeliverable(&turn);
    let mut result = ProcessEventResult::DoNothing;
    for (_, delivery) in turn.deliveries {
        result = result.max(deliver(window, &shared, delivery));
    }
    if !turn.relayout.is_empty() {
        window.request_regeneration(azul_core::callbacks::RelayoutReason::Other);
        result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
    }
    result
}

/// macOS: one hotkey turn over every window. Called from both macOS run
/// loops (`NSApplication::run`'s drain timer and the manual loop), next to
/// the tray pump.
#[cfg(target_os = "macos")]
pub(crate) fn pump_macos_windows() {
    let Some(app) = app() else {
        return;
    };
    let windows = crate::desktop::shell2::macos::registry::get_all_window_ptrs();
    // SAFETY: registry pointers are valid for this loop turn.
    let live: Vec<WindowSeq> = windows.iter().map(|w| seq_of(unsafe { &**w })).collect();
    let turn = app.begin_turn(&live);
    let still_there = |index: usize| {
        let ptr = *windows.get(index)?;
        crate::desktop::shell2::macos::registry::get_all_window_ptrs()
            .contains(&ptr)
            .then_some(ptr)
    };
    run_turn(&app, turn, windows.len(), still_there, |window, _| {
        window.request_redraw();
    });
}

/// Windows: one hotkey turn over every window. Called from the run loop
/// after the message drain (which is what ran the `WM_HOTKEY` window
/// procedure).
#[cfg(target_os = "windows")]
pub(crate) fn pump_win32_windows() {
    use crate::desktop::shell2::windows::registry;
    let Some(app) = app() else {
        return;
    };
    let mut windows = Vec::new();
    let mut live: Vec<WindowSeq> = Vec::new();
    for handle in registry::get_all_window_handles() {
        if let Some(ptr) = registry::get_window(handle) {
            windows.push(handle);
            // SAFETY: the registry knows the window now.
            live.push(seq_of(unsafe { &*ptr }));
        }
    }
    let turn = app.begin_turn(&live);
    let still_there = |index: usize| windows.get(index).copied().and_then(registry::get_window);
    run_turn(&app, turn, windows.len(), still_there, |window, _| {
        window.request_redraw();
    });
}

/// X11 / Wayland: poll the grab connection, then one hotkey turn over every
/// window.
#[cfg(az_x11)]
pub(crate) fn pump_linux_windows() {
    use crate::desktop::shell2::linux::{registry, LinuxWindow};
    let Some(app) = app() else {
        return;
    };
    let mut windows = Vec::new();
    let mut live: Vec<WindowSeq> = Vec::new();
    for id in registry::get_all_window_ids() {
        // SAFETY: the registry knows the window now.
        let Some(window) = (unsafe { registry::get_window(id).map(|p| &*p) }) else {
            continue;
        };
        windows.push(id);
        live.push(match window {
            LinuxWindow::X11(x) => seq_of(x),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(wl) => seq_of(wl),
        });
    }
    // Asked before each use: the callback of a hotkey may close a window of the turn.
    let still_there = |index: usize| {
        let id = *windows.get(index)?;
        // SAFETY: only looks the id up.
        unsafe { registry::get_window(id) }
    };
    let turn = app.begin_turn(&live);
    report_undeliverable(&turn);
    let mut results = vec![ProcessEventResult::DoNothing; windows.len()];
    for (index, delivery) in turn.deliveries {
        let Some(ptr) = still_there(index) else {
            continue;
        };
        let result = match unsafe { &mut *ptr } {
            LinuxWindow::X11(x) => deliver(x, &app, delivery),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(wl) => deliver(wl, &app, delivery),
        };
        results[index] = results[index].max(result);
    }
    for index in turn.relayout {
        let Some(ptr) = still_there(index) else {
            continue;
        };
        match unsafe { &mut *ptr } {
            LinuxWindow::X11(x) => {
                x.request_regeneration(azul_core::callbacks::RelayoutReason::Other);
            }
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(wl) => {
                wl.request_regeneration(azul_core::callbacks::RelayoutReason::Other);
            }
        }
        results[index] =
            results[index].max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
    }
    for (index, result) in results.into_iter().enumerate() {
        if matches!(result, ProcessEventResult::DoNothing) {
            continue;
        }
        let Some(ptr) = still_there(index) else {
            continue;
        };
        match unsafe { &mut *ptr } {
            LinuxWindow::X11(x) => x.request_redraw(),
            #[cfg(target_os = "linux")]
            LinuxWindow::Wayland(wl) => wl.request_redraw(),
        }
    }
}
