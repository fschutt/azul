---
slug: dom/reconciliation
title: Reconciliation
language: en
canonical_slug: dom/reconciliation
audience: external
maturity: mature
guide_order: 51
topic_only: false
short_desc: Diffing, restyle scope, and damage-rect repaint
prerequisites: [dom]
tracked_files:
  - core/src/diff.rs
  - core/src/styled_dom.rs
  - css/src/props/property.rs
  - layout/src/cpurender/compositor.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:53:30Z
default-search-keys:
  - Dom
  - Update
  - AttributeType
  - with_merge_callback
  - DatasetMergeCallback
  - EventFilter
---

# Reconciliation

## Introduction

Returning `Update::RefreshDom` runs `layout()` to produce a new `Dom` tree. The reconciler matches new nodes against the previous tree, classifies what changed, and selects the narrowest update path. A hover highlight on a single button repaints only that button's rectangle regardless of total tree size.

## Matching new to old

Reconciliation classifies each node into one of four outcomes:

- **Stable**: matched to an old node at the same logical position. Merge callbacks run, and focus and scroll state migrate.
- **Moved**: matched to an old node at a different parent or sibling position. Merge callbacks, focus, and scroll state migrate.
- **Created**: unmatched node in the new tree. Fires `AfterMount` (`LifecycleReason::InitialMount`).
- **Destroyed**: unmatched node in the old tree. Fires `BeforeUnmount` (`LifecycleReason::Unmount`) and drops its dataset.

When sibling order is stable, positional matching pairs nodes by index. For example, the third `<li>` inside `<div id="notes">` matches its predecessor even when its text content changes.

When sibling order can change (sortable lists, drag-and-drop, virtualized scrolling), positional matching loses focus, cursor state, and datasets across reorders. Set a stable key with `Dom::with_key` (or enable `NodeIdentityConfig::id_is_key` for CSS IDs) so the reconciler matches nodes by identity instead of position.

## What does and doesn't trigger work

The reconciler and restyler classify property changes into four `RelayoutScope` tiers:

- **Repaint only (`RelayoutScope::None`)**: color, background, opacity, transform, caret styling, `object-fit`, `clip`. Updates the display list and re-rasterizes damaged regions without running layout.
- **Inline reshape (`RelayoutScope::IfcOnly`)**: `font-style`, `vertical-align`, `letter-spacing`, and other text properties inside an inline formatting context. Reflows only that inline context unless its height changes (which promotes to `SizingOnly`).
- **Local resize (`RelayoutScope::SizingOnly`)**: `width`, `height`, `padding`, `border-*-width`, `scrollbar-gutter`. Recomputes the node's box size and repositions subsequent siblings in the parent.
- **Full subtree relayout (`RelayoutScope::Full`)**: changes to `display`, `position`, `float`, `margin`, flex, grid, or overflow properties.

Pseudo-class transitions (`:hover`, `:focus`, `:active`) go through the same classification, so a `:hover` background change skips layout.

## Lazy paint

On a repaint-only update, the CPU compositor compares the previous and current display lists (`compute_display_list_damage`) and rasterizes only damaged rectangles. Pixels outside those rectangles remain blitted from the previous frame.

For a hover change on a button, only the button's bounding rectangle is re-rasterized.

On a grow-only window resize, `compute_resize_damage` emits damage only for the new right and bottom strips while preserving existing pixels.

## Per-frame flow

1. `layout()` returns a fresh `Dom`.
2. `reconcile_dom` matches new nodes against old nodes and emits lifecycle events (`AfterMount`, `BeforeUnmount`, `Updated`, `NodeResized`).
3. Restyle promotes changes to the smallest required `RelayoutScope`; if nothing layout-affecting changed, layout is skipped.
4. The display list updates for changed nodes.
5. The renderer diffs display lists and collects damage rectangles.
6. Only damaged rectangles rasterize.

## Merge callbacks across the diff

For matched nodes (`Stable` and `Moved`), any registered `DatasetMergeCallback` runs during `transfer_states`, receiving the new and old `RefAny` datasets before the old tree drops. See [Merge Callbacks](merge-callbacks.md).

Unmatched new nodes fire `AfterMount` without merging. Unmatched old nodes drop their datasets and fire `BeforeUnmount`.

## Internals

`core/src/diff.rs` implements the six matching passes (explicit key or keyed CSS ID, unique subtree hash, bottom-up child identity, positional structural key, parent-gated content hash, and parent-gated structural hash), `NodeChangeSet` flags, and `RelayoutScope` promotion. `layout/src/cpurender/compositor.rs` computes display-list and resize damage rectangles.
