---
slug: images/svg
title: SVG
language: en
canonical_slug: images/svg
audience: external
maturity: wip
guide_order: 91
topic_only: false
short_desc: Parsing and rendering SVG documents
prerequisites: [images]
tracked_files:
  - core/src/svg.rs
  - core/src/svg_path_parser.rs
last_generated_rev: 7ecd570e4c0c3584e5107e770058c16cb59fa6e7
generated_at: 2026-05-02T12:00:00Z
default-search-keys:
  - Svg
  - SvgPath
  - SvgRect
  - SvgMultiPolygon
  - SvgFillStyle
  - SvgStrokeStyle
  - SvgDashPattern
  - SvgFillRule
  - SvgLineJoin
  - TessellatedSvgNode
  - RawImage
  - Dom
---

# SVG

## Introduction

SVG rendering in Azul supports both low-level tessellated vector paths (`SvgPath`, `SvgMultiPolygon`, `TessellatedSvgNode`, `TessellatedGPUSvgNode`) and XML SVG document rendering (`Svg`, `RawImage::from_svg`, and inline `<svg>` in DOM parsing).

## Geometry types

```rust,ignore
pub enum SvgPathElement {
    Line(SvgLine),
    QuadraticCurve(SvgQuadraticCurve),
    CubicCurve(SvgCubicCurve),
}

pub struct SvgPath { pub items: SvgPathElementVec }
pub struct SvgMultiPolygon { pub rings: SvgPathVec }
```

An `SvgPath` holds line and Bézier segments; `SvgMultiPolygon` combines outer rings and reversed-winding holes. Switch between winding and even-odd fill rules via `SvgFillStyle.fill_rule`.

Construct geometry with `SvgPath::create(items)` and `SvgMultiPolygon::create(rings)`, and inspect or transform paths with `is_closed`, `get_start`, `get_end`, `get_bounds`, `close`, `reverse`, and `join_with`. `SvgRect` provides rounded-rectangle primitives with `expand` and `get_center`.

## Closed and open paths

`SvgPath::is_closed()` checks whether the final endpoint meets the initial point; `close()` appends a closing line segment (`Z`). Open paths tessellate as strokes only; `tessellate_fill` on an open path produces an empty mesh.

## Tessellation

`SvgMultiPolygon::tessellate_fill` and `tessellate_stroke` output a `TessellatedSvgNode`:

```rust,ignore
pub struct TessellatedSvgNode {
    pub vertices: SvgVertexVec,  // (x, y) pairs
    pub indices: U32Vec,          // triangle list
}
```

`SvgFillStyle` configures fills:

- `fill_rule: SvgFillRule` (`Winding` or `EvenOdd`)
- `tolerance: f32` (subdivision tolerance in CSS px)
- `anti_alias: bool`, `high_quality_aa: bool`
- `line_join: SvgLineJoin`, `miter_limit: f32`
- `transform` (optional pre-tessellation transform)

```rust,no_run
use azul::svg::{SvgFillStyle, SvgMultiPolygon};

fn polygon() -> SvgMultiPolygon { panic!() }

fn main() {
    let mut style = SvgFillStyle::default();
    style.tolerance = 0.5;
    let mesh = polygon().tessellate_fill(style);   
}
```

`SvgStrokeStyle` configures strokes:

- `line_width`: stroke width in user units.
- `start_cap` / `end_cap`: `SvgLineCap::Butt`, `Square`, or `Round`.
- `line_join`: `SvgLineJoin::Miter`, `MiterClip`, `Round`, or `Bevel`.
- `miter_limit`: miter-to-width ratio limit.
- `dash_pattern`: optional `SvgDashPattern`.

## Drawing on the GPU

Upload a `TessellatedSvgNode` to OpenGL buffers with `TessellatedGPUSvgNode::create`:

```rust,no_run
use azul::svg::*;
use azul::gl::GlContextPtr;

fn ctx() -> GlContextPtr { panic!() }
fn mesh() -> TessellatedSvgNode { panic!() }

let gpu_mesh = TessellatedGPUSvgNode::create(mesh(), ctx());
```

Render uploaded meshes inside an image callback (see [Canvas and GL Textures](canvas-gl.md)) via `Texture::draw_tesselated_svg_gpu_node`, passing target dimensions, color, and `StyleTransform` steps.

## XML-level SVG

Validate and parse full SVG XML documents with `Svg::from_string` / `Svg::from_bytes` and `SvgParseOptions`:

- `dpi` (default `96.0`)
- `default_font_family`, `font_size`
- `shape_rendering`, `text_rendering`, `image_rendering`
- `fontdb`, `keep_named_groups`, `languages`, `relative_image_path`

Render SVG bytes directly into a `RawImage` via `RawImage::from_svg(bytes, SvgRenderOptions)` using `SvgFitTo::Original`, `Width`, `Height`, or `Zoom`, plus `target_size`, `background_color`, and `transform`. Wrap the resulting `RawImage` in `ImageRef::create_rawimage`.

## Combining many polygons

`TessellatedSvgNode::from_nodes` merges multiple tessellated meshes into one vertex/index buffer so large multi-shape drawings (such as map layers in `examples/rust/src/opengl.rs`) upload and draw in a single call.

## Rendering SVG headlessly

**Inline SVG inside an XML DOM:** `Dom::create_from_parsed_xml` parses `<svg>` elements directly into DOM nodes. Running with `AZ_BACKEND=headless` and `AZ_DEBUG=<port>` allows capturing PNG output via `take_screenshot`:

```sh
AZ_BACKEND=headless AZ_DEBUG=8765 ./my_svg_renderer &
curl -s -X POST http://localhost:8765/ \
    -d '{"type":"take_screenshot"}' \
  | jq -r '.data.value' | base64 -d > out.png
```

See [Headless Rendering](../headless/rendering.md) and [Document Object Model](../dom.md#parsing).

**Standalone SVG file:** rasterize SVG bytes directly to a `RawImage` without building a `Dom`:

```rust,no_run
use azul::prelude::*;

let svg_bytes = std::fs::read("logo.svg").unwrap();
let raw = RawImage::from_svg(svg_bytes.as_slice().into(), SvgRenderOptions::default())
    .into_option()
    .unwrap();
let image = ImageRef::create_rawimage(raw).into_option().unwrap();
let _dom = Dom::create_image(image);
```

Choose inline `<svg>` DOM nodes when composing vector elements alongside HTML/CSS layout, and `RawImage::from_svg` when generating an isolated raster image.
