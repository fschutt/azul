---
slug: layout/inline
title: Inline Layout
language: en
canonical_slug: layout/inline
audience: external
maturity: mature
guide_order: 82
topic_only: false
short_desc: Text flow, word breaks, writing modes, multi-column
prerequisites: [layout/blocks]
tracked_files:
  - css/src/props/layout/text.rs
  - css/src/props/layout/wrapping.rs
  - css/src/props/layout/fragmentation.rs
  - css/src/props/layout/column.rs
  - css/src/props/layout/display.rs
  - css/src/props/basic/font.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:49:28Z
default-search-keys:
  - Dom
  - Css
  - CssProperty
  - StyledDom
---

# Inline Layout

## Overview

Inline content lays out sequentially along the inline axis inside a block formatting context, wrapping across lines when reaching the available width. `display: inline` ignores `width` and `height` and splits across line breaks; `display: inline-block` accepts `width` and `height` and stays atomic on a line.

```html
<p>
  Inline:
  <span style='display: inline; background: #fef3c7;'>span</span> wraps with text.
  Inline-block:
  <span style='display: inline-block; width: 80px; background: #c4b5fd;'>fixed-width</span>
  is sized like a block but flows inline.
</p>
```

## Choosing between inline and inline-block

- `inline`: ignores `width`/`height`, splits across lines (prose spans, links).
- `inline-block`: honors `width`/`height`, stays unsplit on one line (tags, badges, buttons).

`inline-flex` and `inline-grid` behave as inline boxes externally while laying out children as flex or grid.

## How text becomes lines

Set text and box properties via CSS on containers or text nodes; layout handles glyph shaping, line breaking, bidirectional reordering, and positioning.

## Wrapping: white-space, word-break, overflow-wrap

`white-space`:

- `normal` (default): collapses whitespace, wraps.
- `pre`: preserves whitespace; wraps only at explicit newlines.
- `nowrap`: collapses whitespace, never wraps.
- `pre-wrap`: preserves whitespace and wraps.
- `pre-line`: collapses spaces/tabs, preserves newlines, wraps.
- `break-spaces`: preserves whitespace and allows breaks at every space.

`word-break`:

- `normal` (default): uses standard word break boundaries.
- `break-all`: allows breaks between any two characters.
- `keep-all`: forbids breaks inside CJK sequences.
- `break-word`: deprecated alias.

`overflow-wrap`: `normal`, `anywhere`, or `break-word`.

`hyphens: none | manual | auto` controls soft-hyphen and dictionary hyphenation. `auto` uses US English hyphenation patterns by default; enable the `text_layout_hyphenation_all` crate feature on `azul-layout` to bundle all 82 supported languages.

```css
.code { white-space: pre; tab-size: 4em; }
.tag  { white-space: nowrap; }
.body { hyphens: auto; word-break: normal; overflow-wrap: anywhere; }
```

## Spacing and metrics

- `line-height`: `normal` (`120%` default), unitless factor, `<length>`, or `<percentage>`.
- `letter-spacing`: `<length>` added between glyphs (default `0px`).
- `word-spacing`: `<length>` added between words (default `0px`).
- `tab-size`: number or `<length>` width per tab stop (default `8em`).
- `vertical-align`: aligns inline boxes vertically within the line box (`baseline` default).

```css
.body { line-height: 150%; letter-spacing: 0.02em; }
pre   { tab-size: 4em; }
```

`vertical-align` accepts `baseline`, `top`, `middle`, `bottom`, `sub`, `super`, `text-top`, `text-bottom`, `<percentage>`, or `<length>`. The line height covers the tallest aligned item; `vertical-align` moves items within that line box.

## Direction and writing modes

`direction` sets inline base direction:

- `ltr` (default): left-to-right.
- `rtl`: right-to-left.

`unicode-bidi` configures explicit embedding or isolation overrides alongside UBA reordering.

`writing-mode` swaps block and inline axes:

- `horizontal-tb` (default): horizontal lines stacked top-to-bottom.
- `vertical-rl`: vertical lines stacked right-to-left.
- `vertical-lr`: vertical lines stacked left-to-right.

Logical properties (`padding-inline-start`, `padding-inline-end`, margin equivalents, and grid/flex axes) re-orient automatically with `writing-mode` and `direction`.

```html
<div style='writing-mode: vertical-rl; height: 200px;'>
  Vertical CJK-style flow, top-to-bottom right-to-left.
</div>
```

## Multi-column

`column-count`, `column-width`, `column-gap`, `column-span`, `column-fill`, and `column-rule*` split block content into columns:

```css
article { column-count: 2; column-gap: 24px; column-rule: 1px solid #ccc; }
```

- `column-count`: integer or `auto`.
- `column-width`: `<length>` or `auto`.
- `column-gap`: `<length>`.
- `column-rule`: `<width> <style> <color>`.
- `column-span`: `none` or `all`.
- `column-fill`: `balance` (default) or `auto`.

## Pagination and fragmentation

Fragmentation properties control page and column breaks for paginated/PDF output:

- `page-break-before` / `page-break-after` (`break-before` / `break-after`): `auto`, `always`, `avoid`, `left`, `right`.
- `break-inside`: `auto`, `avoid`, `avoid-page`, `avoid-column`.
- `widows`, `orphans`: minimum line counts at fragment boundaries (default `2`).
- `box-decoration-break`: `slice` or `clone`.

## Floats and clear

`float` (`left | right | none`) and `clear` (`left | right | both | none`) float boxes within block containers and clear floated siblings.

## Recipes

### Wrapping prose

```azul-render screenshot=inline-prose width=480 height=200 subtitle="Default inline flow with hyphens: auto"
<body style="font-family: serif; padding: 16px;">
  <p style="line-height: 150%; hyphens: auto; text-align: justify;">
    Inline text wraps, justifies, and hyphenates across the full
    paragraph rather than line by line.
  </p>
</body>
```

### Inline tags / chips

```azul-render screenshot=inline-tags width=480 height=140 subtitle="display: inline-block tags inside flowing text"
<body style="font-family: sans-serif; padding: 16px;">
  <p style="line-height: 1.8;">
    A paragraph with
    <span style="display: inline-block; padding: 2px 8px; background: #fef3c7; border-radius: 12px;">tag</span>
    and another
    <span style="display: inline-block; padding: 2px 8px; background: #ddd6fe; border-radius: 12px;">chip</span>
    placed inline with the prose.
  </p>
</body>
```

### Two-column article

```azul-render screenshot=inline-multicol width=520 height=200 subtitle="column-count: 2 with column-gap and column-rule"
<body style="font-family: serif; padding: 16px;">
  <article style="column-count: 2; column-gap: 24px; column-rule: 1px solid #ccc;">
    Long-form prose that flows naturally across two balanced columns.
    column-fill: balance is the default. Content splits evenly between
    columns instead of filling the first one before moving on.
  </article>
</body>
```

## Default values at a glance

- `display` defaults to `block`. Override to `inline` or `inline-block` per element.
- `white-space` defaults to `normal`.
- `word-break` defaults to `normal`.
- `overflow-wrap` defaults to `normal`.
- `hyphens` defaults to `manual`.
- `direction` defaults to `ltr`.
- `writing-mode` defaults to `horizontal-tb`.
- `line-height` defaults to `120%`.
- `letter-spacing` defaults to `0px`.
- `word-spacing` defaults to `0px`.
- `tab-size` defaults to `8em`.
- `vertical-align` defaults to `baseline`.
- `column-count` defaults to `auto`.
- `column-fill` defaults to `balance`.
- `column-rule` defaults to `medium none currentColor`.
- `widows` and `orphans` default to `2`.
