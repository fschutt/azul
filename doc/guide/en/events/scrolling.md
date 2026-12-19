---
slug: events/scrolling
title: Scrolling
language: en
canonical_slug: events/scrolling
audience: external
maturity: wip
guide_order: 64
topic_only: false
short_desc: Scroll containers, scroll events, programmatic scrolling and momentum
prerequisites: [hello-world, events]
tracked_files:
  - core/src/events.rs
  - layout/src/hit_test.rs
  - layout/src/callbacks.rs
  - layout/src/managers/scroll_state.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T06:00:00Z
default-search-keys:
  - CallbackInfo
  - EventFilter
  - HoverEventFilter
  - WindowEventFilter
  - scroll_to
---

# Scrolling

## Introduction

Scroll containers, wheel and trackpad input, programmatic scrolling and
momentum are covered here. Drag and drop has its own page,
[Drag & Drop](drag-and-drop.md), because the two only share the input
pipeline.

Scrolling is a gesture: the framework tracks the pointer across several
events, decides which gesture is in progress, and emits high-level
events you handle the same way as any other event filter from
[events](../events.md).

## Making a node scrollable

CSS does the work. Set `overflow` to `scroll` or `auto` on a node whose content exceeds its box, and the framework gives it scrollbars and wires the wheel/trackpad/touchpad events to it.

```rust,no_run
use azul::prelude::*;
let scroll_box = Dom::create_div()
    .with_css("width: 400px; height: 200px; overflow-y: scroll;");
```

- `visible` (default). Children draw outside the box. No clip, no scrollbar, no `Scroll` events.
- `hidden`. Children clip to the box. No scrollbar. The wheel leaves it alone; `scroll_to` moves it.
- `scroll`. Children clip. Scrollbar always visible, even if not needed. Wheel scrolls.
- `auto`. Children clip. Scrollbar visible only when content overflows. Wheel scrolls.

`overflow-x` and `overflow-y` set the axes independently. The shorthand `overflow: scroll` sets both.

The container's scroll-clip size is its padding box (border-box minus borders). The content size is the total extent of its children. Scrolling shifts which slice of the content sits inside the clip.

### The viewport and focus

- **The window scrolls.** The root element's `overflow` applies to the viewport, and `visible` acts as `auto` there. A page taller than the window scrolls.
- **Focus scrolls into view.** A node that receives focus is scrolled into view by the minimum needed.

## Reading scroll events

`HoverEventFilter::Scroll` fires at the hovered node for every wheel or trackpad scroll. `ScrollStart` and `ScrollEnd` bracket a contiguous gesture so you can debounce work.

```rust,no_run
use azul::prelude::*;

extern "C" fn on_scroll(_: RefAny, _: CallbackInfo) -> Update {
    Update::DoNothing
}

fn build(data: RefAny) -> Dom {
    let mut node = Dom::create_div();
    node.add_callback(
        EventFilter::Hover(HoverEventFilter::Scroll),
        data,
        on_scroll,
    );
    node
}
```

Inside the callback, query the current scroll state through `CallbackInfo`:

```rust,ignore
impl CallbackInfo {
    pub fn get_scroll_offset(&self) -> OptionLogicalPosition;
    pub fn get_scroll_offset_for_node(&self, dom_id: DomId, node_id: NodeId)
        -> OptionLogicalPosition;
    pub fn get_scroll_state(&self, dom_id: DomId, node_id: NodeId)
        -> OptionScrollState;
    pub fn get_scroll_delta(&self, dom_id: DomId, node_id: NodeId)
        -> OptionLogicalPosition;
}
```

`get_scroll_offset()` returns the offset for the hit node, which is convenient inside a `Scroll` callback. `ScrollState::scroll_position` is the live position.

## Scrolling programmatically

`CallbackInfo::scroll_to` queues a scroll that the runtime applies after the callback returns:

```rust,ignore
impl CallbackInfo {
    pub fn scroll_to(
        &mut self,
        dom_id: DomId,
        node_id: NodeHierarchyItemId,
        position: LogicalPosition,
    );
}
```

The position is in the scroll container's content space, so `(0, 0)` scrolls to the top-left of the content.

## Hit-test order

Front-to-back. The topmost element under the cursor is hit first; deeper nodes are tried only if the topmost doesn't claim the event. A scroll goes to the innermost scroll container under the pointer that can still move in that direction. This matches browser behaviour: a button's `cursor: pointer` overrides the container's `cursor: text`, and a `<select>` swallows wheel events that would otherwise scroll the page.

## Smooth and momentum scrolling

`scroll_to_animated` eases to a position with spring physics; `scroll_to` jumps. Trackpad and wheel deltas are accumulated frame-to-frame; momentum drives the inertia phase after a fling. You don't manage the timer.

CSS `-azul-overflow-scrolling: touch` forces momentum with rubber-banding on a node. `overscroll-behavior: contain` prevents scroll chaining to the parent.

## More methods

**Reading** - `get_scroll_offset` is the offset of the hit node if it
scrolls; `get_scroll_state(dom_id, node_id)` is the scroll position of
one node and `get_scroll_delta(dom_id, node_id)` the raw wheel or
trackpad delta of the current `Scroll` event.
`get_scroll_offset_for_node` and
`get_scroll_node_info` answer the same per node; see
[Node Tree & Hit Testing](node-tree.md).

**Scrolling** - `scroll_to(dom_id, node_id, position)` jumps,
`scroll_to_animated(dom_id, node_id, target)` eases, and
`scroll_to_unclamped` allows a position past the content's end - the
overscroll region, which is what a rubber-band animation drives.
`scroll_node_into_view(node, options)` and
`scroll_active_cursor_into_view()` reveal a node or the text caret;
`ScrollIntoViewOptions::nearest()` scrolls the minimum needed.

**Finding the container** - `find_scroll_target(dom_id, node_id)`
returns the nearest scroll container of a node, the node itself
included. `find_scroll_parent` returns the closest scrollable ancestor.

**Platform** - `get_natural_scroll()` reports whether the engine flips
scroll deltas (`natural_scroll` in `AppConfig`), which you need only if
you are synthesising scroll deltas yourself; the framework already applies
it to real input. `get_system_natural_scroll()` is the platform's own
preference and `has_system_natural_scroll()` says whether the platform
reported one at all - see [Window & System](window-system.md).

## Cross-references

- [`events`](../events.md): the event filter system this page builds on.
- [`timers`](../animations/timers.md): scrolling momentum and drag auto-scroll run on reserved timers.
- [Drag & Drop](drag-and-drop.md): drags, which share the input pipeline.
