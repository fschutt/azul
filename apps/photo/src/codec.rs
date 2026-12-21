//! Image files through azul's codecs: decode any format azul reads (PNG,
//! JPEG, WebP, GIF, BMP, TIFF, ...) into straight RGBA8, encode PNG and JPEG.
//! An error is a key of the words (`l10n::t_label` says it): a worker has no language.

use azul::{
    error::ResultU8VecEncodeImageError,
    image::{ImageRef, RawImage, RawImageData, RawImageFormat},
};
use azul_appkit::picture;

/// What is said of a file that is no picture azul reads.
const UNREADABLE: &str = "azphoto-image-unreadable";
/// What is said when the encoder refuses a picture.
const NOT_WRITTEN: &str = "azphoto-image-not-written";

/// Decode an image file to (`width`, `height`, straight RGBA8 rows), upright: a phone's JPEG is
/// turned the way its EXIF tag says.
pub fn decode(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    picture::decode_upright(bytes).ok_or_else(|| UNREADABLE.to_string())
}

/// A straight RGBA8 `RawImage`.
fn raw_rgba(w: u32, h: u32, rgba: Vec<u8>) -> RawImage {
    RawImage::create_rgba8(w, h, rgba, false)
}

fn encoded(result: ResultU8VecEncodeImageError) -> Result<Vec<u8>, String> {
    match result {
        ResultU8VecEncodeImageError::Ok(bytes) => Ok(bytes.as_ref().to_vec()),
        ResultU8VecEncodeImageError::Err(_) => Err(NOT_WRITTEN.to_string()),
    }
}

/// PNG bytes of straight RGBA8 rows.
pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    encoded(raw_rgba(w, h, rgba.to_vec()).encode_png())
}

/// JPEG bytes of straight RGBA8 rows at `quality` (1..100), composited on
/// white (JPEG has no alpha).
pub fn encode_jpeg(w: u32, h: u32, rgba: &[u8], quality: u8) -> Result<Vec<u8>, String> {
    let mut flat = rgba.to_vec();
    for px in flat.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        for c in &mut px[..3] {
            *c = ((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
        px[3] = 255;
    }
    encoded(raw_rgba(w, h, flat).encode_jpeg(quality.clamp(1, 100)))
}

/// The view buffer (BGRA8, opaque) as an image for the canvas node.
#[must_use]
pub fn view_image(w: u32, h: u32, bgra: &[u8]) -> Option<ImageRef> {
    ImageRef::create_rawimage(RawImage {
        pixels: RawImageData::U8(bgra.to_vec().into()),
        width: w as usize,
        height: h as usize,
        premultiplied_alpha: true,
        data_format: RawImageFormat::BGRA8,
        tag: Vec::new().into(),
    })
    .into_option()
}
