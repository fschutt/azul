//! The picture under the strokes: where it lies on the canvas, its colour at a pixel, and as a
//! `data:` address for the SVG export.

use azul::{
    error::ResultU8VecEncodeImageError,
    image::{RawImage, RawImageData},
};

use crate::{autosave::PictureId, ColorU};

/// A picture that lies under the strokes.
pub(crate) struct Imported {
    /// Straight RGBA8.
    pub image: RawImage,
    /// The file it came from: what the autosave keeps.
    pub file: Vec<u8>,
    pub id: PictureId,
}

impl Imported {
    /// The picture in `file`; `None` when it is none that can be read.
    pub(crate) fn of_file(file: Vec<u8>, id: PictureId) -> Option<Self> {
        let (w, h, rgba) = azul_appkit::picture::decode_upright(&file)?;
        Some(Self { image: RawImage::create_rgba8(w, h, rgba, false), file, id })
    }
}

/// Where a picture of `sw` x `sh` lies on a canvas of `w` x `h` (left, top, width, height):
/// whole, in its proportions, in the middle.
pub(crate) fn place(w: usize, h: usize, sw: usize, sh: usize) -> (usize, usize, usize, usize) {
    if w == 0 || h == 0 || sw == 0 || sh == 0 {
        return (0, 0, 0, 0);
    }
    let (fw, fh) = if sw.saturating_mul(h) >= sh.saturating_mul(w) {
        (w, (sh.saturating_mul(w) / sw).clamp(1, h))
    } else {
        ((sw.saturating_mul(h) / sh).clamp(1, w), h)
    };
    ((w - fw) / 2, (h - fh) / 2, fw, fh)
}

/// The canvas's ground on one size of it: the paper, and the picture on it.
pub(crate) struct Ground<'a> {
    paper: ColorU,
    /// Straight RGBA8 rows, their width and height.
    picture: Option<(&'a [u8], usize, usize)>,
    at: (usize, usize, usize, usize),
}

impl<'a> Ground<'a> {
    pub(crate) fn new(paper: ColorU, picture: Option<&'a RawImage>, w: u32, h: u32) -> Self {
        let picture = picture.and_then(|image| match &image.pixels {
            RawImageData::U8(bytes) if bytes.as_ref().len() >= image.width.saturating_mul(image.height).saturating_mul(4) => {
                Some((bytes.as_ref(), image.width, image.height))
            }
            _ => None,
        });
        let at = picture.map_or((0, 0, 0, 0), |(_, sw, sh)| place(w as usize, h as usize, sw, sh));
        Self { paper, picture, at }
    }

    /// The colour under the strokes at a canvas pixel.
    pub(crate) fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let paper = [self.paper.r, self.paper.g, self.paper.b];
        let (left, top, fw, fh) = self.at;
        let Some((src, sw, sh)) = self.picture else {
            return paper;
        };
        if x < left || y < top || x >= left + fw || y >= top + fh {
            return paper;
        }
        let i = (((y - top) * sh / fh) * sw + (x - left) * sw / fw) * 4;
        let Some(px) = src.get(i..i + 4) else {
            return paper;
        };
        // A transparent part of the picture shows the paper.
        let a = u32::from(px[3]);
        let over = |k: usize| ((u32::from(px[k]) * a + u32::from(paper[k]) * (255 - a) + 127) / 255) as u8;
        [over(0), over(1), over(2)]
    }
}

/// The picture as a `data:image/png` address; `None` when it could not be encoded.
pub(crate) fn data_address(picture: &RawImage) -> Option<String> {
    match picture.encode_png() {
        ResultU8VecEncodeImageError::Ok(png) => Some(format!("data:image/png;base64,{}", base64(png.as_ref()))),
        ResultU8VecEncodeImageError::Err(_) => None,
    }
}

/// `bytes` in base64 (RFC 4648, padded).
pub(crate) fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let n = (u32::from(three[0]) << 16)
            | (three.get(1).map_or(0, |b| u32::from(*b)) << 8)
            | three.get(2).map_or(0, |b| u32::from(*b));
        for i in 0..4 {
            if i <= three.len() {
                out.push(char::from(DIGITS[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "picture_test.rs"]
mod tests;
