---
slug: dom/merge-callbacks
title: Merge Callbacks
language: en
canonical_slug: dom/merge-callbacks
audience: external
maturity: mature
guide_order: 53
topic_only: false
short_desc: How widgets keep heavy resources across a layout rebuild
prerequisites: [dom, dom/datasets, dom/reconciliation]
tracked_files:
  - core/src/dom.rs
  - core/src/diff.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T05:53:30Z
default-search-keys:
  - Dom
  - RefAny
  - DatasetMergeCallback
  - DatasetMergeCallbackType
  - with_merge_callback
  - Update
---

# Merge Callbacks

## Introduction

A merge callback preserves per-node resources across `layout()` rebuilds. During reconciliation, the framework passes both the new frame's `RefAny` dataset and the previous frame's `RefAny` dataset to your merge function, then installs the returned `RefAny` on the new node.

## The problem

A [dataset](datasets.md) is recreated each time `layout()` returns a new `Dom` on `Update::RefreshDom`, and the previous node's dataset drops. Rebuilding heavy resources (such as an encoder, decoder, or GL texture) on every unrelated UI rebuild wastes work and drops live state.

## The fix

Attach a `DatasetMergeCallback` to the node with `Dom::with_merge_callback`:

```rust,ignore
pub type DatasetMergeCallbackType =
    extern "C" fn(new_data: RefAny, old_data: RefAny) -> RefAny;
```

`new_data` holds the desired state built by `layout()`, and `old_data` holds the previous frame's state. Move retained fields from `old_data` into `new_data` and return the merged `RefAny`. Unmoved fields drop with `old_data`, and any `RefAny` clones in the new DOM that pointed to the discarded `new_data` or `old_data` are repointed to the returned value.

```text
              layout()  →  fresh Dom (desired state)
                                  │
                                  ▼
                         ┌─────────────────┐
                         │   diff pass     │
                         └─────────────────┘
                                  │
                  matched node?   │  no  → drop old, install new
                                  │ yes
                                  ▼
                      ┌────────────────────────┐
                      │ merge_fn(new, old) → m │
                      └────────────────────────┘
                                  │
                                  ▼
                         install m on new node
```

## When it fires

`transfer_states` runs the merge callback only when all three conditions hold:

- The new node registers a merge callback via `with_merge_callback(...)`.
- Both the old node and the new node carry a `RefAny` dataset.
- Reconciliation matched the two nodes (`Stable` or `Moved`).

If any condition fails, no merge runs: the new node keeps the dataset built by `layout()`, and the old dataset drops.

To keep a node matched across sibling reorders, attach a key with `with_key(...)`. Without a key, positional matching only holds while sibling order is unchanged (unless `NodeIdentityConfig::id_is_key` is enabled). See [Reconciliation](reconciliation.md).

## Worked example: a video encoder

In a video pane, the application stores `VideoConfig` (desired parameters) while `VideoPaneState` holds widget-owned handles (`encoder`, `gl_texture`, `last_frame_idx`).

```rust,ignore
use azul::prelude::*;

#[derive(Clone, PartialEq)]
pub struct VideoConfig {
    pub source_path: String,
    pub width: u32, pub height: u32,
    pub codec: String,
    pub bitrate_kbps: u32,
    pub overlay_text: Option<String>,
}

pub struct VideoPaneState {
    pub config: VideoConfig,
    pub encoder: Option<FfmpegEncoder>,
    pub gl_texture: Option<GlTexture>,
    pub last_frame_idx: u64,
}
# pub struct FfmpegEncoder; pub struct GlTexture;
# impl FfmpegEncoder {
#     pub fn open(_: &VideoConfig) -> Self { Self }
#     pub fn reconfigure(&mut self, _: &VideoConfig) {}
# }
```

`reconcile_video` takes the encoder and texture from `old_data` and keeps them when the config remains compatible; otherwise they drop with `old_data`.

```rust,ignore
extern "C" fn reconcile_video(new_data: RefAny, old_data: RefAny) -> RefAny {
    let mut new = new_data.clone();
    let mut new_state = match new.downcast_mut::<VideoPaneState>() {
        Some(s) => s,
        None => return new_data,
    };
    let mut old = old_data.clone();
    let mut old_state = match old.downcast_mut::<VideoPaneState>() {
        Some(s) => s,
        None => return new_data,
    };

    if let Some(mut enc) = old_state.encoder.take() {
        if encoder_compatible(&new_state.config, &old_state.config) {
            enc.reconfigure(&new_state.config);
            new_state.encoder = Some(enc);
        }
    }
    if let Some(tex) = old_state.gl_texture.take() {
        if texture_compatible(&new_state.config, &old_state.config) {
            new_state.gl_texture = Some(tex);
        }
    }
    new_state.last_frame_idx = old_state.last_frame_idx;

    drop(new_state);
    drop(old_state);
    new
}

fn encoder_compatible(a: &VideoConfig, b: &VideoConfig) -> bool {
    a.source_path == b.source_path && a.codec == b.codec
}
fn texture_compatible(a: &VideoConfig, b: &VideoConfig) -> bool {
    a.width == b.width && a.height == b.height
}
```

Each `layout()` call builds a fresh `VideoPaneState` with `encoder: None` and `gl_texture: None`, and the merge callback populates them from the previous frame.

```rust,ignore
pub fn video_pane(config: VideoConfig) -> Dom {
    let key = stable_key_for(&config.source_path);
    let state = RefAny::new(VideoPaneState {
        config,
        encoder: None,
        gl_texture: None,
        last_frame_idx: 0,
    });
    Dom::create_div()
        .with_class("video-pane".into())
        .with_dataset(OptionRefAny::Some(state))
        .with_merge_callback(reconcile_video)
        // The reconciler matches nodes by identity, and an explicit key is the
        // stable half of it - give the node one when its position can move.
        .with_key(key)
}
# fn stable_key_for(source: &str) -> String { source.to_string() }
```

On `Update::RefreshDom`:

1. `layout()` builds a fresh `VideoPaneState` with `encoder: None` and `gl_texture: None`.
2. Reconciliation matches old and new nodes by key.
3. `reconcile_video` moves `encoder` when source and codec match, and moves `gl_texture` when dimensions match.
4. The new node takes ownership of the retained handles and the emptied old `VideoPaneState` drops.

If the pane is removed from the tree, reconciliation classifies the old node as destroyed, skips the merge callback, and drops `VideoPaneState` along with `FfmpegEncoder` and `GlTexture`.

## Designing a merge function

- **Return `new_data` if downcasting fails.** That falls back cleanly to the freshly built state.
- **Wrap transferable resources in `Option<T>`.** Use `Option::take()` to move ownership out of `old_data`; any unmoved fields drop with `old_data`.
- **Validate config compatibility before moving.** Compare `new_data` (desired config) against `old_data` (active config) and drop stale resources so the widget rebuilds them.
- **`RefAny::clone()` is shallow.** Cloning increments the shared reference count without copying heavy fields until `take()` moves them.

## When to use this versus app-state RefAny

Store singleton resources directly in the application's top-level `RefAny`.

Use datasets with merge callbacks when resource lifetime is bound to dynamic widget instances in the DOM tree (such as per-row video panes), eliminating manual `HashMap` synchronization on the application model:

- Application data lives in the root `RefAny` read by `layout()`.
- Per-instance widget handles live in node datasets paired with `with_merge_callback`.
