---
slug: events/drag-and-drop
title: Drag & Drop
language: en
canonical_slug: events/drag-and-drop
audience: external
maturity: wip
guide_order: 67
topic_only: false
short_desc: Dragging nodes, MIME-keyed drag data, accepting drops, and files dragged in from the OS
prerequisites: [hello-world, events, events/callbacks]
tracked_files:
  - core/src/drag.rs
  - core/src/events.rs
  - layout/src/event_determination.rs
  - layout/src/callbacks.rs
default-search-keys:
  - CallbackInfo
  - DragData
  - DragEffect
  - DropEffect
  - DragState
  - accept_drop
  - set_drag_data
  - get_drag_data
  - get_dropped_files
---

# Drag & Drop

Drag and drop separates the **source** (providing data) from the **target** (accepting drops) via a MIME-keyed payload, matching the W3C `DataTransfer` model.

## Introduction

The drag subsystem handles text-selection drags, scrollbar thumb drags, window moves/resizes, OS file drops, and DOM-node drags. This page documents callbacks for OS file drops and DOM-node drags.

On macOS, dragging a node with exportable drag data out of the window starts an AppKit `NSDraggingSession`; desktop backends handle incoming OS file drops via `IDropTarget` (Windows), XDND (X11), `wl_data_device` (Wayland), and AppKit (macOS).

## Marking a node draggable

```rust,no_run
use azul::prelude::*;
let card = Dom::create_div()
    .with_attribute(AttributeType::Draggable(true))
    .with_css("padding: 12px; background: #fef;");
```

Setting `AttributeType::Draggable(true)` enables hit-tested node drags for that node.

## The event sequence

On the **source** node: `DragStart`, `Drag` on pointer motion, and `DragEnd` once (whether dropped, rejected, or cancelled). Reset optimistic drag state in `DragEnd`.

On a **target** node: `DragEnter`, `DragOver` (repeated), `DragLeave`, and `Drop` if accepted.

All seven variants exist on `HoverEventFilter`, `FocusEventFilter`, and `WindowEventFilter`. Use `Hover` on drop zones and `Window` to observe drags window-wide (for example to highlight valid targets).

## Drag data

Write payloads on `DragStart` and read them on `Drop`:

```rust,ignore
// DragStart, on the source
info.set_drag_data("application/x-myapp-task".into(), payload_bytes);
info.set_drag_data("text/plain".into(), "Task 17".as_bytes().into());

// Drop, on the target
if let Some(bytes) = info.get_drag_data("application/x-myapp-task".into()).into_option() {
    // ...
}
```

Multiple MIME types can be attached per drag (such as an app-specific type plus `text/plain`).

`get_drag_types()` returns the offered MIME types during `DragOver` so targets can decide whether to accept before `Drop`. `get_drag_data()` returns `None` outside `Drop`.

## Accepting a drop

Call `info.accept_drop()` during `DragOver` to opt a target into receiving `Drop`; otherwise `Drop` will not fire and the cursor indicates no drop.

```rust,ignore
// DragOver, on the target
if info.get_drag_types().iter().any(|t| t.as_str() == "application/x-myapp-task") {
    info.accept_drop();
    info.set_drop_effect(DropEffect::Move);
}
```

Like W3C `dragover`, `accept_drop()` must be called in `DragOver` (accepting only in `DragEnter` is cleared on subsequent `DragOver` events).

## Effects

`DragEffect` (set by the source at `DragStart`) specifies allowed operations: `Uninitialized`, `None`, `Copy`, `CopyLink`, `CopyMove`, `Link`, `LinkMove`, `Move`, `All`.

`DropEffect` (chosen by the target) selects one operation: `None`, `Copy`, `Link`, `Move`.

The chosen `DropEffect` must be allowed by the source's `DragEffect`, or the drop is rejected.

## Styling during a drag

Use `:dragging` on the dragged node and `:drag-over` on the active drop target:

```css
.card:dragging  { opacity: 0.4; }
.dropzone:drag-over { outline: 2px solid #38f; }
```

## Files dragged in from the OS

`HoverEventFilter::DroppedFile` (and `WindowEventFilter::DroppedFile`) fires when OS files are dropped:

```rust,no_run
use azul::prelude::*;

extern "C" fn on_dropped_file(_: RefAny, info: CallbackInfo) -> Update {
    for path in info.get_dropped_files().iter() {
        // ... open each file ...
    }
    Update::RefreshDom
}
```

`get_dropped_files()` / `get_dropped_file()` read dropped paths; `get_hovered_files()` / `get_hovered_file()` inspect hovered OS files before drop. `is_file_drag_active()` distinguishes OS file drags from internal node drags.

## More methods

**Querying the drag** - `is_drag_active`, `is_dragging`, `is_node_drag_active`, `is_file_drag_active`, `get_drag_state` (returns an `OptionDragState` snapshot with source, target, type, and file path), `get_dragged_node`.

**Movement** - `get_drag_delta` (window-space offset from drag start), `get_drag_delta_screen` (screen-space offset from drag start), `get_drag_delta_screen_incremental` (per-event screen delta).

**Data and acceptance** - `set_drag_data`, `get_drag_data`, `get_drag_types`, `accept_drop`, `set_drop_effect`.

**Files** - `get_dragged_file`, `get_dropped_file`, `get_dropped_files`, `get_hovered_file`, `get_hovered_files`.

## Cross-references

- [Pointer, Pen & Touch](pointer.md): pointer capture for custom drags without `Draggable(true)`.
- [Scrolling](scrolling.md): drag auto-scroll behavior.
