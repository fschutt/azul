//! Source-text invariant tests for app-level run-loop event sources (system tray, notifications, global hotkeys).
//!
//! Because these platform loops are `#[cfg(target_os = ...)]`, these tests pin key cross-platform invariants:
//! - Linux loops poll D-Bus, X11 hotkey fds, and wake fds instead of capping wait timeouts at 100 ms.
//! - All libdbus callers drain the shared session connection completely per wakeup.
//! - Plain tray clicks drain through `app_events` using deterministic per-platform target-window rules.
//! - The manual macOS loop delivers app-level events right before parking in `runMode:beforeDate:`.
//! - Linux notification clicks consume Wayland `ActivationToken`s even when no callback is registered.

const RUN_RS: &str = include_str!("shell2/run.rs");
const X11_RS: &str = include_str!("shell2/linux/x11/mod.rs");
const WAYLAND_RS: &str = include_str!("shell2/linux/wayland/mod.rs");
const GNOME_MENU_RS: &str = include_str!("shell2/linux/gnome_menu/manager.rs");
const TRAY_RS: &str = include_str!("tray/mod.rs");
const TRAY_LINUX_RS: &str = include_str!("tray/linux.rs");
const TRAY_MACOS_RS: &str = include_str!("tray/macos.rs");
const NOTIFY_LINUX_RS: &str = include_str!("notifications/linux.rs");
const HOTKEY_RS: &str = include_str!("global_hotkey/mod.rs");
const HOTKEY_X11_RS: &str = include_str!("global_hotkey/x11.rs");
const HOTKEY_PORTAL_RS: &str = include_str!("global_hotkey/portal.rs");
const LOOP_WAKER_RS: &str = include_str!("loop_waker.rs");
const APP_EVENTS_RS: &str = include_str!("app_events.rs");

/// The text of the first top-level `fn` whose signature contains `name`, up
/// to its closing brace in column 0. Shared with
/// `notifications::platform_invariants`.
pub(crate) fn top_level_fn_body<'a>(source: &'a str, name: &str) -> &'a str {
    let start = source
        .find(name)
        .unwrap_or_else(|| panic!("{name} not found - was it renamed?"));
    let rest = &source[start..];
    match rest.find("\n}\n") {
        Some(end) => &rest[..end],
        None => rest,
    }
}

/// How often `needle` occurs in `haystack`.
fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

/// Ensures X11 and Wayland loops watch app-level fds and buffered flags instead of capping `poll(2)` at 100 ms.
#[test]
fn no_linux_loop_caps_its_park_for_the_tray_notifications_or_hotkeys() {
    for (backend, src) in [("X11", X11_RS), ("Wayland", WAYLAND_RS)] {
        assert!(
            !src.contains("has_tray || has_hotkeys"),
            "{backend}: the park is still capped while a tray / hotkey is live"
        );
        assert!(
            !src.contains("notifications::needs_polling()"),
            "{backend}: an outstanding notification still caps the park"
        );
        assert!(
            !src.contains("global_hotkey::needs_loop_polling()"),
            "{backend}: a registered hotkey still caps the park"
        );
        assert!(
            src.contains("loop_waker::wait_fds()"),
            "{backend}: the app-level sources' fds are not in the poll set"
        );
        assert!(
            src.contains("loop_waker::must_not_park()"),
            "{backend}: work already buffered in libdbus / Xlib (which no fd announces) is not \
             checked before parking"
        );
    }
}

/// With two or more windows the Linux run loop waits in
/// `wait_for_linux_window_activity` instead of a window's own
/// `wait_for_events`; the app-level sources must wake that wait too.
#[test]
fn the_multi_window_linux_wait_includes_the_app_sources() {
    let body = top_level_fn_body(RUN_RS, "fn wait_for_linux_window_activity");
    assert!(
        body.contains("loop_waker::wait_fds()"),
        "the multi-window wait does not poll the app-level sources"
    );
    assert!(
        body.contains("loop_waker::must_not_park()"),
        "the multi-window wait parks on top of buffered D-Bus / X work"
    );
}

/// Ensures all shared libdbus users (`tray`, `notifications`, `gnome_menu`) drain all queued messages and register the connection fd.
#[test]
fn every_d_bus_user_drains_the_shared_connection_completely() {
    for (user, src) in [
        ("tray/linux.rs", TRAY_LINUX_RS),
        ("notifications/linux.rs", NOTIFY_LINUX_RS),
        ("gnome_menu/manager.rs", GNOME_MENU_RS),
    ] {
        assert!(
            !src.contains("dbus_connection_read_write_dispatch)("),
            "{user}: still dispatches one message per call"
        );
        assert!(
            src.contains("drain_connection("),
            "{user}: does not drain the connection through the shared helper"
        );
        assert!(
            src.contains("loop_waker::watch_dbus_connection("),
            "{user}: its connection is not in the loops' wait set"
        );
    }
}

/// Ensures X11 hotkey fds and Wayland portal wake callbacks integrate with `loop_waker` without polling.
#[test]
fn hotkey_backends_wake_the_loop_instead_of_being_polled() {
    assert!(
        HOTKEY_X11_RS.contains("XConnectionNumber"),
        "the X11 grab connection's fd is never looked up"
    );
    let attach = RUN_RS
        .find("global_hotkey::attach_loop_waker(")
        .expect("the Linux loop never attaches its waker to the hotkey sink");
    let call = &RUN_RS[attach..(attach + 200).min(RUN_RS.len())];
    assert!(
        call.contains("loop_waker::wake") && call.contains("true"),
        "the Linux loop's hotkey waker is not the shared loop waker, or it does not say it \
         watches the grab connection's fd"
    );
    assert!(
        LOOP_WAKER_RS.contains("global_hotkey::wake_fds()"),
        "the hotkey grab connection's fd is not in the loops' wait set"
    );
    assert!(
        LOOP_WAKER_RS.contains("global_hotkey::has_buffered_input()"),
        "a loop can park on top of presses Xlib already read off the grab connection"
    );
    assert!(
        HOTKEY_PORTAL_RS.contains("sink.push(BackendEvent::Fired"),
        "the portal listener parks its presses somewhere the attached waker never hears of"
    );
}

/// Ensures plain tray clicks and menu-less activations drain through `take_tray_deliveries` and `app_events`.
#[test]
fn plain_tray_clicks_reach_the_app() {
    let body = top_level_fn_body(TRAY_RS, "fn take_tray_deliveries");
    assert!(
        body.contains("drain_tray_events()"),
        "take_tray_deliveries does not drain the tray event mailbox"
    );
    assert!(
        !RUN_RS.contains("tray::pump_tray()"),
        "a run loop still pumps the tray by hand, skipping the plain-click mailbox"
    );
    // macOS: status item button needs an action when no menu is attached so plain clicks register.
    assert!(
        TRAY_MACOS_RS.contains("setAction(Some(objc2::sel!(menuItemAction:)))"),
        "the macOS status item button has no action: a plain click is lost"
    );
    assert!(
        TRAY_MACOS_RS.contains("TrayEventType::Activate"),
        "the macOS tray never reports Activate"
    );
}

/// Ensures tray, notification, and hotkey deliveries route through `app_events` rather than arbitrary registry-first windows.
#[test]
fn app_level_events_do_not_run_against_an_arbitrary_first_window() {
    assert!(
        !RUN_RS.contains("pump_into_first_") && !HOTKEY_RS.contains("fn pump_into_first_"),
        "hotkeys still run against the registry's first window"
    );
    assert!(
        !RUN_RS.contains("fn pump_tray_into_windows")
            && !RUN_RS.contains("fn pump_notifications_into_windows"),
        "the macOS tray / notification pumps still pick the registry's first window"
    );
    assert!(
        count(RUN_RS, "app_events::deliver_to_macos_windows()") >= 3,
        "the macOS loops (RunForever timer, manual loop top, manual loop before parking) do \
         not all deliver through the collector"
    );
    assert!(
        count(RUN_RS, "app_events::deliver_to_win32_windows()") >= 1,
        "the Win32 loop does not deliver through the collector"
    );
    assert!(
        count(RUN_RS, "app_events::deliver_to_linux_windows()") >= 1,
        "the Linux loop does not deliver through the collector"
    );
}

/// Ensures the manual macOS loop delivers `app_events` and hotkeys after `sendEvent:` draining and before parking.
#[test]
fn the_manual_macos_loop_delivers_every_app_source_right_before_it_parks() {
    let park = RUN_RS
        .find("run_loop.runMode_beforeDate(")
        .expect("the manual macOS loop parks in runMode:beforeDate:");
    let before = &RUN_RS[park.saturating_sub(2500)..park];
    assert!(
        before.contains("app_events::deliver_to_macos_windows()"),
        "the manual macOS loop parks without delivering the tray / notifications it just \
         handled"
    );
    assert!(
        before.contains("global_hotkey::pump_macos_windows()"),
        "the manual macOS loop parks without delivering the hotkeys it just handled"
    );
}

/// Ensures Linux notification clicks take and spend the Wayland `ActivationToken` on the target window.
#[test]
fn a_notification_click_raises_the_wayland_window_with_its_activation_token() {
    let body = top_level_fn_body(APP_EVENTS_RS, "fn deliver_to_linux_windows");
    let take = body
        .find("notifications::take_activation_token()")
        .expect("the Linux collector never takes the token a notification click brought");
    assert!(
        body.contains(".activate_with_token("),
        "the Linux collector never spends the activation token on the Wayland window"
    );
    // Consume before early return so notification clicks without callbacks still raise the window and avoid leaking the token.
    let early_return = body
        .find("return;")
        .expect("the Linux collector returns early when nothing was collected");
    assert!(
        take < early_return,
        "the activation token is only taken when a callback was collected"
    );
}
