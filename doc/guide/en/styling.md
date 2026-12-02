---
slug: styling
title: Styling with CSS
language: en
canonical_slug: styling
audience: external
maturity: mature
guide_order: 70
topic_only: false
short_desc: Stylesheets, selectors, and the cascade
prerequisites: [dom]
tracked_files:
  - css/src/lib.rs
  - css/src/css.rs
  - css/src/props/basic/angle.rs
  - css/src/props/basic/animation.rs
  - css/src/props/basic/color.rs
  - css/src/props/basic/direction.rs
  - css/src/props/basic/error.rs
  - css/src/props/basic/font.rs
  - css/src/props/basic/geometry.rs
  - css/src/props/basic/length.rs
  - css/src/props/basic/mod.rs
  - css/src/props/basic/parse.rs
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
  - css/src/props/style/mod.rs
  - css/src/props/style/scrollbar.rs
  - css/src/props/style/selection.rs
  - css/src/props/style/text.rs
  - css/src/props/style/transform.rs
  - css/src/system.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - Css
  - CssProperty
  - CssPropertyValue
  - DynamicCssProperty
  - StyledDom
  - Dom
  - AttributeMatchOp
  - with_css
  - with_css_property
  - with_class
  - with_id
---

# Styling with CSS

## Overview

A `Css` is a parsed stylesheet. You build one from a string, attach it to a
`Dom` subtree with `.with_component_css(css)`, and the cascade applies it on the next
layout pass. The dialect is a strict subset of standard CSS: tag, class, id,
and attribute selectors; descendant, child, sibling, and pseudo-class
combinators; the `@media`, `@os`, `@theme`, and `@lang` at-rules; and
shorthand properties for the common cases.

```rust,no_run
use azul::prelude::*;

let css = Css::from_string("
    body { font-family: sans-serif; padding: 20px; }
    .panel { background: #f0f0f0; border: 1px solid #ccc; padding: 12px; }
    .panel:hover { background: #e8e8e8; }
".into());

let _ = Dom::create_body()
    .with_child(Dom::create_div().with_class("panel".into()))
    .with_component_css(css);
```

```azul-render screenshot=styling-panel width=400 height=160 subtitle="A class-styled panel with hover-ready rules"
<html>
<head><style>
body { font-family: sans-serif; padding: 20px; background: white; }
.panel { background: #f0f0f0; border: 1px solid #ccc; padding: 12px; border-radius: 4px; }
</style></head>
<body><div class="panel">A panel with class-based styling</div></body>
</html>
```

## Two ways to attach styles

There is **one** CSS model, and it works like the web's [`@scope`][scope]:
every stylesheet is *scoped to the subtree of the node it is attached to*.

- **`Dom::with_css(s)`** — the main entry point. The CSS string is parsed
  into a `Css` struct and **pushed onto that node's `.css` vec**. The
  cascade selector-matches it against the node's subtree during the
  single per-frame pass. A string with selectors (`body { … } .btn { … }`)
  matches elements in the subtree; a bare-declaration string (`color: red`)
  parses to `* { color: red }`, so it applies to the whole subtree — and
  on a **leaf node (subtree length 1) that is exactly an "inline style."**
  There is no separate node-only path: inline *is* a one-node `@scope`.
- **`Dom::with_css_property(p)`** — programmatic single-property override
  for when you already hold a typed `CssProperty` and don't want to
  round-trip through string parsing. Highest priority short of `!important`.

```rust,no_run
use azul::prelude::*;

// 1. "Inline" — a bare-declaration string on a leaf node (subtree len 1)
let _ = Dom::create_div()
    .with_css("color: blue; padding: 4px; :hover { color: red; }");

// 2. A stylesheet scoped to a subtree — selectors match within it
let _ = Dom::create_body()
    .with_css(".btn { background: #1976d2; color: white; }")
    .with_child(
        Dom::create_button("Save", SmallAriaInfo::label("Save"))
            .with_class("btn".into())
    );
```

> **Note:** `with_css(&str)` parses a string; `with_component_css(Css)` takes
> a stylesheet you already parsed. Both are builder forms and both push onto
> the subtree's `.css` vec, which the cascade reads; `add_component_css` is
> the mutating twin for when you are not chaining.

Matching and inheritance happen once after `layout()` returns, in a single
cascade pass. [Where styles meet the DOM](#where-styles-meet-the-dom)
walks through the timing.

[scope]: https://developer.mozilla.org/en-US/docs/Web/CSS/@scope

For a static stylesheet shared across many nodes, build the `Css` once at
app startup and pass it through `style()`. Multiple `style()` calls stack.
A later one overrides earlier ones at equal specificity.

## Selectors

The selector language matches W3C Selectors Level 3 minus a few rarely-used
pseudo-classes:

- **Universal**: `*` matches every node.
- **Type**: `div`, `button`, `h1` match nodes whose tag matches.
- **Class**: `.panel` matches nodes with `with_class("panel")`.
- **Id**: `#sidebar` matches nodes with `with_id("sidebar")`.
- **Attribute**: `[lang]`, `[lang="en"]`, `[lang^="en"]` test attribute
  presence and match. The operators are `=`, `~=`, `|=`, `^=`, `$=`, `*=`
  (see `AttributeMatchOp`).
- **Descendant**: `nav a` matches an `<a>` anywhere under `<nav>`.
- **Child**: `nav > a` matches a direct `<a>` child of `<nav>`.
- **Adjacent sibling**: `h2 + p` matches a `<p>` immediately after `<h2>`.
- **General sibling**: `h2 ~ p` matches any `<p>` after `<h2>` at the
  same level.
- **Pseudo-class**: `:hover`, `:focus`, `:nth-child(2n+1)` are
  runtime-evaluated state.

## Pseudo-classes

State pseudo-classes evaluate on every frame:

- `:hover`: pointer is over the element.
- `:active`: pointer is pressed and over the element.
- `:focus`: element has keyboard focus.
- `:first`, `:last`: first or last child of its parent.
- `:nth-child(n)`, `:nth-child(2n+1)`, `:nth-child(odd)`, `:nth-child(even)`: positional.
- `:lang(en)`: system locale matches the BCP 47 prefix.
- `:backdrop`: the containing window is unfocused. Use it for inactive-window styling.
- `:dragging`, `:drag-over`: drag-and-drop states.

These run without re-parsing the stylesheet.

## At-rules

Conditional rule blocks. The condition is evaluated per frame, so changing
the system theme or rotating a window adapts without re-cascading.

```rust,no_run
use azul::prelude::*;

let _ = Dom::create_div().with_css("
    color: black;
    @theme dark { color: white; }
    @os linux { font-family: 'Cantarell'; }
    @os windows { font-family: 'Segoe UI'; }
    @os macos { font-family: '.SF NS'; }
    @media (max-width: 600px) { font-size: 14px; }
");
```

- `@os <name>` / `@os(<name>)` matches the host platform. Names:
  `windows`, `macos`, `linux`, `android`, `ios`, `apple` (macOS+iOS),
  `web`, `any`.
- `@os(<family>:<de>)` narrows to a Linux desktop environment. DEs:
  `gnome`, `kde`, `xfce`, `unity`, `cinnamon`, `mate`. Example:
  `@os(linux:gnome) { ... }`.
- `@os(<family> <op> <version>)` narrows to an OS version. Operators:
  `>=`, `<=`, `=`. Examples: `@os(windows >= win-11)`,
  `@os(macos = sonoma)`.
- `@os(<family>:<de> <op> <version>)` combines DE with a version.
  Example: `@os(linux:gnome > 40)`.
- `@theme <variant>`: `dark` and `light` match the window's light / dark
  mode (`AppConfig::with_mode`); any other name matches the app theme
  (`AppConfig::with_theme`).
- `@media (orientation: ...)` accepts `portrait` or `landscape`.
- `@media (min-width: Npx)` and friends match numeric viewport ranges.
- `@media (prefers-reduced-motion: reduce)` is the accessibility query for motion.
- `@media (prefers-contrast: more)` is the accessibility query for contrast.
- `@media (min-text-scale: 1.3)`, `(prefers-bold-text: bold)`, `(forced-colors: active)`,
  `(prefers-reduced-transparency: reduce)`, `(differentiate-without-color: active)` and the
  other display settings of the user are listed in the accessibility guide (`system/accessibility`).
- `@container` enables container queries by width, height, or name.
- `@lang(<bcp47>)` matches the system language by prefix.

Conditions nest. An `@os linux` block can contain a `:hover` block, and
both conditions have to hold for the rule to apply.

See [System Themes](styling/themes.md) for how the system populates these
values from OS settings.

## The cascade and specificity

When more than one rule sets the same property, the cascade picks one. The
rules, in order:

1. Higher specificity wins.
2. Equal specificity. The later rule wins.
3. `style()` calls stack. A later `style()` is "later" than an earlier one.
4. `with_css` (inline) outranks any stylesheet for that node.

Specificity is the W3C tuple `(ids, classes+pseudo+attrs, types, total)`.
Call `Css::sort_by_specificity()` once after parsing if you need
deterministic order. The parser doesn't sort by default. The framework
runs the sort during cascade.

## Property values: the keyword set

Every typed property is wrapped in `CssPropertyValue<T>`:

```rust,ignore
pub enum CssPropertyValue<T> {
    Auto,
    None,
    Initial,
    Inherit,
    Revert,
    Unset,
    Exact(T),
}
```

Most properties accept the CSS-wide keywords. `inherit` walks to the parent's
resolved value. `initial` resets to the property's spec default. `unset`
behaves as `inherit` for inheritable properties and `initial` otherwise.
`revert` returns to the user-agent default. The parser preserves the
keyword and the cascade picks an explicit value at the latest moment.

## Inheritable properties

Some properties propagate from parent to child by default; others don't.
Inheritability is fixed by the property. The inheritable set follows CSS
conventions:

- Text: `color`, `font-family`, `font-size`, `font-weight`, `line-height`,
  `text-align`, `letter-spacing`, `word-spacing`.
- Cursor: `cursor`.
- Visibility: `visibility`.
- Custom: `hyphenation-language`.

Layout properties (`width`, `padding`, `flex-grow`, ...) and most visual
properties (`background`, `border`, ...) don't inherit. Write `inherit`
explicitly if you want one to.

## Custom properties (`--name`) and var()

A custom property is a declaration like any other: `--accent: #ff6600`
in a stylesheet rule or in a node's own style, under that rule's
`@theme` / `@media` / `@os` / `:hover` conditions. It inherits: every
node sees the nearest definition of each name, so a definition on a
panel beats the `:root` one inside that panel (whatever either's
priority), and a sibling subtree keeps seeing `:root`'s.

`var(--name, <fallback>)` reads it. The cascade resolves every `var()`
per node under the window's live context, across all stylesheets and a
node's own declarations, so one set of rules follows the mode:

```css
@theme(dark)  { :root { --face: #272822; } }
@theme(light) { :root { --face: #fafafa; } }
.button { background: var(--face, system:button-face); }
```

A light/dark switch re-resolves the variables through the ordinary
restyle, without rebuilding the DOM.

- Always declare a fallback: an undefined or mistyped variable then
  degrades to a working value. A `var()` without one takes the property's
  initial value, the parser warns, and the widget lint rejects it.
- A fallback may itself be a `var()`: `var(--a, var(--b, 4px))`.
- A definition may read other variables; it is resolved where it is
  defined. A reference cycle makes the names in it undefined there.
- `var()` works on longhand properties, and on `background` /
  `background-color` (one longhand each). `margin: var(--m)` is refused
  as ambiguous - write `margin-top: var(--m)`.

## system: keywords

Anywhere a colour or font is expected, `system:<name>` resolves at cascade
time against the running OS and theme:

```rust,no_run
use azul::prelude::*;

let _ = Dom::create_div().with_css("
    background: system:control;
    color: system:control-text;
    border: 1px solid system:separator;
    font-family: system:body;
    @theme dark { background: system:control; }
");
```

The lookup re-evaluates per frame, so a theme switch (light to dark)
updates without re-parsing the stylesheet. The available names
(`system:control`, `system:accent`, `system:body`, `system:monospace`,
...) are catalogued in [System Themes](styling/themes.md). They compose
with `@theme` and `@os` the same way any other property would.

## Parsing CSS

`Css::from_string` returns the parsed stylesheet:

```rust,no_run
use azul::prelude::*;

let css = Css::from_string("
    color: rebeccapurple;
".into());
```

The parser is feature-gated behind `parser` (always enabled in the
default build).

## Where styles meet the DOM

The cascade runs once per layout pass, after your `LayoutCallback` returns.
Inputs, in priority order (low to high):

1. The user-agent stylesheet sets HTML defaults (`h1` font sizes,
   `<button>` padding, `<a>` color, ...).
2. Each `Css` attached to a subtree via `Dom::style(...)`, in `style()`
   push order.
3. Inline `with_css` rules on each node.
4. Programmatic `with_css_property` overrides (highest priority short of
   `!important`).

Internally the framework collects every CSS attachment from the recursive
`Dom` tree, merges the stylesheets in push order, and runs the cascade in
a single sweep. The output is a `StyledDom`: a flat, indexed view of the
cascaded properties. Subsequent frames only re-cascade the nodes whose
inputs actually changed.

The reason this matters even at the styling layer: every CSS string you
parse via `with_css` or `Css::from_string` is "free" in the sense that it
is one parse and one push onto a list. Selector matching and inheritance
happen once after you return.

See [Layout › Adding stylesheets](layout.md#adding-stylesheets) for what
attaching a stylesheet does internally, and [Layout](layout.md) for how the
cascaded properties feed the formatting algorithms.

Sub-pages cover the catalogue of properties, the platform integration,
and the icon and text-styling primitives:

- [CSS Properties Cheatsheet](styling/properties.md). Every property and
  the values it accepts.
- [System Themes](styling/themes.md). `system:*` colors and fonts,
  `@theme`, `@os`, and accessibility queries.
- [Text and Fonts](styling/text-and-fonts.md). `font-family`, weight,
  style, alignment, plus the `system:` font keywords.
- [Icon Packs](styling/icon-packs.md). Registering image and font icons
  under named packs.
- [Ricing (User Themes)](styling/ricing.md). How end users restyle any Azul
  app from `~/.azul/css/<theme>/`, the priority header, and `AZ_RICING`.
