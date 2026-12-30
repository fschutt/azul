//! The partition table of the disk: the one of the image, made longer for the disk that it lies on.
//!
//! The image is about 300 MiB long, and its table (GPT) says so. On a disk of 2 TB the table has to name the new end, its copy has to lie there, and one
//! more partition can follow for the data. All numbers in the table are counted in sectors of 512 bytes.

use azlin_orders::Rng;
use azlin_proto::node_toml::labels::{BOOT_DATA_PARTLABEL, DATA_START_SECTOR};

/// The length of a sector, in bytes.
pub const SECTOR: u64 = 512;
/// The first sector is for old computers, the second is the head of the table, and 32 with 128 entries follow. At the end of the disk lies the copy:
/// the entries, and the head as the last sector.
const FIRST_SECTORS: usize = 34;
const LAST_SECTORS: usize = 33;
const ENTRY: usize = 128;
const ENTRIES: usize = 128;
/// The data partition is the third one. The image has two.
const DATA_AT: usize = 2;
/// A partition for Linux, `0FC63DAF-8483-4772-8E79-3D69D8477DE4`, as it stands on a disk.
const LINUX: [u8; 16] = [
    0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4,
];

/// The table of an image, as it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// The first sectors of the image.
    first: Vec<u8>,
    /// The last sector that a partition of the image has.
    end: u64,
}

fn name_of(entry: &[u8]) -> String {
    let units: Vec<u16> = entry[56..ENTRY]
        .chunks_exact(2)
        .map(|two| u16::from_le_bytes([two[0], two[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// The table for one disk: two pieces, and where each belongs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub first: Vec<u8>,
    pub last: Vec<u8>,
    /// Where `last` begins, in bytes from the start of the disk.
    pub last_at: u64,
    /// The data partition, as `(start, bytes)`.
    pub data: Option<(u64, u64)>,
}

/// Whether the disk gets a partition for data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Data {
    None,
    /// A new one, from sector [`DATA_START_SECTOR`] to the end of the disk. It has to be at least this long, in bytes.
    Fresh {
        least: u64,
    },
    /// The one that lies there already, however long it is.
    Kept,
}

/// Why there is no table for this disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTable {
    /// The disk ends before the image does.
    ImageTooLong,
    /// The disk ends too early for the data.
    NoRoomForData,
    /// The machine gives no random numbers, and each partition has a random id.
    NoRandom,
}

fn number<const N: usize>(from: &[u8], at: usize) -> Option<[u8; N]> {
    from.get(at..at + N)?.try_into().ok()
}

fn long(from: &[u8], at: usize) -> Option<u64> {
    number(from, at).map(u64::from_le_bytes)
}

fn short(from: &[u8], at: usize) -> Option<u32> {
    number(from, at).map(u32::from_le_bytes)
}

fn put(into: &mut [u8], at: usize, bytes: &[u8]) {
    into[at..at + bytes.len()].copy_from_slice(bytes);
}

/// The sum over the head, for which its own field counts as zero.
fn head_sum(head: &[u8]) -> u32 {
    let mut head = head[..92].to_vec();
    put(&mut head, 16, &[0; 4]);
    crc32fast::hash(&head)
}

const S: usize = SECTOR as usize;

impl Table {
    /// Reads the table at the start of an image. `None` when there is none in the usual form, or one of its sums is wrong.
    #[must_use]
    pub fn of(image: &[u8]) -> Option<Table> {
        let first = image.get(..FIRST_SECTORS * S)?.to_vec();
        let (head, entries) = (&first[S..2 * S], &first[2 * S..]);
        let usual = head.starts_with(b"EFI PART")
            && short(head, 12) == Some(92)
            && long(head, 72) == Some(2)
            && short(head, 80) == u32::try_from(ENTRIES).ok()
            && short(head, 84) == u32::try_from(ENTRY).ok()
            && short(head, 16) == Some(head_sum(head))
            && short(head, 88) == Some(crc32fast::hash(entries));
        let is_used = |entry: &&[u8]| entry[..16].iter().any(|byte| *byte != 0);
        let end = entries
            .chunks_exact(ENTRY)
            .filter(is_used)
            .map(|entry| long(entry, 40))
            .max()
            .flatten()?;
        usual.then_some(Table { first, end })
    }

    /// The partition with this name, as `(start, bytes)`. `None` when there is none, or more than one.
    #[must_use]
    pub fn partition(&self, name: &str) -> Option<(u64, u64)> {
        let mut same = self.first[2 * S..]
            .chunks_exact(ENTRY)
            .filter(|entry| name_of(entry) == name);
        let (entry, None) = (same.next()?, same.next()) else {
            return None;
        };
        let (start, end) = (long(entry, 32)?, long(entry, 40)?);
        let sectors = end.checked_sub(start)?.checked_add(1)?;
        Some((start.checked_mul(SECTOR)?, sectors.checked_mul(SECTOR)?))
    }

    /// The same table for a disk of `bytes`.
    ///
    /// # Errors
    ///
    /// [`NoTable`].
    pub fn for_disk(&self, bytes: u64, data: Data, rng: &mut dyn Rng) -> Result<Made, NoTable> {
        let sectors = bytes / SECTOR;
        let last_sector = sectors.checked_sub(1).ok_or(NoTable::ImageTooLong)?;
        let last_usable = last_sector
            .checked_sub(LAST_SECTORS as u64)
            .ok_or(NoTable::ImageTooLong)?;
        if self.end > last_usable {
            return Err(NoTable::ImageTooLong);
        }
        let mut first = self.first.clone();
        // the first sector tells old programs that the whole disk is taken. A disk can be longer than its field can say
        if first[446 + 4] == 0xee {
            put(
                &mut first,
                446 + 12,
                &u32::try_from(last_sector).unwrap_or(u32::MAX).to_le_bytes(),
            );
        }
        // both ends of a partition are looked at for zeros, each 1 MiB
        let ends = 2 << 20;
        let least = match data {
            Data::None => None,
            Data::Fresh { least } => Some(least.max(ends)),
            Data::Kept => Some(ends),
        };
        let data = match least {
            None => None,
            Some(least) => {
                let entry = 2 * S + DATA_AT * ENTRY;
                let is_free = first[entry..entry + ENTRY].iter().all(|byte| *byte == 0);
                let has_room = DATA_START_SECTOR + least.div_ceil(SECTOR) <= last_usable + 1;
                if !is_free || self.end >= DATA_START_SECTOR || !has_room {
                    return Err(NoTable::NoRoomForData);
                }
                let mut id = [0; 16];
                rng.fill(&mut id).map_err(|_| NoTable::NoRandom)?;
                // the bits that say that an id is a random one
                id[7] = (id[7] & 0x0f) | 0x40;
                id[8] = (id[8] & 0x3f) | 0x80;
                put(&mut first, entry, &LINUX);
                put(&mut first, entry + 16, &id);
                put(&mut first, entry + 32, &DATA_START_SECTOR.to_le_bytes());
                put(&mut first, entry + 40, &last_usable.to_le_bytes());
                for (letter, unit) in BOOT_DATA_PARTLABEL.encode_utf16().enumerate() {
                    put(&mut first, entry + 56 + 2 * letter, &unit.to_le_bytes());
                }
                Some((
                    DATA_START_SECTOR * SECTOR,
                    (last_usable + 1 - DATA_START_SECTOR) * SECTOR,
                ))
            }
        };
        let entries = first[2 * S..].to_vec();
        let head = |mine: u64, other: u64, entries_at: u64| {
            let mut head = first[S..2 * S].to_vec();
            for (at, value) in [(24, mine), (32, other), (48, last_usable), (72, entries_at)] {
                put(&mut head, at, &value.to_le_bytes());
            }
            put(&mut head, 88, &crc32fast::hash(&entries).to_le_bytes());
            let sum = head_sum(&head);
            put(&mut head, 16, &sum.to_le_bytes());
            head
        };
        let (front, back) = (
            head(1, last_sector, 2),
            head(last_sector, 1, last_usable + 1),
        );
        put(&mut first, S, &front);
        Ok(Made {
            first,
            last: [entries, back].concat(),
            last_at: (last_usable + 1) * SECTOR,
            data,
        })
    }
}

#[cfg(test)]
#[path = "table_test.rs"]
mod table_test;
