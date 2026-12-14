//! The head of a container (section 2.4 and 2.5): the prelude of 256 bytes and up to 16 key slots, padded to
//! a multiple of 4096, and the footer (section 2.9).
//!
//! In suite 1 a key slot is 128 bytes, so the head is 4096 bytes whatever the number of slots, and the footer
//! is 256 bytes. In suite 3 the wrap of a key slot is the envelope of `azlin-crypto` (1,765 bytes) and a
//! slot takes 1,792, so the head is 8192 bytes for three slots and 32768 for sixteen. A signed footer of
//! suite 3 is the 256 bytes of the fixed part, the public key of the signer and the signature (7,645 bytes).
//! A reader reads the first 4096 bytes, takes the number of slots and the suite from them, and reads the
//! rest of the head ([`head_len`]). The sizes come from [`Suite`], never from a number written here.
//!
//! Every integer is little-endian. The prelude table of the specification gives a size of 8 to the rows
//! that hold a 64-bit offset and a 32-bit length; this crate reads each such row as the offset, then
//! the length, then zero padding up to the next row (CUT.md, "Layout"). The footer's byte layout is
//! also fixed in CUT.md: the specification names its fields and not their places.

use crate::{
    error::{Result, SdtError},
    suite::{Suite, DIGEST_BYTES, KEY_BYTES, SIGNATURE_BYTES},
};

/// `89 53 44 54 0D 0A 1A 0A`: a text-mode copy breaks it, which is the point.
pub const MAGIC: [u8; 8] = [0x89, 0x53, 0x44, 0x54, 0x0D, 0x0A, 0x1A, 0x0A];
/// The major version this crate reads and writes.
pub const MAJOR: u16 = 1;
/// The minor version this crate writes. A reader accepts any minor of its major.
pub const MINOR: u16 = 0;
/// The unit of the size of HEAD, and the part of it that every reader reads first. The head of suite 1 is this long.
pub const HEAD_BYTES: usize = 4096;
/// The prelude.
pub const PRELUDE_BYTES: usize = 256;
/// The unit of the size of a key slot. A slot of suite 1 is this long.
pub const SLOT_BYTES: usize = 128;
/// The bytes of a key slot before its wrap: the kind, the flags, the key id and the epoch.
pub const SLOT_FIXED_BYTES: usize = 14;
/// The most slots.
pub const MAX_SLOTS: usize = 16;
/// The footer, or the fixed part of it.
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
/// The type of the signature in the footer: none, the Ed25519 signature of suite 1 in the fixed part, or the two keys and the signature set of suite 3 after it.
const SIGNATURE_NONE: u8 = 0;
const SIGNATURE_ED25519: u8 = 1;
const SIGNATURE_HYBRID: u8 = 2;

/// The bytes of one key slot of `suite`: the fixed part and the wrap, padded to a whole number of [`SLOT_BYTES`].
#[must_use]
pub fn slot_bytes(suite: Suite) -> usize {
    (SLOT_FIXED_BYTES + suite.wrap_bytes()).div_ceil(SLOT_BYTES) * SLOT_BYTES
}

/// The bytes of HEAD for `slots` key slots of `suite`: the prelude and the slots, padded to a multiple of [`HEAD_BYTES`].
#[must_use]
pub fn head_bytes(suite: Suite, slots: usize) -> usize {
    (PRELUDE_BYTES + slots * slot_bytes(suite)).div_ceil(HEAD_BYTES).max(1) * HEAD_BYTES
}

/// The bytes of the footer of `suite`, signed or not.
#[must_use]
pub fn footer_bytes(suite: Suite, signed: bool) -> usize {
    match (suite, signed) {
        (Suite::V3, true) => FOOTER_BYTES + suite.signer_public_bytes() + suite.signature_bytes(),
        _ => FOOTER_BYTES,
    }
}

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
    /// The file key wrapped to a public key (HPKE in suite 1, the envelope of `azlin-crypto` in suite 3).
    Hpke,
}

/// A key slot: [`slot_bytes`] of the suite of the container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub kind: SlotKind,
    /// Bit 0: made for a bridge.
    pub flags: u8,
    /// The first 8 bytes of the hash of the key id: for `hpke`, of the public key.
    pub kid: [u8; 8],
    /// The epoch of the wrapped file key.
    pub epoch: u32,
    /// For `hpke`: the wrap of the file key, [`Suite::wrap_bytes`] long. For the other kinds the bytes that stand there.
    pub wrap: Vec<u8>,
}

/// The flag bit of a slot made for a bridge.
pub const SLOT_FOR_BRIDGE: u8 = 1;

impl Slot {
    /// The key id of a public key: the first 8 bytes of its hash.
    #[must_use]
    pub fn kid_of(suite: Suite, public: &[u8]) -> [u8; 8] {
        let digest = suite.digest(&[public]);
        let mut kid = [0u8; 8];
        kid.copy_from_slice(&digest[..8]);
        kid
    }

    /// Writes the slot into `out`, which is [`slot_bytes`] long and zero. A wrap that is longer than the room is cut: a reader
    /// refuses the container then, and the writer never makes one.
    fn write(&self, out: &mut [u8]) {
        out[0] = match self.kind {
            SlotKind::Empty => 0,
            SlotKind::Sym => 1,
            SlotKind::Hpke => 2,
        };
        out[1] = self.flags;
        out[2..10].copy_from_slice(&self.kid);
        out[10..14].copy_from_slice(&self.epoch.to_le_bytes());
        let room = out.len() - SLOT_FIXED_BYTES;
        let take = self.wrap.len().min(room);
        out[SLOT_FIXED_BYTES..SLOT_FIXED_BYTES + take].copy_from_slice(&self.wrap[..take]);
    }

    fn read(suite: Suite, bytes: &[u8]) -> Result<Slot> {
        let kind = match bytes[0] {
            0 => SlotKind::Empty,
            1 => SlotKind::Sym,
            2 => SlotKind::Hpke,
            other => return Err(SdtError::reject(2, "sdt-reject-slot-type", format!("a key slot of type {other} is not known to this build"))),
        };
        let end = SLOT_FIXED_BYTES + suite.wrap_bytes();
        // Suite 1 never checked the bytes after the wrap, and a container of it reads as it did. A slot of suite 3 has none set.
        if suite != Suite::V1 && bytes[end..].iter().any(|byte| *byte != 0) {
            return Err(SdtError::reject(2, "sdt-reject-slot-padding", "a key slot has bytes set after its wrap that this version leaves at zero"));
        }
        Ok(Slot { kind, flags: bytes[1], kid: array_at(bytes, 2), epoch: u32_at(bytes, 10), wrap: bytes[SLOT_FIXED_BYTES..end].to_vec() })
    }
}

/// HEAD: the prelude, the slots, the CRC. At most [`MAX_SLOTS`] slots are written; the caller checks the count. The slots have
/// the size of the suite the prelude names (a prelude of a suite this build does not know is written with the sizes of suite 1:
/// a test of a refusal needs one).
#[must_use]
pub fn encode_head(prelude: &Prelude, slots: &[Slot]) -> Vec<u8> {
    let suite = Suite::from_id(prelude.suite).unwrap_or(Suite::V1);
    let slot_len = slot_bytes(suite);
    let count = slots.len().min(MAX_SLOTS);
    let mut head = vec![0u8; head_bytes(suite, count)];
    prelude.write(&mut head[..PRELUDE_BYTES]);
    for (index, slot) in slots.iter().take(MAX_SLOTS).enumerate() {
        let at = PRELUDE_BYTES + index * slot_len;
        slot.write(&mut head[at..at + slot_len]);
    }
    let crc = crc32c(&head);
    head[CRC_AT..CRC_AT + 4].copy_from_slice(&crc.to_le_bytes());
    head
}

/// The bytes of HEAD, from its first [`HEAD_BYTES`] bytes (or more): the magic, the major version, the critical features, the
/// suite, the block size and the number of slots are checked (rules 1 and 2), the CRC is not.
///
/// # Errors
///
/// Rule 3: `sdt-reject-truncated` for fewer than [`HEAD_BYTES`] bytes. Rule 1: `sdt-reject-magic`, `sdt-reject-major`,
/// `sdt-reject-crit`. Rule 2: `sdt-reject-suite`, `sdt-reject-block-log2`, `sdt-reject-slots`.
pub fn head_len(bytes: &[u8]) -> Result<usize> {
    if bytes.len() < HEAD_BYTES {
        return Err(SdtError::reject(3, "sdt-reject-truncated", format!("the file is {} bytes, the head alone is at least {HEAD_BYTES}", bytes.len())));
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
    let suite = Suite::from_id(bytes[48])?;
    let block_log2 = bytes[49];
    if !(MIN_BLOCK_LOG2..=MAX_BLOCK_LOG2).contains(&block_log2) {
        return Err(SdtError::reject(2, "sdt-reject-block-log2", format!("block_log2 is {block_log2}, it must be from {MIN_BLOCK_LOG2} to {MAX_BLOCK_LOG2}")));
    }
    let nslots = u16_at(bytes, 50);
    if nslots == 0 || usize::from(nslots) > MAX_SLOTS {
        return Err(SdtError::reject(2, "sdt-reject-slots", format!("the container has {nslots} key slots, it must have from 1 to {MAX_SLOTS}")));
    }
    Ok(head_bytes(suite, usize::from(nslots)))
}

/// Reads HEAD (rules 1 and 2 of section 2.14). `bytes` holds the whole head ([`head_len`] says how long it is) and may hold
/// more.
///
/// # Errors
///
/// As [`head_len`], `sdt-reject-truncated` for less than the head it names, `sdt-reject-slot-type` and `sdt-reject-slot-padding`
/// for a slot, and `sdt-reject-head-crc` for damage.
pub fn decode_head(bytes: &[u8]) -> Result<(Prelude, Vec<Slot>)> {
    let len = head_len(bytes)?;
    if bytes.len() < len {
        return Err(SdtError::reject(3, "sdt-reject-truncated", format!("the file is {} bytes, the head alone is {len}", bytes.len())));
    }
    let suite = Suite::from_id(bytes[48])?;
    let nslots = u16_at(bytes, 50);
    let mut copy = bytes[..len].to_vec();
    let stored = u32_at(&copy, CRC_AT);
    copy[CRC_AT..CRC_AT + 4].fill(0);
    if crc32c(&copy) != stored {
        return Err(SdtError::reject(2, "sdt-reject-head-crc", "the head of the container is damaged (its CRC-32C does not match)"));
    }
    let prelude = Prelude {
        major: u16_at(bytes, 8),
        minor: u16_at(bytes, 10),
        crit: u32_at(bytes, 12),
        site_id: array_at(bytes, 16),
        container_id: array_at(bytes, 32),
        suite: bytes[48],
        block_log2: bytes[49],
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
    let slot_len = slot_bytes(suite);
    let mut slots = Vec::with_capacity(usize::from(nslots));
    for index in 0..usize::from(nslots) {
        let at = PRELUDE_BYTES + index * slot_len;
        slots.push(Slot::read(suite, &bytes[at..at + slot_len])?);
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
    /// The publisher's public key and the signature, when the container is signed: [`Suite::signer_public_bytes`] and
    /// [`Suite::signature_bytes`] long.
    pub signature: Option<(Vec<u8>, Vec<u8>)>,
}

impl Footer {
    /// The bytes of the footer of a container of `suite`: [`footer_bytes`] long. In suite 1 the key and the signature are in the
    /// fixed part, in type 1. In suite 3 the type is 2, bytes 120 and 124 hold the length of the key and of the signature (u32),
    /// and the key and the signature follow the fixed part.
    #[must_use]
    pub fn to_bytes(&self, suite: Suite) -> Vec<u8> {
        let mut out = vec![0u8; FOOTER_BYTES];
        out[0..8].copy_from_slice(&FOOTER_MAGIC);
        out[8..40].copy_from_slice(&self.root);
        out[40..72].copy_from_slice(&self.meta_hash);
        out[72..80].copy_from_slice(&self.version.to_le_bytes());
        out[80..96].copy_from_slice(&self.container_id);
        out[96..112].copy_from_slice(&self.site_id);
        if let Some((public, signature)) = &self.signature {
            match suite {
                Suite::V1 => {
                    out[112] = SIGNATURE_ED25519;
                    let (public_take, signature_take) = (public.len().min(KEY_BYTES), signature.len().min(SIGNATURE_BYTES));
                    out[120..120 + public_take].copy_from_slice(&public[..public_take]);
                    out[152..152 + signature_take].copy_from_slice(&signature[..signature_take]);
                }
                Suite::V3 => {
                    out[112] = SIGNATURE_HYBRID;
                    out[120..124].copy_from_slice(&u32::try_from(public.len()).unwrap_or(u32::MAX).to_le_bytes());
                    out[124..128].copy_from_slice(&u32::try_from(signature.len()).unwrap_or(u32::MAX).to_le_bytes());
                    out.extend_from_slice(public);
                    out.extend_from_slice(signature);
                }
            }
        }
        out
    }

    /// Reads the footer of a container of `suite`: all the bytes from `footer_off` to the end of the file.
    ///
    /// # Errors
    ///
    /// Rule 3: `sdt-reject-footer` (the magic, the size, a byte that must be zero). Rule 7: `sdt-reject-signature-type` for a
    /// signature type that this suite does not have or this build does not know.
    pub fn from_bytes(suite: Suite, bytes: &[u8]) -> Result<Footer> {
        let refused = |detail: &'static str| SdtError::reject(3, "sdt-reject-footer", detail);
        if bytes.len() < FOOTER_BYTES || bytes[0..8] != FOOTER_MAGIC {
            return Err(refused("the end of the file is no footer of this format"));
        }
        let zero = |from: usize, to: usize| bytes[from..to].iter().all(|byte| *byte == 0);
        let kind = bytes[112];
        let (signature, unused_ok, size_ok) = match (kind, suite) {
            (SIGNATURE_NONE, _) => (None, zero(113, FOOTER_BYTES), bytes.len() == FOOTER_BYTES),
            (SIGNATURE_ED25519, Suite::V1) => (Some((bytes[120..152].to_vec(), bytes[152..216].to_vec())), zero(113, 120) && zero(216, FOOTER_BYTES), bytes.len() == FOOTER_BYTES),
            (SIGNATURE_HYBRID, Suite::V3) => {
                let public_len = usize::try_from(u32_at(bytes, 120)).unwrap_or(usize::MAX);
                let signature_len = usize::try_from(u32_at(bytes, 124)).unwrap_or(usize::MAX);
                if public_len != suite.signer_public_bytes() || signature_len != suite.signature_bytes() || bytes.len() != footer_bytes(suite, true) {
                    return Err(refused("the key and the signature of the footer are not the sizes that suite 3 gives them"));
                }
                let split = FOOTER_BYTES + public_len;
                (Some((bytes[FOOTER_BYTES..split].to_vec(), bytes[split..].to_vec())), zero(113, 120) && zero(128, FOOTER_BYTES), true)
            }
            (other, _) => return Err(SdtError::reject(7, "sdt-reject-signature-type", format!("the signature is of type {other}, which suite {} does not use or this build does not know", suite.id()))),
        };
        if !unused_ok {
            return Err(refused("the footer has bytes set that this version leaves at zero"));
        }
        if !size_ok {
            return Err(refused("the end of the file is no footer of this format"));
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

/// The `info` of the wrap of a key slot: `"sdt1 slot" || site_id || epoch` (the epoch as `u32`,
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
