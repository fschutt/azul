//! Finds a file in a FAT32 file system, and says where on the disk its bytes lie.
//!
//! The image has two files that every server gets with another content: its settings and the menu of its boot loader. They keep their length, so their
//! bytes are written over where they are, and nothing else of the file system changes. No partition is mounted for this: a rescue system may not know
//! the file system, and may do something of its own with a partition that appears.
//!
//! The words of the format: the file system is made of clusters, which are all of one length. The table (FAT) has one number for each cluster: the next
//! one of the same file. A folder is a file of entries, each 32 bytes long.

use std::{fs::File, io};

use super::{disks::read_at, table::SECTOR};

/// The longest folder that is read, in bytes. The folders of the image have a few entries.
const FOLDER_MOST: u64 = 64 << 10;
/// A number in the table has 28 bits. From this one on it says that the file ends here.
const END: u32 = 0x0fff_fff8;
const ENTRY: usize = 32;
const FOLDER: u8 = 0x10;
/// The kind of an entry that holds a part of a long name.
const LONG_NAME: u8 = 0x0f;

/// One piece of a file: `(start, bytes)`, counted from the start of the disk.
pub type Piece = (u64, u64);

pub struct Fat<'a> {
    disk: &'a File,
    /// Where the table and the first cluster begin, in bytes from the start of the disk.
    table: u64,
    clusters: u64,
    /// The length of a cluster, in bytes.
    cluster: u64,
    /// The number behind the last cluster.
    behind: u32,
    root: u32,
}

/// An entry of a folder.
struct Entry {
    name: String,
    is_folder: bool,
    first: u32,
    bytes: u64,
}

fn two(from: &[u8], at: usize) -> u64 {
    from.iter()
        .skip(at)
        .take(2)
        .rev()
        .fold(0, |sum, byte| (sum << 8) | u64::from(*byte))
}

fn four(from: &[u8], at: usize) -> u64 {
    two(from, at) | (two(from, at + 2) << 16)
}

fn broken<T>() -> io::Result<T> {
    Err(io::ErrorKind::InvalidData.into())
}

/// The letters of a long name that one entry holds.
fn letters(entry: &[u8]) -> impl Iterator<Item = u16> + '_ {
    [1..11, 14..26, 28..32]
        .into_iter()
        .flatten()
        .step_by(2)
        .map(|at| u16::try_from(two(entry, at)).unwrap_or(0))
}

/// `KERNEL  TXT` is `KERNEL.TXT`.
fn short_name(entry: &[u8]) -> String {
    let part = |from: &[u8]| String::from_utf8_lossy(from).trim_end().to_string();
    match (part(&entry[..8]), part(&entry[8..11])) {
        (name, end) if end.is_empty() => name,
        (name, end) => format!("{name}.{end}"),
    }
}

fn entries(folder: &[u8]) -> Vec<Entry> {
    let (mut found, mut long) = (Vec::new(), Vec::new());
    for entry in folder.chunks_exact(ENTRY) {
        match (entry[0], entry[11] & 0x3f) {
            // nothing follows
            (0, _) => break,
            // it was deleted
            (0xe5, _) => long.clear(),
            // the pieces of a long name stand before the entry, the last piece first
            (_, LONG_NAME) => long.insert(0, letters(entry).collect::<Vec<_>>()),
            (_, kind) => {
                let units: Vec<u16> = long
                    .concat()
                    .into_iter()
                    .take_while(|unit| *unit != 0)
                    .collect();
                found.push(Entry {
                    name: if units.is_empty() {
                        short_name(entry)
                    } else {
                        String::from_utf16_lossy(&units)
                    },
                    is_folder: kind & FOLDER != 0,
                    first: u32::try_from((two(entry, 20) << 16) | two(entry, 26))
                        .unwrap_or(u32::MAX),
                    bytes: four(entry, 28),
                });
                long.clear();
            }
        }
    }
    found
}

impl<'a> Fat<'a> {
    /// The file system that begins at `start` and has `bytes` bytes.
    ///
    /// # Errors
    ///
    /// The disk did not give it, or there is no FAT32 there.
    pub fn at(disk: &'a File, start: u64, bytes: u64) -> io::Result<Fat<'a>> {
        let head = read_at(disk, start, SECTOR)?;
        let is_ours = two(&head, 11) == SECTOR
            && head[82..].starts_with(b"FAT32")
            && head[510..] == [0x55, 0xaa]
            // the older kinds of FAT have a number here
            && two(&head, 22) == 0;
        let (in_cluster, reserved, tables, of_table, sectors) = (
            u64::from(head[13]),
            two(&head, 14),
            u64::from(head[16]),
            four(&head, 36),
            four(&head, 32),
        );
        let before = reserved + tables * of_table;
        if !is_ours
            || in_cluster == 0
            || before >= sectors
            || sectors.saturating_mul(SECTOR) > bytes
        {
            return broken();
        }
        // the first cluster has the number 2, and there are no more than the table has numbers for
        let behind = ((sectors - before) / in_cluster + 2).min(of_table * SECTOR / 4);
        Ok(Fat {
            disk,
            table: start + reserved * SECTOR,
            clusters: start + before * SECTOR,
            cluster: in_cluster * SECTOR,
            behind: u32::try_from(behind).unwrap_or(END).min(END),
            root: u32::try_from(four(&head, 44)).unwrap_or(0),
        })
    }

    /// Where the file or folder lies that begins with the cluster `first`. `bytes` is its length. A folder has none, and ends with its last cluster.
    fn pieces(&self, first: u32, bytes: Option<u64>) -> io::Result<Vec<Piece>> {
        let most = bytes.unwrap_or(FOLDER_MOST).div_ceil(self.cluster);
        let (mut pieces, mut next, mut left) =
            (Vec::<Piece>::new(), first, bytes.unwrap_or(FOLDER_MOST));
        for _ in 0..most {
            if next < 2 || next >= self.behind {
                return broken();
            }
            let at = self.clusters + u64::from(next - 2) * self.cluster;
            let length = left.min(self.cluster);
            match pieces.last_mut() {
                Some((start, bytes)) if *start + *bytes == at => *bytes += length,
                Some(_) | None => pieces.push((at, length)),
            }
            left -= length;
            let number = read_at(self.disk, self.table + u64::from(next) * 4, 4)?;
            next = u32::try_from(four(&number, 0) & 0x0fff_ffff).unwrap_or(0);
            if next >= END {
                break;
            }
        }
        match (next >= END, left, bytes) {
            // the last cluster is the one that the length says, or a folder ends where it likes
            (true, 0, _) | (true, _, None) => Ok(pieces),
            (true, _, Some(_)) | (false, _, _) => broken(),
        }
    }

    fn read(&self, pieces: &[Piece]) -> io::Result<Vec<u8>> {
        pieces
            .iter()
            .map(|(at, bytes)| read_at(self.disk, *at, *bytes))
            .collect::<io::Result<Vec<_>>>()
            .map(|pieces| pieces.concat())
    }

    /// The pieces of the file with this path, for example `["azlin", "node.json"]`, and what is in it. FAT knows no difference between `a` and `A`.
    ///
    /// # Errors
    ///
    /// The disk did not give it, or there is no such file.
    pub fn file(&self, path: &[&str], bytes: u64) -> io::Result<(Vec<Piece>, Vec<u8>)> {
        let mut folder = self.root;
        for (at, name) in path.iter().enumerate() {
            let read = self.read(&self.pieces(folder, None)?)?;
            let mut same = entries(&read)
                .into_iter()
                .filter(|entry| entry.name.eq_ignore_ascii_case(name));
            let (Some(entry), None) = (same.next(), same.next()) else {
                return Err(io::ErrorKind::NotFound.into());
            };
            let is_last = at + 1 == path.len();
            match (is_last, entry.is_folder) {
                (false, true) => folder = entry.first,
                (true, false) if entry.bytes == bytes => {
                    let pieces = self.pieces(entry.first, Some(bytes))?;
                    let read = self.read(&pieces)?;
                    return Ok((pieces, read));
                }
                (true, _) | (false, false) => return broken(),
            }
        }
        broken()
    }
}

#[cfg(test)]
#[path = "fat_test.rs"]
mod fat_test;
