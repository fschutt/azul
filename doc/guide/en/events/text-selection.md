---
slug: events/text-selection
title: Text Selection
language: en
canonical_slug: events/text-selection
audience: external
maturity: wip
guide_order: 63
topic_only: false
short_desc: Selection ranges, multiple cursors, remote selections and the rich clipboard
prerequisites: [events, events/text-input]
tracked_files:
  - core/src/hit_test.rs
  - core/src/selection.rs
  - layout/src/widgets/text_input.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - CallbackInfo
  - Selection
  - SelectionState
  - SelectionRange
  - SelectionVec
  - SelectionRangeVec
  - SelectionId
  - GraphemeClusterId
  - CursorAffinity
  - TextCursor
  - DomNodeId
---

# Text Selection

## Introduction

Selection in Azul follows the W3C Selection model: a directed range with an **anchor** (start point) and a **focus** (current endpoint). Ranges can span any text block or subtree in the DOM.

## Positions: TextCursor

A position in editable text is a `TextCursor`:

```rust,ignore
use azul::prelude::*;
let cursor = TextCursor {
    cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: 5 },
    affinity: CursorAffinity::Leading,
};
```

`GraphemeClusterId` identifies a grapheme cluster in the original inline content across Bidi reordering and line breaks. `CursorAffinity` distinguishes the two edges of a cluster:

- `Leading`: left edge in LTR text, right edge in RTL text.
- `Trailing`: right edge in LTR text, left edge in RTL text.

`(cluster, Leading)` and `(previous_cluster, Trailing)` share a visual point within a single run but separate across line wraps and Bidi run boundaries.

## Ranges: SelectionRange and Selection

```rust,ignore
use azul::prelude::*;
fn build(start: TextCursor, end: TextCursor) {
    let range = SelectionRange { start, end };
    let sel: Selection = Selection::Range(range);          // highlighted
    let caret: Selection = Selection::Cursor(start);       // blinking caret
}
```

`Selection` is either `Cursor` (collapsed caret) or `Range` (highlighted span). `start` may follow `end` when dragging backwards.

## DOM order, not visual order

Selection ranges follow DOM source order even when layout reverses visual order (`flex-direction: row-reverse`, `direction: rtl`). Highlight rectangles reflect visual cluster positions while selected content follows DOM order.

## Reading the current selection

Selection queries take a `DomId` because a window can contain multiple DOMs (such as the root document and virtual views):

```rust,ignore
let any     = info.has_any_selection();               // anywhere in the window
let here    = info.has_selection(dom_id);
let state   = info.get_selection(dom_id);             // OptionSelectionState
let ranges  = info.get_selection_ranges(dom_id);
let n       = info.get_selection_count(dom_id);
```

`SelectionState` holds `node_id` and `selections`. For per-node queries (`node_has_selection`, `get_node_selection_ranges`), see [Node Tree & Hit Testing](node-tree.md).

Read selection state inside `Hover(MouseUp)` or `Focus(FocusReceived)` callbacks:

```rust,no_run
use azul::prelude::*;
use azul::dom::DomId;

extern "C" fn on_select(_data: RefAny, info: CallbackInfo) -> Update {
    if let Some(state) = info.get_selection(DomId::create_default()).into_option() {
        let _ranges = &state.selections;
        // ... update UI ...
    }
    Update::DoNothing
}
```

## Multiple cursors

The selection model supports multiple cursors and ranges per DOM:

```rust,ignore
let id = info.add_cursor(dom_id, node_id, cursor);              // a caret
let id = info.add_selection_range(dom_id, node_id, range);      // a range
info.remove_selection_by_id(id);
```

`add_cursor` and `add_selection_range` return a `SelectionId` that remains valid across edits for removal with `remove_selection_by_id`.

`get_primary_cursor(dom_id)` returns the active caret and `get_primary_selection(dom_id)` its selection. `get_multi_cursor_selections(dom_id)` returns all cursors with their IDs.

`set_selection(dom_id, node_id, selection)` replaces the selection state for the target node.

`process_text_selection_click(position, time_ms)` advances click-count selection state (double-click word, triple-click line) using the event timestamp.

## Other users' selections

Render remote collaborator selections through `CallbackInfo` so the engine paints and reflows them with the text:

```rust,ignore
info.set_selection_owner_color(owner, ColorU::from_str("#e2725b"));
info.set_remote_selections(owner, selections);
// on disconnect:
info.clear_remote_selections(owner);
info.clear_selection_owner_color(owner);
```

Each `SelectionOwner` identifies one collaborator. `get_document_selection()` returns the selection in document-level spans (`DocumentSelectionSpanVec`) rather than node IDs.

## Copy, cut, paste

The clipboard exchanges `ClipboardContent`, carrying plain text alongside styled runs, HTML, files, image bytes, and URLs:

```rust,ignore
let content = info.get_clipboard_content();        // OptionClipboardContent
info.set_clipboard_content(content);
```

Set custom copy or cut payloads before the default action runs:

```rust,ignore
info.set_copy_content(node, content);
info.set_cut_content(node, content);
```

Default `Ctrl+C` / `Ctrl+X` / `Ctrl+V` handlers copy, cut, or paste at the caret. For dry-run inspection (`inspect_copy_changeset`, `inspect_cut_changeset`, `inspect_paste_target_range`), see [Text Input](text-input.md).

## Painting the highlight

Selection highlights paint behind glyphs through the incremental display-list path (see [Text Input](text-input.md)) without running `layout()`.

Style selection highlights with `::selection` (or `-azul-selection-background-color`, `-azul-selection-color`, and `-azul-selection-radius`):

```css
::selection {
    background-color: #b3d4fc;
    color: #000;
}
```

## Known limitations

- **Horizontal highlight axis.** `UnifiedLayout::get_selection_rects` builds highlight rectangles along horizontal line coordinates (`x`/`width` per line box) rather than rotating along vertical axes for `writing-mode: vertical-*`.
- **Per-block highlight rects.** Cross-block `TextSelection` resolves highlights per inline formatting context (`TextBlock`) rather than filling whitespace gaps between separate block containers.

## More methods

**Reading** - `has_any_selection`, `has_selection`, `get_selection`, `get_selection_ranges`, `get_selection_count`, `get_document_selection`.

**Cursors and ranges** - `add_cursor`, `add_selection_range`, `set_selection`, `set_select_all_range` (overrides what `Ctrl+A` selects on a target node), `remove_selection_by_id`, `get_primary_cursor`, `get_primary_selection`, `get_multi_cursor_selections`, `process_text_selection_click`.

**Remote selections** - `set_remote_selections`, `clear_remote_selections`, `set_selection_owner_color`, `clear_selection_owner_color`.

**Clipboard** - `get_clipboard_content`, `set_clipboard_content`, `set_copy_content`, `set_cut_content`.
