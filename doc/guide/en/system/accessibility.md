---
slug: system/accessibility
title: Accessibility
language: en
canonical_slug: system/accessibility
audience: external
maturity: wip
guide_order: 125
topic_only: false
short_desc: Screen reader integration and ARIA roles
prerequisites: [dom]
tracked_files:
  - core/src/a11y.rs
  - layout/src/managers/a11y.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - AccessibilityInfo
  - SmallAriaInfo
  - ProgressAriaInfo
  - MeterAriaInfo
  - DialogAriaInfo
  - AccessibilityRole
  - AccessibilityAction
  - AccessibilityState
  - Dom
  - NodeType
---

# Accessibility

## Introduction

Attach `AccessibilityInfo` or `SmallAriaInfo` to DOM nodes so Azul publishes roles, names, states, and actions to platform assistive technologies during layout.

```rust,no_run
use azul::prelude::*;
let save = Dom::create_button(
    "Save".into(),
    SmallAriaInfo::label("Save the document".into())
        .with_role(AccessibilityRole::PushButton),
);
```

`SmallAriaInfo` covers label, role, and description; `AccessibilityInfo` exposes states, supported actions, accelerators, live regions, and relationships (`labelled_by`, `described_by`).

## Adding a label, role, and description with SmallAriaInfo

```rust,ignore
pub struct SmallAriaInfo {
    pub label: OptionString,
    pub role: OptionAccessibilityRole,
    pub description: OptionString,
}
```

```rust,no_run
use azul::prelude::*;
let aria = SmallAriaInfo::label("Submit form".into())
    .with_role(AccessibilityRole::PushButton)
    .with_description("Sends the form to the server.".into());
```

`label` provides the accessible name; `role` overrides the tag-inferred role; `description` supplies secondary context.

## Constructors that require accessibility info

Interactive constructors require `SmallAriaInfo` alongside explicit `_no_a11y` variants:

- `Dom::create_button(text, aria)` / `create_button_no_a11y(text)`
- `Dom::create_a(href, text, aria)` / `create_a_no_a11y(href, label)`
- `Dom::create_input(ty, name, label, aria)` / `create_input_no_a11y(ty, name, label)`
- `Dom::create_textarea(name, label, aria)` / `create_textarea_no_a11y(name, label)`
- `Dom::create_select(name, label, aria)` / `create_select_no_a11y(name, label)`
- `Dom::create_table(caption, aria)` / `create_table_no_a11y()`
- `Dom::create_label(for_id, text, aria)` / `create_label_no_a11y(for_id, text)`

Use `_no_a11y` only when a descendant or `labelled_by` relationship supplies the name. For custom elements built from `Dom::create_div()`, attach `Dom::with_accessibility_info(AccessibilityInfo)`.

## Going beyond labels: AccessibilityInfo

```rust,ignore
pub struct AccessibilityInfo {
    pub accessibility_name: OptionString,
    pub accessibility_value: OptionString,
    pub description: OptionString,
    pub accelerator: OptionVirtualKeyCodeCombo,
    pub states: AccessibilityStateVec,
    pub supported_actions: AccessibilityActionVec,
    pub labelled_by: OptionDomNodeId,
    pub described_by: OptionDomNodeId,
    pub row_index: OptionUsize,
    pub column_index: OptionUsize,
    pub position_in_set: OptionUsize,
    pub size_of_set: OptionUsize,
    pub role: AccessibilityRole,
    pub is_live_region: bool,
}
```

Use `AccessibilityInfo` for dynamic states, custom actions, keyboard accelerators, table/set positions, `labelled_by`/`described_by` links, or live regions.

## AccessibilityRole: what kind of element this is

HTML tags map to default roles automatically; set `role` when custom markup implements another control:

```rust,no_run
use azul::prelude::*;
let tab = SmallAriaInfo::label("Settings tab".into())
    .with_role(AccessibilityRole::PageTab);
```

Common roles:

- `PushButton`, `Link`, `CheckButton`, `RadioButton`
- `ComboBox`, `DropList`, `Slider`, `SpinButton`, `ProgressBar`
- `MenuItem`, `PageTab`, `PageTabList`
- `Outline` / `OutlineItem`, `List` / `ListItem`
- `Table`, `Row`, `Cell`
- `Dialog`, `Alert`, `Tooltip`

`Unknown` infers the role from the node tag; `Nothing` excludes the node from the accessibility tree.

## AccessibilityState: dynamic state

Push states into `AccessibilityInfo.states` and return `Update::RefreshDom` when visual state changes:

- `Unavailable`, `Selected`, `Focused` (managed automatically)
- `CheckedTrue`, `CheckedFalse`, `Readonly`, `Default`
- `Expanded`, `Collapsed`, `Busy`, `Offscreen`
- `Focusable`, `Selectable`, `Multiselectable`
- `Linked`, `Traversed`, `Protected`

## AccessibilityAction: what assistive tech can do

```rust,ignore
pub enum AccessibilityAction {
    Default, Focus, Blur,
    Collapse, Expand,
    ScrollIntoView,
    Increment, Decrement,
    ShowContextMenu, HideTooltip, ShowTooltip,
    ScrollUp, ScrollDown, ScrollLeft, ScrollRight,
    ReplaceSelectedText(AzString),
    ScrollToPoint(LogicalPosition),
    SetScrollOffset(LogicalPosition),
    SetTextSelection(TextSelectionStartEnd),
    SetSequentialFocusNavigationStartingPoint,
    SetValue(AzString),
    SetNumericValue(FloatValue),
    CustomAction(i32),
}
```

Focus, activation, and text-editing actions (`SetTextSelection`, `ReplaceSelectedText`, `SetValue`) are populated automatically for focusable, clickable, and editable nodes. Add custom entries (such as `Increment` and `Decrement` on custom sliders) via `supported_actions`.

## Live regions

Set `is_live_region = true` on containers whose text updates asynchronously (chat logs, status banners, toasts) so screen readers announce updates without moving focus.

## Headings

Use `Dom::create_h1`..`create_h6` rather than styled `<div>` elements so assistive technologies expose heading levels and navigation automatically.

## Focus and text editing

The accessibility tree mirrors the active focus node and exposes editable text, cursor offsets, and selection bounds for inputs, `<textarea>`, and `contenteditable` nodes.

## Action requests are events

Incoming accessibility actions dispatch through the standard event pipeline:

- `Default`, `Focus`, `Blur`: trigger click/focus/blur event filters.
- Scroll actions: update matching scroll containers.
- `SetValue`, `ReplaceSelectedText`, `SetTextSelection`: edit focused text fields.
- `CustomAction(i32)`: invokes callbacks registered on the node.

## Enabling the feature

Enable the `a11y` feature to publish platform accessibility trees (`SmallAriaInfo` data compiles without it as a no-op):

```toml
# Cargo.toml
[dependencies]
azul = { version = "$VERSION", registry = "azul", features = ["a11y"] }
```
