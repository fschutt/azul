//! Writing to a disk, and looking whether the disk has it.
//!
//! Everything was checked before. From the first byte on, what was on the disk is gone, and an error is [`Unusable`].

use std::{
    fs::File,
    io::{self, Read, Seek as _, SeekFrom, Write as _},
};

use azlin_orders::{Digest, Zeroizing};
use azul_crypto::hash::{HashAlg, Hasher};

use super::{
    content::END,
    image::{Image, FIRST},
    settings::Settings,
    system::{Source, System},
    table::Made,
};
use crate::Unusable;

/// How much is read or written at once.
const PIECE: usize = 1 << 20;
/// The disk itself reads only into memory that begins at such a number.
const EVEN: usize = 4096;

/// Memory that a disk can read into.
struct Buffer {
    bytes: Vec<u8>,
    from: usize,
}

impl Buffer {
    fn new() -> Buffer {
        let bytes = vec![0; PIECE + EVEN];
        let from = bytes.as_ptr().align_offset(EVEN).min(EVEN);
        Buffer { bytes, from }
    }

    fn piece(&mut self, length: usize) -> &mut [u8] {
        &mut self.bytes[self.from..self.from + length]
    }
}

fn write_at(mut disk: &File, at: u64, bytes: &[u8]) -> io::Result<()> {
    disk.seek(SeekFrom::Start(at))?;
    disk.write_all(bytes)
}

/// Reads the disk itself from `at`, and hands on each piece. `length` is a number of whole sectors.
fn each_piece(
    system: &dyn System,
    mut disk: &File,
    at: u64,
    length: u64,
    mut take: impl FnMut(&[u8]),
) -> io::Result<()> {
    system.read_from(disk, Source::Disk)?;
    let (mut buffer, mut left) = (Buffer::new(), length);
    disk.seek(SeekFrom::Start(at))?;
    let read = loop {
        if left == 0 {
            break Ok(());
        }
        let piece = buffer.piece(usize::try_from(left).unwrap_or(PIECE).min(PIECE));
        if let Err(error) = disk.read_exact(piece) {
            break Err(error);
        }
        take(piece);
        left -= piece.len() as u64;
    };
    // the next write is one of any length again
    system.read_from(disk, Source::Memory)?;
    read
}

/// Whether the disk has exactly `bytes` at this place.
fn has(system: &dyn System, disk: &File, at: u64, bytes: &[u8]) -> Result<(), Unusable> {
    // it can be the settings of a server, which hold a secret
    let mut found = Zeroizing::new(Vec::with_capacity(bytes.len()));
    each_piece(system, disk, at, bytes.len() as u64, |piece| {
        found.extend_from_slice(piece)
    })
    .map_err(|_| Unusable::NotReadBack)?;
    if found[..] == *bytes {
        Ok(())
    } else {
        Err(Unusable::Differs)
    }
}

/// Writes these pieces, waits until the disk has them, and reads them back.
fn write_all(system: &dyn System, disk: &File, pieces: &[(u64, &[u8])]) -> Result<(), Unusable> {
    pieces
        .iter()
        .try_for_each(|(at, bytes)| write_at(disk, *at, bytes))
        .and_then(|()| disk.sync_all())
        .map_err(|_| Unusable::NotWritten)?;
    pieces
        .iter()
        .try_for_each(|(at, bytes)| has(system, disk, *at, bytes))
}

fn pieces_of(image: &Image<'_>, disk: &File) -> io::Result<()> {
    // a server that loses its power in the middle finds no partition table, and does not start half an image
    write_at(disk, 0, &vec![0; FIRST])?;
    disk.sync_all()?;
    let mut unpacked = image.unpacked()?;
    unpacked.read_exact(&mut vec![0; FIRST])?;
    let (mut at, mut piece) = (FIRST as u64, vec![0; PIECE]);
    while at < image.bytes {
        let length = usize::try_from(image.bytes - at)
            .unwrap_or(PIECE)
            .min(PIECE);
        unpacked.read_exact(&mut piece[..length])?;
        write_at(disk, at, &piece[..length])?;
        at += length as u64;
    }
    disk.sync_all()?;
    write_at(disk, 0, &image.first)?;
    disk.sync_all()
}

/// Writes the image, and compares what the disk has then with what was checked.
///
/// # Errors
///
/// [`Unusable`].
pub fn image(system: &dyn System, disk: &File, image: &Image<'_>) -> Result<(), Unusable> {
    pieces_of(image, disk).map_err(|_| Unusable::NotWritten)?;
    let mut hasher = Hasher::new(HashAlg::Sha384);
    each_piece(system, disk, 0, image.bytes, |piece| hasher.update(piece))
        .map_err(|_| Unusable::NotReadBack)?;
    match <[u8; 48]>::try_from(hasher.finalize().bytes) {
        Ok(found) if Digest(found) == image.sha384 => Ok(()),
        Ok(_) => Err(Unusable::Differs),
        Err(_) => Err(Unusable::NotReadBack),
    }
}

/// Writes the settings over the two files of the boot partition.
///
/// # Errors
///
/// [`Unusable`].
pub fn settings(system: &dyn System, disk: &File, settings: &Settings) -> Result<(), Unusable> {
    let pieces: Vec<(u64, &[u8])> = settings
        .writes
        .iter()
        .map(|(at, bytes)| (*at, &bytes[..]))
        .collect();
    write_all(system, disk, &pieces)
}

/// Writes the partition table with its copy. `blank`: the ends of the data partition become zeros first.
///
/// # Errors
///
/// [`Unusable::NoTable`].
pub fn table(
    system: &dyn System,
    disk: &File,
    made: &Made,
    blank: &[(u64, u64)],
) -> Result<(), Unusable> {
    zeros(system, disk, blank)
        .and_then(|()| {
            write_all(
                system,
                disk,
                &[(made.last_at, &made.last), (0, &made.first)],
            )
        })
        .map_err(|_| Unusable::NoTable)
}

/// Makes the first and the last MiB of each of these places zeros. A place is `(start, bytes)`.
///
/// # Errors
///
/// [`Unusable`].
pub fn zeros(system: &dyn System, disk: &File, places: &[(u64, u64)]) -> Result<(), Unusable> {
    let zeros = vec![0; usize::try_from(END).unwrap_or(FIRST)];
    let mut pieces: Vec<(u64, &[u8])> = Vec::new();
    for (start, bytes) in places {
        let end = zeros
            .len()
            .min(usize::try_from(*bytes).unwrap_or(usize::MAX));
        pieces.push((*start, &zeros[..end]));
        pieces.push((start + (bytes - end as u64), &zeros[..end]));
    }
    write_all(system, disk, &pieces)
}
