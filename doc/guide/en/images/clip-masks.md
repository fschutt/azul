---
slug: images/clip-masks
title: Clip Masks
language: en
canonical_slug: images/clip-masks
audience: external
maturity: wip
guide_order: 94
topic_only: false
short_desc: Clipping a node to an image's alpha, and to an SVG path
prerequisites: [hello-world, images]
tracked_files:
  - core/src/dom.rs
  - layout/src/solver3/display_list.rs
default-search-keys:
  - ImageMask
  - with_clip_mask
  - change_node_image_mask
  - SvgNodeData
---

# Clip Masks

A clip mask decides, per pixel, how much of a node is drawn. Anything
that produces an image can be a mask - including an image callback,
which is what makes a mask animatable.

## Introduction

Clip masks apply at paint time without altering layout geometry: raster masks clip to an `ImageRef` alpha channel, and vector masks clip to SVG path geometry.

## An image as a mask

```rust,no_run
use azul::prelude::*;
use azul::image::ImageMask;

let mask = ImageMask {
    image: mask_image,                       // alpha is what counts
    rect: LogicalRect::create(
        LogicalPosition::create(0.0, 0.0),
        LogicalSize::create(200.0, 200.0),
    ),
    repeat: false,
};

let avatar = Dom::create_image(photo).with_clip_mask(mask);
```

`ImageMask.image` provides per-pixel alpha coverage. `rect` uses element-local coordinates relative to the node's top-left corner, and coverage outside `rect` is zero.

Setting `repeat: true` tiles the mask across the element at display-list build time at source image resolution; non-CPU images (GL textures, image callbacks) and tile sheets exceeding `4096x4096` draw once without tiling.

## An SVG path as a mask

Nodes carrying SVG path geometry clip to that path, rasterized in the coordinate space of the nearest `<svg>` ancestor's `viewBox`. SVG path masking requires the `cpurender` feature (without it, a warning is logged and the node renders unclipped).

## Changing the mask from a callback

```rust,ignore
info.change_node_image_mask(dom_id, node_id, new_mask);
```

`change_node_image_mask` patches the active display list directly without running `layout()` or DOM diffing, making per-frame mask updates (driven from a [timer](../animations/timers.md) returning `Update::DoNothing`) inexpensive. Masks backed by `ImageRef::callback` can also redraw in place via `update_image_callback()`.

## Cross-references

- [Image Callbacks](image-callbacks.md): dynamic callback-backed images.
- [Images](../images.md): `ImageRef` construction.
- [SVG](svg.md): SVG geometry model.
