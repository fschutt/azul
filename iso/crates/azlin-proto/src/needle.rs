//! The needle format of the volume files (§4.5), shared with the fuzz targets and `ctl verify`.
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
