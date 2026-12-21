//! A picture file as the pixels an app paints with (feature `azul`): straight RGBA8 rows, upright.
//! The decoder answers the format the file has (a JPEG is RGB8) and the rows as the camera wrote
//! them ([`crate::orientation`]).

use azul::{
    error::ResultRawImageDecodeImageError,
    image::{RawImage, RawImageData, RawImageFormat},
    vec::U8VecRef,
};

use crate::orientation;

/// An image file of any format azul reads as (`width`, `height`, straight RGBA8 rows), upright;
/// `None` for a file that is none.
#[must_use]
pub fn decode_upright(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let ResultRawImageDecodeImageError::Ok(image) = RawImage::decode_image_bytes_any(U8VecRef::from(bytes)) else {
        return None;
    };
    let (w, h, rgba) = to_rgba8(&image)?;
    Some(orientation::upright(w, h, rgba, orientation::of(bytes)))
}

/// Any decoded `RawImage` as straight RGBA8 rows.
#[must_use]
pub fn to_rgba8(image: &RawImage) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = (image.width, image.height);
    let n = w.checked_mul(h)?;
    let format = image.data_format;
    let mut out = vec![0u8; n.checked_mul(4)?];
    match &image.pixels {
        RawImageData::U8(bytes) => {
            let src: &[u8] = bytes.as_ref();
            let channels = match format {
                RawImageFormat::R8 => 1,
                RawImageFormat::RG8 => 2,
                RawImageFormat::RGB8 | RawImageFormat::BGR8 => 3,
                RawImageFormat::RGBA8 | RawImageFormat::BGRA8 => 4,
                _ => return None,
            };
            if src.len() < n * channels {
                return None;
            }
            for i in 0..n {
                let s = &src[i * channels..(i + 1) * channels];
                let px = match format {
                    RawImageFormat::R8 => [s[0], s[0], s[0], 255],
                    RawImageFormat::RG8 => [s[0], s[0], s[0], s[1]],
                    RawImageFormat::RGB8 => [s[0], s[1], s[2], 255],
                    RawImageFormat::BGR8 => [s[2], s[1], s[0], 255],
                    RawImageFormat::RGBA8 => [s[0], s[1], s[2], s[3]],
                    _ => [s[2], s[1], s[0], s[3]],
                };
                out[i * 4..i * 4 + 4].copy_from_slice(&px);
            }
        }
        RawImageData::U16(words) => {
            let src: &[u16] = words.as_ref();
            let channels = match format {
                RawImageFormat::R16 => 1,
                RawImageFormat::RG16 => 2,
                RawImageFormat::RGB16 => 3,
                RawImageFormat::RGBA16 => 4,
                _ => return None,
            };
            if src.len() < n * channels {
                return None;
            }
            let b = |v: u16| (v >> 8) as u8;
            for i in 0..n {
                let s = &src[i * channels..(i + 1) * channels];
                let px = match channels {
                    1 => [b(s[0]), b(s[0]), b(s[0]), 255],
                    2 => [b(s[0]), b(s[0]), b(s[0]), b(s[1])],
                    3 => [b(s[0]), b(s[1]), b(s[2]), 255],
                    _ => [b(s[0]), b(s[1]), b(s[2]), b(s[3])],
                };
                out[i * 4..i * 4 + 4].copy_from_slice(&px);
            }
        }
        RawImageData::F32(floats) => {
            let src: &[f32] = floats.as_ref();
            let channels = match format {
                RawImageFormat::RGBF32 => 3,
                RawImageFormat::RGBAF32 => 4,
                _ => return None,
            };
            if src.len() < n * channels {
                return None;
            }
            let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            for i in 0..n {
                let s = &src[i * channels..(i + 1) * channels];
                let a = if channels == 4 { b(s[3]) } else { 255 };
                out[i * 4..i * 4 + 4].copy_from_slice(&[b(s[0]), b(s[1]), b(s[2]), a]);
            }
        }
    }
    if image.premultiplied_alpha {
        for px in out.chunks_exact_mut(4) {
            let a = u32::from(px[3]);
            if a > 0 && a < 255 {
                for c in &mut px[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
    Some((w as u32, h as u32, out))
}
