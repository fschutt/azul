//! Many cells as bytes: the file of a day or a month, and what one server sends another.
//!
//! ```text
//! "AZNB" | version (1 byte) | the greatest turn of its cells
//! servers:  number, then for each: id (8 bytes), since, name
//! subjects: number, then for each: text
//! cells:    number, then for each: length of what follows, then
//!           server (its place in the list), subject (its place), span (0 hour, 1 day), start, turn, parts until the length is used up
//! part:     kind (1 byte), length, and
//!           1 count      id, value
//!           2 histogram  id (1 byte), then for each band with a count: the bands skipped, the count
//!           3 list       id (1 byte), seen, floor, then for each name: text, count, over
//!           4 sketch     kind (1 byte), mark of its key (8 bytes), the registers
//! CRC-32 of everything before it
//! ```
//!
//! Numbers without a size are variable: seven bits in a byte, the lowest first, the top bit set when more follow. A text is its length and
//! its bytes. A part of a kind that this version does not know is left out. The checksum finds a damaged file, it defends against nobody;
//! what comes from another server comes over a link that is sealed.

use std::collections::BTreeMap;

use super::{
    cell::{Cell, Key, ServerId, Span, COUNTS, HISTS, SKETCHES, TOPS},
    count::MOST,
    hist::{Hist, BANDS},
    sketch::Sketch,
    top::{Item, TopList, HELD, NAME_BYTES},
};
use crate::{journal::crc32, Refusal};

pub static MAGIC: [u8; 4] = *b"AZNB";
pub const VERSION: u8 = 1;
/// The most bytes that are read.
pub const FILE_BYTES: usize = 64 * 1024 * 1024;
/// The most memory a file of the own folder may take once it is read: a month of 60 servers with full sketches is about half of it.
pub const FILE_MEMORY: usize = 1024 * 1024 * 1024;
/// The same for what another server sends. It is built in memory before anybody can look whether it is believed.
pub const SENT_MEMORY: usize = 64 * 1024 * 1024;
pub const CELLS: usize = 500_000;
/// The most servers that have a name.
pub const SERVERS: usize = 1_000;
/// The most bytes of the name of a server, and of a subject.
pub const SERVER_NAME_BYTES: usize = 100;
pub const SUBJECT_BYTES: usize = 300;

/// Appends a number of a variable size.
pub(crate) fn put(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(u8::try_from(value & 0x7F).unwrap_or(0) | 0x80);
        value >>= 7;
    }
    out.push(u8::try_from(value).unwrap_or(0));
}

/// Takes a number of a variable size off the front.
pub(crate) fn take(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let part = u64::from(byte & 0x7F);
        if shift == 63 && part > 1 {
            return None;
        }
        value |= part << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    put(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

fn take_bytes<'a>(bytes: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    let (taken, rest) = bytes.split_at_checked(count)?;
    *bytes = rest;
    Some(taken)
}

fn take_text(bytes: &mut &[u8], most: usize) -> Option<String> {
    let count = usize::try_from(take(bytes)?).ok().filter(|count| *count <= most)?;
    let text = std::str::from_utf8(take_bytes(bytes, count)?).ok()?;
    (!text.chars().any(char::is_control)).then(|| text.to_string())
}

/// A list length: never more than `most`, and never more than there are bytes left.
fn take_length(bytes: &mut &[u8], most: usize) -> Option<usize> {
    let count = usize::try_from(take(bytes)?).ok()?;
    (count <= most && count <= bytes.len()).then_some(count)
}

/// The name of a server, and since when it has it: the latest one is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub since: u64,
    pub name: String,
}

/// A cell in a folder: its numbers, and the turn of the folder in which they changed last ([`super::shelf`]). The turn means something in
/// one folder only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub turn: u64,
    pub cell: Cell,
}

/// Cells of any servers and times.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    pub servers: BTreeMap<ServerId, Name>,
    pub cells: BTreeMap<Key, Entry>,
}

impl Book {
    /// Gives a server its name. A name that is empty or too long is cut or left out.
    pub fn name(&mut self, server: ServerId, since: u64, name: &str) {
        let mut text: String = name.chars().filter(|c| !c.is_control()).collect();
        while text.len() > SERVER_NAME_BYTES {
            text.pop();
        }
        let fresh = Name { since, name: text };
        if (self.servers.len() < SERVERS || self.servers.contains_key(&server)) && !fresh.name.is_empty() {
            let slot = self.servers.entry(server).or_default();
            if fresh > *slot {
                *slot = fresh;
            }
        }
    }

    /// Joins a copy of a cell. Returns whether anything grew; then `turn` is its new turn.
    pub fn join(&mut self, key: &Key, cell: &Cell, turn: u64) -> bool {
        if let Some(held) = self.cells.get_mut(key) {
            let grew = held.cell.join(cell);
            if grew {
                // Never back: a server that got as far as the later turn would not hear of this change.
                held.turn = held.turn.max(turn);
            }
            return grew;
        }
        if self.cells.len() >= CELLS || key.subject.len() > SUBJECT_BYTES || key.subject.chars().any(char::is_control) {
            return false;
        }
        // Joined and not copied: what says nothing (a count of zero, an empty list) is in no cell.
        let mut fresh = Cell::default();
        fresh.join(cell);
        self.cells.insert(key.clone(), Entry { turn, cell: fresh });
        true
    }

    /// The bytes of the book.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(VERSION);
        put(&mut out, self.cells.values().map(|entry| entry.turn).max().unwrap_or(0));
        // A server without a name is in the list too: the cells name their server by its place.
        let mut servers: BTreeMap<ServerId, Name> = self.cells.keys().map(|key| (key.server, Name::default())).collect();
        servers.extend(self.servers.iter().map(|(id, name)| (*id, name.clone())));
        let mut subjects: BTreeMap<&str, usize> = self.cells.keys().map(|key| (key.subject.as_str(), 0)).collect();
        for (at, place) in subjects.values_mut().enumerate() {
            *place = at;
        }
        put(&mut out, servers.len() as u64);
        for (id, name) in &servers {
            out.extend_from_slice(&id.0);
            put(&mut out, name.since);
            put_text(&mut out, &name.name);
        }
        put(&mut out, subjects.len() as u64);
        for subject in subjects.keys() {
            put_text(&mut out, subject);
        }
        let places: BTreeMap<ServerId, usize> = servers.keys().enumerate().map(|(at, id)| (*id, at)).collect();
        put(&mut out, self.cells.len() as u64);
        let mut body = Vec::new();
        for (key, entry) in &self.cells {
            body.clear();
            put(&mut body, places.get(&key.server).copied().unwrap_or(0) as u64);
            put(&mut body, subjects.get(key.subject.as_str()).copied().unwrap_or(0) as u64);
            body.push(u8::from(key.span == Span::Day));
            put(&mut body, u64::from(key.start));
            put(&mut body, entry.turn);
            write_parts(&mut body, &entry.cell);
            put(&mut out, body.len() as u64);
            out.extend_from_slice(&body);
        }
        let sum = crc32(&out);
        out.extend_from_slice(&sum.to_le_bytes());
        out
    }

    /// The book of [`Book::to_bytes`], from a file of this computer.
    ///
    /// # Errors
    ///
    /// Bytes that are none, are damaged, are too many, or were written by a later version.
    pub fn of_bytes(bytes: &[u8]) -> Result<Book, Refusal> {
        Book::within(bytes, FILE_MEMORY)
    }

    /// The book of bytes that take at most about `memory` bytes once they are read ([`SENT_MEMORY`] for those of another server).
    ///
    /// # Errors
    ///
    /// As [`Book::of_bytes`], and for a book that would take more.
    pub fn within(bytes: &[u8], memory: usize) -> Result<Book, Refusal> {
        if bytes.len() > FILE_BYTES {
            return Err(Refusal::FileTooBig { max: FILE_BYTES });
        }
        let Some(rest) = bytes.strip_prefix(&MAGIC) else { return Err(Refusal::FileBroken("magic")) };
        match rest.first() {
            None | Some(0) => return Err(Refusal::FileBroken("version")),
            Some(version) if *version > VERSION => return Err(Refusal::FileNewer(*version)),
            Some(_) => {}
        }
        let Some((all, sum)) = bytes.split_last_chunk::<4>() else { return Err(Refusal::FileBroken("end")) };
        if all.len() < 5 || crc32(all) != u32::from_le_bytes(*sum) {
            return Err(Refusal::FileBroken("checksum"));
        }
        read(&all[5..], memory)?.ok_or(Refusal::FileBroken("content"))
    }

    /// The greatest turn of the cells, from the first bytes of a file ([`HEAD_BYTES`]).
    ///
    /// # Errors
    ///
    /// Bytes that are none, or a file of a later version: that one is not damaged.
    pub fn turn_of(head: &[u8]) -> Result<u64, Refusal> {
        let damaged = Refusal::FileBroken("start");
        match head.strip_prefix(&MAGIC).and_then(<[u8]>::split_first) {
            Some((version, _)) if *version > VERSION => Err(Refusal::FileNewer(*version)),
            Some((version, mut rest)) if *version > 0 => take(&mut rest).ok_or(damaged),
            _ => Err(damaged),
        }
    }
}

/// The bytes at the start of a file that hold its greatest turn.
pub const HEAD_BYTES: usize = 16;

/// The bytes a cell takes, without its key.
pub(crate) fn size_of(cell: &Cell) -> usize {
    let mut out = Vec::new();
    write_parts(&mut out, cell);
    out.len()
}

fn write_parts(out: &mut Vec<u8>, cell: &Cell) {
    let mut part = |kind: u8, content: &[u8]| {
        out.push(kind);
        put(out, content.len() as u64);
        out.extend_from_slice(content);
    };
    for (id, value) in cell.counts.iter().filter(|(_, value)| **value > 0) {
        let mut content = Vec::with_capacity(12);
        put(&mut content, u64::from(*id));
        put(&mut content, (*value).min(MOST));
        part(1, &content);
    }
    for (id, hist) in cell.hists.iter().filter(|(_, hist)| !hist.is_empty()) {
        let mut content = vec![*id];
        let mut next = 0;
        for (at, count) in hist.0.iter().enumerate().filter(|(_, count)| **count > 0) {
            put(&mut content, (at - next) as u64);
            put(&mut content, (*count).min(MOST));
            next = at + 1;
        }
        part(2, &content);
    }
    for (id, list) in cell.tops.iter().filter(|(_, list)| list.seen > 0) {
        let mut content = vec![*id];
        put(&mut content, list.seen.min(MOST));
        put(&mut content, list.floor.min(MOST));
        for item in &list.items {
            put_text(&mut content, &item.name);
            put(&mut content, item.count.min(MOST));
            put(&mut content, item.over.min(MOST));
        }
        part(3, &content);
    }
    for ((kind, mark), sketch) in cell.sketches.iter().filter(|(_, sketch)| !sketch.is_empty()) {
        let mut content = vec![*kind];
        content.extend_from_slice(mark);
        content.extend_from_slice(&sketch.to_bytes());
        part(4, &content);
    }
}

/// Reads the content; `Ok(None)` for one that is damaged, an error for one that would take more than `memory`.
fn read(bytes: &[u8], memory: usize) -> Result<Option<Book>, Refusal> {
    let mut left = memory;
    let book = read_all(bytes, &mut left);
    if left == 0 { Err(Refusal::FileTooBig { max: memory }) } else { Ok(book) }
}

/// Takes the bytes of a cell off what is left; with nothing left the reading ends.
fn spend(left: &mut usize, bytes: usize) -> Option<()> {
    *left = left.saturating_sub(bytes);
    (*left > 0).then_some(())
}

fn read_all(mut bytes: &[u8], left: &mut usize) -> Option<Book> {
    let mut book = Book::default();
    let _turn = take(&mut bytes)?;
    let count = take_length(&mut bytes, CELLS)?;
    let mut servers = Vec::with_capacity(count);
    for _ in 0..count {
        let id = ServerId(take_bytes(&mut bytes, 8)?.try_into().ok()?);
        let (since, name) = (take(&mut bytes)?, take_text(&mut bytes, SERVER_NAME_BYTES)?);
        if !name.is_empty() && book.servers.len() < SERVERS {
            book.servers.insert(id, Name { since, name });
        }
        servers.push(id);
    }
    let count = take_length(&mut bytes, CELLS)?;
    let mut subjects = Vec::with_capacity(count);
    for _ in 0..count {
        subjects.push(take_text(&mut bytes, SUBJECT_BYTES)?);
    }
    let count = take_length(&mut bytes, CELLS)?;
    for _ in 0..count {
        let length = usize::try_from(take(&mut bytes)?).ok()?;
        let mut body = take_bytes(&mut bytes, length)?;
        let server = *servers.get(usize::try_from(take(&mut body)?).ok()?)?;
        let subject = subjects.get(usize::try_from(take(&mut body)?).ok()?)?.clone();
        let span = match take_bytes(&mut body, 1)? {
            [0] => Span::Hour,
            [1] => Span::Day,
            _ => return None,
        };
        let start = u32::try_from(take(&mut body)?).ok().filter(|start| start % span.hours() == 0)?;
        let turn = take(&mut body)?;
        let cell = read_parts(body)?;
        spend(left, cell.memory() + subject.len())?;
        book.cells.insert(Key { start, span, server, subject }, Entry { turn, cell });
    }
    bytes.is_empty().then_some(book)
}

fn read_parts(mut bytes: &[u8]) -> Option<Cell> {
    let mut cell = Cell::default();
    while !bytes.is_empty() {
        let kind = *take_bytes(&mut bytes, 1)?.first()?;
        let length = usize::try_from(take(&mut bytes)?).ok()?;
        let mut part = take_bytes(&mut bytes, length)?;
        match kind {
            1 if cell.counts.len() < COUNTS => {
                let id = u16::try_from(take(&mut part)?).ok()?;
                let value = take(&mut part).filter(|value| *value <= MOST)?;
                if value > 0 {
                    cell.counts.insert(id, value);
                }
            }
            2 if cell.hists.len() < HISTS => {
                let id = *take_bytes(&mut part, 1)?.first()?;
                let mut hist = Hist::default();
                let mut at = 0usize;
                while !part.is_empty() {
                    at = at.checked_add(usize::try_from(take(&mut part)?).ok()?).filter(|at| *at < BANDS)?;
                    hist.0[at] = take(&mut part).filter(|count| (1..=MOST).contains(count))?;
                    at += 1;
                }
                if !hist.is_empty() {
                    cell.hists.insert(id, hist);
                }
            }
            3 if cell.tops.len() < TOPS => {
                let id = *take_bytes(&mut part, 1)?.first()?;
                let small = |value: Option<u64>| value.filter(|value| *value <= MOST);
                let mut list = TopList { seen: small(take(&mut part))?, floor: small(take(&mut part))?, items: Vec::new() };
                while !part.is_empty() {
                    if list.items.len() >= HELD {
                        return None;
                    }
                    let name = take_text(&mut part, NAME_BYTES).filter(|name| !name.is_empty())?;
                    let (count, over) = (small(take(&mut part))?, small(take(&mut part))?);
                    list.items.push(Item { name, count, over: Some(over).filter(|over| *over <= count)? });
                }
                if list.seen > 0 {
                    cell.tops.insert(id, list);
                }
            }
            4 if cell.sketches.len() < SKETCHES => {
                let id = *take_bytes(&mut part, 1)?.first()?;
                let mark = take_bytes(&mut part, 8)?.try_into().ok()?;
                let sketch = Sketch::of_bytes(part)?;
                if !sketch.is_empty() {
                    cell.sketches.insert((id, mark), sketch);
                }
            }
            _ => {}
        }
    }
    Some(cell)
}
