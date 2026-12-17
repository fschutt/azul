//! Span fills that color only the pixels a pass writes.
//!
//! The rasterizer sweeps a shape's cells inside the whole pixmap, whatever the pixel clip of the
//! pass is ([`super::pixmap`]'s `geometry_clip_box`: a cut at the pass's clip would move the edge
//! pixels inside it). AGG's `render_scanlines_aa` then asks the span generator for the color of
//! every pixel of every span and lets the renderer drop the ones outside the clip. A gradient
//! across a window under a damage rect of 18 by 36 px colored four million pixels to keep six
//! hundred of them: 58 ms a gradient in a debug build, seven gradients behind each of the 26
//! rects of one frame of a ticking monitor, ten seconds a frame.
//!
//! [`render_scanlines_in_clip`] sweeps only the rows of the clip and asks for only the part of
//! each span that lies in it. What it colors is what the plain loop colored there, to the bit:
//! a span's colors do not depend on how much of it is asked for ([`SpansOfPart`]).

use agg_rust::{
    basics::iround,
    color::Rgba8,
    dda_line::Dda2LineInterpolator,
    gradient_lut::{ColorFunction, GradientLut},
    pixfmt_rgba::PixelFormat,
    rasterizer_scanline_aa::{RasterizerScanlineAa, Scanline},
    renderer_base::RendererBase,
    renderer_scanline::SpanGenerator,
    scanline_u::ScanlineU8,
    span_allocator::SpanAllocator,
    span_gradient::{GradientFunction, GRADIENT_SUBPIXEL_SCALE, GRADIENT_SUBPIXEL_SHIFT},
    span_interpolator_linear::{SUBPIXEL_SCALE, SUBPIXEL_SHIFT},
    trans_affine::TransAffine,
};

/// A source of span colors that can give a part of a span without the rest.
pub(crate) trait SpansOfPart {
    /// The pixel type the spans are made of.
    type Color;

    /// Called once before the first span.
    fn prepare(&mut self) {}

    /// Fill `out` with the colors of the pixels `skip .. skip + out.len()` of the span that
    /// starts at `(x, y)` and is `len` pixels long. They are the colors those pixels have when
    /// the whole span is asked for.
    fn colors(&mut self, out: &mut [Self::Color], x: i32, y: i32, len: u32, skip: u32);
}

/// A span generator whose color of a pixel is a function of the pixel alone (its place, not its
/// place in a span): any part of a span is the whole one's part, so asking for a part is asking
/// for the generator at the part's first pixel.
#[allow(missing_debug_implementations)] // wraps a borrowed generator, never stored
pub(crate) struct PixelFunctionSpans<'a, SG>(pub(crate) &'a mut SG);

impl<SG: SpanGenerator> SpansOfPart for PixelFunctionSpans<'_, SG> {
    type Color = SG::Color;

    fn prepare(&mut self) {
        self.0.prepare();
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // a span index inside the clip
    fn colors(&mut self, out: &mut [Self::Color], x: i32, y: i32, _len: u32, skip: u32) {
        let count = out.len() as u32;
        self.0.generate(out, x + skip as i32, y, count);
    }
}

/// The colors of a gradient: AGG's `SpanGradient` over a `SpanInterpolatorLinear`, with the part
/// of a span asked for reached without coloring the pixels before it.
///
/// AGG interpolates a span's gradient coordinate with a DDA between the transformed ends of the
/// WHOLE span, so the color of a pixel depends on where its span starts and how long it is, to
/// the last level in a rare pixel. This builds the same DDA for the whole span and moves it to
/// the first pixel asked for in one step ([`skip_steps`]) instead of stepping through the ones
/// before it, so a part is the whole span's part to the bit.
#[allow(missing_debug_implementations)] // wraps AGG's gradient function and lookup table
pub(crate) struct GradientSpans<'a, G> {
    transform: TransAffine,
    function: G,
    lut: &'a GradientLut,
    d1: i32,
    d2: i32,
}

impl<'a, G: GradientFunction> GradientSpans<'a, G> {
    /// The arguments are those of `SpanGradient::new` and `SpanInterpolatorLinear::new`.
    pub(crate) fn new(
        transform: TransAffine,
        function: G,
        lut: &'a GradientLut,
        d1: f64,
        d2: f64,
    ) -> Self {
        let scale = f64::from(GRADIENT_SUBPIXEL_SCALE);
        Self { transform, function, lut, d1: iround(d1 * scale), d2: iround(d2 * scale) }
    }
}

impl<G: GradientFunction> SpansOfPart for GradientSpans<'_, G> {
    type Color = Rgba8;

    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // a span length, a LUT size
    fn colors(&mut self, out: &mut [Rgba8], x: i32, y: i32, len: u32, skip: u32) {
        let scale = f64::from(SUBPIXEL_SCALE);
        // `SpanInterpolatorLinear::begin(x + 0.5, y + 0.5, len)`: the span's two ends through the
        // transform, in 1/256 px, and a DDA for each axis between them.
        let (from_x, from_y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let (mut start_x, mut start_y) = (from_x, from_y);
        self.transform.transform(&mut start_x, &mut start_y);
        let (mut end_x, mut end_y) = (from_x + f64::from(len), from_y);
        self.transform.transform(&mut end_x, &mut end_y);
        let mut li_x =
            Dda2LineInterpolator::new_forward(iround(start_x * scale), iround(end_x * scale), len as i32);
        let mut li_y =
            Dda2LineInterpolator::new_forward(iround(start_y * scale), iround(end_y * scale), len as i32);
        skip_steps(&mut li_x, len, skip);
        skip_steps(&mut li_y, len, skip);

        // `SpanGradient::generate`.
        let dd = (self.d2 - self.d1).max(1);
        let color_size = self.lut.size() as i32;
        let downscale = SUBPIXEL_SHIFT as i32 - GRADIENT_SUBPIXEL_SHIFT;
        for pixel in out.iter_mut() {
            let d = self.function.calculate(li_x.y() >> downscale, li_y.y() >> downscale, self.d2);
            let d = (((d - self.d1) * color_size) / dd).clamp(0, color_size - 1);
            *pixel = self.lut.get(d as usize);
            li_x.inc();
            li_y.inc();
        }
    }
}

/// Move a DDA made for a span of `len` pixels forward by `steps` steps, as `steps` calls of its
/// `inc` would, in one.
///
/// A step adds `rem` to the remainder and `lft` to the value, and when the remainder is then
/// above zero takes `cnt` (the span length) off it and adds one to the value. The remainder is
/// kept in `(-cnt, 0]`, so after `n` steps the number of carries is the least `k` that brings
/// `mod + n * rem - k * cnt` to zero or below.
#[allow(clippy::cast_possible_truncation)] // the value and the remainder stay inside i32 as they do step by step
fn skip_steps(dda: &mut Dda2LineInterpolator, len: u32, steps: u32) {
    if steps == 0 {
        return;
    }
    let cnt = i64::from(len.max(1));
    let total = i64::from(dda.mod_val()) + i64::from(steps) * i64::from(dda.rem());
    let carries = if total > 0 { (total + cnt - 1) / cnt } else { 0 };
    let remainder = total - carries * cnt;
    let value = i64::from(dda.y()) + i64::from(steps) * i64::from(dda.lft()) + carries;
    dda.load(&[remainder as i32, value as i32]);
}

/// AGG's `render_scanlines_aa` for a source of span colors, over the rows of the renderer's clip
/// box only and the part of each span inside it. The picture it makes is the one the plain loop
/// makes: the renderer drops the rows and pixels outside its clip box, so none of them is read.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // a span index inside the clip
pub(crate) fn render_scanlines_in_clip<PF, SG>(
    ras: &mut RasterizerScanlineAa,
    sl: &mut ScanlineU8,
    ren: &mut RendererBase<PF>,
    alloc: &mut SpanAllocator<SG::Color>,
    spans: &mut SG,
) where
    PF: PixelFormat<ColorType = SG::Color>,
    SG: SpansOfPart,
    SG::Color: Default + Clone,
{
    if !ras.rewind_scanlines() {
        return;
    }
    let (x0, y0, x1, y1) = (ren.xmin(), ren.ymin(), ren.xmax(), ren.ymax());
    if x0 > x1 || y0 > y1 {
        return;
    }
    sl.reset(ras.min_x(), ras.max_x());
    spans.prepare();
    // The cells of a row are sorted by row: a row above the clip is passed over, not swept.
    if y0 > ras.min_y() && !ras.navigate_scanline(y0) {
        return;
    }
    while ras.sweep_scanline(sl) {
        let y = sl.y();
        if y > y1 {
            break;
        }
        let covers = sl.covers();
        for span in sl.begin() {
            let len = span.len.unsigned_abs();
            let first = span.x.max(x0);
            let last = (i64::from(span.x) + i64::from(len) - 1).min(i64::from(x1)) as i32;
            if first > last {
                continue;
            }
            let skip = (first - span.x) as u32;
            let count = (last - first + 1) as usize;
            let colors = alloc.allocate(count);
            spans.colors(colors, span.x, y, len, skip);
            if span.len < 0 {
                // A solid span: one cover for all of it.
                ren.blend_color_hspan(first, y, count as i32, colors, &[], covers[span.cover_offset]);
            } else {
                let at = span.cover_offset + skip as usize;
                ren.blend_color_hspan(
                    first,
                    y,
                    count as i32,
                    colors,
                    &covers[at..at + count],
                    covers[span.cover_offset],
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "clipped_spans_test.rs"]
mod clipped_spans_test;
