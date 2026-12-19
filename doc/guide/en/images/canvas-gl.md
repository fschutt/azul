---
slug: images/canvas-gl
title: GL Canvas
language: en
canonical_slug: images/canvas-gl
audience: external
maturity: wip
guide_order: 92
topic_only: false
short_desc: Embedding an OpenGL canvas inside a Dom node
prerequisites: [images]
tracked_files:
  - core/src/svg.rs
  - core/src/svg_path_parser.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - ImageRef
  - Texture
  - GlContextPtr
  - RenderImageCallback
  - RenderImageCallbackInfo
  - HidpiAdjustedBounds
  - CallbackInfo
  - RefAny
  - Update
---

# GL Canvas

## Introduction

A render-image callback receives an OpenGL context (`OptionGlContextPtr`) and the laid-out bounds of its DOM node, returning an `ImageRef` for size-dependent or animated drawing.

## The callback

```rust,ignore
pub type RenderImageCallbackType =
    extern "C" fn(RefAny, RenderImageCallbackInfo) -> ImageRef;
```

Wrap a function pointer with `RenderImageCallback::create(...)` and `.to_core()`:

```rust,no_run
use azul::prelude::*;

extern "C" 
fn render(_data: RefAny, _info: RenderImageCallbackInfo) -> ImageRef {
    // ... build texture ...
    panic!("returned a Texture-backed ImageRef")
}

fn build(state: RefAny) -> Dom {
    Dom::create_image(ImageRef::callback(
        RenderImageCallback::create(render).to_core(),
        state,
    ))
}
```

`RenderImageCallbackInfo` provides:

- `get_bounds()`: returns `HidpiAdjustedBounds` (logical and physical dimensions).
- `get_gl_context()`: returns `OptionGlContextPtr` (`None` on non-GL backends).
- `get_callback_node_id()`: returns the `DomNodeId` carrying this callback.
- `get_ctx()`: returns the binding context (`OptionRefAny`).

## Allocating a texture

`Texture::allocate_rgba8` creates an RGBA8 texture matching `PhysicalSizeU32`:

```rust,no_run
use azul::prelude::*;

fn body(info: &mut RenderImageCallbackInfo) -> Option<Texture> {
    let gl = info.get_gl_context().into_option()?;
    let size = info.get_bounds().get_physical_size();
    let mut texture = Texture::allocate_rgba8(
        gl, size, ColorU::white(),
    );
    texture.clear();
    Some(texture)
}
```

Allocating at `get_physical_size()` renders 1:1 with device pixels.

## Drawing tessellated SVG into a texture

`Texture::draw_tesselated_svg_gpu_node` draws a `TessellatedGPUSvgNode` with target size, fill color, and `StyleTransform` steps (percentage translations resolve against the texture dimensions):

```rust,no_run
use azul::prelude::*;

fn run(
    texture: &mut Texture, 
    mesh: TessellatedGPUSvgNode,
    size: PhysicalSizeU32, 
    deg: f32
) {
    texture.draw_tesselated_svg_gpu_node(
        mesh,
        size,
        ColorU::from_str("#cc00cc"),
        vec![
            StyleTransform::Translate(StyleTransformTranslate2D {
                x: PixelValue::percent(50.0),
                y: PixelValue::percent(50.0),
            }),
            StyleTransform::Rotate(AngleValue::deg(deg)),
        ],
    );
}
```

Call `texture.apply_fxaa()` for single-pass post-process anti-aliasing.

## Returning the texture

Convert the `Texture` with `ImageRef::gl_texture(texture)`:

```rust,no_run
use azul::prelude::*;

fn done(t: Texture) -> ImageRef {
  ImageRef::gl_texture(t)
}
```

If no GL context is available or rendering fails, return `ImageRef::null_image` of the same dimensions so layout space remains reserved.

## When the callback runs

A render-image callback runs:

1. On initial mount once layout assigns bounds.
2. When its laid-out bounds change or on explicit invalidation (`update_image_callback`, `update_all_image_callbacks`, or `Update::RefreshDom` from a [timer](../animations/timers.md)).
3. Never if unmounted or if the active backend has no render-image support.

Store cached GPU buffers or intermediate textures in the callback's `RefAny` state.

## A complete loop

Upload tessellated buffers once on startup and redraw per tick in the render callback:

```rust,no_run
use azul::prelude::*;

struct AppState {
    rotation_deg: f32,
    fill_buffer: Option<TessellatedGPUSvgNode>,
}

extern "C" 
fn render(mut data: RefAny, mut info: RenderImageCallbackInfo) -> ImageRef {
    let size = info.get_bounds().get_physical_size();
    let invalid = ImageRef::null_image(
        size.width as usize, size.height as usize,
        RawImageFormat::RGBA8, U8VecRef::from(&[][..]),
    );
    let result = (|| {
        let mut state = data.downcast_mut::<AppState>()?;
        let gl = info.get_gl_context().into_option()?;
        let buffer = state.fill_buffer.as_ref()?.clone();
        let mut texture = Texture::allocate_rgba8(gl, size, ColorU::white());
        texture.clear();
        texture.draw_tesselated_svg_gpu_node(
            buffer, size, ColorU::from_str("#0080ff"),
            vec![],
        );
        texture.apply_fxaa();
        Some(ImageRef::gl_texture(texture))
    })();
    result.unwrap_or(invalid)
}
```

See `examples/rust/src/opengl.rs` for the full runnable example.

## Lifetime and cleanup

`Texture` and `GlContextPtr` are reference-counted. Returning a new `ImageRef::gl_texture(...)` releases the previous texture when the display list drops its old reference. Cloning `GlContextPtr` into callback state keeps context creation out of per-frame rendering.
