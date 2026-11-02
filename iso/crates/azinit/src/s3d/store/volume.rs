//! Append-only volume files and the needles in them.
//!
//! A needle is a 64-byte header, the payload, then zero padding to a 4 KiB boundary:
//!
//! ```text
//! 0   "AZLN"            4   magic
//! 4   version           1   = 1
//! 5   flags             1   bit 0: cold volume copy
//! 6   reserved          2
//! 8   payload length    4   LE
//! 12  chunk id          16
//! 28  BLAKE3(payload)   32
//! 60  header CRC32C     4   over bytes 0..60
//! ```
//!
//! A torn tail (crash in the middle of an append) is found on open: the header CRC or the payload hash
//! fails, and the file is truncated to the last good needle. A needle broken in the middle of a
//! volume (an intact one follows it) costs only itself: recovery goes on at the next intact needle.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub use azlin_proto::needle::{needle_size, NeedleHeader, FLAG_COLD, HEADER_LEN};

use super::faults::{write_all_at, Faults};

pub fn volume_path(dir: &Path, cold: bool, volume: u32) -> PathBuf {
    dir.join(if cold { "cold" } else { "volumes" })
        .join(format!("v{volume:08x}.dat"))
}

/// Opens a volume file to read, or (`write`) to read and append, creating it. A symlink is refused
/// (`O_NOFOLLOW`, unix): volume names come from the server only, a link there was planted.
fn open_file(path: &Path, write: bool) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    if write {
        o.write(true).create(true).truncate(false);
    }
    open_with(path, &mut o)
}

/// Opens `path` with `o` and `O_NOFOLLOW` (unix), as every volume file of both stores is opened.
pub(crate) fn open_with(path: &Path, o: &mut OpenOptions) -> io::Result<File> {
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(crate::util::safe_fs::open_flags(OFlags::NOFOLLOW));
    }
    o.open(path)
}

/// One open volume file at its append position.
pub struct Volume {
    /// The volume's number, as locators name it. Cold volumes start at [`COLD_BASE`].
    pub number: u32,
    /// The file, open for reading and appending.
    pub file: File,
    /// Where the file is: the fault layer keys bad ranges and unsynced tails by it.
    pub path: PathBuf,
    /// The append position: the length up to the last intact needle. The disk's writer starts a
    /// new volume when the next needle would pass its size limit.
    pub len: u64,
}

impl Volume {
    /// Opens volume `number` for appending, creating it if needed. A torn tail from a crash is cut
    /// off first.
    pub fn open_or_create(dir: &Path, cold: bool, number: u32) -> io::Result<Volume> {
        let path = volume_path(dir, cold, number);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut file = open_file(&path, true)?;
        let len = recover_tail(&mut file)?;
        file.set_len(len)?;
        file.seek(SeekFrom::Start(len))?;
        Ok(Volume {
            number,
            file,
            path,
            len,
        })
    }

    /// Appends one needle; returns its offset. The caller syncs (group commit).
    pub fn append(&mut self, chunk_id: [u8; 16], payload: &[u8], flags: u8) -> io::Result<u64> {
        self.append_with(chunk_id, payload, flags, |f, offset, buf| {
            write_all_at(f, offset, buf)
        })
    }

    /// Appends one needle through the fault layer of disk `label`, as the disk's writer does.
    pub fn append_via(
        &mut self,
        chunk_id: [u8; 16],
        payload: &[u8],
        flags: u8,
        faults: &Faults,
        label: &str,
    ) -> io::Result<u64> {
        let path = self.path.clone();
        self.append_with(chunk_id, payload, flags, |f, offset, buf| {
            faults.write_at(label, &path, f, offset, buf)
        })
    }

    /// Builds the needle and writes it at the append position with `write`. The position moves
    /// only when the write worked, so the next needle overwrites what a failed, partial write
    /// left there instead of following it.
    fn append_with(
        &mut self,
        chunk_id: [u8; 16],
        payload: &[u8],
        flags: u8,
        write: impl FnOnce(&File, u64, &[u8]) -> io::Result<()>,
    ) -> io::Result<u64> {
        let header = NeedleHeader {
            flags,
            len: payload.len() as u32,
            chunk_id,
            blake3: *blake3::hash(payload).as_bytes(),
        };
        let offset = self.len;
        let total = needle_size(header.len);
        let mut buf = Vec::with_capacity(total as usize);
        buf.extend_from_slice(&header.encode());
        buf.extend_from_slice(payload);
        buf.resize(total as usize, 0);
        write(&self.file, offset, &buf)?;
        self.len += total;
        Ok(offset)
    }

    pub fn sync(&self) -> io::Result<()> {
        fdatasync(&self.file)
    }

    /// fdatasync through the fault layer of disk `label`.
    pub fn sync_via(&self, faults: &Faults, label: &str) -> io::Result<()> {
        faults.sync(label, &self.path, &self.file)
    }
}

#[cfg(target_os = "linux")]
pub fn fdatasync(f: &File) -> io::Result<()> {
    f.sync_data()
}

/// macOS: `fsync` does not reach the platter, so std's `sync_all` issues `fcntl(F_FULLFSYNC)`
/// there.
#[cfg(not(target_os = "linux"))]
pub fn fdatasync(f: &File) -> io::Result<()> {
    f.sync_all()
}

/// Cold volumes are numbered from here, so a locator's volume number says which directory it is in.
pub const COLD_BASE: u32 = 0x8000_0000;

pub fn is_cold(volume: u32) -> bool {
    volume >= COLD_BASE
}

/// Walks the file from the start and returns the length up to the last intact needle.
pub fn recover_tail(file: &mut File) -> io::Result<u64> {
    let total = file.metadata()?.len();
    let mut pos = 0u64;
    // the end of the last intact needle: the append position
    let mut end = 0u64;
    let mut header = [0u8; HEADER_LEN];
    loop {
        let Some(size) = needle_at(file, pos, total, &mut header)? else {
            // a needle that does not decode: the torn tail of a crash, or a broken needle in the
            // middle (a misdirected write) when an intact one follows within a needle's length;
            // the needles after such a break were synced and receipted, so they stay
            match next_intact(file, pos, total, &mut header)? {
                Some(next) => {
                    crate::event!(
                        log::Level::Error,
                        "store_recovered",
                        "a volume holds a broken needle at {pos}; the next intact one is at \
                         {next}, and the bytes between are skipped"
                    );
                    pos = next;
                    continue;
                }
                None => break,
            }
        };
        let Some(h) = NeedleHeader::decode(&header) else {
            break;
        };
        // The payload hash is only checked at the tail (the last needle): a crash can only tear the end.
        if pos + size == total || pos + 2 * size > total {
            let mut payload = vec![0u8; h.len as usize];
            if file.read_exact(&mut payload).is_err()
                || blake3::hash(&payload).as_bytes() != &h.blake3
            {
                break;
            }
        }
        pos += size;
        end = pos;
    }
    Ok(end)
}

/// How far past a needle that does not decode [`recover_tail`] looks for the next intact one: a
/// broken needle is at most one needle of the largest size, and needles start on 4 KiB
/// boundaries.
const PROBE: u64 = azlin_proto::raft::CHUNK_SIZE.to_usize() as u64 + 3 * azlin_proto::needle::ALIGN;

/// The size of the needle at `pos` when its header decodes and it fits in the file (`total`
/// bytes); the header is left in `header` and the file positioned after it.
fn needle_at(
    file: &mut File,
    pos: u64,
    total: u64,
    header: &mut [u8; HEADER_LEN],
) -> io::Result<Option<u64>> {
    if pos.saturating_add(HEADER_LEN as u64) > total {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(pos))?;
    if file.read_exact(header).is_err() {
        return Ok(None);
    }
    let Some(h) = NeedleHeader::decode(header) else {
        return Ok(None);
    };
    let size = needle_size(h.len);
    Ok((pos.saturating_add(size) <= total).then_some(size))
}

/// The first 4 KiB boundary after `pos`, within [`PROBE`] bytes, where an intact needle that fits
/// in the file starts.
fn next_intact(
    file: &mut File,
    pos: u64,
    total: u64,
    header: &mut [u8; HEADER_LEN],
) -> io::Result<Option<u64>> {
    let align = azlin_proto::needle::ALIGN;
    let stop = pos.saturating_add(PROBE).min(total);
    let mut at = (pos / align).saturating_add(1).saturating_mul(align);
    while at < stop {
        if needle_at(file, at, total, header)?.is_some() {
            return Ok(Some(at));
        }
        at = at.saturating_add(align);
    }
    Ok(None)
}

/// Whether the needle a locator names is there (for the slot audit): the header at `offset`
/// decodes and names this chunk, length and BLAKE3. One 64-byte read; the payload is not read. A
/// volume that does not exist or ends before the needle does is "absent", not an error.
pub fn needle_present(
    path: &Path,
    offset: u64,
    len: u32,
    chunk_id: &[u8; 16],
    expect_blake3: &[u8; 32],
) -> io::Result<bool> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let size = f.metadata()?.len();
    let Some(end) = offset.checked_add(needle_size(len)) else {
        return Ok(false);
    };
    if end > size {
        return Ok(false);
    }
    f.seek(SeekFrom::Start(offset))?;
    let mut header = [0u8; HEADER_LEN];
    match f.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(e) => return Err(e),
    }
    Ok(match NeedleHeader::decode(&header) {
        Some(h) => h.len == len && &h.chunk_id == chunk_id && &h.blake3 == expect_blake3,
        None => false,
    })
}

/// Reads and verifies one needle's payload.
pub fn read_needle(
    path: &Path,
    offset: u64,
    len: u32,
    expect_blake3: &[u8; 32],
) -> io::Result<Vec<u8>> {
    let mut f = open_file(path, false)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut header = [0u8; HEADER_LEN];
    f.read_exact(&mut header)?;
    let h = NeedleHeader::decode(&header)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad needle header"))?;
    if h.len != len || &h.blake3 != expect_blake3 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "needle does not match locator",
        ));
    }
    let mut payload = vec![0u8; len as usize];
    f.read_exact(&mut payload)?;
    if blake3::hash(&payload).as_bytes() != expect_blake3 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "needle checksum mismatch",
        ));
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn header_roundtrip_and_crc() {
        let h = NeedleHeader {
            flags: 0,
            len: 123,
            chunk_id: [9; 16],
            blake3: [7; 32],
        };
        let enc = h.encode();
        assert_eq!(NeedleHeader::decode(&enc), Some(h));
        let mut bad = enc;
        bad[10] ^= 1;
        assert_eq!(NeedleHeader::decode(&bad), None);
        assert_eq!(azlin_proto::needle::crc32c(b"123456789"), 0xE306_9283);
        assert_eq!(needle_size(0), 4096);
        assert_eq!(needle_size(4096 - 64), 4096);
        assert_eq!(needle_size(4096 - 63), 8192);
    }

    /// No request names a file, so only local root can plant a link in a data directory; a planted
    /// one is refused all the same, never followed (and its target never truncated by recovery).
    #[cfg(unix)]
    #[test]
    fn a_volume_file_that_is_a_symlink_is_refused_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let mut real = Volume::open_or_create(other.path(), false, 1).unwrap();
        let o1 = real.append([1; 16], b"hello", 0).unwrap();
        real.sync().unwrap();
        let target = volume_path(other.path(), false, 1);
        let before = std::fs::read(&target).unwrap();
        std::fs::create_dir_all(dir.path().join("volumes")).unwrap();
        let link = volume_path(dir.path(), false, 1);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(read_needle(&link, o1, 5, blake3::hash(b"hello").as_bytes()).is_err());
        assert!(Volume::open_or_create(dir.path(), false, 1).is_err());
        assert_eq!(
            std::fs::read(&target).unwrap(),
            before,
            "the target is untouched"
        );
    }

    #[test]
    fn a_needle_is_present_only_where_its_locator_says() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Volume::open_or_create(dir.path(), false, 3).unwrap();
        let payload = vec![7u8; 5000];
        let hash = *blake3::hash(&payload).as_bytes();
        let o = v.append([4; 16], &payload, 0).unwrap();
        v.sync().unwrap();
        let path = volume_path(dir.path(), false, 3);
        assert!(needle_present(&path, o, 5000, &[4; 16], &hash).unwrap());
        let other = needle_present(&path, o, 5000, &[5; 16], &hash).unwrap();
        assert!(!other, "another chunk's piece");
        let len = needle_present(&path, o, 4999, &[4; 16], &hash).unwrap();
        assert!(!len, "another length");
        let h = needle_present(&path, o, 5000, &[4; 16], &[0; 32]).unwrap();
        assert!(!h, "another hash");
        let past = needle_present(&path, o + 4096 * 8, 5000, &[4; 16], &hash).unwrap();
        assert!(!past, "past the end of the volume");
        let inside = needle_present(&path, o + 1, 5000, &[4; 16], &hash).unwrap();
        assert!(!inside, "no header at that offset");
        let gone = volume_path(dir.path(), false, 9);
        let missing = needle_present(&gone, o, 5000, &[4; 16], &hash).unwrap();
        assert!(!missing, "no such volume (a replacement node's fresh disk)");
    }

    #[test]
    fn torn_write_is_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Volume::open_or_create(dir.path(), false, 1).unwrap();
        let o1 = v.append([1; 16], b"hello", 0).unwrap();
        let o2 = v.append([2; 16], &vec![3u8; 10_000], 0).unwrap();
        v.sync().unwrap();
        let path = volume_path(dir.path(), false, 1);
        assert_eq!(
            read_needle(
                &path,
                o2,
                10_000,
                blake3::hash(&vec![3u8; 10_000]).as_bytes()
            )
            .unwrap()
            .len(),
            10_000
        );
        // tear the second needle: cut 100 bytes off the end
        let len = std::fs::metadata(&path).unwrap().len();
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(len - 100)
            .unwrap();
        let v = Volume::open_or_create(dir.path(), false, 1).unwrap();
        assert_eq!(v.len, o2, "truncated back to the last intact needle");
        assert_eq!(
            read_needle(&path, o1, 5, blake3::hash(b"hello").as_bytes()).unwrap(),
            b"hello"
        );
        // flip a bit in the first needle's payload: a checksum mismatch
        let mut f = OpenOptions::new().write(true).open(&path).unwrap();
        f.seek(SeekFrom::Start(o1 + HEADER_LEN as u64)).unwrap();
        f.write_all(b"j").unwrap();
        assert!(read_needle(&path, o1, 5, blake3::hash(b"hello").as_bytes()).is_err());
    }
}
