//! `object-fit` and `object-position` (CSS Images 3, 5.5 and 5.6): where the picture of a replaced element lies in the box of its
//! content.

use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};
use azul_css::props::{
    basic::pixel::PixelValue,
    style::{
        background::{BackgroundPositionHorizontal, BackgroundPositionVertical},
        effects::{StyleObjectFit, StyleObjectPosition},
    },
};

/// The box the picture of `natural` size is drawn to, for `content`, the content box. It can be larger than `content` (`cover`, a
/// large picture under `none`): the caller clips it. A picture without a size (a render callback's, drawn to the box it is given)
/// and `fill` take the box itself.
#[must_use]
pub(crate) fn object_fit_rect(
    content: LogicalRect,
    natural: LogicalSize,
    fit: StyleObjectFit,
    position: StyleObjectPosition,
) -> LogicalRect {
    let (w, h) = (content.size.width, content.size.height);
    let drawable = |v: f32| v.is_finite() && v > 0.0;
    if !(drawable(w) && drawable(h) && drawable(natural.width) && drawable(natural.height)) {
        return content;
    }
    let (across, down) = (w / natural.width, h / natural.height);
    let scale = match fit {
        StyleObjectFit::Fill => return content,
        StyleObjectFit::Contain => across.min(down),
        StyleObjectFit::Cover => across.max(down),
        StyleObjectFit::None => 1.0,
        // the smaller of `none` and `contain`
        StyleObjectFit::ScaleDown => across.min(down).min(1.0),
    };
    let size = LogicalSize::new(natural.width * scale, natural.height * scale);
    if !(drawable(size.width) && drawable(size.height)) {
        return content;
    }
    let x = match position.horizontal {
        BackgroundPositionHorizontal::Left => 0.0,
        BackgroundPositionHorizontal::Center => (w - size.width) / 2.0,
        BackgroundPositionHorizontal::Right => w - size.width,
        BackgroundPositionHorizontal::Exact(v) => offset(v, w - size.width),
    };
    let y = match position.vertical {
        BackgroundPositionVertical::Top => 0.0,
        BackgroundPositionVertical::Center => (h - size.height) / 2.0,
        BackgroundPositionVertical::Bottom => h - size.height,
        BackgroundPositionVertical::Exact(v) => offset(v, h - size.height),
    };
    LogicalRect::new(LogicalPosition::new(content.origin.x + x, content.origin.y + y), size)
}

/// A position against the room that is `left` beside the picture (less than none when it is larger than the box): a percentage of
/// it, or a length.
fn offset(value: PixelValue, left: f32) -> f32 {
    let px = value.to_pixels_internal(left, 16.0, 16.0);
    if px.is_finite() {
        px
    } else {
        0.0
    }
}

/// Whether `a` and `b` are the same box, to a hundredth of a px.
#[must_use]
pub(crate) fn same_box(a: LogicalRect, b: LogicalRect) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    near(a.origin.x, b.origin.x)
        && near(a.origin.y, b.origin.y)
        && near(a.size.width, b.size.width)
        && near(a.size.height, b.size.height)
}

#[cfg(test)]
#[path = "object_fit_test.rs"]
mod object_fit_test;
