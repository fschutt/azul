---
slug: events/callbacks
title: Callbacks
language: en
canonical_slug: events/callbacks
audience: external
maturity: mature
guide_order: 61
topic_only: false
short_desc: What CallbackInfo exposes — state, DOM mutation, focus, async work
prerequisites: [dom]
tracked_files:
  - core/src/callbacks.rs
  - layout/src/callbacks.rs
default-search-keys:
  - CallbackInfo
  - RefAny
  - Update
  - EventFilter
  - FocusTarget
  - KeyboardState
  - MouseState
  - DomNodeId
---

# Callbacks

`CallbackInfo` exposes frame state, node queries, targeted DOM mutations, focus control, and async task scheduling inside event callbacks (see [DOM](../dom.md) for attaching callbacks).

## The callback signature

Every UI event callback has this C-ABI signature:

```rust,ignore
extern "C" fn(data: RefAny, info: CallbackInfo) -> Update
```

- `data`: the `RefAny` passed to `with_callback`. Downcast it to read or mutate application state.
- `info`: frame context providing the hit node, input state, layout geometry, and mutation/dispatch methods.
- `Update`: instructs the framework whether to keep the frame or re-run `layout()`.

```rust,no_run
use azul::prelude::*;

struct Counter { value: i64 }

extern "C" fn on_click(mut data: RefAny, _info: CallbackInfo) -> Update {
    let mut c = match data.downcast_mut::<Counter>() {
        Some(c) => c,
        None => return Update::DoNothing,
    };
    c.value += 1;
    Update::RefreshDom
}
```

`extern "C"` is required because callbacks use the C ABI shared across all language bindings.

## The Update return

`Update` has three variants:

| Variant | Meaning |
|---|---|
| `DoNothing` | No re-layout or re-render. Use when changes do not affect the current DOM output. |
| `RefreshDom` | Re-runs `layout()` for the event's window and reconciles the new tree. |
| `RefreshDomAllWindows` | Re-runs `layout()` for every open window. Use when shared state affects multiple windows. |

When an event triggers multiple callbacks (such as during bubbling), the framework applies the highest `Update` level returned.

## Reading application state

`RefAny::downcast_ref::<T>()` and `downcast_mut::<T>()` check the runtime type ID and return `None` if the type does not match.

```rust,ignore
extern "C" fn save(mut data: RefAny, _info: CallbackInfo) -> Update {
    let model = match data.downcast_ref::<AppModel>() {
        Some(m) => m,
        None => return Update::DoNothing,  // wrong RefAny type
    };
    write_to_disk(&*model);
    Update::DoNothing
}
```

`downcast_mut` holds a mutable borrow for the lifetime of the guard.

## Finding the right method

`CallbackInfo` exposes more than 400 methods grouped across dedicated pages:

| Group | Page |
|---|---|
| Finding, walking and editing nodes; hit testing; geometry | [Node Tree & Hit Testing](node-tree.md) |
| Cursor position, seats, capture and lock, pen, touch, gestures | [Pointer, Pen & Touch](pointer.md) |
| Drag sources, drop targets, drag data, OS file drops | [Drag & Drop](drag-and-drop.md) |
| Scroll containers, offsets, programmatic scrolling | [Scrolling](scrolling.md) |
| Window state, monitors, transient windows, tooltips, screenshots, system capabilities | [Window & System](window-system.md) |
| Audio and video playback, now-playing, media keys | [Media Playback](media.md) |
| Locale-aware numbers, dates, plurals, collation | [Locale Formatting](formatting.md) |
| Typing, IME, undo, document sync | [Text Input](text-input.md) |
| Cursors, selection ranges, clipboard | [Text Selection](text-selection.md) |
| Route pattern and parameters | [Routing](../architecture/routing.md) |

This page covers the core signature, return values, state access, propagation, focus, timers/threads, and cache queries.

## Identifying the node that fired

```rust,ignore
let hit: DomNodeId = info.get_hit_node();
let rect = info.get_node_rect(hit);
```

A `DomNodeId` is a `(DomId, NodeId)` pair. When one callback handles multiple nodes, attach a dataset to each node to distinguish instances; see [Node Tree & Hit Testing](node-tree.md).

## Reading input state

`CallbackInfo` provides the current input state and the previous event's snapshot:

```rust,ignore
info.get_current_keyboard_state();    // modifiers, pressed keys, scancodes
info.get_previous_keyboard_state();   // the same, one event ago
info.get_key_modifiers();             // just the modifier set
info.get_key_locks();                 // caps / num / scroll
info.is_key_repeat();                 // held, not newly pressed
```

`get_physical_key()` returns the layout-independent physical key position, suitable for positional controls (such as WASD) across keyboard layouts.

For pointer, pen, and touch methods (`get_cursor_position`, `get_current_mouse_state`, etc.), see [Pointer, Pen & Touch](pointer.md).

## Mutating the DOM without rebuilding

For localized updates, `CallbackInfo` queues mutations without calling `layout()`:

- `info.change_node_text(node_id, text)`: replaces a node's text content.
- `info.change_node_image(dom_id, node_id, image_ref, update_type)`: replaces an image.
- `info.set_css_property(node_id, prop)` / `override_node_css_properties(...)`: sets or overrides CSS declarations on a node without re-running the full cascade.
- `info.change_node_image_mask(dom_id, node_id, mask)`: updates a clip mask.

These queue a `CallbackChange` applied after the callback returns, using the restyle and damage-rect paths in [Reconciliation](../dom/reconciliation.md).

`insert_child_node` and `delete_node` perform targeted structural edits. For larger tree changes, return `Update::RefreshDom` from the callback so `layout()` runs again.

## Focus

```rust,ignore
info.set_focus(FocusTarget::Id(node_id));
info.set_focus_to_path(dom_id, css_path);     // by selector
info.has_focus(node_id);
info.clear_focus();
```

Focus updates take effect on the next frame, and reconciliation migrates focus across `Update::RefreshDom` for matched nodes.

`focus_next()`, `focus_previous()`, `focus_first()`, and `focus_last()` advance along the computed tab order.

`set_focus_for_seat()` and `clear_focus_for_seat()` target a specific pointer seat (see [Pointer, Pen & Touch](pointer.md)); `is_dom_focused(dom_id)` checks focus on a sub-DOM.

`set_accessibility_state()`, `set_accessibility_value()`, and `perform_accessibility_action()` update or invoke accessibility state.

For scrolling nodes into view and cursor visibility, see [Scrolling](scrolling.md) and [Pointer, Pen & Touch](pointer.md). For multi-cursor selection helpers (`add_cursor`, `add_selection_range`, `get_primary_selection`), see [Text Selection](text-selection.md).

## Stopping propagation

Events bubble from target to root unless stopped:

- `info.stop_propagation()`: runs remaining callbacks on the current node, then stops bubbling.
- `info.stop_immediate_propagation()`: stops immediately without running remaining callbacks on this node or ancestors.

`info.prevent_default()` cancels the framework's built-in default action for the event while letting other callbacks run. Filter scopes and propagation phases are covered in [Events](../events.md).

`get_current_event_id()` identifies the dispatched event across callbacks, and `get_last_input_sample()` returns the underlying input sample.

## Logging and metrics

Write diagnostics through `CallbackInfo` so output reaches the framework's log sink rather than raw stdout:

```rust,ignore
info.log(AppLogLevel::Info, "export finished".into());
info.warn("texture atlas is full".into());
```

`record_counter()`, `record_gauge()`, and `record_histogram()` emit application metrics with a name, value, and label set.

`get_ctx()` returns the callable context `RefAny` for foreign-language bindings, or `None` in native Rust callbacks.

## Async work: timers and threads

Callbacks execute on the UI thread; schedule slow or recurring work onto timers or threads.

```rust,ignore
let timer = Timer::create(refany.clone(), tick, info.get_system_time_fn())
    .with_interval(Duration::System(SystemTimeDiff::from_millis(100)));
info.add_timer(TimerId::unique(), timer);
```

`add_timer` schedules a recurring callback returning `TimerCallbackReturn { should_update, should_terminate }`.

`add_thread` starts a background `Thread` that sends updates back to the main thread through a `WriteBackCallback`. See [Background Tasks](../data/background-tasks.md).

## Window control

```rust,ignore
info.create_window(WindowCreateOptions::create(layout_fn));
info.close_window();
info.modify_window_state(new_state);
info.begin_interactive_move();       // hand the drag to the OS
```

`begin_interactive_move()` hands window dragging to the OS window manager so custom titlebars use native snapping and window animations. For monitors, transient windows, tooltips, and screenshots, see [Window & System](window-system.md).

`switch_route(pattern, params)`, `get_route_pattern()`, and `get_route_param()` manage routing; see [Routing](../architecture/routing.md).

## Image and font caches

```rust,ignore
info.add_image_to_cache("logo".into(), image_ref);
info.remove_image_from_cache("logo".into());
info.reload_system_fonts();
```

Cached images are available by key in layout passes; `reload_system_fonts()` refreshes the font list after system font changes.

## Styling and layout queries

`set_css_property()` and `override_css_property()` update single declarations without re-cascading the tree. Computed values can be queried after cascade:

```rust,ignore
info.get_computed_width(node);
info.get_computed_height(node);
info.get_computed_css_property(node, CssPropertyType::Display);
```

`has_pending_relayout_change()` reports whether queued changes in the current callback already require relayout.

`get_animation_momentum()` and `set_animation_momentum()` read and set animation velocity for flings.

`get_gl_context()` returns the node's OpenGL context, and `query_pagination()` measures page breaks across a styled DOM. For node bounds and hit-test rects, see [Node Tree & Hit Testing](node-tree.md).

## Working with sub-DOMs

`info.trigger_virtual_view_rerender(dom_id, node_id)` re-runs a `VirtualView` callback when its backing data changed without rebuilding the parent layout.

`info.update_image_callback(dom_id, node_id)` triggers re-rendering of a `RenderImageCallback` node; see [SVG and Canvas](../images/svg.md).

## Finding another node: markers

To update a node from an unrelated callback without rebuilding the DOM, attach a marker string (such as `Uuid::short()`) with `Dom::with_marker` and resolve it with `get_node_id_by_marker`:

```rust,no_run
use azul::prelude::*;

struct App { meter_marker: String } // filled with Uuid::short() in layout()

extern "C" fn on_pen_move(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let marker = match data.downcast_ref::<App>() {
        Some(a) => a.meter_marker.clone(),
        None => return Update::DoNothing,
    };
    if let Some(node) = info.get_node_id_by_marker(marker).into_option() {
        // Drive the widget through ITS public API - its dataset stays private.
        ProgressBar::update_progress(info, node, 63.0);
    }
    Update::DoNothing // the widget repaints itself, no relayout needed
}
```

Markers do not participate in CSS matching or node equality, so generating a fresh marker in `layout()` never triggers diff churn. See [`ProgressBar`](https://azul.rs/ui/widgets/#w-ProgressBar) and the ["inter-widget fast path"](../architecture.md#inter-widget-communication) section.

## A complete example

Each row's delete button holds its row index and a `RefAny` backreference to the app model ([backreference pattern](../architecture.md)), mutates the model, and returns `Update::RefreshDom`:

```rust,no_run
use azul::prelude::*;

struct App { rows: Vec<String> }

/// Attached as the RefAny of each row's delete-button callback.
struct DeleteRow { index: usize, app: RefAny }

extern "C" fn on_delete(mut data: RefAny, _info: CallbackInfo) -> Update {
    let (index, mut app_ref) = match data.downcast_ref::<DeleteRow>() {
        Some(d) => (d.index, d.app.clone()),
        None => return Update::DoNothing,
    };
    let mut app = match app_ref.downcast_mut::<App>() {
        Some(a) => a,
        None => return Update::DoNothing,
    };

    if index < app.rows.len() {
        app.rows.remove(index);
    }

    Update::RefreshDom
}
```

The pattern - a per-row dataset naming the row, a backreference to the
model, mutate, return `RefreshDom` - works for nearly every "this
widget acts on its container" interaction.
