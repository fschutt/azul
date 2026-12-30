//! Takes the program out of its archive, a `.tar.gz`.
//!
//! ```text
//! | header: "stalwart", 0000755, 00000000000 (octal length), '0', checksum | 200 MB, filled up to 512 bytes | header: "LICENSE" ... | zeros |
//! ```
//!
//! Only one file of the archive reaches the disk, under a name that this program chooses. A name in the archive is compared and never used as a path. An
//! archive with a link, a device or two such programs is refused as a whole.

use std::io::{self, Read, Write};

use flate2::read::GzDecoder;

const BLOCK: usize = 512;
/// The program of 1.4.0 has 190 MB.
const UNPACKED_MOST: u64 = 512 << 20;
const ENTRIES_MOST: usize = 64;
const PROGRAM: &[u8] = b"stalwart";

/// Why there is no program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoProgram {
    /// It is no archive as this one, with exactly one mail server in it.
    Archive,
    NoRoom,
    NotWritten,
}

fn unread(_: io::Error) -> NoProgram {
    NoProgram::Archive
}

/// A number in a header: octal digits, with spaces or a zero byte around them.
fn number(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?.trim_matches(['\0', ' ']);
    if text.is_empty() || !text.bytes().all(|byte| (b'0'..=b'7').contains(&byte)) {
        return None;
    }
    u64::from_str_radix(text, 8).ok()
}

/// What an entry of the archive is.
enum Entry {
    Program(u64),
    Other(u64),
    Folder,
    End,
}

fn entry(header: &[u8; BLOCK]) -> Result<Entry, NoProgram> {
    if header.iter().all(|byte| *byte == 0) {
        return Ok(Entry::End);
    }
    let stands = number(&header[148..156]).ok_or(NoProgram::Archive)?;
    // the field of the checksum counts as spaces
    let sum: u64 = header.iter().enumerate().map(|(at, byte)| if (148..156).contains(&at) { 32 } else { u64::from(*byte) }).sum();
    if sum != stands {
        return Err(NoProgram::Archive);
    }
    let length = number(&header[124..136]).ok_or(NoProgram::Archive)?;
    let name = header[..100].split(|byte| *byte == 0).next().unwrap_or_default();
    match header[156] {
        b'5' if length == 0 => Ok(Entry::Folder),
        b'0' | 0 if name.rsplit(|byte| *byte == b'/').next() == Some(PROGRAM) => Ok(Entry::Program(length)),
        b'0' | 0 => Ok(Entry::Other(length)),
        // a link, a device, or a header of a newer form that gives the next entry another name and length
        _ => Err(NoProgram::Archive),
    }
}

/// Copies `length` bytes, and passes over the zeros that fill the last block.
fn copy(from: &mut impl Read, to: &mut impl Write, length: u64) -> Result<(), NoProgram> {
    let mut left = length;
    let mut buffer = vec![0_u8; 64 << 10];
    while left > 0 {
        let most = usize::try_from(left).unwrap_or(usize::MAX).min(buffer.len());
        let part = &mut buffer[..most];
        from.read_exact(part).map_err(unread)?;
        to.write_all(part).map_err(|error| match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => NoProgram::NoRoom,
            _ => NoProgram::NotWritten,
        })?;
        left -= most as u64;
    }
    let rest = usize::try_from(length % BLOCK as u64).map_err(|_| NoProgram::Archive)?;
    if rest > 0 {
        from.read_exact(&mut [0_u8; BLOCK][rest..]).map_err(unread)?;
    }
    Ok(())
}

/// Writes the program of `archive` into `program`.
pub fn unpack(archive: impl Read, program: &mut impl Write) -> Result<(), NoProgram> {
    let mut archive = GzDecoder::new(archive);
    let mut unpacked = 0_u64;
    let mut found = false;
    for _ in 0..ENTRIES_MOST {
        let mut header = [0_u8; BLOCK];
        archive.read_exact(&mut header).map_err(unread)?;
        let entry = entry(&header)?;
        let length = match entry {
            Entry::Program(length) | Entry::Other(length) => length,
            Entry::Folder | Entry::End => 0,
        };
        unpacked = unpacked.saturating_add(length);
        if unpacked > UNPACKED_MOST {
            return Err(NoProgram::Archive);
        }
        match entry {
            Entry::Program(length) if length > 0 && !found => {
                copy(&mut archive, program, length)?;
                found = true;
            }
            Entry::Program(_) => return Err(NoProgram::Archive),
            Entry::Other(length) => copy(&mut archive, &mut io::sink(), length)?,
            Entry::Folder => {}
            Entry::End => return if found { Ok(()) } else { Err(NoProgram::Archive) },
        }
    }
    Err(NoProgram::Archive)
}

#[cfg(test)]
#[path = "archive_test.rs"]
pub(super) mod archive_test;
