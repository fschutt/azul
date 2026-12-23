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
    /// Some of its notes cannot be followed, and may name one. With the photo without the place that the others named, if they did.
    Unclear(Option<Vec<u8>>),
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
/// The most entries of a GPS directory: it has 32 tags.
const GPS_ENTRIES: usize = 100;
/// The last tag of a GPS directory.
const GPS_LAST: u16 = 31;
/// The kinds of a value; the one for UTF-8 came with EXIF 3.0.
const KINDS: std::ops::RangeInclusive<u16> = 1..=13;
const KIND_UTF8: u16 = 129;
/// The most bytes that one value of a GPS directory has: a sentence about the area, at most.
const GPS_VALUE: usize = 4096;
/// The longest name in XMP that is looked at, and the longest value.
const NAME: usize = 64;
const VALUE: usize = 256;
/// An EXIF block is no longer than this in a file that does not say how long it is.
const EXIF_BYTES: usize = 65_536;

/// Takes the place out of a photo.
pub fn take_out(bytes: &[u8]) -> Place {
    let mut out = bytes.to_vec();
    let found = if bytes.starts_with(&[0xff, 0xd8]) {
        jpeg(&mut out)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(&mut out)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp(&mut out)
    } else if bytes.get(4..8) == Some(b"ftyp") || bytes.starts_with(b"\0\0\0\x0cJXL ") {
        boxed(&mut out)
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        // A TIFF is one EXIF block with a picture in it. Of several pages only the first is looked at.
        tiff(&mut out).max(xmp(&mut out)).max(pages(&out))
    } else if bytes.starts_with(b"II+\0") || bytes.starts_with(b"MM\0+") {
        Found::Unclear
    } else if bytes.starts_with(b"GIF8") {
        xmp(&mut out)
    } else {
        Found::Nothing
    };
    match found {
        Found::Nothing => Place::NotNamed,
        Found::TakenOut => Place::TakenOut(out),
        Found::Unclear => Place::Unclear((out != bytes).then_some(out)),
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
        // `FF E1` and the length of the part, counted from the length itself: nothing behind it belongs to the block.
        let end = match at.checked_sub(4).map(|head| (out[head], out[head + 1], u16::from_be_bytes([out[head + 2], out[head + 3]]))) {
            Some((0xff, 0xe1, len)) => (at - 2 + usize::from(len)).min(out.len()),
            _ => {
                found = Found::Unclear;
                continue;
            }
        };
        if end > from {
            found = found.max(tiff(&mut out[from..end]));
        }
    }
    found.max(xmp(out))
}

/// HEIC, AVIF and JPEG XL: the block lies somewhere in the file, behind the word `Exif` and an offset. A list in the file may only say that
/// there is one, and JPEG XL may press it.
fn boxed(out: &mut [u8]) -> Found {
    let (mut found, mut said, mut from) = (Found::Nothing, false, 0);
    let mut followed = false;
    while let Some(at) = find(out, b"Exif", from) {
        from = at + 4;
        said = true;
        let Some(start) = [6, 8].map(|skip| at + skip).into_iter().find(|&start| matches!(out.get(start..start + 4), Some(b"II*\0" | b"MM\0*"))) else { continue };
        followed = true;
        let end = (start + EXIF_BYTES).min(out.len());
        found = found.max(tiff(&mut out[start..end]));
    }
    if (said && !followed) || find(out, b"brob", 0).is_some() {
        found = Found::Unclear;
    }
    found.max(xmp(out))
}

fn png(out: &mut [u8]) -> Found {
    let mut found = Found::Nothing;
    let mut at = 8;
    while let Some(head) = out.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = [head[4], head[5], head[6], head[7]];
        let Some(end) = (at + 8).checked_add(len).filter(|&end| end <= out.len().saturating_sub(4)) else { break };
        let data = &mut out[at + 8..end];
        let here = match &kind {
            b"eXIf" => tiff(data),
            b"tEXt" | b"zTXt" | b"iTXt" => note(&kind, data),
            _ => Found::Nothing,
        };
        // Of an unclear one a part may be gone.
        if here != Found::Nothing {
            let sum = crc(&out[at + 4..end]).to_be_bytes();
            out[end..end + 4].copy_from_slice(&sum);
        }
        found = found.max(here);
        at = end + 4;
    }
    found
}

/// A note in a PNG: its name, a zero, its text.
fn note(kind: &[u8; 4], data: &mut [u8]) -> Found {
    let name = data.iter().position(|&byte| byte == 0).unwrap_or(data.len());
    let pressed = kind == b"zTXt" || (kind == b"iTXt" && data.get(name + 1) != Some(&0));
    let (name, text) = data.split_at_mut(name);
    if name == b"XML:com.adobe.xmp" {
        return if pressed { Found::Unclear } else { xmp(text) };
    }
    // ImageMagick keeps the notes of a photo as numbers in a text, or pressed.
    if name.strip_prefix(b"Raw profile type ").is_some_and(|what| [&b"exif"[..], b"app1", b"xmp"].iter().any(|kind| what.eq_ignore_ascii_case(kind))) {
        return Found::Unclear;
    }
    if !name.strip_prefix(b"exif:").is_some_and(names_place) {
        return Found::Nothing;
    }
    if kind != b"tEXt" {
        return Found::Unclear;
    }
    let Some(value) = text.get_mut(1..).filter(|value| value.iter().any(|byte| !byte.is_ascii_whitespace())) else { return Found::Nothing };
    value.fill(b' ');
    Found::TakenOut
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

/// How the numbers of an EXIF block are written.
#[derive(Clone, Copy)]
enum Order {
    Little,
    Big,
}

impl Order {
    fn of(data: &[u8]) -> Option<Order> {
        match data.get(..4)? {
            b"II*\0" => Some(Order::Little),
            b"MM\0*" => Some(Order::Big),
            _ => None,
        }
    }

    fn short(self, data: &[u8], at: usize) -> Option<u16> {
        let bytes = data.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(match self {
            Order::Little => u16::from_le_bytes(bytes),
            Order::Big => u16::from_be_bytes(bytes),
        })
    }

    fn long(self, data: &[u8], at: usize) -> Option<usize> {
        let bytes = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(match self {
            Order::Little => u32::from_le_bytes(bytes),
            Order::Big => u32::from_be_bytes(bytes),
        } as usize)
    }
}

/// Whether a TIFF has a second page.
fn pages(data: &[u8]) -> Found {
    let next = Order::of(data).and_then(|order| {
        let first = order.long(data, 4)?;
        order.long(data, first + 2 + usize::from(order.short(data, first)?) * 12)
    });
    match next {
        None | Some(0) => Found::Nothing,
        Some(_) => Found::Unclear,
    }
}

/// Takes the GPS directory out of an EXIF block, and its entry in the first directory. Nothing is written over a directory that does not look
/// like one: in a TIFF the picture lies beside it.
fn tiff(data: &mut [u8]) -> Found {
    let Some(order) = Order::of(data) else { return Found::Unclear };
    let Some(first) = order.long(data, 4) else { return Found::Unclear };
    let Some(count) = order.short(data, first).map(usize::from).filter(|&count| count <= ENTRIES) else { return Found::Unclear };
    let Some(entry) = (0..count).map(|n| first + 2 + n * 12).find(|&entry| order.short(data, entry) == Some(GPS)) else { return Found::Nothing };
    let Some(gps) = order.long(data, entry + 8) else { return Found::Unclear };
    // The entries, and the address of the next directory.
    let end = first + 2 + count * 12 + 4;
    // Nothing of the head and of the first directory belongs to this one, whatever a broken file says.
    let apart = |from: usize, to: usize| from >= 8 && (to <= first || from >= end);
    // Behind the end of the block there is no directory, and its entry points to nothing.
    let inside = order.short(data, gps).map_or(0, usize::from);
    let from = gps.saturating_add(2);
    let to = from.saturating_add(inside * 12);
    let looks = |at: usize| order.short(data, at).is_some_and(|tag| tag <= GPS_LAST) && order.short(data, at + 2).is_some_and(|kind| KINDS.contains(&kind) || kind == KIND_UTF8);
    let known = inside == 0 || (inside <= GPS_ENTRIES && to <= data.len() && apart(gps, to) && (0..inside).all(|n| looks(from + n * 12)));
    // Of one that looks different only the entry that points to it goes: no reader finds the place any more, and its bytes are still there.
    let (inside, to, mut found) = if known { (inside, to, Found::TakenOut) } else { (0, from, Found::Unclear) };
    // The values of the directory, then the directory.
    for at in (0..inside).map(|n| from + n * 12) {
        let (Some(kind), Some(many), Some(value)) = (order.short(data, at + 2), order.long(data, at + 4), order.long(data, at + 8)) else { continue };
        let size = match kind {
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => 1,
        };
        let len = many.saturating_mul(size);
        // A value of up to four bytes stands in the entry itself.
        if len <= 4 {
            continue;
        }
        let to = value.saturating_add(len);
        match data.get_mut(value..to) {
            Some(part) if len <= GPS_VALUE && apart(value, to) => part.fill(0),
            Some(_) => found = Found::Unclear,
            // It lies behind the block: nobody can read it there.
            None => {}
        }
    }
    if let Some(entries) = data.get_mut(from..to) {
        entries.fill(0);
    }
    if end > data.len() {
        // The end of the directory is not there: the entry alone goes.
        if let Some(entry) = data.get_mut(entry..entry + 12) {
            entry.fill(0);
        }
        return found;
    }
    // The entries behind it move up, with the address of the next directory; the count is one less.
    data.copy_within(entry + 12..end, entry);
    data[end - 12..end].fill(0);
    let less = (count - 1) as u16;
    data[first..first + 2].copy_from_slice(&match order {
        Order::Little => less.to_le_bytes(),
        Order::Big => less.to_be_bytes(),
    });
    found
}

/// Whether a name in XMP is one of a place: `GPSLatitude` of cameras, `GpsLongitude` of drones, `Latitude`.
fn names_place(name: &[u8]) -> bool {
    let name = name.to_ascii_lowercase();
    // One maker of drones writes `Longtitude`, and `LRFTargetLat` for what the drone aims at.
    name.starts_with(b"gps") || [&b"latitude"[..], b"longitude", b"longtitude", b"altitude", b"targetlat", b"targetlon"].iter().any(|end| name.ends_with(end))
}

/// Writes spaces over the values of a place in the text that some programs put beside the EXIF block, as attributes and as elements.
fn xmp(data: &mut [u8]) -> Found {
    let mut found = Found::Nothing;
    let mut from = 0;
    while let Some(colon) = data.get(from..).and_then(|rest| rest.iter().position(|&byte| byte == b':')).map(|at| from + at) {
        from = colon + 1;
        let Some(end) = data[from..].iter().take(NAME).position(|&byte| !byte.is_ascii_alphanumeric() && byte != b'_').map(|len| from + len) else { continue };
        if !names_place(&data[from..end]) {
            continue;
        }
        // What stands before the prefix: the start of an element, or the space before an attribute. The end of an element has a stroke.
        let before = data[..colon].iter().rev().take(NAME).find(|byte| !byte.is_ascii_alphanumeric() && !matches!(byte, b'-' | b'_')).copied();
        let over = |data: &[u8], at: usize| data[at..].iter().position(|byte| !byte.is_ascii_whitespace()).map_or(data.len(), |len| at + len);
        let (start, close) = match (before, data.get(over(data, end))) {
            (Some(b'<'), Some(b'>')) => (over(data, end) + 1, b'<'),
            // An element with nothing in it.
            (Some(b'<'), Some(b'/')) => continue,
            // One with attributes: its value stands somewhere behind them.
            (Some(b'<'), _) => {
                found = Found::Unclear;
                continue;
            }
            (Some(space), Some(b'=')) if space.is_ascii_whitespace() => {
                let open = over(data, over(data, end) + 1);
                match data.get(open) {
                    Some(&quote @ (b'"' | b'\'')) => (open + 1, quote),
                    _ => continue,
                }
            }
            _ => continue,
        };
        // The end of a value that was cut off is nowhere: what follows is the picture, and nothing is written.
        let value = data[start..].iter().take(VALUE).take_while(|byte| byte.is_ascii_graphic() || byte.is_ascii_whitespace()).position(|&byte| byte == close);
        let Some(len) = value else {
            found = Found::Unclear;
            continue;
        };
        if data[start..start + len].iter().any(|byte| !byte.is_ascii_whitespace()) {
            found = found.max(Found::TakenOut);
        }
        data[start..start + len].fill(b' ');
        from = start + len;
        // Another element in it holds the value.
        if close == b'<' && data.get(from + 1) != Some(&b'/') {
            found = Found::Unclear;
        }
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
