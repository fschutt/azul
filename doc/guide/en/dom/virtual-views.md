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

A `VirtualView` is a single node. Its inner content comes from a separate
callback. That callback only runs when needed.

It's azul's iframe-equivalent. Use it when the inner content would be too
expensive to build every frame. Common cases:

- An infinite list.
- A 100,000-row table.
- An editor with heavy decoration layers.
- A panel that's logically independent from its surroundings.

The outer `Dom` containing the `VirtualView` is built inside `layout()` like
any other node. The inside isn't built until the framework calls the
callback.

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
    
    let dom: Dom = d.items.iter()
        .map(|s| Dom::create_li_with_text(s.clone()))
        .collect();
    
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
let cb = VirtualViewCallback { 
    cb: render_list, 
    ctx: OptionRefAny::None 
};
let _ = Dom::create_virtual_view(list_state, cb);
```

## Two coordinate systems: rendered vs virtual

The key idea is that the rendered size and the virtual size are separate
numbers. That's what lets a scrollbar pretend to span 30,000 rows while
only 30 rows actually live in the DOM.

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

`VirtualViewReturn` carries two rectangles, each a `LogicalRect` with an
`origin` and a `size`:

- `materialized` describes the actual rendered content. This is the box
  of DOM you're handing back. Its `origin` is where it sits in virtual
  coordinates.

- `virtual_rect` describes what the view pretends to be. Its `size` is
  the size the scrollbar represents. Its `origin` is
  `LogicalPosition::zero()`.

If every row is materialised, the rendered values match the virtual values.
The abstraction collapses to a plain scrollable subtree.

For a virtualised slice, say rows 10..30 of a million-row table:

- `materialized.size` is `(width, 20 * row_height)`. That's the 20 actual
  rows.
- `materialized.origin` is `(0, 10 * row_height)`. The rendered rows start
  at y = 10 * row_height in virtual coordinates.
- `virtual_rect.size` is `(width, 1_000_000 * row_height)`. The
  scrollbar represents the whole table.
- `virtual_rect.origin` is `(0, 0)`.

The framework paints the scrollbar from the size of `virtual_rect`. It
places the rendered DOM at the origin of `materialized`. If the user
scrolls near an edge of the rendered window or outside it, it re-invokes
the callback.

## Why the callback was invoked

Each invocation carries a `VirtualViewCallbackReason`. The variants are
defined in `core/src/callbacks.rs`:

- `InitialRender`. The first time the `VirtualView` appears, and again
  after `layout()` rebuilt the parent tree. You always return content
  here.

- `DomRecreated`. A callback asked for a re-render of the view with
  `CallbackInfo::trigger_virtual_view_rerender` or
  `trigger_all_virtual_view_rerender`. The callback has to rebuild.

- `BoundsExpanded`. The window grew. The view's bounds now exceed the
  size of its `materialized` rectangle. Time to enlarge the rendered
  content. This fires once per expansion.

- `EdgeScrolled(EdgeType)`. The user scrolled within approximately
  200 px of one of the four edges of the rendered content. Time to
  lazy-load more rows. `EdgeType` is one of `Top`, `Bottom`, `Left`,
  `Right`. Fires once per edge approach. The flag clears once the scroll
  moves away.

- `ScrollBeyondContent`. A scrollbar drag or a programmatic scroll (e.g.
  `CallbackInfo::scroll_to`) moved the visible window completely outside
  the `materialized` rectangle.

The callback does not fire on a relayout of the same parent DOM, such as
an animation frame or a restyle. A resize along an axis the view scrolls
fires it only when the box outgrows the `materialized` rectangle. A view
with a version (`Dom::with_virtual_view_version`) also stays when
`layout()` rebuilds the parent with the same callback and version. That's
the optimisation.

## Returning OptionDom::None

Sometimes the existing DOM is fine. The user scrolled, but stayed inside
the already-rendered area. Or the parent re-rendered without invalidating
the subtree.

Set `dom: OptionDom::None` in the return value. The previous DOM stays in
place. Only the scroll bounds are updated.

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

`VirtualViewReturn::keep_current(...)` is a shortcut for the same return
shape.

This is the cheapest re-invocation. The most expensive ones are
`InitialRender` and `DomRecreated`, since both rebuild from nothing.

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

    let dom: Dom = tdata.visible_rows.iter().map(|r| {
        Dom::create_div()
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(r.text.clone()))
            .with_css(&format!("height: {}px;", tdata.row_height))
    }).collect();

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

The user sees a scrollbar that represents all million rows. The DOM holds
about 25 row nodes. The callback runs only when the user scrolls near an
edge, the parent rebuilds, or the window grows. It doesn't run every
frame.

## Pairing with merge callbacks

The data parameter on a `VirtualView` is a `RefAny`. The framework keeps
it on the node and passes it to every invocation of the callback. The
inner `Dom` returned by the callback is rebuilt each time the callback
fires.

If the inner content owns expensive resources (per-row decoders, GL
textures), pair each row's root with [`with_dataset(...)`](datasets.md)
and a [merge callback](merge-callbacks.md). That way the resources
transfer when the table is re-rendered.

The outer `RefAny` is also a good place to keep live state: what was
rendered last time, the cached fetcher, in-flight requests. The callback
can look at that state before deciding whether to return `OptionDom::None`.
Pass a clone of one long-lived `RefAny` from `layout()`, so that this
state survives a rebuild of the parent tree.
