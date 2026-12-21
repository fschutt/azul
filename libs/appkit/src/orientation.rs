//! The EXIF orientation of a JPEG: a phone writes its pictures the way the sensor lies and says
//! in the file how to turn them. The decoder answers the sensor's rows; [`of`] reads the tag and
//! [`upright`] turns the rows.

/// The orientation tag of a JPEG file (1..=8; 1 = as it is, also for every other file).
#[must_use]
pub fn of(file: &[u8]) -> u8 {
    exif(file).and_then(tag).unwrap_or(1)
}

/// The TIFF block of the Exif segment of a JPEG.
fn exif(file: &[u8]) -> Option<&[u8]> {
    if file.get(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut at = 2usize;
    // The segments before the picture's data; each names its length.
    loop {
        if *file.get(at)? != 0xff {
            return None;
        }
        let marker = *file.get(at + 1)?;
        if marker == 0xff {
            at += 1;
            continue;
        }
        if marker == 0xda || marker == 0xd9 {
            return None;
        }
        let len = usize::from(u16::from_be_bytes([*file.get(at + 2)?, *file.get(at + 3)?]));
        let end = at.checked_add(2)?.checked_add(len)?;
        let body = file.get(at + 4..end)?;
        if marker == 0xe1 {
            if let Some(tiff) = body.strip_prefix(b"Exif\0\0") {
                return Some(tiff);
            }
        }
        at = end;
    }
}

/// Tag 0x0112 of the first directory of a TIFF block.
fn tag(tiff: &[u8]) -> Option<u8> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b = [*tiff.get(at)?, *tiff.get(at.checked_add(1)?)?];
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let ifd = {
        let b: [u8; 4] = tiff.get(4..8)?.try_into().ok()?;
        (if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }) as usize
    };
    let count = usize::from(u16_at(ifd)?);
    let first = ifd.checked_add(2)?;
    (0..count)
        .map(|i| first.checked_add(i * 12))
        .find(|at| at.and_then(&u16_at) == Some(0x0112))
        .flatten()
        .and_then(|at| u16_at(at.checked_add(8)?))
        .and_then(|v| u8::try_from(v).ok())
        .filter(|v| (1..=8).contains(v))
}

/// RGBA8 rows of `w` x `h` turned upright for orientation `o`: the new size and rows.
#[must_use]
pub fn upright(w: u32, h: u32, rgba: Vec<u8>, o: u8) -> (u32, u32, Vec<u8>) {
    let (sw, sh) = (w as usize, h as usize);
    if !(2..=8).contains(&o) || sw == 0 || sh == 0 || rgba.len() < sw * sh * 4 {
        return (w, h, rgba);
    }
    let turned = o >= 5;
    let (nw, nh) = if turned { (sh, sw) } else { (sw, sh) };
    let mut out = Vec::with_capacity(rgba.len());
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match o {
                2 => (sw - 1 - x, y),
                3 => (sw - 1 - x, sh - 1 - y),
                4 => (x, sh - 1 - y),
                5 => (y, x),
                6 => (y, sh - 1 - x),
                7 => (sw - 1 - y, sh - 1 - x),
                _ => (sw - 1 - y, x),
            };
            let i = (sy * sw + sx) * 4;
            out.extend_from_slice(&rgba[i..i + 4]);
        }
    }
    if turned {
        (h, w, out)
    } else {
        (w, h, out)
    }
}

#[cfg(test)]
#[path = "orientation_test.rs"]
mod tests;
