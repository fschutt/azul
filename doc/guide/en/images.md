---
slug: images
title: Images
language: en
canonical_slug: images
audience: external
maturity: wip
guide_order: 90
topic_only: false
short_desc: Loading raster images and CSS backgrounds
prerequisites: [dom]
tracked_files:
  - core/src/svg.rs
  - core/src/svg_path_parser.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - ImageRef
  - RawImage
  - RawImageData
  - RawImageFormat
  - Texture
  - RenderImageCallbackInfo
  - Dom
  - encode_png
  - encode_jpeg
  - get_size
---

# Images

## Introduction

Azul renders pixel buffers, tessellated SVG geometry, and OpenGL textures through `ImageRef` nodes created via `Dom::create_image(image_ref)`:

- Raster image (`RawImageFormat`): PNG, JPEG, BMP, GIF, TIFF, TGA, PNM, or raw pixel arrays (optional decoders: QOI, farbfeld, DDS, OpenEXR).
- Vector / SVG: `SvgPath` and `SvgMultiPolygon` tessellation, plus XML `<svg>` parsing (`Svg` / `RawImage::from_svg`).
- GPU texture: OpenGL `Texture` handles allocated directly or via `ImageRef::callback(...)`.

`ImageRef` is content-hashed and reference-counted; cloning reuses the uploaded renderer resource until the last reference drops.

## ImageRef

`ImageRef` is `Send + Sync` and constructed with:

- `ImageRef::null_image(width, height, format, tag)`: placeholder slot of known size.
- `ImageRef::create_rawimage(raw)` (or `ImageRef::raw_image(raw)`): wraps a CPU pixel buffer (`OptionImageRef`).
- `ImageRef::gl_texture(texture)` (or `ImageRef::create_gltexture(texture)`): wraps an OpenGL `Texture`.
- `ImageRef::callback(cb, data)`: invokes a `CoreRenderImageCallback` after layout assigns box dimensions.

Inspect handles with `is_null_image`, `is_raw_image`, `is_gl_texture`, `is_callback`, `is_invalid`, `get_size`, and `get_hash`.

## Raster images

`RawImage` holds raw pixels with `RawImageFormat`: `R8`, `RG8`, `RGB8`, `RGBA8`, `R16`, `RG16`, `RGB16`, `RGBA16`, `BGR8`, `BGRA8`, `RGBF32`, `RGBAF32`, and NV12 variants (`NV12Rec601Video`, `NV12Rec601Full`, `NV12Rec709Video`, `NV12Rec709Full`).

```rust,no_run
use azul::prelude::*;

fn load_pixels() -> Vec<u8> { vec![] }

let bytes: Vec<u8> = load_pixels();
let raw = RawImage {
    pixels: RawImageData::U8(bytes.into()),
    width: 256,
    height: 256,
    premultiplied_alpha: true,
    data_format: RawImageFormat::RGBA8,
    tag: Vec::new().into(),
};
let image_ref = ImageRef::create_rawimage(raw)
    .into_option()
    .expect("invalid pixel data");
let dom = Dom::create_image(image_ref);
```

`RawImageData` stores `U8`, `U16`, or `F32` pixel arrays. `ImageRef::get_size()` returns the logical dimensions; scale at layout time via CSS `width` and `height`.

`ImageRef::null_image` reserves layout space without uploading pixel bytes while async decoding completes.

`RawImage` provides encoders (`encode_png`, `encode_jpeg`, `encode_bmp`, `encode_gif`, `encode_pnm`, `encode_tga`, `encode_tiff`) and two decoders: `RawImage::decode_image_bytes_any` (synchronous cross-platform decode) and `RawImage::decode_image_bytes` (asynchronous decode invoking a `ResumeCallback` with `ImageDecodeResult`, using browser hardware decoding on web targets).

## SVG

Build vector contours in memory with `SvgPath::create` and `SvgMultiPolygon::create`, then call `tessellate_fill` or `tessellate_stroke` to generate a `TessellatedSvgNode`.

See [SVG](images/svg.md) for path construction, stroke options, and batching multiple polygons into one mesh.

## GPU textures and custom drawing

`ImageRef::callback` runs after layout computes box dimensions, passing a `RenderImageCallbackInfo` with `get_bounds()` and `get_gl_context()`:

```rust,no_run
use azul::prelude::*;

extern "C" 
fn render(_data: RefAny, mut info: RenderImageCallbackInfo) -> ImageRef {
    let size = info.get_bounds().get_physical_size();
    // allocate a texture, draw into it, return ImageRef::gl_texture(tex)
    ImageRef::null_image(size.width as usize, size.height as usize,
                        RawImageFormat::RGBA8, U8VecRef::from(&[][..]))
}

fn build_dom(state: RefAny) -> Dom {
    Dom::create_image(ImageRef::callback(
        RenderImageCallback::create(render).to_core(),
        state,
    ))
}
```

Render callbacks may return either a GPU `Texture` or a CPU `RawImage` (useful for custom canvases, charts, and video frames). See [Image Callbacks](images/image-callbacks.md) for `update_image_callback` and revision caching, and [Canvas and GL Textures](images/canvas-gl.md) for texture allocation and FXAA.

## Sizing and aspect ratio

An `ImageRef` fills its laid-out CSS box:

- `width: 100px; height: 100px`: stretches to exact dimensions.
- `width: 100px` (`height: auto`): scales proportionally from the source aspect ratio.
- `flex-grow: 1`: fills available flex space.

Match bitmap resolution to the target physical size for crisp icons.

## Updating an image

Passing the same `ImageRef` clone across rebuilds reuses the cached GPU upload; construct a new `ImageRef` to replace pixel contents.

Inside event callbacks, `change_node_image(dom_id, node_id, image, update_type)` replaces a node's `UpdateImageType::Content` or `UpdateImageType::Background` image in the display list without relayout. `add_image_to_cache(name, image)` stores a named image for subsequent layouts.

Drive frame-by-frame redraws using `ImageRef::callback` with a [timer](animations/timers.md); see [Image Callbacks](images/image-callbacks.md).

## Image masks

`ImageMask` clips a node using an `ImageRef` alpha channel within an element-local `rect: LogicalRect` (`repeat: bool` tiles the mask across the box). Attach with `Dom::with_clip_mask` and update in place with `change_node_image_mask`. Nodes carrying SVG path geometry clip to that path.

See [Clip Masks](images/clip-masks.md) for details on tiling, SVG clipping, and animated masks.
