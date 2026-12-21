---
slug: events/window-system
title: Window & System
language: en
canonical_slug: events/window-system
audience: external
maturity: wip
guide_order: 68
topic_only: false
short_desc: Window state, monitors, transient windows, tooltips, screenshots and system capabilities
prerequisites: [hello-world, events, events/callbacks]
tracked_files:
  - layout/src/callbacks.rs
  - core/src/window.rs
  - core/src/gamepad.rs
  - core/src/keyring.rs
default-search-keys:
  - CallbackInfo
  - FullWindowState
  - WindowCreateOptions
  - Monitor
  - Capability
  - modify_window_state
  - create_window
  - get_monitors
  - get_permission_status
---

# Window & System

`CallbackInfo` exposes methods to inspect and update the current window, open or close windows, query monitors and safe-area insets, manage transient popups, capture screenshots, and call platform permission, keyring, and device APIs.

## Introduction

Window methods operate on shell-owned window state; system methods wrap platform APIs and return `Option` or `Result` types when a service is unavailable or denied.

## Reading and changing the window

Read the current `FullWindowState`, mutate fields, and submit it back via `modify_window_state`:

```rust,ignore
let mut state = info.get_current_window_state();
state.title = "Untitled - edited".into();
info.modify_window_state(state);
```

`get_previous_window_state()` returns the previous event's `OptionFullWindowState` for detecting transitions.

`get_current_window_flags()` and `get_previous_window_flags()` return the smaller `WindowFlags` subset (maximized, minimized, fullscreen, focused).

`queue_window_state_sequence()` applies a `FullWindowStateVec` across consecutive frames for platforms that reject multi-step transitions (such as exiting fullscreen and resizing) in a single call.

## More windows

```rust,ignore
let mut opts = WindowCreateOptions::create(layout_settings);
opts.window_state.title = "Settings".into();
info.create_window(opts);
```

`create_window()` opens a new OS window sharing the app's `RefAny` model; `close_window()` closes the current window. `get_current_window_handle()` returns the underlying `RawWindowHandle`.

## Transient windows

Popups, dropdowns, and tear-off panels can be promoted to OS-level transient windows so they render outside the parent window bounds:

```rust,ignore
info.set_transient_window_open(node, true);   // show it
info.set_transient_window_torn(node, true);   // user dragged it off
```

`get_transient_window_zone(node)` returns the enclosing transient zone node (`OptionDomNodeId`).

## Monitors

```rust,ignore
let here = info.get_current_monitor();   // the one this window is on
let all  = info.get_monitors();          // every attached monitor
```

Each `Monitor` reports its origin, dimensions, and scale factor (secondary monitors can have negative coordinates).

`get_safe_area_insets()` returns mobile display cutout, status bar, and home-indicator insets.

## Tooltips

```rust,ignore
info.show_tooltip("Delete permanently".into());
info.hide_tooltip();
```

Native OS tooltips render outside window bounds; `show_tooltip_at(text, position)` positions one explicitly instead of at the pointer.

## Screenshots

`take_screenshot(dom_id)` and `take_screenshot_base64(dom_id)` render the DOM through Azul's CPU pipeline. `take_native_screenshot_bytes()` and `take_native_screenshot_base64()` capture the OS compositor output of the window.

## Permissions and capabilities

Check `Capability` permissions before calling gated device APIs:

```rust,ignore
match info.get_permission_status(Capability::Geolocation) {
    PermissionState::Granted(_) => { /* ... */ }
    _ => { /* ask, or degrade */ }
}
```

## Secrets and biometrics

The keyring stores credentials in the OS store (Keychain on macOS, Credential Manager on Windows, Secret Service on Linux):

```rust,ignore
info.keyring_store("api-token".into(), secret);
info.keyring_get("api-token".into());
```

Keyring calls run asynchronously and report results via `get_keyring_result()`. `keyring_store_protected()` and `keyring_unlock()` gate access behind device authentication; see [Secrets and Biometrics](../system/secrets.md).

`request_biometric_auth()` prompts for standalone biometric verification (`get_biometric_result()`, `get_biometric_kind()`).

## More methods

**Window** - `get_current_window_state`, `get_previous_window_state`, `get_current_window_flags`, `get_previous_window_flags`, `modify_window_state`, `queue_window_state_sequence`, `create_window`, `close_window`, `get_current_window_handle`, `set_icon` (`set_icon(node_id, spec)` updates the icon spec on a `Dom::create_icon_view` node without rebuilding the parent layout).

**Transient windows** - `set_transient_window_open`, `set_transient_window_torn`, `get_transient_window_zone`.

**Monitors and layout environment** - `get_current_monitor`, `get_monitors`, `get_safe_area_insets`.

**Tooltips** - `show_tooltip`, `show_tooltip_at`, `hide_tooltip`.

**Screenshots and colour** - `take_screenshot`, `take_screenshot_base64`, `take_native_screenshot_bytes`, `take_native_screenshot_base64`, `pick_screen_color`, `get_picked_screen_color`.

**System appearance and behaviour** - `get_system_style`, `reload_system_fonts`, `get_system_natural_scroll`, `has_system_natural_scroll`, `get_system_time_fn`.

**Devices** - `get_gamepad_state`, `get_primary_gamepad`, `get_hid_devices`, `get_hid_reports`, `get_sensor_reading`, `get_location_fix`.

**Secrets** - `keyring_store`, `keyring_store_protected`, `keyring_get`, `keyring_unlock`, `keyring_delete`, `get_keyring_result`, `request_biometric_auth`, `get_biometric_result`, `get_biometric_kind`, `open_app_settings`.

**Remote selections** - `set_remote_selections`, `clear_remote_selections`; see [Text Selection](text-selection.md).

**Updates** - `check_for_updates` runs an update check on a background thread and returns a `ThreadId`.
