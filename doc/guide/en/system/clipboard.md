---
slug: system/clipboard
title: Clipboard
language: en
canonical_slug: system/clipboard
audience: external
maturity: wip
guide_order: 122
topic_only: false
short_desc: Reading and writing the system clipboard
prerequisites: [events]
tracked_files:
  - layout/src/managers/clipboard.rs
  - layout/src/managers/selection.rs
  - layout/src/callbacks.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T00:00:00Z
default-search-keys:
  - ClipboardContent
  - CallbackInfo
  - get_clipboard_content
  - set_clipboard_content
  - set_cut_content
  - set_copy_content
  - inspect_copy_changeset
  - inspect_cut_changeset
---

# Clipboard

## Introduction

Callbacks read and write clipboard data through `CallbackInfo`. During paste events, the platform stages clipboard data before running callbacks; during copy or cut events, callbacks can inspect or replace the queued `ClipboardContent` before it is committed to the OS clipboard.

```rust,no_run
use azul::prelude::*;

extern "C" 
fn on_paste(_data: RefAny, info: CallbackInfo) -> Update {
    if let Some(content) = info.get_clipboard_content().into_option() {
        println!("about to paste: {:?}", content.plain_text.as_str());
    }
    Update::DoNothing
}
```

## Data model

`ClipboardContent` carries plain text, styled text runs, optional HTML, file paths, images, links, and concealed flags:

```rust,ignore
pub struct ClipboardContent {
    pub plain_text: AzString,
    pub styled_runs: StyledTextRunVec,
    pub html: OptionString,
    pub files: StringVec,
    pub image: OptionClipboardImage,
    pub link: OptionClipboardLink,
    pub concealed: bool,
}

pub struct StyledTextRun {
    pub text:        AzString,
    pub font_family: OptionString,
    pub font_size_px: f32,
    pub color:       ColorU,
    pub is_bold:     bool,
    pub is_italic:   bool,
}
```

Both `plain_text` and rich clipboard payloads (`styled_runs`, `html`, `image`, `files`) round-trip through the platform clipboard bridge.

## Reading the clipboard during paste

`CallbackInfo::get_clipboard_content()` returns `OptionClipboardContent` during a paste event (or use `get_system_clipboard()` to read directly):

```rust,no_run
use azul::prelude::*;

extern "C" 
fn block_long_pastes(_data: RefAny, info: CallbackInfo) -> Update {
    let Some(content) = info.get_clipboard_content().into_option() else {
        return Update::DoNothing;
    };

    if content.plain_text.as_str().len() > 10_000 {
        return Update::DoNothing;
    }

    Update::RefreshDom
}
```

## Overriding what gets copied

`CallbackInfo::set_clipboard_content` queues a `ClipboardContent` replacement for the active copy/cut operation:

```rust,no_run
use azul::prelude::*;

extern "C" 
fn rewrite_copy(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_clipboard_content(ClipboardContent {
        plain_text: "[copied via my-app]".into(),
        styled_runs: StyledTextRunVec::from_vec(vec![]),
        ..Default::default()
    });
    Update::DoNothing
}
```

For explicit target nodes, call `CallbackInfo::set_copy_content(target, content)` or `CallbackInfo::set_cut_content(target, content)`.

## Inspecting before commit

`CallbackInfo::inspect_copy_changeset(target)` and `CallbackInfo::inspect_cut_changeset(target)` return the `OptionClipboardContent` currently queued for `target` before it is committed to the OS clipboard.

## Common pitfalls

- `get_clipboard_content()` only holds staged paste data while a paste event is active (`get_system_clipboard()` reads the OS clipboard directly).
- `set_clipboard_content`, `set_copy_content`, and `set_cut_content` queue changes committed after the callback batch finishes, so the OS clipboard updates after the callback returns.
