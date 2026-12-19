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

Scroll containers handle wheel, trackpad, touch, and programmatic scrolling plus inertial momentum. For drag-and-drop gestures, see [Drag & Drop](drag-and-drop.md).

Scrolling attaches to any node configured with scrollable CSS `overflow` and emits filters documented in [events](../events.md).

## Making a node scrollable

Set `overflow`, `overflow-x`, or `overflow-y` to `scroll` or `auto` on a node whose content exceeds its padding box:

```rust,no_run
use azul::prelude::*;
let scroll_box = Dom::create_div()
    .with_css("width: 400px; height: 200px; overflow-y: scroll;");
```

- `visible` (default): content renders outside the box with no clip, scrollbar, or `Scroll` events.
- `hidden`: clips content with no scrollbar; wheel events do not scroll it, though `scroll_to` can.
- `scroll`: clips content and always displays scrollbars; wheel events scroll.
- `auto`: clips content and shows scrollbars only when content overflows; wheel events scroll.

`overflow-x` and `overflow-y` configure each axis independently; `overflow` sets both.

The scroll clip area is the node's padding box (border-box minus borders), and content size is the extent of its children.

### The viewport and focus

- **The window scrolls.** The root element's `overflow` applies to the viewport (`visible` behaves as `auto`), so content taller than the window scrolls.
- **Focus scrolls into view.** Focusing a node scrolls ancestor containers by the minimum amount required to reveal it.

## Reading scroll events

`HoverEventFilter::Scroll` fires on the hovered node for each wheel or trackpad delta. `ScrollStart` and `ScrollEnd` bracket the gesture.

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

Query scroll state inside a callback via `CallbackInfo`:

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

`get_scroll_offset()` reads the hit node's scroll offset; `ScrollState::scroll_position` holds the live position.

## Scrolling programmatically

`CallbackInfo::scroll_to` queues a scroll position applied after the callback returns:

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

`position` is in the container's content coordinates (`(0, 0)` is top-left).

## Hit-test order

Hit testing checks nodes front-to-back. Scroll events route to the innermost scroll container under the pointer that can still scroll in the input direction.

## Smooth and momentum scrolling

`scroll_to` jumps immediately; `scroll_to_animated` eases using spring physics. Trackpad and wheel deltas accumulate per frame, and momentum drives inertia after a fling via internal timers.

`-azul-overflow-scrolling: touch` enables touch momentum with rubber-banding. `overscroll-behavior: contain` stops scroll chaining to parent containers.

## More methods

**Reading** - `get_scroll_offset` returns the hit node's offset. `get_scroll_state(dom_id, node_id)`, `get_scroll_delta(dom_id, node_id)`, `get_scroll_offset_for_node`, and `get_scroll_node_info` query a specific node; see [Node Tree & Hit Testing](node-tree.md).

**Scrolling** - `scroll_to(dom_id, node_id, position)` jumps, `scroll_to_animated(dom_id, node_id, target)` eases, and `scroll_to_unclamped` permits overscroll coordinates past content bounds. `scroll_node_into_view(node, options)` (`ScrollIntoViewOptions::nearest()`) and `scroll_active_cursor_into_view()` reveal a node or caret.

**Finding the container** - `find_scroll_target(dom_id, node_id)` returns the nearest scroll container (including the node itself); `find_scroll_parent` returns the nearest scrollable ancestor.

**Platform** - `get_natural_scroll()` reflects the effective natural-scroll setting (`AppConfig::natural_scroll`). `get_system_natural_scroll()` and `has_system_natural_scroll()` read the OS setting; see [Window & System](window-system.md).

## Cross-references

- [`events`](../events.md): the event filter system this page builds on.
- [`timers`](../animations/timers.md): scrolling momentum and drag auto-scroll run on reserved timers.
- [Drag & Drop](drag-and-drop.md): drags, which share the input pipeline.
