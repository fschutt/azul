//! Quarter turns and mirroring of raw images and video frames.
//!
//! A phone writes its pictures and films the way its sensor lies and says beside them how to turn
//! them ([`Turn`], [`turned`]).

use alloc::vec::Vec;

use crate::{
    image_scale::{bytes_per_pixel, SrcImage},
    resources::Nv12Layout,
    video::VideoFrame,
};

/// `degrees` clockwise as quarter turns (0..=3); an angle between two is the nearer one.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=3
pub const fn quarter_turns(degrees: i32) -> u8 {
    (((degrees.rem_euclid(360) + 45) / 90) % 4) as u8
}

/// What puts a picture upright: clockwise quarter turns, then a flip left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Turn {
    /// 0..=3.
    pub quarters: u8,
    pub mirror: bool,
}

impl Turn {
    /// The turn of a film's track matrix `[a b; c d]` (a point `(x, y)`, y down, goes to
    /// `(ax + cy, bx + dy)`): the nearest quarter turn, and a flip where the matrix has one. A
    /// matrix of zeros turns nothing.
    #[must_use]
    pub fn of_matrix(a: i32, b: i32, c: i32, d: i32) -> Self {
        let wide = |v: i32| i128::from(v);
        let mirror = wide(a) * wide(d) - wide(b) * wide(c) < 0;
        // Without the flip, which turned the first column's x around.
        let (x, y) = (if mirror { -wide(a) } else { wide(a) }, wide(b));
        let quarters = if x.abs() >= y.abs() {
            if x >= 0 {
                0
            } else {
                2
            }
        } else if y > 0 {
            1
        } else {
            3
        };
        Self { quarters, mirror }
    }

    /// The upright size of a `width` x `height` picture.
    #[must_use]
    pub const fn size(self, width: u32, height: u32) -> (u32, u32) {
        turned_size(width, height, self.quarters)
    }
}

/// The size of a `width` x `height` picture after `quarters` quarter turns.
#[must_use]
pub const fn turned_size(width: u32, height: u32, quarters: u8) -> (u32, u32) {
    if quarters % 2 == 1 {
        (height, width)
    } else {
        (width, height)
    }
}

/// `src` turned clockwise by `quarters` quarter turns and then, with `mirror`, flipped left to
/// right; in the format it has, `turned_size` large. Empty for a format the scaler cannot read or
/// a buffer that is too short ([`SrcImage::is_sampleable`]).
#[must_use]
pub fn turned(src: &SrcImage<'_>, quarters: u8, mirror: bool) -> Vec<u8> {
    if !src.is_sampleable() {
        return Vec::new();
    }
    let (w, h) = (src.width as usize, src.height as usize);
    if src.format.is_nv12() {
        let layout = Nv12Layout::new(w, h);
        let (luma, chroma) = src.bytes.split_at(layout.y_len());
        let mut out = Vec::with_capacity(layout.y_len() + layout.uv_len());
        turn_plane::<1>(luma, w, h, quarters, mirror, &mut out);
        turn_plane::<2>(
            chroma,
            layout.chroma_width,
            layout.chroma_height,
            quarters,
            mirror,
            &mut out,
        );
        return out;
    }
    let mut out = Vec::with_capacity(w * h * bytes_per_pixel(src.format).unwrap_or(0));
    match bytes_per_pixel(src.format) {
        Some(1) => turn_plane::<1>(src.bytes, w, h, quarters, mirror, &mut out),
        Some(3) => turn_plane::<3>(src.bytes, w, h, quarters, mirror, &mut out),
        Some(4) => turn_plane::<4>(src.bytes, w, h, quarters, mirror, &mut out),
        _ => {}
    }
    out
}

/// `frame` put upright by `turn`. A frame that needs no turn, or that cannot be turned, comes back
/// as it is.
#[must_use]
pub fn turned_frame(frame: VideoFrame, turn: Turn) -> VideoFrame {
    if turn.quarters % 4 == 0 && !turn.mirror {
        return frame;
    }
    let bytes = turned(
        &SrcImage {
            bytes: frame.bytes.as_ref(),
            format: frame.format,
            width: frame.width,
            height: frame.height,
        },
        turn.quarters,
        turn.mirror,
    );
    if bytes.is_empty() {
        return frame;
    }
    let (width, height) = turn.size(frame.width, frame.height);
    VideoFrame::with_format(width, height, bytes.into(), frame.format)
}

/// Appends one plane of `C`-byte samples, turned: every row of the result is a straight walk
/// through the source (`from`, then `step` further each time).
fn turn_plane<const C: usize>(
    bytes: &[u8],
    w: usize,
    h: usize,
    quarters: u8,
    mirror: bool,
    out: &mut Vec<u8>,
) {
    if w == 0 || h == 0 {
        return;
    }
    let (columns, rows) = if quarters % 2 == 1 { (h, w) } else { (w, h) };
    for y in 0..rows {
        // The source sample under column 0, and under the last column.
        let (first, last) = match quarters % 4 {
            0 => (y * w, y * w + w - 1),
            1 => ((h - 1) * w + y, y),
            2 => ((h - 1 - y) * w + w - 1, (h - 1 - y) * w),
            _ => (w - 1 - y, (h - 1) * w + w - 1 - y),
        };
        let (from, to) = if mirror { (last, first) } else { (first, last) };
        let step = from.abs_diff(to) / (columns - 1).max(1);
        let mut at = from;
        for _ in 0..columns {
            if let Some(sample) = bytes.get(at * C..at * C + C) {
                out.extend_from_slice(sample);
            }
            at = if to >= from { at + step } else { at.saturating_sub(step) };
        }
    }
}

#[cfg(test)]
#[path = "image_turn_test.rs"]
mod image_turn_test;
