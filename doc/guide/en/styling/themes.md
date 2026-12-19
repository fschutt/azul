---
slug: styling/themes
title: System Themes
language: en
canonical_slug: styling/themes
audience: external
maturity: wip
guide_order: 72
topic_only: false
short_desc: System colors, `@theme`, `@os`, and accessibility queries
prerequisites: [styling]
tracked_files:
  - css/src/system.rs
  - css/src/dynamic_selector.rs
  - css/src/props/basic/color.rs
  - css/src/props/basic/font.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - SystemStyle
  - SystemColors
  - SystemFontType
  - ThemeCondition
  - AccessibilitySettings
  - Css
  - ColorU
---

# System Themes

## Overview

`SystemStyle` reads theme mode, accent colors, fonts, metrics, and accessibility flags from the host OS. Stylesheets access those settings through three CSS mechanisms:

- `system:<color>` for colors following the user's accent and light/dark palette.
- `system:<font>` for platform UI, monospace, title, menu, small, and serif fonts.
- `@theme <variant>` and `@os <expr>` conditional rule blocks evaluated per frame.

```css
background: system:window-background;
color: system:text;
font-family: system:ui;
border: 1px solid system:accent;
@theme dark {
    background: #1c1c1e;
    color: #f0f0f0;
}
```

```azul-render screenshot=themes-light slideshow=themes-toggle width=400 height=180 subtitle="Light theme"
<html>
<head><style>
body { font-family: sans-serif; padding: 20px; background: #fafafa; }
.card { background: white; color: #222; border: 1px solid #1976d2; padding: 16px; border-radius: 6px; }
</style></head>
<body><div class="card">Adaptive surface, light theme</div></body>
</html>
```

```azul-render screenshot=themes-dark slideshow=themes-toggle width=400 height=180 subtitle="Dark theme, OS-supplied palette"
<html>
<head><style>
body { font-family: sans-serif; padding: 20px; background: #0d0d0f; }
.card { background: #1c1c1e; color: #f0f0f0; border: 1px solid #0a84ff; padding: 16px; border-radius: 6px; }
</style></head>
<body><div class="card">Adaptive surface, dark theme</div></body>
</html>
```

## System colors

`system:<name>` resolves at cascade time from `SystemStyle.colors`:

- `system:text`: primary text color.
- `system:background`: content background.
- `system:accent`: OS accent color.
- `system:accent-text`: contrasting text on an accent fill.
- `system:button-face`: button or control surface color.
- `system:button-text`: button or control label color.
- `system:window-background`: window chrome background.
- `system:selection-background`: selected-text highlight color.
- `system:selection-text`: selected-text foreground color.

`SystemColors` also includes `secondary-text`, `tertiary-text`, `disabled-text`, `under-page-background`, `selection-background-inactive`, `selection-text-inactive`, `link`, `separator`, `grid`, `find-highlight`, `sidebar-background`, `sidebar-selection`, `control-background`, `placeholder-text`, `text-selection-background`, `icon`, `danger`, `danger-text`, `warning`, `warning-text`, `success`, and `success-text`.

```rust,no_run
use azul::prelude::*;
let _ = Dom::create_button("Save".into(), SmallAriaInfo::label("Save".into())).with_css("
    background: system:button-face;
    color: system:button-text;
    border: 1px solid system:accent;
    padding: 6px 14px;
    :hover { background: system:accent; color: system:accent-text; }
");
```

## System fonts

`system:<role>` resolves to the platform's fallback chain defined by `SystemFontType`:

- `system:ui`: macOS system font (`SF Pro` / `Helvetica Neue`), Windows `Segoe UI Variable Text` / `Segoe UI`, Linux `Cantarell` / `Ubuntu` / `Noto Sans`.
- `system:ui:bold`: bold variant of the UI font.
- `system:monospace`: macOS `Menlo` / `Monaco`, Windows `Cascadia Mono` / `Consolas`, Linux `Ubuntu Mono` / `Hack` / `Noto Mono`.
- `system:monospace:bold`, `system:monospace:italic`: bold and italic monospace variants.
- `system:title`, `system:title:bold`: display/title variants (`Segoe UI Variable Display` on Windows, system font / `Cantarell` on macOS and Linux).
- `system:menu`: menu label font.
- `system:small`: small caption font.
- `system:serif`, `system:serif:bold`: macOS `New York` / `Georgia`, Windows `Cambria` / `Georgia`, Linux `Noto Serif` / `DejaVu Serif`.

Fallback chains terminate in `sans-serif`, `monospace`, or `serif`.

```css
font-family: system:ui;
font-size: 14px;
```

## @theme adaptation

`@theme <variant> { ... }` blocks evaluate per frame:

```css
background: white;
color: #1a1a1a;
@theme dark {
    background: #1c1c1e;
    color: #f0f0f0;
}
@theme custom-high-contrast {
    background: black;
    color: yellow;
}
```

- `@theme light`: system or window mode is light.
- `@theme dark`: system or window mode is dark.
- `@theme <name>`: matches a custom `ThemeCondition` in the active theme chain (`AppConfig::with_theme` or user rice).

## @os

`@os(<family>[:<de>] [<op> <version>])` matches OS family, version, and Linux desktop environment (`<op>` is `>=`, `<=`, or `=`):

- OS families: `windows`, `macos`, `ios`, `apple` (macOS or iOS), `linux`, `android`, `web`, `any`.
- Single-family rules accept bare identifiers: `@os linux { ... }`.

```css
/* family only */
@os(linux)               { font-family: 'Cantarell'; }
@os(windows)             { font-family: 'Segoe UI'; }

/* family + version — codename or bare number */
@os(windows >= 11)       { font-family: 'Segoe UI Variable Text'; }
@os(macos >= big-sur)    { font-family: '.SF NS'; }
@os(linux >= 6)          { /* kernel 6.0+ */ }

/* Linux desktop environment */
@os(linux:gnome)         { font-family: 'Cantarell'; }
@os(linux:kde)           { font-family: 'Noto Sans'; }

/* family + DE + DE version */
@os(linux:gnome > 40)    { padding-inline-start: 16px; }
```

Comparisons against other OS families evaluate to `false` without error. `@os(linux:de > N)` matches when the runtime populates a DE version in `SystemStyle`. Windows (`11`, `win-11`), macOS (`sonoma`, `14.0`), and Linux (`5.4.10`) version synonyms parse to comparable `OsVersion` values.

## Accessibility queries

Accessibility `@media` features reflect `AccessibilitySettings` per frame:

```css
animation: background-color 200ms ease;
@media (prefers-reduced-motion) {
    animation: none;
}
@media (prefers-contrast) {
    background: black;
    color: white;
    border: 2px solid white;
}
```

- `@media (prefers-reduced-motion)`: follows macOS `AXReduceMotion`, Windows `SPI_GETCLIENTAREAANIMATION`, Linux `enable-animations`.
- `@media (prefers-contrast)`: follows macOS `AXIncreaseContrast`, Windows `SPI_GETHIGHCONTRAST`, Linux `high-contrast`.

## @media viewport queries

Viewport width, height, and orientation evaluate against each window independently:

```css
padding: 24px;
font-size: 16px;
@media (max-width: 640px) {
    padding: 12px;
    font-size: 14px;
}
@media (orientation: portrait) {
    flex-direction: column;
}
```

## @lang(<bcp47>)

`@lang` matches `SystemStyle.language` by BCP 47 prefix (`@lang(de)` matches `de`, `de-DE`, `de-AT`):

```css
quotes: '\u{201C}' '\u{201D}';
@lang(de) { quotes: '\u{201E}' '\u{201C}'; }
@lang(fr) { quotes: '\u{00AB} ' ' \u{00BB}'; }
```

## Reading discovered values from Rust

`SystemStyle` stores the full platform snapshot that backs `system:*` keywords and dynamic `@` selectors. Using `system:*`, `@theme`, `@os`, and `@media` in CSS lets styles update per frame when OS preferences change.

## How user theming layers with component CSS

Styling combines three layers:

1. **System discovery**: `system:*` values, `@theme`, `@os`, and accessibility preferences resolved per frame from `SystemStyle`.
2. **End-user ricing**: optional stylesheets under `~/.azul/css/<theme>/` (plus per-app files at `~/.config/azul/styles/<app>.css` on Linux, `~/Library/Application Support/azul/styles/<app>.css` on macOS, `%APPDATA%\azul\styles\<app>.css` on Windows). Loaded according to header priority when `AZ_RICING` is not `off`. See [Ricing](ricing.md).
3. **Application CSS**: `Css` values attached to subtrees via `Dom::with_component_css(...)` / `add_component_css(...)`, inline rules via `Dom::with_css(...)`, and node overrides via `Dom::with_css_property(...)`.

Components using `system:*` keywords inherit user palette and rice overrides automatically without editing component CSS.

- **Node override**: `Dom::with_css_property(...)` sets a node-level property directly.
- **Subtree override**: push another `Css` with `Dom::with_component_css(css)`. See [DOM](../dom.md).

## Controlling end-user customization

`AZ_RICING` controls both rice CSS files and Linux desktop ricing sources:

- Unset (`default`): loads rice files under `~/.azul/css/` (and per-app CSS) and uses the standard Linux detection chain.
- `off` (`disabled`, `none`, `0`): skips all user rice files and Linux riced-desktop sources (use for kiosks, CI, and reproducible screenshots). Platform `SystemStyle` discovery (`system:*`, `@theme`) still runs.
- `force` (`prefer`, `1`): prefers Linux riced-desktop sources (Hyprland, pywal, i3/sway) over GNOME/KDE settings while keeping user rice files enabled.
- `watch` (`live`, `reload`): polls rice files twice a second and rebuilds windows on changes.

Light and dark theme selection is read from the host OS settings unless overridden in `AppConfig::with_mode(...)` or `CssMockEnvironment`.

## Previewing on a different platform

Override the detected environment via `AppConfig.mock_css_environment` or `AppConfig.system_style` between `AppConfig::create()` and `App::create()`:

```rust,no_run
use azul::prelude::*;

fn main() {
    let mut config = AppConfig::create();

    // Emulate iOS, dark mode, French locale, 360x780 viewport
    config.mock_css_environment = OptionCssMockEnvironment::Some(
        CssMockEnvironment {
            os: OptionOsCondition::Some(OsCondition::Ios),
            mode: OptionDarkLightMode::Some(DarkLightMode::Dark),
            language: OptionString::Some("fr-FR".into()),
            viewport_width: OptionF32::Some(360.0),
            viewport_height: OptionF32::Some(780.0),
            ..Default::default()
        }
    );

    // Or start from SystemStyle::detect() and override fields:
    // let mut style = SystemStyle::detect();
    // style.metrics.corner_radius = OptionPixelValue::Some(PixelValue::px(0.0));
    // config.system_style = style;

    let app = App::create(initial_data, config);
    app.run(WindowCreateOptions::create(layout));
}
```

Any `None` field on `CssMockEnvironment` falls back to the auto-detected value. This overrides stylesheet matching and `system:*` resolution without changing the windowing backend (`AZ_BACKEND`). See [Debugging](../debugging.md) for the full list of `AZ_*` environment variables.
