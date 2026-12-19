---
slug: events
title: Events
language: en
canonical_slug: events
audience: external
maturity: mature
guide_order: 60
topic_only: false
short_desc: Callbacks, event filters, and how state triggers relayout
prerequisites: [hello-world]
tracked_files:
  - core/src/events.rs
  - core/src/callbacks.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:51:14Z
default-search-keys:
  - Dom
  - CallbackInfo
  - RefAny
  - Update
  - EventFilter
  - HoverEventFilter
  - FocusEventFilter
  - WindowEventFilter
  - ComponentEventFilter
  - KeyboardState
  - MouseState
  - add_callback
  - stop_propagation
  - prevent_default
---

# Events

## Overview

A callback pairs a function pointer with a `RefAny` and registers against an event filter on a DOM node. When an event matches a filter, the framework borrows the `RefAny`, invokes the callback, and reads the returned `Update` to decide whether to run `layout()` again.

```rust,no_run
use azul::prelude::*;

struct Counter { n: usize }

extern "C" fn on_click(_: RefAny, _: CallbackInfo) -> Update { Update::DoNothing }

fn build(mut data: RefAny) -> Dom {
    Dom::create_div()
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseUp), data, on_click)
}
```

## Adding a callback

Attach callbacks with `Dom::add_callback` or the builder method `Dom::with_callback`. Both take an `EventFilter`, a `RefAny`, and an `extern "C" fn(RefAny, CallbackInfo) -> Update` function pointer.

```rust,no_run
use azul::prelude::*;

struct State;

extern "C" fn handler(_: RefAny, _: CallbackInfo) -> Update { 
    Update::DoNothing 
}

fn main() {
    let data: RefAny = RefAny::new(State);
    let node = Dom::create_div()
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseUp), data.clone(), handler)
        .with_callback(EventFilter::Focus(FocusEventFilter::FocusReceived), data, handler);   
}
```

`Update` has three variants:

- `Update::DoNothing`: no re-layout; keeps the current frame.
- `Update::RefreshDom`: re-runs `layout()` for this window.
- `Update::RefreshDomAllWindows`: re-runs `layout()` for all open windows.

Return `Update::DoNothing` when nothing affecting the DOM changed, and `Update::RefreshDom` (or `RefreshDomAllWindows`) when `layout()` must produce updated nodes.

## Event filters

`EventFilter` has six variants:

- `EventFilter::Hover(HoverEventFilter)`: fires when the cursor is over this node.
- `EventFilter::Focus(FocusEventFilter)`: fires when this node holds keyboard focus.
- `EventFilter::Window(WindowEventFilter)`: fires for window-wide events when this window has OS focus.
- `EventFilter::Component(ComponentEventFilter)`: fires on node lifecycle transitions (mount, unmount, resize, update).
- `EventFilter::Application(ApplicationEventFilter)`: fires for global hardware/monitor changes across every node registered for it.
- `EventFilter::External(ExternalEventFilter)`: fires for events from outside the input pipeline (such as media playback state).

One physical event can match multiple filters. Releasing the left mouse button over a focused button fires `Hover(MouseUp)`, `Hover(LeftMouseUp)`, `Focus(MouseUp)`, and `Focus(LeftMouseUp)`.

### HoverEventFilter

Matches the node under the pointer. Common variants:

```rust,ignore
HoverEventFilter::MouseMove        // mouse moves while over the node
HoverEventFilter::MouseDown        // any button pressed
HoverEventFilter::LeftMouseDown    // left only (also Right/Middle)
HoverEventFilter::MouseUp          // any button released
HoverEventFilter::LeftMouseUp      // left only (also Right/Middle)
HoverEventFilter::Click            // press and release on the same node
HoverEventFilter::DoubleClick      // double-click detected
HoverEventFilter::MouseEnter       // cursor crossed into the node
HoverEventFilter::MouseLeave       // cursor crossed out of the node
HoverEventFilter::Scroll           // wheel / trackpad over the node
HoverEventFilter::DroppedFile      // a file was dropped on the node
```

Use `HoverEventFilter::Click` rather than `MouseDown` for button activation: it requires press and release on the same node, and also fires on `Enter` or `Space` when focused.

### FocusEventFilter

Uses the same input vocabulary as `HoverEventFilter`, scoped to the currently focused node. Make a node focusable with a tab index (or focus it programmatically):

```rust,no_run
use azul::prelude::*;

let input = Dom::create_div()
    .with_tab_index(TabIndex::Auto);
```

`TabIndex::Auto` makes the node focusable in source order. `TabIndex::NoKeyboardFocus` makes it focusable programmatically but skips it in tab navigation. `TabIndex::OverrideInParent(n)` with `n` of 1 or more puts the node before the `Auto` nodes, in ascending order of `n`.

Common focus filters:

```rust,ignore
FocusEventFilter::FocusReceived    // node became the focused element
FocusEventFilter::FocusLost        // focus moved elsewhere
FocusEventFilter::TextInput        // a unicode character arrived
FocusEventFilter::VirtualKeyDown   // a key went down (letter, arrow, F1, ...)
FocusEventFilter::VirtualKeyUp
```

`FocusEventFilter::TextInput` delivers the composed character for the active OS keyboard layout and IME. `VirtualKeyDown` delivers physical, layout-independent key codes for shortcuts and games.

### WindowEventFilter

Fires on any registered node while the window has OS focus, regardless of pointer or focus target:

```rust,ignore
WindowEventFilter::Resized           // window dimensions changed
WindowEventFilter::Moved             // window position changed
WindowEventFilter::CloseRequested    // user clicked the close button
WindowEventFilter::ThemeChanged      // OS switched light/dark mode
WindowEventFilter::DpiChanged        // window moved to monitor with different DPI
WindowEventFilter::VirtualKeyDown    // any keypress in the window
```

Use `WindowEventFilter` for window-global shortcuts (such as `Ctrl+S` or `Escape`).

### ComponentEventFilter

Lifecycle filters fire during DOM reconciliation against the previous frame:

```rust,ignore
ComponentEventFilter::AfterMount     // node appeared this frame
ComponentEventFilter::BeforeUnmount  // node will disappear next frame
ComponentEventFilter::NodeResized    // layout bounds of this node changed
ComponentEventFilter::Updated        // a keyed node's content changed
```

Reconciliation matches nodes by stable key (`Dom::with_key("key")`) first, then by content and structural passes. Keyed nodes keep identity across reorders, so `Updated` fires only when a keyed node's content changes.

### ApplicationEventFilter

Fires across every node registered for the filter when global hardware or display configuration changes:

```rust,ignore
ApplicationEventFilter::DeviceConnected
ApplicationEventFilter::DeviceDisconnected
ApplicationEventFilter::MonitorConnected
ApplicationEventFilter::MonitorDisconnected
```

## Event propagation

For each event, the framework computes the ancestor path from root to target and walks it in three phases (W3C DOM Level 2):

1. **Capture**: root to target.
2. **Target**: callbacks on the target node itself (`EventFilter` handlers start here).
3. **Bubble**: target to root (`EventFilter` handlers bubble along this path).

To halt propagation from a callback, call `stop_propagation()` or `stop_immediate_propagation()` on `CallbackInfo`:

```rust,no_run
use azul::prelude::*;

extern "C" 
fn handler(_: RefAny, mut info: CallbackInfo) -> Update {
    // remaining handlers on the same node still run
    info.stop_propagation();
    // nothing else runs
    info.stop_immediate_propagation();
    Update::DoNothing
}
```

`stop_propagation` allows remaining callbacks on the current node to run before stopping ancestors; `stop_immediate_propagation` stops immediately.

## Default actions

Built-in actions run after callbacks return unless a callback calls `info.prevent_default()`:

- `Tab`: move focus to next focusable element.
- `Shift+Tab`: move focus to previous focusable element.
- `Enter` / `Space` on focused button: synthetic click on the button.
- `Escape`: clear focus.
- `Ctrl+A` in text input: select all.
- Arrow keys in scroll container: scroll by line.

To suppress the default action from a callback:

```rust,no_run
use azul::prelude::*;

extern "C" fn on_keydown(_: RefAny, mut info: CallbackInfo) -> Update {
    info.prevent_default();
    Update::DoNothing
}
```

`prevent_default` cancels only the built-in default action; remaining callbacks still run unless `stop_propagation` or `stop_immediate_propagation` is also called.

## Reading input state

`CallbackInfo` exposes the current keyboard, mouse, and window state:

```rust,ignore
let kbd: KeyboardState = info.get_current_keyboard_state();
let mouse: MouseState  = info.get_current_mouse_state();
let win:  WindowFlags  = info.get_current_window_flags();
let state: FullWindowState = info.get_current_window_state();
```

`KeyboardState` holds `pressed_virtual_keycodes` and `current_virtual_keycode`. `MouseState` holds `cursor_position`, `left_down`, `right_down`, and `middle_down`.

Check modifier keys inside a handler:

```rust,no_run
use azul::prelude::*;

struct App;

extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let kbd = info.get_current_keyboard_state();
    let pressed = kbd.pressed_virtual_keycodes.as_slice();
    let ctrl = pressed.iter().any(|k| matches!(k, VirtualKeyCode::LControl | VirtualKeyCode::RControl));
    let s = pressed.iter().any(|k| *k == VirtualKeyCode::S);
    if ctrl && s {
        info.prevent_default();
        // ... save ...
        return Update::RefreshDom;
    }
    Update::DoNothing
}
```

## Common patterns

**Click:**

```rust,no_run
use azul::prelude::*;

struct S;

extern "C" fn click(_: RefAny, _: CallbackInfo) -> Update { 
    Update::DoNothing 
}

fn main() {
    let data: RefAny = RefAny::new(S);
    Dom::create_div().with_callback(
        EventFilter::Hover(HoverEventFilter::Click),
        data,
        click,
    );
}
```

**Hover effect** (use CSS `:hover` for visual change; use a callback only when you need to mutate state):

```rust,no_run
use azul::prelude::*;

struct S;

extern "C" 
fn enter(_: RefAny, _: CallbackInfo) -> Update { 
    Update::DoNothing 
}

extern "C" 
fn leave(_: RefAny, _: CallbackInfo) -> Update { 
    Update::DoNothing 
}

fn main() {
    let data: RefAny = RefAny::new(S);
    Dom::create_div()
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseEnter), data.clone(), enter)
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseLeave), data,        leave);   
}
```

**Window-level keyboard shortcut:**

```rust,no_run
use azul::prelude::*;

struct S;

extern "C" fn on_key(_: RefAny, _: CallbackInfo) -> Update { 
    Update::DoNothing 
}

fn main() {
    let data: RefAny = RefAny::new(S);
    Dom::create_body().with_callback(
        EventFilter::Window(WindowEventFilter::VirtualKeyDown),
        data,
        on_key,
    );
}
```

**Tab order:** call `.with_tab_index(TabIndex::Auto)` to make a node focusable. Tab and Shift+Tab move through nodes in DOM order. Use `TabIndex::NoKeyboardFocus` to make a node focusable programmatically but skip it in tab navigation.

## Potential Problems

- **Callback never fires.** Check the filter scope. `Hover(Click)` requires press and release on the same node; pressing inside and releasing outside delivers `LeftMouseUp` to the pressed node without `Click`.
- **`Focus(...)` never fires.** The node is not focusable; add `.with_tab_index(TabIndex::Auto)`.
- **UI does not update.** The callback returned `Update::DoNothing`; return `Update::RefreshDom` when `layout()` output needs to change.
- **Default action still runs after `prevent_default`.** Call `prevent_default()` on the `CallbackInfo` passed to the callback (not a copy). The flag is checked after callbacks return.
