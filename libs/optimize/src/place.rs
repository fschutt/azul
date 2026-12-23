//! Photos without the place where they were taken: a visitor of a site need not learn where its owner lives.
//!
//! Only the GPS part goes. Orientation, colours, the camera, the author and the rights stay, no byte moves, and no pixel is touched.

/// What a photo says about its place.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Nothing.
    NotNamed,
    /// It named one: the same photo without it.
    TakenOut(Vec<u8>),
    /// Its notes cannot be followed: they may name one.
    Unclear,
}

/// What one block of notes says, from the best to the worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Found {
    Nothing,
    TakenOut,
    Unclear,
}

/// The most entries of a directory that are looked at.
const ENTRIES: usize = 1000;
/// The tag that points to the GPS directory.
const GPS: u16 = 0x8825;

/// Takes the place out of a photo.
pub fn take_out(bytes: &[u8]) -> Place {
    let mut out = bytes.to_vec();
    let found = if bytes.starts_with(&[0xff, 0xd8]) {
        jpeg(&mut out)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(&mut out)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp(&mut out)
    } else {
        Found::Nothing
    };
    match found {
        Found::Nothing => Place::NotNamed,
        Found::TakenOut => Place::TakenOut(out),
        Found::Unclear => Place::Unclear,
    }
}

fn find(bytes: &[u8], what: &[u8], from: usize) -> Option<usize> {
    bytes.get(from..)?.windows(what.len()).position(|part| part == what).map(|at| from + at)
}

/// Every description in the file, also the one of a second picture behind the first. What is pressed cannot look like one: there a zero
/// stands behind each `FF`, and the ten bytes of the start are no accident.
fn jpeg(out: &mut [u8]) -> Found {
    let mut found = Found::Nothing;
    let mut from = 0;
    while let Some(at) = find(out, b"Exif\0\0", from) {
        from = at + 6;
        found = found.max(tiff(&mut out[from..]));
    }
    found.max(xmp(out))
}

fn png(out: &mut [u8]) -> Found {
    let mut found = Found::Nothing;
    let mut at = 8;
    while let Some(head) = out.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = [head[4], head[5], head[6], head[7]];
        let Some(end) = (at + 8).checked_add(len).filter(|end| end + 4 <= out.len()) else { break };
        let data = &mut out[at + 8..end];
        let here = match &kind {
            b"eXIf" => tiff(data),
            b"iTXt" if data.starts_with(b"XML:com.adobe.xmp") => xmp(data),
            _ => Found::Nothing,
        };
        if here == Found::TakenOut {
            let sum = crc(&out[at + 4..end]).to_be_bytes();
            out[end..end + 4].copy_from_slice(&sum);
        }
        found = found.max(here);
        at = end + 4;
    }
    found
}

fn webp(out: &mut [u8]) -> Found {
    let mut found = Found::Nothing;
    let mut at = 12;
    while let Some(head) = out.get(at..at + 8) {
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let kind = [head[0], head[1], head[2], head[3]];
        let Some(end) = (at + 8).checked_add(len).filter(|&end| end <= out.len()) else { break };
        let data = &mut out[at + 8..end];
        found = found.max(match &kind {
            b"EXIF" if data.starts_with(b"Exif\0\0") => tiff(&mut data[6..]),
            b"EXIF" => tiff(data),
            b"XMP " => xmp(data),
            _ => Found::Nothing,
        });
        at = end + len % 2;
    }
    found
}

/// Takes the GPS directory out of an EXIF block, and its entry in the first directory.
fn tiff(data: &mut [u8]) -> Found {
    let little = match data.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return Found::Unclear,
    };
    let short = |data: &[u8], at: usize| data.get(at..at.checked_add(2)?).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let long = |data: &[u8], at: usize| data.get(at..at.checked_add(4)?).map(|b| (if little { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }) as usize);
    let Some(first) = long(data, 4) else { return Found::Unclear };
    let Some(count) = short(data, first).map(usize::from).filter(|&count| count <= ENTRIES) else { return Found::Unclear };
    let Some(entry) = (0..count).map(|n| first + 2 + n * 12).find(|&entry| short(data, entry) == Some(GPS)) else { return Found::Nothing };
    let Some(gps) = long(data, entry + 8) else { return Found::Unclear };
    // The values of the directory, then the directory.
    let inside = short(data, gps).map(usize::from).filter(|&count| count <= ENTRIES).unwrap_or(0);
    for n in 0..inside {
        let at = gps + 2 + n * 12;
        let (Some(kind), Some(many), Some(value)) = (short(data, at + 2), long(data, at + 4), long(data, at + 8)) else { break };
        let size = match kind {
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => 1,
        };
        let len = many.saturating_mul(size);
        // Nothing of the head and of the first directory is a value of this one, whatever a broken file says.
        if len > 4 && value >= first + 2 + count * 12 + 4 {
            if let Some(part) = value.checked_add(len).and_then(|end| data.get_mut(value..end)) {
                part.fill(0);
            }
        }
        if let Some(part) = data.get_mut(at..at + 12) {
            part.fill(0);
        }
    }
    // The entries behind it move up, with the address of the next directory; the count is one less.
    let end = first + 2 + count * 12 + 4;
    if end > data.len() {
        // The end of the directory is not there: the entry alone goes.
        data[entry..entry + 12].fill(0);
        return Found::TakenOut;
    }
    data.copy_within(entry + 12..end, entry);
    data[end - 12..end].fill(0);
    let less = (count - 1) as u16;
    data[first..first + 2].copy_from_slice(&if little { less.to_le_bytes() } else { less.to_be_bytes() });
    Found::TakenOut
}

/// Writes spaces over the values of `exif:GPS...` in the text that some programs put beside the EXIF block, as attributes and as elements.
fn xmp(data: &mut [u8]) -> Found {
    let mut found = Found::Nothing;
    let mut from = 0;
    while let Some(at) = find(data, b"exif:GPS", from) {
        from = at + 8;
        let name = data[from..].iter().position(|byte| !byte.is_ascii_alphanumeric()).map_or(data.len(), |len| from + len);
        let (start, close) = match data.get(name) {
            Some(b'>') => (name + 1, b'<'),
            Some(b'=') => match data.get(name + 1) {
                Some(&quote @ (b'"' | b'\'')) => (name + 2, quote),
                _ => continue,
            },
            _ => continue,
        };
        // The end of an element is no start of one.
        if at > 0 && data[at - 1] == b'/' {
            continue;
        }
        let Some(len) = data[start..].iter().position(|&byte| byte == close) else { return Found::Unclear };
        if data[start..start + len].iter().any(|byte| !byte.is_ascii_whitespace()) {
            found = Found::TakenOut;
        }
        data[start..start + len].fill(b' ');
        from = start + len;
    }
    found
}

/// The sum at the end of a part of a PNG.
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, &byte| (0..8).fold(sum ^ u32::from(byte), |sum, _| if sum & 1 == 1 { sum >> 1 ^ 0xedb8_8320 } else { sum >> 1 }))
}

#[cfg(test)]
#[path = "place_test.rs"]
mod tests;
