//! The needle formats of the volume files, shared with the fuzz targets and `ctl verify`.
//!
//! Version 1 is the block store's piece: a 64-byte header, the payload, then zero padding to a
//! 4 KiB boundary. It stays readable for local test data:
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
//! Version 2 is one shard of a chunk placed by the cluster map ([`ShardHeader`]): a 128-byte
//! header, a table with a 4-byte hash of each 64 KiB block of the payload ([`block_hashes`]), the
//! payload, zero padding to 4 KiB. The header describes the shard completely, so a disk's index
//! can always be rebuilt from its volumes alone, and a rebuild of the chunk can check its result
//! against the chunk's own hash. The block table lets a read of a few KiB inside a shard check
//! just the blocks it reads instead of the whole shard. The header:
//!
//! ```text
//! 0    "AZLN"          4  magic
//! 4    version         1  = 2
//! 5    flags           1  bit 0: tombstone (a delete record without payload)
//! 6    pos             1  which shard of the chunk
//! 7    k, m            1  k in the high 4 bits, m in the low 4
//! 8    payload length  4  LE
//! 12   bucket id       8  LE
//! 20   chunk id       16
//! 36   chunk length    4  LE, bytes of the chunk this shard belongs to
//! 40   map epoch       8  LE, the epoch the shard was placed under
//! 48   PG              4  LE, the chunk's placement group
//! 52   written at      8  LE, unix seconds
//! 60   shard BLAKE3   32  of the payload
//! 92   chunk BLAKE3   32  of the whole chunk
//! 124  header CRC32C   4  over bytes 0..124
//! ```

pub const MAGIC: &[u8; 4] = b"AZLN";
pub const HEADER_LEN: usize = 64;
pub const ALIGN: u64 = 4096;
pub const VERSION: u8 = 1;
pub const FLAG_COLD: u8 = 1;

/// The version byte of a shard needle.
pub const VERSION_SHARD: u8 = 2;
/// Bytes of a shard needle's header.
pub const SHARD_HEADER_LEN: usize = 128;
/// A shard needle with this flag is a delete record: it has no payload and kills the shard its
/// header names (same chunk, position and shard hash).
pub const FLAG_TOMBSTONE: u8 = 1;
/// A shard needle with this flag holds no shard: after a crash its payload was found torn, so the
/// disk marked it in place. It keeps its length, so a walk over the volume goes on past it, and a
/// later rebuild of the index reads the same decision from the disk instead of making its own.
pub const FLAG_VOID: u8 = 2;
/// The largest shard payload: a whole chunk, which is what a shard is when k = 1.
pub const MAX_SHARD_LEN: u32 = crate::raft::CHUNK_SIZE.to_usize() as u32;
/// k and m share one byte of the header, 4 bits each.
pub const MAX_CODE_PART: u8 = 15;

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

/// The header of a shard needle (version 2). Everything a disk knows about a shard is here, so the
/// disk's index is a cache of these headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardHeader {
    /// [`FLAG_TOMBSTONE`], [`FLAG_VOID`] or nothing; other bits are refused, so a later format
    /// cannot be misread.
    pub flags: u8,
    /// Which shard of the chunk this is, below `k + m`.
    pub pos: u8,
    /// Data shards of the chunk's code, 1 to 15. With `m` a rebuild knows the code without asking.
    pub k: u8,
    /// Parity shards of the chunk's code, 0 to 15.
    pub m: u8,
    /// Payload bytes, at most [`MAX_SHARD_LEN`]; 0 for a tombstone.
    pub len: u32,
    /// The bucket the chunk belongs to (the metadata group's id), for garbage collection and quotas.
    pub bucket: u64,
    /// The chunk's id, which also picks its placement group.
    pub chunk: [u8; 16],
    /// Bytes of the whole chunk, at most the chunk size; a rebuild cuts its result to this length.
    pub chunk_len: u32,
    /// The map epoch the shard was placed under, as its receipt says.
    pub epoch: u64,
    /// The chunk's placement group: the index is ordered by it, so backfill and scrub scan ranges.
    pub pg: u32,
    /// When the shard was written (unix seconds), kept in the index too, so a rebuilt index is
    /// identical to the one it replaces.
    pub written_at: i64,
    /// BLAKE3 of the payload; a tombstone carries the hash of the shard it kills.
    pub blake3: [u8; 32],
    /// BLAKE3 of the whole chunk, so any rebuild can check its result.
    pub chunk_blake3: [u8; 32],
}

impl ShardHeader {
    pub fn is_tombstone(&self) -> bool {
        self.flags & FLAG_TOMBSTONE != 0
    }

    pub fn is_void(&self) -> bool {
        self.flags & FLAG_VOID != 0
    }

    /// Why this header is not one a writer may store, if it is not: unknown flags, a code outside
    /// 1..=15 data and 0..=15 parity shards, a position outside the code, a payload or chunk that
    /// is too long, or a tombstone with a payload.
    pub fn problem(&self) -> Option<&'static str> {
        if self.flags & !(FLAG_TOMBSTONE | FLAG_VOID) != 0 {
            return Some("unknown flags");
        }
        if self.is_tombstone() && self.is_void() {
            return Some("a delete record is never void");
        }
        if self.k == 0 || self.k > MAX_CODE_PART || self.m > MAX_CODE_PART {
            return Some("the code needs 1 to 15 data shards and at most 15 parity shards");
        }
        // k and m are at most 15 each here, so the sum fits a u8
        if self.pos >= self.k + self.m {
            return Some("the position is outside the code");
        }
        if self.len > MAX_SHARD_LEN {
            return Some("the payload is longer than a chunk");
        }
        if self.chunk_len as usize > crate::raft::CHUNK_SIZE.to_usize() {
            return Some("the chunk is longer than the chunk size");
        }
        if self.is_tombstone() && self.len != 0 {
            return Some("a tombstone has no payload");
        }
        None
    }

    pub fn encode(&self) -> [u8; SHARD_HEADER_LEN] {
        let mut h = [0u8; SHARD_HEADER_LEN];
        let mut w = Cursor { at: 0 };
        w.put(&mut h, MAGIC);
        let code = (self.k << 4) | (self.m & 0x0f);
        w.put(&mut h, &[VERSION_SHARD, self.flags, self.pos, code]);
        w.put(&mut h, &self.len.to_le_bytes());
        w.put(&mut h, &self.bucket.to_le_bytes());
        w.put(&mut h, &self.chunk);
        w.put(&mut h, &self.chunk_len.to_le_bytes());
        w.put(&mut h, &self.epoch.to_le_bytes());
        w.put(&mut h, &self.pg.to_le_bytes());
        w.put(&mut h, &self.written_at.to_le_bytes());
        w.put(&mut h, &self.blake3);
        w.put(&mut h, &self.chunk_blake3);
        let crc = crc32c(h.get(..CRC_AT).unwrap_or_default());
        w.put(&mut h, &crc.to_le_bytes());
        h
    }

    /// The header at the start of `h`, if it is an intact shard header that follows the rules of
    /// [`ShardHeader::problem`]. Never panics, whatever `h` holds.
    pub fn decode(h: &[u8]) -> Option<ShardHeader> {
        let body = h.get(..CRC_AT)?;
        let crc = h.get(CRC_AT..SHARD_HEADER_LEN)?;
        if crc32c(body).to_le_bytes().as_slice() != crc {
            return None;
        }
        let mut r = Cursor { at: 0 };
        if &r.take::<4>(body)? != MAGIC {
            return None;
        }
        let [version, flags, pos, code] = r.take::<4>(body)?;
        if version != VERSION_SHARD {
            return None;
        }
        // the fields are read in the order they are written in, which is their order on disk
        let header = ShardHeader {
            flags,
            pos,
            k: code >> 4,
            m: code & 0x0f,
            len: u32::from_le_bytes(r.take(body)?),
            bucket: u64::from_le_bytes(r.take(body)?),
            chunk: r.take(body)?,
            chunk_len: u32::from_le_bytes(r.take(body)?),
            epoch: u64::from_le_bytes(r.take(body)?),
            pg: u32::from_le_bytes(r.take(body)?),
            written_at: i64::from_le_bytes(r.take(body)?),
            blake3: r.take(body)?,
            chunk_blake3: r.take(body)?,
        };
        header.problem().is_none().then_some(header)
    }
}

/// Where the CRC of a shard header starts: everything before it is covered.
const CRC_AT: usize = SHARD_HEADER_LEN - 4;
// the fields of the layout above fill the header exactly
const _: () = assert!(4 + 4 + 4 + 8 + 16 + 4 + 8 + 4 + 8 + 32 + 32 + 4 == SHARD_HEADER_LEN);

/// A position in a fixed-size record, for writing and reading its fields one after the other
/// without indexing that could panic. The shard header and the receipt use it.
pub(crate) struct Cursor {
    /// The next byte to write or read.
    pub(crate) at: usize,
}

impl Cursor {
    pub(crate) fn put(&mut self, buf: &mut [u8], bytes: &[u8]) {
        let end = self.at.saturating_add(bytes.len());
        if let Some(dst) = buf.get_mut(self.at..end) {
            dst.copy_from_slice(bytes);
        }
        self.at = end;
    }

    pub(crate) fn take<const N: usize>(&mut self, buf: &[u8]) -> Option<[u8; N]> {
        let end = self.at.checked_add(N)?;
        let bytes = buf.get(self.at..end)?;
        self.at = end;
        bytes.try_into().ok()
    }
}

/// A shard's payload is also checked in blocks of this size: the needle keeps a short hash of
/// each block, so a read of a range inside the shard checks only the blocks it covers.
pub const BLOCK: u32 = 64 * 1024;
/// Bytes of one block's entry in the table: the first 4 bytes of the block's BLAKE3. That finds
/// rot and torn writes; the shard's full BLAKE3 stays the check of whole-shard reads.
pub const BLOCK_HASH_LEN: usize = 4;

/// Blocks of a payload of `len` bytes; the last one may be shorter.
pub fn shard_blocks(len: u32) -> u32 {
    len.div_ceil(BLOCK)
}

/// Bytes of the block table of a payload of `len` bytes.
pub fn shard_table_len(len: u32) -> u64 {
    u64::from(shard_blocks(len)) * BLOCK_HASH_LEN as u64
}

/// Where the payload starts inside a shard needle of `len` payload bytes: after the header and
/// the block table.
pub fn shard_payload_at(len: u32) -> u64 {
    SHARD_HEADER_LEN as u64 + shard_table_len(len)
}

/// Bytes a shard needle with `len` payload bytes occupies on disk: header, block table, payload,
/// padded to 4 KiB.
pub fn shard_needle_size(len: u32) -> u64 {
    let raw = shard_payload_at(len) + u64::from(len);
    raw.div_ceil(ALIGN) * ALIGN
}

/// The block table of `payload`: for each [`BLOCK`] of it, the first [`BLOCK_HASH_LEN`] bytes of
/// its BLAKE3, one after the other.
pub fn block_hashes(payload: &[u8]) -> Vec<u8> {
    let mut table = Vec::with_capacity(payload.len().div_ceil(BLOCK as usize) * BLOCK_HASH_LEN);
    for block in payload.chunks(BLOCK as usize) {
        let h = blake3::hash(block);
        table.extend_from_slice(h.as_bytes().get(..BLOCK_HASH_LEN).unwrap_or_default());
    }
    table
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ShardHeader {
        ShardHeader {
            flags: 0,
            pos: 5,
            k: 4,
            m: 2,
            len: 1_048_576,
            bucket: 0x0102_0304_0506_0708,
            chunk: [0xc1; 16],
            chunk_len: 4_000_000,
            epoch: 0x1122_3344_5566_7788,
            pg: 0x3fff,
            written_at: 1_760_000_000,
            blake3: [0xb3; 32],
            chunk_blake3: [0xcb; 32],
        }
    }

    #[test]
    fn a_shard_header_round_trips_and_a_flipped_bit_anywhere_is_refused() {
        let h = sample();
        let enc = h.encode();
        assert_eq!(ShardHeader::decode(&enc), Some(h.clone()));
        for i in 0..SHARD_HEADER_LEN {
            let mut bad = enc;
            bad[i] ^= 0x10;
            assert_eq!(ShardHeader::decode(&bad), None, "bit flipped in byte {i}");
        }
        assert_eq!(ShardHeader::decode(&enc[..127]), None, "a short header");
        let mut longer = enc.to_vec();
        longer.extend_from_slice(&[9u8; 50]);
        assert_eq!(
            ShardHeader::decode(&longer),
            Some(h),
            "the payload may follow"
        );
    }

    /// The layout is the on-disk format: every disk of every server must read it the same way,
    /// so the offsets are fixed here byte by byte.
    #[test]
    fn the_shard_header_layout_is_fixed() {
        let enc = sample().encode();
        assert_eq!(&enc[0..4], b"AZLN");
        assert_eq!(enc[4], 2, "version");
        assert_eq!(enc[5], 0, "flags");
        assert_eq!(enc[6], 5, "pos");
        assert_eq!(enc[7], 0x42, "k in the high nibble, m in the low");
        assert_eq!(&enc[8..12], &1_048_576u32.to_le_bytes());
        assert_eq!(&enc[12..20], &0x0102_0304_0506_0708u64.to_le_bytes());
        assert_eq!(&enc[20..36], &[0xc1; 16]);
        assert_eq!(&enc[36..40], &4_000_000u32.to_le_bytes());
        assert_eq!(&enc[40..48], &0x1122_3344_5566_7788u64.to_le_bytes());
        assert_eq!(&enc[48..52], &0x3fffu32.to_le_bytes());
        assert_eq!(&enc[52..60], &1_760_000_000i64.to_le_bytes());
        assert_eq!(&enc[60..92], &[0xb3; 32]);
        assert_eq!(&enc[92..124], &[0xcb; 32]);
        assert_eq!(&enc[124..128], &crc32c(&enc[..124]).to_le_bytes());
    }

    #[test]
    fn a_v1_piece_and_a_v2_shard_never_read_as_each_other() {
        let v1 = NeedleHeader {
            flags: 0,
            len: 10,
            chunk_id: [1; 16],
            blake3: [2; 32],
        }
        .encode();
        assert!(NeedleHeader::decode(&v1).is_some(), "v1 stays readable");
        let mut padded = v1.to_vec();
        padded.resize(SHARD_HEADER_LEN, 0);
        assert_eq!(ShardHeader::decode(&padded), None, "a v1 piece is no shard");
        let v2 = sample().encode();
        assert_eq!(NeedleHeader::decode(&v2), None, "a shard is no v1 piece");
    }

    #[test]
    fn a_header_that_breaks_a_rule_is_refused_even_with_a_good_crc() {
        let cases: Vec<(&str, ShardHeader)> = vec![
            ("no data shards", ShardHeader { k: 0, ..sample() }),
            ("k past 4 bits", ShardHeader { k: 16, ..sample() }),
            ("m past 4 bits", ShardHeader { m: 16, ..sample() }),
            ("pos outside the code", ShardHeader { pos: 6, ..sample() }),
            (
                "payload too long",
                ShardHeader {
                    len: MAX_SHARD_LEN + 1,
                    ..sample()
                },
            ),
            (
                "chunk too long",
                ShardHeader {
                    chunk_len: crate::raft::CHUNK_SIZE.to_usize() as u32 + 1,
                    ..sample()
                },
            ),
            (
                "a tombstone with a payload",
                ShardHeader {
                    flags: FLAG_TOMBSTONE,
                    ..sample()
                },
            ),
            (
                "an unknown flag",
                ShardHeader {
                    flags: 4,
                    ..sample()
                },
            ),
        ];
        for (why, h) in cases {
            assert!(h.problem().is_some(), "{why}: problem() names it");
            assert_eq!(ShardHeader::decode(&h.encode()), None, "{why}");
        }
        let tomb = ShardHeader {
            flags: FLAG_TOMBSTONE,
            len: 0,
            ..sample()
        };
        assert_eq!(tomb.problem(), None);
        assert!(ShardHeader::decode(&tomb.encode()).unwrap().is_tombstone());
        assert_eq!(sample().problem(), None);
    }

    #[test]
    fn a_void_needle_keeps_its_length_and_holds_no_shard() {
        let void = ShardHeader {
            flags: FLAG_VOID,
            ..sample()
        };
        assert_eq!(
            void.problem(),
            None,
            "a void needle keeps its payload length"
        );
        let back = ShardHeader::decode(&void.encode()).unwrap();
        assert!(back.is_void());
        assert!(!back.is_tombstone());
        assert_eq!(back.len, sample().len);
        assert!(!sample().is_void());
        let both = ShardHeader {
            flags: FLAG_VOID | FLAG_TOMBSTONE,
            len: 0,
            ..sample()
        };
        assert!(both.problem().is_some(), "a delete record is never void");
    }

    #[test]
    fn a_shard_needle_is_its_header_block_table_and_payload_padded_to_4_kib() {
        assert_eq!(shard_needle_size(0), 4096, "a tombstone");
        assert_eq!(shard_needle_size(4096 - 128 - 4), 4096, "one block");
        assert_eq!(shard_needle_size(4096 - 128 - 3), 8192);
        assert_eq!(
            shard_needle_size(1 << 20),
            (1 << 20) + 4096,
            "a 1 MiB shard: 16 blocks, 64 table bytes"
        );
        assert_eq!(
            shard_needle_size(MAX_SHARD_LEN),
            MAX_SHARD_LEN as u64 + 4096,
            "a 4 MiB shard: 64 blocks, 256 table bytes"
        );
        assert_eq!(shard_payload_at(1 << 20), 128 + 64);
        assert_eq!(shard_payload_at(0), 128);
    }

    #[test]
    fn a_payload_has_a_4_byte_blake3_per_64_kib_block() {
        assert_eq!(shard_blocks(0), 0);
        assert_eq!(shard_blocks(1), 1);
        assert_eq!(shard_blocks(BLOCK), 1);
        assert_eq!(shard_blocks(BLOCK + 1), 2);
        assert_eq!(shard_blocks(MAX_SHARD_LEN), 64);
        assert_eq!(shard_table_len(BLOCK + 1), 8);
        let payload: Vec<u8> = (0..BLOCK as usize + 10).map(|i| i as u8).collect();
        let table = block_hashes(&payload);
        assert_eq!(table.len(), 8, "two blocks");
        let first = blake3::hash(&payload[..BLOCK as usize]);
        let second = blake3::hash(&payload[BLOCK as usize..]);
        assert_eq!(&table[..4], &first.as_bytes()[..4]);
        assert_eq!(&table[4..], &second.as_bytes()[..4], "the short last block");
        assert!(block_hashes(&[]).is_empty());
    }
}
