---
slug: dom/datasets
title: Datasets
language: en
canonical_slug: dom/datasets
audience: external
maturity: mature
guide_order: 52
topic_only: false
short_desc: Attaching state to a node for navigation and per-instance state
prerequisites: [dom]
tracked_files:
  - core/src/dom.rs
  - core/src/callbacks.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:53:30Z
default-search-keys:
  - Dom
  - NodeData
  - RefAny
  - DomNodeId
  - CallbackInfo
  - with_dataset
  - get_dataset
  - get_first_child
  - get_last_child
  - get_next_sibling
  - get_previous_sibling
  - get_hit_node
---

# Datasets

## Introduction

A dataset is an optional `RefAny` attached to a single node with `Dom::with_dataset(OptionRefAny)`. The framework stores it without reading its contents and returns it to callbacks via `info.get_dataset(node_id)`.

Use a dataset for per-node state tied to a node's presence in the tree: marker structs for shared callback dispatch, or per-instance widget fields. When `layout()` rebuilds the tree, unmerged datasets drop with their old nodes.

For widgets that own resources expensive to recreate (a video decoder, a GL texture, a socket), pair the dataset with a merge callback so reconciliation transfers the `RefAny` to the new node instead of dropping it. See [Merge Callbacks](merge-callbacks.md).

## Attaching a dataset

`Dom::with_dataset(OptionRefAny)` attaches a dataset (`OptionRefAny::Some(RefAny::new(value))`) or clears it (`OptionRefAny::None`).

```rust,no_run
use azul::prelude::*;

struct EditorState { 
    text: String, 
    cursor: usize 
}

let state = RefAny::new(EditorState { 
    text: "hello".into(), 
    cursor: 0 
});

let _ = Dom::create_input_no_a11y("text".into(), "editor".into(), "hello".into())
    .with_dataset(OptionRefAny::Some(state));
```

`NodeData::set_dataset` is the underlying setter if you build
`NodeData` directly.

## Reading a dataset in a callback

`info.get_hit_node()` returns the target `DomNodeId`, and `info.get_dataset(node_id)` returns an `OptionRefAny`.

```rust,no_run
use azul::prelude::*;

struct EditorState { 
    text: String, 
    cursor: usize 
}

extern "C" fn on_keydown(_unused: RefAny, mut info: CallbackInfo) -> Update {
    let hit = info.get_hit_node();
    let mut ds = match info.get_dataset(hit).into_option() {
        Some(d) => d,
        None => return Update::DoNothing,
    };
    let mut state = match ds.downcast_mut::<EditorState>() {
        Some(s) => s,
        None => return Update::DoNothing,
    };
    state.text.push_str("...");
    Update::RefreshDom
}
```

`RefAny` borrows are checked dynamically: drop an active `downcast_ref` guard before calling `downcast_mut` on the same `RefAny`.

## Marker structs

A zero-field struct acts as a type tag so one callback can dispatch across multiple nodes without matching CSS classes or IDs.

```rust,no_run
use azul::prelude::*;

struct SaveButtonMarker;
struct CancelButtonMarker;

fn dialog_buttons() -> Dom {
    Dom::create_div()
        .with_child(
            Dom::create_button_no_a11y("Save".into())
                .with_dataset(OptionRefAny::Some(RefAny::new(SaveButtonMarker)))
                .with_callback(EventFilter::Hover(HoverEventFilter::MouseUp),
                               RefAny::new(()), on_dialog_click))
        .with_child(
            Dom::create_button_no_a11y("Cancel".into())
                .with_dataset(OptionRefAny::Some(RefAny::new(CancelButtonMarker)))
                .with_callback(EventFilter::Hover(HoverEventFilter::MouseUp),
                               RefAny::new(()), on_dialog_click))
}

extern "C" 
fn on_dialog_click(_unused: RefAny, mut info: CallbackInfo) -> Update {
    let hit = info.get_hit_node();
    let mut ds = match info.get_dataset(hit).into_option() {
        Some(d) => d,
        None => return Update::DoNothing,
    };
    if ds.downcast_ref::<SaveButtonMarker>().is_some() {
        // Save path.
    } else if ds.downcast_ref::<CancelButtonMarker>().is_some() {
        // Cancel path.
    }
    Update::RefreshDom
}
```

Both buttons share `on_dialog_click` and dispatch on the dataset's concrete type. A marker struct can also carry fields (such as row and column indices) so one callback handles an entire table.

```rust,no_run
use azul::prelude::*;

#[derive(Debug)]
struct RowMarker {
    row_id: u64,
    column: ColumnKind,
}

#[derive(Debug, Copy, Clone)]
enum ColumnKind { Name, Email, Avatar, DeleteButton }

fn row(row_id: u64, kind: ColumnKind, label: &str) -> Dom {
    Dom::create_td()
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(label))
        .with_dataset(OptionRefAny::Some(RefAny::new(RowMarker { row_id, column: kind })))
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseUp),
                       RefAny::new(()), on_cell_click)
}

extern "C" 
fn on_cell_click(_unused: RefAny, mut info: CallbackInfo) -> Update {
    let hit = info.get_hit_node();
    let mut ds = match info.get_dataset(hit).into_option() {
        Some(d) => d,
        None => return Update::DoNothing,
    };
    let marker = match ds.downcast_ref::<RowMarker>() {
        Some(m) => m,
        None => return Update::DoNothing,
    };
    let _ = marker.row_id;
    let _ = marker.column;
    Update::RefreshDom
}
```

`marker.row_id` and `marker.column` identify the clicked cell directly without walking the DOM tree.

## Walking the tree from a hit node

`CallbackInfo` provides navigation methods over the styled DOM hierarchy. Each takes a `DomNodeId` and returns `OptionDomNodeId`.

```rust,ignore
let hit = info.get_hit_node();

let parent = info.get_parent(hit);
let next   = info.get_next_sibling(hit);
let prev   = info.get_previous_sibling(hit);
let first  = info.get_first_child(hit);
let last   = info.get_last_child(hit);
```

`info.get_dataset(other_node_id)` reads any node's dataset, so a child callback can inspect an ancestor's state directly. `info.get_focused_node()` returns the currently focused `OptionDomNodeId` for keyboard-driven callbacks.

## Datasets are rebuilt every frame

Each `layout()` call builds a fresh `Dom` and fresh `RefAny` datasets, dropping unmerged datasets from the previous tree.

Any mutation written only into an unmerged dataset is lost on the next `layout()`. Write persistent state back to the application's `RefAny` model.

Zero-field marker structs have no destructor body, so their per-node cost is the `RefAny` allocation.

For resources that must survive rebuilds, attach a merge callback via `Dom::with_merge_callback`. See [Merge Callbacks](merge-callbacks.md).

Editable inputs use a double-update pattern: the input callback updates your application model while the engine preserves typed edits in an overlay until the rebuilt DOM renders matching text. See [Text Input and Selection](../events/text-input.md).

## What CallbackInfo exposes for dataset work

- `info.get_hit_node()` returns the `DomNodeId` of the target node.
- `info.get_dataset(node_id)` returns the `OptionRefAny` attached to any node.
- `info.get_focused_node()` returns the focused `OptionDomNodeId`, if any.
- `info.get_parent`, `get_next_sibling`, `get_previous_sibling`, `get_first_child`, and `get_last_child` navigate the styled DOM.
- `info.get_string_contents(node_id)` returns the text of a text node (`OptionString`), or `None` for any other node.

Drop any active `RefAny` borrow guard before calling a method that may re-borrow the same `RefAny`.
