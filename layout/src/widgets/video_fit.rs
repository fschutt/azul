//! How the picture of a film fits the box that shows it: whole and in its own aspect ratio, as large as
//! the box allows (`object-fit: contain`). A rest stays free only where the ratios differ.

use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};

/// A rest thinner than this, in px, is the rounding of a size, not a letterbox: the picture covers it.
const ROUNDING_PX: f32 = 1.0;

/// Where a picture `picture` pixels large goes in a box of `bounds`: in the middle.
#[must_use]
pub fn picture_rect(picture: (u32, u32), bounds: LogicalSize) -> LogicalRect {
    let size = contained(picture, bounds);
    LogicalRect::new(
        LogicalPosition::new(
            (bounds.width - size.width) / 2.0,
            (bounds.height - size.height) / 2.0,
        ),
        size,
    )
}

/// The pixels a frame of `picture` pixels is scaled to for a box of `bounds` device pixels, so that
/// each of them is one pixel of the screen.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // the pixels of a picture on a screen
pub fn frame_pixels(picture: (u32, u32), bounds: (u32, u32)) -> (u32, u32) {
    let size = contained(picture, LogicalSize::new(bounds.0 as f32, bounds.1 as f32));
    (size.width.round().max(1.0) as u32, size.height.round().max(1.0) as u32)
}

/// Whether two frames have the same aspect ratio, up to the rounding of a scaled one: the second goes
/// into the place of the first.
#[must_use]
#[allow(clippy::cast_precision_loss)] // the pixels of a picture on a screen
pub fn same_shape(a: (u32, u32), b: (u32, u32)) -> bool {
    let bounds = LogicalSize::new(a.0 as f32, a.1 as f32);
    contained(b, bounds) == bounds
}

#[allow(clippy::cast_precision_loss)] // the pixels of a picture on a screen
fn contained((width, height): (u32, u32), bounds: LogicalSize) -> LogicalSize {
    if width == 0 || height == 0 {
        return bounds;
    }
    let ratio = width as f32 / height as f32;
    let as_wide = LogicalSize::new(bounds.width, bounds.width / ratio);
    let size = if as_wide.height <= bounds.height {
        as_wide
    } else {
        LogicalSize::new(bounds.height * ratio, bounds.height)
    };
    let covered = |part: f32, whole: f32| if whole - part < ROUNDING_PX { whole } else { part };
    LogicalSize::new(
        covered(size.width, bounds.width),
        covered(size.height, bounds.height),
    )
}

#[cfg(test)]
#[path = "video_fit_test.rs"]
mod video_fit_test;
