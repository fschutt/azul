---
slug: images/image-callbacks
title: Image Callbacks
language: en
canonical_slug: images/image-callbacks
audience: external
maturity: wip
guide_order: 93
topic_only: false
short_desc: Nodes that draw themselves - CPU or GPU - and how to make one repaint
prerequisites: [hello-world, images, events/callbacks]
tracked_files:
  - core/src/resources.rs
  - core/src/callbacks.rs
  - layout/src/callbacks.rs
  - apps/paint/src/lib.rs
default-search-keys:
  - ImageRef
  - RenderImageCallback
  - RenderImageCallbackInfo
  - update_image_callback
  - update_all_image_callbacks
  - get_bounds
---

# Image Callbacks

An image node does not have to hold pixels. `ImageRef::callback()`
makes a node that produces its content on demand, once layout knows how
big it is - a paint canvas, a chart, a map tile, a video frame.

## Introduction

While [GL Canvas](canvas-gl.md) covers GPU `Texture` rendering, `ImageRef::callback` is backend-agnostic: a callback can return either an OpenGL texture or a CPU `RawImage`.

## The callback

```rust,no_run
use azul::prelude::*;

extern "C" fn render(mut data: RefAny, mut info: RenderImageCallbackInfo) -> ImageRef {
    let size = info.get_bounds().get_logical_size();
    let (w, h) = (size.width.max(1.0) as u32, size.height.max(1.0) as u32);
    // ... draw into a buffer of w x h ...
    ImageRef::null_image(w as usize, h as usize,
                         RawImageFormat::RGBA8, U8VecRef::from(&[][..]))
}

fn canvas(state: RefAny) -> Dom {
    Dom::create_image(ImageRef::callback(
        RenderImageCallback::create(render).to_core(),
        state,
    ))
}
```

Pass callback-specific buffers in the `RefAny` argument attached to `ImageRef::callback`.

`RenderImageCallbackInfo` provides `get_bounds()` (the laid-out dimensions), `get_callback_node_id()`, `get_gl_context()` (`None` when running without OpenGL), and `log(level, message)` for diagnostics during paint. Always return a non-empty `ImageRef` (such as `null_image` at the laid-out size) so errors do not silently collapse to zero-sized output.

## Making it repaint

Callbacks run when mounted, when their laid-out size changes, or when invalidated explicitly:

```rust,ignore
info.update_image_callback(dom_id, node_id);   // this node
info.update_all_image_callbacks();             // every image callback
```

Prefer `update_image_callback` for single-node updates; use `update_all_image_callbacks` after display/context changes such as DPI or GL context loss.

Because `NodeHierarchyItemId::into_raw()` uses `0` for `None` and 1-based indices (`idx + 1`) for nodes, subtract `1` when converting to `NodeId`:

```rust,ignore
if let Some(node) = info.get_node_id_by_marker(marker).into_option() {
    let raw = node.node.into_raw();
    if raw != 0 {
        info.update_image_callback(node.dom, NodeId { inner: raw - 1 });
    }
}
```

See [Node Tree & Hit Testing](../events/node-tree.md) for marker lookup.

## Redrawing only when something changed

Store a revision number and cached `ImageRef` in the callback state to avoid redundant rasterization on frequent `update_image_callback` calls:

```rust,ignore
struct CanvasCache {
    model: RefAny,     // the document being drawn
    image: Option<ImageRef>,
    rendered_rev: u64, // which revision `image` was rendered from
}
```

Return the cached `ImageRef` whenever the model revision matches `rendered_rev`.

## Animation

Trigger `update_image_callback` from a [timer](../animations/timers.md) and return `Update::DoNothing` so only the image node repaints without rebuilding the DOM. Reserve `Update::RefreshDom` for structural DOM changes.

## Swapping an image without a rebuild

When replacing existing image data without a render callback, update the display list in place:

```rust,ignore
info.change_node_image(dom_id, node_id, new_image, UpdateImageType::Content);
```

`UpdateImageType::Content` updates the image node content and `UpdateImageType::Background` updates CSS background images without running `layout()`.

To pass decoded assets from background tasks into future layouts, update the named image cache:

```rust,ignore
info.add_image_to_cache("logo".into(), image_ref);
info.remove_image_from_cache("logo".into());
```

`ImageRef` shares uploads across clones by content hash and frees memory when the final reference drops.

## Cross-references

- [GL Canvas](canvas-gl.md): OpenGL texture rendering.
- [Clip Masks](clip-masks.md): image and SVG masking.
- [Images](../images.md): `ImageRef` and `RawImage` fundamentals.
