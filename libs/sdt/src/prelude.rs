//! The head of a container (section 2.4 and 2.5): the prelude of 256 bytes and up to 16 key slots of
//! 128 bytes, padded to 4096, and the footer of 256 bytes (section 2.9).
//!
//! Every integer is little-endian. The prelude table of the specification gives a size of 8 to the rows
//! that hold a 64-bit offset and a 32-bit length; this crate reads each such row as the offset, then
//! the length, then zero padding up to the next row (CUT.md, "Layout"). The footer's byte layout is
//! also fixed in CUT.md: the specification names its fields and not their places.

use crate::{
    error::{Result, SdtError},
    suite::{Suite, DIGEST_BYTES, KEY_BYTES, SIGNATURE_BYTES, WRAP_BYTES},
};

/// `89 53 44 54 0D 0A 1A 0A`: a text-mode copy breaks it, which is the point.
pub const MAGIC: [u8; 8] = [0x89, 0x53, 0x44, 0x54, 0x0D, 0x0A, 0x1A, 0x0A];
/// The major version this crate reads and writes.
pub const MAJOR: u16 = 1;
/// The minor version this crate writes. A reader accepts any minor of its major.
pub const MINOR: u16 = 0;
/// HEAD: the prelude and the slots, padded.
pub const HEAD_BYTES: usize = 4096;
/// The prelude.
pub const PRELUDE_BYTES: usize = 256;
/// One key slot.
pub const SLOT_BYTES: usize = 128;
/// The most slots.
pub const MAX_SLOTS: usize = 16;
/// The footer.
pub const FOOTER_BYTES: usize = 256;
/// The bytes a stored block has beyond its plain size: the tag.
pub const BLOCK_TAG_BYTES: u64 = 16;
/// The smallest and the largest `block_log2`.
pub const MIN_BLOCK_LOG2: u8 = 18;
pub const MAX_BLOCK_LOG2: u8 = 22;
/// The block size the writer uses: 1 MiB.
pub const DEFAULT_BLOCK_LOG2: u8 = 20;
/// The magic of the footer.
pub const FOOTER_MAGIC: [u8; 8] = *b"SDTFOOT1";

const CRC_AT: usize = 52;

/// The CRC-32C (Castagnoli) of `data`: it catches damage, not attack.
#[must_use]
pub fn crc32c(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0x82F6_3B78 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// The prelude (section 2.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prelude {
    pub major: u16,
    pub minor: u16,
    pub crit: u32,
    pub site_id: [u8; 16],
    pub container_id: [u8; 16],
    pub suite: u8,
    pub block_log2: u8,
    pub nslots: u16,
    pub meta_off: u64,
    pub meta_len: u32,
    pub tree_off: u64,
    pub tree_len: u32,
    pub data_off: u64,
    pub block_count: u32,
    pub size_total: u64,
    pub footer_off: u64,
}

impl Prelude {
    /// The plain size of a block.
    #[must_use]
    pub fn block_bytes(&self) -> u64 {
        1u64 << self.block_log2
    }

    /// The bytes a block takes in DATA: its size and its tag.
    #[must_use]
    pub fn stored_block_bytes(&self) -> u64 {
        self.block_bytes() + BLOCK_TAG_BYTES
    }

    /// The bytes of DATA.
    #[must_use]
    pub fn data_bytes(&self) -> u64 {
        u64::from(self.block_count) * self.stored_block_bytes()
    }

    fn write(&self, out: &mut [u8]) {
        out[0..8].copy_from_slice(&MAGIC);
        out[8..10].copy_from_slice(&self.major.to_le_bytes());
        out[10..12].copy_from_slice(&self.minor.to_le_bytes());
        out[12..16].copy_from_slice(&self.crit.to_le_bytes());
        out[16..32].copy_from_slice(&self.site_id);
        out[32..48].copy_from_slice(&self.container_id);
        out[48] = self.suite;
        out[49] = self.block_log2;
        out[50..52].copy_from_slice(&self.nslots.to_le_bytes());
        // 52..56: head_crc, filled by `encode_head`
        out[56..64].copy_from_slice(&self.meta_off.to_le_bytes());
        out[64..68].copy_from_slice(&self.meta_len.to_le_bytes());
        out[72..80].copy_from_slice(&self.tree_off.to_le_bytes());
        out[80..84].copy_from_slice(&self.tree_len.to_le_bytes());
        out[88..96].copy_from_slice(&self.data_off.to_le_bytes());
        out[96..100].copy_from_slice(&self.block_count.to_le_bytes());
        out[104..112].copy_from_slice(&self.size_total.to_le_bytes());
        out[112..120].copy_from_slice(&self.footer_off.to_le_bytes());
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    let mut word = [0u8; 2];
    word.copy_from_slice(&bytes[at..at + 2]);
    u16::from_le_bytes(word)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut word = [0u8; 4];
    word.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(word)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut word = [0u8; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(word)
}

fn array_at<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&bytes[at..at + N]);
    out
}

/// What a key slot holds (section 2.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Empty,
    /// A key for a browser, from the link's fragment. Not in this cut: a reader skips it.
    Sym,
    /// The file key wrapped to a public key (HPKE).
    Hpke,
}

/// A key slot of 128 bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub kind: SlotKind,
    /// Bit 0: made for a bridge.
    pub flags: u8,
    /// The first 8 bytes of the hash of the key id: for `hpke`, of the public key.
    pub kid: [u8; 8],
    /// The epoch of the wrapped file key.
    pub epoch: u32,
    /// For `hpke`: the encapsulated key and the sealed file key.
    pub wrap: [u8; WRAP_BYTES],
}

/// The flag bit of a slot made for a bridge.
pub const SLOT_FOR_BRIDGE: u8 = 1;

impl Slot {
    /// The key id of a public key: the first 8 bytes of its hash.
    #[must_use]
    pub fn kid_of(suite: Suite, public: &[u8; KEY_BYTES]) -> [u8; 8] {
        let digest = suite.digest(&[public]);
        let mut kid = [0u8; 8];
        kid.copy_from_slice(&digest[..8]);
        kid
    }

    fn write(&self, out: &mut [u8]) {
        out[0] = match self.kind {
            SlotKind::Empty => 0,
            SlotKind::Sym => 1,
            SlotKind::Hpke => 2,
        };
        out[1] = self.flags;
        out[2..10].copy_from_slice(&self.kid);
        out[10..14].copy_from_slice(&self.epoch.to_le_bytes());
        out[14..14 + WRAP_BYTES].copy_from_slice(&self.wrap);
    }

    fn read(bytes: &[u8]) -> Result<Slot> {
        let kind = match bytes[0] {
            0 => SlotKind::Empty,
            1 => SlotKind::Sym,
            2 => SlotKind::Hpke,
            other => return Err(SdtError::reject(2, "sdt-reject-slot-type", format!("a key slot of type {other} is not known to this build"))),
        };
        Ok(Slot { kind, flags: bytes[1], kid: array_at(bytes, 2), epoch: u32_at(bytes, 10), wrap: array_at(bytes, 14) })
    }
}

/// HEAD: the prelude, the slots, the CRC. At most [`MAX_SLOTS`] slots are written; the caller checks
/// the count.
#[must_use]
pub fn encode_head(prelude: &Prelude, slots: &[Slot]) -> Vec<u8> {
    let mut head = vec![0u8; HEAD_BYTES];
    prelude.write(&mut head[..PRELUDE_BYTES]);
    for (index, slot) in slots.iter().take(MAX_SLOTS).enumerate() {
        let at = PRELUDE_BYTES + index * SLOT_BYTES;
        slot.write(&mut head[at..at + SLOT_BYTES]);
    }
    let crc = crc32c(&head);
    head[CRC_AT..CRC_AT + 4].copy_from_slice(&crc.to_le_bytes());
    head
}

/// Reads HEAD (rules 1 and 2 of section 2.14).
///
/// # Errors
///
/// Rule 1: `sdt-reject-magic`, `sdt-reject-major`, `sdt-reject-crit`. Rule 2: `sdt-reject-block-log2`,
/// `sdt-reject-slots`, `sdt-reject-suite`, `sdt-reject-slot-type`, and `sdt-reject-head-crc` for damage.
pub fn decode_head(bytes: &[u8]) -> Result<(Prelude, Vec<Slot>)> {
    if bytes.len() < HEAD_BYTES {
        return Err(SdtError::reject(3, "sdt-reject-truncated", format!("the file is {} bytes, the head alone is {HEAD_BYTES}", bytes.len())));
    }
    if bytes[0..8] != MAGIC {
        return Err(SdtError::reject(1, "sdt-reject-magic", "the file does not start with the magic of a .sdt container (a text-mode copy breaks it)"));
    }
    let major = u16_at(bytes, 8);
    if major != MAJOR {
        return Err(SdtError::reject(1, "sdt-reject-major", format!("the container is of major version {major}, this build reads {MAJOR}")));
    }
    let crit = u32_at(bytes, 12);
    if crit != 0 {
        return Err(SdtError::reject(1, "sdt-reject-crit", format!("the container needs the features {crit:#x} that this build does not know")));
    }
    let suite = bytes[48];
    Suite::from_id(suite)?;
    let block_log2 = bytes[49];
    if !(MIN_BLOCK_LOG2..=MAX_BLOCK_LOG2).contains(&block_log2) {
        return Err(SdtError::reject(2, "sdt-reject-block-log2", format!("block_log2 is {block_log2}, it must be from {MIN_BLOCK_LOG2} to {MAX_BLOCK_LOG2}")));
    }
    let nslots = u16_at(bytes, 50);
    if nslots == 0 || usize::from(nslots) > MAX_SLOTS {
        return Err(SdtError::reject(2, "sdt-reject-slots", format!("the container has {nslots} key slots, it must have from 1 to {MAX_SLOTS}")));
    }
    let mut copy = bytes[..HEAD_BYTES].to_vec();
    let stored = u32_at(&copy, CRC_AT);
    copy[CRC_AT..CRC_AT + 4].fill(0);
    if crc32c(&copy) != stored {
        return Err(SdtError::reject(2, "sdt-reject-head-crc", "the head of the container is damaged (its CRC-32C does not match)"));
    }
    let prelude = Prelude {
        major,
        minor: u16_at(bytes, 10),
        crit,
        site_id: array_at(bytes, 16),
        container_id: array_at(bytes, 32),
        suite,
        block_log2,
        nslots,
        meta_off: u64_at(bytes, 56),
        meta_len: u32_at(bytes, 64),
        tree_off: u64_at(bytes, 72),
        tree_len: u32_at(bytes, 80),
        data_off: u64_at(bytes, 88),
        block_count: u32_at(bytes, 96),
        size_total: u64_at(bytes, 104),
        footer_off: u64_at(bytes, 112),
    };
    let mut slots = Vec::with_capacity(usize::from(nslots));
    for index in 0..usize::from(nslots) {
        let at = PRELUDE_BYTES + index * SLOT_BYTES;
        slots.push(Slot::read(&bytes[at..at + SLOT_BYTES])?);
    }
    Ok((prelude, slots))
}

/// The footer (section 2.9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footer {
    pub root: [u8; DIGEST_BYTES],
    pub meta_hash: [u8; DIGEST_BYTES],
    pub version: u64,
    pub container_id: [u8; 16],
    pub site_id: [u8; 16],
    /// The publisher's public key and the signature, when the container is signed.
    pub signature: Option<([u8; KEY_BYTES], [u8; SIGNATURE_BYTES])>,
}

impl Footer {
    /// The 256 bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; FOOTER_BYTES];
        out[0..8].copy_from_slice(&FOOTER_MAGIC);
        out[8..40].copy_from_slice(&self.root);
        out[40..72].copy_from_slice(&self.meta_hash);
        out[72..80].copy_from_slice(&self.version.to_le_bytes());
        out[80..96].copy_from_slice(&self.container_id);
        out[96..112].copy_from_slice(&self.site_id);
        if let Some((public, signature)) = &self.signature {
            out[112] = 1;
            out[120..152].copy_from_slice(public);
            out[152..216].copy_from_slice(signature);
        }
        out
    }

    /// Reads the 256 bytes.
    ///
    /// # Errors
    ///
    /// Rule 3: `sdt-reject-footer` (the magic, the size, a byte that must be zero). Rule 7:
    /// `sdt-reject-signature-type` for a signature type this build does not know.
    pub fn from_bytes(bytes: &[u8]) -> Result<Footer> {
        if bytes.len() != FOOTER_BYTES || bytes[0..8] != FOOTER_MAGIC {
            return Err(SdtError::reject(3, "sdt-reject-footer", "the end of the file is no footer of this format"));
        }
        let signature = match bytes[112] {
            0 => None,
            1 => Some((array_at(bytes, 120), array_at(bytes, 152))),
            other => return Err(SdtError::reject(7, "sdt-reject-signature-type", format!("the signature is of type {other}, which this build does not know"))),
        };
        let unused_ok = bytes[113..120].iter().all(|b| *b == 0) && bytes[216..].iter().all(|b| *b == 0) && (signature.is_some() || bytes[120..216].iter().all(|b| *b == 0));
        if !unused_ok {
            return Err(SdtError::reject(3, "sdt-reject-footer", "the footer has bytes set that this version leaves at zero"));
        }
        Ok(Footer { root: array_at(bytes, 8), meta_hash: array_at(bytes, 40), version: u64_at(bytes, 72), container_id: array_at(bytes, 80), site_id: array_at(bytes, 96), signature })
    }

    /// What the signature covers (section 2.9): `"sdt1-root" || site_id || container_id || version ||
    /// root || meta_hash`.
    #[must_use]
    pub fn signed_message(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(9 + 16 + 16 + 8 + 32 + 32);
        out.extend_from_slice(b"sdt1-root");
        out.extend_from_slice(&self.site_id);
        out.extend_from_slice(&self.container_id);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.root);
        out.extend_from_slice(&self.meta_hash);
        out
    }
}

/// The `info` of the HPKE wrap of a key slot: `"sdt1 slot" || site_id || epoch` (the epoch as `u32`,
/// little-endian). It binds a wrap to its site and its epoch; CUT.md fixes it, the specification names
/// no `info`.
#[must_use]
pub fn slot_info(site_id: &[u8; 16], epoch: u32) -> Vec<u8> {
    let mut info = Vec::with_capacity(9 + 16 + 4);
    info.extend_from_slice(b"sdt1 slot");
    info.extend_from_slice(site_id);
    info.extend_from_slice(&epoch.to_le_bytes());
    info
}

#[cfg(test)]
#[path = "prelude_test.rs"]
mod tests;
