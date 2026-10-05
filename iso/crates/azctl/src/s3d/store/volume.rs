//! Append-only volume files and needles (§4.5).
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
//! fails, and the file is truncated to the last good needle.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const MAGIC: &[u8; 4] = b"AZLN";
pub const HEADER_LEN: usize = 64;
pub const ALIGN: u64 = 4096;
pub const VERSION: u8 = 1;
pub const FLAG_COLD: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedleHeader {
    pub flags: u8,
    pub len: u32,
    pub chunk_id: [u8; 16],
    pub blake3: [u8; 32],
}

impl NeedleHeader {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[0..4].copy_from_slice(MAGIC);
        h[4] = VERSION;
        h[5] = self.flags;
        h[8..12].copy_from_slice(&self.len.to_le_bytes());
        h[12..28].copy_from_slice(&self.chunk_id);
        h[28..60].copy_from_slice(&self.blake3);
        let crc = crc32c(&h[..60]);
        h[60..64].copy_from_slice(&crc.to_le_bytes());
        h
    }

    pub fn decode(h: &[u8]) -> Option<NeedleHeader> {
        if h.len() < HEADER_LEN || &h[0..4] != MAGIC || h[4] != VERSION {
            return None;
        }
        let crc = u32::from_le_bytes(h[60..64].try_into().ok()?);
        if crc32c(&h[..60]) != crc {
            return None;
        }
        Some(NeedleHeader {
            flags: h[5],
            len: u32::from_le_bytes(h[8..12].try_into().ok()?),
            chunk_id: h[12..28].try_into().ok()?,
            blake3: h[28..60].try_into().ok()?,
        })
    }
}

/// Bytes a needle of `len` payload bytes occupies on disk.
pub fn needle_size(len: u32) -> u64 {
    let raw = HEADER_LEN as u64 + len as u64;
    raw.div_ceil(ALIGN) * ALIGN
}

/// CRC-32C (Castagnoli), table-driven; small and dependency-free.
pub fn crc32c(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0x82F6_3B78 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *e = c;
        }
        t
    });
    let mut crc = !0u32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

pub fn volume_path(dir: &Path, cold: bool, volume: u32) -> PathBuf {
    dir.join(if cold { "cold" } else { "volumes" })
        .join(format!("v{volume:08x}.dat"))
}

/// One open volume file at its append position.
pub struct Volume {
    pub number: u32,
    pub cold: bool,
    pub file: File,
    pub len: u64,
}

impl Volume {
    pub fn open_or_create(dir: &Path, cold: bool, number: u32) -> io::Result<Volume> {
        let path = volume_path(dir, cold, number);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut file = OpenOptions::new()
            .read(true)
            .append(false)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        let len = recover_tail(&mut file)?;
        file.set_len(len)?;
        file.seek(SeekFrom::Start(len))?;
        Ok(Volume {
            number,
            cold,
            file,
            len,
        })
    }

    /// Appends one needle; returns its offset. The caller syncs (group commit).
    pub fn append(&mut self, chunk_id: [u8; 16], payload: &[u8], flags: u8) -> io::Result<u64> {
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
        self.file.write_all(&buf)?;
        self.len += total;
        Ok(offset)
    }

    pub fn sync(&self) -> io::Result<()> {
        fdatasync(&self.file)
    }
}

#[cfg(target_os = "linux")]
pub fn fdatasync(f: &File) -> io::Result<()> {
    f.sync_data()
}

/// macOS: `fsync` does not reach the platter; std's `sync_all` issues `fcntl(F_FULLFSYNC)` there (§10).
#[cfg(not(target_os = "linux"))]
pub fn fdatasync(f: &File) -> io::Result<()> {
    f.sync_all()
}

/// Cold volumes are numbered from here (§18.1), so a locator's volume number says which directory it is in.
pub const COLD_BASE: u32 = 0x8000_0000;

pub fn is_cold(volume: u32) -> bool {
    volume >= COLD_BASE
}

/// Walks the file from the start and returns the length up to the last intact needle.
pub fn recover_tail(file: &mut File) -> io::Result<u64> {
    let total = file.metadata()?.len();
    let mut pos = 0u64;
    let mut header = [0u8; HEADER_LEN];
    file.seek(SeekFrom::Start(0))?;
    while pos + HEADER_LEN as u64 <= total {
        file.seek(SeekFrom::Start(pos))?;
        if file.read_exact(&mut header).is_err() {
            break;
        }
        let Some(h) = NeedleHeader::decode(&header) else {
            break;
        };
        let size = needle_size(h.len);
        if pos + size > total {
            break;
        }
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
    }
    Ok(pos)
}

/// Reads and verifies one needle's payload.
pub fn read_needle(
    path: &Path,
    offset: u64,
    len: u32,
    expect_blake3: &[u8; 32],
) -> io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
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

/// Every needle in a volume (scrub, chaos checks): `(offset, header)`.
pub fn scan(path: &Path) -> io::Result<Vec<(u64, NeedleHeader)>> {
    let mut f = File::open(path)?;
    let total = f.metadata()?.len();
    let mut out = Vec::new();
    let mut pos = 0u64;
    let mut header = [0u8; HEADER_LEN];
    while pos + HEADER_LEN as u64 <= total {
        f.seek(SeekFrom::Start(pos))?;
        f.read_exact(&mut header)?;
        let Some(h) = NeedleHeader::decode(&header) else {
            break;
        };
        let size = needle_size(h.len);
        out.push((pos, h));
        pos += size;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
        assert_eq!(needle_size(0), 4096);
        assert_eq!(needle_size(4096 - 64), 4096);
        assert_eq!(needle_size(4096 - 63), 8192);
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
