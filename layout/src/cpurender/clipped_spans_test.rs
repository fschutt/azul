//! The span fills that color only the pixels a pass writes ([`super`]) make the picture the plain
//! AGG loop makes, to the byte, and color only the clip's pixels: the plain loop colored every
//! pixel of a shape's spans and let the renderer drop the ones outside the clip.

use std::cell::Cell;

use agg_rust::{
    basics::{FillingRule, VertexSource},
    path_storage::PathStorage,
    pixfmt_rgba::PixfmtRgba32,
    renderer_scanline::render_scanlines_aa,
    rendering_buffer::RowAccessor,
    span_gradient::{
        GradientConic, GradientDiamond, GradientRadial, GradientRadialD, GradientSqrtXY, GradientX,
        GradientXY, SpanGradient,
    },
    span_interpolator_linear::SpanInterpolatorLinear,
};
use azul_core::{
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    resources::RendererResources,
};
use azul_css::props::{
    basic::{
        angle::AngleValue, color::ColorOrSystem, length::PercentageValue, ColorU,
    },
    style::background::{
        ConicGradient, LinearGradient, NormalizedLinearColorStop, NormalizedLinearColorStopVec,
        NormalizedRadialColorStop, NormalizedRadialColorStopVec, RadialGradient,
    },
};

use super::*;
use crate::{
    cpurender::{
        pixmap::{add_path_for_target, agg_fill_gradient_clipped, agg_fill_spans_clipped, AzRect},
        raster::empty_font_manager,
        render_display_list_damaged, AzulPixmap, CpuRenderState, ScrollOffsetMap,
    },
    glyph_cache::GlyphCache,
    solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect},
};

// ----------------------------------------------------------------------------------------
// the pieces of a fill
// ----------------------------------------------------------------------------------------

/// A lookup table with a translucent stop, so a level off shows in the bytes.
fn lut() -> GradientLut {
    let mut lut = GradientLut::new(256);
    lut.add_color(0.0, Rgba8::new(255, 0, 0, 255));
    lut.add_color(0.3, Rgba8::new(10, 200, 30, 128));
    lut.add_color(0.7, Rgba8::new(0, 0, 255, 255));
    lut.add_color(1.0, Rgba8::new(255, 255, 0, 40));
    lut.build_lut();
    lut
}

/// The transforms a gradient is placed with (inverted, as the renderers hand them over) and
/// the far end of its distance: along a line at every slope and at fractional places, and a
/// scaled, turned and moved one as a radial or conic gradient has.
fn transforms() -> Vec<(TransAffine, f64)> {
    let mut all = Vec::new();
    for (x1, y1, x2, y2) in [
        (4.0, 3.0, 100.0, 70.0),
        (110.5, 5.25, 10.0, 80.75),
        (0.0, 45.0, 119.0, 45.0),
        (60.0, 0.0, 60.0, 90.0),
        (13.3, 2.1, 13.8, 2.5),
        (-30.0, -20.0, 160.0, 130.0),
    ] {
        let len = f64::hypot(x2 - x1, y2 - y1);
        let mut t = TransAffine::new_line_segment(x1, y1, x2, y2, len);
        t.invert();
        all.push((t, len));
    }
    for (sx, sy, angle, tx, ty) in [
        (0.6, 0.45, 0.0, 55.5, 42.25),
        (0.8, 0.3, 0.7, 40.0, 50.0),
        (1.9, 1.1, -2.2, 70.75, 20.5),
    ] {
        let mut t = TransAffine::new_scaling(sx, sy);
        t.rotate(angle);
        t.translate(tx, ty);
        t.invert();
        all.push((t, 100.0));
    }
    all
}

/// Shapes: a box, a skewed triangle with fractional corners (spans of every length, partial
/// covers along its edges), a hexagon, and a box far larger than the pixmap.
fn shapes() -> Vec<PathStorage> {
    let polygon = |points: &[(f64, f64)]| {
        let mut path = PathStorage::new();
        for (i, (x, y)) in points.iter().enumerate() {
            if i == 0 {
                path.move_to(*x, *y);
            } else {
                path.line_to(*x, *y);
            }
        }
        path.close_polygon(0);
        path
    };
    vec![
        polygon(&[(4.0, 3.0), (104.0, 3.0), (104.0, 77.0), (4.0, 77.0)]),
        polygon(&[(7.3, 5.6), (113.9, 30.2), (41.1, 84.7)]),
        polygon(&[(60.5, 4.5), (100.2, 25.1), (99.8, 66.9), (60.5, 87.3), (21.7, 66.2), (20.9, 25.4)]),
        polygon(&[(-400.0, -300.0), (900.0, -300.0), (900.0, 700.0), (-400.0, 700.0)]),
    ]
}

/// The pass clips: none, the whole pixmap, a few pixels inside, a strip across, a tall one, a
/// single pixel, one that reaches past the pixmap, and one wholly outside it.
fn clips() -> Vec<Option<AzRect>> {
    vec![
        None,
        AzRect::from_xywh(0.0, 0.0, 120.0, 90.0).map(Some).unwrap(),
        AzRect::from_xywh(30.0, 20.0, 18.0, 36.0).map(Some).unwrap(),
        AzRect::from_xywh(0.0, 40.0, 120.0, 7.0).map(Some).unwrap(),
        AzRect::from_xywh(61.0, 0.0, 5.0, 90.0).map(Some).unwrap(),
        AzRect::from_xywh(50.0, 40.0, 1.0, 1.0).map(Some).unwrap(),
        AzRect::from_xywh(100.0, 70.0, 60.0, 60.0).map(Some).unwrap(),
        AzRect::from_xywh(300.0, 300.0, 10.0, 10.0).map(Some).unwrap(),
    ]
}

/// A pixmap with a pattern in it, so a pixel a fill must not touch shows.
fn patterned(w: u32, h: u32) -> AzulPixmap {
    let mut pixmap = AzulPixmap::new(w, h).expect("a pixmap");
    for (i, byte) in pixmap.data_mut().iter_mut().enumerate() {
        *byte = (i * 7 % 251) as u8;
    }
    pixmap
}

/// What `agg_fill_gradient_clipped` and `agg_fill_spans_clipped` did before they swept only the
/// clip: AGG's own loop over a renderer with the clip box, every pixel of every span colored.
fn plain_fill<SG>(
    pixmap: &mut AzulPixmap,
    path: &mut dyn VertexSource,
    rule: FillingRule,
    clip: Option<AzRect>,
    spans: &mut SG,
) where
    SG: SpanGenerator<Color = Rgba8>,
{
    let (w, h) = (pixmap.width(), pixmap.height());
    let mut rows = unsafe { RowAccessor::new_with_buf(pixmap.data_mut().as_mut_ptr(), w, h, (w * 4) as i32) };
    let mut format = PixfmtRgba32::new(&mut rows);
    let mut renderer = RendererBase::new(format);
    if let Some(c) = clip {
        renderer.clip_box_i(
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
    render_scanlines_aa(&mut ras, &mut sl, &mut renderer, &mut alloc, spans);
}

/// The plain pipeline for a gradient.
fn plain_gradient<G: GradientFunction>(
    pixmap: &mut AzulPixmap,
    path: &mut PathStorage,
    lut: &GradientLut,
    function: G,
    transform: TransAffine,
    d2: f64,
    clip: Option<AzRect>,
) {
    let mut gradient = SpanGradient::new(SpanInterpolatorLinear::new(transform), function, lut, 0.0, d2);
    plain_fill(pixmap, path, FillingRule::NonZero, clip, &mut gradient);
}

// ----------------------------------------------------------------------------------------
// the arithmetic
// ----------------------------------------------------------------------------------------

/// A step of a number sequence that does not repeat for a few thousand draws.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    *state >> 33
}

/// Moving a DDA by `n` steps in one is `n` steps, for every length, slope and direction.
/// Mutation: a carry count rounded down instead of up moves a pixel in one of every few
/// spans.
#[test]
fn skipping_steps_is_stepping() {
    let mut state = 7_u64;
    for _ in 0..400 {
        let y1 = (next(&mut state) % 200_000) as i32 - 100_000;
        let y2 = (next(&mut state) % 200_000) as i32 - 100_000;
        let len = (next(&mut state) % 700) as u32 + 1;
        let start = Dda2LineInterpolator::new_forward(y1, y2, len as i32);
        let mut stepped = start.clone();
        for n in 0..=len {
            let mut skipped = start.clone();
            skip_steps(&mut skipped, len, n);
            assert_eq!(
                (skipped.y(), skipped.mod_val()),
                (stepped.y(), stepped.mod_val()),
                "{n} steps of a span of {len} from {y1} to {y2}"
            );
            stepped.inc();
        }
    }
}

// ----------------------------------------------------------------------------------------
// a part of a span
// ----------------------------------------------------------------------------------------

fn same_colors(a: &[Rgba8], b: &[Rgba8]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a.r, a.g, a.b, a.a) == (b.r, b.g, b.b, b.a))
}

/// A part of a gradient span is the part of the whole span AGG's `SpanGradient` colors, for
/// spans at fractional and negative places, short and long, and every part of each.
fn parts_are_the_wholes_parts<G: GradientFunction>(make: impl Fn() -> G) {
    let lut = lut();
    let mut state = 11_u64;
    for (transform, d2) in transforms() {
        let mut whole = SpanGradient::new(SpanInterpolatorLinear::new(transform), make(), &lut, 0.0, d2);
        let mut part = GradientSpans::new(transform, make(), &lut, 0.0, d2);
        for _ in 0..30 {
            let x = (next(&mut state) % 400) as i32 - 150;
            let y = (next(&mut state) % 200) as i32 - 50;
            let len = (next(&mut state) % 300) as u32 + 1;
            let mut all = vec![Rgba8::default(); len as usize];
            whole.generate(&mut all, x, y, len);
            for _ in 0..6 {
                let skip = (next(&mut state) % u64::from(len)) as u32;
                let count = (next(&mut state) % u64::from(len - skip)) as usize + 1;
                let mut got = vec![Rgba8::default(); count];
                part.colors(&mut got, x, y, len, skip);
                assert!(
                    same_colors(&got, &all[skip as usize..skip as usize + count]),
                    "span at ({x}, {y}) of {len} px, {count} px from {skip}, transform {transform:?}"
                );
            }
        }
    }
}

/// Mutation: a DDA built from the first pixel asked for instead of the span's start differs by
/// a level in a pixel here and there, in every one of these.
#[test]
fn a_part_of_a_linear_gradient_span_is_the_wholes_part() {
    parts_are_the_wholes_parts(|| GradientX);
    parts_are_the_wholes_parts(|| GradientXY);
    parts_are_the_wholes_parts(|| GradientSqrtXY);
}

#[test]
fn a_part_of_a_radial_gradient_span_is_the_wholes_part() {
    parts_are_the_wholes_parts(|| GradientRadial);
    parts_are_the_wholes_parts(|| GradientRadialD);
    parts_are_the_wholes_parts(|| GradientDiamond);
}

#[test]
fn a_part_of_a_conic_gradient_span_is_the_wholes_part() {
    parts_are_the_wholes_parts(|| GradientConic);
}

// ----------------------------------------------------------------------------------------
// a fill
// ----------------------------------------------------------------------------------------

/// A gradient filled under every clip is the plain pipeline's picture, byte for byte, in the
/// clip and outside it (the pattern it starts from survives wherever the clip is not).
fn fills_are_the_plain_fills<G: GradientFunction>(make: impl Fn() -> G) {
    let lut = lut();
    for (t, (transform, d2)) in transforms().into_iter().enumerate() {
        for (s, _) in shapes().iter().enumerate() {
            for (c, clip) in clips().into_iter().enumerate() {
                let mut plain = patterned(120, 90);
                plain_gradient(&mut plain, &mut shapes()[s], &lut, make(), transform, d2, clip);
                let mut swept = patterned(120, 90);
                agg_fill_gradient_clipped(&mut swept, &mut shapes()[s], &lut, make(), transform, 0.0, d2, clip);
                assert!(
                    plain.data() == swept.data(),
                    "transform {t}, shape {s}, clip {c} ({clip:?}) differ"
                );
            }
        }
    }
}

#[test]
fn a_linear_gradient_under_a_clip_is_the_plain_fills_picture() {
    fills_are_the_plain_fills(|| GradientX);
}

#[test]
fn a_radial_gradient_under_a_clip_is_the_plain_fills_picture() {
    fills_are_the_plain_fills(|| GradientRadialD);
    fills_are_the_plain_fills(|| GradientDiamond);
}

#[test]
fn a_conic_gradient_under_a_clip_is_the_plain_fills_picture() {
    fills_are_the_plain_fills(|| GradientConic);
}

/// A generator whose color of a pixel is a function of the pixel, and which counts the pixels
/// it is asked for: what a border whose sides differ is (`raster::BorderSideSpans`).
struct CountedPixels<'a> {
    asked: &'a Cell<usize>,
}

impl SpanGenerator for CountedPixels<'_> {
    type Color = Rgba8;

    fn prepare(&mut self) {}

    fn generate(&mut self, span: &mut [Rgba8], x: i32, y: i32, len: u32) {
        for (i, out) in span.iter_mut().take(len as usize).enumerate() {
            let px = x + i as i32;
            let hash = (px.wrapping_mul(73) ^ y.wrapping_mul(151)) as u32;
            *out = Rgba8::new(hash % 256, (hash / 3) % 256, (hash / 7) % 256, 150 + hash % 106);
        }
        self.asked.set(self.asked.get() + len as usize);
    }
}

/// The border span fill under every clip is the plain pipeline's picture.
#[test]
fn a_span_fill_under_a_clip_is_the_plain_fills_picture() {
    let asked = Cell::new(0);
    for (s, _) in shapes().iter().enumerate() {
        for (c, clip) in clips().into_iter().enumerate() {
            let mut plain = patterned(120, 90);
            plain_fill(
                &mut plain,
                &mut shapes()[s],
                FillingRule::EvenOdd,
                clip,
                &mut CountedPixels { asked: &asked },
            );
            let mut swept = patterned(120, 90);
            agg_fill_spans_clipped(
                &mut swept,
                &mut shapes()[s],
                FillingRule::EvenOdd,
                &mut CountedPixels { asked: &asked },
                clip,
            );
            assert!(plain.data() == swept.data(), "shape {s}, clip {c} ({clip:?}) differ");
        }
    }
}

// ----------------------------------------------------------------------------------------
// the cost
// ----------------------------------------------------------------------------------------

/// A gradient function that counts the pixels it is asked for.
struct CountedGradient<'a> {
    asked: &'a Cell<usize>,
}

impl GradientFunction for CountedGradient<'_> {
    fn calculate(&self, x: i32, _y: i32, _d: i32) -> i32 {
        self.asked.set(self.asked.get() + 1);
        x
    }
}

/// A box across the pixmap.
fn across(w: f64, h: f64) -> PathStorage {
    let mut path = PathStorage::new();
    path.move_to(0.0, 0.0);
    path.line_to(w, 0.0);
    path.line_to(w, h);
    path.line_to(0.0, h);
    path.close_polygon(0);
    path
}

/// How many pixels the gradient function is asked for when a box across a pixmap is filled under
/// `clip`, by the fill of the renderers or by the plain pipeline.
fn asked_under(clip: Option<AzRect>, plain: bool) -> usize {
    let asked = Cell::new(0);
    let mut pixmap = AzulPixmap::new(2560, 1600).expect("a pixmap");
    let (lut, mut path) = (lut(), across(2560.0, 1600.0));
    let function = CountedGradient { asked: &asked };
    if plain {
        plain_gradient(&mut pixmap, &mut path, &lut, function, TransAffine::new(), 2560.0, clip);
    } else {
        agg_fill_gradient_clipped(&mut pixmap, &mut path, &lut, function, TransAffine::new(), 0.0, 2560.0, clip);
    }
    asked.get()
}

/// A full-window gradient under a damage rect of 18 by 36 px colors the 648 pixels of the rect,
/// and not the four million of the window: what it cost a ticking window a frame of seconds.
/// Mutation: the plain pipeline's count is the window's, under any clip.
#[test]
fn a_gradient_under_a_small_clip_colors_only_the_clip() {
    assert_eq!(asked_under(None, false), 2560 * 1600, "premise: the count is the pixels asked for");
    let small = AzRect::from_xywh(30.0, 20.0, 18.0, 36.0);
    assert_eq!(asked_under(small, true), 2560 * 1600, "premise: the plain pipeline colors the window");
    for (x, y, w, h) in [(30.0, 20.0, 18.0, 36.0), (0.0, 700.0, 2560.0, 4.0), (2000.0, 0.0, 3.0, 1600.0)] {
        let clip = AzRect::from_xywh(x, y, w, h);
        assert_eq!(asked_under(clip, false), (w * h) as usize, "a clip of {w} by {h} px at ({x}, {y})");
    }
    let outside = AzRect::from_xywh(5000.0, 5000.0, 10.0, 10.0);
    assert_eq!(asked_under(outside, false), 0, "a clip wholly outside the pixmap");
}

/// The same for the border span fill.
#[test]
fn a_span_fill_under_a_small_clip_colors_only_the_clip() {
    let asked = Cell::new(0);
    let mut pixmap = AzulPixmap::new(2560, 1600).expect("a pixmap");
    agg_fill_spans_clipped(
        &mut pixmap,
        &mut across(2560.0, 1600.0),
        FillingRule::EvenOdd,
        &mut CountedPixels { asked: &asked },
        AzRect::from_xywh(30.0, 20.0, 18.0, 36.0),
    );
    assert_eq!(asked.get(), 18 * 36);
}

// ----------------------------------------------------------------------------------------
// a frame
// ----------------------------------------------------------------------------------------

const FRAME_W: f32 = 640.0;
const FRAME_H: f32 = 400.0;

fn window_rect(x: f32, y: f32, w: f32, h: f32) -> WindowLogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h)).into()
}

fn stops(from: ColorU, to: ColorU) -> NormalizedLinearColorStopVec {
    [(0.0, from), (100.0, to)]
        .iter()
        .map(|(offset, color)| NormalizedLinearColorStop {
            offset: PercentageValue::new(*offset),
            color: ColorOrSystem::Color(*color),
            offset_px: azul_css::props::basic::FloatValue::const_new(0),
        })
        .collect::<Vec<_>>()
        .into()
}

fn angle_stops(from: ColorU, to: ColorU) -> NormalizedRadialColorStopVec {
    [(0.0, from), (360.0, to)]
        .iter()
        .map(|(degrees, color)| NormalizedRadialColorStop {
            angle: AngleValue::deg(*degrees),
            color: ColorOrSystem::Color(*color),
        })
        .collect::<Vec<_>>()
        .into()
}

fn color(r: u8, g: u8, b: u8, a: u8) -> ColorU {
    ColorU { r, g, b, a }
}

/// What a window of a ticking table is made of, in miniature: a background, gradients across
/// the whole window (translucent, so the order of blending shows in the bytes), a few across a
/// strip, and many small boxes. `with_clips` puts pairs of clip entries between them, which a
/// walk counts and a frame does not draw.
fn window_list(with_clips: bool) -> DisplayList {
    let mut items = vec![DisplayListItem::Rect {
        bounds: window_rect(0.0, 0.0, FRAME_W, FRAME_H),
        color: color(250, 250, 245, 255),
        border_radius: BorderRadius::default(),
    }];
    for i in 0..4_u8 {
        items.push(DisplayListItem::LinearGradient {
            bounds: window_rect(0.0, 0.0, FRAME_W, FRAME_H),
            gradient: LinearGradient {
                stops: stops(color(200 - 30 * i, 20 * i, 90, 140), color(30, 60 + 40 * i, 220, 70)),
                ..LinearGradient::default()
            },
            border_radius: BorderRadius::default(),
        });
    }
    items.push(DisplayListItem::RadialGradient {
        bounds: window_rect(0.0, 0.0, FRAME_W, FRAME_H),
        gradient: RadialGradient {
            stops: stops(color(255, 255, 255, 90), color(0, 0, 80, 60)),
            ..RadialGradient::default()
        },
        border_radius: BorderRadius::default(),
    });
    items.push(DisplayListItem::ConicGradient {
        bounds: window_rect(0.0, 0.0, FRAME_W, FRAME_H),
        gradient: ConicGradient {
            stops: angle_stops(color(255, 0, 0, 80), color(0, 0, 255, 80)),
            ..ConicGradient::default()
        },
        border_radius: BorderRadius::default(),
    });
    items.push(DisplayListItem::LinearGradient {
        bounds: window_rect(8.0, 60.0, 624.0, 24.0),
        gradient: LinearGradient {
            stops: stops(color(255, 255, 255, 200), color(0, 0, 0, 100)),
            ..LinearGradient::default()
        },
        border_radius: BorderRadius::default(),
    });
    // Small boxes on a grid: `column` and `row` of each are what the damage rects below pick.
    for row in 0..6_u32 {
        for column in 0..10_u32 {
            if with_clips {
                items.push(DisplayListItem::PushClip {
                    bounds: window_rect(column as f32 * 62.0, row as f32 * 60.0, 60.0, 58.0),
                    border_radius: BorderRadius::default(),
                });
            }
            items.push(DisplayListItem::Rect {
                bounds: window_rect(column as f32 * 62.0 + 4.0, row as f32 * 60.0 + 4.0, 40.0, 20.0),
                color: color(40 * (column % 5) as u8, 30 * row as u8, 200, 255),
                border_radius: BorderRadius::default(),
            });
            if with_clips {
                items.push(DisplayListItem::PopClip);
            }
        }
    }
    DisplayList { items, ..Default::default() }
}

/// The rects of the damage: far enough apart to stay three passes, each across a box or two.
fn damage_rects() -> Vec<LogicalRect> {
    vec![
        LogicalRect::new(LogicalPosition::new(20.0, 20.0), LogicalSize::new(18.0, 36.0)),
        LogicalRect::new(LogicalPosition::new(300.0, 130.0), LogicalSize::new(40.0, 12.0)),
        LogicalRect::new(LogicalPosition::new(500.0, 330.0), LogicalSize::new(12.0, 30.0)),
    ]
}

/// The bounds of the items that draw, by the display list's own account of where it draws.
fn drawn_bounds(list: &DisplayList) -> Vec<LogicalRect> {
    list.items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Rect { bounds, .. }
            | DisplayListItem::LinearGradient { bounds, .. }
            | DisplayListItem::RadialGradient { bounds, .. }
            | DisplayListItem::ConicGradient { bounds, .. } => Some(*bounds.inner()),
            _ => None,
        })
        .collect()
}

/// Whether two rects share a pixel or touch: the reach of a damage rect, from the rects alone.
fn reaches(a: &LogicalRect, b: &LogicalRect) -> bool {
    a.origin.x <= b.origin.x + b.size.width
        && b.origin.x <= a.origin.x + a.size.width
        && a.origin.y <= b.origin.y + b.size.height
        && b.origin.y <= a.origin.y + a.size.height
}

/// `list` painted into a frame: the whole of it, or only `damage` over a frame that was marked
/// there. Returns the frame and what the cache counted.
fn paint(
    list: &DisplayList,
    from: Option<&AzulPixmap>,
    damage: &[LogicalRect],
) -> (AzulPixmap, crate::cpu_counters::CpuFrameCounters) {
    let (resources, fonts) = (RendererResources::default(), empty_font_manager());
    let mut frame = match from {
        Some(done) => {
            let mut copy = AzulPixmap::new(done.width(), done.height()).expect("a pixmap");
            copy.data_mut().copy_from_slice(done.data());
            // The pixels to be repainted are wrong: a ticking value drew over them.
            for rect in damage {
                copy.fill_rect(
                    rect.origin.x as i32,
                    rect.origin.y as i32,
                    rect.size.width as i32,
                    rect.size.height as i32,
                    255,
                    0,
                    255,
                    255,
                );
            }
            copy
        }
        None => {
            let mut fresh = AzulPixmap::new(FRAME_W as u32, FRAME_H as u32).expect("a pixmap");
            fresh.fill(255, 255, 255, 255);
            fresh
        }
    };
    let mut cache = GlyphCache::new();
    let state = CpuRenderState::new(ScrollOffsetMap::new());
    let whole = [LogicalRect::new(
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(FRAME_W, FRAME_H),
    )];
    let rects = if from.is_some() { damage } else { &whole };
    render_display_list_damaged(list, &mut frame, 1.0, &resources, &fonts, &mut cache, &state, rects)
        .expect("a frame");
    (frame, cache.counts().take())
}

/// A damage repaint of small rects over a frame with gradients across the window paints the
/// frame's picture again, to the byte, wherever the rects are.
#[test]
fn a_damage_repaint_under_window_gradients_is_the_whole_frames_picture() {
    for with_clips in [false, true] {
        let list = window_list(with_clips);
        let (whole, _) = paint(&list, None, &[]);
        let (repainted, _) = paint(&list, Some(&whole), &damage_rects());
        assert!(
            repainted.data() == whole.data(),
            "damage over a frame {} clip entries differs from the whole frame",
            if with_clips { "with" } else { "without" }
        );
    }
}

/// A damage pass paints the items whose bounds reach its rect and no other: counted by the
/// frame, against the items whose bounds reach each rect worked out here from the bounds alone.
/// The whole frame paints every item.
#[test]
fn a_damage_pass_paints_the_items_that_reach_its_rect() {
    let list = window_list(false);
    let bounds = drawn_bounds(&list);
    let (_, whole) = paint(&list, None, &[]);
    assert_eq!(whole.items_painted, bounds.len() as u64, "the whole frame paints every item: {whole:?}");
    let whole_frame = paint(&list, None, &[]).0;
    for rect in damage_rects() {
        let expected = bounds.iter().filter(|b| reaches(b, &rect)).count() as u64;
        assert!(expected < bounds.len() as u64, "premise: the rect is reached by some items only");
        let (_, counted) = paint(&list, Some(&whole_frame), &[rect]);
        assert_eq!(counted.items_painted, expected, "rect {rect:?}: {counted:?}");
    }
}
