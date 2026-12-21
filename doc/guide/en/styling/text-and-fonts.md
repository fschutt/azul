---
slug: styling/text-and-fonts
title: Styling Text
language: en
canonical_slug: styling/text-and-fonts
audience: external
maturity: wip
guide_order: 73
topic_only: false
short_desc: Font family, size, weight, alignment, decoration, and the system font keywords
prerequisites: [styling]
tracked_files:
  - css/src/props/basic/font.rs
  - css/src/props/layout/text.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:49:28Z
default-search-keys:
  - FontRef
  - StyleFontFamily
  - StyleFontSize
  - StyleFontWeight
  - StyleFontStyle
  - PixelValue
  - LayoutTextJustify
  - Direction
---

# Styling Text

## Overview

Text styling combines font selection (`font-family`, `font-size`, `font-weight`, `font-style`), OpenType features (`font-feature-settings`, `font-variation-settings`), alignment, justification, wrapping, and line metrics.

## font-family

`StyleFontFamily` is one of:

- `System(name)`: family name string such as `"Arial"` or `"Times New Roman"`.
- `SystemType(SystemFontType)`: platform role such as `system:ui` or `system:monospace:bold`.
- `File(url)`: font file URL such as `url(/fonts/Inter.ttf)`.
- `Ref(FontRef)`: pre-loaded `FontRef` handle (from Rust, not CSS).

`font-family` takes a comma-separated fallback list; each face is checked in order during glyph fallback:

```css
body { font-family: "Inter", system:ui, sans-serif; }
code { font-family: system:monospace, "SF Mono", Menlo, monospace; }
```

### system: fonts

`system:<role>[:<variant>]` resolves to the platform's preferred face:

- `system:ui`, `system:ui:bold`
- `system:monospace`, `system:monospace:bold`, `system:monospace:italic`
- `system:title`, `system:title:bold`
- `system:menu`
- `system:small`
- `system:serif`, `system:serif:bold`

Unknown `system:` names keep the literal string as a `StyleFontFamily::System` family.

### FontRef and pre-loaded fonts

`FontRef` is a reference-counted handle around parsed font data for sharing loaded fonts from Rust.

## font-size

`StyleFontSize` wraps a `PixelValue`. Default is `12pt` (`16px`).

```css
h1 { font-size: 28px; }
p  { font-size: 1em; }
small { font-size: 80%; }
```

`em` and `%` resolve against the parent `font-size`; `rem` resolves against the root element.

## font-weight

`StyleFontWeight` accepts:

- `lighter`: lighter than parent (`StyleFontWeight::Lighter`).
- `bolder`: heavier than parent (`StyleFontWeight::Bolder`).
- Any numeric OpenType weight in `1.0..=1000.0` (including `normal` -> `400`, `bold` -> `700`, and intermediate weights such as `450` or `550`), stored as `StyleFontWeight::Number(FloatValue)`.

## font-style

`StyleFontStyle`:

```rust,ignore
StyleFontStyle::Normal           // upright (default)
StyleFontStyle::Italic           // italic face
StyleFontStyle::Oblique(angle)   // oblique by degrees (-90deg..=90deg)
```

## text-align

Horizontal alignment within the line box:

- `start` (default): left in LTR, right in RTL.
- `end`: right in LTR, left in RTL.
- `left` / `right`: physical side regardless of direction.
- `center`: centered.
- `justify`: stretched across the line (controlled by `text-justify`).

## text-justify

`LayoutTextJustify` controls `text-align: justify`:

- `auto` (default): script-appropriate justification.
- `none`: disables justification (`justify` behaves as `start`).
- `inter-word`: adds space between words.
- `inter-character`: distributes space between characters.
- `distribute`: legacy alias mapped to `inter-character`.

## Line metrics

- `line-height` (`StyleLineHeight`): `normal` (`120%` default), unitless multiplier (`1.5`), length (`24px`), or percentage (`150%`).
- `letter-spacing`: length added between glyphs (default `0px`).
- `word-spacing`: length added between words (default `0px`).
- `tab-size`: number or length width of tab stops (default `8em`).
- `font-feature-settings` and `font-variation-settings`: OpenType tags and variable axes (up to 64 entries per declaration).

```css
.body { line-height: 150%; letter-spacing: 0.02em; }
pre   { tab-size: 4em; }
```

## Wrapping and breaks

`white-space`:

- `normal` (default): collapses whitespace and wraps.
- `pre`: preserves whitespace; wraps only at explicit breaks.
- `nowrap`: collapses whitespace; no line wrapping.
- `pre-wrap`: preserves whitespace and wraps.
- `pre-line`: collapses spaces/tabs, preserves newlines, and wraps.
- `break-spaces`: preserves whitespace and allows breaks at every space.

`word-break` and `overflow-wrap`:

```rust,ignore
StyleWordBreak::Normal      // default
StyleWordBreak::BreakAll    // allow break between any two characters
StyleWordBreak::KeepAll     // forbid break inside CJK sequences
StyleWordBreak::BreakWord   // deprecated alias for normal + overflow-wrap: anywhere

StyleOverflowWrap::Normal   // break only at allowed break points
StyleOverflowWrap::Anywhere // break anywhere to prevent overflow
StyleOverflowWrap::BreakWord
```

`hyphens: none | manual | auto` enables soft-hyphen breaking (`auto` uses the hyphenation data of the nearest `lang` attribute, or of `-azul-hyphenation-language` where it is set).

## Direction and writing mode

```rust,ignore
StyleDirection::Ltr   // left-to-right (default)
StyleDirection::Rtl   // right-to-left

StyleUnicodeBidi      // bidi isolation or override for inline elements
```

Set `writing-mode` on block containers for vertical text. See [Inline and Text Flow](../layout/inline.md#direction-and-writing-modes).

## Text decoration and selection

- `text-decoration`: `none`, `underline`, `overline`, `line-through`.
- `user-select`: `auto`, `text`, `none`, `all`.
- `vertical-align`: `baseline`, `top`, `middle`, `bottom`, `sub`, `super`, `text-top`, `text-bottom`, `<percentage>`, or `<length>`.

Set `user-select: none` on buttons and interactive labels to prevent drag or double-click text selection.

## Recipes

### Heading and body

```azul-render screenshot=text-heading width=480 height=200 subtitle="A heading and paragraph using system fonts"
<body style="font-family: system:ui, sans-serif; padding: 16px;">
  <h1 style="font-size: 24px; font-weight: bold; margin: 0 0 8px 0;">Heading</h1>
  <p style="font-size: 14px; line-height: 150%; margin: 0;">
    Body text rendered at 14px with 150% line-height. Long enough to wrap on
    a 480px-wide line.
  </p>
</body>
```

### Justified paragraph

```azul-render screenshot=text-justify width=400 height=200 subtitle="text-align: justify with default text-justify: auto"
<body style="font-family: serif; padding: 16px;">
  <p style="text-align: justify; line-height: 140%; font-size: 14px;">
    Justified text spreads each line to fill the box. The last line keeps its
    natural alignment because text-align-last defaults to auto.
  </p>
</body>
```

### Mixed weights

```azul-render screenshot=text-weights width=400 height=200 subtitle="lighter / normal / bold weights side by side"
<body style="font-family: system:ui; padding: 16px; font-size: 16px;">
  <p style="font-weight: 300;">Light weight (300)</p>
  <p style="font-weight: normal;">Normal weight (400)</p>
  <p style="font-weight: 600;">Semi-bold (600)</p>
  <p style="font-weight: bold;">Bold (700)</p>
</body>
```

## Default values at a glance

- `font-family`: platform default (`serif`).
- `font-size`: `12pt` (`16px`).
- `font-weight`: `normal` (`400`).
- `font-style`: `normal`.
- `line-height`: `normal` (`120%`).
- `letter-spacing`: `0px`.
- `word-spacing`: `0px`.
- `tab-size`: `8em`.
- `text-align`: `start`.
- `text-justify`: `auto`.
- `white-space`: `normal`.
- `word-break`: `normal`.
- `overflow-wrap`: `normal`.
- `hyphens`: `manual`.
- `direction`: `ltr`.
- `text-decoration`: `none`.
- `user-select`: `auto`.
- `vertical-align`: `baseline`.
