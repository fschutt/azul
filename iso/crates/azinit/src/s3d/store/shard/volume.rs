//! The shard volumes of one disk: append-only files of shard needles in `<disk>/shards/`.
//!
//! A volume is preallocated to its full size when it is created (`fallocate`), so an append never
//! fails for space and the file's extents stay contiguous. Its length on disk is therefore its
//! capacity, not its contents: where the needles end is found by walking their headers from the
//! start, or from where the disk's index stopped. The first place without an intact header is the
//! end.
//!
//! The writer syncs every batch before it hands out receipts, so only the batch that was being
//! written when the process or the power went away can be torn. That batch lies right after the
//! end and was never receipted. When the disk opens, it clears the bytes there ([`TAIL_CLEAR`]),
//! so a torn needle can never later be taken for a shard. If an intact header turns up past the
//! end, a needle in the middle has a broken header: then nothing is cleared and the volume takes
//! no more appends, so no synced shard behind the break is ever overwritten.

use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_proto::needle::{
    shard_needle_size, shard_payload_at, shard_table_len, ShardHeader, ALIGN, BLOCK,
    BLOCK_HASH_LEN, FLAG_VOID, MAX_SHARD_LEN, SHARD_HEADER_LEN,
};
use azlin_proto::shard::ShardKey;

use crate::s3d::store::faults::{write_all_at, Faults};
use crate::s3d::store::volume::{fdatasync, open_with};
use crate::util::ioclass::IoClass;

/// The directory of a disk that holds its shard volumes (and its index, unless that lives on an
/// SSD).
pub const SHARD_DIR: &str = "shards";
/// Bytes after a volume's end that are cleared when the disk opens: more than one batch of the
/// writer (8 MiB plus one shard), which is the most an interrupted batch can have written.
pub const TAIL_CLEAR: u64 = 16 * 1024 * 1024;
/// How far past the end a scan looks for an intact header, which would mean the end is not the
/// real one: the cleared tail and one more needle of the largest size.
const PROBE: u64 = TAIL_CLEAR + MAX_SHARD_LEN as u64 + 2 * ALIGN;
/// The most bytes of a header and its block table, read at once by a scan.
const HEAD_MAX: usize = SHARD_HEADER_LEN + (MAX_SHARD_LEN / BLOCK) as usize * BLOCK_HASH_LEN;
/// Zeros for the padding of needles and for clearing a tail.
static ZEROS: [u8; BLOCK as usize] = [0; BLOCK as usize];

pub fn shard_dir(disk_dir: &Path) -> PathBuf {
    disk_dir.join(SHARD_DIR)
}

pub fn volume_path(dir: &Path, number: u32) -> PathBuf {
    dir.join(format!("v{number:08x}.dat"))
}

/// The numbers of the volumes in `dir`, ascending; none when the directory does not exist yet.
/// Names that are not volumes (`index.db`, a stray file) are skipped.
pub fn volume_numbers(dir: &Path) -> io::Result<Vec<u32>> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        let number = name
            .strip_prefix('v')
            .and_then(|s| s.strip_suffix(".dat"))
            .filter(|s| s.len() == 8)
            .and_then(|s| u32::from_str_radix(s, 16).ok());
        if let Some(n) = number {
            out.push(n);
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// One volume, open for appending. Only the disk's writer thread holds one.
pub struct Volume {
    /// The volume's number: its file is `v<8 hex digits>.dat`.
    pub number: u32,
    /// The file, open for reading and writing.
    file: File,
    /// Where the file is: the fault layer keys bad ranges and unsynced tails by it.
    path: PathBuf,
    /// The most bytes the volume may hold: its preallocated length, or the configured volume
    /// size for a file that grows.
    pub capacity: u64,
    /// The append position: the end of the last needle.
    pub end: u64,
}

impl Volume {
    /// Creates volume `number` in `dir`, preallocated to `capacity` bytes, and syncs the file and
    /// the directory, so the volume and its length survive a power cut before its first needle is
    /// receipted. A full disk shows as `StorageFull`.
    pub fn create(dir: &Path, number: u32, capacity: u64, preallocate: bool) -> io::Result<Volume> {
        Volume::create_with(dir, number, capacity, preallocate, || None)
    }

    /// [`Volume::create`] through the fault layer of disk `label`: its `create_error` fails the
    /// creation after the file is made, where the preallocation of a file system with no room
    /// would, so the removal of the half-made file is the production code's own.
    pub fn create_via(
        dir: &Path,
        number: u32,
        capacity: u64,
        preallocate: bool,
        faults: &Faults,
        label: &str,
    ) -> io::Result<Volume> {
        Volume::create_with(dir, number, capacity, preallocate, || {
            faults.create_error(label)
        })
    }

    /// The creation both entry points share; `refused` is asked once the file exists and says
    /// the error the space for it fails with, if any.
    fn create_with(
        dir: &Path,
        number: u32,
        capacity: u64,
        preallocate: bool,
        refused: impl FnOnce() -> Option<io::Error>,
    ) -> io::Result<Volume> {
        std::fs::create_dir_all(dir)?;
        let path = volume_path(dir, number);
        let file = open_with(
            &path,
            OpenOptions::new().read(true).write(true).create_new(true),
        )?;
        let made = match refused() {
            Some(e) => Err(e),
            None => make_room(dir, &file, capacity, preallocate),
        };
        if let Err(e) = made {
            // a volume without its space, or not known to be on the disk, is of no use; it holds
            // nothing yet, and the next attempt starts clean instead of meeting it (EEXIST)
            if let Err(rm) = std::fs::remove_file(&path) {
                log::warn!(target: "azlin::disk", "{}: {rm}", path.display());
            }
            return Err(e);
        }
        Ok(Volume {
            number,
            file,
            path,
            capacity,
            end: 0,
        })
    }

    /// Opens an existing volume to append at `end`, which a scan found. The capacity is the
    /// larger of the file's length (its preallocation) and `capacity`.
    pub fn open(dir: &Path, number: u32, end: u64, capacity: u64) -> io::Result<Volume> {
        let path = volume_path(dir, number);
        let file = open_with(&path, OpenOptions::new().read(true).write(true))?;
        let len = file.metadata()?.len();
        Ok(Volume {
            number,
            file,
            path,
            capacity: capacity.max(len),
            end,
        })
    }

    /// Gives a volume that lacks its preallocation (a crash between its creation and its
    /// `fallocate` left it short) the rest of it, synced: its appends must never meet a full
    /// file system, which a failed write would take for a failed disk.
    pub fn preallocate_rest(&self) -> io::Result<()> {
        if self.file.metadata()?.len() >= self.capacity {
            return Ok(());
        }
        preallocate_file(&self.file, self.capacity)?;
        self.file.sync_all()
    }

    /// Whether a needle with `len` payload bytes still fits.
    pub fn fits(&self, len: u32) -> bool {
        self.end
            .checked_add(shard_needle_size(len))
            .is_some_and(|e| e <= self.capacity)
    }

    /// Appends one needle (header, block table, payload, padding) and returns its offset. The
    /// caller syncs once for the whole batch. A failed write leaves the end where it was.
    pub fn append(
        &mut self,
        header: &ShardHeader,
        table: &[u8],
        payload: &[u8],
    ) -> io::Result<u64> {
        self.append_with(header, table, payload, write_all_at)
    }

    /// Appends one needle through the fault layer of disk `label`, as the disk's writer does.
    pub fn append_via(
        &mut self,
        header: &ShardHeader,
        table: &[u8],
        payload: &[u8],
        faults: &Faults,
        label: &str,
    ) -> io::Result<u64> {
        let path = self.path.clone();
        self.append_with(header, table, payload, |f, offset, buf| {
            faults.write_at(label, &path, f, offset, buf)
        })
    }

    /// Builds the needle and writes it at the end with one `write`, so a fault (or a crash)
    /// acts on the needle as a whole. The end moves only when the write worked.
    fn append_with(
        &mut self,
        header: &ShardHeader,
        table: &[u8],
        payload: &[u8],
        write: impl FnOnce(&File, u64, &[u8]) -> io::Result<()>,
    ) -> io::Result<u64> {
        if payload.len() != header.len as usize || table.len() as u64 != shard_table_len(header.len)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the payload or the block table does not match the header",
            ));
        }
        if !self.fits(header.len) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the needle does not fit in the volume",
            ));
        }
        let size = shard_needle_size(header.len);
        let used = shard_payload_at(header.len) + u64::from(header.len);
        // less than 4 KiB: the needle is `used` rounded up to 4 KiB
        let pad = usize::try_from(size.saturating_sub(used)).unwrap_or(0);
        let mut needle = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        needle.extend_from_slice(&header.encode());
        needle.extend_from_slice(table);
        needle.extend_from_slice(payload);
        needle.extend_from_slice(ZEROS.get(..pad).unwrap_or_default());
        write(&self.file, self.end, &needle)?;
        let at = self.end;
        self.end = self.end.saturating_add(size);
        Ok(at)
    }

    /// `fdatasync`: everything appended so far is on the disk.
    pub fn sync(&self) -> io::Result<()> {
        fdatasync(&self.file)
    }

    /// `fdatasync` through the fault layer of disk `label`: a lying disk answers without it.
    pub fn sync_via(&self, faults: &Faults, label: &str) -> io::Result<()> {
        faults.sync(label, &self.path, &self.file)
    }

    /// Zeros up to [`TAIL_CLEAR`] bytes after the end (within the file) and syncs them, so what an
    /// interrupted batch left there is gone before anything is appended.
    pub fn clear_tail(&mut self) -> io::Result<bool> {
        let len = self.file.metadata()?.len();
        let stop = self.end.saturating_add(TAIL_CLEAR).min(len);
        if stop <= self.end {
            return Ok(false);
        }
        // whether anything but zeros lies there: the torn tail of a crash, worth reporting
        let mut torn = false;
        let mut block = vec![0u8; ZEROS.len()];
        let mut at = self.end;
        while at < stop && !torn {
            // at most one block of ZEROS' size, so the cast keeps every bit
            let n = (stop - at).min(block.len() as u64) as usize;
            let Some(dst) = block.get_mut(..n) else {
                break;
            };
            read_at(&self.file, dst, at)?;
            torn = dst.iter().any(|b| *b != 0);
            at = at.saturating_add(n as u64);
        }
        if !torn {
            return Ok(false);
        }
        self.file.seek(SeekFrom::Start(self.end))?;
        let mut left = stop - self.end;
        while left > 0 {
            // at most the 64 KiB of ZEROS, so the cast keeps every bit
            let n = left.min(ZEROS.len() as u64) as usize;
            self.file.write_all(ZEROS.get(..n).unwrap_or_default())?;
            left = left.saturating_sub(n as u64);
        }
        self.sync()?;
        Ok(true)
    }
}

/// One needle as a scan finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Where the needle starts in its volume.
    pub offset: u64,
    /// Its header.
    pub header: ShardHeader,
    /// Its block table, which the index keeps for range reads.
    pub table: Vec<u8>,
    /// The payload matched its BLAKE3 and every block hash. Only checked from the scan's
    /// `verify_from` on; before that it counts as intact.
    pub intact: bool,
}

/// How a scan of a volume ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScanEnd {
    /// Where the needles end: the append position of a clean volume.
    pub end: u64,
    /// Needles found.
    pub needles: u64,
    /// Needles whose payload did not match its hashes (or could not be read).
    pub broken: u64,
    /// An intact header lies past `end`: a needle in the middle has a broken header, so `end` is
    /// not the real end and the volume must take no more appends.
    pub dirty: bool,
    /// The first place the walk or its probe past `end` could not read: the disk would not hand
    /// over a header's page in two looks from the device (`Some(end)`: a needle may be there, and
    /// its length is not known), or a block past the end (a later offset). `end` is then no known
    /// end of the needles, and the volume takes no more appends, like a dirty one: a needle that
    /// cannot be read is not a place to write over (X-DELTA-NODE5-2).
    pub unread: Option<u64>,
}

impl ScanEnd {
    /// The volume's end is not a known end: an intact header lies past it, or a place at or past
    /// it would not be read. It takes no more appends, and nothing is cleared after `end`.
    pub fn closed(&self) -> bool {
        self.dirty || self.unread.is_some()
    }
}

/// Walks the needles of the volume at `path` from `from` (a needle boundary) and hands each to
/// `visit`. Payloads at or after `verify_from` are read and checked against their hashes; a bad
/// one is reported as not intact and the walk goes on, since its header still gives its length.
/// The walk stops at the first place without an intact header, or where a needle would pass the
/// end of the file. A header page the disk will not hand over (an I/O error at both of its looks)
/// ends the walk like a header that does not decode - it is not an error of the walk - and the
/// [`ScanEnd`] says so ([`ScanEnd::unread`]): the callers settle the needles it hides, row by row,
/// by the policy of [`settle_unread`] (X-DELTA-NODE5-2).
pub fn scan(
    path: &Path,
    from: u64,
    verify_from: u64,
    mut visit: impl FnMut(Found) -> io::Result<()>,
) -> io::Result<ScanEnd> {
    let f = open_read(path)?;
    let file_len = f.metadata()?.len();
    advise(&f, from, 0, Hint::Sequential);
    let mut out = ScanEnd {
        end: from,
        ..Default::default()
    };
    let mut head = [0u8; HEAD_MAX];
    let mut block = vec![0u8; BLOCK as usize];
    let mut at = from;
    loop {
        let (header, table) = match read_head_twice(path, &f, at, file_len, &mut head) {
            Head::Intact(header, table) => (header, table),
            Head::None => break,
            Head::Unread(e) => {
                log::warn!(
                    target: "azlin::disk",
                    "{}: the header at {at} cannot be read ({e}): the walk ends there",
                    path.display()
                );
                out.unread = Some(at);
                break;
            }
        };
        let Some(next) = at
            .checked_add(shard_needle_size(header.len))
            .filter(|n| *n <= file_len)
        else {
            break;
        };
        // a void needle was found broken before and holds no shard: nothing to check
        let intact = !header.is_void()
            && (at < verify_from || payload_intact(path, &f, at, &header, &table, &mut block));
        if !intact {
            out.broken += 1;
        }
        out.needles += 1;
        visit(Found {
            offset: at,
            header,
            table,
            intact,
        })?;
        at = next;
    }
    out.end = at;
    let probe = header_after(path, &f, at, file_len, &mut block);
    out.dirty = probe.header;
    out.unread = out.unread.or(probe.unread);
    Ok(out)
}

/// What [`read_head_twice`] made of the place a walk stands at.
enum Head {
    /// An intact header and its block table.
    Intact(ShardHeader, Vec<u8>),
    /// No intact header: the end of the needles, or a place whose bytes came back wrong.
    None,
    /// The disk would not hand the header over in either look from the device (the last error).
    Unread(io::Error),
}

/// [`read_head`], and when no intact header came - none there, or the read failed - a second look from
/// the device before the walk ends: a place without one is the end of the needles, or a read that came
/// back wrong, and a walk that stops on a flake leaves every needle after it unindexed (a recovery scan
/// closes the volume at the break) or unreached (the compaction's and the light scrub's walks). Costs
/// one more small read where a walk ends (X-DELTA-NODE2-1). A read that fails at BOTH looks is
/// [`Head::Unread`], not an error: the walk ends there like at a header that does not decode, and no
/// verdict is made on the needle (X-DELTA-NODE5-2): its caller judges the row that names it by the
/// policy of [`settle_unread`], as for a payload the disk will not hand over.
fn read_head_twice(
    path: &Path,
    f: &File,
    offset: u64,
    file_len: u64,
    buf: &mut [u8; HEAD_MAX],
) -> Head {
    match read_head(path, f, offset, file_len, buf) {
        Ok(Some((header, table))) => return Head::Intact(header, table),
        // no header there: the second look decides
        Ok(None) => {}
        // the read failed: the second look decides that too (its error is the one that is kept)
        Err(e) => log::debug!(
            target: "azlin::disk",
            "{}: the header at {offset} did not read ({e}); a second look from the device follows",
            path.display()
        ),
    }
    // whole pages: the kernel keeps a page the range covers only in part (a header of 384 bytes
    // drops nothing), so the range starts on the page the header lies in and takes two
    advise(f, offset / ALIGN * ALIGN, 2 * ALIGN, Hint::DontNeed);
    match read_head(path, f, offset, file_len, buf) {
        Ok(Some((header, table))) => Head::Intact(header, table),
        Ok(None) => Head::None,
        Err(e) => Head::Unread(e),
    }
}

/// The header and block table of the needle at `at`, if an intact one is there.
fn read_head(
    path: &Path,
    f: &File,
    at: u64,
    file_len: u64,
    buf: &mut [u8; HEAD_MAX],
) -> io::Result<Option<(ShardHeader, Vec<u8>)>> {
    let avail = file_len.saturating_sub(at);
    if avail < SHARD_HEADER_LEN as u64 {
        return Ok(None);
    }
    // at most HEAD_MAX, so the cast keeps every bit
    let n = avail.min(HEAD_MAX as u64) as usize;
    let Some(dst) = buf.get_mut(..n) else {
        return Ok(None);
    };
    read_checked(path, f, dst, at)?;
    let Some(header) = ShardHeader::decode(dst) else {
        return Ok(None);
    };
    let table_end = SHARD_HEADER_LEN.saturating_add(shard_table_len(header.len) as usize);
    // a table cut off by the end of the file belongs to a torn needle
    let Some(table) = dst.get(SHARD_HEADER_LEN..table_end) else {
        return Ok(None);
    };
    Ok(Some((header, table.to_vec())))
}

/// Why a needle read from a volume is not taken as a whole shard (X-DELTA-NODE2-1). The two are
/// told apart because only the first says anything about the shard: a flaky cable, controller or
/// RAM fails reads and flips bits for a while, and a shard voided on such a read is gone for good.
#[derive(Debug)]
pub enum Flaw {
    /// The bytes came and are wrong: the header, the block table or the payload does not match
    /// what it says. Read from the device, this is the only word that a shard is bad on the disk.
    Bytes(&'static str),
    /// The disk did not hand the bytes over (an I/O error, a file that would not open). That says
    /// nothing about the shard, which is kept.
    Io(io::Error),
}

/// `pread` of the bytes a verdict on a shard rests on: a scan's payload, the compaction's needle, a
/// second look ([`look_again`]). That is [`read_at`]; under test a fault planted for the volume's
/// file meets the read first (`flaky`: the first read of a needle that fails or flips a bit).
pub fn read_checked(
    #[cfg_attr(not(test), allow(unused_variables))] path: &Path,
    f: &File,
    buf: &mut [u8],
    offset: u64,
) -> io::Result<()> {
    #[cfg(test)]
    if let Some(e) = super::flaky::before(path, offset, buf.len()) {
        return Err(e);
    }
    read_at(f, buf, offset)?;
    #[cfg(test)]
    super::flaky::after(path, offset, buf);
    Ok(())
}

/// What the payload of the needle at `offset` is: none when it matches its BLAKE3 and every block hash,
/// else the flaw. A read that fails is [`Flaw::Io`]: it is not a mismatch.
fn payload_flaw(
    path: &Path,
    f: &File,
    offset: u64,
    header: &ShardHeader,
    table: &[u8],
    block: &mut [u8],
) -> Option<Flaw> {
    if header.is_tombstone() {
        return None;
    }
    let mut whole = blake3::Hasher::new();
    let mut entries = table.chunks(BLOCK_HASH_LEN);
    let mut pos = offset.saturating_add(shard_payload_at(header.len));
    let mut left = u64::from(header.len);
    while left > 0 {
        // at most one 64 KiB block, so the cast keeps every bit
        let n = left.min(u64::from(BLOCK)) as usize;
        let Some(dst) = block.get_mut(..n) else {
            return Some(Flaw::Io(io::Error::other("a block buffer too small")));
        };
        if let Err(e) = read_checked(path, f, dst, pos) {
            log::warn!(target: "azlin::disk", "{}: the shard at {offset} cannot be read: {e}", path.display());
            return Some(Flaw::Io(e));
        }
        whole.update(dst);
        let hash = blake3::hash(dst);
        if entries.next() != hash.as_bytes().get(..BLOCK_HASH_LEN) {
            return Some(Flaw::Bytes("a block does not match its hash"));
        }
        pos = pos.saturating_add(n as u64);
        left = left.saturating_sub(n as u64);
    }
    (whole.finalize().as_bytes() != &header.blake3)
        .then_some(Flaw::Bytes("the payload does not match its BLAKE3"))
}

/// Whether the payload of the needle at `at` matches its BLAKE3 and every block hash, on this one
/// read: the scan's first look. A read error counts as "not intact" here, which is a doubt and no
/// verdict: whoever acts on it takes [`look_again`] first.
fn payload_intact(
    path: &Path,
    f: &File,
    at: u64,
    header: &ShardHeader,
    table: &[u8],
    block: &mut [u8],
) -> bool {
    payload_flaw(path, f, at, header, table, block).is_none()
}

/// A second look at the needle at `offset` of the volume at `path` (its payload `len` bytes), read from
/// the device: the needle's range is dropped from the page cache first, as the read path's second
/// read does ([`Hint::DontNeed`], B6-6). The header, the block table and the payload are checked
/// against each other and the header returned when they agree. This is the ONE place a read that
/// failed a check is judged again before anything irreversible is done on it (a void, a dropped
/// row, a deleted volume): [`Flaw::Bytes`] is the disk's word, [`Flaw::Io`] is nobody's.
pub fn look_again(path: &Path, offset: u64, len: u32) -> Result<ShardHeader, Flaw> {
    let f = open_read(path).map_err(Flaw::Io)?;
    let file_len = f.metadata().map_err(Flaw::Io)?.len();
    advise(&f, offset, shard_needle_size(len), Hint::DontNeed);
    let mut head = [0u8; HEAD_MAX];
    let (header, table) = match read_head(path, &f, offset, file_len, &mut head) {
        Err(e) => return Err(Flaw::Io(e)),
        Ok(None) => return Err(Flaw::Bytes("no intact header there")),
        Ok(Some(found)) => found,
    };
    if header.len != len {
        return Err(Flaw::Bytes("the header names another length"));
    }
    let mut block = vec![0u8; BLOCK as usize];
    match payload_flaw(path, &f, offset, &header, &table, &mut block) {
        None => Ok(header),
        Some(flaw) => Err(flaw),
    }
}

/// What a second look made of the shard a row says lies at a place.
#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    /// The needle read from the device is whole and is that shard: the read that failed was a
    /// flake, nothing is bad.
    Whole,
    /// The device handed the bytes over and they are not that shard's whole needle: bad.
    Bad,
    /// The device did not hand them over (why, in words): unknown, and a shard of unknown state is
    /// kept by whoever looked ONCE. A caller that can wait goes on with [`settle_unread`]: an error
    /// that stays through its looks is not kept for ever but unlisted (X-DELTA-NODE3-1).
    Unread(String),
    /// The look could not be made because the SERVER ran short - no file descriptor, no memory, a signal
    /// broke the call off ([`IoClass::Shortage`]) - and that says nothing about the disk: it is neither a
    /// look nor a doubt. The shard is kept, asked again later, and nothing is counted against the disk
    /// (X-DELTA-NODE5-9: the policy read it as the disk's failing look, as the reader and the writer of
    /// the same store never did).
    Short(String),
}

/// [`look_again`] at the place a row names, for the shard `key` of `len` payload bytes and hash
/// `blake3`: whole only when the needle there is that very shard.
pub fn settle_row(
    path: &Path,
    offset: u64,
    key: &ShardKey,
    len: u32,
    blake3: &[u8; 32],
) -> Settled {
    match look_again(path, offset, len) {
        Ok(h) if names(&h, key, len, blake3) => Settled::Whole,
        Ok(_) | Err(Flaw::Bytes(_)) => Settled::Bad,
        Err(Flaw::Io(e)) if IoClass::of(&e).is_shortage() => Settled::Short(e.to_string()),
        Err(Flaw::Io(e)) => Settled::Unread(e.to_string()),
    }
}

/// The most shards one disk's writer takes out of the index as bad (voided) or unreadable (unlisted)
/// within its window ([`super::writer`]'s `TAKE_OUT_CAP`: ARCH28 RF30 4d, REVIEW28 B6-6), and the
/// most shards one compaction window takes out - bytes that failed their checks on two reads and
/// needles no look could read together - before it gives the window up (X-DELTA-NODE3-2,
/// X-DELTA-NODE5-3): a disk, a cable or a controller that fails more than this many is not one to take
/// shards from wholesale. The number is the owner's to change.
pub const TAKE_OUT_MAX: u32 = 128;

/// How many looks from the device a needle the disk will not hand over gets before its shard is
/// unlisted (X-DELTA-NODE3-1): the one [`settle_row`] already made, and [`UNREAD_LOOKS`] - 1 more,
/// [`UNREAD_GAP`] apart.
pub const UNREAD_LOOKS: u32 = 3;
/// The pause between two of those looks: a flaky cable, controller or RAM answers again within
/// seconds, a bad sector does not answer at all.
pub const UNREAD_GAP: Duration = Duration::from_secs(30);

/// A needle whose look from the device ([`settle_row`]) failed with an I/O error: the shard a row
/// (or a scan's header) says lies there, until [`settle_unread`] has made up its mind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doubt {
    /// The shard.
    pub key: ShardKey,
    /// The volume its needle is in.
    pub volume: u32,
    /// Where its needle starts in the volume.
    pub offset: u64,
    /// Its payload's length.
    pub len: u32,
    /// Its payload's hash.
    pub blake3: [u8; 32],
    /// Why the last look failed, in words.
    pub why: String,
}

/// What the looks of [`settle_unread`] made of a [`Doubt`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repeated {
    /// A later look read the needle whole: the reads that failed were a flake, nothing is wrong.
    Whole,
    /// A later look got bytes and they are not that shard: bad on the disk, which is the writer's
    /// verdict to make as ever ([`super::writer`]'s `forget` reads it again before it voids).
    ///
    /// Each caller answers it by what it can do, and all of them end alike - the position is rebuilt
    /// from the other five and nothing is voided or deleted on a read that came back wrong once (one
    /// test per caller, X-DELTA-INTEGRITY3-9): the scrub makes a finding, and the writer reads the
    /// needle once more from the device before it voids it; the recovery scan leaves the needle out of
    /// the index, its header and bytes as they are; the compaction window reads it once more from the
    /// device too - two reads - moves it when that is whole, takes it out with the rows of the old
    /// volume (whose file it deletes) only when its bytes fail their checks again, and stops when it
    /// does not read (X-DELTA-NODE5-3: it deleted the old file on that one wrong read, which D-NODE4 1
    /// had kept; a cable that flips a bit at one look lost the shard from the disk).
    Bad,
    /// Every look failed with an I/O error (the last one's words): the disk will not hand the shard
    /// over. It is no copy of its chunk, and it is not bad either: the caller UNLISTS it (its row
    /// goes, so the repair rebuilds the position) and leaves the needle's header and bytes alone.
    Unreadable(String),
    /// No look settled it, and at least one of them could not be made because the server ran short of file
    /// descriptors or memory (the last such error's words): the disk's looks are fewer than the policy
    /// asks for, so nothing is decided - the shard is kept, whoever asked asks again later, and the
    /// disk is neither failed nor counted against (X-DELTA-NODE5-9).
    Shortage(String),
}

/// How long a caller may spend judging needles the disk will not hand over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patience {
    /// The disk's writer thread (the index's catch-up with the volumes): the puts of the disk wait
    /// behind it, so it never waits. A needle the disk would not hand over on a second look is
    /// judged on that look.
    Never,
    /// The scrub's blocking step, the compaction's thread and the disk's open: the policy's looks,
    /// [`UNREAD_GAP`] apart.
    Waits,
}

/// The ONE policy that turns "the disk will not read this needle" into a verdict (X-DELTA-NODE3-1).
/// An I/O error is nobody's word about a shard, and a flaky cable fails every read for a while: a
/// shard voided on it is gone for good. But a latent sector error stays for the life of the disk, and
/// a shard "kept" for ever is rebuilt by nobody: the chunk stays at 5 of 6 while the metadata says 6.
/// So each doubt gets [`UNREAD_LOOKS`] looks from the device in all (the one that made it a doubt and
/// the ones here), [`UNREAD_GAP`] apart - one pause for the whole batch, whatever its size - and a
/// shard that no look could read is [`Repeated::Unreadable`]; one that any look read whole is
/// [`Repeated::Whole`]. Only callers that can wait take it ([`Patience::Waits`]; the writer's thread
/// never does). `dir` is the disk's shard directory; the verdicts come in the order of `doubts`.
pub fn settle_unread(dir: &Path, doubts: &[Doubt], patience: Patience) -> Vec<Repeated> {
    /// What the looks made of one doubt so far.
    struct Judging<'a> {
        doubt: &'a Doubt,
        /// The words of its last look that failed as the disk's.
        why: String,
        /// The words of the last look that the server could not make (a shortage), if any.
        short: Option<String>,
        verdict: Option<Repeated>,
    }
    let mut state: Vec<Judging> = doubts
        .iter()
        .map(|d| Judging {
            doubt: d,
            why: d.why.clone(),
            short: None,
            verdict: None,
        })
        .collect();
    if patience == Patience::Waits {
        for _ in 1..UNREAD_LOOKS {
            if state.iter().all(|j| j.verdict.is_some()) {
                break;
            }
            pause(dir, UNREAD_GAP);
            for j in state.iter_mut().filter(|j| j.verdict.is_none()) {
                let d = j.doubt;
                let path = volume_path(dir, d.volume);
                match settle_row(&path, d.offset, &d.key, d.len, &d.blake3) {
                    Settled::Whole => j.verdict = Some(Repeated::Whole),
                    Settled::Bad => j.verdict = Some(Repeated::Bad),
                    Settled::Unread(w) => j.why = w,
                    Settled::Short(w) => j.short = Some(w),
                }
            }
        }
    }
    state
        .into_iter()
        .map(|j| match (j.verdict, j.short) {
            (Some(verdict), _) => verdict,
            // a look the server could not make is no failing look of the disk's: fewer than the policy's
            // looks failed, so the shard is not unlisted on them (X-DELTA-NODE5-9)
            (None, Some(w)) => Repeated::Shortage(w),
            (None, None) => Repeated::Unreadable(j.why),
        })
        .collect()
}

/// The wait between two looks of [`settle_unread`] and between the walks of the opening at a header page the disk
/// would not hand over ([`super::recover`], X-DELTA-NODE6-2): a sleep, which its callers can afford (they are
/// blocking threads of their own). Under test it is noted ([`super::flaky::slept`]) and not made, so
/// a test sees the gap the policy keeps without waiting for it.
pub fn pause(#[cfg_attr(not(test), allow(unused_variables))] dir: &Path, gap: Duration) {
    #[cfg(test)]
    super::flaky::slept(dir, gap);
    #[cfg(not(test))]
    std::thread::sleep(gap);
}

/// Whether the live needle `h` is the shard `key` of `len` bytes and hash `blake3`.
pub fn names(h: &ShardHeader, key: &ShardKey, len: u32, blake3: &[u8; 32]) -> bool {
    h.pg == key.pg
        && h.chunk == key.chunk
        && h.pos == key.pos
        && h.len == len
        && &h.blake3 == blake3
        && !h.is_void()
        && !h.is_tombstone()
}

/// The second look at a needle a scan found not intact: [`look_again`], and the header the device
/// gives now must be the one the scan found.
pub fn second_look(path: &Path, found: &Found) -> Result<(), Flaw> {
    let h = look_again(path, found.offset, found.header.len)?;
    if h == found.header {
        Ok(())
    } else {
        Err(Flaw::Bytes("the header is not the one the scan read"))
    }
}

/// What the probe past a walk's end found ([`header_after`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Probe {
    /// An intact header starts on a 4 KiB boundary there.
    header: bool,
    /// The first block of the probe's range the disk would not hand over (an I/O error): what lies
    /// there is not known, so the end is not known to be the end (X-DELTA-NODE5-2).
    unread: Option<u64>,
}

/// Whether an intact header starts on a 4 KiB boundary within [`PROBE`] bytes after `end`, and the
/// first block of that range the disk would not hand over. A block that fails to read is skipped (it
/// says nothing about the needles, so it is no error of the walk) and recorded: the volume whose tail
/// cannot be read is not appended to, as for an intact header found there.
fn header_after(path: &Path, f: &File, end: u64, file_len: u64, block: &mut [u8]) -> Probe {
    let stop = end.saturating_add(PROBE).min(file_len);
    let mut probe = Probe::default();
    // the boundary at `end` itself was already looked at
    let mut at = (end / ALIGN).saturating_add(1).saturating_mul(ALIGN);
    while at < stop {
        // at most one 64 KiB block, so the cast keeps every bit
        let n = (stop - at).min(block.len() as u64) as usize;
        let Some(dst) = block.get_mut(..n) else {
            break;
        };
        if let Err(e) = read_checked(path, f, dst, at) {
            log::warn!(
                target: "azlin::disk",
                "{}: the block at {at} past the walk's end cannot be read ({e}): the volume takes no more shards",
                path.display()
            );
            probe.unread = probe.unread.or(Some(at));
            at = at.saturating_add(n as u64);
            continue;
        }
        for off in (0..n).step_by(ALIGN as usize) {
            if dst.get(off..).and_then(ShardHeader::decode).is_some() {
                probe.header = true;
                return probe;
            }
        }
        at = at.saturating_add(n as u64);
    }
    probe
}

/// The header of the needle at `offset` of the volume at `path`, if an intact one is there.
pub fn header_at(path: &Path, offset: u64) -> io::Result<Option<ShardHeader>> {
    let f = open_read(path)?;
    let file_len = f.metadata()?.len();
    let mut head = [0u8; HEAD_MAX];
    Ok(read_head(path, &f, offset, file_len, &mut head)?.map(|(h, _)| h))
}

/// Marks the needle at `offset` of the volume at `path` void ([`FLAG_VOID`]): its header is
/// rewritten with the flag and synced, both through the fault layer of disk `label` as every
/// other write of the disk is. A scan found its payload broken; the mark makes every later
/// scan of the volume reach the same decision.
pub fn void_needle(
    faults: &Faults,
    label: &str,
    path: &Path,
    offset: u64,
    header: &ShardHeader,
) -> io::Result<()> {
    void_needle_unsynced(faults, label, path, offset, header)?;
    sync_file(faults, label, path)
}

/// [`void_needle`] without its `fdatasync`: the writer voids a batch's needles and then syncs
/// each volume once ([`sync_file`]) before the index drops their rows. The rewrite goes through
/// `Faults::rewrite_at`, so the fault layer fails it on a dead disk, fires an armed power cut at
/// it and records the file as written and not yet synced: a test reads the tracker at the moment
/// of the answer (X-DELTA-NODE-DATA-25: it was a plain `pwrite`, outside all of that).
pub fn void_needle_unsynced(
    faults: &Faults,
    label: &str,
    path: &Path,
    offset: u64,
    header: &ShardHeader,
) -> io::Result<()> {
    let file = open_with(path, OpenOptions::new().write(true))?;
    let void = ShardHeader {
        flags: header.flags | FLAG_VOID,
        ..header.clone()
    };
    faults.rewrite_at(label, path, &file, offset, &void.encode())
}

/// `fdatasync` of the file at `path`, through the fault layer of disk `label` (a lying disk
/// answers without it, and the tracker forgets the file's unsynced tail only on a real one).
pub fn sync_file(faults: &Faults, label: &str, path: &Path) -> io::Result<()> {
    let file = open_with(path, OpenOptions::new().write(true))?;
    faults.sync(label, path, &file)
}

/// Opens a volume to read (never following a symlink).
pub fn open_read(path: &Path) -> io::Result<File> {
    open_with(path, OpenOptions::new().read(true))
}

/// Reads the first page of the file at `path` from the device, not from the page cache, and
/// returns how many bytes came (a file shorter than a page gives what it has). The liveness
/// probe uses it: a cached page would answer for a disk that is gone. On Linux the read is
/// `O_DIRECT` into an aligned buffer; where the file system refuses that, the file's cached pages
/// are dropped first. Other systems read through the cache: they are developers' machines, where
/// the chaos faults stand in for a dying disk.
#[cfg(target_os = "linux")]
pub fn read_uncached(path: &Path) -> io::Result<usize> {
    use rustix::fs::{Advice, OFlags};
    use std::os::unix::fs::{FileExt, OpenOptionsExt};
    let page = ALIGN as usize;
    let mut o = OpenOptions::new();
    o.read(true).custom_flags(crate::util::safe_fs::open_flags(
        OFlags::NOFOLLOW | OFlags::DIRECT,
    ));
    let file = match o.open(path) {
        Ok(f) => Some(f),
        // the file system has no O_DIRECT (tmpfs): read through the cache, emptied first
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::INVAL.raw_os_error()) => None,
        Err(e) => return Err(e),
    };
    let mut buf = vec![0u8; 2 * page];
    let skew = (page - (buf.as_ptr() as usize % page)) % page;
    let dst = buf
        .get_mut(skew..skew + page)
        .ok_or_else(|| io::Error::other("probe buffer"))?;
    match file {
        Some(f) => f.read_at(dst, 0),
        None => {
            let f = open_read(path)?;
            if let Err(e) = rustix::fs::fadvise(&f, 0, None, Advice::DontNeed) {
                // the read below may then come from the cache: the probe is weaker, not wrong
                log::debug!(target: "azlin::disk", "{}: fadvise DONTNEED: {e}", path.display());
            }
            f.read_at(dst, 0)
        }
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn read_uncached(path: &Path) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    let mut buf = vec![0u8; ALIGN as usize];
    open_read(path)?.read_at(&mut buf, 0)
}

#[cfg(not(unix))]
pub fn read_uncached(path: &Path) -> io::Result<usize> {
    use std::io::Read;
    let mut buf = vec![0u8; ALIGN as usize];
    open_read(path)?.read(&mut buf)
}

/// Reads exactly `buf.len()` bytes at `offset` without moving a file position (`pread`), so the
/// readers of a disk can share one open file.
#[cfg(unix)]
pub fn read_at(f: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    f.read_exact_at(buf, offset)
}

/// s3d runs on unix only; the tools that link this crate elsewhere get a plain seek and read.
#[cfg(not(unix))]
pub fn read_at(f: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    use std::io::Read;
    let mut r = f;
    r.seek(SeekFrom::Start(offset))?;
    r.read_exact(buf)
}

/// How a file is about to be read, for [`advise`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    /// Shard reads: each reads one needle (or blocks of one), and the needles around it belong to
    /// other placement groups, so read-ahead would only read what nobody asked for.
    Random,
    /// Scans: every byte is read in order.
    Sequential,
    /// Read the range into the page cache now: a reader will ask for it soon.
    WillNeed,
    /// Drop the range's clean pages from the page cache: the next read of it comes from the
    /// device (the second look at a shard that failed its check; REVIEW28 B6-6).
    DontNeed,
}

/// Tells the kernel how `len` bytes at `offset` of `f` will be read (0: to the end of the file).
/// Only a hint: a refusal changes nothing but speed, so it is logged at debug level only. Returns
/// whether the kernel took it; on other systems than Linux there is nothing to tell.
#[cfg(target_os = "linux")]
pub fn advise(f: &File, offset: u64, len: u64, hint: Hint) -> bool {
    use rustix::fs::Advice;
    let advice = match hint {
        Hint::Random => Advice::Random,
        Hint::Sequential => Advice::Sequential,
        Hint::WillNeed => Advice::WillNeed,
        Hint::DontNeed => Advice::DontNeed,
    };
    match rustix::fs::fadvise(f, offset, std::num::NonZeroU64::new(len), advice) {
        Ok(()) => true,
        Err(e) => {
            log::debug!(target: "azlin::disk", "fadvise {hint:?}: {e}");
            false
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn advise(_f: &File, _offset: u64, _len: u64, _hint: Hint) -> bool {
    false
}

/// Gives a new volume its full length: `fallocate` on Linux, so its space is reserved and its
/// extents contiguous; a sparse file of the same length where that is not possible.
#[cfg(target_os = "linux")]
fn preallocate_file(f: &File, capacity: u64) -> io::Result<()> {
    use rustix::fs::{fallocate, FallocateFlags};
    match fallocate(f, FallocateFlags::empty(), 0, capacity) {
        Ok(()) => Ok(()),
        // a file system without fallocate behaves the same for the store, without the reserve
        Err(rustix::io::Errno::OPNOTSUPP) => f.set_len(capacity),
        Err(e) => Err(io::Error::from(e)),
    }
}

#[cfg(not(target_os = "linux"))]
fn preallocate_file(f: &File, capacity: u64) -> io::Result<()> {
    f.set_len(capacity)
}

/// A new volume's file gets its space (when `preallocate`) and is synced with its directory.
fn make_room(dir: &Path, file: &File, capacity: u64, preallocate: bool) -> io::Result<()> {
    if preallocate {
        preallocate_file(file, capacity)?;
    }
    file.sync_all()?;
    crate::util::durable::sync_dir(dir)
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
