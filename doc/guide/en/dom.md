---
slug: dom
title: Document Object Model
language: en
canonical_slug: dom
audience: external
maturity: mature
guide_order: 50
topic_only: false
short_desc: Node types, hierarchy, and CSS scoping
tracked_files:
  - core/src/dom.rs
  - core/src/styled_dom.rs
  - core/src/xml.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:53:30Z
default-search-keys:
  - Dom
  - FastDom
  - VirtualView
  - NodeData
  - contenteditable
---

# Document Object Model

`layout()` returns a `Dom` describing the UI tree for the current application state. Two rules define how `Dom` trees behave:

1. **The `Dom` is consumed when `layout()` returns.** There are no node handles and no mutation observers. A callback modifies individual nodes through `CallbackInfo` methods such as `change_node_text`, `set_css_property`, or `insert_child_node`, which the framework applies after the callback returns. To change the tree structure, `layout()` returns a new `Dom`, and the framework diffs it against the previous tree to migrate state such as focus and cursor position.
2. **Node hierarchy is stored separately from node data.** Internally, `Dom` resolves into a `StyledDom` with flat `NodeHierarchyItemVec` and `NodeDataVec` arrays plus a `CssPropertyCachePtr` compact cache. Because of this layout, `CallbackInfo` APIs identify nodes with a `DomNodeId` (`(DomId, NodeId)` pair) rather than reference-counted handles.

## Construction

You can construct a `Dom` with recursive builders, with `DomBuilder`, or by parsing XML.

### Recursive Construction

Build a tree by chaining `Dom` constructors and child methods:

```rust,no_run
let my_dom = Dom::create_div()
    .with_id("container".into())
    .with_class("panel".into())
    .with_child(Dom::create_p_with_text("Hello World"))
    .with_child(Button::create("Click Me".into()).dom());
```

For large lists or tables, `DomBuilder` writes directly into flat arenas without per-node heap allocations:

```rust,no_run
let mut builder = DomBuilder::create();
builder.open(NodeType::Div);
builder.add_id("container".into());
builder.add_class("panel".into());
builder.open(NodeType::P);
builder.add_text("Hello World".into());
builder.close();
builder.add_dom(Button::create("Click Me".into()).dom());
let my_dom = builder.finish();
```

### Parsing

`Xml::from_str` parses XML into an `Xml` tree, and `Dom::create_from_parsed_xml` converts it into a `Dom`:

```rust,no_run
let xml_text = "<html><body><div class=\"panel\">Hello World</div></body></html>";
let parsed = Xml::from_str(xml_text.into()).into_result().unwrap();
let dom: Dom = Dom::create_from_parsed_xml(parsed);
```

`Dom::create_from_parsed_xml` resolves built-in HTML and SVG tags and collects `<style>` blocks into scoped `Css` stylesheets on the resulting `Dom`. `Xml::from_str` validates XML syntax (requiring closed root and non-void tags) while supporting HTML void elements and implied end tags; use `Xml::create_from_html` for lenient HTML parsing. For defining reusable component schemas, see [Components](architecture/components.md).

## Node Attributes

`Dom` and `NodeData` provide methods to configure attributes, styling, callbacks, datasets, and focus:

- **`.with_id(id)`** / **`.with_class(class)`**: sets CSS ID and class attributes for selector matching.
- **`.with_marker(OptionString)`**: attaches an app-defined marker string without affecting node equality or CSS matching. Callbacks resolve it to a `DomNodeId` with `CallbackInfo::get_node_id_by_marker`.
- **`.with_css(css)`**: parses a CSS stylesheet (including `@media`, `@container`, `:hover`, and class selectors) and scopes it to the node's subtree. Attach global rules to `Dom::create_body()`. Stacked stylesheets resolve last-added-wins, and parent stylesheets can style descendants.
- **`.with_callback(filter, data, callback)`**: registers a callback for an `EventFilter` with a `RefAny` state value.
- **`.with_dataset(OptionRefAny)`**: attaches a `RefAny` dataset to the node. Pair with `.with_merge_callback(cb)` to carry state across `Dom` rebuilds.
- **`.with_tab_index(TabIndex)`**: makes a node focusable and sets tab order (`TabIndex::Auto`, `TabIndex::OverrideInParent(u32)`, or `TabIndex::NoKeyboardFocus`).

## Text Editing

Setting `.with_contenteditable(true)` marks any node as editable; [`TextInput`](https://azul.rs/ui/widgets/#w-TextInput) uses this flag on its container along with a tab index. The framework handles cursor rendering, text selection, editing keys, IME composition, and clipboard operations.

A raw `NodeType::Text` node (`Dom::create_text_do_not_use_without_block_level_wrapper`) is always inline and owns no box rect, so wrap editable text in a block-level element such as `<p>` via `Dom::create_p_with_text`.

```rust,no_run
let input = Dom::create_p_with_text("Edit this text").with_contenteditable(true);
```

Pending edits apply after callbacks return. A callback can inspect them (for example via `CallbackInfo::get_text_changeset` or `CallbackInfo::get_document_edit_clone`) and cancel application with `info.prevent_default()`.

## Virtual Views

`DomBuilder` avoids per-node heap allocations for large static trees. When only the visible slice of a large dataset should exist in the DOM, or when a sub-DOM should update without rebuilding the parent tree, use a `VirtualView`.

`Dom::create_virtual_view` reserves bounds in the outer layout tree and invokes a callback on demand to build the inner `Dom`. [`ProgressBar`](https://azul.rs/ui/widgets/#w-ProgressBar) uses a `VirtualView` to update its fill without triggering a full outer layout rebuild.

```rust,no_run
// Creates a virtual view that updates its visual representation on demand
let progress = Dom::create_virtual_view(RefAny::new(my_state), my_progress_callback);
```

The callback receives a `VirtualViewCallbackInfo` containing `reason: VirtualViewCallbackReason` (`InitialRender`, `DomRecreated`, `BoundsExpanded`, `EdgeScrolled`, `ScrollBeyondContent`) and `scroll_offset: LogicalPosition`.
