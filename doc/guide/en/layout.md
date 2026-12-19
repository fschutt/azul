---
slug: layout
title: Layout
language: en
canonical_slug: layout
audience: external
maturity: mature
guide_order: 80
topic_only: false
short_desc: Overview of the layout solver
prerequisites: [styling]
tracked_files:
  - css/src/props/layout/mod.rs
  - css/src/props/layout/display.rs
  - css/src/props/layout/dimensions.rs
  - css/src/props/layout/spacing.rs
  - css/src/props/layout/wrapping.rs
  - css/src/props/layout/fragmentation.rs
  - css/src/props/layout/column.rs
  - css/src/props/layout/table.rs
  - css/src/props/layout/shape.rs
  - css/src/props/layout/flow.rs
  - layout/src/lib.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:49:28Z
default-search-keys:
  - Dom
  - Css
  - CssProperty
  - StyledDom
  - LayoutCallback
  - LayoutCallbackInfo
---

# Layout

## Overview

Azul implements W3C CSS box, inline, flexbox, grid, and table layout algorithms. Sub-pages cover each formatting mode:

- **Block**: stacked block boxes, sizing, positioning, overflow, and gaps. See [Blocks, Sizing, and Positioning](layout/blocks.md).
- **Inline**: text shaping, bidirectional runs, vertical writing modes, ruby annotations, and multi-column flow. See [Inline Layout](layout/inline.md).
- **Flex**: one-axis flexible containers. See [Flexbox](layout/flex.md).
- **Grid**: two-axis grid containers and areas. See [Grid](layout/grid.md).

General CSS layout references:

- [MDN - Box Model](https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Box_model): CSS box model reference (Azul implements the common property subset).
- [W3CSchools - Box Model](https://www.w3schools.com/css/css_boxmodel.asp): box model introduction.
- [Every Layout](https://every-layout.dev/rudiments/boxes/): visual layout primitives.

## Adding stylesheets

Attach CSS strings or parsed `Css` stylesheets directly to `Dom` nodes with `.with_css(...)` or `.with_component_css(...)`:

```rust
impl Dom {

    pub fn with_css(mut self, style: &str) -> Self {
        self.set_css(style);
        self
    }

    pub fn set_css(&mut self, style: &str) {
        self.add_component_css(Css::parse_scoped(style));
    }

    pub fn add_component_css(&mut self, css: Css) {
        self.css.push(css);
    }
}
```

Attached stylesheets are stored in order on each `Dom` node and evaluated in one cascade pass after `layout()` returns. Each stylesheet is scoped to its node's subtree (matching [BEM](https://css-tricks.com/bem-101/)-style component isolation without manual class prefixes), while XML documents parsed via `Dom::create_from_parsed_xml` also apply `<style>` blocks across the parsed tree.

`Dom::with_css` parses full scoped rulesets, including `@media`, `@container`, `:hover`, `:focus`, and `:active` blocks:

```rust
let dom = Dom::create_div()
    .with_css("
        @media (max-width: 600px) {
          * {
            background-color: lightblue;
          }
        }
    ");
```

Multiple `.with_css(...)` or `.with_component_css(...)` calls on the same node stack in push order: later stylesheets override earlier ones at equal specificity, allowing callers to override component defaults cleanly:

```rust
// red background gets stacked on top, replaces blue background
let dom = Dom::create_div()
    .with_css("background:blue")
    .with_css("background:red");
```

## Measuring layout

When building virtualized containers or custom positioning logic, you often need laid-out node geometry or scroll state across rebuilds. See [Virtual Views](dom/virtual-views.md) for returning lazy viewports via `VirtualViewReturn` (`materialized` and `virtual_rect`).

Inside event callbacks, `CallbackInfo` provides post-layout queries such as `get_node_rect`, `get_node_size`, `get_hit_node_layout_rect`, `get_scroll_offset_for_node`, and `scroll_to` / `scroll_to_animated`.

## Performance and relayouting

`Css::from_string` caches parsed stylesheets per thread and `StyledDom` caches resolved property values across rebuilds. During DOM reconciliation, changes are classified into `RelayoutScope` tiers (`None`, `IfcOnly`, `SizingOnly`, `Full`) and display-list damage so paint-only edits (such as colors, opacity, transforms, or `clip`) skip full layout.
