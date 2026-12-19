---
slug: dom/virtual-views
title: Virtual Views
language: en
canonical_slug: dom/virtual-views
audience: external
maturity: mature
guide_order: 54
topic_only: false
short_desc: A node that materialises lazily, for infinite lists and embedded sub-DOMs
prerequisites: [dom]
tracked_files:
  - core/src/dom.rs
  - core/src/callbacks.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:53:30Z
default-search-keys:
  - Dom
  - NodeType
  - VirtualViewCallback
  - VirtualViewCallbackInfo
  - VirtualViewCallbackReason
  - VirtualViewReturn
  - EdgeType
  - RefAny
  - LogicalPosition
---

# Virtual Views

## Introduction

A `VirtualView` is a node whose inner `Dom` is built on demand by a callback instead of during `layout()`.

Use it for subtrees that are too large or independent to rebuild every frame:

- Infinite lists and large tables
- Editors or canvases with dense layers
- Sub-DOMs that re-render independently of their parent tree

`layout()` creates the `VirtualView` node with `Dom::create_virtual_view`; the inner `Dom` is only constructed when the framework invokes the callback.

```rust,no_run
use azul::prelude::*;

struct ListData { 
    items: Vec<String> 
}

extern "C" 
fn render_list(mut data: RefAny, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let d = match data.downcast_ref::<ListData>() { 
        Some(d) => d, 
        None => return VirtualViewReturn::keep_current(info.materialized, info.virtual_rect) 
    };
    
    let items: Vec<Dom> = d.items.iter()
        .map(|s| Dom::create_li_with_text(s.clone()))
        .collect();
    let dom = Dom::create_ul().with_children(items);
    
    let row_h = 24.0_f32;
    let total = LogicalRect::create(
        LogicalPosition::zero(),
        LogicalSize::create(
            info.bounds.logical_size.width, 
            row_h * d.items.len() as f32
        )
    );
    
    VirtualViewReturn::with_dom(dom, total, total)
}

let list_state = RefAny::new(ListData { 
    items: vec!["A".into(), "B".into()] 
});
let _ = Dom::create_virtual_view(list_state, render_list);
```

## Two coordinate systems: rendered vs virtual

`VirtualViewReturn` separates the rendered slice (`materialized`) from the full scrollable extent (`virtual_rect`), allowing scrollbars to span large virtual ranges while only visible rows exist in the DOM.

```
┌───────────────────────────────────┐
│         Virtual Scroll Frame      │  ← virtual_rect
│                                   │    (infinite scroll: total logical height,
│  ┌─────────────────────────────┐  │     may be larger than actual content)
│  │       Scroll Frame          │  │  ← materialized
│  │    (actual content area)    │  │    (the rendered slice of the document)
│  │                             │  │
│  │  ┌───────────────────────┐  │  │
│  │  │    Screen Bounds      │  │  │  ← scroll clip size (= container inner size)
│  │  │   (visible window)    │  │  │    This is what the user sees.
│  │  │                       │  │  │
│  │  │   ← scroll offset →   │  │  │    Scroll offset shifts which part
│  │  │                       │  │  │    of the document is visible in
│  │  └───────────────────────┘  │  │    the clip rect.
│  │                             │  │
│  └─────────────────────────────┘  │
│                                   │
└───────────────────────────────────┘
```

`VirtualViewReturn` contains two `LogicalRect` values (`origin` and `size`):

- `materialized`: the bounding box of the returned DOM slice in virtual coordinates (`origin` is its top-left offset in virtual space).
- `virtual_rect`: the total virtual document bounds represented by the scrollbars (typically `origin` at `LogicalPosition::zero()`).

When all content is rendered, `materialized` and `virtual_rect` are equal. For a virtualized slice (such as rows 10..30 of a 1,000,000-row table):

- `materialized.size`: `(width, 20 * row_height)`
- `materialized.origin`: `(0, 10 * row_height)`
- `virtual_rect.size`: `(width, 1_000_000 * row_height)`
- `virtual_rect.origin`: `(0, 0)`

The framework sizes scrollbars from `virtual_rect`, positions the inner DOM at `materialized.origin`, and re-invokes the callback when scrolling approaches or leaves `materialized`.

## Why the callback was invoked

`info.reason` (`VirtualViewCallbackReason`, defined in `core/src/callbacks.rs`) identifies why the callback ran:

- `InitialRender`: first mount of the `VirtualView`, or after `layout()` rebuilt the parent tree without a matching version. Return content here.
- `DomRecreated`: triggered explicitly by `CallbackInfo::trigger_virtual_view_rerender` or `trigger_all_virtual_view_rerender`.
- `BoundsExpanded`: container bounds grew beyond `materialized`. Fires once per expansion.
- `EdgeScrolled(EdgeType)`: the viewport scrolled within `200.0` px (`EDGE_THRESHOLD` in `layout/src/managers/virtual_view.rs`) of an edge of `materialized` where `virtual_rect` continues (`Top`, `Bottom`, `Left`, `Right`). Fires once per edge approach until scroll moves away.
- `ScrollBeyondContent`: a scrollbar drag or programmatic scroll (such as `CallbackInfo::scroll_to`) moved the viewport completely outside `materialized` into an unrendered region of `virtual_rect`.

Relayouts of the same parent DOM (animations, restyles) do not invoke the callback. Resizing along a scrolled axis invokes it only when the container grows past `materialized`. Attaching a version with `Dom::with_virtual_view_version` also preserves the view when `layout()` rebuilds the parent with the same callback and version.

## Returning OptionDom::None

When scrolling stays inside the already-rendered `materialized` bounds or the inner DOM needs no changes, return `OptionDom::None` to keep the existing DOM and update only the rectangles:

```rust,ignore
fn render_table(data: &mut TableData, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    if data.already_rendered_area_covers(info.scroll_offset, info.bounds.logical_size) {
        return VirtualViewReturn {
            dom: OptionDom::None,                  // keep current DOM
            materialized: info.materialized,
            virtual_rect: info.virtual_rect,
        };
    }
    let new_dom = data.render_more_rows(info.scroll_offset, info.bounds.logical_size);
    /* ... */
    # VirtualViewReturn::keep_current(info.materialized, info.virtual_rect)
}
```

`VirtualViewReturn::keep_current(materialized, virtual_rect)` builds this return value directly and avoids rebuilding the inner DOM (`InitialRender` and `DomRecreated` are the paths that rebuild from scratch).

## A virtualised table, end to end

```rust,ignore
struct TableData {
    total_rows: usize,
    row_height: f32,
    visible_rows: Vec<Row>,        // currently rendered
    first_visible_row: usize,
}

extern "C" fn table_render(
    mut data: RefAny,
    info: VirtualViewCallbackInfo,
) -> VirtualViewReturn {
    let mut tdata = match data.downcast_mut::<TableData>() {
        Some(d) => d,
        None => return VirtualViewReturn::keep_current(info.materialized, info.virtual_rect),
    };
    let container_h = info.bounds.logical_size.height;
    let scroll_y = info.scroll_offset.y;

    // Which rows should we render?
    let first = (scroll_y / tdata.row_height) as usize;
    let count = (container_h / tdata.row_height).ceil() as usize + 2; // +2 buffer

    tdata.visible_rows = tdata.fetch_rows(first, count);
    tdata.first_visible_row = first;

    let rows: Vec<Dom> = tdata.visible_rows.iter().map(|r| {
        Dom::create_div()
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(r.text.clone()))
            .with_css(&format!("height: {}px;", tdata.row_height))
    }).collect();
    let dom = Dom::create_div().with_children(rows);

    VirtualViewReturn {
        dom: OptionDom::Some(dom),
        materialized: LogicalRect::create(
            LogicalPosition::create(0.0, first as f32 * tdata.row_height),
            LogicalSize::create(
                info.bounds.logical_size.width,
                tdata.visible_rows.len() as f32 * tdata.row_height,
            ),
        ),
        virtual_rect: LogicalRect::create(
            LogicalPosition::zero(),
            LogicalSize::create(
                info.bounds.logical_size.width,
                tdata.total_rows as f32 * tdata.row_height,
            ),
        ),
    }
}
```

The scrollbar spans all rows via `virtual_rect` while the DOM holds only the visible slice plus buffer rows; the callback runs only on scroll threshold crossings, parent rebuilds, or container expansion.

## Pairing with merge callbacks

The `RefAny` data passed to `Dom::create_virtual_view` is held on the node and passed to every callback invocation, while the returned inner `Dom` is replaced on each rebuild.

If inner rows own heavy resources (such as decoders or GL textures), attach [`with_dataset(...)`](datasets.md) and a [merge callback](merge-callbacks.md) to each row so resources transfer across virtual view re-renders.

Use the outer `RefAny` to cache view state (last rendered range, fetchers, in-flight requests) so the callback can return `VirtualViewReturn::keep_current` when nothing changed. Pass a clone of a long-lived `RefAny` from `layout()` so that state survives parent tree rebuilds.
