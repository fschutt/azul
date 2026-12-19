---
slug: widgets/inputs
title: Input Widgets
language: en
canonical_slug: widgets/inputs
audience: external
maturity: wip
guide_order: 111
topic_only: false
short_desc: Text fields, checkboxes, radios, sliders, dropdowns
prerequisites: [widgets, events/text-input, events/text-selection]
tracked_files:
  - layout/src/widgets/text_input.rs
  - layout/src/widgets/number_input.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:54:43Z
default-search-keys:
  - TextInput
  - TextInputState
  - TextInputStateWrapper
  - TextInputValid
  - TextInputSelection
  - TextInputSelectionRange
  - OnTextInputReturn
  - NumberInput
  - NumberInputState
  - Button
  - ColorInput
  - Update
---

# Input Widgets

## Overview

`TextInput` and `NumberInput` are the two ways to collect typed user input. Both
render as a single-line box, both raise the same lifecycle events, and
`NumberInput` is implemented as a thin wrapper that adds numeric validation on
top of `TextInput`.

## TextInput

[`TextInput`](https://azul.rs/ui/widgets/#w-TextInput) is the one-line text field. State and callbacks live together in
the widget value:

```rust,ignore
pub struct TextInput {
    pub text_input_state:   TextInputStateWrapper,
    pub container_style:    OptionCssPropertyWithConditionsVec,
    pub label_style:        OptionCssPropertyWithConditionsVec,
    pub accessibility_name: OptionString,
    pub name:               OptionString,
    pub theme:              OptionUiTheme,
}

pub struct TextInputState {
    pub text:        U32Vec,
    pub placeholder: OptionString,
    pub max_len:     usize,
    pub selection:   OptionTextInputSelection,
    pub cursor_pos:  usize,
    pub pattern:     OptionString,
    pub validity:    ValidityState,
    pub kind:        TextInputKind,
}
```

The text buffer is stored as `U32Vec` (Unicode scalar values cast to `u32`) so
cursor positions are character-based and survive multi-byte UTF-8 edits without
re-indexing.

### Building one

```rust,no_run
use azul::prelude::*;

let dom = TextInput::create()
    .with_text("hello".into())
    .with_placeholder("type something...".into())
    .dom();
```

`create()` returns a `TextInput` with platform defaults. `with_text` replaces
the buffer; `set_text` is its mutable counterpart.

`create_email`, `create_url`, `create_tel`, `create_password` and
`create_search` build the matching kind of field, like the `type` attribute of
an HTML input. `with_pattern` sets a pattern that the whole value must match.

### Three callbacks

`TextInput` exposes three callbacks.

- `on_text_input` fires when a printable character is typed. It returns
  `OnTextInputReturn { update, valid }`.
- `on_virtual_key_down` fires when a non-printable key (arrows, Enter, Esc) is
  pressed. It returns `OnTextInputReturn { update, valid }`.
- `on_focus_lost` fires when focus moves away. It returns `Update`.

`OnTextInputReturn { valid: TextInputValid::No }` rejects the just-typed
character. The framework rolls the buffer back to the pre-edit state and
re-renders. `Yes` keeps the edit.

```rust,no_run
use azul::prelude::*;

extern "C" fn validate(
    _data: RefAny, _info: CallbackInfo, state: TextInputState,
) -> OnTextInputReturn {
    let valid = if state.get_text().chars().all(|c| c.is_alphanumeric()) {
        TextInputValid::Yes
    } else {
        TextInputValid::No
    };
    OnTextInputReturn { update: Update::DoNothing, valid }
}

let dom = TextInput::create()
    .with_on_text_input(RefAny::new(()), validate)
    .dom();
```

By default, the framework writes the new character into the buffer before
`on_focus_lost` and `on_virtual_key_down` fire. Set
`update_text_input_before_calling_focus_lost_fn` or
`update_text_input_before_calling_vk_down_fn` on the `TextInputStateWrapper` to
`false` if your callback needs to compare against the old buffer.

### Cursor and selection

`cursor_pos` is the character index. `selection` is `OptionTextInputSelection`,
which is either `All` or a `FromTo` range carrying `dir_from` and `dir_to`.

### Styling

The default style comes from the active theme. Two slots accept CSS
replacements.

- `container_style` targets the outer wrapper (border, padding, background).
  Set it with `with_container_style`.
- `label_style` targets the text node. Set it with `with_label_style`.

## NumberInput

[`NumberInput`](https://azul.rs/ui/widgets/#w-NumberInput) wraps `TextInput` and adds `f32` validation. Construction takes
the initial value:

```rust,no_run
use azul::prelude::*;

let dom = NumberInput::create(42.0).dom();
```

### State

```rust,ignore
pub struct NumberInputState {
    pub previous: f32,
    pub number:   f32,
    pub min:      f32,
    pub max:      f32,
}
```

`previous` is set to the prior `number` whenever a successful edit commits, so
the value-change callback can compute deltas without storing its own history.

`min` and `max` default to the full `f32` range. Set them on
`number_input_state.inner` to restrict the input. A typed value outside the
range is clamped to it.

### Callbacks

`NumberInput` exposes its own value-change and focus-lost hooks, plus the
underlying `TextInput`'s text-input and virtual-key-down hooks.

- `with_on_value_change(data, fn)` fires after the typed text parses as `f32`.
  The value is clamped to `[min, max]` first.
- `with_on_focus_lost(data, fn)` fires when the input loses focus, regardless
  of validity.
- `with_on_text_input(data, fn)` is forwarded to the underlying `TextInput`.
- `with_on_virtual_key_down(data, fn)` is forwarded to the underlying
  `TextInput`.

```rust,no_run
use azul::prelude::*;

extern "C" fn on_change(
    _d: RefAny, 
    _i: CallbackInfo, 
    state: NumberInputState,
) -> Update {
    let _ = state.number - state.previous;
    Update::DoNothing
}

let dom = NumberInput::create(50.0)
    .with_on_value_change(RefAny::new(()), on_change)
    .dom();
```

Text that cannot become a number is rejected: the `on_text_input` callback of
the underlying `TextInput` returns `TextInputValid::No`. The start of a number,
such as `-` or `.`, stays in the field until the number is complete. A comma is
read as a decimal point.

## Picking between them

- For free-form text, names, or search, use `TextInput`.
- For numbers with a known range, use `NumberInput`.
- For URLs, e-mail addresses, phone numbers, passwords or search, use the
  matching `TextInput::create_*` constructor.
- For input that must match a pattern, use `TextInput::with_pattern`, or a
  custom `on_text_input` that returns `TextInputValid::No` for invalid
  characters.
- For a date or time, use [`DatePicker`](https://azul.rs/ui/widgets/#w-DatePicker),
  [`TimePicker`](https://azul.rs/ui/widgets/#w-TimePicker) or
  [`DateTimeLocalPicker`](https://azul.rs/ui/widgets/#w-DateTimeLocalPicker).
