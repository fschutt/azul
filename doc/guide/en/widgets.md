---
slug: widgets
title: Built-in Widgets
language: en
canonical_slug: widgets
audience: external
maturity: wip
guide_order: 110
topic_only: false
short_desc: Built-in widgets and how to write your own
prerequisites: [styling, events, events/text-input]
tracked_files:
  - layout/src/widgets/button.rs
  - layout/src/widgets/check_box.rs
  - layout/src/widgets/color_input.rs
  - layout/src/widgets/drop_down.rs
  - layout/src/widgets/file_input.rs
  - layout/src/widgets/frame.rs
  - layout/src/widgets/label.rs
  - layout/src/widgets/mod.rs
  - layout/src/widgets/progressbar.rs
  - layout/src/widgets/titlebar.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:54:43Z
default-search-keys:
  - Dom
  - Button
  - TextInput
  - NumberInput
  - CheckBox
  - DropDown
  - FileInput
  - ColorInput
  - ProgressBar
  - Frame
  - TabHeader
  - TreeView
  - ListView
  - Ribbon
---

# Built-in Widgets

The [widgets page](https://azul.rs/ui/widgets) lists every built-in widget. Each card shows a
preview, the code to copy in every supported language, and a link to the API
reference. Use it to look a widget up. This chapter explains the pattern that
all widgets share and walks through the most common ones.

## Overview

A widget is a value with a `dom()` method that returns a `Dom` subtree. Widgets
carry per-platform default styles, store callbacks in their own state, and
convert into a `Dom` exactly once. Because the output is a plain `Dom`, you can
mix widgets and hand-rolled markup freely.

```rust,no_run
use azul::prelude::*;

let dom = Dom::create_div()
    .with_child(Button::create("OK".into()).dom());
```

This page covers the leaf widgets. For text and numeric input, and the larger
composite widgets, see:

- [Input Widgets](widgets/inputs.md): [`TextInput`](https://azul.rs/ui/widgets/#w-TextInput),
  [`NumberInput`](https://azul.rs/ui/widgets/#w-NumberInput).
- [Structural Widgets](widgets/structural.md): [`TabHeader`](https://azul.rs/ui/widgets/#w-TabHeader),
  [`TreeView`](https://azul.rs/ui/widgets/#w-TreeView),
  [`ListView`](https://azul.rs/ui/widgets/#w-ListView),
  [`Ribbon`](https://azul.rs/ui/widgets/#w-Ribbon).
- [Maps](widgets/maps.md): [`MapWidget`](https://azul.rs/ui/widgets/#w-MapWidget).

## Common shape

Every widget follows the same builder pattern.

- Construct with `Widget::create(...)`.
- Set callbacks with `with_on_*(data, fn)` or `set_on_*(...)`.
- Override styles with `with_*_style(css)` or `set_*_style(...)`.
- Convert to a DOM with `widget.dom()`.

Callbacks are `extern "C" fn(RefAny, CallbackInfo, ...) -> Update`. The `RefAny`
argument is the value you passed to `with_on_*` and is downcast back to your
application state inside the callback.

## Button

[`Button`](https://azul.rs/ui/widgets/#w-Button) renders as a button node with a label child. `ButtonType` selects one
of nine variants for color and contrast.

```rust,ignore
pub enum ButtonType {
    Default, Primary, Secondary, Success,
    Danger,  Warning, Info,      Link,
    Illuminated,
}
```

```rust,no_run
use azul::prelude::*;

extern "C" fn on_click(_data: RefAny, _info: CallbackInfo) -> Update {
    Update::DoNothing
}

let dom = Button::create("Save".into())
    .with_button_type(ButtonType::Primary)
    .with_on_click(RefAny::new(()), on_click)
    .dom();
```

The button is focusable. Set `Button.image` to put an icon next to the label.

## CheckBox

[`CheckBox`](https://azul.rs/ui/widgets/#w-CheckBox) is a small box that toggles its filled state on click. The toggle
callback receives the post-click `CheckBoxState`.

```rust,no_run
use azul::prelude::*;

extern "C" fn on_toggle(_d: RefAny, _i: CallbackInfo, _s: CheckBoxState) -> Update {
    Update::RefreshDom
}

let dom = CheckBox::create(true)
    .with_on_toggle(RefAny::new(()), on_toggle)
    .dom();
```

## ColorInput

[`ColorInput`](https://azul.rs/ui/widgets/#w-ColorInput) is a colored swatch. A click opens a color picker in a popup
window below the swatch. The picker has a saturation and value plane, a hue
bar, a preview with the hex value, and R/G/B fields. Every change fires
`on_value_change` with the new color. Store the color in your data model and
pass it back into `ColorInput::create` on the next layout. The popup closes on
an outside click, on Escape, or on a second click on the swatch. For the system
color dialog, see `ColorPickerDialog` in [File Dialogs](system/file-dialogs.md).

```rust,no_run
use azul::prelude::*;

extern "C" fn on_change(_d: RefAny, _i: CallbackInfo, _s: ColorInputState) -> Update {
    Update::DoNothing
}

let dom = ColorInput::create(ColorU { r: 255, g: 128, b: 0, a: 255 })
    .with_on_value_change(RefAny::new(()), on_change)
    .dom();
```

## FileInput

[`FileInput`](https://azul.rs/ui/widgets/#w-FileInput) renders as a button labelled either the placeholder text or the
file name of the selected path. A click opens the system file dialog. When the
user picks a file, `on_path_change` fires once with the new `FileInputState`.
`with_accept` limits the kinds of file that the dialog offers. `with_multiple`
lets the user pick several files.

```rust,no_run
use azul::prelude::*;

extern "C" fn on_path(_d: RefAny, _i: CallbackInfo, _s: FileInputState) -> Update {
    Update::RefreshDom
}

let dom = FileInput::create(None.into())
    .with_default_text("Open project...".into())
    .with_on_path_change(RefAny::new(()), on_path)
    .dom();
```

## DropDown

[`DropDown`](https://azul.rs/ui/widgets/#w-DropDown) shows the currently selected choice plus a dropdown indicator.
Receiving focus opens a native menu populated from `choices`. Selecting an item
invokes the callback with the chosen index.

```rust,no_run
use azul::prelude::*;

extern "C" fn on_pick(_d: RefAny, _i: CallbackInfo, _idx: usize) -> Update {
    Update::RefreshDom
}

let choices = StringVec::from_vec(vec!["Red".into(), "Green".into(), "Blue".into()]);
let dom = DropDown::create(choices)
    .with_on_choice_change(RefAny::new(()), on_pick)
    .dom();
```

The trigger is focusable. Tabbing to it and pressing Space opens the menu just
like a click.

## ProgressBar

[`ProgressBar`](https://azul.rs/ui/widgets/#w-ProgressBar) shows a horizontal bar filled to a percentage. The completion is
clamped to `[0, 100]`. Supply your own `bar_background` and
`container_background` for custom palettes.

```rust,no_run
use azul::prelude::*;

let dom = ProgressBar::create(42.5).dom();
```

`set_height` overrides the bar height. The rendered bar scales with its
container.

`dom()` mounts the bar as a `VirtualView` node carrying a private dataset,
which is what makes the *live update* API work: from any callback,
`ProgressBar::update_progress(callback_info, node_id, percent)` moves the bar
**without a relayout** - the framework re-invokes only this node's
`VirtualView` callback and repaints just the bar. Resolve `node_id` by
minting a UUID marker (`Uuid::short()`) during layout and stamping it on the
widget - markers are excluded from node equality, so the fresh string never
churns the DOM diff:

```rust,no_run
use azul::prelude::*;

// In your layout(): mint, stamp, and keep the string in your state.
let marker = Uuid::short();
let bar = ProgressBar::create(0.0)
    .dom()
    .with_marker(Some(marker.clone()).into());

// In any callback (a timer tick, a network writeback, a pen-pressure event):
extern "C" fn on_tick(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let marker = data.downcast_ref::<MyApp>().unwrap().meter_marker.clone();
    if let Some(node) = info.get_node_id_by_marker(marker).into_option() {
        ProgressBar::update_progress(info, node, 63.0);
    }
    Update::DoNothing // the queued VirtualView re-render repaints the bar
}
```

This is the reference implementation of the *inter-widget fast path* - the
pattern, when to use it, and when to prefer a plain `RefreshDom` are covered
in [the architecture chapter](architecture.md#inter-widget-communication).
The heavy path stays valid: store the percentage in your data model, return
`Update::RefreshDom`, and the rebuilt DOM carries the new value like any
other widget.

## Frame

[`Frame`](https://azul.rs/ui/widgets/#w-Frame) is a titled border container, analogous to an HTML fieldset or a Win32
group box: a thin border with the title text inset into the top edge.

```rust,no_run
use azul::prelude::*;

let dom = Frame::create(
    "Network".into(),
    Dom::create_div(),
).dom();
```

## Titlebar

[`Titlebar`](https://azul.rs/ui/widgets/#w-Titlebar) renders a custom window chrome bar. Use `Titlebar::dom` for a
title-only bar (the OS still draws the close, minimize, and maximize buttons).
Use `Titlebar::dom_with_buttons(buttons, side)` for a windowless mode where the app draws
its own controls.

Pair the buttoned form with `WindowDecorations::None` (see
[Windowing](system/windowing.md)) to draw the entire title bar yourself.

## Styling

Every widget exposes its inline default styles as a public field you can replace
before calling `dom()`. For one-off styling, prefer adding CSS to the produced
`Dom` via `Dom::with_css_property` or `Dom::with_css`.

```rust,no_run
use azul::prelude::*;

let dom = Button::create("Save".into())
    .dom()
    .with_css("min-width: 120px;".into());
```
