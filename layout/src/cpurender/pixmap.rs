use agg_rust::{
    basics::{FillingRule, VertexSource},
    color::Rgba8,
    conv_transform::ConvTransform,
    gradient_lut::GradientLut,
    path_storage::PathStorage,
    pixfmt_rgba::PixfmtRgba32,
    rasterizer_scanline_aa::RasterizerScanlineAa,
    renderer_base::RendererBase,
    renderer_scanline::{render_scanlines_aa_solid, SpanGenerator},
    rendering_buffer::RowAccessor,
    scanline_u::ScanlineU8,
    span_allocator::SpanAllocator,
    span_gradient::GradientFunction,
    trans_affine::TransAffine,
};
use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};

use super::clipped_spans::{render_scanlines_in_clip, GradientSpans, PixelFunctionSpans};
use crate::geometry_guard::{
    add_svg_rings, target_bounds, BoundedPath, ClampBox, ClampedVertexSource, RingEnd,
    COORD_LIMIT,
};

use super::*;

pub const IDENTITY_EPSILON_F64: f64 = 0.0001;

/// Compute the intersection of two logical rects.
#[must_use]
pub fn rect_intersection(a: &LogicalRect, b: &LogicalRect) -> Option<LogicalRect> {
    let x1 = a.origin.x.max(b.origin.x);
    let y1 = a.origin.y.max(b.origin.y);
    let x2 = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
    let y2 = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
    if x2 > x1 && y2 > y1 {
        Some(LogicalRect {
            origin: LogicalPosition { x: x1, y: y1 },
            size: LogicalSize {
                width: x2 - x1,
                height: y2 - y1,
            },
        })
    } else {
        None
    }
}

/// Blit `src` onto `dst` at pixel position (`px_x`, `px_y`) with opacity.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)] // bounded pixel/coord/colour/glyph cast
pub fn blit_pixmap(src: &AzulPixmap, dst: &mut AzulPixmap, px_x: i32, px_y: i32, opacity: f32) {
    blit_pixmap_clipped(src, dst, px_x, px_y, opacity, None);
}

/// [`blit_pixmap`] with an optional DEST-space clip rect `(x0, y0, x1, y1)`
/// in device pixels (half-open). What keeps a layer nested inside a scroll
/// frame from painting outside that frame once the frame has scrolled it
/// past an edge.
pub fn blit_pixmap_clipped(
    src: &AzulPixmap,
    dst: &mut AzulPixmap,
    px_x: i32,
    px_y: i32,
    opacity: f32,
    clip: Option<(i32, i32, i32, i32)>,
) {
    let op = (opacity * 255.0).clamp(0.0, 255.0) as u32;
    for_each_clipped_pixel(src, dst, px_x, px_y, clip, |below, layer| {
        blend_over(below, layer, op);
    });
}

/// [`blit_pixmap_clipped`] for a layer that already holds its backdrop - a
/// plain layer seeded with its parent's pixels: its window replaces the
/// pixels under it. Blended over them, a translucent backdrop (a translucent
/// box inside an opacity group) would count twice.
pub fn copy_pixmap_clipped(
    src: &AzulPixmap,
    dst: &mut AzulPixmap,
    px_x: i32,
    px_y: i32,
    clip: Option<(i32, i32, i32, i32)>,
) {
    for_each_clipped_pixel(src, dst, px_x, px_y, clip, |below, layer| {
        below.copy_from_slice(&layer);
    });
}

/// Hands every pixel of `src` placed at (`px_x`, `px_y`) in `dst` that lands
/// inside `dst` and the optional DEST-space clip `(x0, y0, x1, y1)` to
/// `apply`, with the destination pixel to write.
pub(crate) fn for_each_clipped_pixel(
    src: &AzulPixmap,
    dst: &mut AzulPixmap,
    px_x: i32,
    px_y: i32,
    clip: Option<(i32, i32, i32, i32)>,
    mut apply: impl FnMut(&mut [u8], [u8; 4]),
) {
    // The rows and columns of `src` that land inside `dst` and the clip, found once; a row is
    // then one slice of each buffer. The loops used to visit every pixel of `src` and test it
    // against the target, the clip and both buffers' lengths: a layer of the window's size
    // composited under a small clip walked the whole layer (A1-55).
    let (dw, dh) = (dst.width as i32, dst.height as i32);
    let (x0, y0, x1, y1) = clip.map_or((0, 0, dw, dh), |(cx0, cy0, cx1, cy1)| {
        (cx0.max(0), cy0.max(0), cx1.min(dw), cy1.min(dh))
    });
    // The `i` in `0..len` with `lo <= at + i < hi`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // both are in 0..=len
    let landing_between = |len: u32, at: i32, lo: i32, hi: i32| {
        let first = (i64::from(lo) - i64::from(at)).max(0);
        let end = i64::from(len).min(i64::from(hi) - i64::from(at));
        (end > first).then_some((first as usize, end as usize))
    };
    let Some((cols, rows)) =
        landing_between(src.width, px_x, x0, x1).zip(landing_between(src.height, px_y, y0, y1))
    else {
        return;
    };
    let (sw, dw) = (src.width as usize, dst.width as usize);
    let from: &[u8] = &src.data;
    let to: &mut [u8] = &mut dst.data;
    for sy in rows.0..rows.1 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // inside `dst`
        let (dy, dx) = (
            (i64::from(px_y) + sy as i64) as usize,
            (i64::from(px_x) + cols.0 as i64) as usize,
        );
        let si = (sy * sw + cols.0) * 4;
        let di = (dy * dw + dx) * 4;
        let n = (cols.1 - cols.0).min(whole_pixels(from.len(), si)).min(whole_pixels(to.len(), di));
        if n == 0 {
            continue;
        }
        for (below, layer) in to[di..di + n * 4].as_chunks_mut::<4>().0.iter_mut().zip(from[si..si + n * 4].as_chunks::<4>().0.iter()) {
            apply(below, [layer[0], layer[1], layer[2], layer[3]]);
        }
    }
}

/// Blends the layer pixel `src` over the pixel `dst` at the layer's opacity
/// `op` (0-255): what a composited layer does to each pixel, and what an
/// opacity group blended in place does with the pixels it painted, so both
/// paint the same levels.
///
/// Layer pixels are premultiplied. AGG blends a colour at coverage `a` into a
/// pixel as `colour * a + pixel * (1 - a)` in every channel, alpha included,
/// which is source-over of premultiplied pixels: a layer cleared to
/// transparent black holds each colour already multiplied by its alpha.
/// Reading it as straight alpha multiplied the colour by its alpha a second
/// time, and darkened everything translucent inside a group or a layer.
#[inline]
pub(crate) fn blend_over(dst: &mut [u8], src: [u8; 4], op: u32) {
    let [red, green, blue, alpha] = src.map(u32::from);
    // Rounded, not truncated: a faint pixel of the layer (a shadow's tail)
    // under a group opacity keeps the level it paints.
    let covered = (alpha * op + 127) / 255;
    if covered == 0 {
        return;
    }
    let kept = 255 - covered;
    let over = |layer: u32, below: u8| {
        ((layer * op + u32::from(below) * kept + 127) / 255).min(255) as u8
    };
    dst[0] = over(red, dst[0]);
    dst[1] = over(green, dst[1]);
    dst[2] = over(blue, dst[2]);
    dst[3] = ((covered * 255 + u32::from(dst[3]) * kept + 127) / 255).min(255) as u8;
}

/// Blit `src` into `dst` through an affine map from SRC DEVICE-PIXEL
/// coordinates to DST DEVICE-PIXEL coordinates.
///
/// This is how a composited layer with a live transform (drag, CSS
/// `transform`, diff-driven animation) reaches the screen on the CPU path:
/// the layer's pixbuf holds its content at LAYOUT position in layer-local
/// space, and this maps every pixel through the layer's matrix at composite
/// time. `blit_pixmap` above is the identity fast path — for years it was the
/// ONLY path, which is why a transformed layer rendered at its layout
/// position no matter what its matrix said.
///
/// Inverse mapping with bilinear sampling: iterate the dest-space bounding box
/// of the transformed src rect, map each dest pixel back through the inverted
/// matrix, sample src bilinearly (edge-clamped), blend with `opacity`. A
/// non-invertible matrix (degenerate scale) draws nothing — a collapsed layer
/// has no area.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// bounded pixel/coord/colour casts
pub fn blit_pixmap_affine(src: &AzulPixmap, dst: &mut AzulPixmap, m: &TransAffine, opacity: f32) {
    blit_pixmap_affine_clipped(src, dst, m, opacity, None);
}

/// [`blit_pixmap_affine`] with an optional DEST-space clip rect
/// `(x0, y0, x1, y1)` in device pixels. The clip is what keeps a keyframed
/// exit inside its own box: `-azul-animation-out` may translate the retained
/// content, and without a clip the slide paints over neighbouring components
/// (the sliding-out scrollbar over the body margin was the reported case).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// bounded pixel/coord/colour casts
/// Returns how many pixels of `dst` the composite wrote (the box it covers, after the clips; 0
/// when nothing is drawn): what a frame counts as `Counter::PxBlitted`.
pub fn blit_pixmap_affine_clipped(
    src: &AzulPixmap,
    dst: &mut AzulPixmap,
    m: &TransAffine,
    opacity: f32,
    clip: Option<(i32, i32, i32, i32)>,
) -> u64 {
    blit_pixmap_affine_clipped_with_threads(src, dst, m, opacity, clip, super::bands::max_threads())
}

/// [`blit_pixmap_affine_clipped`] on at most `max_threads` threads: a large composite is cut
/// into rows that run side by side (`blit_scale`). A pass that already runs on a band's thread
/// of a repaint asks for 1 (`GlyphCache`'s scratch knows whether it is one): the band's thread
/// is the composite's.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// bounded pixel/coord/colour casts
pub fn blit_pixmap_affine_clipped_with_threads(
    src: &AzulPixmap,
    dst: &mut AzulPixmap,
    m: &TransAffine,
    opacity: f32,
    clip: Option<(i32, i32, i32, i32)>,
    max_threads: usize,
) -> u64 {
    let sw = src.width as i32;
    let sh = src.height as i32;
    let dw = dst.width as i32;
    let dh = dst.height as i32;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return 0;
    }
    let op = (opacity * 255.0).clamp(0.0, 255.0) as u32;
    if op == 0 {
        return 0;
    }

    // Dest-space bounding box of the four transformed src corners.
    let corners = [
        (0.0, 0.0),
        (f64::from(sw), 0.0),
        (0.0, f64::from(sh)),
        (f64::from(sw), f64::from(sh)),
    ];
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (cx, cy) in corners {
        let (mut x, mut y) = (cx, cy);
        m.transform(&mut x, &mut y);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
        return 0;
    }
    let mut x0 = (min_x.floor() as i32).max(0);
    let mut y0 = (min_y.floor() as i32).max(0);
    let mut x1 = (max_x.ceil() as i32).min(dw);
    let mut y1 = (max_y.ceil() as i32).min(dh);
    if let Some((cx0, cy0, cx1, cy1)) = clip {
        x0 = x0.max(cx0);
        y0 = y0.max(cy0);
        x1 = x1.min(cx1);
        y1 = y1.min(cy1);
    }

    if x1 <= x0 || y1 <= y0 {
        return 0;
    }
    let written = (x1 - x0) as u64 * (y1 - y0) as u64;
    // A matrix with no shear - the zoom of a map, a group scaled and moved - is separable.
    if let Some(scale_translate) = super::blit_scale::scale_translate_of(m) {
        super::blit_scale::blit_scale_translate(
            src,
            dst,
            scale_translate,
            op,
            (x0, y0, x1, y1),
            max_threads,
        );
        return written;
    }
    blit_pixmap_affine_general(src, dst, m, op, (x0, y0, x1, y1));
    written
}

/// The general composite of [`blit_pixmap_affine_clipped`]: every pixel of the destination box
/// `(x0, y0, x1, y1)` mapped back through the inverse of `m`, four texels fetched with clamping,
/// blended in f32. Any affine matrix; the separable path of a scale and a move
/// (`blit_scale`) agrees with it to 3/255 and is what the tests compare against.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// bounded pixel/coord/colour casts
pub(crate) fn blit_pixmap_affine_general(
    src: &AzulPixmap,
    dst: &mut AzulPixmap,
    m: &TransAffine,
    op: u32,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
) {
    let sw = src.width as i32;
    let sh = src.height as i32;
    let dw = dst.width as i32;
    // The inverse map, with the matrix's translation split into its whole pixels and the
    // rest: a destination pixel `d` is the source point `L^-1 ((d - whole) + (0.5 - rest))`.
    // `d - whole` is an exact integer, so a composite whose translation differs by whole
    // pixels (a pan of a view, the pixels of the frame before moved next to a strip painted
    // now) computes, for the same pixel of the picture, the same numbers and so the same
    // weights. Mapped through an inverse matrix that carries the translation
    // (`d inv + inv_t`), the two sums rounded apart in their last bits, and a weight that
    // sat on a rounding boundary came out a level apart: moved pixels next to painted ones.
    let det = m.sx * m.sy - m.shx * m.shy;
    // A degenerate matrix has no area: the collapsed-layer case draws nothing.
    if !(det.is_finite() && det != 0.0 && m.tx.is_finite() && m.ty.is_finite()) {
        return;
    }
    let (whole_x, whole_y) = (m.tx.floor(), m.ty.floor());
    let (rest_x, rest_y) = (0.5 - (m.tx - whole_x), 0.5 - (m.ty - whole_y));

    for dy in y0..y1 {
        for dx in x0..x1 {
            // Sample at the dest pixel CENTER, mapped back to src space.
            let (u, v) = ((f64::from(dx) - whole_x) + rest_x, (f64::from(dy) - whole_y) + rest_y);
            let (fx, fy) = ((m.sy * u - m.shx * v) / det, (m.sx * v - m.shy * u) / det);
            if !(fx.is_finite() && fy.is_finite()) {
                return;
            }
            // Back to texel space (pixel centers at n + 0.5).
            let sx_f = fx - 0.5;
            let sy_f = fy - 0.5;
            // Outside the src rect entirely (with the half-texel skirt the
            // bilinear kernel needs) → transparent, nothing to blend.
            if sx_f <= -1.0 || sy_f <= -1.0 || sx_f >= f64::from(sw) || sy_f >= f64::from(sh) {
                continue;
            }
            let x_lo = sx_f.floor() as i32;
            let y_lo = sy_f.floor() as i32;
            let wx = (sx_f - f64::from(x_lo)) as f32;
            let wy = (sy_f - f64::from(y_lo)) as f32;

            // Edge-clamped 2x2 fetch. Weights of taps that clamp collapse
            // onto the edge texel, which is the standard clamp-to-edge rule.
            let fetch = |x: i32, y: i32| -> [f32; 4] {
                let cx = x.clamp(0, sw - 1);
                let cy = y.clamp(0, sh - 1);
                let i = ((cy * sw + cx) * 4) as usize;
                [
                    f32::from(src.data[i]),
                    f32::from(src.data[i + 1]),
                    f32::from(src.data[i + 2]),
                    f32::from(src.data[i + 3]),
                ]
            };
            let p00 = fetch(x_lo, y_lo);
            let p10 = fetch(x_lo + 1, y_lo);
            let p01 = fetch(x_lo, y_lo + 1);
            let p11 = fetch(x_lo + 1, y_lo + 1);
            // Outside-the-rect taps are transparent, not clamped: without
            // this the border row of an opaque layer smears outward to the
            // whole bbox edge instead of fading over one pixel.
            let zero_if_out = |x: i32, y: i32, p: [f32; 4]| -> [f32; 4] {
                if x < 0 || y < 0 || x >= sw || y >= sh {
                    [0.0, 0.0, 0.0, 0.0]
                } else {
                    p
                }
            };
            let p00 = zero_if_out(x_lo, y_lo, p00);
            let p10 = zero_if_out(x_lo + 1, y_lo, p10);
            let p01 = zero_if_out(x_lo, y_lo + 1, p01);
            let p11 = zero_if_out(x_lo + 1, y_lo + 1, p11);

            let lerp2 = |a: [f32; 4], b: [f32; 4], t: f32| -> [f32; 4] {
                [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * t,
                    a[3] + (b[3] - a[3]) * t,
                ]
            };
            let top = lerp2(p00, p10, wx);
            let bot = lerp2(p01, p11, wx);
            let px = lerp2(top, bot, wy);

            let di = ((dy * dw + dx) * 4) as usize;
            if di + 3 >= dst.data.len() {
                continue;
            }
            blend_over(&mut dst.data[di..di + 4], px.map(|v| v.round() as u8), op);
        }
    }
}

/// Projective twin of [`blit_pixmap_affine`]: `h` is a row-major 3x3
/// homography over column vectors (`compositor::Mat3`) mapping SRC pixels to
/// DEST pixels with a perspective divide. This is how a `perspective()
/// rotateX()` tilt reaches the screen on the CPU path — the affine blit
/// cannot foreshorten. Inverse mapping per dest pixel (the homography's
/// adjugate), bilinear sampling, the same blend as the affine blit. Dest
/// pixels that map behind the eye (`w <= 0`) or outside the source draw
/// nothing; a singular matrix draws nothing.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
#[allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]
pub fn blit_pixmap_projective(src: &AzulPixmap, dst: &mut AzulPixmap, h: &[f64; 9], opacity: f32) {
    blit_pixmap_projective_clipped(src, dst, h, opacity, None);
}

/// [`blit_pixmap_projective`] with an optional DEST-space clip rect
/// `(x0, y0, x1, y1)` in device pixels (half-open), intersected with the
/// projected bounding box.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// bounded pixel/coord/colour casts
#[allow(clippy::many_single_char_names)] // homography coefficients: a..i is THE notation
pub fn blit_pixmap_projective_clipped(
    src: &AzulPixmap,
    dst: &mut AzulPixmap,
    h: &[f64; 9],
    opacity: f32,
    clip: Option<(i32, i32, i32, i32)>,
) {
    let sw = src.width as i32;
    let sh = src.height as i32;
    let dw = dst.width as i32;
    let dh = dst.height as i32;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return;
    }
    let op = (opacity * 255.0).clamp(0.0, 255.0) as u32;
    if op == 0 {
        return;
    }

    // Inverse via the adjugate; a singular matrix has no area.
    let [a, b, c, d, e, f, g, hh, i] = *h;
    let det = a * (e * i - f * hh) - b * (d * i - f * g) + c * (d * hh - e * g);
    if !det.is_finite() || det.abs() < 1e-12 {
        return;
    }
    let inv = [
        (e * i - f * hh) / det,
        (c * hh - b * i) / det,
        (b * f - c * e) / det,
        (f * g - d * i) / det,
        (a * i - c * g) / det,
        (c * d - a * f) / det,
        (d * hh - e * g) / det,
        (b * g - a * hh) / det,
        (a * e - b * d) / det,
    ];

    // Dest-space bounding box of the four projected src corners. A corner
    // behind the eye has no finite image: fall back to the whole dest.
    let corners = [
        (0.0, 0.0),
        (f64::from(sw), 0.0),
        (0.0, f64::from(sh)),
        (f64::from(sw), f64::from(sh)),
    ];
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut behind = false;
    for (cx, cy) in corners {
        let w = g * cx + hh * cy + i;
        if w <= 1e-9 {
            behind = true;
            break;
        }
        let x = (a * cx + b * cy + c) / w;
        let y = (d * cx + e * cy + f) / w;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let (x0, y0, x1, y1) = if behind
        || !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite())
    {
        (0, 0, dw, dh)
    } else {
        (
            (min_x.floor() as i32).max(0),
            (min_y.floor() as i32).max(0),
            (max_x.ceil() as i32).min(dw),
            (max_y.ceil() as i32).min(dh),
        )
    };
    let (x0, y0, x1, y1) = match clip {
        Some((cx0, cy0, cx1, cy1)) => (x0.max(cx0), y0.max(cy0), x1.min(cx1), y1.min(cy1)),
        None => (x0, y0, x1, y1),
    };

    for dy in y0..y1 {
        for dx in x0..x1 {
            let (px_c, py_c) = (f64::from(dx) + 0.5, f64::from(dy) + 0.5);
            let s = inv[6] * px_c + inv[7] * py_c + inv[8];
            if !(s.is_finite()) || s <= 1e-9 {
                continue;
            }
            let fx = (inv[0] * px_c + inv[1] * py_c + inv[2]) / s;
            let fy = (inv[3] * px_c + inv[4] * py_c + inv[5]) / s;
            if !(fx.is_finite() && fy.is_finite()) {
                continue;
            }
            let sx_f = fx - 0.5;
            let sy_f = fy - 0.5;
            if sx_f <= -1.0 || sy_f <= -1.0 || sx_f >= f64::from(sw) || sy_f >= f64::from(sh) {
                continue;
            }
            let x_lo = sx_f.floor() as i32;
            let y_lo = sy_f.floor() as i32;
            let wx = (sx_f - f64::from(x_lo)) as f32;
            let wy = (sy_f - f64::from(y_lo)) as f32;
            let fetch = |x: i32, y: i32| -> [f32; 4] {
                if x < 0 || y < 0 || x >= sw || y >= sh {
                    return [0.0, 0.0, 0.0, 0.0];
                }
                let idx = ((y * sw + x) * 4) as usize;
                [
                    f32::from(src.data[idx]),
                    f32::from(src.data[idx + 1]),
                    f32::from(src.data[idx + 2]),
                    f32::from(src.data[idx + 3]),
                ]
            };
            let lerp2 = |p: [f32; 4], q: [f32; 4], t: f32| -> [f32; 4] {
                [
                    p[0] + (q[0] - p[0]) * t,
                    p[1] + (q[1] - p[1]) * t,
                    p[2] + (q[2] - p[2]) * t,
                    p[3] + (q[3] - p[3]) * t,
                ]
            };
            let top = lerp2(fetch(x_lo, y_lo), fetch(x_lo + 1, y_lo), wx);
            let bot = lerp2(fetch(x_lo, y_lo + 1), fetch(x_lo + 1, y_lo + 1), wx);
            let px = lerp2(top, bot, wy);

            let di = ((dy * dw + dx) * 4) as usize;
            if di + 3 >= dst.data.len() {
                continue;
            }
            blend_over(&mut dst.data[di..di + 4], px.map(|v| v.round() as u8), op);
        }
    }
}

/// Shift pixel data in a pixmap by (dx, dy) pixels, clearing exposed regions.
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph
                                                             // cast
pub fn shift_pixbuf(pixmap: &mut AzulPixmap, dx: i32, dy: i32) {
    use core::cmp::Ordering;
    let w = pixmap.width as i32;
    let h = pixmap.height as i32;
    // `i32::MIN.abs()` panics — MIN has no positive i32 counterpart. `unsigned_abs`
    // is total. `w`/`h` come from unsigned dimensions, so they are never negative.
    if dx.unsigned_abs() >= w.unsigned_abs() || dy.unsigned_abs() >= h.unsigned_abs() {
        // Entire buffer is exposed — just clear it
        pixmap.fill(0, 0, 0, 0);
        return;
    }

    let stride = (w * 4) as usize;
    let data = &mut pixmap.data;

    // Shift rows vertically
    match dy.cmp(&0) {
        Ordering::Greater => {
            // Shift down: copy from top to bottom
            for row in (0..h - dy).rev() {
                let src_start = (row * w * 4) as usize;
                let dst_start = ((row + dy) * w * 4) as usize;
                data.copy_within(src_start..src_start + stride, dst_start);
            }
            // Clear top rows
            for row in 0..dy {
                let start = (row * w * 4) as usize;
                data[start..start + stride].fill(0);
            }
        }
        Ordering::Less => {
            let ady = -dy;
            // Shift up: copy from bottom to top
            for row in ady..h {
                let src_start = (row * w * 4) as usize;
                let dst_start = ((row - ady) * w * 4) as usize;
                data.copy_within(src_start..src_start + stride, dst_start);
            }
            // Clear bottom rows
            for row in (h - ady)..h {
                let start = (row * w * 4) as usize;
                data[start..start + stride].fill(0);
            }
        }
        Ordering::Equal => {}
    }

    // Shift columns horizontally
    match dx.cmp(&0) {
        Ordering::Greater => {
            for row in 0..h {
                let row_start = (row * w * 4) as usize;
                let shift = (dx * 4) as usize;
                // Shift right within the row
                data.copy_within(row_start..row_start + stride - shift, row_start + shift);
                // Clear left columns
                data[row_start..row_start + shift].fill(0);
            }
        }
        Ordering::Less => {
            let adx = (-dx * 4) as usize;
            for row in 0..h {
                let row_start = (row * w * 4) as usize;
                data.copy_within(row_start + adx..row_start + stride, row_start);
                // Clear right columns
                data[row_start + stride - adx..row_start + stride].fill(0);
            }
        }
        Ordering::Equal => {}
    }
}

/// (#27) Pixmap storage: owned heap, or BORROWED external memory — a
/// platform backbuffer such as a mapped Wayland shm slot. All slice
/// access goes through `Deref`, so the raster/compositor sites are
/// storage-blind; only construction and resize know the difference
/// (resize always converts to owned — a borrowed target's size is the
/// creator's contract). Borrowed storage is NEVER freed here.
pub enum PixBuf {
    Owned(Vec<u8>),
    /// SAFETY (creator's obligations, see [`AzulPixmap::from_external`]):
    /// `ptr` stays valid and EXCLUSIVELY ours for the pixmap's lifetime.
    Borrowed {
        ptr: *mut u8,
        len: usize,
    },
}

impl core::ops::Deref for PixBuf {
    type Target = [u8];
    #[inline]
    fn deref(&self) -> &[u8] {
        match self {
            Self::Owned(v) => v,
            Self::Borrowed { ptr, len } => unsafe { core::slice::from_raw_parts(*ptr, *len) },
        }
    }
}

impl core::ops::DerefMut for PixBuf {
    #[inline]
    fn deref_mut(&mut self) -> &mut [u8] {
        match self {
            Self::Owned(v) => v,
            Self::Borrowed { ptr, len } => unsafe { core::slice::from_raw_parts_mut(*ptr, *len) },
        }
    }
}

/// Byte-content equality, storage-blind (tests compare rendered frames).
impl PartialEq for PixBuf {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Clone for PixBuf {
    /// Cloning SNAPSHOTS: a borrowed frame clones to an owned copy (the
    /// clone must not alias the platform buffer).
    fn clone(&self) -> Self {
        Self::Owned(self.to_vec())
    }
}

impl PixBuf {
    /// Take the bytes as an owned Vec (borrowed storage copies out).
    pub(crate) fn into_vec(self) -> Vec<u8> {
        match self {
            Self::Owned(v) => v,
            Self::Borrowed { .. } => self.to_vec(),
        }
    }
}

impl From<Vec<u8>> for PixBuf {
    fn from(v: Vec<u8>) -> Self {
        Self::Owned(v)
    }
}

impl core::fmt::Debug for PixBuf {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Owned(v) => write!(f, "PixBuf::Owned({} B)", v.len()),
            Self::Borrowed { len, .. } => write!(f, "PixBuf::Borrowed({len} B)"),
        }
    }
}

// SAFETY: the raw pointer is only reachable while the creator's
// validity+exclusivity contract holds (from_external is unsafe); under
// that contract the buffer is an ordinary exclusive byte region and may
// move across threads with its pixmap.
unsafe impl Send for PixBuf {}

// SAFETY: a `&PixBuf` gives out `&[u8]` only (`Deref`); every write goes through `&mut PixBuf`.
// Under the creator's contract of the borrowed variant (the region is reached through this
// pixmap alone) shared reads from several threads are reads of an ordinary byte slice: the
// bands of a repaint composite from one kept group surface this way (`retained`).
unsafe impl Sync for PixBuf {}

/// A simple RGBA pixel buffer. Replaces `tiny_skia::Pixmap`.
#[derive(Debug)]
pub struct AzulPixmap {
    pub(crate) data: PixBuf,
    /// Width in DEVICE pixels — for a render at `dpi_factor` N this is the
    /// logical width times N, not the logical width.
    pub width: u32,
    /// Height in DEVICE pixels. See [`AzulPixmap::width`].
    pub height: u32,
}

impl AzulPixmap {
    /// (#27) Wrap EXTERNAL storage — a platform backbuffer such as a
    /// mapped Wayland shm slot — as a render target, no copy, no
    /// ownership. Returns `None` on zero dimensions.
    ///
    /// # Safety
    /// The caller guarantees, for the ENTIRE lifetime of the returned
    /// pixmap (and anything it moves into): `ptr..ptr+width*height*4`
    /// is valid, writable, and accessed EXCLUSIVELY through this pixmap
    /// (for shm: the compositor has released the buffer and it will not
    /// be re-attached while this pixmap lives).
    pub unsafe fn from_external(ptr: *mut u8, width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 || ptr.is_null() {
            return None;
        }
        let len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        Some(Self {
            data: PixBuf::Borrowed { ptr, len },
            width,
            height,
        })
    }

    /// (#27) Whether this pixmap renders into borrowed platform memory.
    #[must_use]
    pub const fn is_external(&self) -> bool {
        matches!(self.data, PixBuf::Borrowed { .. })
    }

    /// Create a new pixmap filled with opaque white.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        // checked: author-controllable dimensions (e.g. an SVG intrinsic size) can make
        // width*height*4 overflow usize — a debug panic, and a silently-undersized
        // buffer in release. Refuse absurd sizes instead.
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))?;
        let data = PixBuf::from(vec![255u8; len]); // opaque white
        Some(Self {
            data,
            width,
            height,
        })
    }

    /// Create a new pixmap of transparent black.
    ///
    /// The bytes come zeroed from the allocator (`alloc_zeroed`), which for a buffer of this
    /// size hands out pages the system has not touched yet: nothing is written here, and a page
    /// costs memory only once something is painted on it. [`Self::new`] followed by
    /// `fill(0, 0, 0, 0)` wrote every byte twice - 46 MB of writes for the 23 MB surface of a
    /// zoomed map, of which a walk then paints a part.
    #[must_use]
    pub fn new_transparent(width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))?;
        Some(Self {
            data: PixBuf::from(vec![0u8; len]),
            width,
            height,
        })
    }

    /// Fill the entire pixmap with a single color.
    pub fn fill(&mut self, r: u8, g: u8, b: u8, a: u8) {
        for chunk in self.data.as_chunks_mut::<4>().0 {
            chunk[0] = r;
            chunk[1] = g;
            chunk[2] = b;
            chunk[3] = a;
        }
    }

    /// Fill a rectangular region with a single color (pixel coordinates).
    #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
    #[allow(clippy::many_single_char_names)] // domain-standard coordinate/geometry/short-lived
                                             // names
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: u8, g: u8, b: u8, a: u8) {
        let pw = self.width as i32;
        let ph = self.height as i32;
        let x0 = x.max(0).min(pw);
        let y0 = y.max(0).min(ph);
        // saturating: a non-finite/huge layout size casts to i32::MAX, and `x + w`
        // would then overflow (debug panic). Clamp instead.
        // `.clamp(x0, ..)` (not just `.max(0)`): a NEGATIVE w gives x1 < x0, and the
        // `data[start..end]` slice below panics on a reversed range. Force x1 >= x0.
        let x1 = x.saturating_add(w).clamp(x0, pw);
        let y1 = y.saturating_add(h).clamp(y0, ph);
        for row in y0..y1 {
            let start = (row * pw + x0) as usize * 4;
            let end = (row * pw + x1) as usize * 4;
            if end <= self.data.len() {
                for chunk in self.data[start..end].as_chunks_mut::<4>().0 {
                    chunk[0] = r;
                    chunk[1] = g;
                    chunk[2] = b;
                    chunk[3] = a;
                }
            }
        }
    }

    /// Raw RGBA pixel data.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Mutable raw RGBA pixel data.
    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Create a clone of this pixmap (for filter application).
    #[must_use]
    pub fn clone_pixmap(&self) -> Self {
        Self {
            data: self.data.clone(),
            width: self.width,
            height: self.height,
        }
    }

    /// Resize the pixmap preserving existing content in the top-left corner.
    /// New right/bottom strips are filled with the specified color.
    /// Only grows — returns None if new dimensions are smaller (caller should realloc).
    pub fn resize_grow_only(
        &mut self,
        new_width: u32,
        new_height: u32,
        fill_r: u8,
        fill_g: u8,
        fill_b: u8,
        fill_a: u8,
    ) -> Option<()> {
        if new_width < self.width || new_height < self.height {
            return None;
        }
        if new_width == self.width && new_height == self.height {
            return Some(());
        }

        let old_w = self.width as usize;
        let old_h = self.height as usize;
        let new_w = new_width as usize;
        let new_h = new_height as usize;
        // The old rows in the top-left corner, the right and bottom strips in the fill colour.
        let old_stride = old_w * 4;
        let new_stride = new_w * 4;
        let new_data = resized_buffer(
            &self.data,
            old_stride,
            (old_h, old_stride),
            (new_h, new_stride),
            [fill_r, fill_g, fill_b, fill_a],
        );

        self.data = new_data.into();
        self.width = new_width;
        self.height = new_height;
        Some(())
    }

    /// Resize the pixmap, reusing existing content for the overlapping region.
    /// Works for both growing and shrinking. New areas are filled with the given color.
    pub fn resize_reuse(
        &mut self,
        new_width: u32,
        new_height: u32,
        fill_r: u8,
        fill_g: u8,
        fill_b: u8,
        fill_a: u8,
    ) {
        if new_width == self.width && new_height == self.height {
            return;
        }

        let old_w = self.width as usize;
        let old_h = self.height as usize;
        let new_w = new_width as usize;
        let new_h = new_height as usize;
        let new_stride = new_w * 4;
        let old_stride = old_w * 4;

        // The overlapping region from the old buffer, the rest in the fill colour.
        let new_data = resized_buffer(
            &self.data,
            old_stride,
            (old_h.min(new_h), old_stride.min(new_stride)),
            (new_h, new_stride),
            [fill_r, fill_g, fill_b, fill_a],
        );

        self.data = new_data.into();
        self.width = new_width;
        self.height = new_height;
    }

    /// Encode to PNG using the `png` crate.
    /// # Errors
    ///
    /// Returns an error string if PNG encoding fails.
    pub fn encode_png(&self) -> Result<Vec<u8>, String> {
        let mut buf = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut buf, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| format!("PNG header error: {e}"))?;
            writer
                .write_image_data(&self.data)
                .map_err(|e| format!("PNG write error: {e}"))?;
        }
        Ok(buf)
    }

    /// Decode a PNG byte slice into an `AzulPixmap`.
    /// # Errors
    ///
    /// Returns an error string if `png_bytes` is not a valid PNG, or says that it is larger than
    /// [`ContentLimits::picture_bytes`](azul_css::limits::ContentLimits::picture_bytes).
    pub fn decode_png(png_bytes: &[u8]) -> Result<Self, String> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        // One byte for each colour of a pixel, whatever the file holds: the rows below are read
        // that way. A file with 1 bit for a pixel gave a buffer an eighth of the size its width
        // and height say.
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("PNG decode error: {e}"))?;
        // The size is a claim of the file: asked before anything is allocated for it.
        let (width, height) = reader.info().size();
        let most = azul_css::limits::ContentLimits::standard().picture_bytes as u64;
        if u64::from(width) * u64::from(height) > most / 4 {
            return Err(format!("PNG too large: {width} x {height}"));
        }
        let rgba_bytes = width as usize * height as usize * 4;
        let buf_size = reader
            .output_buffer_size()
            .ok_or_else(|| "PNG: unknown output buffer size".to_string())?;
        let mut buf = vec![0u8; buf_size];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("PNG frame error: {e}"))?;
        // Require the stream to reach IEND. next_frame() returns Ok as soon as the
        // deflate stream has yielded enough bytes for the declared image, so a TRUNCATED
        // PNG still "decodes"; finish() enforces a proper end and rejects the truncation.
        reader
            .finish()
            .map_err(|e| format!("PNG truncated or corrupt: {e}"))?;
        let (width, height) = (info.width, info.height);

        // Convert to RGBA if needed
        let data = match info.color_type {
            png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
            png::ColorType::Rgb => {
                let mut rgba = Vec::with_capacity(rgba_bytes);
                for chunk in buf[..info.buffer_size()].as_chunks::<3>().0 {
                    rgba.push(chunk[0]);
                    rgba.push(chunk[1]);
                    rgba.push(chunk[2]);
                    rgba.push(255);
                }
                rgba
            }
            png::ColorType::Grayscale => {
                let mut rgba = Vec::with_capacity(rgba_bytes);
                for &v in &buf[..info.buffer_size()] {
                    rgba.push(v);
                    rgba.push(v);
                    rgba.push(v);
                    rgba.push(255);
                }
                rgba
            }
            other => return Err(format!("Unsupported PNG color type: {other:?}")),
        };

        Ok(Self {
            data: data.into(),
            width,
            height,
        })
    }
}

/// A buffer of `new.0` rows of `new.1` bytes: its first `kept.0` rows start with the first
/// `kept.1` bytes of the same row of `old` (rows of `old_stride` bytes), and every other pixel
/// is `fill`. Each byte is written once: the resizes filled the whole new buffer with the
/// colour (after `vec![..]` had written it, too) and then copied the old pixels over that -
/// two to three passes over a frame of 22 MB on every step of a live resize (A1-56).
fn resized_buffer(
    old: &[u8],
    old_stride: usize,
    kept: (usize, usize),
    new: (usize, usize),
    fill: [u8; 4],
) -> Vec<u8> {
    let (rows, stride) = new;
    // Zeroed by the allocator: nothing more is written for a transparent fill.
    let mut data = vec![0u8; rows * stride];
    if stride == 0 {
        return data;
    }
    for (row, line) in data.chunks_exact_mut(stride).enumerate() {
        let from_old = if row < kept.0 { kept.1.min(stride) } else { 0 };
        if from_old > 0 {
            line[..from_old].copy_from_slice(&old[row * old_stride..row * old_stride + from_old]);
        }
        if fill != [0; 4] {
            for px in line[from_old..].as_chunks_mut::<4>().0 {
                px.copy_from_slice(&fill);
            }
        }
    }
    data
}

// ============================================================================
// Pixel-diff comparison for regression testing
// ============================================================================

/// Result of comparing two pixmaps pixel-by-pixel.
#[derive(Copy, Debug, Clone)]
pub struct PixelDiffResult {
    /// Number of pixels that differ beyond the threshold.
    pub diff_count: u64,
    /// Total number of pixels compared.
    pub total_pixels: u64,
    /// Maximum per-channel delta found across all pixels.
    pub max_delta: u8,
    /// Whether dimensions matched.
    pub dimensions_match: bool,
    /// Width of the reference image.
    pub ref_width: u32,
    /// Height of the reference image.
    pub ref_height: u32,
    /// Width of the test image.
    pub test_width: u32,
    /// Height of the test image.
    pub test_height: u32,
}

impl PixelDiffResult {
    /// True if the images are identical within tolerance.
    #[must_use]
    pub const fn is_match(&self) -> bool {
        self.dimensions_match && self.diff_count == 0
    }

    /// Fraction of pixels that differ (0.0 = identical, 1.0 = all different).
    #[allow(clippy::cast_precision_loss)] // bounded pixel/coord/colour/glyph cast
    #[must_use]
    pub fn diff_ratio(&self) -> f64 {
        if self.total_pixels == 0 {
            0.0
        } else {
            self.diff_count as f64 / self.total_pixels as f64
        }
    }
}

/// Compare two pixmaps pixel-by-pixel with a per-channel tolerance.
///
/// `threshold` is the maximum allowed per-channel difference (0 = exact match,
/// 2-3 = anti-aliasing tolerance, 10+ = loose match).
#[allow(clippy::cast_possible_truncation)] // bounded pixel/coord/colour/glyph cast
#[must_use]
pub fn pixel_diff(reference: &AzulPixmap, test: &AzulPixmap, threshold: u8) -> PixelDiffResult {
    let dimensions_match = reference.width == test.width && reference.height == test.height;
    if !dimensions_match {
        return PixelDiffResult {
            diff_count: 0,
            total_pixels: 0,
            max_delta: 0,
            dimensions_match: false,
            ref_width: reference.width,
            ref_height: reference.height,
            test_width: test.width,
            test_height: test.height,
        };
    }

    let total_pixels = u64::from(reference.width) * u64::from(reference.height);
    let mut diff_count = 0u64;
    let mut max_delta = 0u8;

    for (ref_chunk, test_chunk) in reference
        .data
        .as_chunks::<4>().0.iter()
        .zip(test.data.as_chunks::<4>().0.iter())
    {
        let mut pixel_differs = false;
        for c in 0..4 {
            let delta = (i16::from(ref_chunk[c]) - i16::from(test_chunk[c])).unsigned_abs() as u8;
            if delta > threshold {
                pixel_differs = true;
            }
            if delta > max_delta {
                max_delta = delta;
            }
        }
        if pixel_differs {
            diff_count += 1;
        }
    }

    PixelDiffResult {
        diff_count,
        total_pixels,
        max_delta,
        dimensions_match: true,
        ref_width: reference.width,
        ref_height: reference.height,
        test_width: test.width,
        test_height: test.height,
    }
}

/// Compare a rendered pixmap against a reference PNG file.
///
/// Returns `Ok(result)` with the diff stats, or `Err` if the reference
/// file cannot be read/decoded.
/// # Errors
///
/// Returns an error string if the images cannot be loaded or compared.
pub fn compare_against_reference(
    rendered: &AzulPixmap,
    reference_png_path: &str,
    threshold: u8,
) -> Result<PixelDiffResult, String> {
    let ref_bytes = std::fs::read(reference_png_path)
        .map_err(|e| format!("Cannot read reference image {reference_png_path}: {e}"))?;
    let reference = AzulPixmap::decode_png(&ref_bytes)?;
    Ok(pixel_diff(&reference, rendered, threshold))
}

// ============================================================================
// Simple rect type (replaces tiny_skia::Rect)
// ============================================================================

#[derive(Debug, Clone, Copy)]
pub struct AzRect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

/// Intersect a freshly-pushed clip with the currently-active one.
///
/// `None`
/// means "no clip". An EMPTY intersection clips everything (zero-area rect) —
/// it must NOT degrade to `None`/unclipped, or nested clips could escape
/// their parents.
#[must_use]
pub fn intersect_clips(current: Option<AzRect>, new: Option<AzRect>) -> Option<AzRect> {
    match (current, new) {
        (Some(cur), Some(new)) => {
            let x0 = cur.x.max(new.x);
            let y0 = cur.y.max(new.y);
            let x1 = (cur.x + cur.width).min(new.x + new.width);
            let y1 = (cur.y + cur.height).min(new.y + new.height);
            Some(AzRect {
                x: x0,
                y: y0,
                width: (x1 - x0).max(0.0),
                height: (y1 - y0).max(0.0),
            })
        }
        (Some(cur), None) => Some(cur),
        (None, new) => new,
    }
}

impl AzRect {
    /// A zero-area rect used as an explicit "clip away everything" value — distinct from
    /// `None`, which means "no clip / unclipped".
    pub(crate) const DENY_ALL: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    pub(crate) fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Option<Self> {
        if w <= 0.0
            || h <= 0.0
            || !x.is_finite()
            || !y.is_finite()
            || !w.is_finite()
            || !h.is_finite()
        {
            return None;
        }
        Some(Self {
            x,
            y,
            width: w,
            height: h,
        })
    }

    /// The device pixels a paint under this clip may write, `(x0, y0, x1, y1)`, half-open: the
    /// rule of every fill, text run and image (`as i32` on both edges, see
    /// `agg_fill_path_clipped`: a pixel the clip covers in part is inside at the near edge
    /// and outside at the far edge). What is composited under a clip instead of painted under
    /// it (an isolated group) takes this box, or its edge columns are not the paints'.
    #[allow(clippy::cast_possible_truncation)] // saturating: a clip far outside is clamped by its user
    pub(crate) fn pixel_box(&self) -> (i32, i32, i32, i32) {
        (
            self.x as i32,
            self.y as i32,
            (self.x + self.width) as i32,
            (self.y + self.height) as i32,
        )
    }

    /// Intersect this rect with a clip rect. Returns None if fully clipped.
    pub(crate) fn clip(&self, clip: &Self) -> Option<Self> {
        let x1 = self.x.max(clip.x);
        let y1 = self.y.max(clip.y);
        let x2 = (self.x + self.width).min(clip.x + clip.width);
        let y2 = (self.y + self.height).min(clip.y + clip.height);
        if x2 > x1 && y2 > y1 {
            Some(Self {
                x: x1,
                y: y1,
                width: x2 - x1,
                height: y2 - y1,
            })
        } else {
            None
        }
    }
}

// ============================================================================
// AGG helper: fill a PathStorage with a solid color into an AzulPixmap
// ============================================================================

/// Adds `path` to `ras` for a `w`×`h` target, the one way every fill reaches the
/// rasterizer: its geometry clamped exactly to [`target_bounds`] with its non-finite
/// vertices taken out ([`ClampedVertexSource`]), and the rasterizer clipped to the
/// target (plus `clip`), which bounds its sweep to the visible area. Resets `ras`.
pub(crate) fn add_path_for_target(
    ras: &mut RasterizerScanlineAa,
    path: &mut dyn VertexSource,
    w: u32,
    h: u32,
    clip: Option<AzRect>,
) {
    let (clip_x0, clip_y0, clip_x1, clip_y1) = geometry_clip_box(clip, w, h);
    ras.clip_box(clip_x0, clip_y0, clip_x1, clip_y1);
    let mut clamped = ClampedVertexSource::new(path, target_bounds(w, h));
    ras.add_path(&mut clamped, 0);
}

pub fn agg_fill_path(
    pixmap: &mut AzulPixmap,
    path: &mut dyn VertexSource,
    color: &Rgba8,
    rule: FillingRule,
) {
    agg_fill_path_clipped(pixmap, path, color, rule, None);
}

/// Fill a path with an optional pixel-level clip box.
///
/// When `clip` is `Some`, `RendererBase::clip_box_i()` restricts all
/// scanline output to the clip region.  This handles scroll-frame clips,
/// border-radius is TODO (would need a mask), transforms are handled by
/// transforming the clip box through the inverse transform before setting it.
/// The outline of a stroked SVG path as AGG walks it: the geometry flattened,
/// dashed when the stroke has a pattern, then stroked with its caps and
/// joins. One builder for the CPU renderer and the GPU mask, which must draw
/// the same stroke.
#[allow(missing_debug_implementations, clippy::large_enum_variant)] // AGG's pipeline types have no Debug; a short-lived stack value, never stored
pub enum SvgStrokeOutline<'a> {
    /// A solid stroke.
    Solid(agg_rust::conv_stroke::ConvStroke<agg_rust::conv_curve::ConvCurve<&'a mut PathStorage>>),
    /// A dashed one.
    Dashed(
        agg_rust::conv_stroke::ConvStroke<
            agg_rust::conv_dash::ConvDash<agg_rust::conv_curve::ConvCurve<&'a mut PathStorage>>,
        >,
    ),
}

impl VertexSource for SvgStrokeOutline<'_> {
    fn rewind(&mut self, path_id: u32) {
        match self {
            Self::Solid(stroke) => stroke.rewind(path_id),
            Self::Dashed(stroke) => stroke.rewind(path_id),
        }
    }

    fn vertex(&mut self, x: &mut f64, y: &mut f64) -> u32 {
        match self {
            Self::Solid(stroke) => stroke.vertex(x, y),
            Self::Dashed(stroke) => stroke.vertex(x, y),
        }
    }
}

/// The widest stroke drawn, in device pixels: far wider than any mask or pixmap, while
/// a round join on it stays a few thousand points (AGG steps round joins by angle, the
/// finer the wider the stroke).
pub(super) const MAX_STROKE_WIDTH_PX: f64 = 1_048_576.0;

/// How far a miter may reach from its corner, in device pixels. Stroke geometry is
/// clamped to [`COORD_LIMIT`], so its clamped pieces run along that box's edge, millions
/// of pixels out; reaching less than half that far, neither their stroke nor a miter at
/// one of their corners comes near anything on screen.
const MAX_STROKE_REACH_PX: f64 = 2_097_152.0;

/// The most dashes one stroke is cut into. AGG's dasher walks dash by dash, so the
/// work grows with the count; a pattern that fine against its path is drawn solid.
const MAX_DASHES: f64 = azul_css::limits::ContentLimits::standard().border_dashes as f64;

/// The length of `path`'s polygon, its curves' control points included: never less
/// than the length of the curves themselves.
pub(super) fn polygon_length(path: &PathStorage) -> f64 {
    let mut length = 0.0;
    let mut last: Option<(f64, f64)> = None;
    for i in 0..path.total_vertices() {
        let (mut x, mut y) = (0.0, 0.0);
        let cmd = path.vertex_idx(i, &mut x, &mut y);
        if agg_rust::basics::is_move_to(cmd) {
            last = Some((x, y));
        } else if agg_rust::basics::is_vertex(cmd) {
            if let Some((last_x, last_y)) = last {
                length += (x - last_x).hypot(y - last_y);
            }
            last = Some((x, y));
        }
    }
    length
}

/// The stroke of `geometry` (device pixels): `width` device pixels wide,
/// with `outline`'s caps, joins and dashes, whose lengths are user units of
/// `scale` device pixels each.
///
/// The width is held to `MAX_STROKE_WIDTH_PX` (a NaN width draws nothing), the miter
/// to `MAX_STROKE_REACH_PX`, and a pattern of no length, or of more than
/// `MAX_DASHES` dashes along the path, is drawn solid.
pub fn svg_stroke_outline<'a>(
    geometry: &'a mut PathStorage,
    outline: &crate::solver3::display_list::StrokeOutline,
    width: f64,
    scale: f64,
) -> SvgStrokeOutline<'a> {
    use agg_rust::math_stroke::{LineCap, LineJoin};
    use azul_core::svg::{SvgLineCap, SvgLineJoin};

    fn configure<VS: VertexSource>(
        stroke: &mut agg_rust::conv_stroke::ConvStroke<VS>,
        outline: &crate::solver3::display_list::StrokeOutline,
        width: f64,
    ) {
        let miter_limit = f64::from(outline.miter_limit)
            .min(MAX_STROKE_REACH_PX / (width * 0.5).max(1.0))
            .max(1.0);
        stroke.set_width(width);
        stroke.set_line_cap(match outline.cap {
            SvgLineCap::Butt => LineCap::Butt,
            SvgLineCap::Square => LineCap::Square,
            SvgLineCap::Round => LineCap::Round,
        });
        stroke.set_line_join(match outline.join {
            // SVG's `miter`: a bevel once the miter outgrows its limit - AGG's
            // "revert". `miter-clip` cuts the miter off at the limit instead.
            SvgLineJoin::Miter => LineJoin::MiterRevert,
            SvgLineJoin::MiterClip => LineJoin::Miter,
            SvgLineJoin::Round => LineJoin::Round,
            SvgLineJoin::Bevel => LineJoin::Bevel,
        });
        stroke.set_miter_limit(miter_limit);
    }

    let width = if width.is_nan() {
        0.0
    } else {
        width.min(MAX_STROKE_WIDTH_PX)
    };
    let period: f64 = outline
        .dashes
        .iter()
        .map(|(dash, gap)| f64::from(dash + gap) * scale)
        .sum();
    // NaN, a period of no length or too many dashes all fail this.
    let dashes_along = polygon_length(geometry) / period * outline.dashes.len() as f64;
    let dashed_pattern = period > 0.0 && dashes_along <= MAX_DASHES;

    // Flattened before stroking: `PathStorage` holds curves as COMMANDS, and
    // the dasher and the stroker walk vertices.
    let flattened = agg_rust::conv_curve::ConvCurve::new(geometry);
    if outline.dashes.is_empty() || !dashed_pattern {
        let mut stroke = agg_rust::conv_stroke::ConvStroke::new(flattened);
        configure(&mut stroke, outline, width);
        return SvgStrokeOutline::Solid(stroke);
    }
    let mut dashed = agg_rust::conv_dash::ConvDash::new(flattened);
    for (dash, gap) in &outline.dashes {
        dashed.add_dash(f64::from(*dash) * scale, f64::from(*gap) * scale);
    }
    // The dasher walks the offset dash by dash: folded into one period.
    dashed.dash_start((f64::from(outline.dash_offset) * scale).rem_euclid(period));
    let mut stroke = agg_rust::conv_stroke::ConvStroke::new(dashed);
    configure(&mut stroke, outline, width);
    SvgStrokeOutline::Dashed(stroke)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::similar_names)] // clip-box coordinate names (clip_x0/y0/x1/y1)
/// Build an agg path from SVG geometry, mapping every coordinate on the way.
///
/// `mx`/`my` take USER SPACE to device pixels. Mapping the POINTS (rather than
/// pre-transforming the path) is what lets a stroke scale correctly: a
/// transform applied to the finished outline would scale the stroke WIDTH with
/// it, so a 2-unit rule in a 16-unit icon would come out 8px wide in a 64px
/// slot.
///
/// One builder for both consumers - the clip-mask rasteriser and the stroke -
/// because two copies of a curve-by-curve translation drift apart silently:
/// the reader only sees the shape being wrong, never which copy did it.
///
/// The geometry is made safe for AGG on the way: a ring with a non-finite
/// point is left out, and the rest is clamped exactly to `COORD_LIMIT` device
/// pixels (`geometry_guard`), which nothing on screen ever reaches.
/// `close_rings` closes each ring along its exact closing edge, as a fill
/// does; a stroke passes `false`, an open path having no closing edge.
pub fn svg_path_to_agg(
    path: &azul_core::svg::SvgMultiPolygon,
    mx: &dyn Fn(f32) -> f64,
    my: &dyn Fn(f32) -> f64,
    close_rings: bool,
) -> PathStorage {
    let mut out = BoundedPath::new(ClampBox::around_origin(COORD_LIMIT));
    let end = if close_rings {
        RingEnd::Filled
    } else {
        RingEnd::Open
    };
    add_svg_rings(&mut out, path, &|p| (mx(p.x), my(p.y)), end);
    out.finish()
}

/// The user-space -> device-pixel mapping for SVG geometry painted into
/// `bounds`.
///
/// With a `view_box` the geometry is in the `<svg>`'s own coordinate system
/// and is SCALED into the box the element ended up with, then translated to
/// it. Without one the geometry is already window-logical and only the scale
/// factor applies. Returns `(scale_x, scale_y, offset_x, offset_y)` in device
/// px, to be used as `(x + off) * scale`-style closures by the caller.
#[must_use]
pub fn svg_user_space_mapping(
    bounds: &LogicalRect,
    view_box: Option<(f32, f32, f32, f32)>,
    dpi_factor: f32,
) -> (f32, f32, f32, f32) {
    match view_box {
        Some((min_x, min_y, vb_w, vb_h)) if vb_w > 0.0 && vb_h > 0.0 => (
            bounds.size.width * dpi_factor / vb_w,
            bounds.size.height * dpi_factor / vb_h,
            -min_x,
            -min_y,
        ),
        _ => (dpi_factor, dpi_factor, 0.0, 0.0),
    }
}

/// How far beyond a pass's clip, and beyond the pixmap, the rasterizer cuts a
/// path's geometry, in device pixels.
///
/// A cut is rounded to AGG's 1/256 px grid, and what it leaves of an edge that
/// crosses it is the segment from the last vertex inside to the cut: every
/// pixel along that segment is anti-aliased against an edge a hair off the
/// true one, a level in a pixel whose coverage sits on a rounding boundary. So
/// the cut must lie further from the visible pixels than a segment is long.
/// AGG steps an arc so that a segment is about `sqrt(radius / scale)` px long:
/// 4 px for a 30 px corner at 2x, 22 px for a radius of 1000. The 2 px this
/// was (`069780aa0`) let a corner's segment reach across it: 10 of 2400 random
/// frames of `an_incremental_cpu_frame_matches_a_full_redraw` (30 seeds, both
/// dpi) had one pixel a level off the full redraw; none has with this.
///
/// The bound holds for the segments the producers of arcs leave, not for any
/// segment: the corner arcs of a rounded box are stepped so that none is longer
/// than [`MAX_ARC_SEGMENT_PX`] (`raster::arc_approximation_scale` - without that
/// a radius of 1000 px at 1x, 2000 at 2x, was back to a segment longer than the
/// margin, `FIX-d0950e410-1`).
pub(crate) const GEOMETRY_MARGIN: f64 = 32.0;

/// The longest segment of a corner arc, in device pixels: the margin less the
/// two pixels a cut's own rounding needs and two of slack for a chord being
/// shorter than its arc. A radius that AGG's default step would leave longer
/// than this is stepped finer ([`GEOMETRY_MARGIN`]).
pub(crate) const MAX_ARC_SEGMENT_PX: f64 = GEOMETRY_MARGIN - 4.0;

/// The box the AA rasterizer clips a path's GEOMETRY to: the pixmap grown by
/// [`GEOMETRY_MARGIN`], whatever the pixel clip of the pass is.
///
/// Cutting the geometry changes the coverage of the pixels along the edge that
/// is cut: the cut is rounded to AGG's 1/256 px grid, and what is left of the
/// edge runs from the cut to its far vertex, a hair off the true edge all the
/// way. A cut at the pixmap's edge is the same cut in every pass, so the
/// pixels agree; a cut at the PASS's clip is not: a shape painted under a
/// damage rect or in a band was rasterized from other geometry than the same
/// shape in a full repaint. With the cut 32 px outside the pass's clip (as it
/// was) that held for the short segments of a corner arc and failed for a long
/// slanted edge - the side of a turned label, a diagonal stroke - whose cut,
/// 32 px away, still moves the edge inside the clip: a repaint of a strip
/// across a turned label differed from the full paint by a level in a few
/// pixels along the label's sides (`a_turned_label_of_a_view_is_drawn_without_a_
/// surface`, damaged != full). The pixel clip (`clip_box_i`) alone decides
/// which pixels a pass writes; the rasterizer sweeps the shape's cells inside
/// the pixmap, which costs the cells outside the clip. A span fill colors only
/// the rows and the part of each span inside the clip
/// ([`render_scanlines_in_clip`]), so what a pass costs per pixel is the
/// pixels it writes.
///
/// The pixels beyond the pixmap are never written, so the cut may lie there;
/// it still bounds the sweep (the huge-coordinate guard).
fn geometry_clip_box(_clip: Option<AzRect>, w: u32, h: u32) -> (f64, f64, f64, f64) {
    (
        -GEOMETRY_MARGIN,
        -GEOMETRY_MARGIN,
        f64::from(w) + GEOMETRY_MARGIN,
        f64::from(h) + GEOMETRY_MARGIN,
    )
}

pub fn agg_fill_path_clipped(
    pixmap: &mut AzulPixmap,
    path: &mut dyn VertexSource,
    color: &Rgba8,
    rule: FillingRule,
    clip: Option<AzRect>,
) {
    let w = pixmap.width;
    let h = pixmap.height;
    let stride = (w * 4) as i32;
    let mut ra = unsafe { RowAccessor::new_with_buf(pixmap.data.as_mut_ptr(), w, h, stride) };
    let mut pf = PixfmtRgba32::new(&mut ra);
    let mut rb = RendererBase::new(pf);
    if let Some(c) = clip {
        // A degenerate (non-positive-area) clip means "nothing visible". Bail BEFORE
        // building the integer clip box: `(c.x + c.width) as i32 - 1` for width 0 is
        // `c.x - 1`, an INVERTED box that clip_box_i()'s normalize() silently repairs
        // into a small VALID box — so an empty clip used to paint a few pixels.
        if c.width <= 0.0 || c.height <= 0.0 {
            return;
        }
        rb.clip_box_i(
            c.x as i32,
            c.y as i32,
            (c.x + c.width) as i32 - 1,
            (c.y + c.height) as i32 - 1,
        );
    }
    let mut ras = RasterizerScanlineAa::new();
    ras.filling_rule(rule);
    add_path_for_target(&mut ras, path, w, h, clip);
    let mut sl = ScanlineU8::new();
    render_scanlines_aa_solid(&mut ras, &mut sl, &mut rb, color);
}

/// [`agg_fill_path`], and how many pixels it went over: what a drawing of somebody else's is
/// charged for (`svg_budget`).
#[cfg(all(feature = "std", feature = "xml"))]
pub(super) fn agg_fill_path_counted(
    pixmap: &mut AzulPixmap,
    path: &mut dyn VertexSource,
    color: &Rgba8,
    rule: FillingRule,
) -> u64 {
    use agg_rust::rasterizer_scanline_aa::Scanline as _;

    let (w, h) = (pixmap.width, pixmap.height);
    #[allow(clippy::cast_possible_wrap)] // a row of a pixmap that exists
    let stride = (w * 4) as i32;
    // SAFETY: `pixmap.data` holds `h` rows of `stride` bytes and is borrowed for the whole fill.
    let mut ra = unsafe { RowAccessor::new_with_buf(pixmap.data.as_mut_ptr(), w, h, stride) };
    let mut rb = RendererBase::new(PixfmtRgba32::new(&mut ra));
    let mut ras = RasterizerScanlineAa::new();
    ras.filling_rule(rule);
    add_path_for_target(&mut ras, path, w, h, None);
    if !ras.rewind_scanlines() {
        return 0;
    }
    let mut painted = 0_u64;
    let mut sl = ScanlineU8::new();
    sl.reset(ras.min_x(), ras.max_x());
    while ras.sweep_scanline(&mut sl) {
        let (y, covers) = (sl.y(), sl.covers());
        for span in sl.begin() {
            let Ok(len) = usize::try_from(span.len) else {
                continue;
            };
            let covers = &covers[span.cover_offset..span.cover_offset + len];
            rb.blend_solid_hspan(span.x, y, span.len, color, covers);
            painted += len as u64;
        }
    }
    painted
}

#[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                             // pixel/coord path or to avoid churning call sites for
                                             // a perf-neutral change)
fn agg_fill_transformed_path(
    pixmap: &mut AzulPixmap,
    path: &mut PathStorage,
    color: &Rgba8,
    rule: FillingRule,
    transform: &TransAffine,
) {
    agg_fill_transformed_path_clipped(pixmap, path, color, rule, transform, None);
}

#[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                             // pixel/coord path or to avoid churning call sites for
                                             // a perf-neutral change)
fn agg_fill_transformed_path_clipped(
    pixmap: &mut AzulPixmap,
    path: &mut PathStorage,
    color: &Rgba8,
    rule: FillingRule,
    transform: &TransAffine,
    clip: Option<AzRect>,
) {
    if transform.is_identity(IDENTITY_EPSILON_F64) {
        agg_fill_path_clipped(pixmap, path, color, rule, clip);
    } else {
        let mut transformed = ConvTransform::new(path, *transform);
        agg_fill_path_clipped(pixmap, &mut transformed, color, rule, clip);
    }
}

// ============================================================================
// AGG helper: fill a path with a gradient into an AzulPixmap
// ============================================================================

fn agg_fill_gradient<G: GradientFunction>(
    pixmap: &mut AzulPixmap,
    path: &mut dyn VertexSource,
    lut: &GradientLut,
    gradient_fn: G,
    transform: TransAffine,
    d1: f64,
    d2: f64,
) {
    agg_fill_gradient_clipped(pixmap, path, lut, gradient_fn, transform, d1, d2, None);
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::similar_names)] // clip-box / gradient coordinate names (clip_x0/y0/x1/y1, d1/d2)
pub fn agg_fill_gradient_clipped<G: GradientFunction>(
    pixmap: &mut AzulPixmap,
    path: &mut dyn VertexSource,
    lut: &GradientLut,
    gradient_fn: G,
    transform: TransAffine,
    d1: f64,
    d2: f64,
    clip: Option<AzRect>,
) {
    let w = pixmap.width;
    let h = pixmap.height;
    let stride = (w * 4) as i32;
    let mut ra = unsafe { RowAccessor::new_with_buf(pixmap.data.as_mut_ptr(), w, h, stride) };
    let mut pf = PixfmtRgba32::new(&mut ra);
    let mut rb = RendererBase::new(pf);
    if let Some(c) = clip {
        // Degenerate clip = nothing visible; bail before the inverted-box trap (see
        // agg_fill_path_clipped).
        if c.width <= 0.0 || c.height <= 0.0 {
            return;
        }
        rb.clip_box_i(
            c.x as i32,
            c.y as i32,
            (c.x + c.width) as i32 - 1,
            (c.y + c.height) as i32 - 1,
        );
    }
    let mut ras = RasterizerScanlineAa::new();
    ras.filling_rule(FillingRule::NonZero);
    add_path_for_target(&mut ras, path, w, h, clip);
    let mut sl = ScanlineU8::new();

    // Clamp gradient distances to a range ALL of SpanGradient's internal i32 math can
    // hold. It rounds d1/d2 to 24.8 fixed-point AND later computes `(d - d1) * color_size`
    // (span_gradient.rs) — with color_size 256 and the extra ×256 of fixed-point, even a
    // few-million value overflows i32. ±8192 keeps every product in range and is far
    // beyond any real gradient extent (callers pass 0..100); pathological NaN/±inf/f64::MAX
    // just pin to the edge.
    let clamp_d = |d: f64| {
        if d.is_nan() {
            0.0
        } else {
            d.clamp(-8192.0, 8192.0)
        }
    };
    let mut sg = GradientSpans::new(transform, gradient_fn, lut, clamp_d(d1), clamp_d(d2));
    let mut alloc = SpanAllocator::<Rgba8>::new();
    render_scanlines_in_clip(&mut ras, &mut sl, &mut rb, &mut alloc, &mut sg);
}

/// Fill `path` (by `rule`) with the colour a span generator gives each pixel, under the
/// optional pixel clip: [`agg_fill_gradient_clipped`] for a generator whose color of a pixel is a
/// function of the pixel alone (a border whose sides differ, `raster::BorderSideSpans`). It is
/// asked for the part of each span that lies in the clip, as the first pixel of that part.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // bounded pixel casts
pub(crate) fn agg_fill_spans_clipped<SG>(
    pixmap: &mut AzulPixmap,
    path: &mut dyn VertexSource,
    rule: FillingRule,
    spans: &mut SG,
    clip: Option<AzRect>,
) where
    SG: SpanGenerator<Color = Rgba8>,
{
    let w = pixmap.width;
    let h = pixmap.height;
    let stride = (w * 4) as i32;
    let mut ra = unsafe { RowAccessor::new_with_buf(pixmap.data.as_mut_ptr(), w, h, stride) };
    let mut pf = PixfmtRgba32::new(&mut ra);
    let mut rb = RendererBase::new(pf);
    if let Some(c) = clip {
        // Degenerate clip = nothing visible (see `agg_fill_path_clipped`).
        if c.width <= 0.0 || c.height <= 0.0 {
            return;
        }
        rb.clip_box_i(
            c.x as i32,
            c.y as i32,
            (c.x + c.width) as i32 - 1,
            (c.y + c.height) as i32 - 1,
        );
    }
    let mut ras = RasterizerScanlineAa::new();
    ras.filling_rule(rule);
    add_path_for_target(&mut ras, path, w, h, clip);
    let mut sl = ScanlineU8::new();
    let mut alloc = SpanAllocator::<Rgba8>::new();
    render_scanlines_in_clip(&mut ras, &mut sl, &mut rb, &mut alloc, &mut PixelFunctionSpans(spans));
}

// ============================================================================
// Gradient helpers
// ============================================================================

#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
/// [`blit_buffer`] restricted to a sub-rectangle of the SOURCE buffer.
/// `(sx, sy, w, h)` select the source region; `(dx, dy)` is where that
/// region's top-left lands in `dst`. Exists for the box-shadow ring blit:
/// an outset shadow must not paint inside the border box (CSS), and the
/// interior of a page-sized shadow buffer is the single largest
/// alpha-blend a repaint used to do.
///
/// Returns how many pixels of the region land on `dst` (the region cut to the source and to the
/// destination): what a frame counts as `Counter::PxBlitted`.
pub fn blit_buffer_sub(
    dst: &mut AzulPixmap,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    sx: u32,
    sy: u32,
    w: u32,
    h: u32,
    dx: i32,
    dy: i32,
) -> u64 {
    let dw = dst.width as i32;
    let dh = dst.height as i32;
    let x_end = sx.saturating_add(w).min(src_w);
    let y_end = sy.saturating_add(h).min(src_h);
    // The pixels that land: the region cut to the source and to the destination.
    let landed =
        span_on_target(x_end.saturating_sub(sx), dx, dw) * span_on_target(y_end.saturating_sub(sy), dy, dh);
    // The loops run over what lands, row by row through one slice of each buffer: every
    // pixel of the region was tested against the target and both buffers' lengths before.
    let Some((cols, rows)) = landing(x_end.saturating_sub(sx), dx, dw).zip(landing(y_end.saturating_sub(sy), dy, dh)) else {
        return landed;
    };
    let data: &mut [u8] = &mut dst.data;
    for j in rows.0..rows.1 {
        let (py, ty) = (sy as usize + j, (i64::from(dy) + j as i64) as usize);
        let si = (py * src_w as usize + sx as usize + cols.0) * 4;
        let di = (ty * dw as usize + (i64::from(dx) + cols.0 as i64) as usize) * 4;
        let n = (cols.1 - cols.0).min(whole_pixels(src.len(), si)).min(whole_pixels(data.len(), di));
        if n == 0 {
            continue;
        }
        let (from, to) = (&src[si..si + n * 4], &mut data[di..di + n * 4]);
        for (d, q) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0.iter()) {
            let sa = u32::from(q[3]);
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                d.copy_from_slice(q);
            } else {
                let inv_sa = 255 - sa;
                d[0] = (u32::from(q[0]) + u32::from(d[0]) * inv_sa / 255).min(255) as u8;
                d[1] = (u32::from(q[1]) + u32::from(d[1]) * inv_sa / 255).min(255) as u8;
                d[2] = (u32::from(q[2]) + u32::from(d[2]) * inv_sa / 255).min(255) as u8;
                d[3] = (sa + u32::from(d[3]) * inv_sa / 255).min(255) as u8;
            }
        }
    }
    landed
}

/// The `i` in `0..len` with `0 <= at + i < limit`, as `(first, end)`: the part of `len` pixels
/// placed at `at` that lands on an axis `limit` px long ([`span_on_target`] counts them).
/// `None` when none does. 10 px at -3 on 100: `(3, 10)`; at 95: `(0, 5)`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // both are in 0..=len
fn landing(len: u32, at: i32, limit: i32) -> Option<(usize, usize)> {
    let lo = (-i64::from(at)).max(0);
    let hi = i64::from(len).min(i64::from(limit) - i64::from(at));
    (hi > lo).then_some((lo as usize, hi as usize))
}

/// How many whole RGBA pixels a buffer of `len` bytes holds from byte `at` on: the pixels `i`
/// with `at + 4 i + 3 < len`, the test the per-pixel loops made before each pixel.
const fn whole_pixels(len: usize, at: usize) -> usize {
    len.saturating_sub(at) / 4
}

/// How many of the `len` pixels that start at `at` on an axis of a target `limit` px long land
/// on it: the `i` in `0..len` with `0 <= at + i < limit`. 10 px at -3 on 100: 7; at 95: 5.
pub(crate) fn span_on_target(len: u32, at: i32, limit: i32) -> u64 {
    let lo = (-i64::from(at)).max(0);
    let hi = i64::from(len).min(i64::from(limit) - i64::from(at));
    u64::try_from(hi - lo).unwrap_or(0)
}

/// The premultiplied pixel [`blit_tinted_coverage`] gives each coverage 0..=255 for the colour it
/// tinted with last (`r, g, b, a`). A frame tints the halos of its labels with one colour or two,
/// so the table of the colour before is nearly always the next one's: kept by the glyph cache the
/// thread paints with (`PaintScratch`), so it is not worked out again for every halo and nothing of
/// it is shared between threads.
#[derive(Debug, Clone)]
pub struct TintTable {
    colour: Option<[u8; 4]>,
    pixels: [[u8; 4]; 256],
}

impl Default for TintTable {
    fn default() -> Self {
        Self { colour: None, pixels: [[0; 4]; 256] }
    }
}

impl TintTable {
    /// The table for `color`: worked out when the colour is not the one last asked for. The
    /// premultiplied source of every coverage in this colour: the coverage times the colour's
    /// alpha, and the colour scaled by that. (Each pixel used to work the four products and
    /// divisions out again.)
    fn for_color(&mut self, color: azul_css::props::basic::ColorU) -> &[[u8; 4]; 256] {
        let tint = [color.r, color.g, color.b, color.a];
        if self.colour != Some(tint) {
            let (cr, cg, cb, ca) = (
                u32::from(color.r),
                u32::from(color.g),
                u32::from(color.b),
                u32::from(color.a),
            );
            for (cov, entry) in self.pixels.iter_mut().enumerate() {
                let sa = (cov as u32 * ca + 127) / 255;
                *entry = [
                    ((cr * sa + 127) / 255) as u8,
                    ((cg * sa + 127) / 255) as u8,
                    ((cb * sa + 127) / 255) as u8,
                    sa as u8,
                ];
            }
            self.colour = Some(tint);
        }
        &self.pixels
    }
}

/// A kept halo's `coverage` (one byte a pixel, `cov_w` wide) in `color`, composited over `dst`:
/// the `w` x `h` region at `(sx, sy)` of the coverage lands with its top-left at `(dx, dy)`. What
/// [`blit_buffer_sub`] does with the same halo drawn in `color` and premultiplied, to within a
/// level of 255 (the colour is applied after the blur here, before it there).
///
/// `tint` is the painting thread's table of the colour tinted with last. Returns how many pixels
/// of the region land on `dst`: what a frame counts as `Counter::PxBlitted`.
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_arguments,
    clippy::many_single_char_names
)] // bounded pixel/coord/colour casts
pub fn blit_tinted_coverage(
    dst: &mut AzulPixmap,
    tint: &mut TintTable,
    coverage: &[u8],
    cov_w: u32,
    sx: u32,
    sy: u32,
    w: u32,
    h: u32,
    dx: i32,
    dy: i32,
    color: azul_css::props::basic::ColorU,
) -> u64 {
    let (dw, dh) = (dst.width as i32, dst.height as i32);
    let cov_h = (coverage.len() as u32).checked_div(cov_w).unwrap_or(0);
    let x_end = sx.saturating_add(w).min(cov_w);
    let y_end = sy.saturating_add(h).min(cov_h);
    let landed =
        span_on_target(x_end.saturating_sub(sx), dx, dw) * span_on_target(y_end.saturating_sub(sy), dy, dh);
    let Some((cols, rows)) = landing(x_end.saturating_sub(sx), dx, dw).zip(landing(y_end.saturating_sub(sy), dy, dh)) else {
        return landed;
    };
    let sources = tint.for_color(color);
    let data: &mut [u8] = &mut dst.data;
    for j in rows.0..rows.1 {
        let (py, ty) = (sy as usize + j, (i64::from(dy) + j as i64) as usize);
        let row = &coverage[py * cov_w as usize..(py + 1) * cov_w as usize];
        let di = (ty * dw as usize + (i64::from(dx) + cols.0 as i64) as usize) * 4;
        let n = (cols.1 - cols.0).min(whole_pixels(data.len(), di));
        if n == 0 {
            continue;
        }
        let from = &row[sx as usize + cols.0..sx as usize + cols.0 + n];
        for (d, cov) in data[di..di + n * 4].as_chunks_mut::<4>().0.iter_mut().zip(from) {
            let source = sources[usize::from(*cov)];
            let sa = u32::from(source[3]);
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                d.copy_from_slice(&source);
            } else {
                let inv = 255 - sa;
                let over = |s: u8, d: u8| (u32::from(s) + u32::from(d) * inv / 255).min(255) as u8;
                d[0] = over(source[0], d[0]);
                d[1] = over(source[1], d[1]);
                d[2] = over(source[2], d[2]);
                d[3] = over(source[3], d[3]);
            }
        }
    }
    landed
}

/// Alpha-blend one premultiplied-alpha RGBA buffer onto another at (dx, dy).
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
pub fn blit_buffer(dst: &mut AzulPixmap, src: &[u8], src_w: u32, src_h: u32, dx: i32, dy: i32) {
    let dw = dst.width as i32;
    let dh = dst.height as i32;

    for py in 0..src_h as i32 {
        // saturating: see blit_pixmap — a saturated offset just fails the bounds check.
        let ty = dy.saturating_add(py);
        if ty < 0 || ty >= dh {
            continue;
        }
        for px in 0..src_w as i32 {
            let tx = dx.saturating_add(px);
            if tx < 0 || tx >= dw {
                continue;
            }

            let si = ((py as u32 * src_w + px as u32) * 4) as usize;
            let di = ((ty as u32 * dst.width + tx as u32) * 4) as usize;

            if si + 3 >= src.len() || di + 3 >= dst.data.len() {
                continue;
            }

            let sa = u32::from(src[si + 3]);
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                dst.data[di] = src[si];
                dst.data[di + 1] = src[si + 1];
                dst.data[di + 2] = src[si + 2];
                dst.data[di + 3] = 255;
            } else {
                // Premultiplied-alpha compositing: src RGB already premultiplied by AGG
                let inv_sa = 255 - sa;
                dst.data[di] =
                    ((u32::from(src[si]) + u32::from(dst.data[di]) * inv_sa / 255).min(255)) as u8;
                dst.data[di + 1] = ((u32::from(src[si + 1])
                    + u32::from(dst.data[di + 1]) * inv_sa / 255)
                    .min(255)) as u8;
                dst.data[di + 2] = ((u32::from(src[si + 2])
                    + u32::from(dst.data[di + 2]) * inv_sa / 255)
                    .min(255)) as u8;
                dst.data[di + 3] =
                    ((sa + u32::from(dst.data[di + 3]) * inv_sa / 255).min(255)) as u8;
            }
        }
    }
}

// ============================================================================
// Image mask clipping
// ============================================================================

/// Take a snapshot of a rectangular region of the pixmap.
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
#[must_use]
// pixel and geometry math keeps the names of its formulas: x, y, w, h, r, g, b, a
#[allow(clippy::many_single_char_names)]
pub fn snapshot_region(pixmap: &AzulPixmap, x: i32, y: i32, w: u32, h: u32) -> Vec<u8> {
    let mut snap = vec![0u8; (w as usize) * (h as usize) * 4];
    // Row by row, the columns that lie on the pixmap as one copy: every pixel was tested
    // against the pixmap and both buffers' lengths and copied byte by byte before.
    let Some((cols, rows)) = landing(w, x, pixmap.width as i32).zip(landing(h, y, pixmap.height as i32)) else {
        return snap;
    };
    let data: &[u8] = &pixmap.data;
    for py in rows.0..rows.1 {
        let sy = (i64::from(y) + py as i64) as usize;
        let si = (sy * pixmap.width as usize + (i64::from(x) + cols.0 as i64) as usize) * 4;
        let di = (py * w as usize + cols.0) * 4;
        let n = (cols.1 - cols.0).min(whole_pixels(data.len(), si)).min(whole_pixels(snap.len(), di));
        if n == 0 {
            continue;
        }
        snap[di..di + n * 4].copy_from_slice(&data[si..si + n * 4]);
    }
    snap
}

/// Overwrite (direct copy, no alpha blending) a `w`×`h` RGBA region of `dst` at
/// `(x, y)` with the pixels in `src`.
///
/// Out-of-bounds pixels are skipped. This is the inverse of [`snapshot_region`]
/// and is used to write a filtered backdrop copy back into the output buffer for
/// `backdrop-filter`.
// bounded image-dimension / non-negative-loop-index coordinate casts
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
// pixel and geometry math keeps the names of its formulas: x, y, w, h, r, g, b, a
#[allow(clippy::many_single_char_names)]
pub fn write_region(dst: &mut AzulPixmap, src: &[u8], w: u32, h: u32, x: i32, y: i32) {
    // A side that does not fit an `i32` writes nothing, as the per-pixel loops this replaced
    // did (their `0..w as i32` was an empty range then): no source is 2^31 px wide, and the
    // row copies below would take the first pixels of `src` for a row of such a region
    // (`write_region_u32_max_dimensions_are_a_noop`).
    if i32::try_from(w).is_err() || i32::try_from(h).is_err() {
        return;
    }
    // As `snapshot_region`: the rows and columns that land, a copy per row.
    let Some((cols, rows)) = landing(w, x, dst.width as i32).zip(landing(h, y, dst.height as i32)) else {
        return;
    };
    let dw = dst.width as usize;
    let data: &mut [u8] = &mut dst.data;
    for py in rows.0..rows.1 {
        let dy = (i64::from(y) + py as i64) as usize;
        let si = (py * w as usize + cols.0) * 4;
        let di = (dy * dw + (i64::from(x) + cols.0 as i64) as usize) * 4;
        let n = (cols.1 - cols.0).min(whole_pixels(src.len(), si)).min(whole_pixels(data.len(), di));
        if n == 0 {
            continue;
        }
        data[di..di + n * 4].copy_from_slice(&src[si..si + n * 4]);
    }
}

#[must_use]
pub fn union_rect(a: &LogicalRect, b: &LogicalRect) -> LogicalRect {
    let x = a.origin.x.min(b.origin.x);
    let y = a.origin.y.min(b.origin.y);
    let right = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
    let bottom = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
    LogicalRect {
        origin: LogicalPosition { x, y },
        size: LogicalSize {
            width: right - x,
            height: bottom - y,
        },
    }
}

#[must_use]
pub fn logical_rect_to_az_rect(bounds: &LogicalRect, dpi_factor: f32) -> Option<AzRect> {
    let x = bounds.origin.x * dpi_factor;
    let y = bounds.origin.y * dpi_factor;
    let width = bounds.size.width * dpi_factor;
    let height = bounds.size.height * dpi_factor;

    AzRect::from_xywh(x, y, width, height)
}

#[cfg(test)]
#[allow(clippy::many_single_char_names, clippy::float_cmp)]
mod autotest_generated {
    use agg_rust::span_gradient::GradientX;

    use super::*;

    // ------------------------------------------------------------------
    // helpers
    // ------------------------------------------------------------------

    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    fn pm(w: u32, h: u32) -> AzulPixmap {
        AzulPixmap::new(w, h).expect("AzulPixmap::new failed for a valid size")
    }

    // ------------------------------------------------------------------
    // blit_pixmap_projective
    // ------------------------------------------------------------------

    fn opaque_run(dst: &AzulPixmap, row: u32) -> u32 {
        (0..dst.width)
            .filter(|&x| dst.data[((row * dst.width + x) * 4 + 3) as usize] > 128)
            .count() as u32
    }

    #[test]
    fn the_projective_blit_equals_the_affine_blit_for_an_affine_homography() {
        let mut src = pm(6, 4);
        src.fill(200, 40, 90, 255);
        let m = TransAffine::new_custom(1.5, 0.2, -0.1, 0.8, 7.0, 5.0);
        let mut a = pm(24, 16);
        a.fill(0, 0, 0, 0);
        blit_pixmap_affine(&src, &mut a, &m, 0.9);
        let mut b = pm(24, 16);
        b.fill(0, 0, 0, 0);
        // agg: x' = x*sx + y*shx + tx ; y' = x*shy + y*sy + ty
        let h = [m.sx, m.shx, m.tx, m.shy, m.sy, m.ty, 0.0, 0.0, 1.0];
        blit_pixmap_projective(&src, &mut b, &h, 0.9);
        assert_eq!(
            a.data, b.data,
            "with a trivial third row the two blits are the same blit"
        );
    }

    #[test]
    fn a_perspective_homography_foreshortens_into_a_trapezoid() {
        // w = 1 + 0.06 y: rows further down are divided more, so the square
        // comes out narrower (and shorter) towards the bottom — a tilt.
        let mut src = pm(20, 20);
        src.fill(255, 255, 255, 255);
        let mut dst = pm(40, 40);
        dst.fill(0, 0, 0, 0);
        let h = [1.0, 0.0, 10.0, 0.0, 1.0, 10.0, 0.0, 0.06, 1.0];
        blit_pixmap_projective(&src, &mut dst, &h, 1.0);
        let top = opaque_run(&dst, 10);
        let painted_rows: Vec<u32> = (0..40).filter(|&r| opaque_run(&dst, r) > 0).collect();
        let last = *painted_rows.last().expect("something was painted");
        let bottom = opaque_run(&dst, last);
        assert!(
            top > bottom,
            "top row {top} px wide must be wider than the last painted row {bottom} px"
        );
        assert!(top >= 17 && bottom <= 14, "top {top}, bottom {bottom}");
        assert!(
            last < 20,
            "the bottom edge moved UP (y' = 30 / 2.2): last painted row {last}"
        );
        // nothing outside the destination and nothing behind the eye panics
        let mut tiny = pm(2, 2);
        blit_pixmap_projective(
            &src,
            &mut tiny,
            &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 1.0],
            1.0,
        );
        blit_pixmap_projective(&src, &mut tiny, &[0.0; 9], 1.0);
    }

    fn filled(w: u32, h: u32, c: [u8; 4]) -> AzulPixmap {
        let mut p = pm(w, h);
        p.fill(c[0], c[1], c[2], c[3]);
        p
    }

    /// A pixmap whose R channel encodes `y * width + x` — makes shifts/copies verifiable.
    fn marked(w: u32, h: u32) -> AzulPixmap {
        let mut p = pm(w, h);
        for y in 0..h {
            for x in 0..w {
                let idx = u8::try_from(y * w + x).expect("marker fits in u8");
                set(&mut p, x, y, [idx, 0, 0, 255]);
            }
        }
        p
    }

    /// A pixmap with width == height == 0 (only reachable via `resize_reuse`, never `new`).
    fn zero_sized() -> AzulPixmap {
        let mut p = pm(2, 2);
        p.resize_reuse(0, 0, 0, 0, 0, 0);
        p
    }

    /// Number of pixels that are no longer opaque white.
    fn painted_count(p: &AzulPixmap) -> usize {
        p.data()
            .as_chunks::<4>().0.iter()
            .filter(|c| c[0] != 255 || c[1] != 255 || c[2] != 255 || c[3] != 255)
            .count()
    }

    fn get(p: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * p.width() + x) * 4) as usize;
        let d = p.data();
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    }

    fn set(p: &mut AzulPixmap, x: u32, y: u32, c: [u8; 4]) {
        let i = ((y * p.width() + x) * 4) as usize;
        p.data_mut()[i..i + 4].copy_from_slice(&c);
    }

    fn lrect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition { x, y },
            size: LogicalSize {
                width: w,
                height: h,
            },
        }
    }

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn rect_path(x: f64, y: f64, w: f64, h: f64) -> PathStorage {
        let mut p = PathStorage::new();
        p.move_to(x, y);
        p.line_to(x + w, y);
        p.line_to(x + w, y + h);
        p.line_to(x, y + h);
        p.close_polygon(0);
        p
    }

    fn red() -> Rgba8 {
        Rgba8::new(255, 0, 0, 255)
    }

    fn two_stop_lut() -> GradientLut {
        let mut lut = GradientLut::new(256);
        lut.add_color(0.0, Rgba8::new(255, 0, 0, 255));
        lut.add_color(1.0, Rgba8::new(0, 0, 255, 255));
        lut.build_lut();
        lut
    }

    /// Encode a PNG with an arbitrary colour type, so `decode_png`'s non-RGBA
    /// branches get a positive (and a negative) control.
    fn encode_custom_png(w: u32, h: u32, ct: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, w, h);
            enc.set_color(ct);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().expect("test PNG header");
            wr.write_image_data(data).expect("test PNG data");
        }
        buf
    }

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "azul_autotest_pixmap_{}_{tag}.bin",
            std::process::id()
        ))
    }

    // ==================================================================
    // rect_intersection (numeric)
    // ==================================================================

    #[test]
    fn rect_intersection_overlap_is_the_common_area() {
        let a = lrect(0.0, 0.0, 10.0, 10.0);
        let b = lrect(5.0, 5.0, 10.0, 10.0);
        let i = rect_intersection(&a, &b).expect("rects overlap");
        assert!(approx(i.origin.x, 5.0));
        assert!(approx(i.origin.y, 5.0));
        assert!(approx(i.size.width, 5.0));
        assert!(approx(i.size.height, 5.0));
    }

    #[test]
    fn rect_intersection_is_commutative() {
        let a = lrect(-3.0, 2.0, 8.0, 4.0);
        let b = lrect(1.0, 1.0, 9.0, 9.0);
        let ab = rect_intersection(&a, &b).expect("overlap");
        let ba = rect_intersection(&b, &a).expect("overlap");
        assert!(approx(ab.origin.x, ba.origin.x));
        assert!(approx(ab.origin.y, ba.origin.y));
        assert!(approx(ab.size.width, ba.size.width));
        assert!(approx(ab.size.height, ba.size.height));
    }

    #[test]
    fn rect_intersection_zero_sized_rect_is_none() {
        let a = lrect(0.0, 0.0, 0.0, 0.0);
        let b = lrect(0.0, 0.0, 10.0, 10.0);
        // A zero-area rect can never satisfy `x2 > x1 && y2 > y1`.
        assert!(rect_intersection(&a, &b).is_none());
        assert!(rect_intersection(&b, &a).is_none());
    }

    #[test]
    fn rect_intersection_touching_edges_is_none() {
        // a's right edge == b's left edge: zero-width overlap, not an intersection.
        let a = lrect(0.0, 0.0, 5.0, 5.0);
        let b = lrect(5.0, 0.0, 5.0, 5.0);
        assert!(rect_intersection(&a, &b).is_none());
    }

    #[test]
    fn rect_intersection_disjoint_is_none() {
        let a = lrect(0.0, 0.0, 1.0, 1.0);
        let b = lrect(100.0, 100.0, 1.0, 1.0);
        assert!(rect_intersection(&a, &b).is_none());
    }

    #[test]
    fn rect_intersection_negative_coordinates() {
        let a = lrect(-10.0, -10.0, 5.0, 5.0);
        let b = lrect(-7.0, -7.0, 5.0, 5.0);
        let i = rect_intersection(&a, &b).expect("overlap in negative quadrant");
        assert!(approx(i.origin.x, -7.0));
        assert!(approx(i.origin.y, -7.0));
        assert!(approx(i.size.width, 2.0));
        assert!(approx(i.size.height, 2.0));
    }

    #[test]
    fn rect_intersection_result_never_exceeds_either_input() {
        let a = lrect(-1.0, -1.0, 3.0, 100.0);
        let b = lrect(0.0, 0.0, 100.0, 3.0);
        let i = rect_intersection(&a, &b).expect("overlap");
        assert!(i.size.width <= a.size.width && i.size.width <= b.size.width);
        assert!(i.size.height <= a.size.height && i.size.height <= b.size.height);
    }

    #[test]
    fn rect_intersection_f32_max_does_not_panic() {
        let a = lrect(0.0, 0.0, f32::MAX, f32::MAX);
        let b = lrect(0.0, 0.0, f32::MAX, f32::MAX);
        let i = rect_intersection(&a, &b).expect("both cover the same huge area");
        assert!(i.size.width > 0.0 && i.size.height > 0.0);
    }

    #[test]
    fn rect_intersection_nan_does_not_panic_and_stays_finite() {
        let nan = lrect(f32::NAN, f32::NAN, f32::NAN, f32::NAN);
        let ok = lrect(0.0, 0.0, 10.0, 10.0);
        // f32::max/min ignore NaN, so the NaN rect degrades to "the other rect".
        // The only hard requirement: no panic, and no NaN leaking into the result.
        for r in [
            rect_intersection(&nan, &ok),
            rect_intersection(&ok, &nan),
            rect_intersection(&nan, &nan),
        ]
        .into_iter()
        .flatten()
        {
            assert!(!r.size.width.is_nan(), "NaN width leaked out: {r:?}");
            assert!(!r.size.height.is_nan(), "NaN height leaked out: {r:?}");
            assert!(r.size.width >= 0.0 && r.size.height >= 0.0);
        }
    }

    #[test]
    fn rect_intersection_infinite_size_does_not_panic() {
        let inf = lrect(0.0, 0.0, f32::INFINITY, f32::INFINITY);
        let ok = lrect(2.0, 2.0, 4.0, 4.0);
        let i = rect_intersection(&inf, &ok).expect("infinite rect contains the finite one");
        assert!(approx(i.size.width, 4.0));
        assert!(approx(i.size.height, 4.0));
    }

    // ==================================================================
    // union_rect (numeric)
    // ==================================================================

    #[test]
    fn union_rect_covers_both_inputs() {
        let a = lrect(0.0, 0.0, 2.0, 2.0);
        let b = lrect(8.0, 8.0, 2.0, 2.0);
        let u = union_rect(&a, &b);
        assert!(approx(u.origin.x, 0.0));
        assert!(approx(u.origin.y, 0.0));
        assert!(approx(u.size.width, 10.0));
        assert!(approx(u.size.height, 10.0));
    }

    #[test]
    fn union_rect_with_self_is_identity() {
        let a = lrect(3.0, 4.0, 5.0, 6.0);
        let u = union_rect(&a, &a);
        assert!(approx(u.origin.x, 3.0) && approx(u.origin.y, 4.0));
        assert!(approx(u.size.width, 5.0) && approx(u.size.height, 6.0));
    }

    #[test]
    fn union_rect_negative_origins() {
        let a = lrect(-5.0, -5.0, 1.0, 1.0);
        let b = lrect(5.0, 5.0, 1.0, 1.0);
        let u = union_rect(&a, &b);
        assert!(approx(u.origin.x, -5.0));
        assert!(approx(u.size.width, 11.0));
        assert!(approx(u.size.height, 11.0));
    }

    #[test]
    fn union_rect_zero_size_still_extends_bounds() {
        // A zero-area rect at (20, 20) must still push the union's extent out to 20.
        let a = lrect(0.0, 0.0, 1.0, 1.0);
        let b = lrect(20.0, 20.0, 0.0, 0.0);
        let u = union_rect(&a, &b);
        assert!(approx(u.size.width, 20.0));
        assert!(approx(u.size.height, 20.0));
    }

    #[test]
    fn union_rect_never_shrinks_below_its_inputs() {
        let a = lrect(1.0, 1.0, 4.0, 4.0);
        let b = lrect(2.0, 2.0, 1.0, 1.0); // fully inside a
        let u = union_rect(&a, &b);
        assert!(u.size.width >= a.size.width);
        assert!(u.size.height >= a.size.height);
    }

    #[test]
    fn union_rect_infinite_inputs_do_not_panic() {
        let a = lrect(0.0, 0.0, f32::INFINITY, f32::INFINITY);
        let b = lrect(1.0, 1.0, 1.0, 1.0);
        let u = union_rect(&a, &b);
        assert!(u.size.width.is_infinite());
        assert!(u.size.height.is_infinite());
    }

    // ==================================================================
    // logical_rect_to_az_rect + AzRect::from_xywh (constructor / numeric)
    // ==================================================================

    #[test]
    fn logical_rect_to_az_rect_scales_by_dpi() {
        let r = lrect(1.0, 2.0, 3.0, 4.0);
        let a = logical_rect_to_az_rect(&r, 2.0).expect("positive size");
        assert!(approx(a.x, 2.0));
        assert!(approx(a.y, 4.0));
        assert!(approx(a.width, 6.0));
        assert!(approx(a.height, 8.0));
    }

    #[test]
    fn logical_rect_to_az_rect_zero_dpi_is_none() {
        // dpi 0 collapses the rect to zero area -> from_xywh rejects it.
        let r = lrect(1.0, 2.0, 3.0, 4.0);
        assert!(logical_rect_to_az_rect(&r, 0.0).is_none());
    }

    #[test]
    fn logical_rect_to_az_rect_negative_dpi_is_none() {
        let r = lrect(1.0, 2.0, 3.0, 4.0);
        assert!(logical_rect_to_az_rect(&r, -1.0).is_none());
    }

    #[test]
    fn logical_rect_to_az_rect_zero_size_is_none() {
        assert!(logical_rect_to_az_rect(&lrect(0.0, 0.0, 0.0, 10.0), 1.0).is_none());
        assert!(logical_rect_to_az_rect(&lrect(0.0, 0.0, 10.0, 0.0), 1.0).is_none());
    }

    #[test]
    fn logical_rect_to_az_rect_nan_dpi_is_none() {
        let r = lrect(1.0, 2.0, 3.0, 4.0);
        assert!(logical_rect_to_az_rect(&r, f32::NAN).is_none());
    }

    #[test]
    fn logical_rect_to_az_rect_infinite_dpi_is_none() {
        let r = lrect(1.0, 2.0, 3.0, 4.0);
        assert!(logical_rect_to_az_rect(&r, f32::INFINITY).is_none());
        assert!(logical_rect_to_az_rect(&r, f32::NEG_INFINITY).is_none());
    }

    #[test]
    fn logical_rect_to_az_rect_overflow_to_inf_is_none() {
        // f32::MAX * 2.0 saturates to +inf, which from_xywh must reject.
        let r = lrect(0.0, 0.0, f32::MAX, f32::MAX);
        assert!(logical_rect_to_az_rect(&r, 2.0).is_none());
    }

    #[test]
    fn logical_rect_to_az_rect_nan_bounds_is_none() {
        let r = lrect(f32::NAN, 0.0, 10.0, 10.0);
        assert!(logical_rect_to_az_rect(&r, 1.0).is_none());
    }

    #[test]
    fn az_rect_from_xywh_rejects_nonpositive_size() {
        assert!(AzRect::from_xywh(0.0, 0.0, 0.0, 1.0).is_none());
        assert!(AzRect::from_xywh(0.0, 0.0, 1.0, 0.0).is_none());
        assert!(AzRect::from_xywh(0.0, 0.0, -1.0, 1.0).is_none());
        assert!(AzRect::from_xywh(0.0, 0.0, 1.0, -1.0).is_none());
    }

    #[test]
    fn az_rect_from_xywh_rejects_nonfinite() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(AzRect::from_xywh(bad, 0.0, 1.0, 1.0).is_none(), "x={bad}");
            assert!(AzRect::from_xywh(0.0, bad, 1.0, 1.0).is_none(), "y={bad}");
            assert!(AzRect::from_xywh(0.0, 0.0, bad, 1.0).is_none(), "w={bad}");
            assert!(AzRect::from_xywh(0.0, 0.0, 1.0, bad).is_none(), "h={bad}");
        }
    }

    #[test]
    fn az_rect_from_xywh_keeps_fields_verbatim() {
        let r = AzRect::from_xywh(-3.5, 7.25, 1.5, 2.5).expect("valid");
        assert!(approx(r.x, -3.5));
        assert!(approx(r.y, 7.25));
        assert!(approx(r.width, 1.5));
        assert!(approx(r.height, 2.5));
    }

    #[test]
    fn az_rect_from_xywh_smallest_positive_size_is_accepted() {
        assert!(AzRect::from_xywh(0.0, 0.0, f32::MIN_POSITIVE, f32::MIN_POSITIVE).is_some());
    }

    // ==================================================================
    // AzRect::clip (other)
    // ==================================================================

    #[test]
    fn az_rect_clip_contained_returns_self() {
        let inner = AzRect::from_xywh(2.0, 2.0, 2.0, 2.0).expect("valid");
        let outer = AzRect::from_xywh(0.0, 0.0, 10.0, 10.0).expect("valid");
        let c = inner.clip(&outer).expect("inner is fully inside outer");
        assert!(approx(c.x, 2.0) && approx(c.y, 2.0));
        assert!(approx(c.width, 2.0) && approx(c.height, 2.0));
    }

    #[test]
    fn az_rect_clip_partial_overlap() {
        let a = AzRect::from_xywh(0.0, 0.0, 10.0, 10.0).expect("valid");
        let b = AzRect::from_xywh(5.0, 5.0, 10.0, 10.0).expect("valid");
        let c = a.clip(&b).expect("overlap");
        assert!(approx(c.x, 5.0) && approx(c.width, 5.0));
    }

    #[test]
    fn az_rect_clip_disjoint_is_none() {
        let a = AzRect::from_xywh(0.0, 0.0, 1.0, 1.0).expect("valid");
        let b = AzRect::from_xywh(50.0, 50.0, 1.0, 1.0).expect("valid");
        assert!(a.clip(&b).is_none());
    }

    #[test]
    fn az_rect_clip_touching_edge_is_none() {
        let a = AzRect::from_xywh(0.0, 0.0, 5.0, 5.0).expect("valid");
        let b = AzRect::from_xywh(5.0, 0.0, 5.0, 5.0).expect("valid");
        assert!(a.clip(&b).is_none());
    }

    #[test]
    fn az_rect_clip_huge_rect_does_not_panic() {
        let a = AzRect::from_xywh(0.0, 0.0, f32::MAX, f32::MAX).expect("valid");
        let b = AzRect::from_xywh(1.0, 1.0, 2.0, 2.0).expect("valid");
        let c = a.clip(&b).expect("b is inside a");
        assert!(approx(c.width, 2.0) && approx(c.height, 2.0));
    }

    // ==================================================================
    // intersect_clips (numeric) — the "empty clip must not become unclipped" contract
    // ==================================================================

    #[test]
    fn intersect_clips_none_none_is_none() {
        assert!(intersect_clips(None, None).is_none());
    }

    #[test]
    fn intersect_clips_none_current_adopts_new() {
        let new = AzRect::from_xywh(1.0, 2.0, 3.0, 4.0).expect("valid");
        let r = intersect_clips(None, Some(new)).expect("adopts new");
        assert!(approx(r.x, 1.0) && approx(r.width, 3.0));
    }

    #[test]
    fn intersect_clips_none_new_keeps_current() {
        let cur = AzRect::from_xywh(1.0, 2.0, 3.0, 4.0).expect("valid");
        let r = intersect_clips(Some(cur), None).expect("keeps current");
        assert!(approx(r.x, 1.0) && approx(r.width, 3.0));
    }

    #[test]
    fn intersect_clips_nested_shrinks_to_inner() {
        let outer = AzRect::from_xywh(0.0, 0.0, 10.0, 10.0).expect("valid");
        let inner = AzRect::from_xywh(2.0, 2.0, 3.0, 3.0).expect("valid");
        let r = intersect_clips(Some(outer), Some(inner)).expect("overlap");
        assert!(approx(r.x, 2.0) && approx(r.y, 2.0));
        assert!(approx(r.width, 3.0) && approx(r.height, 3.0));
    }

    #[test]
    fn intersect_clips_never_grows() {
        let a = AzRect::from_xywh(0.0, 0.0, 10.0, 4.0).expect("valid");
        let b = AzRect::from_xywh(3.0, 0.0, 10.0, 10.0).expect("valid");
        let r = intersect_clips(Some(a), Some(b)).expect("overlap");
        assert!(r.width <= a.width && r.width <= b.width);
        assert!(r.height <= a.height && r.height <= b.height);
    }

    #[test]
    fn intersect_clips_disjoint_is_some_zero_area_not_none() {
        // Documented invariant: an EMPTY intersection clips everything and must
        // NOT degrade to `None` (which means "unclipped").
        let a = AzRect::from_xywh(0.0, 0.0, 4.0, 4.0).expect("valid");
        let b = AzRect::from_xywh(10.0, 10.0, 4.0, 4.0).expect("valid");
        let r = intersect_clips(Some(a), Some(b)).expect("must stay Some, not unclipped");
        assert!(approx(r.width, 0.0), "empty clip must have zero width");
        assert!(approx(r.height, 0.0), "empty clip must have zero height");
    }

    #[test]
    fn intersect_clips_never_yields_negative_extent() {
        let a = AzRect::from_xywh(0.0, 0.0, 1.0, 1.0).expect("valid");
        let b = AzRect::from_xywh(100.0, 100.0, 1.0, 1.0).expect("valid");
        let r = intersect_clips(Some(a), Some(b)).expect("some");
        assert!(r.width >= 0.0 && r.height >= 0.0);
    }

    #[test]
    fn intersect_clips_with_self_is_idempotent() {
        let a = AzRect::from_xywh(2.0, 3.0, 4.0, 5.0).expect("valid");
        let r = intersect_clips(Some(a), Some(a)).expect("some");
        assert!(approx(r.x, 2.0) && approx(r.y, 3.0));
        assert!(approx(r.width, 4.0) && approx(r.height, 5.0));
    }

    #[test]
    fn intersect_clips_huge_rects_do_not_panic() {
        let a = AzRect::from_xywh(0.0, 0.0, f32::MAX, f32::MAX).expect("valid");
        let b = AzRect::from_xywh(-1.0e30, -1.0e30, f32::MAX, f32::MAX).expect("valid");
        let r = intersect_clips(Some(a), Some(b)).expect("some");
        assert!(!r.width.is_nan() && !r.height.is_nan());
        assert!(r.width >= 0.0 && r.height >= 0.0);
    }

    // ==================================================================
    // AzulPixmap::new (constructor) + getters
    // ==================================================================

    #[test]
    fn pixmap_new_zero_dimension_is_none() {
        assert!(AzulPixmap::new(0, 0).is_none());
        assert!(AzulPixmap::new(0, 16).is_none());
        assert!(AzulPixmap::new(16, 0).is_none());
    }

    #[test]
    fn pixmap_new_invariants_hold() {
        let p = pm(3, 5);
        assert_eq!(p.width(), 3);
        assert_eq!(p.height(), 5);
        assert_eq!(p.data().len(), 3 * 5 * 4);
        assert!(
            p.data().iter().all(|&b| b == 255),
            "new() is documented to be opaque white"
        );
    }

    #[test]
    fn pixmap_new_1x1_is_a_single_white_pixel() {
        let p = pm(1, 1);
        assert_eq!(p.data(), &WHITE);
    }

    #[test]
    fn pixmap_new_absurd_dimensions_return_none_instead_of_aborting() {
        // `new` returns Option, so the documented failure mode for a size that
        // cannot be allocated is None — not a `capacity overflow` panic.
        assert!(AzulPixmap::new(u32::MAX, u32::MAX).is_none());
    }

    #[test]
    fn pixmap_getters_on_zero_sized_instance_do_not_panic() {
        let p = zero_sized();
        assert_eq!(p.width(), 0);
        assert_eq!(p.height(), 0);
        assert!(p.data().is_empty());
    }

    #[test]
    fn data_mut_writes_are_visible_through_data() {
        let mut p = pm(2, 1);
        p.data_mut()[0] = 7;
        assert_eq!(p.data()[0], 7);
        assert_eq!(p.data().len(), 8);
    }

    #[test]
    fn data_mut_on_zero_sized_instance_is_empty_not_panic() {
        let mut p = zero_sized();
        assert!(p.data_mut().is_empty());
    }

    #[test]
    fn clone_pixmap_is_a_deep_copy() {
        let src = filled(2, 2, [1, 2, 3, 4]);
        let mut cloned = src.clone_pixmap();
        assert_eq!(cloned.width(), src.width());
        assert_eq!(cloned.height(), src.height());
        assert_eq!(cloned.data(), src.data());

        set(&mut cloned, 0, 0, [9, 9, 9, 9]);
        assert_eq!(get(&src, 0, 0), [1, 2, 3, 4], "clone must not alias source");
    }

    #[test]
    fn clone_pixmap_of_zero_sized_instance_does_not_panic() {
        let p = zero_sized();
        let c = p.clone_pixmap();
        assert_eq!(c.width(), 0);
        assert!(c.data().is_empty());
    }

    // ==================================================================
    // AzulPixmap::fill (numeric)
    // ==================================================================

    #[test]
    fn fill_sets_every_channel_of_every_pixel() {
        let p = filled(4, 3, [10, 20, 30, 40]);
        for y in 0..3 {
            for x in 0..4 {
                assert_eq!(get(&p, x, y), [10, 20, 30, 40]);
            }
        }
    }

    #[test]
    fn fill_with_u8_extremes() {
        let p = filled(2, 2, [0, 0, 0, 0]);
        assert!(p.data().iter().all(|&b| b == 0));
        let p = filled(2, 2, [255, 255, 255, 255]);
        assert!(p.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn fill_on_zero_sized_pixmap_does_not_panic() {
        let mut p = zero_sized();
        p.fill(1, 2, 3, 4);
        assert!(p.data().is_empty());
    }

    // ==================================================================
    // AzulPixmap::fill_rect (numeric)
    // ==================================================================

    #[test]
    fn fill_rect_fills_exactly_the_requested_box() {
        let mut p = filled(5, 5, CLEAR);
        p.fill_rect(1, 1, 2, 2, 1, 2, 3, 4);
        assert_eq!(get(&p, 1, 1), [1, 2, 3, 4]);
        assert_eq!(get(&p, 2, 2), [1, 2, 3, 4]);
        assert_eq!(get(&p, 0, 0), CLEAR, "outside the box must be untouched");
        assert_eq!(get(&p, 3, 3), CLEAR, "x1/y1 are exclusive");
    }

    #[test]
    fn fill_rect_zero_size_is_a_noop() {
        let mut p = filled(4, 4, CLEAR);
        p.fill_rect(1, 1, 0, 0, 255, 0, 0, 255);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn fill_rect_negative_origin_clips_to_the_pixmap() {
        let mut p = filled(4, 4, CLEAR);
        p.fill_rect(-2, -2, 4, 4, 9, 9, 9, 9);
        // Only the on-screen quadrant (0..2, 0..2) is written.
        assert_eq!(get(&p, 0, 0), [9, 9, 9, 9]);
        assert_eq!(get(&p, 1, 1), [9, 9, 9, 9]);
        assert_eq!(get(&p, 2, 2), CLEAR);
    }

    #[test]
    fn fill_rect_fully_offscreen_is_a_noop() {
        let mut p = filled(4, 4, CLEAR);
        p.fill_rect(100, 100, 10, 10, 255, 0, 0, 255);
        p.fill_rect(-100, -100, 10, 10, 255, 0, 0, 255);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn fill_rect_negative_width_does_not_panic() {
        // A negative width must be treated as an empty rect (a no-op), not turned
        // into a reversed slice range.
        let mut p = filled(8, 8, CLEAR);
        p.fill_rect(3, 0, -5, 2, 255, 0, 0, 255);
        assert!(
            p.data().iter().all(|&b| b == 0),
            "a negative-width rect must paint nothing"
        );
    }

    #[test]
    fn fill_rect_negative_height_is_a_noop() {
        let mut p = filled(8, 8, CLEAR);
        p.fill_rect(0, 3, 2, -5, 255, 0, 0, 255);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn fill_rect_i32_extremes_do_not_panic() {
        let mut p = filled(4, 4, CLEAR);
        p.fill_rect(i32::MIN, i32::MIN, i32::MAX, i32::MAX, 1, 1, 1, 1);
        p.fill_rect(i32::MAX, i32::MAX, i32::MAX, i32::MAX, 2, 2, 2, 2);
        p.fill_rect(0, 0, i32::MAX, i32::MAX, 3, 3, 3, 3);
        // The last call saturates to the full pixmap.
        assert_eq!(get(&p, 0, 0), [3, 3, 3, 3]);
        assert_eq!(get(&p, 3, 3), [3, 3, 3, 3]);
    }

    #[test]
    fn fill_rect_on_zero_sized_pixmap_does_not_panic() {
        let mut p = zero_sized();
        p.fill_rect(0, 0, 10, 10, 1, 2, 3, 4);
        assert!(p.data().is_empty());
    }

    // ==================================================================
    // resize_grow_only (numeric)
    // ==================================================================

    #[test]
    fn resize_grow_only_rejects_shrinking() {
        let mut p = filled(4, 4, [1, 2, 3, 4]);
        assert!(p.resize_grow_only(2, 4, 0, 0, 0, 0).is_none());
        assert!(p.resize_grow_only(4, 2, 0, 0, 0, 0).is_none());
        assert!(p.resize_grow_only(2, 2, 0, 0, 0, 0).is_none());
        // Mixed grow/shrink is still a rejection.
        assert!(p.resize_grow_only(8, 2, 0, 0, 0, 0).is_none());
        assert_eq!(p.width(), 4, "a rejected resize must not mutate");
        assert_eq!(p.height(), 4);
        assert_eq!(p.data().len(), 4 * 4 * 4);
    }

    #[test]
    fn resize_grow_only_same_dimensions_is_a_noop_some() {
        let mut p = filled(3, 3, [7, 7, 7, 7]);
        assert!(p.resize_grow_only(3, 3, 0, 0, 0, 0).is_some());
        assert_eq!(p.width(), 3);
        assert!(p.data().iter().all(|&b| b == 7));
    }

    #[test]
    fn resize_grow_only_preserves_topleft_and_fills_the_new_strips() {
        let mut p = marked(2, 2);
        p.resize_grow_only(4, 4, 9, 8, 7, 6)
            .expect("growing is allowed");
        assert_eq!(p.width(), 4);
        assert_eq!(p.height(), 4);
        assert_eq!(p.data().len(), 4 * 4 * 4);
        // old content stays in the top-left
        assert_eq!(get(&p, 0, 0), [0, 0, 0, 255]);
        assert_eq!(get(&p, 1, 0), [1, 0, 0, 255]);
        assert_eq!(get(&p, 0, 1), [2, 0, 0, 255]);
        assert_eq!(get(&p, 1, 1), [3, 0, 0, 255]);
        // new right/bottom strips carry the fill colour
        assert_eq!(get(&p, 3, 0), [9, 8, 7, 6]);
        assert_eq!(get(&p, 0, 3), [9, 8, 7, 6]);
        assert_eq!(get(&p, 3, 3), [9, 8, 7, 6]);
    }

    #[test]
    fn resize_grow_only_grow_one_axis_only() {
        let mut p = marked(2, 2);
        p.resize_grow_only(2, 4, 1, 1, 1, 1)
            .expect("height-only growth");
        assert_eq!(p.width(), 2);
        assert_eq!(p.height(), 4);
        assert_eq!(get(&p, 1, 1), [3, 0, 0, 255]);
        assert_eq!(get(&p, 0, 3), [1, 1, 1, 1]);
    }

    #[test]
    fn resize_grow_only_from_zero_sized_pixmap_does_not_panic() {
        let mut p = zero_sized();
        p.resize_grow_only(2, 2, 5, 5, 5, 5)
            .expect("0x0 -> 2x2 is a growth");
        assert_eq!(p.width(), 2);
        assert_eq!(p.data().len(), 16);
        assert_eq!(get(&p, 0, 0), [5, 5, 5, 5]);
    }

    // ==================================================================
    // resize_reuse (numeric)
    // ==================================================================

    #[test]
    fn resize_reuse_same_dimensions_is_a_noop() {
        let mut p = filled(3, 3, [4, 4, 4, 4]);
        p.resize_reuse(3, 3, 0, 0, 0, 0);
        assert!(p.data().iter().all(|&b| b == 4));
    }

    #[test]
    fn resize_reuse_grow_preserves_overlap_and_fills_the_rest() {
        let mut p = marked(2, 2);
        p.resize_reuse(4, 3, 1, 2, 3, 4);
        assert_eq!(p.width(), 4);
        assert_eq!(p.height(), 3);
        assert_eq!(p.data().len(), 4 * 3 * 4);
        assert_eq!(get(&p, 0, 0), [0, 0, 0, 255]);
        assert_eq!(get(&p, 1, 1), [3, 0, 0, 255]);
        assert_eq!(get(&p, 3, 0), [1, 2, 3, 4]);
        assert_eq!(get(&p, 0, 2), [1, 2, 3, 4]);
    }

    #[test]
    fn resize_reuse_shrink_crops_to_the_topleft() {
        let mut p = marked(4, 4);
        p.resize_reuse(2, 2, 0, 0, 0, 0);
        assert_eq!(p.width(), 2);
        assert_eq!(p.height(), 2);
        assert_eq!(p.data().len(), 2 * 2 * 4);
        // markers were y*4 + x on the old 4x4 grid
        assert_eq!(get(&p, 0, 0), [0, 0, 0, 255]);
        assert_eq!(get(&p, 1, 0), [1, 0, 0, 255]);
        assert_eq!(get(&p, 0, 1), [4, 0, 0, 255]);
        assert_eq!(get(&p, 1, 1), [5, 0, 0, 255]);
    }

    #[test]
    fn resize_reuse_shrink_width_only_keeps_rows_aligned() {
        let mut p = marked(4, 2);
        p.resize_reuse(2, 2, 0, 0, 0, 0);
        assert_eq!(get(&p, 0, 1), [4, 0, 0, 255], "row 1 must not be smeared");
        assert_eq!(get(&p, 1, 1), [5, 0, 0, 255]);
    }

    #[test]
    fn resize_reuse_to_zero_yields_an_empty_buffer() {
        let mut p = filled(4, 4, [1, 1, 1, 1]);
        p.resize_reuse(0, 0, 2, 2, 2, 2);
        assert_eq!(p.width(), 0);
        assert_eq!(p.height(), 0);
        assert!(p.data().is_empty());
    }

    #[test]
    fn resize_reuse_from_zero_sized_pixmap_does_not_panic() {
        let mut p = zero_sized();
        p.resize_reuse(2, 2, 3, 3, 3, 3);
        assert_eq!(p.width(), 2);
        assert_eq!(get(&p, 0, 0), [3, 3, 3, 3]);
    }

    #[test]
    fn resize_reuse_data_len_always_matches_the_new_dimensions() {
        let mut p = marked(3, 3);
        for (w, h) in [(1u32, 1u32), (5, 2), (2, 5), (7, 7), (1, 9)] {
            p.resize_reuse(w, h, 0, 0, 0, 0);
            assert_eq!(p.width(), w);
            assert_eq!(p.height(), h);
            assert_eq!(p.data().len(), (w as usize) * (h as usize) * 4);
        }
    }

    // ==================================================================
    // encode_png / decode_png (round-trip + parser)
    // ==================================================================

    #[test]
    fn png_round_trip_preserves_dimensions_and_pixels() {
        let src = marked(5, 3);
        let bytes = src.encode_png().expect("encode");
        let back = AzulPixmap::decode_png(&bytes).expect("decode");
        assert_eq!(back.width(), src.width());
        assert_eq!(back.height(), src.height());
        assert_eq!(back.data(), src.data());
    }

    #[test]
    fn png_round_trip_1x1() {
        let mut src = pm(1, 1);
        set(&mut src, 0, 0, [1, 2, 3, 4]);
        let bytes = src.encode_png().expect("encode");
        let back = AzulPixmap::decode_png(&bytes).expect("decode");
        assert_eq!(back.data(), &[1, 2, 3, 4]);
    }

    #[test]
    fn png_round_trip_preserves_full_alpha_range() {
        let mut src = pm(4, 1);
        set(&mut src, 0, 0, [0, 0, 0, 0]);
        set(&mut src, 1, 0, [255, 255, 255, 255]);
        set(&mut src, 2, 0, [255, 0, 0, 1]);
        set(&mut src, 3, 0, [0, 255, 0, 254]);
        let bytes = src.encode_png().expect("encode");
        let back = AzulPixmap::decode_png(&bytes).expect("decode");
        assert_eq!(back.data(), src.data(), "PNG must not premultiply alpha");
    }

    #[test]
    fn encode_png_starts_with_the_png_signature() {
        let bytes = pm(2, 2).encode_png().expect("encode");
        assert_eq!(
            &bytes[..8],
            &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]
        );
    }

    #[test]
    fn encode_png_of_a_zero_sized_pixmap_is_err_not_panic() {
        let p = zero_sized();
        let e = p.encode_png().expect_err("PNG forbids zero dimensions");
        assert!(e.contains("PNG header error"), "unexpected message: {e}");
    }

    #[test]
    fn decode_png_empty_input_is_err() {
        assert!(AzulPixmap::decode_png(&[]).is_err());
    }

    #[test]
    fn decode_png_whitespace_only_is_err() {
        assert!(AzulPixmap::decode_png(b"   ").is_err());
        assert!(AzulPixmap::decode_png(b"\t\n\r\n").is_err());
    }

    #[test]
    fn decode_png_garbage_is_err() {
        assert!(AzulPixmap::decode_png(b"not a png at all").is_err());
        assert!(AzulPixmap::decode_png(&[0x00, 0x01, 0x02, 0x03]).is_err());
    }

    #[test]
    fn decode_png_invalid_utf8_bytes_are_err() {
        assert!(AzulPixmap::decode_png(&[0xFF, 0xFE, 0x00]).is_err());
        assert!(AzulPixmap::decode_png(&[0xC0, 0x80, 0xED, 0xA0, 0x80]).is_err());
    }

    #[test]
    fn decode_png_unicode_text_is_err() {
        assert!(AzulPixmap::decode_png("\u{1F600} héllo n\u{0303}".as_bytes()).is_err());
    }

    #[test]
    fn decode_png_boundary_number_strings_are_err() {
        for s in [
            "0",
            "-0",
            "9223372036854775807",
            "NaN",
            "inf",
            "-inf",
            "1e999",
        ] {
            assert!(
                AzulPixmap::decode_png(s.as_bytes()).is_err(),
                "{s:?} is not a PNG"
            );
        }
    }

    #[test]
    fn decode_png_extremely_long_garbage_is_err_and_terminates() {
        let junk = vec![0x41u8; 1_000_000];
        assert!(AzulPixmap::decode_png(&junk).is_err());
    }

    #[test]
    fn decode_png_deeply_nested_brackets_is_err() {
        let mut nested = vec![b'['; 10_000];
        nested.extend(std::iter::repeat_n(b']', 10_000));
        assert!(AzulPixmap::decode_png(&nested).is_err());
    }

    #[test]
    fn decode_png_signature_without_chunks_is_err() {
        let sig = [0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        assert!(AzulPixmap::decode_png(&sig).is_err());
    }

    #[test]
    fn decode_png_truncated_valid_png_is_err() {
        let full = pm(4, 4).encode_png().expect("encode");
        for cut in [9, full.len() / 2, full.len() - 1] {
            assert!(
                AzulPixmap::decode_png(&full[..cut]).is_err(),
                "a PNG truncated to {cut} bytes must not decode"
            );
        }
    }

    #[test]
    fn decode_png_leading_junk_is_rejected() {
        let full = pm(2, 2).encode_png().expect("encode");
        let mut with_junk = b"garbage".to_vec();
        with_junk.extend_from_slice(&full);
        assert!(
            AzulPixmap::decode_png(&with_junk).is_err(),
            "the decoder must not scan forward for a signature"
        );
    }

    #[test]
    fn decode_png_trailing_junk_after_iend_still_decodes() {
        let src = marked(2, 2);
        let mut bytes = src.encode_png().expect("encode");
        bytes.extend_from_slice(b"garbage;after;iend");
        let back = AzulPixmap::decode_png(&bytes).expect("bytes past IEND are outside the stream");
        assert_eq!(back.data(), src.data());
    }

    #[test]
    fn decode_png_rgb_expands_to_opaque_rgba() {
        let bytes = encode_custom_png(2, 1, png::ColorType::Rgb, &[10, 20, 30, 40, 50, 60]);
        let p = AzulPixmap::decode_png(&bytes).expect("RGB is supported");
        assert_eq!(p.width(), 2);
        assert_eq!(p.height(), 1);
        assert_eq!(p.data(), &[10, 20, 30, 255, 40, 50, 60, 255]);
    }

    #[test]
    fn decode_png_grayscale_expands_to_rgba() {
        let bytes = encode_custom_png(2, 1, png::ColorType::Grayscale, &[7, 9]);
        let p = AzulPixmap::decode_png(&bytes).expect("grayscale is supported");
        assert_eq!(p.data(), &[7, 7, 7, 255, 9, 9, 9, 255]);
    }

    #[test]
    fn decode_png_unsupported_color_type_is_err_not_panic() {
        let bytes = encode_custom_png(1, 1, png::ColorType::GrayscaleAlpha, &[7, 128]);
        let e = AzulPixmap::decode_png(&bytes).expect_err("gray+alpha is not handled");
        assert!(
            e.contains("Unsupported PNG color type"),
            "unexpected message: {e}"
        );
    }

    // ==================================================================
    // PixelDiffResult (predicate + getter)
    // ==================================================================

    fn diff_result(diff_count: u64, total_pixels: u64, dimensions_match: bool) -> PixelDiffResult {
        PixelDiffResult {
            diff_count,
            total_pixels,
            max_delta: 0,
            dimensions_match,
            ref_width: 1,
            ref_height: 1,
            test_width: 1,
            test_height: 1,
        }
    }

    #[test]
    fn is_match_is_true_only_when_dimensions_match_and_no_pixel_differs() {
        assert!(diff_result(0, 100, true).is_match());
        assert!(!diff_result(1, 100, true).is_match());
        assert!(!diff_result(0, 100, false).is_match());
        assert!(!diff_result(u64::MAX, 100, true).is_match());
    }

    #[test]
    fn is_match_on_an_empty_comparison_is_deterministic() {
        // Zero pixels compared but dimensions agree -> vacuously a match.
        assert!(diff_result(0, 0, true).is_match());
        assert!(!diff_result(0, 0, false).is_match());
    }

    #[test]
    fn diff_ratio_of_zero_total_is_zero_not_nan() {
        let r = diff_result(0, 0, true).diff_ratio();
        assert!(r.is_finite() && r == 0.0, "0/0 must not become NaN");
    }

    #[test]
    fn diff_ratio_basic_values() {
        assert!((diff_result(0, 100, true).diff_ratio() - 0.0).abs() < 1e-12);
        assert!((diff_result(50, 100, true).diff_ratio() - 0.5).abs() < 1e-12);
        assert!((diff_result(100, 100, true).diff_ratio() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn diff_ratio_at_u64_max_stays_finite() {
        let r = diff_result(u64::MAX, u64::MAX, true).diff_ratio();
        assert!(r.is_finite(), "u64::MAX/u64::MAX must not overflow to inf");
        assert!((r - 1.0).abs() < 1e-9);
    }

    #[test]
    fn diff_ratio_on_a_dimension_mismatch_is_zero_yet_not_a_match() {
        // A caller that only checks diff_ratio() would think a size mismatch is
        // a perfect match — pin the (surprising but documented) behaviour down.
        let r = diff_result(0, 0, false);
        assert!((r.diff_ratio() - 0.0).abs() < 1e-12);
        assert!(!r.is_match());
    }

    // ==================================================================
    // pixel_diff (numeric)
    // ==================================================================

    #[test]
    fn pixel_diff_identical_images_match() {
        let a = filled(4, 4, [1, 2, 3, 4]);
        let b = filled(4, 4, [1, 2, 3, 4]);
        let r = pixel_diff(&a, &b, 0);
        assert!(r.is_match());
        assert_eq!(r.diff_count, 0);
        assert_eq!(r.max_delta, 0);
        assert_eq!(r.total_pixels, 16);
    }

    #[test]
    fn pixel_diff_threshold_is_exclusive_at_the_boundary() {
        let a = filled(2, 2, [10, 10, 10, 255]);
        let b = filled(2, 2, [13, 10, 10, 255]); // delta of exactly 3 on R
        assert!(
            pixel_diff(&a, &b, 3).is_match(),
            "delta == threshold is within tolerance"
        );
        assert!(
            !pixel_diff(&a, &b, 2).is_match(),
            "delta > threshold must be reported"
        );
        assert_eq!(pixel_diff(&a, &b, 2).diff_count, 4);
        assert_eq!(
            pixel_diff(&a, &b, 3).max_delta,
            3,
            "max_delta ignores the threshold"
        );
    }

    #[test]
    fn pixel_diff_threshold_zero_catches_a_single_bit() {
        let a = filled(2, 2, [0, 0, 0, 0]);
        let mut b = filled(2, 2, [0, 0, 0, 0]);
        set(&mut b, 1, 1, [0, 0, 0, 1]);
        let r = pixel_diff(&a, &b, 0);
        assert!(!r.is_match());
        assert_eq!(r.diff_count, 1);
        assert_eq!(r.max_delta, 1);
    }

    #[test]
    fn pixel_diff_threshold_255_always_matches() {
        // The largest possible per-channel delta is 255, and the check is `>`.
        let a = filled(3, 3, [0, 0, 0, 0]);
        let b = filled(3, 3, [255, 255, 255, 255]);
        let r = pixel_diff(&a, &b, 255);
        assert!(r.is_match(), "threshold 255 tolerates every possible delta");
        assert_eq!(r.diff_count, 0);
        assert_eq!(r.max_delta, 255);
    }

    #[test]
    fn pixel_diff_max_delta_is_unsigned_and_direction_independent() {
        let a = filled(1, 1, [0, 0, 0, 0]);
        let b = filled(1, 1, [255, 0, 0, 0]);
        assert_eq!(pixel_diff(&a, &b, 0).max_delta, 255, "no wraparound");
        assert_eq!(
            pixel_diff(&b, &a, 0).max_delta,
            255,
            "reference/test order must not change |delta|"
        );
    }

    #[test]
    fn pixel_diff_all_pixels_different_ratio_is_one() {
        let a = filled(4, 4, [0, 0, 0, 0]);
        let b = filled(4, 4, [255, 255, 255, 255]);
        let r = pixel_diff(&a, &b, 0);
        assert_eq!(r.diff_count, r.total_pixels);
        assert!((r.diff_ratio() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn pixel_diff_dimension_mismatch_reports_both_sizes_and_no_match() {
        let a = filled(4, 4, CLEAR);
        let b = filled(2, 8, CLEAR);
        let r = pixel_diff(&a, &b, 0);
        assert!(!r.is_match());
        assert!(!r.dimensions_match);
        assert_eq!(r.total_pixels, 0);
        assert_eq!(r.diff_count, 0);
        assert_eq!((r.ref_width, r.ref_height), (4, 4));
        assert_eq!((r.test_width, r.test_height), (2, 8));
    }

    #[test]
    fn pixel_diff_ratio_is_always_within_0_and_1() {
        let a = marked(4, 4);
        let b = filled(4, 4, [0, 0, 0, 0]);
        for t in [0u8, 1, 127, 254, 255] {
            let r = pixel_diff(&a, &b, t);
            let ratio = r.diff_ratio();
            assert!(
                (0.0..=1.0).contains(&ratio),
                "ratio {ratio} out of range at t={t}"
            );
            assert!(r.diff_count <= r.total_pixels);
        }
    }

    #[test]
    fn pixel_diff_on_zero_sized_pixmaps_does_not_panic() {
        let a = zero_sized();
        let b = zero_sized();
        let r = pixel_diff(&a, &b, 0);
        assert!(r.is_match());
        assert_eq!(r.total_pixels, 0);
        assert!((r.diff_ratio() - 0.0).abs() < 1e-12);
    }

    // ==================================================================
    // compare_against_reference (parser / IO)
    // ==================================================================

    #[test]
    fn compare_against_reference_missing_file_is_err() {
        let p = pm(2, 2);
        let e = compare_against_reference(&p, "/nonexistent/azul/does_not_exist.png", 0)
            .expect_err("missing file");
        assert!(e.contains("Cannot read reference image"), "got: {e}");
    }

    #[test]
    fn compare_against_reference_empty_path_is_err() {
        let p = pm(2, 2);
        assert!(compare_against_reference(&p, "", 0).is_err());
    }

    #[test]
    fn compare_against_reference_whitespace_path_is_err() {
        let p = pm(2, 2);
        assert!(compare_against_reference(&p, "   ", 0).is_err());
        assert!(compare_against_reference(&p, "\t\n", 0).is_err());
    }

    #[test]
    fn compare_against_reference_nul_byte_path_is_err_not_panic() {
        let p = pm(2, 2);
        assert!(compare_against_reference(&p, "bad\0path.png", 0).is_err());
    }

    #[test]
    fn compare_against_reference_unicode_path_is_err() {
        let p = pm(2, 2);
        assert!(compare_against_reference(&p, "/tmp/\u{1F600}/nope.png", 0).is_err());
    }

    #[test]
    fn compare_against_reference_extremely_long_path_is_err_not_panic() {
        let p = pm(2, 2);
        let long = format!("/tmp/{}.png", "a".repeat(100_000));
        assert!(compare_against_reference(&p, &long, 0).is_err());
    }

    #[test]
    fn compare_against_reference_boundary_number_paths_are_err() {
        let p = pm(2, 2);
        for s in ["0", "-0", "NaN", "inf", "9223372036854775807"] {
            assert!(compare_against_reference(&p, s, 0).is_err(), "{s:?}");
        }
    }

    #[test]
    fn compare_against_reference_non_png_file_is_err() {
        let path = temp_path("not_a_png");
        std::fs::write(&path, b"definitely not a png").expect("write temp file");
        let p = pm(2, 2);
        let res = compare_against_reference(&p, path.to_str().expect("utf8 path"), 0);
        let _ = std::fs::remove_file(&path);
        let e = res.expect_err("a non-PNG file must not decode");
        assert!(e.contains("PNG decode error"), "got: {e}");
    }

    #[test]
    fn compare_against_reference_valid_png_matches_itself() {
        let src = marked(3, 2);
        let path = temp_path("valid_ref");
        std::fs::write(&path, src.encode_png().expect("encode")).expect("write temp file");
        let res = compare_against_reference(&src, path.to_str().expect("utf8 path"), 0);
        let _ = std::fs::remove_file(&path);
        let r = res.expect("a freshly written reference must decode");
        assert!(r.is_match(), "an image must match its own PNG: {r:?}");
        assert_eq!(r.total_pixels, 6);
    }

    #[test]
    fn compare_against_reference_size_mismatch_is_ok_but_not_a_match() {
        let src = marked(3, 2);
        let path = temp_path("size_mismatch");
        std::fs::write(&path, src.encode_png().expect("encode")).expect("write temp file");
        let other = pm(4, 4);
        let res = compare_against_reference(&other, path.to_str().expect("utf8 path"), 0);
        let _ = std::fs::remove_file(&path);
        let r = res.expect("decoding succeeds; only the comparison fails");
        assert!(!r.is_match());
        assert!(!r.dimensions_match);
    }

    // ==================================================================
    // blit_pixmap (numeric)
    // ==================================================================

    #[test]
    fn blit_pixmap_full_opacity_opaque_src_overwrites_dst() {
        let src = filled(2, 2, [10, 20, 30, 255]);
        let mut dst = filled(4, 4, CLEAR);
        blit_pixmap(&src, &mut dst, 1, 1, 1.0);
        assert_eq!(get(&dst, 1, 1), [10, 20, 30, 255]);
        assert_eq!(get(&dst, 2, 2), [10, 20, 30, 255]);
        assert_eq!(get(&dst, 0, 0), CLEAR);
        assert_eq!(get(&dst, 3, 3), CLEAR);
    }

    #[test]
    fn blit_pixmap_zero_opacity_leaves_dst_untouched() {
        let src = filled(2, 2, [10, 20, 30, 255]);
        let mut dst = filled(2, 2, WHITE);
        blit_pixmap(&src, &mut dst, 0, 0, 0.0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn blit_pixmap_transparent_src_leaves_dst_untouched() {
        let src = filled(2, 2, [10, 20, 30, 0]);
        let mut dst = filled(2, 2, WHITE);
        blit_pixmap(&src, &mut dst, 0, 0, 1.0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn blit_pixmap_nan_opacity_does_not_panic_and_blits_nothing() {
        // (NaN * 255).clamp(..) is NaN, and `NaN as u32` saturates to 0.
        let src = filled(2, 2, [10, 20, 30, 255]);
        let mut dst = filled(2, 2, WHITE);
        blit_pixmap(&src, &mut dst, 0, 0, f32::NAN);
        assert!(
            dst.data().iter().all(|&b| b == 255),
            "a NaN opacity must not paint anything"
        );
    }

    #[test]
    fn blit_pixmap_infinite_opacity_clamps_to_fully_opaque() {
        let src = filled(1, 1, [10, 20, 30, 255]);
        let mut dst = filled(1, 1, WHITE);
        blit_pixmap(&src, &mut dst, 0, 0, f32::INFINITY);
        assert_eq!(get(&dst, 0, 0), [10, 20, 30, 255]);
    }

    #[test]
    fn blit_pixmap_negative_infinite_opacity_clamps_to_transparent() {
        let src = filled(1, 1, [10, 20, 30, 255]);
        let mut dst = filled(1, 1, WHITE);
        blit_pixmap(&src, &mut dst, 0, 0, f32::NEG_INFINITY);
        assert_eq!(get(&dst, 0, 0), WHITE);
    }

    #[test]
    fn blit_pixmap_opacity_above_one_clamps_to_one() {
        let src = filled(1, 1, [10, 20, 30, 255]);
        let mut a = filled(1, 1, CLEAR);
        let mut b = filled(1, 1, CLEAR);
        blit_pixmap(&src, &mut a, 0, 0, 1.0);
        blit_pixmap(&src, &mut b, 0, 0, 1.0e30);
        assert_eq!(a.data(), b.data(), "opacity is clamped to [0, 1]");
    }

    #[test]
    fn blit_pixmap_half_alpha_blend_is_exact() {
        // (200, 100, 50) at alpha 128, premultiplied as a layer holds it:
        // over transparent black it lands as it is.
        let src = filled(1, 1, [100, 50, 25, 128]);
        let mut dst = filled(1, 1, CLEAR);
        blit_pixmap(&src, &mut dst, 0, 0, 1.0);
        assert_eq!(get(&dst, 0, 0), [100, 50, 25, 128]);
    }

    #[test]
    fn blit_pixmap_negative_position_clips_to_dst() {
        let src = marked(2, 2);
        let mut dst = filled(4, 4, CLEAR);
        blit_pixmap(&src, &mut dst, -1, -1, 1.0);
        // Only src(1,1) (marker 3) lands on dst(0,0).
        assert_eq!(get(&dst, 0, 0), [3, 0, 0, 255]);
        assert_eq!(get(&dst, 1, 1), CLEAR);
    }

    #[test]
    fn blit_pixmap_fully_offscreen_is_a_noop() {
        let src = filled(2, 2, [1, 2, 3, 255]);
        let mut dst = filled(4, 4, CLEAR);
        blit_pixmap(&src, &mut dst, 100, 100, 1.0);
        blit_pixmap(&src, &mut dst, -100, -100, 1.0);
        assert!(dst.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn blit_pixmap_into_smaller_dst_clips_instead_of_panicking() {
        let src = filled(8, 8, [1, 2, 3, 255]);
        let mut dst = filled(2, 2, CLEAR);
        blit_pixmap(&src, &mut dst, 0, 0, 1.0);
        assert_eq!(get(&dst, 1, 1), [1, 2, 3, 255]);
    }

    #[test]
    fn blit_pixmap_extreme_positions_do_not_panic() {
        // Every source pixel is off-screen, so this must be a no-op — not an
        // `px_x + sx` overflow.
        let src = filled(2, 2, [1, 2, 3, 255]);
        let mut dst = filled(4, 4, CLEAR);
        blit_pixmap(&src, &mut dst, i32::MAX, 0, 1.0);
        blit_pixmap(&src, &mut dst, 0, i32::MAX, 1.0);
        blit_pixmap(&src, &mut dst, i32::MIN, i32::MIN, 1.0);
        assert!(dst.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn blit_pixmap_zero_sized_src_is_a_noop() {
        let src = zero_sized();
        let mut dst = filled(2, 2, WHITE);
        blit_pixmap(&src, &mut dst, 0, 0, 1.0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    // ==================================================================
    // shift_pixbuf (numeric)
    // ==================================================================

    #[test]
    fn shift_pixbuf_zero_delta_is_a_noop() {
        let mut p = marked(3, 3);
        let before = p.data().to_vec();
        shift_pixbuf(&mut p, 0, 0);
        assert_eq!(p.data(), &before[..]);
    }

    #[test]
    fn shift_pixbuf_right_moves_columns_and_clears_the_left() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 1, 0);
        assert_eq!(get(&p, 0, 0), CLEAR, "the exposed column must be cleared");
        assert_eq!(get(&p, 1, 0), [0, 0, 0, 255]);
        assert_eq!(get(&p, 2, 0), [1, 0, 0, 255]);
        assert_eq!(get(&p, 1, 2), [6, 0, 0, 255]);
    }

    #[test]
    fn shift_pixbuf_left_moves_columns_and_clears_the_right() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, -1, 0);
        assert_eq!(get(&p, 0, 0), [1, 0, 0, 255]);
        assert_eq!(get(&p, 1, 0), [2, 0, 0, 255]);
        assert_eq!(get(&p, 2, 0), CLEAR);
        assert_eq!(get(&p, 0, 2), [7, 0, 0, 255]);
    }

    #[test]
    fn shift_pixbuf_down_moves_rows_and_clears_the_top() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 0, 1);
        assert_eq!(get(&p, 0, 0), CLEAR);
        assert_eq!(get(&p, 0, 1), [0, 0, 0, 255]);
        assert_eq!(get(&p, 1, 1), [1, 0, 0, 255]);
        assert_eq!(get(&p, 0, 2), [3, 0, 0, 255]);
    }

    #[test]
    fn shift_pixbuf_up_moves_rows_and_clears_the_bottom() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 0, -1);
        assert_eq!(get(&p, 0, 0), [3, 0, 0, 255]);
        assert_eq!(get(&p, 0, 1), [6, 0, 0, 255]);
        assert_eq!(get(&p, 0, 2), CLEAR);
        assert_eq!(get(&p, 2, 2), CLEAR);
    }

    #[test]
    fn shift_pixbuf_diagonal_composes_both_axes() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 1, 1);
        assert_eq!(get(&p, 1, 1), [0, 0, 0, 255]);
        assert_eq!(get(&p, 2, 2), [4, 0, 0, 255]);
        assert_eq!(get(&p, 0, 0), CLEAR);
        assert_eq!(get(&p, 2, 0), CLEAR);
        assert_eq!(get(&p, 0, 2), CLEAR);
    }

    #[test]
    fn shift_pixbuf_by_exactly_the_size_clears_everything() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 3, 0);
        assert!(p.data().iter().all(|&b| b == 0));

        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 0, -3);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn shift_pixbuf_beyond_the_size_clears_everything() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 100, 100);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn shift_pixbuf_i32_max_clears_everything() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, i32::MAX, i32::MAX);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn shift_pixbuf_i32_min_does_not_panic() {
        // `dx.abs()` on i32::MIN overflows; the buffer is entirely exposed, so
        // the documented outcome is "clear everything".
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, i32::MIN, 0);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn shift_pixbuf_i32_min_dy_does_not_panic() {
        let mut p = marked(3, 3);
        shift_pixbuf(&mut p, 0, i32::MIN);
        assert!(p.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn shift_pixbuf_on_zero_sized_pixmap_does_not_panic() {
        let mut p = zero_sized();
        shift_pixbuf(&mut p, 1, 1);
        assert!(p.data().is_empty());
    }

    #[test]
    fn shift_pixbuf_preserves_the_buffer_length() {
        let mut p = marked(4, 4);
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (3, 3), (-3, -3)] {
            shift_pixbuf(&mut p, dx, dy);
            assert_eq!(p.data().len(), 4 * 4 * 4);
        }
    }

    // ==================================================================
    // blit_buffer (numeric)
    // ==================================================================

    #[test]
    fn blit_buffer_opaque_src_overwrites_dst() {
        let src = vec![10u8, 20, 30, 255, 40, 50, 60, 255];
        let mut dst = filled(4, 1, CLEAR);
        blit_buffer(&mut dst, &src, 2, 1, 1, 0);
        assert_eq!(get(&dst, 0, 0), CLEAR);
        assert_eq!(get(&dst, 1, 0), [10, 20, 30, 255]);
        assert_eq!(get(&dst, 2, 0), [40, 50, 60, 255]);
        assert_eq!(get(&dst, 3, 0), CLEAR);
    }

    #[test]
    fn blit_buffer_transparent_src_is_a_noop() {
        let src = vec![10u8, 20, 30, 0];
        let mut dst = filled(1, 1, WHITE);
        blit_buffer(&mut dst, &src, 1, 1, 0, 0);
        assert_eq!(get(&dst, 0, 0), WHITE);
    }

    #[test]
    fn blit_buffer_premultiplied_half_alpha_blend_is_exact() {
        // src RGB is already premultiplied, so dst = src + dst * (255 - sa) / 255.
        let src = vec![100u8, 50, 25, 128];
        let mut dst = filled(1, 1, CLEAR);
        blit_buffer(&mut dst, &src, 1, 1, 0, 0);
        assert_eq!(get(&dst, 0, 0), [100, 50, 25, 128]);
    }

    #[test]
    fn blit_buffer_premultiplied_blend_saturates_instead_of_wrapping() {
        // src is (illegally) not premultiplied: 255 + white*127/255 would exceed
        // u8 — it must clamp to 255, not wrap to a dark pixel.
        let src = vec![255u8, 255, 255, 128];
        let mut dst = filled(1, 1, WHITE);
        blit_buffer(&mut dst, &src, 1, 1, 0, 0);
        assert_eq!(get(&dst, 0, 0), WHITE);
    }

    #[test]
    fn blit_buffer_negative_offset_clips() {
        let src = vec![1u8, 1, 1, 255, 2, 2, 2, 255, 3, 3, 3, 255, 4, 4, 4, 255];
        let mut dst = filled(2, 2, CLEAR);
        blit_buffer(&mut dst, &src, 2, 2, -1, -1);
        // Only src(1,1) lands on dst(0,0).
        assert_eq!(get(&dst, 0, 0), [4, 4, 4, 255]);
        assert_eq!(get(&dst, 1, 1), CLEAR);
    }

    #[test]
    fn blit_buffer_fully_offscreen_is_a_noop() {
        let src = vec![9u8, 9, 9, 255];
        let mut dst = filled(2, 2, CLEAR);
        blit_buffer(&mut dst, &src, 1, 1, 50, 50);
        blit_buffer(&mut dst, &src, 1, 1, -50, -50);
        assert!(dst.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn blit_buffer_src_shorter_than_its_declared_size_is_skipped_not_panic() {
        // Claims 4x4 but only carries 2 pixels — the bounds guard must skip the rest.
        let src = vec![7u8, 7, 7, 255, 8, 8, 8, 255];
        let mut dst = filled(4, 4, CLEAR);
        blit_buffer(&mut dst, &src, 4, 4, 0, 0);
        assert_eq!(get(&dst, 0, 0), [7, 7, 7, 255]);
        assert_eq!(get(&dst, 1, 0), [8, 8, 8, 255]);
        assert_eq!(get(&dst, 2, 0), CLEAR);
        assert_eq!(get(&dst, 3, 3), CLEAR);
    }

    #[test]
    fn blit_buffer_empty_src_is_a_noop() {
        let mut dst = filled(2, 2, WHITE);
        blit_buffer(&mut dst, &[], 2, 2, 0, 0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn blit_buffer_zero_src_dimensions_are_a_noop() {
        let src = vec![9u8, 9, 9, 255];
        let mut dst = filled(2, 2, WHITE);
        blit_buffer(&mut dst, &src, 0, 0, 0, 0);
        blit_buffer(&mut dst, &src, 0, 1, 0, 0);
        blit_buffer(&mut dst, &src, 1, 0, 0, 0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn blit_buffer_u32_max_src_dimensions_are_a_noop() {
        // `src_w as i32` is -1, so both loops are empty.
        let src = vec![9u8, 9, 9, 255];
        let mut dst = filled(2, 2, WHITE);
        blit_buffer(&mut dst, &src, u32::MAX, u32::MAX, 0, 0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn blit_buffer_extreme_offsets_do_not_panic() {
        let src = vec![9u8; 2 * 2 * 4];
        let mut dst = filled(4, 4, CLEAR);
        blit_buffer(&mut dst, &src, 2, 2, i32::MAX, 0);
        blit_buffer(&mut dst, &src, 2, 2, 0, i32::MAX);
        blit_buffer(&mut dst, &src, 2, 2, i32::MIN, i32::MIN);
        assert!(dst.data().iter().all(|&b| b == 0));
    }

    // ==================================================================
    // snapshot_region / write_region (numeric + round-trip)
    // ==================================================================

    #[test]
    fn snapshot_region_copies_the_requested_box() {
        let p = marked(4, 4);
        let snap = snapshot_region(&p, 1, 1, 2, 2);
        assert_eq!(snap.len(), 2 * 2 * 4);
        assert_eq!(&snap[0..4], &[5, 0, 0, 255]); // (1,1)
        assert_eq!(&snap[4..8], &[6, 0, 0, 255]); // (2,1)
        assert_eq!(&snap[8..12], &[9, 0, 0, 255]); // (1,2)
        assert_eq!(&snap[12..16], &[10, 0, 0, 255]); // (2,2)
    }

    #[test]
    fn snapshot_region_zero_size_is_an_empty_vec() {
        let p = marked(4, 4);
        assert!(snapshot_region(&p, 0, 0, 0, 0).is_empty());
        assert!(snapshot_region(&p, 0, 0, 4, 0).is_empty());
        assert!(snapshot_region(&p, 0, 0, 0, 4).is_empty());
    }

    #[test]
    fn snapshot_region_out_of_bounds_pixels_are_zero_filled() {
        let p = filled(2, 2, WHITE);
        let snap = snapshot_region(&p, 1, 1, 2, 2);
        assert_eq!(snap.len(), 16);
        assert_eq!(&snap[0..4], &WHITE, "only (1,1) is inside the pixmap");
        assert_eq!(&snap[4..8], &CLEAR);
        assert_eq!(&snap[8..12], &CLEAR);
        assert_eq!(&snap[12..16], &CLEAR);
    }

    #[test]
    fn snapshot_region_negative_origin_is_partially_zero_filled() {
        let p = marked(2, 2);
        let snap = snapshot_region(&p, -1, -1, 2, 2);
        assert_eq!(&snap[0..4], &CLEAR);
        assert_eq!(&snap[4..8], &CLEAR);
        assert_eq!(&snap[8..12], &CLEAR);
        assert_eq!(&snap[12..16], &[0, 0, 0, 255], "pixel (0,0) of the source");
    }

    #[test]
    fn snapshot_region_fully_offscreen_is_all_zeroes() {
        let p = filled(4, 4, WHITE);
        let snap = snapshot_region(&p, 100, 100, 2, 2);
        assert!(snap.iter().all(|&b| b == 0));
    }

    #[test]
    fn snapshot_region_extreme_origin_does_not_panic() {
        // Every sampled pixel is off-screen, so the result must be all zeroes —
        // not an `x + px` overflow.
        let p = filled(4, 4, WHITE);
        let snap = snapshot_region(&p, i32::MAX, 0, 2, 2);
        assert!(snap.iter().all(|&b| b == 0));
        let snap = snapshot_region(&p, 0, i32::MAX, 2, 2);
        assert!(snap.iter().all(|&b| b == 0));
        let snap = snapshot_region(&p, i32::MIN, i32::MIN, 2, 2);
        assert!(snap.iter().all(|&b| b == 0));
    }

    #[test]
    fn write_region_overwrites_without_blending() {
        // Unlike blit_buffer, a fully transparent src must still clobber dst.
        let src = vec![0u8; 4];
        let mut dst = filled(2, 2, WHITE);
        write_region(&mut dst, &src, 1, 1, 0, 0);
        assert_eq!(get(&dst, 0, 0), CLEAR, "write_region is a direct copy");
        assert_eq!(get(&dst, 1, 1), WHITE);
    }

    #[test]
    fn write_region_places_pixels_at_the_offset() {
        let src = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
        let mut dst = filled(4, 1, CLEAR);
        write_region(&mut dst, &src, 2, 1, 2, 0);
        assert_eq!(get(&dst, 2, 0), [1, 2, 3, 4]);
        assert_eq!(get(&dst, 3, 0), [5, 6, 7, 8]);
        assert_eq!(get(&dst, 0, 0), CLEAR);
    }

    #[test]
    fn write_region_out_of_bounds_pixels_are_skipped() {
        let src = vec![9u8; 2 * 2 * 4];
        let mut dst = filled(2, 2, CLEAR);
        write_region(&mut dst, &src, 2, 2, 1, 1);
        assert_eq!(get(&dst, 1, 1), [9, 9, 9, 9]);
        assert_eq!(get(&dst, 0, 0), CLEAR);
    }

    #[test]
    fn write_region_negative_coords_clip() {
        let src = vec![1u8, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4];
        let mut dst = filled(2, 2, CLEAR);
        write_region(&mut dst, &src, 2, 2, -1, -1);
        assert_eq!(get(&dst, 0, 0), [4, 4, 4, 4]);
        assert_eq!(get(&dst, 1, 1), CLEAR);
    }

    #[test]
    fn write_region_short_src_is_skipped_not_panic() {
        let src = vec![7u8, 7, 7, 7];
        let mut dst = filled(4, 4, CLEAR);
        write_region(&mut dst, &src, 4, 4, 0, 0);
        assert_eq!(get(&dst, 0, 0), [7, 7, 7, 7]);
        assert_eq!(get(&dst, 1, 0), CLEAR);
    }

    #[test]
    fn write_region_zero_dimensions_are_a_noop() {
        let src = vec![9u8; 16];
        let mut dst = filled(2, 2, WHITE);
        write_region(&mut dst, &src, 0, 0, 0, 0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn write_region_u32_max_dimensions_are_a_noop() {
        let src = vec![9u8; 16];
        let mut dst = filled(2, 2, WHITE);
        write_region(&mut dst, &src, u32::MAX, u32::MAX, 0, 0);
        assert!(dst.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn write_region_extreme_coords_do_not_panic() {
        let src = vec![9u8; 2 * 2 * 4];
        let mut dst = filled(4, 4, CLEAR);
        write_region(&mut dst, &src, 2, 2, i32::MAX, 0);
        write_region(&mut dst, &src, 2, 2, 0, i32::MAX);
        write_region(&mut dst, &src, 2, 2, i32::MIN, i32::MIN);
        assert!(dst.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn snapshot_region_then_write_region_round_trips() {
        let mut p = marked(6, 6);
        let snap = snapshot_region(&p, 1, 1, 3, 3);
        let expected = p.data().to_vec();
        p.fill_rect(1, 1, 3, 3, 0, 0, 0, 0); // destroy the region
        assert_eq!(get(&p, 2, 2), CLEAR);
        write_region(&mut p, &snap, 3, 3, 1, 1); // restore it
        assert_eq!(
            p.data(),
            &expected[..],
            "write_region must invert snapshot_region"
        );
    }

    // ==================================================================
    // agg_fill_path / agg_fill_path_clipped (other + numeric)
    // ==================================================================

    #[test]
    fn agg_fill_path_paints_the_path_interior_only() {
        let mut p = filled(10, 10, WHITE);
        let mut path = rect_path(2.0, 2.0, 6.0, 6.0);
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::NonZero);
        assert_eq!(get(&p, 5, 5), [255, 0, 0, 255], "interior is fully covered");
        assert_eq!(get(&p, 0, 0), WHITE, "outside the path is untouched");
        assert_eq!(get(&p, 9, 9), WHITE);
    }

    #[test]
    fn agg_fill_path_empty_path_paints_nothing() {
        let mut p = filled(8, 8, WHITE);
        let mut path = PathStorage::new();
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::NonZero);
        assert!(p.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn agg_fill_path_on_a_1x1_pixmap_does_not_panic() {
        let mut p = filled(1, 1, WHITE);
        let mut path = rect_path(0.0, 0.0, 1.0, 1.0);
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::NonZero);
        assert_eq!(get(&p, 0, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn agg_fill_path_offscreen_path_paints_nothing() {
        let mut p = filled(8, 8, WHITE);
        let mut path = rect_path(100.0, 100.0, 10.0, 10.0);
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::NonZero);
        assert!(p.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn agg_fill_path_nan_coordinates_do_not_panic() {
        let mut p = filled(8, 8, WHITE);
        let mut path = PathStorage::new();
        path.move_to(f64::NAN, f64::NAN);
        path.line_to(4.0, f64::NAN);
        path.line_to(f64::NAN, 4.0);
        path.close_polygon(0);
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::NonZero);
        assert_eq!(p.data().len(), 8 * 8 * 4, "the buffer must stay intact");
    }

    #[test]
    fn agg_fill_path_huge_coordinates_do_not_panic() {
        let mut p = filled(8, 8, WHITE);
        let mut path = rect_path(-1.0e30, -1.0e30, 2.0e30, 2.0e30);
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::NonZero);
        assert_eq!(p.data().len(), 8 * 8 * 4);
    }

    #[test]
    fn agg_fill_path_infinite_coordinates_do_not_panic() {
        let mut p = filled(8, 8, WHITE);
        let mut path = PathStorage::new();
        path.move_to(f64::NEG_INFINITY, f64::NEG_INFINITY);
        path.line_to(f64::INFINITY, f64::NEG_INFINITY);
        path.line_to(f64::INFINITY, f64::INFINITY);
        path.close_polygon(0);
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::NonZero);
        assert_eq!(p.data().len(), 8 * 8 * 4);
    }

    #[test]
    fn agg_fill_path_clipped_none_clip_equals_unclipped() {
        let mut a = filled(10, 10, WHITE);
        let mut b = filled(10, 10, WHITE);
        let mut pa = rect_path(1.0, 1.0, 5.0, 5.0);
        let mut pb = rect_path(1.0, 1.0, 5.0, 5.0);
        agg_fill_path(&mut a, &mut pa, &red(), FillingRule::NonZero);
        agg_fill_path_clipped(&mut b, &mut pb, &red(), FillingRule::NonZero, None);
        assert_eq!(a.data(), b.data());
    }

    #[test]
    fn agg_fill_path_clipped_restricts_output_to_the_clip_box() {
        let mut p = filled(10, 10, WHITE);
        let mut path = rect_path(0.0, 0.0, 10.0, 10.0); // the whole canvas
        let clip = AzRect::from_xywh(2.0, 2.0, 3.0, 3.0).expect("valid");
        agg_fill_path_clipped(&mut p, &mut path, &red(), FillingRule::NonZero, Some(clip));
        assert_eq!(get(&p, 3, 3), [255, 0, 0, 255], "inside the clip");
        assert_eq!(get(&p, 6, 6), WHITE, "outside the clip");
        assert_eq!(get(&p, 0, 0), WHITE);
    }

    #[test]
    fn agg_fill_path_clipped_offscreen_clip_paints_nothing() {
        let mut p = filled(10, 10, WHITE);
        let mut path = rect_path(0.0, 0.0, 10.0, 10.0);
        let clip = AzRect::from_xywh(100.0, 100.0, 5.0, 5.0).expect("valid");
        agg_fill_path_clipped(&mut p, &mut path, &red(), FillingRule::NonZero, Some(clip));
        assert!(
            p.data().iter().all(|&b| b == 255),
            "a clip box outside the buffer must reject everything"
        );
    }

    #[test]
    fn agg_fill_path_clipped_empty_clip_paints_nothing() {
        // `intersect_clips` returns a zero-area rect for non-overlapping nested
        // clips, and documents that it must clip EVERYTHING. Nothing may leak.
        let outer = AzRect::from_xywh(0.0, 0.0, 4.0, 4.0).expect("valid");
        let inner = AzRect::from_xywh(10.0, 10.0, 4.0, 4.0).expect("valid");
        let empty = intersect_clips(Some(outer), Some(inner)).expect("stays Some");
        assert!(approx(empty.width, 0.0) && approx(empty.height, 0.0));

        let mut p = filled(20, 20, WHITE);
        let mut path = rect_path(0.0, 0.0, 20.0, 20.0);
        agg_fill_path_clipped(&mut p, &mut path, &red(), FillingRule::NonZero, Some(empty));
        let painted = painted_count(&p);
        assert_eq!(
            painted, 0,
            "an empty clip leaked {painted} painted pixel(s)"
        );
    }

    /// The coverage of a rounded box that reaches past the pixmap's edge, from
    /// the harness of `an_incremental_cpu_frame_matches_a_full_redraw`: seed
    /// 104 at 2x, a 118 x 47 box with 15 px corners moved by a translate
    /// (213, 101), its right edge 22 device px past a 640 px window. The cut
    /// of the geometry at the window's edge (the rasterizer rounds the cut)
    /// moved the coverage of the pixel at (637, 295), on the corner's arc, by
    /// a level against the same box in a pixmap wide enough to hold it - the
    /// pixel the layered compositor, whose group layer is wider than the
    /// window, paints.
    fn rounded_box_past_an_edge(pixmap_width: u32) -> AzulPixmap {
        use agg_rust::rounded_rect::RoundedRect;
        let mut rr = RoundedRect::default_new();
        rr.rect(426.0, 202.0, 426.0 + 236.0, 202.0 + 94.0);
        rr.radius_all(30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0);
        rr.normalize_radius();
        rr.set_approximation_scale(2.0);
        let mut path = PathStorage::new();
        path.concat_path(&mut rr, 0);
        // Opaque black over nothing: the alpha channel IS the coverage.
        let mut p = filled(pixmap_width, 400, [0, 0, 0, 0]);
        agg_fill_path_clipped(
            &mut p,
            &mut path,
            &Rgba8::new(0, 0, 0, 255),
            FillingRule::NonZero,
            None,
        );
        p
    }

    #[test]
    fn a_rounded_box_past_the_pixmaps_edge_has_the_coverage_it_has_in_a_wider_pixmap() {
        let narrow = rounded_box_past_an_edge(640);
        let wide = rounded_box_past_an_edge(700);
        let different: Vec<(u32, u32, u8, u8)> = (0..400)
            .flat_map(|y| (0..640).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                let (n, w) = (get(&narrow, x, y)[3], get(&wide, x, y)[3]);
                (n != w).then_some((x, y, n, w))
            })
            .collect();
        assert!(
            different.is_empty(),
            "the pixels (x, y, coverage cut at the edge, coverage in a wider pixmap) \
             differ: {different:?}"
        );
        // The pixel is a real anti-aliased one, not an empty one agreeing by accident.
        let arc = get(&narrow, 637, 295)[3];
        assert!(arc > 0 && arc < 255, "the arc's pixel has partial coverage, got {arc}");
    }

    /// A rounded box filled under a clip has, inside the clip, the pixels it has
    /// filled under none: the pass that repaints a damage rect gives what the
    /// full repaint gives there. The clip's left edge is walked across the
    /// corner arcs of boxes of every radius, so the cut of the geometry (which
    /// lies `GEOMETRY_MARGIN` beyond the clip) crosses a segment of the arc
    /// somewhere in the grid. With the 2 px margin the cut first had, a corner
    /// segment (4 px for a 30 px radius at 2x) reached the visible pixels.
    #[test]
    fn a_rounded_box_filled_under_a_clip_has_inside_it_the_pixels_it_has_under_none() {
        use agg_rust::rounded_rect::RoundedRect;
        fn fill(radius: f64, clip: Option<AzRect>) -> AzulPixmap {
            let mut rr = RoundedRect::default_new();
            rr.rect(100.0, 60.0, 340.0, 180.0);
            rr.radius_all(radius, radius, radius, radius, radius, radius, radius, radius);
            rr.normalize_radius();
            rr.set_approximation_scale(2.0);
            let mut path = PathStorage::new();
            path.concat_path(&mut rr, 0);
            let mut p = filled(400, 240, [0, 0, 0, 0]);
            agg_fill_path_clipped(
                &mut p,
                &mut path,
                &Rgba8::new(0, 0, 0, 255),
                FillingRule::NonZero,
                clip,
            );
            p
        }
        let mut different = Vec::new();
        for radius in [12.0, 20.0, 30.0, 45.0, 60.0] {
            let unclipped = fill(radius, None);
            for left in (96..=170).step_by(2) {
                let clip = AzRect::from_xywh(f64::from(left) as f32, 40.0, 150.0, 160.0)
                    .expect("valid");
                let clipped = fill(radius, Some(clip));
                for y in 40..200 {
                    for x in left..left + 150 {
                        let (c, u) = (get(&clipped, x, y)[3], get(&unclipped, x, y)[3]);
                        if c != u {
                            different.push((radius, left, x, y, c, u));
                        }
                    }
                }
            }
        }
        assert!(
            different.is_empty(),
            "(radius, clip left, x, y, coverage under the clip, coverage under none) differ: \
             {:?} ({} in all)",
            &different[..different.len().min(8)],
            different.len()
        );
    }

    #[test]
    fn agg_fill_path_evenodd_leaves_the_hole_of_a_donut_unpainted() {
        let mut p = filled(12, 12, WHITE);
        let mut path = PathStorage::new();
        // outer ring
        path.move_to(1.0, 1.0);
        path.line_to(11.0, 1.0);
        path.line_to(11.0, 11.0);
        path.line_to(1.0, 11.0);
        path.close_polygon(0);
        // inner ring (same winding — only EvenOdd punches a hole)
        path.move_to(4.0, 4.0);
        path.line_to(8.0, 4.0);
        path.line_to(8.0, 8.0);
        path.line_to(4.0, 8.0);
        path.close_polygon(0);
        agg_fill_path(&mut p, &mut path, &red(), FillingRule::EvenOdd);
        assert_eq!(get(&p, 2, 2), [255, 0, 0, 255], "the ring is painted");
        assert_eq!(get(&p, 6, 6), WHITE, "the hole is not");
    }

    // ==================================================================
    // agg_fill_transformed_path / _clipped (other + numeric)
    // ==================================================================

    #[test]
    fn agg_fill_transformed_path_identity_matches_the_untransformed_fill() {
        let mut a = filled(10, 10, WHITE);
        let mut b = filled(10, 10, WHITE);
        let mut pa = rect_path(2.0, 2.0, 4.0, 4.0);
        let mut pb = rect_path(2.0, 2.0, 4.0, 4.0);
        agg_fill_path(&mut a, &mut pa, &red(), FillingRule::NonZero);
        agg_fill_transformed_path(
            &mut b,
            &mut pb,
            &red(),
            FillingRule::NonZero,
            &TransAffine::new(),
        );
        assert_eq!(a.data(), b.data(), "an identity transform must be a no-op");
    }

    #[test]
    fn agg_fill_transformed_path_translation_moves_the_output() {
        let mut p = filled(12, 12, WHITE);
        let mut path = rect_path(0.0, 0.0, 3.0, 3.0);
        let t = TransAffine::new_translation(6.0, 0.0);
        agg_fill_transformed_path(&mut p, &mut path, &red(), FillingRule::NonZero, &t);
        assert_eq!(get(&p, 7, 1), [255, 0, 0, 255], "moved right by 6");
        assert_eq!(get(&p, 1, 1), WHITE, "the original position is empty");
    }

    #[test]
    fn agg_fill_transformed_path_zero_scale_does_not_panic() {
        let mut p = filled(8, 8, WHITE);
        let mut path = rect_path(1.0, 1.0, 4.0, 4.0);
        let t = TransAffine::new_scaling(0.0, 0.0);
        agg_fill_transformed_path(&mut p, &mut path, &red(), FillingRule::NonZero, &t);
        assert!(
            p.data().iter().all(|&b| b == 255),
            "a degenerate transform collapses the path to a point"
        );
    }

    #[test]
    fn agg_fill_transformed_path_nan_transform_does_not_panic() {
        let mut p = filled(8, 8, WHITE);
        let mut path = rect_path(1.0, 1.0, 4.0, 4.0);
        let t = TransAffine::new_scaling(f64::NAN, 1.0);
        agg_fill_transformed_path(&mut p, &mut path, &red(), FillingRule::NonZero, &t);
        assert_eq!(p.data().len(), 8 * 8 * 4);
    }

    #[test]
    fn agg_fill_transformed_path_clipped_applies_the_clip_after_the_transform() {
        let mut p = filled(12, 12, WHITE);
        let mut path = rect_path(0.0, 0.0, 3.0, 3.0);
        let t = TransAffine::new_translation(6.0, 0.0);
        // The clip box covers the ORIGINAL position, not the transformed one.
        let clip = AzRect::from_xywh(0.0, 0.0, 3.0, 3.0).expect("valid");
        agg_fill_transformed_path_clipped(
            &mut p,
            &mut path,
            &red(),
            FillingRule::NonZero,
            &t,
            Some(clip),
        );
        assert!(
            p.data().iter().all(|&b| b == 255),
            "the translated path lies outside the clip box"
        );
    }

    #[test]
    fn agg_fill_transformed_path_clipped_empty_clip_paints_nothing() {
        let outer = AzRect::from_xywh(0.0, 0.0, 4.0, 4.0).expect("valid");
        let inner = AzRect::from_xywh(10.0, 10.0, 4.0, 4.0).expect("valid");
        let empty = intersect_clips(Some(outer), Some(inner)).expect("stays Some");

        let mut p = filled(20, 20, WHITE);
        let mut path = rect_path(0.0, 0.0, 20.0, 20.0);
        agg_fill_transformed_path_clipped(
            &mut p,
            &mut path,
            &red(),
            FillingRule::NonZero,
            &TransAffine::new(),
            Some(empty),
        );
        assert!(
            p.data().iter().all(|&b| b == 255),
            "an empty clip must clip everything, even on the identity fast path"
        );
    }

    // ==================================================================
    // agg_fill_gradient / agg_fill_gradient_clipped (numeric)
    // ==================================================================

    #[test]
    fn agg_fill_gradient_paints_the_path() {
        let mut p = filled(10, 10, WHITE);
        let mut path = rect_path(0.0, 0.0, 10.0, 10.0);
        let lut = two_stop_lut();
        agg_fill_gradient(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new(),
            0.0,
            10.0,
        );
        assert_ne!(get(&p, 5, 5), WHITE, "the gradient must paint something");
        assert_eq!(get(&p, 5, 5)[3], 255, "opaque stops produce opaque pixels");
    }

    #[test]
    fn agg_fill_gradient_empty_path_paints_nothing() {
        let mut p = filled(8, 8, WHITE);
        let mut path = PathStorage::new();
        let lut = two_stop_lut();
        agg_fill_gradient(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new(),
            0.0,
            8.0,
        );
        assert!(p.data().iter().all(|&b| b == 255));
    }

    #[test]
    fn agg_fill_gradient_zero_length_d1_eq_d2_does_not_panic() {
        // d2 - d1 == 0 must not divide by zero.
        let mut p = filled(8, 8, WHITE);
        let mut path = rect_path(0.0, 0.0, 8.0, 8.0);
        let lut = two_stop_lut();
        agg_fill_gradient_clipped(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new(),
            5.0,
            5.0,
            None,
        );
        assert_eq!(p.data().len(), 8 * 8 * 4);
    }

    #[test]
    fn agg_fill_gradient_reversed_d2_lt_d1_does_not_panic() {
        let mut p = filled(8, 8, WHITE);
        let mut path = rect_path(0.0, 0.0, 8.0, 8.0);
        let lut = two_stop_lut();
        agg_fill_gradient_clipped(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new(),
            8.0,
            0.0,
            None,
        );
        assert_eq!(p.data().len(), 8 * 8 * 4);
    }

    #[test]
    fn agg_fill_gradient_nan_and_inf_distances_do_not_panic() {
        let lut = two_stop_lut();
        for (d1, d2) in [
            (f64::NAN, f64::NAN),
            (0.0, f64::NAN),
            (f64::NEG_INFINITY, f64::INFINITY),
            (0.0, f64::MAX),
            (f64::MIN, f64::MAX),
        ] {
            let mut p = filled(8, 8, WHITE);
            let mut path = rect_path(0.0, 0.0, 8.0, 8.0);
            agg_fill_gradient_clipped(
                &mut p,
                &mut path,
                &lut,
                GradientX,
                TransAffine::new(),
                d1,
                d2,
                None,
            );
            assert_eq!(p.data().len(), 8 * 8 * 4, "d1={d1}, d2={d2}");
        }
    }

    #[test]
    fn agg_fill_gradient_nan_transform_does_not_panic() {
        let mut p = filled(8, 8, WHITE);
        let mut path = rect_path(0.0, 0.0, 8.0, 8.0);
        let lut = two_stop_lut();
        agg_fill_gradient_clipped(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new_scaling(f64::NAN, f64::NAN),
            0.0,
            8.0,
            None,
        );
        assert_eq!(p.data().len(), 8 * 8 * 4);
    }

    #[test]
    fn agg_fill_gradient_clipped_restricts_output_to_the_clip_box() {
        let mut p = filled(10, 10, WHITE);
        let mut path = rect_path(0.0, 0.0, 10.0, 10.0);
        let lut = two_stop_lut();
        let clip = AzRect::from_xywh(0.0, 0.0, 3.0, 3.0).expect("valid");
        agg_fill_gradient_clipped(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new(),
            0.0,
            10.0,
            Some(clip),
        );
        assert_ne!(get(&p, 1, 1), WHITE, "inside the clip");
        assert_eq!(get(&p, 8, 8), WHITE, "outside the clip");
    }

    #[test]
    fn agg_fill_gradient_clipped_empty_clip_paints_nothing() {
        let outer = AzRect::from_xywh(0.0, 0.0, 4.0, 4.0).expect("valid");
        let inner = AzRect::from_xywh(10.0, 10.0, 4.0, 4.0).expect("valid");
        let empty = intersect_clips(Some(outer), Some(inner)).expect("stays Some");

        let mut p = filled(20, 20, WHITE);
        let mut path = rect_path(0.0, 0.0, 20.0, 20.0);
        let lut = two_stop_lut();
        agg_fill_gradient_clipped(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new(),
            0.0,
            20.0,
            Some(empty),
        );
        let painted = painted_count(&p);
        assert_eq!(
            painted, 0,
            "an empty clip leaked {painted} painted pixel(s)"
        );
    }

    #[test]
    fn agg_fill_gradient_on_a_1x1_pixmap_does_not_panic() {
        let mut p = filled(1, 1, WHITE);
        let mut path = rect_path(0.0, 0.0, 1.0, 1.0);
        let lut = two_stop_lut();
        agg_fill_gradient(
            &mut p,
            &mut path,
            &lut,
            GradientX,
            TransAffine::new(),
            0.0,
            1.0,
        );
        assert_eq!(p.data().len(), 4);
    }
}

#[cfg(test)]
mod pixbuf_tests {
    use super::*;

    #[test]
    fn external_pixmap_reads_and_writes_the_callers_memory_and_never_frees_it() {
        let mut backing = vec![7u8; 4 * 2 * 4];
        let ptr = backing.as_mut_ptr();
        {
            let mut p = unsafe { AzulPixmap::from_external(ptr, 4, 2) }.unwrap();
            assert!(p.is_external());
            assert_eq!(p.data.len(), 32);
            assert!(p.data.iter().all(|&b| b == 7), "reads the caller's bytes");
            p.data[0] = 42;
            // Clone SNAPSHOTS to owned — must not alias the backing.
            let mut c = AzulPixmap {
                data: p.data.clone(),
                width: p.width,
                height: p.height,
            };
            assert!(!c.is_external());
            c.data[1] = 99;
            assert_ne!(backing[1], 99, "clone must not write through");
        } // drop of the borrowed pixmap must NOT free `backing`
        assert_eq!(backing[0], 42, "writes went to the caller's memory");
        assert_eq!(backing[1], 7);
        drop(backing); // and the Vec is still validly ours to free
    }

    #[test]
    fn into_vec_copies_out_of_borrowed_storage() {
        let mut backing = vec![3u8; 16];
        let p = unsafe { AzulPixmap::from_external(backing.as_mut_ptr(), 2, 2) }.unwrap();
        let v = p.data.into_vec();
        assert_eq!(v, vec![3u8; 16]);
        backing[0] = 9; // backing untouched and still alive
        assert_eq!(v[0], 3);
    }

    #[test]
    fn from_external_rejects_null_and_zero_dims() {
        assert!(unsafe { AzulPixmap::from_external(core::ptr::null_mut(), 4, 4) }.is_none());
        let mut b = [0u8; 16];
        assert!(unsafe { AzulPixmap::from_external(b.as_mut_ptr(), 0, 2) }.is_none());
        assert!(unsafe { AzulPixmap::from_external(b.as_mut_ptr(), 2, 0) }.is_none());
    }
}

/// Guards of the 2026-11-21 audit, area A1.
#[cfg(test)]
mod audit_a1_tests {
    use super::*;

    /// A1-14 (A11-20): a blit counts the pixels that land, not the region it was asked for.
    /// A 10 x 4 buffer blitted at (-3, 2) onto a 20 x 5 target lands 7 columns (3 are left of
    /// it) and 3 rows (the fourth is below it): 21 px, not 40. The same for a kept halo.
    /// Mutation: counting `w * h` gives 40; a span of `limit - at` without the `len` cut, 23 x 3.
    #[test]
    fn a_blit_counts_the_pixels_that_land() {
        assert_eq!((span_on_target(10, -3, 100), span_on_target(10, 95, 100)), (7, 5));
        assert_eq!((span_on_target(10, 0, 100), span_on_target(10, 100, 100), span_on_target(10, -10, 100)), (10, 0, 0));
        assert_eq!(span_on_target(0, 5, 100), 0);
        let mut target = AzulPixmap::new_transparent(20, 5).expect("a target");
        let buffer = vec![255u8; 10 * 4 * 4];
        assert_eq!(blit_buffer_sub(&mut target, &buffer, 10, 4, 0, 0, 10, 4, -3, 2), 7 * 3);
        let coverage = vec![255u8; 10 * 4];
        let white = azul_css::props::basic::ColorU { r: 255, g: 255, b: 255, a: 255 };
        let mut tint = TintTable::default();
        assert_eq!(
            blit_tinted_coverage(&mut target, &mut tint, &coverage, 10, 0, 0, 10, 4, -3, 2, white),
            7 * 3
        );
        // A region that asks for more than the source holds counts what the source holds.
        assert_eq!(blit_buffer_sub(&mut target, &buffer, 10, 4, 6, 0, 10, 4, 0, 0), 4 * 4);
    }


    // The per-pixel loops the row blits replaced (A1-57), on plain buffers.

    fn old_blit_sub(
        dst: &mut [u8],
        (dw, dh): (i32, i32),
        src: &[u8],
        (src_w, src_h): (u32, u32),
        (sx, sy, w, h): (u32, u32, u32, u32),
        (dx, dy): (i32, i32),
    ) {
        let x_end = sx.saturating_add(w).min(src_w);
        let y_end = sy.saturating_add(h).min(src_h);
        for py in sy..y_end {
            let ty = dy.saturating_add((py - sy) as i32);
            if ty < 0 || ty >= dh {
                continue;
            }
            for px in sx..x_end {
                let tx = dx.saturating_add((px - sx) as i32);
                if tx < 0 || tx >= dw {
                    continue;
                }
                let si = ((py * src_w + px) * 4) as usize;
                let di = ((ty * dw + tx) * 4) as usize;
                if si + 3 >= src.len() || di + 3 >= dst.len() {
                    continue;
                }
                let sa = u32::from(src[si + 3]);
                if sa == 0 {
                    continue;
                }
                if sa == 255 {
                    dst[di..di + 4].copy_from_slice(&[src[si], src[si + 1], src[si + 2], 255]);
                } else {
                    let inv = 255 - sa;
                    for c in 0..3 {
                        dst[di + c] = (u32::from(src[si + c]) + u32::from(dst[di + c]) * inv / 255).min(255) as u8;
                    }
                    dst[di + 3] = (sa + u32::from(dst[di + 3]) * inv / 255).min(255) as u8;
                }
            }
        }
    }

    fn old_blit_tinted(
        dst: &mut [u8],
        (dw, dh): (i32, i32),
        coverage: &[u8],
        cov_w: u32,
        (sx, sy, w, h): (u32, u32, u32, u32),
        (dx, dy): (i32, i32),
        color: [u8; 4],
    ) {
        let cov_h = (coverage.len() as u32).checked_div(cov_w).unwrap_or(0);
        let x_end = sx.saturating_add(w).min(cov_w);
        let y_end = sy.saturating_add(h).min(cov_h);
        let [cr, cg, cb, ca] = color.map(u32::from);
        for py in sy..y_end {
            let ty = dy.saturating_add((py - sy) as i32);
            if ty < 0 || ty >= dh {
                continue;
            }
            for px in sx..x_end {
                let cov = u32::from(coverage[(py * cov_w + px) as usize]);
                let tx = dx.saturating_add((px - sx) as i32);
                if cov == 0 || tx < 0 || tx >= dw {
                    continue;
                }
                let sa = (cov * ca + 127) / 255;
                let di = ((ty * dw + tx) * 4) as usize;
                if sa == 0 || di + 3 >= dst.len() {
                    continue;
                }
                let source = [(cr * sa + 127) / 255, (cg * sa + 127) / 255, (cb * sa + 127) / 255, sa];
                for c in 0..4 {
                    dst[di + c] = if sa == 255 {
                        if c == 3 { 255 } else { source[c] as u8 }
                    } else {
                        (source[c] + u32::from(dst[di + c]) * (255 - sa) / 255).min(255) as u8
                    };
                }
            }
        }
    }

    fn old_snapshot(data: &[u8], (pw, ph): (i32, i32), (x, y): (i32, i32), (w, h): (u32, u32)) -> Vec<u8> {
        let mut snap = vec![0_u8; (w * h * 4) as usize];
        for py in 0..h as i32 {
            for px in 0..w as i32 {
                let (sx, sy) = (x.saturating_add(px), y.saturating_add(py));
                if sx < 0 || sx >= pw || sy < 0 || sy >= ph {
                    continue;
                }
                let si = ((sy * pw + sx) * 4) as usize;
                let di = ((py as u32 * w + px as u32) * 4) as usize;
                if si + 3 < data.len() && di + 3 < snap.len() {
                    snap[di..di + 4].copy_from_slice(&data[si..si + 4]);
                }
            }
        }
        snap
    }

    fn old_write(dst: &mut [u8], (dw, dh): (i32, i32), src: &[u8], (w, h): (u32, u32), (x, y): (i32, i32)) {
        for py in 0..h as i32 {
            for px in 0..w as i32 {
                let (dx, dy) = (x.saturating_add(px), y.saturating_add(py));
                if dx < 0 || dx >= dw || dy < 0 || dy >= dh {
                    continue;
                }
                let si = ((py as u32 * w + px as u32) * 4) as usize;
                let di = ((dy * dw + dx) * 4) as usize;
                if si + 3 < src.len() && di + 3 < dst.len() {
                    dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
        }
    }

    /// A 9 x 7 target with a byte pattern (every alpha level among them).
    fn patterned_target() -> AzulPixmap {
        let mut target = AzulPixmap::new(9, 7).expect("a pixmap");
        for (i, b) in target.data_mut().iter_mut().enumerate() {
            *b = (i * 29 % 253) as u8;
        }
        target
    }

    /// A1-57: the buffer blits and the region copies walk the pixels that land, row by row
    /// through one slice of each buffer. The same bytes as the per-pixel loops they replace
    /// (above), for a 6 x 5 source with empty, translucent and opaque pixels at every kind of
    /// place around a 9 x 7 target - inside, across each edge, outside - and for regions of
    /// the source that start anywhere, past its end too; a source buffer shorter than its
    /// size says is read as far as it goes.
    /// Mutation: `cols.0` left out of a row's start shifts every row cut at the left edge;
    /// `whole_pixels` without the division copies a partial pixel (a panic at the end).
    #[test]
    fn the_row_blits_are_the_per_pixel_blits() {
        let (src_w, src_h) = (6_u32, 5_u32);
        let mut src = Vec::new();
        let mut coverage = Vec::new();
        for i in 0..src_w * src_h {
            let a = [0_u8, 255, 90, 255, 1, 254, 200][(i % 7) as usize];
            let premultiplied = |v: u32| (v % 256 * u32::from(a) / 255) as u8;
            src.extend_from_slice(&[premultiplied(i * 11), premultiplied(i * 23), premultiplied(i * 37), a]);
            coverage.push(a);
        }
        let short = &src[..src.len() - 6];
        let regions = [(0, 0, 6, 5), (2, 1, 3, 2), (4, 3, 9, 9), (6, 0, 1, 1), (0, 0, 0, 3), (5, 4, 1, 1)];
        let tints = [[200, 100, 50, 255], [255, 255, 255, 128], [200, 100, 50, 255], [0, 0, 0, 0]];
        // One table for every blit, as a painting thread keeps one: a colour that is not the last
        // one's makes it work the new table out.
        let mut table = TintTable::default();
        let mut checked = 0;
        for dx in [-7, -2, 0, 4, 8, 9] {
            for dy in [-6, -1, 0, 3, 6, 7] {
                for region in regions {
                    for source in [src.as_slice(), short] {
                        let mut new = patterned_target();
                        let mut old = patterned_target().data().to_vec();
                        blit_buffer_sub(&mut new, source, src_w, src_h, region.0, region.1, region.2, region.3, dx, dy);
                        old_blit_sub(&mut old, (9, 7), source, (src_w, src_h), region, (dx, dy));
                        assert!(new.data() == old.as_slice(), "blit_buffer_sub {region:?} at ({dx}, {dy})");
                    }
                    for tint in tints {
                        let mut new = patterned_target();
                        let mut old = patterned_target().data().to_vec();
                        let color = azul_css::props::basic::ColorU { r: tint[0], g: tint[1], b: tint[2], a: tint[3] };
                        blit_tinted_coverage(&mut new, &mut table, &coverage, src_w, region.0, region.1, region.2, region.3, dx, dy, color);
                        old_blit_tinted(&mut old, (9, 7), &coverage, src_w, region, (dx, dy), tint);
                        assert!(new.data() == old.as_slice(), "blit_tinted_coverage {region:?} at ({dx}, {dy}) in {tint:?}");
                    }
                    let (w, h) = (region.2.min(8), region.3.min(8));
                    let target = patterned_target();
                    assert!(
                        snapshot_region(&target, dx, dy, w, h) == old_snapshot(target.data(), (9, 7), (dx, dy), (w, h)),
                        "snapshot_region {w} x {h} at ({dx}, {dy})"
                    );
                    let patch: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 256) as u8).collect();
                    let mut new = patterned_target();
                    let mut old = patterned_target().data().to_vec();
                    write_region(&mut new, &patch, w, h, dx, dy);
                    old_write(&mut old, (9, 7), &patch, (w, h), (dx, dy));
                    assert!(new.data() == old.as_slice(), "write_region {w} x {h} at ({dx}, {dy})");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 6 * 6 * 6);
    }


    /// A1-55: a layer blit walks the pixels that land inside the target and the clip, row by
    /// row. The same bytes as the loop over every pixel of the layer it replaces (here, on
    /// plain buffers, with `blend_over` at an opacity of 0.5 = 127), for a 6 x 5 layer at every kind
    /// of place around a 9 x 7 target under no clip, a clip inside it, one that reaches past
    /// it and an empty one; and `copy_pixmap_clipped` copies exactly those pixels.
    /// Mutation: the clip's near edge left out of `landing_between` paints left of the clip.
    #[test]
    fn a_layer_blit_over_what_lands_is_the_blit_over_every_pixel() {
        let mut layer = AzulPixmap::new(6, 5).expect("a layer");
        for (i, px) in layer.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let a = [0_u8, 255, 90, 255, 1, 254, 200][i % 7];
            let premultiplied = |v: usize| (v % 256 * usize::from(a) / 255) as u8;
            px.copy_from_slice(&[premultiplied(i * 11), premultiplied(i * 23), premultiplied(i * 37), a]);
        }
        let old = |dst: &mut [u8], (px_x, px_y): (i32, i32), clip: Option<(i32, i32, i32, i32)>, copy: bool| {
            for sy in 0..5_i32 {
                for sx in 0..6_i32 {
                    let (dx, dy) = (px_x.saturating_add(sx), px_y.saturating_add(sy));
                    if !(0..9).contains(&dx) || !(0..7).contains(&dy) {
                        continue;
                    }
                    if clip.is_some_and(|(cx0, cy0, cx1, cy1)| dx < cx0 || dx >= cx1 || dy < cy0 || dy >= cy1) {
                        continue;
                    }
                    let (si, di) = (((sy * 6 + sx) * 4) as usize, ((dy * 9 + dx) * 4) as usize);
                    let s = &layer.data()[si..si + 4];
                    if copy {
                        dst[di..di + 4].copy_from_slice(s);
                    } else {
                        blend_over(&mut dst[di..di + 4], [s[0], s[1], s[2], s[3]], 127);
                    }
                }
            }
        };
        let clips = [None, Some((2, 1, 7, 5)), Some((-4, -4, 40, 40)), Some((5, 5, 5, 9)), Some((8, 0, 3, 7))];
        for px_x in [-7, -2, 0, 4, 8, 9] {
            for px_y in [-6, -1, 0, 3, 6, 7] {
                for clip in clips {
                    let mut new = patterned_target();
                    let mut want = patterned_target().data().to_vec();
                    blit_pixmap_clipped(&layer, &mut new, px_x, px_y, 0.5, clip);
                    old(&mut want, (px_x, px_y), clip, false);
                    assert!(new.data() == want.as_slice(), "blended at ({px_x}, {px_y}) under {clip:?}");
                    let mut new = patterned_target();
                    let mut want = patterned_target().data().to_vec();
                    copy_pixmap_clipped(&layer, &mut new, px_x, px_y, clip);
                    old(&mut want, (px_x, px_y), clip, true);
                    assert!(new.data() == want.as_slice(), "copied at ({px_x}, {px_y}) under {clip:?}");
                }
            }
        }
    }

    /// A1-56: a resized pixmap holds the old pixels where the two sizes overlap and the fill
    /// colour everywhere else, each byte written once. A 5 x 4 pixmap of numbered pixels made
    /// larger, smaller, wider and lower, narrower and higher: pixel (x, y) is the old one
    /// where x < 5 and y < 4, else the colour; growing does the same and refuses to shrink.
    /// Mutation: the fill from byte 0 of every row writes over the kept pixels.
    #[test]
    fn a_resized_pixmap_keeps_what_overlaps_and_fills_the_rest() {
        let numbered = || {
            let mut pm = AzulPixmap::new(5, 4).expect("a pixmap");
            for (i, px) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px.copy_from_slice(&[i as u8, 100, 200, 255]);
            }
            pm
        };
        let check = |pm: &AzulPixmap, fill: [u8; 4], what: &str| {
            for y in 0..pm.height() {
                for x in 0..pm.width() {
                    let at = ((y * pm.width() + x) * 4) as usize;
                    let want = if x < 5 && y < 4 { [(y * 5 + x) as u8, 100, 200, 255] } else { fill };
                    assert_eq!(&pm.data()[at..at + 4], &want[..], "{what}: pixel ({x}, {y})");
                }
            }
        };
        for (w, h) in [(8, 6), (3, 2), (8, 2), (3, 6), (5, 4), (5, 9)] {
            for fill in [[9, 8, 7, 255], [0, 0, 0, 0]] {
                let mut pm = numbered();
                pm.resize_reuse(w, h, fill[0], fill[1], fill[2], fill[3]);
                assert_eq!((pm.width(), pm.height(), pm.data().len()), (w, h, (w * h * 4) as usize));
                check(&pm, fill, "resize_reuse");
                let mut pm = numbered();
                let grown = pm.resize_grow_only(w, h, fill[0], fill[1], fill[2], fill[3]);
                if w >= 5 && h >= 4 {
                    assert!(grown.is_some());
                    assert_eq!((pm.width(), pm.height()), (w, h));
                    check(&pm, fill, "resize_grow_only");
                } else {
                    assert!(grown.is_none(), "a pixmap does not shrink by growing");
                    assert_eq!((pm.width(), pm.height()), (5, 4));
                }
            }
        }
    }
}
