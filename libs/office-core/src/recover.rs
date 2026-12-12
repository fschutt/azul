//! A zip whose end is missing: a download or a copy stopped early, or the list of its parts is damaged.
//!
//! A zip keeps its list of parts at the end. The parts themselves lie one after the other from the start of the file, each behind a small
//! header of its own that says its name and its size. When the end is gone, the whole parts are still there. [`rebuild`] reads them
//! from the start and writes a new list, so the file opens like any other package. A part that is cut off in its middle is left out.
//!
//! Nothing here inflates a part: the bytes of the parts are copied as they are, and [`crate::package::open`] checks the rebuilt file with
//! the same limits as any other file.

/// The signature of the header in front of each part.
static LOCAL: [u8; 4] = *b"PK\x03\x04";
/// The signature that may stand in front of the sizes behind a part whose header did not know them.
static DESCRIPTOR: [u8; 4] = *b"PK\x07\x08";
/// The signature of an entry of the list of parts.
static CENTRAL: [u8; 4] = *b"PK\x01\x02";
/// The signature of the record that ends the list.
static END: [u8; 4] = *b"PK\x05\x06";
/// The bytes of a part's header before its name.
const LOCAL_FIXED: usize = 30;
/// The size a header gives when the real one is in a record this reader does not take (zip64).
const ZIP64: u32 = u32::MAX;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..at.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// One whole part found in the file.
struct Part {
    /// Where its header starts.
    start: usize,
    /// The first byte after the part (after its sizes, when they stand behind it).
    end: usize,
    /// The fields of the header that the list repeats.
    version: u16,
    flags: u16,
    method: u16,
    time: u16,
    date: u16,
    crc: u32,
    packed: u32,
    unpacked: u32,
    /// The name, as the bytes the header has.
    name: std::ops::Range<usize>,
}

/// The part that starts at `start`, when it is whole. `None` when it is cut off, has a password, or is one this reader does not take: the
/// scan ends there.
fn part_at(bytes: &[u8], start: usize) -> Option<Part> {
    if bytes.get(start..start + LOCAL.len())? != LOCAL {
        return None;
    }
    let flags = u16_at(bytes, start + 6)?;
    // a part with a password has nothing to read here
    if flags & 1 != 0 {
        return None;
    }
    let (name_len, extra_len) = (usize::from(u16_at(bytes, start + 26)?), usize::from(u16_at(bytes, start + 28)?));
    let name = start + LOCAL_FIXED..start + LOCAL_FIXED + name_len;
    let data = name.end + extra_len;
    if data > bytes.len() {
        return None;
    }
    let (mut crc, mut packed, mut unpacked) = (u32_at(bytes, start + 14)?, u32_at(bytes, start + 18)?, u32_at(bytes, start + 22)?);
    if packed == ZIP64 || unpacked == ZIP64 {
        return None;
    }
    let behind = flags & 8 != 0;
    let end;
    if behind && packed == 0 {
        // the sizes stand behind the part: the record is found by its signature, and counts only when it names the distance it has run
        let found = (data..bytes.len().saturating_sub(15)).find(|&at| {
            bytes[at..at + 4] == DESCRIPTOR && u32_at(bytes, at + 8).is_some_and(|size| size as usize == at - data)
        })?;
        crc = u32_at(bytes, found + 4)?;
        packed = u32_at(bytes, found + 8)?;
        unpacked = u32_at(bytes, found + 12)?;
        end = found + 16;
    } else {
        let stop = data.checked_add(packed as usize)?;
        if stop > bytes.len() {
            return None;
        }
        end = if behind {
            // the record behind the part is whole too, with its signature or without
            let size = if bytes.get(stop..stop + 4) == Some(&DESCRIPTOR[..]) { 16 } else { 12 };
            if stop + size > bytes.len() {
                return None;
            }
            stop + size
        } else {
            stop
        };
    }
    Some(Part {
        start,
        end,
        version: u16_at(bytes, start + 4)?,
        flags,
        method: u16_at(bytes, start + 8)?,
        time: u16_at(bytes, start + 10)?,
        date: u16_at(bytes, start + 12)?,
        crc,
        packed,
        unpacked,
        name,
    })
}

/// The zip made from the whole parts at the start of `bytes`, or `None` when there is not one (the file does not start with a part, or at
/// most `max_parts` would not do). The parts are copied as they are; only the list at the end is new.
#[must_use]
pub fn rebuild(bytes: &[u8], max_parts: usize) -> Option<Vec<u8>> {
    let mut parts: Vec<Part> = Vec::new();
    let mut at = 0;
    while let Some(part) = part_at(bytes, at) {
        at = part.end;
        parts.push(part);
        if parts.len() > max_parts {
            return None;
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut out = bytes[..at].to_vec();
    let list_start = out.len();
    for part in &parts {
        out.extend_from_slice(&CENTRAL);
        // made by: MS-DOS, version 2.0
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&part.version.to_le_bytes());
        out.extend_from_slice(&part.flags.to_le_bytes());
        out.extend_from_slice(&part.method.to_le_bytes());
        out.extend_from_slice(&part.time.to_le_bytes());
        out.extend_from_slice(&part.date.to_le_bytes());
        out.extend_from_slice(&part.crc.to_le_bytes());
        out.extend_from_slice(&part.packed.to_le_bytes());
        out.extend_from_slice(&part.unpacked.to_le_bytes());
        out.extend_from_slice(&u16::try_from(part.name.len()).ok()?.to_le_bytes());
        // no extra field, no comment, disk 0, no attributes
        out.extend_from_slice(&[0; 2 + 2 + 2 + 2 + 4]);
        out.extend_from_slice(&u32::try_from(part.start).ok()?.to_le_bytes());
        out.extend_from_slice(&bytes[part.name.clone()]);
    }
    let list_len = out.len() - list_start;
    out.extend_from_slice(&END);
    out.extend_from_slice(&[0; 4]);
    let count = u16::try_from(parts.len()).ok()?.to_le_bytes();
    out.extend_from_slice(&count);
    out.extend_from_slice(&count);
    out.extend_from_slice(&u32::try_from(list_len).ok()?.to_le_bytes());
    out.extend_from_slice(&u32::try_from(list_start).ok()?.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    Some(out)
}

#[cfg(test)]
#[path = "recover_test.rs"]
mod recover_test;
