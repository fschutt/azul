---
slug: styling/properties
title: CSS Properties
language: en
canonical_slug: styling/properties
audience: external
maturity: mature
guide_order: 71
topic_only: false
short_desc: Reference of every CSS property azul recognises
prerequisites: [styling]
tracked_files:
  - css/src/props/basic/angle.rs
  - css/src/props/basic/color.rs
  - css/src/props/basic/direction.rs
  - css/src/props/basic/font.rs
  - css/src/props/basic/length.rs
  - css/src/props/basic/pixel.rs
  - css/src/props/basic/time.rs
  - css/src/props/style/azul_exclusion.rs
  - css/src/props/style/background.rs
  - css/src/props/style/border.rs
  - css/src/props/style/border_radius.rs
  - css/src/props/style/box_shadow.rs
  - css/src/props/style/content.rs
  - css/src/props/style/effects.rs
  - css/src/props/style/filter.rs
  - css/src/props/style/lists.rs
  - css/src/props/style/scrollbar.rs
  - css/src/props/style/selection.rs
  - css/src/props/style/text.rs
  - css/src/props/style/transform.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - Css
  - CssProperty
  - StyleBoxShadow
  - StyleFilterVec
  - StyleCursor
  - StyleMixBlendMode
  - BorderStyle
  - ColorU
  - PixelValue
  - PercentageValue
  - AngleValue
  - CssDuration
  - FloatValue
---

# CSS Properties

## Overview

The properties azul recognises, grouped by what they style. Each entry lists
the syntax and the Rust type the parser produces.

## Value primitives

- Length (px/em/rem/...) accepts `12px`, `1.5em`, or `100%`. Type `PixelValue`.
- Length (no percent) accepts `4px` or `2em`. Type `PixelValueNoPercent`.
- Percentage accepts `50%`. Type `PercentageValue`.
- Angle accepts `90deg`, `0.5turn`, `1.57rad`, or `100grad`. Type `AngleValue`.
- Time accepts `200ms`, `0.3s`, or `5t`. Type `CssDuration`. `t` is a **tick**
  (one frame at the nominal 60Hz rate): it expresses a duration without assuming
  a real clock, so `caret-animation-duration: 5t` flips on exactly the 5th frame
  on any machine. `t` rather than `fr`, because `fr` is CSS grid's flex unit.
- Color accepts `#fff`, `#1a2b3c`, `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`, named colors, and `currentcolor`. Type `ColorU`.
- System color accepts `system:accent`, `system:text`, `system:background`, and so on. Type `ColorOrSystem`.
- System font accepts `system:ui`, `system:monospace`, `system:title`, and so on. Type `StyleFontFamily::SystemType`.
- Float accepts `1.5` or `0`. Type `FloatValue`.

Length units: `px`, `em`, `rem`, `pt`, `pc`, `cm`, `mm`, `in`, `vw`, `vh`,
`vmin`, `vmax`, `%`, `ex`, `ch`. Angle units: `deg`, `rad`, `grad`,
`turn`, `%`.

Bare `0` is accepted for any length without a unit. Bare numbers without
a unit are interpreted as degrees for angle properties.

## CSS-wide keywords

Every property accepts `auto`, `none`, `initial`, `inherit`, `unset`, and
`revert` in addition to its typed value (`CssPropertyValue<T>`). Some
properties only accept a subset (`border-style` ignores `auto`,
`font-family` rejects `initial`, etc.) but the parser is permissive and
the cascade handles the rest.

## Box model

- `width`, `height`, `min-width`, `min-height`, `max-width`, `max-height` accept a length, `auto`, `min-content`, `max-content`, or `fit-content`. Types `LayoutWidth`, `LayoutHeight`, and so on.
- `padding`, `padding-top`, `padding-right`, `padding-bottom`, `padding-left` accept a length. Type `LayoutPadding*`.
- `margin`, `margin-top`, `margin-right`, `margin-bottom`, `margin-left` accept a length or `auto`. Type `LayoutMargin*`.
- `box-sizing` accepts `content-box` or `border-box`. Type `LayoutBoxSizing`.
- `display` accepts `block`, `inline`, `inline-block`, `flex`, `inline-flex`, `grid`, `inline-grid`, `none`, or `inherit`. Type `LayoutDisplay`.
- `position` accepts `static`, `relative`, `absolute`, `fixed`, or `sticky`. Type `LayoutPosition`.
- `top`, `right`, `bottom`, `left` accept a length or `auto`. Types `LayoutTop` and so on.
- `overflow`, `overflow-x`, `overflow-y` accept `visible`, `hidden`, `scroll`, `auto`, or `clip`. Type `LayoutOverflow`.
- `z-index` accepts an integer. Type `LayoutZIndex`.

`width: auto` and `height: auto` defer to the layout algorithm.
`min-content`, `max-content`, and `fit-content` derive from intrinsic
sizing.

## Background

`background` is a shorthand for `background-color` and `background-image`.
Multiple comma-separated layers stack from front to back.

```css
background: linear-gradient(to right, #1976d2, #42a5f5);
background: radial-gradient(circle at 30% 30%, #fff, #999);
background: conic-gradient(from 0deg, red, yellow, green, blue, red);
background: url('chrome.png'), #f0f0f0;
```

- `background` (shorthand) accepts a color, gradient, image, or multiple layers. Type `StyleBackgroundContentVec`.
- `background-color` accepts a color. Type `ColorU`.
- `background-image` accepts `linear-gradient(...)`, `radial-gradient(...)`, `conic-gradient(...)`, `url(...)`, or `none`. Type `StyleBackgroundContent`.
- `background-position` accepts a length pair or `top`/`bottom`/`left`/`right`/`center`. Type `StyleBackgroundPosition`.
- `background-size` accepts a length pair, `cover`, `contain`, or `auto`. Type `StyleBackgroundSize`.
- `background-repeat` accepts `repeat`, `repeat-x`, `repeat-y`, `no-repeat`, `round`, or `space`. Type `StyleBackgroundRepeat`.

Gradient direction accepts angles (`90deg`), `to <side>` syntax
(`to top right`), or corner directions.

```azul-render screenshot=styling-gradients width=480 height=200 subtitle="Linear, radial, and conic backgrounds"
<html>
<head><style>
body { font-family: sans-serif; padding: 16px; background: white; display: flex; gap: 12px; }
.cell { width: 140px; height: 140px; border-radius: 8px; }
.lin { background: linear-gradient(135deg, #1976d2, #42a5f5); }
.rad { background: radial-gradient(circle at 30% 30%, #fff, #777); }
.con { background: conic-gradient(from 0deg, red, yellow, green, blue, red); }
</style></head>
<body><div class="cell lin"></div><div class="cell rad"></div><div class="cell con"></div></body>
</html>
```

## Border

- `border` (shorthand) accepts width, style, and color. Sets all four sides.
- `border-width`, `border-{top,right,bottom,left}-width` accept `thin`, `medium`, `thick`, or a length. Type `StyleBorder*Width`.
- `border-style`, `border-{top,right,bottom,left}-style` accept `none`, `solid`, `double`, `dotted`, `dashed`, `hidden`, `groove`, `ridge`, `inset`, or `outset`. Type `BorderStyle`.
- `border-color`, `border-{top,right,bottom,left}-color` accept a color. Type `StyleBorder*Color`.
- `border-radius`, `border-{top-left,top-right,bottom-left,bottom-right}-radius` accept a length. Type `StyleBorder*Radius`.

`border` shorthand expands to all four sides. `border-top` etc. expand to
the three properties of one side.

## Box shadow and filter

- `box-shadow` accepts `<x> <y> [blur] [spread] [color] [inset]`. Type `StyleBoxShadow`.
- `text-shadow` accepts `<x> <y> [blur] [color]`. Type `StyleBoxShadow`.
- `filter` accepts `blur(<len>)`, `brightness(<%>)`, `contrast(<%>)`, `grayscale(<%>)`, `hue-rotate(<angle>)`, `invert(<%>)`, `opacity(<%>)`, `saturate(<%>)`, `sepia(<%>)`, and `drop-shadow(...)`. Type `StyleFilterVec`.
- `backdrop-filter` accepts the same values as `filter`. Type `StyleFilterVec`.
- `mix-blend-mode` accepts `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference`, `exclusion`, `hue`, `saturation`, `color`, or `luminosity`. Type `StyleMixBlendMode`.

`box-shadow` accepts multiple comma-separated shadows. The first one is on
top.

## Text

```css
font-family: 'Inter', sans-serif;
font-size: 16px;
font-weight: 600;
line-height: 1.5;
color: #222;
text-align: justify;
letter-spacing: 0.02em;
text-decoration: underline;
```

- `color` accepts a color. Type `StyleTextColor`.
- `font-family` accepts a comma-separated list of names, a generic family (`sans-serif`, `serif`, `monospace`, `cursive`, `fantasy`), or `system:ui`. Type `StyleFontFamilyVec`.
- `font-size` accepts a length or percentage. Type `StyleFontSize`.
- `font-weight` accepts `100`-`900`, `normal`, `bold`, `bolder`, or `lighter`. Type `StyleFontWeight`.
- `font-style` accepts `normal`, `italic`, or `oblique`. Type `StyleFontStyle`.
- `line-height` accepts a unitless number, length, or percentage. Type `StyleLineHeight`.
- `letter-spacing` accepts a length. Type `StyleLetterSpacing`.
- `word-spacing` accepts a length. Type `StyleWordSpacing`.
- `tab-size` accepts an integer or length. Type `StyleTabSize`.
- `text-align` accepts `left`, `right`, `center`, `justify`, `start`, or `end`. Type `StyleTextAlign`.
- `text-decoration` accepts `none`, `underline`, `overline`, `line-through`, or combinations. Type `StyleTextDecoration`.
- `text-transform` accepts `none`, `uppercase`, `lowercase`, `capitalize`, or `full-width`. Type `StyleTextTransform`.
- `text-orientation` accepts `mixed`, `upright`, or `sideways`. Type `StyleTextOrientation`.
- `direction` accepts `ltr` or `rtl`. Type `StyleDirection`.
- `white-space` accepts `normal`, `nowrap`, `pre`, `pre-wrap`, or `pre-line`. Type `StyleWhiteSpace`.
- `word-break` accepts `normal`, `break-all`, or `keep-all`. Type `StyleWordBreak`.
- `overflow-wrap` accepts `normal`, `break-word`, or `anywhere`. Type `StyleOverflowWrap`.
- `hyphens` accepts `none`, `manual`, or `auto`. Type `StyleHyphens`.
- `-azul-hyphenation-language` accepts a BCP 47 tag. Type `StyleHyphenationLanguage`.

System font keywords resolve through `SystemFontType`. See [System Themes](themes.md).

## Transforms and 3D

- `transform` accepts `translate(<len>, <len>)`, `translateX/Y/Z`, `scale(<n>, <n>)`, `scaleX/Y/Z`, `rotate(<angle>)`, `rotateX/Y/Z`, `skew(<angle>, <angle>)`, `matrix(...)`, `matrix3d(...)`, and `perspective(<len>)`. Type `StyleTransformVec`.
- `transform-origin` accepts a length pair. Type `StyleTransformOrigin`. Default `50% 50%`.
- `perspective-origin` accepts a length pair. Type `StylePerspectiveOrigin`.
- `backface-visibility` accepts `visible` or `hidden`. Type `StyleBackfaceVisibility`.

Transform functions multiply left to right (applying to coordinates right to left) around `transform-origin` (`50% 50%` by default; percentages resolve against the element's own box). For example, `perspective(800px) rotateX(30deg)` rotates first and then projects with perspective.

## Flexbox and grid

The flexbox and grid syntax follows standard CSS. See [Layout](../layout.md) for the full reference:

- `flex` (shorthand) accepts `<grow> <shrink> <basis>`.
- `flex-direction` accepts `row`, `row-reverse`, `column`, or `column-reverse`. Type `LayoutFlexDirection`.
- `flex-wrap` accepts `nowrap`, `wrap`, or `wrap-reverse`. Type `LayoutFlexWrap`.
- `flex-grow`, `flex-shrink` accept a float. Types `LayoutFlexGrow` and `LayoutFlexShrink`.
- `flex-basis` accepts a length, `auto`, or `content`. Type `LayoutFlexBasis`.
- `align-items`, `align-self` accept `start`, `end`, `center`, `stretch`, `baseline`, `flex-start`, or `flex-end`; `align-content` accepts `space-between` and `space-around` instead of `baseline`. Types `LayoutAlignItems`, `LayoutAlignSelf`, `LayoutAlignContent`.
- `justify-content` accepts `start`, `end`, `center`, `flex-start`, `flex-end`, `space-between`, `space-around`, or `space-evenly`; `justify-items`, `justify-self` accept `start`, `end`, `center`, or `stretch`. Types `LayoutJustifyContent`, `LayoutJustifyItems`, `LayoutJustifySelf`.
- `gap`, `row-gap`, `column-gap` accept length values. Type `LayoutGap`.
- `grid-template-rows`, `grid-template-columns` accept a track list with `fr`, `auto`, or length values.
- `grid-row`, `grid-column` accept `<start> / <end>`.
- `grid-area` accepts a shorthand or named area.

## Effects

- `opacity` accepts `0.0`-`1.0` or a percentage. Type `StyleOpacity`.
- `visibility` accepts `visible`, `hidden`, or `collapse`. Type `StyleVisibility`.
- `cursor` accepts `default`, `pointer`, `text`, `move`, `crosshair`, `wait`, `help`, `grab`, `grabbing`, `progress`, `cell`, `col-resize`, `row-resize`, `e-resize`, `n-resize`, `s-resize`, `w-resize`, `se-resize`, and related resize cursors. Type `StyleCursor`.
- `object-fit` accepts `fill`, `contain`, `cover`, `none`, or `scale-down`. Type `StyleObjectFit`.
- `object-position` accepts a length pair. Type `StyleObjectPosition`.
- `aspect-ratio` accepts `<n>` or `<n> / <m>`. Type `StyleAspectRatio`.

`StyleCursor` maps to native system cursors on each platform.

## Lists

- `list-style-type` accepts `none`, `disc`, `circle`, `square`, `decimal`, `decimal-leading-zero`, `lower-roman`, `upper-roman`, `lower-alpha`, `upper-alpha`, `lower-greek`, or `upper-greek`. Type `StyleListStyleType`.
- `list-style-position` accepts `inside` or `outside`. Type `StyleListStylePosition`.

## Scrolling

- `overscroll-behavior`, `overscroll-behavior-x`, `overscroll-behavior-y` accept `auto`, `contain`, or `none`.
- `scrollbar-gutter` controls reserved gutter space for scrollbars. Type `ScrollbarGutter`.
- `scrollbar-width` accepts `auto`, `thin`, `none`, or a length. Type `ScrollbarWidth`.
- `scrollbar-color` accepts `<thumb> <track>`. Type `StyleScrollbarColor`.
- `-azul-scrollbar-track`, `-azul-scrollbar-thumb`, `-azul-scrollbar-button`, `-azul-scrollbar-corner`, `-azul-scrollbar-resizer`, `-azul-scrollbar-visibility`, `-azul-scrollbar-fade-delay`, `-azul-scrollbar-fade-duration` configure individual scrollbar parts and fade timing.

## Selection appearance (Azul)

- `-azul-selection-background-color` accepts a color. Type `SelectionBackgroundColor`.
- `-azul-selection-color` accepts a color. Type `SelectionColor`.
- `-azul-selection-radius` accepts a length. Type `SelectionRadius`.

By default, selection colors follow the platform `SystemStyle` palette (see [System Themes](themes.md)).

## Generated content

- `content` accepts a string, `none`, `normal`, or keyword content. Type `Content`.
- `counter-reset`, `counter-increment`, `counter-set` manage CSS counters (`CounterReset`, `CounterIncrement`, `CounterSet`).
- `quotes` sets locale quote pairs (`StyleQuotes`).
- `string-set` captures named strings (`StringSet`).

`::before`, `::after`, and `::marker` pseudo-elements generate inline and box content during layout.

## Animation and transitions

Property transitions and mount/unmount keyframe animations use `animation`, `-azul-animation-in`, and `-azul-animation-out` (plus `@keyframes` blocks). See [Animations](../animations.md):

- `animation`: `<name> <duration> [<delay>] [<timing>] [infinite | <count>] [no-clip]` transitions changes (`all` or a named property) across DOM rebuilds.
- `-azul-animation-in`: `<name> <duration> [<delay>] [<timing>] [infinite | <count>]` plays when a node mounts.
- `-azul-animation-out`: `<name> <duration> [<delay>] [<timing>]` plays when a node unmounts.
- `caret-animation-duration`: sets text caret blink timing.

## Azul-specific properties

- `-azul-exclusion-margin` accepts a number of pixels without a unit, for all four sides. Type `StyleExclusionMargin`.
- `-azul-hyphenation-language` accepts a BCP 47 tag. Type `StyleHyphenationLanguage`.
- `shape-inside`, `shape-outside`, `clip-path` accept `inset(...)`, `circle(...)`, `ellipse(...)`, `polygon(...)`, `path(...)`, `url(...)`, or `none`. Types `ShapeInside`, `ShapeOutside`, `ClipPath`.

`-azul-exclusion-margin` configures text wrap clearance around floated or positioned exclusion boxes.
