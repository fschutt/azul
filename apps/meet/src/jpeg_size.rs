//! How large the picture inside a JPEG is, read from its header before anything decodes it. A peer
//! can send 200 bytes that unpack to 512 MB; a call shows the 90 to 720 lines this side asked for.

use crate::routes;

/// What the header of a peer's JPEG says about its picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JpegSize {
    /// No larger than the rendition the packet names, upright or on its side.
    Fits,
    /// Larger than that: not decoded.
    TooLarge { width: u16, height: u16 },
    /// Not a JPEG, or its header does not say one size: not decoded.
    Unreadable,
}

/// Compares the picture in `jpeg` with the 16:9 rendition `rendition` lines tall.
pub(crate) fn jpeg_size(jpeg: &[u8], rendition: u16) -> JpegSize {
    let Some((width, height)) = picture_size(jpeg) else {
        return JpegSize::Unreadable;
    };
    let (long, short) = (width.max(height), width.min(height));
    if u32::from(long) <= routes::rendition_width(rendition) && short <= rendition {
        JpegSize::Fits
    } else {
        JpegSize::TooLarge { width, height }
    }
}

/// Width and height out of the frame header (`SOF`). Every segment before the picture data is
/// walked, because a second frame header could name another size than the first. `None` for that,
/// for a size of 0 and for anything that is not a row of segments.
fn picture_size(jpeg: &[u8]) -> Option<(u16, u16)> {
    let mut rest = jpeg.strip_prefix(&[0xff, 0xd8])?;
    let mut size = None;
    loop {
        rest = rest.strip_prefix(&[0xff])?;
        // a marker may stand after any number of 0xff
        while let Some(shorter) = rest.strip_prefix(&[0xff]) {
            rest = shorter;
        }
        let (&marker, after) = rest.split_first()?;
        if marker == 0xda {
            return size; // the picture data starts here
        }
        let length = after.get(..2)?;
        let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
        let segment = after.get(2..length)?;
        // 0xc0 to 0xcf are the frame headers, but for the tables 0xc4 and 0xcc and the reserved 0xc8
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let (height, width) = (segment.get(1..3)?, segment.get(3..5)?);
            let height = u16::from_be_bytes([height[0], height[1]]);
            let width = u16::from_be_bytes([width[0], width[1]]);
            if size.is_some() || width == 0 || height == 0 {
                return None;
            }
            size = Some((width, height));
        }
        rest = after.get(length..)?;
    }
}

#[cfg(test)]
#[path = "jpeg_size_test.rs"]
mod jpeg_size_test;
