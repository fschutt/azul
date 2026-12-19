---
slug: layout/grid
title: Grid
language: en
canonical_slug: layout/grid
audience: external
maturity: mature
guide_order: 84
topic_only: false
short_desc: Two-axis container layout with tracks and areas
prerequisites: [layout]
tracked_files:
  - css/src/props/layout/grid.rs
  - css/src/props/layout/spacing.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:49:28Z
default-search-keys:
  - Dom
  - Css
  - CssProperty
  - StyledDom
---

# Grid

## Overview

`display: grid` lays out children on a two-dimensional grid of explicit columns
and rows. Tracks (`grid-template-columns` / `grid-template-rows`) decide where
the lines go; placement properties (`grid-column`, `grid-row`) decide which
cells each child occupies.

```html
<div style='display: grid;
            grid-template-columns: 200px 1fr 200px;
            grid-template-rows: auto 1fr auto;
            gap: 12px;
            height: 400px;'>
   <header style='grid-column: 1 / 4;'>header</header>
   <nav>nav</nav>
   <main>main</main>
   <aside>aside</aside>
   <footer style='grid-column: 1 / 4;'>footer</footer>
 </div>
```

## Track sizing

`grid-template-columns` and `grid-template-rows` accept a space-separated list of track sizes:

- `<length>` (`100px`, `2em`, `30%`): fixed track size.
- `Nfr` (`1fr`, `0.5fr`, `2.5fr`): fraction of remaining free space.
- `auto`: content-driven sizing.
- `min-content`, `max-content`: intrinsic bounds.
- `minmax(<min>, <max>)`: clamped track range.
- `fit-content(<length>)`: equivalent to `min(max-content, max(min-content, <length>))`.

```html
<div style='display: grid;
            grid-template-columns: 100px 1fr minmax(200px, 2fr) auto;'>
   ...
 </div>
```

### repeat()

`repeat(N, <track-list>)` expands inline up to `10,000` repetitions:

- `repeat(3, 1fr)` -> `1fr 1fr 1fr`
- `repeat(2, 100px 1fr)` -> `100px 1fr 100px 1fr`
- `100px repeat(2, 1fr) auto` -> `100px 1fr 1fr auto`

## grid-template-areas

Names rectangular grid regions using quoted row strings (`.` denotes an unnamed cell):

```html
<div style='display: grid;
            grid-template-columns: 200px 1fr 200px;
            grid-template-rows: 80px 1fr 60px;
            grid-template-areas:
              "header header header"
              "nav    main   aside"
              "footer footer footer";
            gap: 8px;'>
   <header style='grid-area: header;'>...</header>
   <nav    style='grid-area: nav;'>...</nav>
   <main   style='grid-area: main;'>...</main>
   <aside  style='grid-area: aside;'>...</aside>
   <footer style='grid-area: footer;'>...</footer>
 </div>
```

Every row string must have the same column count, and each named area must form a single rectangle.

## Item placement: grid-column / grid-row

`grid-column` and `grid-row` accept `<start> / <end>`:

- `auto`: auto-place in next free track.
- `2`: start at line 2, span 1 track.
- `2 / 4`: span from line 2 to line 4.
- `2 / span 3`: start at line 2, span 3 tracks.
- `span 2`: span 2 tracks with auto start.
- `header / footer`: named grid lines.
- `-1`: last grid line, counting backwards.

```html
<div style='grid-column: 1 / -1;'>full-width header</div>
<div style='grid-row: 2; grid-column: 2 / span 2;'>main content</div>
```

Use `grid-area: <name>` to place an item into an area from `grid-template-areas`.

## Auto-placement

Unplaced items fill open cells according to `grid-auto-flow`:

- `row` (default): row-major order.
- `column`: column-major order.
- `row dense` / `column dense`: backfills earlier gaps.

Implicit tracks created by overflow placement are sized by `grid-auto-rows` and `grid-auto-columns`.

## gap, row-gap, column-gap

`gap: <row> <column>` (or individual `row-gap` / `column-gap`) spaces grid tracks without child margins:

```html
<div style='display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 16px 8px;'>
   ...
 </div>
```

## Alignment

Grid aligns items and tracks along both axes:

- Row (cross) axis: container `align-items`, item override `align-self`.
- Column (main) axis: container `justify-items`, item override `justify-self`.
- Whole-track alignment: `align-content` and `justify-content`.

`justify-items` defaults to `stretch` (`start`, `end`, `center` also supported); `justify-self` defaults to `auto`.

## Recipes

### Holy grail layout

```azul-render screenshot=grid-holy-grail width=480 height=320 subtitle="Header / nav / main / aside / footer with grid-template-areas"
<body style="font-family: sans-serif;">
  <div style="display: grid;
              grid-template-columns: 100px 1fr 100px;
              grid-template-rows: 60px 1fr 50px;
              grid-template-areas: 'h h h' 'n m a' 'f f f';
              gap: 4px;
              height: 300px; padding: 8px;">
    <div style="grid-area: h; background: #818cf8; padding: 8px;">header</div>
    <div style="grid-area: n; background: #c4b5fd; padding: 8px;">nav</div>
    <div style="grid-area: m; background: #ddd6fe; padding: 8px;">main</div>
    <div style="grid-area: a; background: #c4b5fd; padding: 8px;">aside</div>
    <div style="grid-area: f; background: #818cf8; padding: 8px;">footer</div>
  </div>
</body>
```

### Card grid

```azul-render screenshot=grid-cards width=480 height=240 subtitle="Auto-flowing cards in a 3-column grid"
<body style="font-family: sans-serif;">
  <div style="display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 12px; padding: 8px;">
    <div style="background: #fef3c7; padding: 16px;">card 1</div>
    <div style="background: #fde68a; padding: 16px;">card 2</div>
    <div style="background: #fcd34d; padding: 16px;">card 3</div>
    <div style="background: #fef3c7; padding: 16px;">card 4</div>
    <div style="background: #fde68a; padding: 16px;">card 5</div>
    <div style="background: #fcd34d; padding: 16px;">card 6</div>
  </div>
</body>
```

### Responsive minmax

```azul-render screenshot=grid-minmax width=480 height=200 subtitle="Tracks that clamp to a range with minmax()"
<body style="font-family: sans-serif;">
  <div style="display: grid; grid-template-columns: minmax(120px, 1fr) 2fr minmax(80px, 200px); gap: 8px; padding: 8px;">
    <div style="background: #a7f3d0; padding: 12px;">120 → 1fr</div>
    <div style="background: #6ee7b7; padding: 12px;">2fr</div>
    <div style="background: #34d399; padding: 12px;">80 → 200</div>
  </div>
</body>
```

## Default values at a glance

- `grid-template-columns` defaults to `none`.
- `grid-template-rows` defaults to `none`.
- `grid-template-areas` defaults to `none`.
- `grid-auto-flow` defaults to `row`.
- `grid-auto-columns` defaults to `auto`.
- `grid-auto-rows` defaults to `auto`.
- `grid-column` and `grid-row` default to `auto / auto`.
- `justify-items` defaults to `stretch`.
- `justify-self` defaults to `auto`.
- `align-items` defaults to `stretch`.
- `align-self` defaults to `auto`.
- `gap` defaults to `0`.
