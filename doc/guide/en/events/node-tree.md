---
slug: events/node-tree
title: Node Tree & Hit Testing
language: en
canonical_slug: events/node-tree
audience: external
maturity: wip
guide_order: 65
topic_only: false
short_desc: Addressing nodes, walking the tree, geometry, and changing a node without a rebuild
prerequisites: [hello-world, events, events/callbacks]
tracked_files:
  - layout/src/callbacks.rs
  - layout/src/hit_test.rs
  - core/src/dom.rs
  - core/src/styled_dom.rs
default-search-keys:
  - CallbackInfo
  - DomNodeId
  - NodeHierarchyItemId
  - get_hit_node
  - get_node_rect
  - get_node_id_by_marker
  - change_node_text
  - override_node_css_properties
---

# Node Tree & Hit Testing

`CallbackInfo` inspects the laid-out DOM tree, resolves node geometry, and performs targeted in-place node mutations without calling `layout()`.

## Introduction

Methods on this page read the tree built by `layout()` or apply narrow in-place edits after the callback returns. Return `Update::RefreshDom` when `layout()` should rebuild the tree instead.

## Addressing a node

Node queries use either `DomNodeId` or a split `(DomId, NodeId)` pair:

**`DomNodeId`** bundles `(DomId, NodeId)`. `get_hit_node()` returns a `DomNodeId`, and most high-level inspection methods accept it:

```rust,ignore
let hit: DomNodeId = info.get_hit_node();
let rect = info.get_node_rect(hit);
```

**Split `(dom_id, node_id)`** methods read the node hierarchy directly and return `NodeHierarchyItemId` instead of `OptionDomNodeId`:

```rust,ignore
let parent = info.get_parent_node(dom_id, node_id);   // NodeHierarchyItemId
let parent = info.get_parent(some_dom_node_id);       // OptionDomNodeId
```

`NodeHierarchyItemId` encodes its own invalid/none sentinel; check it before indexing.

Single-DOM apps use `DomId::create_default()`. Sub-DOMs come from virtual views; `get_dom_ids()` returns all active `DomId`s.

## Which node fired

```rust,ignore
let hit = info.get_hit_node();                  // the node the event landed on
let deepest = info.get_deepest_hovered_node();  // innermost node under the cursor
let hovered = info.get_hovered_nodes();         // every node under the cursor
```

`get_hit_node()` returns the node receiving the dispatched event (which may be an ancestor during bubbling); `get_deepest_hovered_node()` returns the innermost node under the cursor.

When one callback serves multiple nodes, inspect the node's dataset to distinguish instances:

```rust,ignore
let hit = info.get_hit_node();
let me = match info.get_dataset(hit).into_option() {
    Some(d) => d,
    None => return Update::DoNothing,
};
```

To locate a different node from a callback, attach a marker string in `layout()` and resolve it with `get_node_id_by_marker`. Markers are ignored by CSS matching and node equality, so generating fresh markers per rebuild causes no `AfterMount` / `BeforeUnmount` churn:

```rust,ignore
// layout()
let marker = Uuid::short();
let bar = ProgressBar::create(0.0).dom().with_marker(Some(marker.clone()).into());

// callback
if let Some(node) = info.get_node_id_by_marker(marker).into_option() { /* ... */ }
```

`get_node_id_by_id_attribute(dom_id, id)` looks up a node by its CSS `id` attribute.

## Walking the tree

`get_parent`, `get_first_child`, `get_last_child`, `get_next_sibling`, and `get_previous_sibling` accept `DomNodeId` and return `OptionDomNodeId`. `get_all_children_nodes(dom_id, node_id)` returns all child `NodeHierarchyItemId`s, and `get_children_count(dom_id, node_id)` returns the child count.

`get_node_child_index_path(ancestor, node)` returns the child index path from `ancestor` to `node`, which remains valid across rebuilds when tree structure is stable.

## Geometry

```rust,ignore
let rect  = info.get_node_rect(node);              // position + size, laid out
let pos   = info.get_node_position(node);
let size  = info.get_node_size(node);
let bounds = info.get_node_hit_test_bounds(node);  // what hit testing uses
```

`get_node_rect` returns the laid-out rect; `get_node_hit_test_bounds` returns the pointer hit-test region (which can differ from the visual rect). `get_hit_node_rect()` and `get_hit_node_layout_rect()` return those for the hit node.

`measure_dom(dom, available)` lays out an unmounted `Dom` within `available` and returns its size; `measure_dom_shrink_to_fit(dom, bound)` measures its shrink-to-fit size (useful for sizing popups before mounting).

## Reading content and attributes

`get_node_text_content(node)`, `get_node_text_length(node)`, `get_node_tag_name(node)`, `get_node_classes(node)`, `get_node_id(node)`, and `get_node_attribute(node, name)` read the current styled DOM, including in-place mutations made by earlier callbacks.

## Changing a node without rebuilding

These methods mutate the active tree directly without calling `layout()` or running a full diff:

```rust,ignore
info.change_node_text(node, "42".into());
info.override_node_css_properties(dom_id, node_id, props);
info.change_node_image(dom_id, node_id, image, UpdateImageType::Background);
```

These mutations do not update your application model, so the next `Update::RefreshDom` overwrites them unless `layout()` produces the same values.

`insert_child_node` and `delete_node` perform targeted structural edits on the active tree; use `Update::RefreshDom` for larger changes.

## More methods

Everything else in this group, by what it answers.

**Addressing and identity** - `get_dom_ids`, `get_dom_subtree`,
`get_styled_dom_clone`, `get_node_id_by_id_attribute`,
`get_node_id_by_marker`, `get_node_child_index_path`.

**Relatives, split-pair form** - `get_parent_node`,
`get_first_child_node`, `get_last_child_node`, `get_next_sibling_node`,
`get_previous_sibling_node`, `get_all_children_nodes`,
`get_children_count`.

**Hit testing and hover** - `get_hit_node`, `get_hit_node_rect`,
`get_hit_node_layout_rect`, `get_deepest_hovered_node`,
`get_hovered_nodes`, `get_hovered_nodes_frames_ago`,
`get_cursor_relative_to_node`, `request_hit_test_update`.
`get_hovered_nodes_frames_ago(n)` is how a gesture looks back at what the
pointer was over before the current frame.

**Focus** - `is_node_focused`, `is_node_focused_for_seat`,
`get_focused_node`, `get_focused_node_for_seat`, `set_focus_to_node`. The
`_for_seat` forms take a seat id, because one window can have several
independent cursors; see [Pointer, Pen & Touch](pointer.md).

**Scrolling, per node** - `find_scroll_parent`, `get_scroll_node_info`,
`get_scroll_offset_for_node`, `scroll_node_into_view`. See
[Scrolling](scrolling.md).

**Text and selection, per node** - `get_node_cursor_position`,
`get_node_selection_ranges`, `node_has_selection`. See
[Text Selection](text-selection.md).

**Mutation** - `change_node_text`, `change_node_css_properties`,
`override_node_css_properties`, `change_node_image`,
`change_node_image_mask`, `set_node_ids_and_classes`, `insert_child_node`,
`delete_node`.

**Other** - `measure_dom`, `measure_dom_shrink_to_fit`,
`take_screenshot_of_node`, `open_menu_for_node`, `open_menu_for_hit_node`,
`is_node_drag_active`, `get_dragged_node`, `get_dataset`.
