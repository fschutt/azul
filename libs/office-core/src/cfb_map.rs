//! Where the bytes of a stream of a compound file lie in the file, so that they can be read and written back in place.
//!
//! A compound file (`.doc`, `.xls`, `.ppt`) is a small file system: sectors, a table that chains them (the FAT), a directory, and a mini
//! stream for what is smaller than 4096 bytes. The readers of the apps only read. A decrypted workbook has to go back into the file it
//! came from, in the same sectors and the same length, so that the reader of the workbook finds a plain stream and nothing else changed.
//! Everything here is checked against the length of the file, and every chain is followed at most as often as the table has entries, so a
//! damaged or hostile file is an error and never a loop or an index out of range.

static SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;
/// The highest number a sector may have; the values above it mean "free", "end", or a sector of the tables themselves.
const LAST_SECTOR: u32 = 0xFFFF_FFFA;
const DIRECTORY_ENTRY: usize = 128;
const MINI_SECTOR: usize = 64;
const DAMAGED: &str = "the compound file is damaged";

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The pieces of the file that hold one stream, in the order of the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pieces {
    /// Offset in the file, length.
    list: Vec<(usize, usize)>,
    len: usize,
}

impl Pieces {
    /// The length of the stream.
    #[cfg(any(test, feature = "crypto"))]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The first `max` bytes of the stream (all of it when it is shorter).
    pub(crate) fn read(&self, bytes: &[u8], max: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len.min(max));
        for &(at, len) in &self.list {
            let take = len.min(max - out.len());
            out.extend_from_slice(&bytes[at..at + take]);
            if out.len() == max {
                break;
            }
        }
        out
    }

    /// Writes `data` over the stream, from its first byte; `data` is no longer than the stream.
    #[cfg(any(test, feature = "crypto"))]
    pub(crate) fn write(&self, bytes: &mut [u8], data: &[u8]) {
        let mut done = 0;
        for &(at, len) in &self.list {
            let take = len.min(data.len() - done);
            bytes[at..at + take].copy_from_slice(&data[done..done + take]);
            done += take;
            if done == data.len() {
                break;
            }
        }
    }
}

struct Compound<'a> {
    bytes: &'a [u8],
    shift: u32,
    fat: Vec<u32>,
}

impl Compound<'_> {
    fn sector_size(&self) -> usize {
        1usize << self.shift
    }

    /// The offset in the file of the sector `sector`, when the whole sector lies in the file.
    fn offset(&self, sector: u32) -> Option<usize> {
        if sector > LAST_SECTOR {
            return None;
        }
        let at = (sector as usize + 1).checked_shl(self.shift)?;
        (at.checked_add(self.sector_size())? <= self.bytes.len()).then_some(at)
    }

    /// The sectors of the chain that starts at `start`, through the table `table`.
    fn chain(&self, table: &[u32], start: u32) -> Result<Vec<u32>, &'static str> {
        let mut out = Vec::new();
        let mut at = start;
        while at != END_OF_CHAIN {
            if at > LAST_SECTOR || out.len() > table.len() {
                return Err(DAMAGED);
            }
            out.push(at);
            at = *table.get(at as usize).ok_or(DAMAGED)?;
        }
        Ok(out)
    }

    /// The numbers a table of sectors holds.
    fn table(&self, sectors: &[u32]) -> Result<Vec<u32>, &'static str> {
        let mut out = Vec::with_capacity(sectors.len() * (self.sector_size() / 4));
        for &sector in sectors {
            let at = self.offset(sector).ok_or(DAMAGED)?;
            let raw = &self.bytes[at..at + self.sector_size()];
            out.extend(raw.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)));
        }
        Ok(out)
    }

    /// The pieces of the file of a stream whose sectors are `sectors`, cut to `size` bytes.
    fn pieces(&self, sectors: &[u32], size: usize) -> Result<Pieces, &'static str> {
        if sectors.len() * self.sector_size() < size {
            return Err(DAMAGED);
        }
        let mut list = Vec::with_capacity(sectors.len());
        let mut left = size;
        for &sector in sectors {
            if left == 0 {
                break;
            }
            let at = self.offset(sector).ok_or(DAMAGED)?;
            let len = left.min(self.sector_size());
            list.push((at, len));
            left -= len;
        }
        Ok(Pieces { list, len: size })
    }
}

/// The pieces of the stream called `name` (a stream of the root, compared as the compound file does, without regard to case), or `None`
/// when the file has no such stream.
pub(crate) fn find(bytes: &[u8], name: &str) -> Result<Option<Pieces>, &'static str> {
    if bytes.len() < 512 || bytes[..8] != SIGNATURE || le16(bytes, 0x1C) != Some(0xFFFE) {
        return Err(DAMAGED);
    }
    let shift = u32::from(le16(bytes, 0x1E).ok_or(DAMAGED)?);
    if !(shift == 9 || shift == 12) || le16(bytes, 0x20) != Some(6) {
        return Err(DAMAGED);
    }
    let sector_size = 1usize << shift;
    let max_sectors = bytes.len() / sector_size + 1;
    let fat_count = le32(bytes, 0x2C).ok_or(DAMAGED)? as usize;
    let first_dir = le32(bytes, 0x30).ok_or(DAMAGED)?;
    let cutoff = le32(bytes, 0x38).ok_or(DAMAGED)? as usize;
    let first_mini_fat = le32(bytes, 0x3C).ok_or(DAMAGED)?;
    let first_difat = le32(bytes, 0x44).ok_or(DAMAGED)?;
    let difat_count = le32(bytes, 0x48).ok_or(DAMAGED)? as usize;
    if fat_count > max_sectors || difat_count > max_sectors {
        return Err(DAMAGED);
    }
    // the sectors of the FAT: 109 in the header, the rest in the sectors of the DIFAT
    let mut fat_sectors: Vec<u32> = (0..109).filter_map(|i| le32(bytes, 0x4C + 4 * i)).take_while(|&s| s != FREE).collect();
    let mut compound = Compound { bytes, shift, fat: Vec::new() };
    let mut difat = first_difat;
    for _ in 0..difat_count {
        if difat > LAST_SECTOR {
            break;
        }
        let at = compound.offset(difat).ok_or(DAMAGED)?;
        let entries = sector_size / 4 - 1;
        fat_sectors.extend((0..entries).filter_map(|i| le32(bytes, at + 4 * i)).take_while(|&s| s != FREE));
        difat = le32(bytes, at + 4 * entries).ok_or(DAMAGED)?;
    }
    if fat_sectors.len() > max_sectors {
        return Err(DAMAGED);
    }
    compound.fat = compound.table(&fat_sectors)?;

    // the directory
    let dir_sectors = compound.chain(&compound.fat, first_dir)?;
    let directory: Vec<u8> = {
        let mut raw = Vec::with_capacity(dir_sectors.len() * sector_size);
        for &sector in &dir_sectors {
            let at = compound.offset(sector).ok_or(DAMAGED)?;
            raw.extend_from_slice(&bytes[at..at + sector_size]);
        }
        raw
    };
    let entry = |index: usize| -> Option<(String, u8, u32, u64)> {
        let raw = directory.get(index * DIRECTORY_ENTRY..(index + 1) * DIRECTORY_ENTRY)?;
        let name_bytes = usize::from(le16(raw, 0x40)?).checked_sub(2)?.min(62);
        let units: Vec<u16> = raw[..name_bytes].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let entry_type = raw[0x42];
        let start = le32(raw, 0x74)?;
        // a file of the first version of the format keeps only the low half of the size
        let size = if shift == 9 { u64::from(le32(raw, 0x78)?) } else { le64(raw, 0x78)? };
        Some((String::from_utf16_lossy(&units), entry_type, start, size))
    };
    let (_, root_type, root_start, root_size) = entry(0).ok_or(DAMAGED)?;
    if root_type != 5 {
        return Err(DAMAGED);
    }
    let wanted = name.to_lowercase();
    let mut found = None;
    for index in 1..directory.len() / DIRECTORY_ENTRY {
        if let Some((entry_name, 2, start, size)) = entry(index) {
            if entry_name.to_lowercase() == wanted {
                found = Some((start, size));
                break;
            }
        }
    }
    let Some((start, size)) = found else { return Ok(None) };
    let size = usize::try_from(size).map_err(|_| DAMAGED)?;
    if size > bytes.len() {
        return Err(DAMAGED);
    }
    if size >= cutoff {
        let sectors = compound.chain(&compound.fat, start)?;
        return compound.pieces(&sectors, size).map(Some);
    }
    // a small stream lies in the mini stream, which is a stream of the root
    let mini_sectors = compound.chain(&compound.fat, first_mini_fat)?;
    let mini_fat = compound.table(&mini_sectors)?;
    let chain = compound.chain(&mini_fat, start)?;
    if chain.len() * MINI_SECTOR < size {
        return Err(DAMAGED);
    }
    let container_size = usize::try_from(root_size).map_err(|_| DAMAGED)?;
    let container = compound.chain(&compound.fat, root_start)?;
    if container.len() * sector_size < container_size {
        return Err(DAMAGED);
    }
    let mut list = Vec::with_capacity(chain.len());
    let mut left = size;
    for mini in chain {
        if left == 0 {
            break;
        }
        let in_container = (mini as usize).checked_mul(MINI_SECTOR).ok_or(DAMAGED)?;
        if in_container + MINI_SECTOR > container_size {
            return Err(DAMAGED);
        }
        let sector = *container.get(in_container / sector_size).ok_or(DAMAGED)?;
        let at = compound.offset(sector).ok_or(DAMAGED)? + in_container % sector_size;
        let len = left.min(MINI_SECTOR);
        list.push((at, len));
        left -= len;
    }
    Ok(Some(Pieces { list, len: size }))
}

/// A compound file that holds the one stream `data` under the name `name`, for a reader that opens nothing else. Zeros fill the stream up
/// to 4096 bytes: a shorter one would need a mini stream. `None` when `data` is larger than the one table of sectors in the header can
/// name (456 MiB).
#[cfg(feature = "calamine")]
pub(crate) fn holding(name: &str, mut data: Vec<u8>) -> Option<Vec<u8>> {
    const SECTOR: usize = 4096;
    const PER_SECTOR: usize = SECTOR / 4;
    const TABLE: u32 = 0xFFFF_FFFD;
    if data.len() < SECTOR {
        data.resize(SECTOR, 0);
    }
    let data_sectors = data.len().div_ceil(SECTOR);
    // the sectors: the table, the directory (one), the stream
    let mut tables = 1;
    while (tables + 1 + data_sectors).div_ceil(PER_SECTOR) > tables {
        tables += 1;
    }
    if tables > 109 {
        return None;
    }
    let (directory, first) = (u32::try_from(tables).ok()?, u32::try_from(tables + 1).ok()?);
    let end = first.checked_add(u32::try_from(data_sectors).ok()?)?;

    let mut file = Vec::with_capacity((2 + tables + data_sectors) * SECTOR);
    file.extend_from_slice(&SIGNATURE);
    file.resize(0x18, 0);
    // version 4 (sectors of 4096 bytes) and the mark of the byte order; sectors and small sectors as powers of two
    for word in [0x3E, 4, 0xFFFE, 12, 6u16] {
        file.extend_from_slice(&word.to_le_bytes());
    }
    file.resize(0x28, 0);
    // sectors of the directory, of the table, the first of the directory, no transactions, the smallest stream with sectors of its own, no
    // small sectors and no further table
    for long in [1, directory, directory, 0, 4096, END_OF_CHAIN, 0, END_OF_CHAIN, 0] {
        file.extend_from_slice(&long.to_le_bytes());
    }
    for i in 0..109 {
        file.extend_from_slice(&if i < directory { i } else { FREE }.to_le_bytes());
    }
    file.resize(SECTOR, 0);

    for _ in 0..directory {
        file.extend_from_slice(&TABLE.to_le_bytes());
    }
    file.extend_from_slice(&END_OF_CHAIN.to_le_bytes());
    for sector in first..end {
        file.extend_from_slice(&if sector + 1 == end { END_OF_CHAIN } else { sector + 1 }.to_le_bytes());
    }
    while file.len() < (1 + tables) * SECTOR {
        file.extend_from_slice(&FREE.to_le_bytes());
    }

    let mut entry = |name: &str, kind: u8, child: u32, start: u32, size: u64| {
        let mut raw = [0u8; DIRECTORY_ENTRY];
        // a name has at most 31 letters and a zero behind them
        let units = name.encode_utf16().take(31);
        let mut length = 2u16;
        for (at, unit) in raw.chunks_exact_mut(2).zip(units) {
            at.copy_from_slice(&unit.to_le_bytes());
            length += 2;
        }
        raw[0x40..0x42].copy_from_slice(&length.to_le_bytes());
        raw[0x42] = kind;
        raw[0x43] = 1;
        raw[0x44..0x48].copy_from_slice(&FREE.to_le_bytes());
        raw[0x48..0x4C].copy_from_slice(&FREE.to_le_bytes());
        raw[0x4C..0x50].copy_from_slice(&child.to_le_bytes());
        raw[0x74..0x78].copy_from_slice(&start.to_le_bytes());
        raw[0x78..0x80].copy_from_slice(&size.to_le_bytes());
        file.extend_from_slice(&raw);
    };
    // the reader takes a root whose chain has ended for a file without a directory: it is given the first sector, and no size
    entry("Root Entry", 5, 1, 0, 0);
    entry(name, 2, FREE, first, data.len() as u64);
    file.resize((2 + tables) * SECTOR, 0);
    file.extend_from_slice(&data);
    file.resize((2 + tables + data_sectors) * SECTOR, 0);
    Some(file)
}

#[cfg(test)]
#[path = "cfb_map_test.rs"]
pub(crate) mod cfb_map_test;
