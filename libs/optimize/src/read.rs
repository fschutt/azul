//! A picture of a file as pixels, or why it is left as it is.

use std::io::Cursor;

use zune_jpeg::{
    zune_core::{colorspace::ColorSpace, options::DecoderOptions},
    JpegDecoder,
};

/// The most pixels of a picture that is looked at: 50 million, four bytes each.
pub const MOST_PIXELS: usize = 50_000_000;
/// The longest side: what WebP can hold.
pub const MOST_SIDE: usize = 16_383;

/// Why a picture has no other forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// No JPEG, PNG or WebP by its first bytes.
    Kind,
    /// The decoder refuses it.
    Broken,
    /// So few bytes that a smaller file saves nothing that a visitor notices.
    TooSmall,
    /// More pixels, or a longer side, than are looked at.
    TooLarge,
    /// It moves.
    Moves,
    /// Its colours are given in a way that a form cannot keep: CMYK, 16 bits, a gamma of its own.
    Colours,
    /// A PNG or a WebP whose notes turn it: some browsers follow them and some do not, so a form would be wrong in one of the two.
    Turned,
    /// The decoder stopped.
    Stopped,
    /// There is not enough memory for it now.
    Memory,
}

/// The colours that the numbers of a picture mean.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Profile {
    Srgb,
    DisplayP3(Vec<u8>),
    /// Another profile: WebP carries it along, AVIF gets none of these.
    Other(Vec<u8>),
}

/// A picture as it is shown: turned the way its file says, eight bits, RGBA.
#[derive(Clone, Debug)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    /// Whether any pixel is not solid.
    pub alpha: bool,
    /// The file holds every pixel exactly (PNG, WebP without loss).
    pub exact: bool,
    /// The file has the colours at half the resolution.
    pub halved: bool,
    pub profile: Profile,
}

impl Pixels {
    /// What is said about the picture, with no pixels.
    pub fn clone_head(&self) -> Pixels {
        Pixels { width: 0, height: 0, rgba: Vec::new(), alpha: self.alpha, exact: self.exact, halved: self.halved, profile: self.profile.clone() }
    }
}

fn size(width: usize, height: usize) -> Result<usize, Left> {
    let pixels = width.checked_mul(height).ok_or(Left::TooLarge)?;
    if width == 0 || height == 0 {
        return Err(Left::Broken);
    }
    if width > MOST_SIDE || height > MOST_SIDE || pixels > MOST_PIXELS {
        return Err(Left::TooLarge);
    }
    Ok(pixels)
}

/// Reads a JPEG, a PNG or a WebP.
pub fn read(bytes: &[u8]) -> Result<Pixels, Left> {
    match bytes {
        [0xff, 0xd8, 0xff, ..] => jpeg(bytes),
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => png(bytes),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => webp(bytes),
        _ => Err(Left::Kind),
    }
}

/// The pixels of a picture as its first bytes say them; `None` when they do not.
pub fn pixels_said(bytes: &[u8]) -> Option<usize> {
    let large = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let little = |at: usize, len: usize| bytes.get(at..at + len).map(|b| b.iter().rev().fold(0usize, |sum, &byte| sum << 8 | usize::from(byte)));
    let (width, height) = match bytes {
        [0xff, 0xd8, 0xff, ..] => {
            let frame = frame_of(bytes)?;
            (large(frame + 5)? & 0xffff, large(frame + 3)? & 0xffff)
        }
        [0x89, b'P', b'N', b'G', ..] => (large(16)?, large(20)?),
        [b'R', b'I', b'F', b'F', ..] => match bytes.get(12..16)? {
            b"VP8X" => (little(24, 3)? + 1, little(27, 3)? + 1),
            b"VP8L" => ((little(21, 4)? & 0x3fff) + 1, (little(21, 4)? >> 14 & 0x3fff) + 1),
            _ => (little(26, 2)? & 0x3fff, little(28, 2)? & 0x3fff),
        },
        _ => return None,
    };
    width.checked_mul(height)
}

/// Where the frame of a JPEG begins (its `FF`): behind the mark lie the length, the precision, the height and the width.
fn frame_of(bytes: &[u8]) -> Option<usize> {
    let mut at = 2;
    while let Some(&[0xff, kind, high, low]) = bytes.get(at..at + 4) {
        if kind == 0xff {
            at += 1;
            continue;
        }
        if matches!(kind, 0xc0..=0xc3) {
            return Some(at);
        }
        at += 2 + (usize::from(high) << 8 | usize::from(low));
    }
    None
}

/// What a colour profile says it is, by the text in it: its first bytes hold no name that all makers write the same way.
fn profile(icc: Option<Vec<u8>>) -> Profile {
    let Some(icc) = icc.filter(|icc| !icc.is_empty()) else { return Profile::Srgb };
    // The description is plain text in version 2 and UTF-16 in version 4.
    let text: Vec<u8> = icc.iter().take(4096).copied().filter(|&byte| byte != 0).collect();
    let says = |words: &str| text.windows(words.len()).any(|part| part == words.as_bytes());
    if says("Display P3") {
        Profile::DisplayP3(icc)
    } else if says("sRGB") && !says("linear") {
        Profile::Srgb
    } else {
        Profile::Other(icc)
    }
}

fn jpeg(bytes: &[u8]) -> Result<Pixels, Left> {
    let options = DecoderOptions::new_safe().set_max_width(MOST_SIDE).set_max_height(MOST_SIDE).jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(Cursor::new(bytes), options);
    decoder.decode_headers().map_err(|_| Left::Broken)?;
    let info = decoder.info().ok_or(Left::Broken)?;
    let (width, height) = (usize::from(info.width), usize::from(info.height));
    let pixels = size(width, height)?;
    if !matches!(decoder.input_colorspace(), Some(ColorSpace::YCbCr | ColorSpace::Luma | ColorSpace::RGB)) {
        return Err(Left::Colours);
    }
    let rgba = decoder.decode().map_err(|_| Left::Broken)?;
    if rgba.len() != pixels * 4 {
        return Err(Left::Broken);
    }
    let turn = decoder.exif().map_or(1, |exif| orientation(exif));
    let (width, height, rgba) = turned(width, height, rgba, turn);
    Ok(Pixels { width, height, rgba, alpha: false, exact: false, halved: halved(bytes), profile: profile(decoder.icc_profile()) })
}

/// Whether the frame of a JPEG samples its colours less often than its brightness.
fn halved(bytes: &[u8]) -> bool {
    // precision, height, width, count, then (id, sampling, table) of the brightness.
    frame_of(bytes).and_then(|at| bytes.get(at + 11)).is_some_and(|&sampling| sampling != 0x11)
}

/// Whether the EXIF block of a PNG turns the picture. It may stand behind the pixels, where the decoder does not look.
fn png_turned(bytes: &[u8]) -> bool {
    let mut at = 8;
    while let Some(head) = bytes.get(at..at + 8) {
        let Some(end) = (at + 8).checked_add(u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize).filter(|&end| end <= bytes.len()) else { return false };
        if &head[4..] == b"eXIf" {
            return bytes.get(at + 8..end).is_some_and(|exif| orientation(exif) != 1);
        }
        at = end + 4;
    }
    false
}

/// The number 1 to 8 of the tag Orientation in the first folder of an EXIF block; 1 when there is none.
pub fn orientation(exif: &[u8]) -> u8 {
    let exif = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    let little = match exif.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return 1,
    };
    let two = |at: usize| exif.get(at..at + 2).map(|pair| if little { u16::from_le_bytes([pair[0], pair[1]]) } else { u16::from_be_bytes([pair[0], pair[1]]) });
    let four = |at: usize| exif.get(at..at + 4).map(|word| if little { u32::from_le_bytes([word[0], word[1], word[2], word[3]]) } else { u32::from_be_bytes([word[0], word[1], word[2], word[3]]) });
    let Some(folder) = four(4).and_then(|at| usize::try_from(at).ok()).filter(|&at| at < exif.len()) else { return 1 };
    let count = two(folder).unwrap_or(0);
    (0..usize::from(count)).map(|n| folder + 2 + n * 12).find(|&at| two(at) == Some(0x0112)).and_then(|at| two(at + 8)).and_then(|turn| u8::try_from(turn).ok()).filter(|turn| (1..=8).contains(turn)).unwrap_or(1)
}

/// The picture the way it is shown.
fn turned(width: usize, height: usize, rgba: Vec<u8>, turn: u8) -> (usize, usize, Vec<u8>) {
    if turn <= 1 {
        return (width, height, rgba);
    }
    let across = turn >= 5;
    let (new_width, new_height) = if across { (height, width) } else { (width, height) };
    let mut out = Vec::with_capacity(rgba.len());
    for y in 0..new_height {
        for x in 0..new_width {
            let (from_x, from_y) = match turn {
                2 => (width - 1 - x, y),
                3 => (width - 1 - x, height - 1 - y),
                4 => (x, height - 1 - y),
                5 => (y, x),
                6 => (y, height - 1 - x),
                7 => (width - 1 - y, height - 1 - x),
                _ => (width - 1 - y, x),
            };
            let at = (from_y * width + from_x) * 4;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    (new_width, new_height, out)
}

fn png(bytes: &[u8]) -> Result<Pixels, Left> {
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: MOST_PIXELS * 5 });
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|_| Left::Broken)?;
    let info = reader.info();
    let (width, height) = (info.width as usize, info.height as usize);
    let pixels = size(width, height)?;
    if info.is_animated() {
        return Err(Left::Moves);
    }
    if png_turned(bytes) {
        return Err(Left::Turned);
    }
    // A gamma without a profile beside it changes the colours in some browsers; 1/2.2 is what everybody shows anyway.
    let plain_gamma = info.gama_chunk.is_none_or(|gamma| (gamma.into_scaled() as i64 - 45_455).abs() < 600);
    if info.bit_depth == png::BitDepth::Sixteen || (info.srgb.is_none() && info.icc_profile.is_none() && !plain_gamma) {
        return Err(Left::Colours);
    }
    let icc = if info.srgb.is_some() { None } else { info.icc_profile.as_ref().map(|icc| icc.to_vec()) };
    let mut raw = vec![0; reader.output_buffer_size().ok_or(Left::TooLarge)?];
    let frame = reader.next_frame(&mut raw).map_err(|_| Left::Broken)?;
    raw.truncate(frame.buffer_size());
    let mut rgba = Vec::with_capacity(pixels * 4);
    match frame.color_type {
        png::ColorType::Rgba => rgba = raw,
        png::ColorType::Rgb => raw.chunks_exact(3).for_each(|p| rgba.extend_from_slice(&[p[0], p[1], p[2], 255])),
        png::ColorType::Grayscale => raw.iter().for_each(|&g| rgba.extend_from_slice(&[g, g, g, 255])),
        png::ColorType::GrayscaleAlpha => raw.chunks_exact(2).for_each(|p| rgba.extend_from_slice(&[p[0], p[0], p[0], p[1]])),
        png::ColorType::Indexed => return Err(Left::Broken),
    }
    if rgba.len() != pixels * 4 {
        return Err(Left::Broken);
    }
    let alpha = rgba.chunks_exact(4).any(|p| p[3] != 255);
    Ok(Pixels { width, height, rgba, alpha, exact: true, halved: false, profile: profile(icc) })
}

fn webp(bytes: &[u8]) -> Result<Pixels, Left> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(|_| Left::Broken)?;
    decoder.set_memory_limit(MOST_PIXELS * 5);
    let (width, height) = decoder.dimensions();
    let (width, height) = (width as usize, height as usize);
    let pixels = size(width, height)?;
    if decoder.is_animated() {
        return Err(Left::Moves);
    }
    if decoder.exif_metadata().map_err(|_| Left::Broken)?.is_some_and(|exif| orientation(&exif) != 1) {
        return Err(Left::Turned);
    }
    let icc = decoder.icc_profile().map_err(|_| Left::Broken)?;
    let mut raw = vec![0; decoder.output_buffer_size().ok_or(Left::TooLarge)?];
    decoder.read_image(&mut raw).map_err(|_| Left::Broken)?;
    let rgba = if decoder.has_alpha() {
        raw
    } else {
        raw.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect()
    };
    if rgba.len() != pixels * 4 {
        return Err(Left::Broken);
    }
    let alpha = rgba.chunks_exact(4).any(|p| p[3] != 255);
    let lossy = decoder.is_lossy();
    Ok(Pixels { width, height, rgba, alpha, exact: !lossy, halved: lossy, profile: profile(icc) })
}

#[cfg(test)]
#[path = "read_test.rs"]
mod tests;
