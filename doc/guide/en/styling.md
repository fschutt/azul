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

A `Css` value is a parsed stylesheet. Parse CSS from a string and attach it to a `Dom` subtree with `.with_component_css(css)`. The cascade evaluates selectors, at-rules (`@media`, `@os`, `@theme`, `@lang`, `@container`), and declarations during layout.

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

Stylesheets scope to the subtree of the node they are attached to (like CSS [`@scope`][scope]):

- **`Dom::with_css(s)`** parses a CSS string into the node. Bare declarations (`color: red`) apply directly to that node; selector blocks (`body { ... }`, `.btn { ... }`) match nodes within the subtree.
- **`Dom::with_component_css(css)`** pushes an already-parsed `Css` value onto the subtree's `.css` vector (`add_component_css` mutates `&mut self` in place). Reuse a single parsed `Css` across many components; multiple calls stack in push order.
- **`Dom::with_css_property(p)`** attaches a typed `CssPropertyWithConditions` directly on the node without string parsing (`add_css_property` mutates `&mut self`).

```rust,no_run
use azul::prelude::*;

// 1. Inline declarations and local pseudo-class rules on a node
let _ = Dom::create_div()
    .with_css("color: blue; padding: 4px; :hover { color: red; }");

// 2. A stylesheet scoped to a subtree
let _ = Dom::create_body()
    .with_css(".btn { background: #1976d2; color: white; }")
    .with_child(
        Dom::create_button("Save".into(), SmallAriaInfo::label("Save".into()))
            .with_class("btn".into())
    );
```

Cascade matching and inheritance run once after `layout()` returns. See [The DOM](dom.md) for how the styled DOM is built.

[scope]: https://developer.mozilla.org/en-US/docs/Web/CSS/@scope

## Selectors

Selectors support standard CSS syntax:

- **Universal**: `*` matches every node.
- **Type**: `div`, `button`, `h1` match nodes with that tag.
- **Class**: `.panel` matches nodes with `with_class("panel")`.
- **Id**: `#sidebar` matches nodes with `with_id("sidebar")`.
- **Attribute**: `[lang]`, `[lang="en"]`, `[lang^="en"]` match attributes using `=`, `~=`, `|=`, `^=`, `$=`, `*=`.
- **Descendant**: `nav a` matches an `<a>` anywhere inside `<nav>`.
- **Child**: `nav > a` matches a direct `<a>` child of `<nav>`.
- **Adjacent sibling**: `h2 + p` matches a `<p>` immediately following `<h2>`.
- **General sibling**: `h2 ~ p` matches any `<p>` following `<h2>` under the same parent.
- **Pseudo-class / pseudo-element**: runtime states (`:hover`, `:focus`), structural positions (`:nth-child(2n+1)`), and generated elements (`::before`, `::after`).

## Pseudo-classes

State pseudo-classes are evaluated per frame without re-parsing CSS:

- `:hover`: pointer is over the element.
- `:active`: pointer is pressed over the element.
- `:focus`: element has keyboard focus from the primary seat.
- `:focus-visible`: element has visible focus (for keyboard navigation focus rings).
- `:focus-within`: element or a descendant has focus.
- `:seat-focus`: element is focused by a non-primary pointer seat.
- `:first`, `:last`: first or last child of its parent.
- `:nth-child(n)`, `:nth-child(2n+1)`, `:nth-child(odd)`, `:nth-child(even)`: positional child matching.
- `:lang(en)`: system locale matches the BCP 47 prefix.
- `:backdrop`: the containing window is unfocused.
- `:dragging`, `:drag-over`: active drag-and-drop states.
- `:root`, `::placeholder`: document root and empty input placeholder glyphs.

## At-rules

Conditional rule blocks evaluate per frame against OS state, viewport size, locale, or container size:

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

- `@os <name>` / `@os(<name>)` matches `windows`, `macos`, `linux`, `android`, `ios`, `apple` (macOS + iOS), `web`, or `any`.
- `@os(<family>:<de>)` targets a Linux desktop environment (`gnome`, `kde`, `xfce`, `unity`, `cinnamon`, `mate`).
- `@os(<family> <op> <version>)` compares OS versions using `>=`, `<=`, `=` (e.g. `@os(windows >= win-11)`, `@os(macos = sonoma)`).
- `@os(<family>:<de> <op> <version>)` matches DE versions (e.g. `@os(linux:gnome > 40)`).
- `@theme <variant>` matches `light`, `dark`, or a custom theme name.
- `@media (orientation: ...)` matches `portrait` or `landscape`.
- `@media (min-width: Npx)` and viewport width/height range queries.
- `@media (prefers-reduced-motion)` matches the OS reduced-motion setting.
- `@media (prefers-contrast)` matches the OS high-contrast setting.
- `@container` matches named or unnamed container dimensions (`width`, `height`).
- `@lang(<bcp47>)` matches the system locale by BCP 47 prefix.

Conditions can be nested (for example `@os linux` containing `:hover`). See [System Themes](styling/themes.md) for how OS discovery populates these values.

## The cascade and specificity

When multiple rules target the same property on a node:

1. Higher specificity wins (IDs, then classes/attributes/pseudo-classes, then types/pseudo-elements).
2. At equal specificity, later rules in push order win (`with_component_css` stacks stylesheets in order).
3. Inline `with_css` rules and programmatic `with_css_property` overrides take precedence over matched stylesheet rules, unless overridden by `!important` or a higher-priority user rice layer.

`Css::sort_by_specificity()` sorts rules on a parsed stylesheet explicitly if needed; the cascade applies specificity resolution during styling.

## Property values: the keyword set

Each typed property wraps its value in `CssPropertyValue<T>`:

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

CSS-wide keywords resolve during cascade: `inherit` takes the parent's resolved value, `initial` uses the property default, `unset` acts as `inherit` for inheritable properties and `initial` otherwise, and `revert` restores the user-agent rule.

## Inheritable properties

Text, typography, list, table, writing-mode, and interaction properties inherit from parent to child by default:

- Text and fonts: `color`, `font-family`, `font-size`, `font-weight`, `font-style`, `line-height`, `text-align`, `letter-spacing`, `word-spacing`, `tab-size`, `white-space`, `direction`, `hyphens`, `-azul-hyphenation-language`, `word-break`, `overflow-wrap`.
- Layout/visual/UI: `cursor`, `visibility`, `writing-mode`, `user-select`, `list-style-type`, `list-style-position`, `border-collapse`, `border-spacing`.

Non-inherited properties (`width`, `padding`, `margin`, `flex-grow`, `background`, `border`, ...) default to `initial` unless `inherit` is specified.

## Dynamic properties (var(...))

`var(--my_id, <default>)` compiles into a `DynamicCssProperty` keyed by `dynamic_id`:

```rust,ignore
pub struct DynamicCssProperty {
    pub dynamic_id: AzString,
    pub default_value: CssProperty,
}
```

Custom properties declared as `--my_id: value` participate in cascade and resolve `var(--my_id, <default>)` references.

## system: keywords

`system:<name>` resolves against the active `SystemStyle` per frame for colors, fonts, and metrics:

```rust,no_run
use azul::prelude::*;

let _ = Dom::create_div().with_css("
    background: system:button-face;
    color: system:button-text;
    border: 1px solid system:separator;
    font-family: system:ui;
    @theme dark { background: system:control-background; }
");
```

Theme changes (such as light to dark) re-resolve `system:*` values on the next frame without re-parsing CSS. See [System Themes](styling/themes.md) for the full keyword list.

## Parsing CSS

`Css::from_string` parses a stylesheet string:

```rust,no_run
use azul::prelude::*;

let css = Css::from_string("
    body { color: rebeccapurple; }
".into());
```

CSS parsing is enabled by the `parser` feature (enabled in default builds).

## Where styles meet the DOM

The cascade runs once per layout pass after `LayoutCallback` returns:

1. Built-in user-agent stylesheet (`h1`, `<button>`, `<a>`, etc.)
2. `Css` stylesheets attached via `with_component_css` / `add_component_css`, in push order
3. Inline `with_css` declarations on individual nodes
4. Programmatic `with_css_property` overrides on individual nodes

The engine merges subtree stylesheets and produces a `StyledDom` containing resolved cascaded property caches. Subsequent frames only re-cascade subtrees whose inputs or dynamic selectors changed.

See [The DOM](dom.md) for the per-frame tree lifecycle and [Layout](layout.md) for box layout.

Sub-pages:

- [CSS Properties Cheatsheet](styling/properties.md): supported properties and accepted values.
- [System Themes](styling/themes.md): `system:*` colors and fonts, `@theme`, `@os`, and accessibility queries.
- [Text and Fonts](styling/text-and-fonts.md): `font-family`, weight, style, alignment, and line metrics.
- [Icon Packs](styling/icon-packs.md): registering and theming font, image, SVG, and HVIF icons.
