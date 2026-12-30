//! The compression of headers in HTTP/2 (RFC 7541). The reading side knows all of it; the writing side writes a header as it is, with the
//! number of its name when there is one, so that the head of a page is packed once, when the page is made.
//!
//! What a client can make the server hold is capped: the table of the connection by [`TABLE_BYTES`], a list of headers by the caller. A list
//! that is too long is read to its end all the same, because the table has to follow, and is not kept.

use std::{collections::VecDeque, sync::Arc};

/// The size of the table that a client may fill (the usual one, which needs no announcement).
pub const TABLE_BYTES: usize = 4_096;
/// What an entry counts besides its bytes.
const ENTRY_BYTES: usize = 32;
/// The largest number that is read: more than any length here.
const MOST_NUMBER: usize = 1 << 24;

/// The headers that both sides know by number, from 1.
static KNOWN: [(&str, &str); 61] = [
    (":authority", ""), (":method", "GET"), (":method", "POST"), (":path", "/"), (":path", "/index.html"), (":scheme", "http"), (":scheme", "https"),
    (":status", "200"), (":status", "204"), (":status", "206"), (":status", "304"), (":status", "400"), (":status", "404"), (":status", "500"),
    ("accept-charset", ""), ("accept-encoding", "gzip, deflate"), ("accept-language", ""), ("accept-ranges", ""), ("accept", ""), ("access-control-allow-origin", ""),
    ("age", ""), ("allow", ""), ("authorization", ""), ("cache-control", ""), ("content-disposition", ""), ("content-encoding", ""), ("content-language", ""),
    ("content-length", ""), ("content-location", ""), ("content-range", ""), ("content-type", ""), ("cookie", ""), ("date", ""), ("etag", ""), ("expect", ""),
    ("expires", ""), ("from", ""), ("host", ""), ("if-match", ""), ("if-modified-since", ""), ("if-none-match", ""), ("if-range", ""), ("if-unmodified-since", ""),
    ("last-modified", ""), ("link", ""), ("location", ""), ("max-forwards", ""), ("proxy-authenticate", ""), ("proxy-authorization", ""), ("range", ""),
    ("referer", ""), ("refresh", ""), ("retry-after", ""), ("server", ""), ("set-cookie", ""), ("strict-transport-security", ""), ("transfer-encoding", ""),
    ("user-agent", ""), ("vary", ""), ("via", ""), ("www-authenticate", ""),
];

/// The code of each byte and of the end (256): its bits and how many they are.
const CODES: [(u32, u8); 257] = [
    (0x1ff8, 13), (0x7fffd8, 23), (0xfffffe2, 28), (0xfffffe3, 28), (0xfffffe4, 28), (0xfffffe5, 28), (0xfffffe6, 28), (0xfffffe7, 28),
    (0xfffffe8, 28), (0xffffea, 24), (0x3ffffffc, 30), (0xfffffe9, 28), (0xfffffea, 28), (0x3ffffffd, 30), (0xfffffeb, 28), (0xfffffec, 28),
    (0xfffffed, 28), (0xfffffee, 28), (0xfffffef, 28), (0xffffff0, 28), (0xffffff1, 28), (0xffffff2, 28), (0x3ffffffe, 30), (0xffffff3, 28),
    (0xffffff4, 28), (0xffffff5, 28), (0xffffff6, 28), (0xffffff7, 28), (0xffffff8, 28), (0xffffff9, 28), (0xffffffa, 28), (0xffffffb, 28),
    (0x14, 6), (0x3f8, 10), (0x3f9, 10), (0xffa, 12), (0x1ff9, 13), (0x15, 6), (0xf8, 8), (0x7fa, 11), (0x3fa, 10), (0x3fb, 10), (0xf9, 8),
    (0x7fb, 11), (0xfa, 8), (0x16, 6), (0x17, 6), (0x18, 6), (0x0, 5), (0x1, 5), (0x2, 5), (0x19, 6), (0x1a, 6), (0x1b, 6), (0x1c, 6), (0x1d, 6),
    (0x1e, 6), (0x1f, 6), (0x5c, 7), (0xfb, 8), (0x7ffc, 15), (0x20, 6), (0xffb, 12), (0x3fc, 10), (0x1ffa, 13), (0x21, 6), (0x5d, 7), (0x5e, 7),
    (0x5f, 7), (0x60, 7), (0x61, 7), (0x62, 7), (0x63, 7), (0x64, 7), (0x65, 7), (0x66, 7), (0x67, 7), (0x68, 7), (0x69, 7), (0x6a, 7), (0x6b, 7),
    (0x6c, 7), (0x6d, 7), (0x6e, 7), (0x6f, 7), (0x70, 7), (0x71, 7), (0x72, 7), (0xfc, 8), (0x73, 7), (0xfd, 8), (0x1ffb, 13), (0x7fff0, 19),
    (0x1ffc, 13), (0x3ffc, 14), (0x22, 6), (0x7ffd, 15), (0x3, 5), (0x23, 6), (0x4, 5), (0x24, 6), (0x5, 5), (0x25, 6), (0x26, 6), (0x27, 6),
    (0x6, 5), (0x74, 7), (0x75, 7), (0x28, 6), (0x29, 6), (0x2a, 6), (0x7, 5), (0x2b, 6), (0x76, 7), (0x2c, 6), (0x8, 5), (0x9, 5), (0x2d, 6),
    (0x77, 7), (0x78, 7), (0x79, 7), (0x7a, 7), (0x7b, 7), (0x7ffe, 15), (0x7fc, 11), (0x3ffd, 14), (0x1ffd, 13), (0xffffffc, 28), (0xfffe6, 20),
    (0x3fffd2, 22), (0xfffe7, 20), (0xfffe8, 20), (0x3fffd3, 22), (0x3fffd4, 22), (0x3fffd5, 22), (0x7fffd9, 23), (0x3fffd6, 22), (0x7fffda, 23),
    (0x7fffdb, 23), (0x7fffdc, 23), (0x7fffdd, 23), (0x7fffde, 23), (0xffffeb, 24), (0x7fffdf, 23), (0xffffec, 24), (0xffffed, 24), (0x3fffd7, 22),
    (0x7fffe0, 23), (0xffffee, 24), (0x7fffe1, 23), (0x7fffe2, 23), (0x7fffe3, 23), (0x7fffe4, 23), (0x1fffdc, 21), (0x3fffd8, 22), (0x7fffe5, 23),
    (0x3fffd9, 22), (0x7fffe6, 23), (0x7fffe7, 23), (0xffffef, 24), (0x3fffda, 22), (0x1fffdd, 21), (0xfffe9, 20), (0x3fffdb, 22), (0x3fffdc, 22),
    (0x7fffe8, 23), (0x7fffe9, 23), (0x1fffde, 21), (0x7fffea, 23), (0x3fffdd, 22), (0x3fffde, 22), (0xfffff0, 24), (0x1fffdf, 21), (0x3fffdf, 22),
    (0x7fffeb, 23), (0x7fffec, 23), (0x1fffe0, 21), (0x1fffe1, 21), (0x3fffe0, 22), (0x1fffe2, 21), (0x7fffed, 23), (0x3fffe1, 22), (0x7fffee, 23),
    (0x7fffef, 23), (0xfffea, 20), (0x3fffe2, 22), (0x3fffe3, 22), (0x3fffe4, 22), (0x7ffff0, 23), (0x3fffe5, 22), (0x3fffe6, 22), (0x7ffff1, 23),
    (0x3ffffe0, 26), (0x3ffffe1, 26), (0xfffeb, 20), (0x7fff1, 19), (0x3fffe7, 22), (0x7ffff2, 23), (0x3fffe8, 22), (0x1ffffec, 25), (0x3ffffe2, 26),
    (0x3ffffe3, 26), (0x3ffffe4, 26), (0x7ffffde, 27), (0x7ffffdf, 27), (0x3ffffe5, 26), (0xfffff1, 24), (0x1ffffed, 25), (0x7fff2, 19),
    (0x1fffe3, 21), (0x3ffffe6, 26), (0x7ffffe0, 27), (0x7ffffe1, 27), (0x3ffffe7, 26), (0x7ffffe2, 27), (0xfffff2, 24), (0x1fffe4, 21),
    (0x1fffe5, 21), (0x3ffffe8, 26), (0x3ffffe9, 26), (0xffffffd, 28), (0x7ffffe3, 27), (0x7ffffe4, 27), (0x7ffffe5, 27), (0xfffec, 20),
    (0xfffff3, 24), (0xfffed, 20), (0x1fffe6, 21), (0x3fffe9, 22), (0x1fffe7, 21), (0x1fffe8, 21), (0x7ffff3, 23), (0x3fffea, 22), (0x3fffeb, 22),
    (0x1ffffee, 25), (0x1ffffef, 25), (0xfffff4, 24), (0xfffff5, 24), (0x3ffffea, 26), (0x7ffff4, 23), (0x3ffffeb, 26), (0x7ffffe6, 27),
    (0x3ffffec, 26), (0x3ffffed, 26), (0x7ffffe7, 27), (0x7ffffe8, 27), (0x7ffffe9, 27), (0x7ffffea, 27), (0x7ffffeb, 27), (0xffffffe, 28),
    (0x7ffffec, 27), (0x7ffffed, 27), (0x7ffffee, 27), (0x7ffffef, 27), (0x7fffff0, 27), (0x3ffffee, 26), (0x3fffffff, 30),
];

/// The end of a text, which never stands in one.
const END: u16 = 256;
/// The bit that tells a letter from a place in [`TREE`].
const LETTER: u16 = 0x8000;
/// The codes as a tree: for each place, where a 0 and a 1 lead.
static TREE: [[u16; 2]; 256] = tree();

const fn tree() -> [[u16; 2]; 256] {
    let mut tree = [[0u16; 2]; 256];
    let mut used = 1;
    let mut letter = 0;
    while letter < 257 {
        let (code, bits) = CODES[letter];
        let (mut at, mut left) = (0usize, bits);
        while left > 0 {
            left -= 1;
            let bit = ((code >> left) & 1) as usize;
            if left == 0 {
                tree[at][bit] = LETTER | letter as u16;
            } else {
                if tree[at][bit] == 0 {
                    tree[at][bit] = used;
                    used += 1;
                }
                at = tree[at][bit] as usize;
            }
        }
        letter += 1;
    }
    tree
}

/// The block cannot be read, or breaks a rule: the connection ends, because the tables of both sides are no longer the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

/// A header as it came: the name in small letters.
pub type Field = (Vec<u8>, Vec<u8>);

/// An entry of the table. Its texts are shared and not copied: two bytes of a block are enough for one more entry with a name of four thousand.
type Entry = (Arc<[u8]>, Arc<[u8]>);

/// The reading side of a connection.
#[derive(Debug)]
pub struct Reader {
    /// The newest first.
    table: VecDeque<Entry>,
    bytes: usize,
    /// The size that the client chose, at most [`TABLE_BYTES`].
    most: usize,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader { table: VecDeque::new(), bytes: 0, most: TABLE_BYTES }
    }
}

struct Input<'a> {
    bytes: &'a [u8],
}

impl<'a> Input<'a> {
    fn byte(&mut self) -> Result<u8, Broken> {
        let (first, rest) = self.bytes.split_first().ok_or(Broken)?;
        self.bytes = rest;
        Ok(*first)
    }

    /// A number whose first part stands in the low `bits` of `first`.
    fn number(&mut self, first: u8, bits: u32) -> Result<usize, Broken> {
        let mask = (1usize << bits) - 1;
        let mut value = usize::from(first) & mask;
        if value < mask {
            return Ok(value);
        }
        let mut shift = 0;
        loop {
            let byte = self.byte()?;
            value += usize::from(byte & 0x7f) << shift;
            if value > MOST_NUMBER || shift > 21 {
                return Err(Broken);
            }
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
        }
    }

    fn text(&mut self) -> Result<Arc<[u8]>, Broken> {
        let first = self.byte()?;
        let length = self.number(first, 7)?;
        let (text, rest) = self.bytes.split_at_checked(length).ok_or(Broken)?;
        self.bytes = rest;
        if first & 0x80 == 0 { Ok(text.into()) } else { unpack(text).map(Arc::from) }
    }
}

/// The text of a packed one.
fn unpack(packed: &[u8]) -> Result<Vec<u8>, Broken> {
    let mut out = Vec::with_capacity(packed.len() * 8 / 5 + 1);
    let mut at = 0usize;
    // The bits since the last letter, and whether all of them were 1.
    let (mut open, mut ones) = (0u8, true);
    for byte in packed {
        for shift in (0..8).rev() {
            let bit = usize::from(byte >> shift & 1);
            open += 1;
            ones &= bit == 1;
            let next = TREE[at][bit];
            if next & LETTER == 0 {
                at = usize::from(next);
                continue;
            }
            let letter = next & !LETTER;
            if letter == END {
                return Err(Broken);
            }
            out.push(u8::try_from(letter).map_err(|_| Broken)?);
            (at, open, ones) = (0, 0, true);
        }
    }
    // The last byte is filled with ones, less than a byte of them.
    if open < 8 && ones { Ok(out) } else { Err(Broken) }
}

impl Reader {
    /// The name and the value with this number, not copied: a reference is one byte, and what it stands for may be four thousand.
    fn field(&self, number: usize) -> Result<(&[u8], &[u8]), Broken> {
        let at = number.checked_sub(1).ok_or(Broken)?;
        if let Some((name, value)) = KNOWN.get(at) {
            return Ok((name.as_bytes(), value.as_bytes()));
        }
        self.table.get(at - KNOWN.len()).map(|(name, value)| (&name[..], &value[..])).ok_or(Broken)
    }

    /// The name with this number, for an entry that begins with it.
    fn name(&self, number: usize) -> Result<Arc<[u8]>, Broken> {
        let at = number.checked_sub(1).ok_or(Broken)?;
        if let Some((name, _)) = KNOWN.get(at) {
            return Ok(name.as_bytes().into());
        }
        self.table.get(at - KNOWN.len()).map(|(name, _)| Arc::clone(name)).ok_or(Broken)
    }

    fn shrink(&mut self, most: usize) {
        while self.bytes > most {
            let Some((name, value)) = self.table.pop_back() else { break };
            self.bytes = self.bytes.saturating_sub(name.len() + value.len() + ENTRY_BYTES);
        }
    }

    fn keep(&mut self, entry: &Entry) {
        let size = entry.0.len() + entry.1.len() + ENTRY_BYTES;
        self.shrink(self.most.saturating_sub(size));
        // An entry that is larger than the table empties it.
        if size <= self.most {
            self.table.push_front(entry.clone());
            self.bytes += size;
        }
    }

    /// Reads a whole block. `None` for a list whose headers count more than `most` bytes, 32 more for each.
    ///
    /// # Errors
    ///
    /// The block is broken, and the connection with it.
    pub fn read(&mut self, block: &[u8], most: usize) -> Result<Option<Vec<Field>>, Broken> {
        let mut input = Input { bytes: block };
        let (mut fields, mut bytes) = (Vec::new(), 0usize);
        // The size of the table is changed only at the start of a block.
        let mut begun = false;
        while !input.bytes.is_empty() {
            let first = input.byte()?;
            if first & 0x80 != 0 {
                let (name, value) = self.field(input.number(first, 7)?)?;
                begun = true;
                bytes = bytes.saturating_add(name.len() + value.len() + ENTRY_BYTES);
                if bytes <= most {
                    fields.push((name.to_vec(), value.to_vec()));
                } else {
                    // The list is over the limit: the rest is decoded for the table and not copied.
                    (bytes, fields) = (usize::MAX, Vec::new());
                }
            } else if first & 0xe0 == 0x20 {
                let size = input.number(first, 5)?;
                if begun || size > TABLE_BYTES {
                    return Err(Broken);
                }
                self.most = size;
                self.shrink(size);
            } else {
                let keeps = first & 0xc0 == 0x40;
                let number = input.number(first, if keeps { 6 } else { 4 })?;
                let name = if number == 0 { input.text()? } else { self.name(number)? };
                let entry = (name, input.text()?);
                begun = true;
                if keeps {
                    self.keep(&entry);
                }
                bytes = bytes.saturating_add(entry.0.len() + entry.1.len() + ENTRY_BYTES);
                if bytes <= most {
                    fields.push((entry.0.to_vec(), entry.1.to_vec()));
                } else {
                    (bytes, fields) = (usize::MAX, Vec::new());
                }
            }
        }
        Ok((bytes <= most).then_some(fields))
    }
}

/// Writes a number behind the `flags` of its first byte, whose low `bits` it uses.
fn number(out: &mut Vec<u8>, flags: u8, bits: u32, value: usize) {
    let mask = (1usize << bits) - 1;
    if value < mask {
        out.push(flags | u8::try_from(value).unwrap_or(0));
        return;
    }
    out.push(flags | u8::try_from(mask).unwrap_or(0));
    let mut left = value - mask;
    while left >= 0x80 {
        out.push(u8::try_from(left & 0x7f).unwrap_or(0) | 0x80);
        left >>= 7;
    }
    out.push(u8::try_from(left).unwrap_or(0));
}

/// Writes the status of an answer.
pub fn status(out: &mut Vec<u8>, status: u16) {
    match KNOWN.iter().skip(7).take(7).position(|(_, known)| known.parse() == Ok(status)) {
        Some(at) => number(out, 0x80, 7, at + 8),
        None => field(out, ":status", status.to_string().as_bytes()),
    }
}

/// Writes a header that goes into no table. The name is written in small letters.
pub fn field(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    let known = KNOWN.iter().position(|(known, _)| known.eq_ignore_ascii_case(name)).map_or(0, |at| at + 1);
    number(out, 0, 4, known);
    if known == 0 {
        number(out, 0, 7, name.len());
        out.extend(name.bytes().map(|byte| byte.to_ascii_lowercase()));
    }
    number(out, 0, 7, value.len());
    out.extend_from_slice(value);
}

/// Writes `age: VALUE`, whose name has the number 21.
pub fn age(out: &mut Vec<u8>, value: &[u8]) {
    number(out, 0, 4, 21);
    number(out, 0, 7, value.len());
    out.extend_from_slice(value);
}

/// The lines `NAME: VALUE` of a head of HTTP/1.1, as a block. The ones that speak of the connection alone are left out.
#[must_use]
pub fn block_of(lines: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(lines.len());
    for line in lines.split(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(colon) = line.iter().position(|byte| *byte == b':') else { continue };
        let Ok(name) = std::str::from_utf8(&line[..colon]) else { continue };
        if !["connection", "keep-alive", "proxy-connection", "transfer-encoding", "upgrade"].iter().any(|own| own.eq_ignore_ascii_case(name)) {
            field(&mut out, name, line[colon + 1..].trim_ascii());
        }
    }
    out
}

#[cfg(test)]
#[path = "hpack_test.rs"]
mod tests;
