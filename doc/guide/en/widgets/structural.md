---
slug: widgets/structural
title: Structural Widgets
language: en
canonical_slug: widgets/structural
audience: external
maturity: wip
guide_order: 112
topic_only: false
short_desc: Panels, splitters, tab views, list views, tree views
prerequisites: [widgets]
tracked_files:
  - layout/src/widgets/list_view.rs
  - layout/src/widgets/ribbon.rs
  - layout/src/widgets/tabs.rs
  - layout/src/widgets/tree_view.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:54:43Z
default-search-keys:
  - TabHeader
  - TabHeaderState
  - ListView
  - TreeView
  - TreeViewNode
  - Ribbon
  - RibbonSection
  - RefAny
  - Update
---

# Structural Widgets

## Overview

The structural widgets are containers. They take other widgets or DOMs as
content and lay them out in tabbed, hierarchical, or tabular forms.

## Tabs

[`TabHeader`](https://azul.rs/ui/widgets/#w-TabHeader) is the clickable bar of labels. Compose it with your own content
DOM in a column flexbox so the header stays a fixed height and the content
fills the rest.

```rust,no_run
use azul::prelude::*;
extern "C" 
fn on_tab(
    _d: RefAny, 
    _i: CallbackInfo, 
    _s: TabHeaderState,
) -> Update {
    Update::RefreshDom
}

let labels = StringVec::from_vec(vec![
    "General".into(), 
    "Advanced".into()
]);
let dom = Dom::create_div()
    .with_child(
        TabHeader::create(labels)
            .with_active_tab(0)
            .with_on_click(RefAny::new(()), on_tab)
            .dom()
    )
    .with_child(Dom::create_p_with_text("Settings go here.".into()));
```

`TabHeader` keeps `active_tab: usize` and emits `TabHeaderState { active_tab }`
on click. The active state is driven externally; the widget does not toggle
itself. Your callback rebuilds the DOM with a new `active_tab`.

## TreeView

[`TreeView`](https://azul.rs/ui/widgets/#w-TreeView) renders a hierarchy where each node has a label, an optional list
of children, and per-node expanded/selected flags.

```rust,ignore
pub struct TreeViewNode {
    pub label:       AzString,
    pub children:    TreeViewNodeVec,
    pub icon:        AzString,
    pub badge:       AzString,
    pub is_expanded: bool,
    pub is_selected: bool,
    pub has_unloaded_children: bool,
}
```

Build the data with the chained `with_*` builders and convert in one call.

```rust,no_run
use azul::prelude::*;
extern "C" 
fn on_click(_d: RefAny, _i: CallbackInfo, _idx: usize) -> Update {
    Update::RefreshDom
}

let root = TreeViewNode::create("Project".into())
    .with_expanded(true)
    .with_child(TreeViewNode::create("src".into()).with_expanded(true)
        .with_child(TreeViewNode::create("main.rs".into()))
        .with_child(TreeViewNode::create("lib.rs".into())))
    .with_child(TreeViewNode::create("Cargo.toml".into()));

let dom = TreeView::create(root)
    .with_on_node_click(RefAny::new(()), on_click)
    .dom();
```

The `usize` argument to the click callback is the depth-first preorder index
of the clicked node, not a node ID. Map it back to your data by walking the
tree in the same order.

The widget draws the `is_expanded` and `is_selected` flags of the tree you
pass in. `with_on_node_toggle(data, fn)` fires when the user expands or
collapses a node. The callback receives the node index and the requested state.
Store the tree in your `RefAny`, change the flag inside the callback, and return
`Update::RefreshDom`.

For a tree with thousands of rows, `with_window(first_row, window_rows,
row_height)` builds only the rows of that window.

## ListView

[`ListView`](https://azul.rs/ui/widgets/#w-ListView) renders a tabular list with column headers and rows. The data
shape:

```rust,ignore
pub struct ListView {
    pub columns:        StringVec,
    pub rows:           ListViewRowVec,
    pub sorted_by:      OptionUsize,
    pub scroll_offset:  PixelValueNoPercent,
    pub content_height: OptionPixelValueNoPercent,
    pub column_context_menu: OptionMenu,
    pub on_lazy_load_scroll: OptionListViewOnLazyLoadScroll,
    pub on_column_click:     OptionListViewOnColumnClick,
    pub on_row_click:        OptionListViewOnRowClick,
    pub selected_row:   OptionUsize,
    pub first_row:      usize,
    pub total_rows:     usize,
    pub row_height:     usize,
    pub theme:          OptionUiTheme,
}
```

The widget supports lazy-loading. Pass an explicit `content_height` to size the
scroll region for unloaded rows, and use `on_lazy_load_scroll` to fetch more
data as the user scrolls.

`with_on_row_click(data, fn)` and `with_on_column_click(data, fn)` receive the
`ListViewState` and the index of the row or column. The rows are one Tab stop.
The Up, Down, Home and End keys move the selection and report it through
`on_row_click`.

For thousands of rows, hand the list a window of rows with
`with_window(first_row, total_rows, row_height)`. The list scrolls over the
whole range. When a scroll settles, `on_lazy_load_scroll` reports the rows in
view in the `first_visible_row` field of `ListViewState`, and your app rebuilds
with those rows.

## Ribbon

[`Ribbon`](https://azul.rs/ui/widgets/#w-Ribbon) is an Office-style ribbon: a tab bar where each tab contains one or
more titled `RibbonGroup`s. Groups separate themselves with vertical
dividers and stack their title below the content.

```rust,no_run
use azul::prelude::*;

let home = RibbonTab::create("Home".into())
    .with_group(RibbonGroup::create("Clipboard".into()).with_item(
        RibbonItem::LargeButton(RibbonButton::create("content_copy".into(), "Copy".into())),
    ))
    .with_group(RibbonGroup::create("Font".into()).with_item(
        RibbonItem::SmallButton(RibbonButton::create("".into(), "Bold".into())),
    ));

let view = RibbonTab::create("View".into())
    .with_group(RibbonGroup::create("Zoom".into()).with_item(
        RibbonItem::SmallButton(RibbonButton::create("".into(), "Zoom in".into())),
    ));

let dom = Ribbon::create(RibbonTabVec::from_vec(vec![home, view]))
    .dom();
```

`set_active_tab(idx)` clamps to the last valid index. The
`with_on_tab_click(data, fn)` callback receives the clicked tab index. Like
tabs, the widget is externally driven; rebuild your DOM with the new active
tab to switch.

## Picking the right container

- For flat tabs of independent panels, use `TabHeader` plus a content div.
- For ribbon-style tabs with named subsections, use `Ribbon`.
- For a hierarchical sidebar, use `TreeView`.
- For a tabular list (columns + rows), use `ListView`.
- For a large table with sorting, filtering and editing, use
  [`DataTable`](https://azul.rs/ui/widgets/#w-DataTable).

For ad-hoc layouts, plain `Dom::create_div` with flex CSS is almost always
shorter than wiring a widget. Reach for these widgets when you want the
platform-native look or the widget's specific event surface.
