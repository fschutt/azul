---
slug: styling/icon-packs
title: Icon Packs
language: en
canonical_slug: styling/icon-packs
audience: external
maturity: wip
guide_order: 74
topic_only: false
short_desc: Register icons and use them with `Dom::create_icon` or `<icon>`
prerequisites: [styling]
tracked_files:
  - core/src/icon.rs
  - layout/src/icon.rs
  - core/src/dom.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - IconProviderHandle
  - IconResolverCallbackType
  - IconStyleOptions
  - AppConfig
  - SystemStyle
  - Dom
  - StyledDom
---

# Icon Packs

## Introduction

An icon pack stores named icons on `AppConfig.icon_provider` and resolves `Dom::create_icon("home".into())` (or `<icon>` elements) before layout. Built-in helpers cover font glyphs, raster images, SVG documents, and HVIF vector icons, or you can register arbitrary `Dom` subtrees and custom resolver callbacks.

```rust,ignore
use azul::prelude::*;
let mut config = AppConfig::create();

// 1. Register a font-icon pack (e.g. Material Icons).
let material: FontRef = /* loaded once at startup */;
config.icon_provider.register_font_icon(
    "material".into(),
    "home".into(),
    material.clone(),
    "\u{e88a}".into(),
);
config.icon_provider.register_font_icon(
    "material".into(),
    "settings".into(),
    material,
    "\u{e8b8}".into(),
);

// 2. Register an image-icon pack.
config.icon_provider.register_image_icon(
    "app".into(),
    "logo".into(),
    image_ref,
);

// 3. Use in a Dom.
let dom = Dom::create_div().with_children(vec![
    Dom::create_icon("home".into()),
    Dom::create_icon("logo".into()),
].into());
```

## How lookup works

`IconProviderHandle` stores named packs and searches them in rank/registration order, taking the first match. Icon names are case-insensitive.

Methods on `IconProviderHandle`:

- `register_icon(pack, name, data)`: registers custom `RefAny` data.
- `register_font_icon(pack, name, font, icon_char)`: registers a glyph from a `FontRef`.
- `register_image_icon(pack, name, image)`: registers an `ImageRef` using its bitmap dimensions.
- `register_image_icon_sized(pack, name, image, width, height)`: registers an `ImageRef` with explicit logical dimensions (for high-DPI bitmaps).
- `register_image_icon_with_meta(pack, name, image, meta)`: registers an `ImageRef` with `IconMeta`.
- `register_svg_icon(pack, name, svg_bytes, meta)`: registers an SVG icon (`U8VecRef`).
- `register_hvif_icon(pack, name, hvif_bytes, meta)`: registers an HVIF vector icon (`U8VecRef`).
- `register_dom_icon(pack, name, dom)`: registers a pre-built `Dom` subtree.
- `unregister_icon(pack, name)` / `unregister_pack(pack)`: removes icons or an entire pack.
- `set_pack_rank(pack, rank)` / `set_pack_condition(pack, apply_if)`: controls pack ordering and conditional matching.
- `set_resolver(callback)`: replaces the resolver callback.

## The resolver callback

The resolver converts the looked-up icon data and `<icon>` node into a `Dom` subtree using `IconResolverCallbackType`:

```rust,ignore
extern "C" fn(
    icon_data: OptionRefAny,         // registered icon payload, or None
    original_icon_node: &NodeData,   // original <icon> node (styles, attrs, NodeType::Icon)
    system_style: &SystemStyle,      // current theme mode, accent colors, metrics
) -> Dom;
```

The default resolver handles font glyphs, raster images, SVGs, HVIF icons, and `Dom` icons, including light/dark/high-contrast variant selection from `IconMeta`. Call `IconProviderHandle::with_resolver(my_callback)` or `set_resolver(my_callback)` to override resolution with your own callback.

## System-style integration

Per-icon recoloring and mode selection are configured with `IconMeta` (`IconMeta::create_for_font()`, `create_for_image()`, `create_for_mask()`, `create_for_svg(bytes)`):

- `IconRecolor::CurrentColor`: follows the cascaded CSS `color` of the `<icon>` node (font icons and `currentColor` SVGs).
- `IconRecolor::Mask`: floods a tint or text color through the icon's alpha channel.
- `IconRecolor::Palette(...)`: swaps listed SVG colors.
- `IconRecolor::Fixed(...)`: pins explicit light and dark colors.
- `IconRecolor::None`: leaves full-color artwork untinted and relies on light/dark/high-contrast variants.

`IconStyleOptions` (`prefer_grayscale`, `tint_color`, `inherit_text_color`) carries the system's styling request into the resolver. Inline or stylesheet CSS on the `<icon>` node (such as `color: red;` or `font-size: 20px;`) participates in cascade normally.

## Naming conventions

No pack names are reserved; common pack names are:

- `app`: application-specific icons.
- `material`, `phosphor`, `lucide`: third-party icon packs.
- `os`: platform icon assets.

Because the first matching pack (by rank/order) wins, use `set_pack_rank` or registration order so `app` overrides third-party fallbacks.

## Recipes

### Toolbar with mixed packs

```azul-render screenshot=icons-toolbar width=400 height=120 subtitle="A toolbar mixing app and material icons"
<body style="font-family: sans-serif; padding: 16px;">
  <div style="display: flex; gap: 12px; padding: 8px; background: #f3f4f6;">
    <span style="display: inline-block; width: 24px; height: 24px; background: #1976d2;"></span>
    <span style="display: inline-block; width: 24px; height: 24px; background: #1976d2;"></span>
    <span style="display: inline-block; width: 24px; height: 24px; background: #1976d2;"></span>
  </div>
</body>
```

### Themed icon button

```rust,no_run
use azul::prelude::*;
let _ = Dom::create_button("Settings".into(), SmallAriaInfo::label("Settings".into()))
    .with_child(Dom::create_icon("settings".into()))
    .with_css("
        display: inline-flex; gap: 6px; padding: 6px 12px;
        background: system:button-face;
        color: system:button-text;
        @theme dark { color: system:accent; }
    ");
```

With `inherit_text_color` enabled, `@theme dark` updates the cascaded `color` and recolors font and monochrome icons automatically.

## Disabling and overriding

- `IconProviderHandle::set_resolver(custom)` replaces the resolver for the provider.
- `IconProviderHandle::unregister_pack("material".into())` unloads a pack at runtime.
- `add_icon_remap_rule` / `add_theme_icon_remap_rule` and per-theme `~/.azul/icons/<theme>/remap.json` files remap icon names and recoloring rules dynamically, honoring `AZ_RICING` as described in [System Themes](themes.md#how-user-theming-layers-with-component-css).
