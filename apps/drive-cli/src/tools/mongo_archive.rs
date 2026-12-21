//! The head of an archive of mongodump: which databases and collections are in it. A restore into
//! another name needs the old name, and a restore test compares what came back with it.
//!
//! ```text
//! u32 LE 0x8199e26d | BSON document (versions) | BSON document per collection | u32 0xffffffff | data
//! ```

use std::io::{self, Write};

const MAGIC: u32 = 0x8199_e26d;
const END: u32 = 0xffff_ffff;
/// The most bytes of the head: a million collections would not fit, and nobody has them.
const HEAD_MAX: usize = 64 * 1024 * 1024;

/// One collection of the archive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collection {
    pub database: String,
    pub name: String,
    /// `collection`, `view` or `timeseries`; empty in an old archive.
    pub kind: String,
}

/// Takes the first bytes of an archive and stops the read when the head is complete.
#[derive(Default)]
pub struct HeadReader {
    bytes: Vec<u8>,
    pub found: Option<Vec<Collection>>,
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(four))
}

/// The text values of a BSON document by name. `None` for a document this does not understand.
fn texts(doc: &[u8]) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut at = 4;
    loop {
        let kind = *doc.get(at)?;
        at += 1;
        if kind == 0 {
            return Some(out);
        }
        let name_len = doc.get(at..)?.iter().position(|b| *b == 0)?;
        let name = String::from_utf8_lossy(doc.get(at..at + name_len)?).to_string();
        at += name_len + 1;
        let size = match kind {
            0x02 => {
                let len = number(doc, at)? as usize;
                let text = doc.get(at + 4..(at + 4).checked_add(len)?)?;
                out.push((name, String::from_utf8_lossy(text.strip_suffix(&[0])?).to_string()));
                len.checked_add(4)?
            }
            0x01 | 0x09 | 0x11 | 0x12 => 8,
            0x03 | 0x04 => number(doc, at)? as usize,
            0x05 => (number(doc, at)? as usize).checked_add(5)?,
            0x07 => 12,
            0x08 => 1,
            0x0a => 0,
            0x10 => 4,
            0x13 => 16,
            _ => return None,
        };
        at = at.checked_add(size)?;
    }
}

enum Step {
    More,
    Bad,
    Done(Vec<Collection>),
}

fn read(bytes: &[u8]) -> Step {
    let Some(magic) = number(bytes, 0) else { return Step::More };
    if magic != MAGIC {
        return Step::Bad;
    }
    let mut at = 4;
    let mut first = true;
    let mut out = Vec::new();
    loop {
        let Some(length) = number(bytes, at) else { return Step::More };
        if length == END && !first {
            return Step::Done(out);
        }
        let length = length as usize;
        if !(5..=HEAD_MAX).contains(&length) {
            return Step::Bad;
        }
        let Some(doc) = bytes.get(at..at + length) else { return Step::More };
        if !first {
            let Some(values) = texts(doc) else { return Step::Bad };
            let get = |key: &str| values.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default();
            out.push(Collection {
                database: get("db"),
                name: get("collection"),
                kind: get("type"),
            });
        }
        first = false;
        at += length;
    }
}

impl Write for HeadReader {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes.extend_from_slice(buf);
        match read(&self.bytes) {
            Step::More if self.bytes.len() <= HEAD_MAX => Ok(buf.len()),
            Step::More | Step::Bad => Err(io::Error::from(io::ErrorKind::InvalidData)),
            Step::Done(found) => {
                self.found = Some(found);
                Err(io::Error::other("the head is complete"))
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The databases of an archive that are somebody's data, without repeats.
#[must_use]
pub fn databases(found: &[Collection]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for c in found {
        if !matches!(c.database.as_str(), "" | "admin" | "config" | "local") && !names.contains(&c.database) {
            names.push(c.database.clone());
        }
    }
    names
}

/// How many collections of these databases a restore makes.
#[must_use]
pub fn collections(found: &[Collection], databases: &[String]) -> u64 {
    found
        .iter()
        .filter(|c| databases.contains(&c.database) && !c.name.starts_with("system.") && matches!(c.kind.as_str(), "" | "collection"))
        .count() as u64
}

#[cfg(test)]
#[path = "mongo_archive_test.rs"]
mod mongo_archive_test;
