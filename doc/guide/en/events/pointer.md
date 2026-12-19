---
slug: events/pointer
title: Pointer, Pen & Touch
language: en
canonical_slug: events/pointer
audience: external
maturity: wip
guide_order: 66
topic_only: false
short_desc: Cursor state, pointer seats, capture and lock, pen pressure and tilt, touch coalescing, and gestures
prerequisites: [hello-world, events, events/callbacks]
tracked_files:
  - layout/src/callbacks.rs
  - layout/src/managers/gesture.rs
  - core/src/events.rs
  - core/src/window.rs
default-search-keys:
  - CallbackInfo
  - MouseState
  - PointerSource
  - get_cursor_position
  - capture_pointer
  - set_pointer_lock
  - get_pen_pressure
  - get_coalesced_touches
---

# Pointer, Pen & Touch

Mouse, touch, and stylus input use the same event filters and dispatch path. `CallbackInfo` exposes pointer coordinates, button deltas, seats, pointer capture/lock, stylus axes, coalesced touch samples, and gestures.

## Introduction

See [Callbacks](callbacks.md) for attaching handlers and [Node Tree & Hit Testing](node-tree.md) for target resolution. The read methods below inspect the current pointer frame snapshot without rebuilding the DOM.

## Where the pointer is

`CallbackInfo` reports pointer positions in three coordinate forms:

```rust,ignore
let in_window   = info.get_cursor_position();            // window-relative, logical px
let in_viewport = info.get_cursor_relative_to_viewport(); // the same position
let on_screen   = info.get_cursor_position_screen();      // desktop coordinates
```

All three return optional positions (`None` when no pointer is active, such as before the first touch or in keyboard-only sessions).

For hit-node-local coordinates (such as canvases or sliders), call `get_cursor_relative_to_node()`.

## Buttons and history

`get_current_mouse_state()` returns current button and cursor state; `get_previous_mouse_state()` returns the previous event's state for detecting button transitions.

```rust,ignore
let now = info.get_current_mouse_state();
let before = info.get_previous_mouse_state();
```

`was_double_clicked()` reports whether the platform detected a double click.

## Seats: a window can have several cursors

A *seat* represents an independent cursor with its own button and focus state (for multi-seat Wayland or multi-pointer X11):

```rust,ignore
let window = info.get_current_window_state();
for seat in window.pointer_seats.iter() {
    let state = info.get_pointer_seat_state(seat.seat_id);
}
```

Seat `0` (`PRIMARY_POINTER_SEAT`) is the primary cursor read by `get_current_mouse_state()`. `pointer_seats` lists additional seats.

A seat is distinct from a hardware device (`get_pointer_device_id()`). Multiple devices can drive one seat, and multi-touch points share one seat ID with separate touch IDs, so multi-touch state should be keyed by `(seat_id, touch_id)`.

Focus has `_for_seat` variants (`set_focus_for_seat`, `clear_focus_for_seat`); see [Node Tree & Hit Testing](node-tree.md).

## Capture and lock

**Capture** routes subsequent pointer move and release events to `handle` even after the cursor leaves its bounds:

```rust,ignore
info.capture_pointer(handle);      // on press
// ... events keep arriving at `handle` ...
info.release_pointer_capture();    // to end it before the button goes up
```

Capture automatically ends when the button is released; `release_pointer_capture()` releases it earlier.

**Lock** (`set_pointer_lock(true)`) hides the cursor and delivers unaccelerated, unclamped relative deltas via `get_raw_mouse_motion()` (for cameras or relative drags). Absolute position queries are not meaningful while pointer lock is active.

## Which device produced this event

```rust,ignore
match info.get_pointer_source() {
    PointerSource::Mouse => { /* ... */ }
    PointerSource::Touchscreen => { /* ... */ }
    PointerSource::Pen => { /* ... */ }
    _ => {}
}
```

Branch on `get_pointer_source()` when mouse, touch, and pen require different target sizes or interaction patterns.

## Pen

Stylus properties return `None` when not reported by the hardware or active tool:

```rust,ignore
let pressure = info.get_pen_pressure();        // 0.0 ..= 1.0
let tilt     = info.get_pen_tilt();            // two angles
let distance = info.get_pen_hover_distance();  // above the surface, not touching
```

`is_pen_in_contact()`, `is_pen_eraser()`, and `is_pen_barrel_button_pressed()` report contact, eraser tip, and side button state. `get_pen_tool_kind()` identifies the tool type, and `get_pen_state()` returns the full stylus state struct. Provide defaults when pressure or tilt is `None`.

## Touch: coalescing and prediction

High-rate touch input can produce multiple samples per frame, plus OS-predicted samples:

```rust,ignore
for point in info.get_coalesced_touches().iter() { /* every real sample */ }
for point in info.get_predicted_touches().iter() { /* extrapolated, not yet real */ }
```

Use coalesced points for smooth strokes and replace any predicted points when real samples arrive.

## Gestures

Recognized gestures arrive as `HoverEventFilter::LongPress`, `SwipeLeft`, `PinchIn`, and `RotateClockwise`. Each gesture getter returns `Some(...)` while that gesture is active:

```rust,ignore
if let Some(pinch) = info.get_pinch().into_option() { /* scale */ }
if let Some(rot) = info.get_rotation().into_option() { /* angle */ }
if let Some(dir) = info.get_swipe_direction().into_option() { /* ... */ }
if let Some(press) = info.get_long_press().into_option() { /* ... */ }
```

`has_sufficient_history_for_gestures()` reports whether at least two frames of pointer history exist. `settle_scroll_gesture()` stops an active scroll gesture (for example when transitioning into a pinch).

## More methods

Everything else in this group, by what it answers.

**Position and state** - `get_cursor_position`,
`get_cursor_position_screen`, `get_cursor_relative_to_viewport`,
`get_current_mouse_state`, `get_previous_mouse_state`,
`get_pointer_seat_state`, `get_pointer_device_id`, `get_pointer_source`,
`was_double_clicked`, `get_raw_mouse_motion`.

**Capture and lock** - `capture_pointer`, `release_pointer_capture`,
`set_pointer_lock`.

**Pen and tablet** - `get_pen_pressure`, `get_pen_tilt`,
`get_pen_hover_distance`, `get_pen_state`, `get_pen_tool_kind`,
`is_pen_in_contact`, `is_pen_eraser`, `is_pen_barrel_button_pressed`,
`get_proximity`, `get_tablet_devices`, `get_tablet_pad`,
`get_dial_state`. `get_tablet_devices()` enumerates connected tablets;
`get_tablet_pad()` and `get_dial_state()` read the buttons, rings and
dials on the tablet body rather than the stylus. `get_proximity()` reads
the device's proximity sensor: near, far or a distance.

**Touch** - `get_coalesced_touches`, `get_predicted_touches`.

**Gestures** - `get_pinch`, `get_rotation`, `get_swipe_direction`,
`get_long_press`, `has_sufficient_history_for_gestures`,
`settle_scroll_gesture`, `inject_native_gesture`.
`inject_native_gesture()` feeds a synthetic gesture into the same
pipeline, which is how automated tests drive one.

**Menus and feedback** - `open_menu`, `open_menu_at`,
`invoke_system_dialog`, `play_haptic`, `play_haptic_request`,
`play_system_sound`.
`open_menu()` places a menu where its `position` says, by default near
the pointer, and `open_menu_at()` at a position you choose; `play_haptic()` takes a pattern and a target,
`play_haptic_request()` a prepared request. `play_system_sound()` asks for
the sound the platform itself plays for a meaning (a tab change, an error);
see [Sounds](../system/sounds.md).

See also [Scrolling](scrolling.md) for wheel and momentum, and
[Node Tree & Hit Testing](node-tree.md) for resolving which node a
pointer is over.
