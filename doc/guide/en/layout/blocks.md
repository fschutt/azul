---
slug: layout/blocks
title: Simple Layout
language: en
canonical_slug: layout/blocks
audience: external
maturity: mature
guide_order: 81
topic_only: false
short_desc: Explains block formatting, sizing, positioning, the box model and how to handle overflowing content
prerequisites: [layout]
tracked_files:
  - css/src/props/layout/display.rs
  - css/src/props/layout/dimensions.rs
  - css/src/props/layout/position.rs
  - css/src/props/layout/spacing.rs
  - css/src/props/layout/overflow.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:49:28Z
default-search-keys:
  - Dom
  - Css
  - CssProperty
  - PixelValue
  - StyledDom
---

# Simple Layout

## Overview

Elements default to `display: block`: each box fills its container width, stacks vertically below siblings, and sizes via `width`, `height`, `padding`, `border`, and `margin`.

## display: block and inline-block

- `block` (default): full-width box that stacks vertically.
- `inline-block`: flows inline with text while honoring explicit `width` and `height`.
- `flex`: one-axis flex container. See [Flexbox](flex.md).
- `grid`: two-axis grid container. See [Grid](grid.md).
- `none`: removes the box from layout while keeping the node in the DOM.

`inline` layout is covered in [Inline and inline-block](inline.md). Table (`table`, `table-row`, `table-cell`), `list-item`, and `flow-root` display modes are also supported.

```html
<div style='display: block; padding: 16px; background: #e0e7ff;'>first</div>
<div style='display: block; padding: 16px; background: #ddd6fe;'>second</div>
```

## Sizing: width, height, and min- / max- constraints

`width` and `height` accept:

- `auto` (default): sizes from content or container rules.
- `<length>`: `px`, `pt`, `em`, `rem`, `vw`, `vh`, or `%`.
- `min-content`, `max-content`, `fit-content(<length>)`: intrinsic content sizing.
- `calc(<expr>)`: arithmetic expressions (see [`calc()`](#calc)).

`min-width` and `min-height` default to `auto`; `max-width` and `max-height` default to `none` (unconstrained).

```css
.card { width: 320px; min-height: 100px; max-width: 100%; }
.fluid { width: calc(50% - 20px); }
```

### box-sizing

- `content-box` (default): `width` and `height` exclude padding and border.
- `border-box`: `width` and `height` include padding and border.

### calc()

```css
.sidebar { width: calc(33.333% - 10px); }
.gutter  { width: calc((100% - 40px) / 3); }
```

Supported operators are `+`, `-`, `*`, and `/`. Unary minus is parsed after an operator or `(`.

## margin and padding

Padding insets inner content; margin separates boxes from neighbors:

```css
.card { padding: 12px 16px; margin: 0 auto; }
.tight { padding-top: 4px; padding-inline-start: 8px; }
```

Shorthand sides expand in standard 1/2/3/4-value order. Logical properties (`padding-inline-start`, `padding-inline-end`) follow `writing-mode` and `direction`.

Adjacent vertical margins on static block elements collapse per CSS rules; margins inside flex and grid containers do not collapse.

## position

- `static` (default): normal flow (`top`/`right`/`bottom`/`left` ignored).
- `relative`: laid out in normal flow, then shifted by offsets.
- `absolute`: positioned relative to the nearest non-`static` ancestor.
- `fixed`: positioned relative to the window viewport.
- `sticky`: flows in place until scrolled past an offset, then pins inside the nearest scroll container.

```html
<div style='position: relative;'>
   <div style='position: absolute; top: 8px; right: 8px;'>badge</div>
   container content
 </div>
```

### Offsets: top, right, bottom, left

Each offset accepts `<length>`, `<percentage>`, or `auto` (default). Percentages resolve against the containing block's width (`left`/`right`) or height (`top`/`bottom`). On `position: absolute` elements with `width: auto` or `height: auto`, specifying opposite offsets (`left` + `right` or `top` + `bottom`) stretches the box to fit.

```html
<div style='position: relative; height: 200px;'>
   <div style='position: absolute; top: 0; bottom: 0; right: 0; width: 60px;'>
     full-height sidebar
   </div>
 </div>
```

### position: sticky

Sticky boxes clamp to their offset edge within the nearest scrollable ancestor (`overflow: auto | scroll | hidden | clip`), or the viewport if none exists:

```html
<div style='overflow: auto; height: 300px;'>
   <h2 style='position: sticky; top: 0; background: white;'>section A</h2>
   <p>...long content...</p>
   <h2 style='position: sticky; top: 0; background: white;'>section B</h2>
   <p>...long content...</p>
 </div>
```

## z-index

- `auto` (default): shares the parent's stacking level.
- `<integer>`: sets stacking order on positioned elements and creates a new stacking context for descendants.

## overflow

`overflow`, `overflow-x`, and `overflow-y` control clipping and scroll containers:

- `visible` (default): unclipped, not scrollable.
- `hidden`: clips content; scrolls programmatically without scrollbars.
- `clip`: clips content; disallows scrolling (never creates a scroll container).
- `scroll`: clips content and always shows scrollbars.
- `auto`: clips content and shows scrollbars when content overflows.

### clip vs hidden

Both clip overflow, but `hidden` permits programmatic scrolling (`CallbackInfo::scroll_to`) whereas `clip` does not and honors `overflow-clip-margin`.

### Computed-value coupling

Per CSS Overflow 3, setting one axis to `scroll` or `auto` promotes `visible` on the other axis to `auto`, and setting one axis to `hidden` promotes `clip` on the other axis to `hidden`:

```text
overflow-x: visible, overflow-y: scroll  →  computed: auto / scroll
overflow-x: clip,    overflow-y: hidden  →  computed: hidden / hidden
overflow-x: visible, overflow-y: visible →  unchanged
```

### scrollbar-gutter

Reserves layout space for scrollbars: `auto` (default), `stable`, or `stable both-edges`.

```css
.pane { overflow-y: auto; scrollbar-gutter: stable; }
```

### overflow-clip-margin

Extends the clip box beyond `<visual-box>` (`padding-box` by default) when `overflow: clip` is active:

```css
.badge { overflow: clip; overflow-clip-margin: padding-box 4px; }
```

### The legacy clip: rect(...) property

`clip: rect(...)` clips `position: absolute` elements with per-edge `<length>` or `auto` bounds; prefer `clip-path` for new stylesheets.

```css
.overlay { position: absolute; clip: rect(0, 100px, 50px, 0); }
```

## gap, row-gap, column-gap

Adds spacing between flex and grid tracks (`gap` has no effect on plain block children):

```css
.grid { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 16px; }
.row  { display: flex; column-gap: 8px; row-gap: 4px; }
```

## Recipes

### Modal overlay

```azul-render screenshot=pos-modal width=480 height=300 subtitle="Modal centred over a fixed-position backdrop"
<body style="font-family: sans-serif;">
  <div style="position: relative; height: 280px; background: #f3f4f6;">
    <div style="position: absolute; top: 0; left: 0; right: 0; bottom: 0; background: rgba(0,0,0,0.4);"></div>
    <div style="position: absolute; top: 50%; left: 50%; width: 240px; height: 120px; margin-left: -120px; margin-top: -60px; background: white; padding: 16px;">
      <strong>Modal title</strong>
      <p>Modal body content.</p>
    </div>
  </div>
</body>
```

### Pinned header

```azul-render screenshot=pos-sticky width=400 height=300 subtitle="position: sticky pins the header within a scroll container"
<body style="font-family: sans-serif;">
  <div style="overflow: auto; height: 280px; border: 1px solid #ddd;">
    <h2 style="position: sticky; top: 0; background: #fef3c7; margin: 0; padding: 8px;">Sticky header</h2>
    <div style="height: 100px; padding: 8px;">row 1</div>
    <div style="height: 100px; padding: 8px; background: #f3f4f6;">row 2</div>
    <div style="height: 100px; padding: 8px;">row 3</div>
  </div>
</body>
```

### Layered badge

```azul-render screenshot=pos-badge width=320 height=160 subtitle="Absolute-positioned badge on a relatively-positioned card"
<body style="font-family: sans-serif;">
  <div style="position: relative; width: 240px; height: 120px; background: #ddd6fe; padding: 16px; margin: 16px;">
    card body
    <div style="position: absolute; top: -8px; right: -8px; background: #ef4444; color: white; padding: 4px 8px; border-radius: 4px;">NEW</div>
  </div>
</body>
```

### Default block flow

```azul-render screenshot=layout-block width=480 height=200 subtitle="Default block flow. Each element on its own line"
<body style="font-family: sans-serif;">
  <div style="background: #e0e7ff; padding: 8px;">first</div>
  <div style="background: #ddd6fe; padding: 8px;">second</div>
  <div style="background: #c4b5fd; padding: 8px;">third</div>
</body>
```

## Default values at a glance

- `display` defaults to `block`.
- `width` and `height` default to `auto`.
- `box-sizing` defaults to `content-box`.
- `min-width` and `min-height` default to `auto`.
- `max-width` and `max-height` default to `none`.
- `margin-*` and `padding-*` default to `0px`.
- `position` defaults to `static`.
- `top`, `right`, `bottom`, and `left` default to `auto`.
- `z-index` defaults to `auto`.
- `overflow-x` and `overflow-y` default to `visible`.
- `scrollbar-gutter` defaults to `auto`.
- `overflow-clip-margin` defaults to `padding-box 0px`.
