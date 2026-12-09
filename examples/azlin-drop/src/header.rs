//! The 24 bytes every sealed file starts with (crypto audit 2026-12-09, section 0.4).
//!
//! ```text
//! offset  size  field
//! 0       4     magic     "AZX" and the kind byte (1 = envelope)
//! 4       1     fmt_ver   the version of this header and layout (1)
//! 5       2     suite     suite id, big endian
//! 7       16    key_id    the first 16 bytes of SHA-384 over the suite id and the recipient's public bundle
//! 23      1     flags     bit 0: critical extensions follow; the others are zero
//! ```

use crate::error::DropError;

/// The first three bytes of every sealed file.
pub static MAGIC: [u8; 3] = *b"AZX";
/// The kind of an envelope, the one kind of this crate.
pub const KIND_ENVELOPE: u8 = 1;
/// The format version of the header and of the envelope layout.
pub const FMT_VER: u8 = 1;
/// Bytes of the header.
pub const HEADER_LEN: usize = 24;

/// The decoded header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: u8,
    pub fmt_ver: u8,
    pub suite: u16,
    pub key_id: [u8; 16],
    pub flags: u8,
}

impl Header {
    /// The header of an envelope under `suite` for the key `key_id`.
    #[must_use]
    pub fn envelope(suite: u16, key_id: [u8; 16]) -> Header {
        Header {
            kind: KIND_ENVELOPE,
            fmt_ver: FMT_VER,
            suite,
            key_id,
            flags: 0,
        }
    }

    /// The 24 bytes.
    #[must_use]
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[..3].copy_from_slice(&MAGIC);
        out[3] = self.kind;
        out[4] = self.fmt_ver;
        out[5..7].copy_from_slice(&self.suite.to_be_bytes());
        out[7..23].copy_from_slice(&self.key_id);
        out[23] = self.flags;
        out
    }

    /// The header at the start of `bytes`. It checks the magic and the layout, not the suite.
    ///
    /// # Errors
    ///
    /// [`DropError::Truncated`], [`DropError::BadMagic`], [`DropError::WrongKind`] for a kind
    /// that is not an envelope, [`DropError::UnknownFormat`] for another version and
    /// [`DropError::UnknownFlags`] for a flag that is set (this reader knows none).
    pub fn decode(bytes: &[u8]) -> Result<Header, DropError> {
        let Some(head) = bytes.get(..HEADER_LEN) else {
            return Err(DropError::Truncated);
        };
        if head.get(..3) != Some(&MAGIC[..]) {
            return Err(DropError::BadMagic);
        }
        let kind = head.get(3).copied().unwrap_or(0);
        let fmt_ver = head.get(4).copied().unwrap_or(0);
        let flags = head.get(23).copied().unwrap_or(0);
        let mut suite_bytes = [0u8; 2];
        suite_bytes.copy_from_slice(head.get(5..7).ok_or(DropError::Truncated)?);
        let mut key_id = [0u8; 16];
        key_id.copy_from_slice(head.get(7..23).ok_or(DropError::Truncated)?);
        if kind != KIND_ENVELOPE {
            return Err(DropError::WrongKind(kind));
        }
        if fmt_ver != FMT_VER {
            return Err(DropError::UnknownFormat(fmt_ver));
        }
        if flags != 0 {
            return Err(DropError::UnknownFlags(flags));
        }
        Ok(Header {
            kind,
            fmt_ver,
            suite: u16::from_be_bytes(suite_bytes),
            key_id,
            flags,
        })
    }
}
