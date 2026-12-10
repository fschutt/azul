//! The self-describing header every stored or sent blob starts with (audit 0.4).
//!
//! ```text
//! offset  size  field
//! 0       3     magic      "AZX"
//! 3       1     kind       1 envelope, 2 signature set, 3 file, 4 pack, 5 vault, 6 token, 7 key record
//! 4       1     fmt_ver    format version of THIS header and of the layout of the kind (1)
//! 5       2     suite      suite id, big endian (0 = plain: nothing secret in the record)
//! 7       16    key_id     first 16 bytes of SHA-384 over the recipient / signer public bundle
//! 23      1     flags      bit 0 = critical extensions follow; no flag is defined yet
//! ```
//!
//! A reader checks, in this order: the magic, the kind, the suite (an unknown suite is an error
//! that carries its number; the file is never moved aside), the layout version, the key id. A set
//! flag is an error: no extension is defined, and a reader does not guess what one would mean.
//!
//! JSON records carry the same fields as their first members: `magic` (`AZX3` = `AZX` + the kind
//! digit), `fmt_ver`, `suite`, `key_id` (32 hex digits; 32 zeros = under no key).

use core::fmt;

use crate::ids::{KeyId, SuiteId, KEY_ID_BYTES};

/// The first three bytes of every record.
pub const MAGIC: [u8; 3] = *b"AZX";
/// The size of the binary header in bytes.
pub const HEADER_BYTES: usize = 24;
/// A record that this crate does not seal. A file with no secret in it is plain. So is a text that
/// the key store of the operating system holds: the store protects it, not a suite.
pub const SUITE_PLAIN: SuiteId = SuiteId(0);
/// The id of a record that is under no key: sixteen zero bytes, as thirty-two hex digits.
pub static NO_KEY_HEX: &str = "00000000000000000000000000000000";

/// What a record is. The numbers are the audit's; a number this build does not know is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[repr(u8)]
pub enum Kind {
    Envelope = 1,
    SignatureSet = 2,
    File = 3,
    Pack = 4,
    Vault = 5,
    Token = 6,
    KeyRecord = 7,
}

impl Kind {
    /// The kind with this number.
    #[must_use]
    pub const fn from_number(number: u8) -> Option<Kind> {
        match number {
            1 => Some(Kind::Envelope),
            2 => Some(Kind::SignatureSet),
            3 => Some(Kind::File),
            4 => Some(Kind::Pack),
            5 => Some(Kind::Vault),
            6 => Some(Kind::Token),
            7 => Some(Kind::KeyRecord),
            _ => None,
        }
    }

    /// The text magic of the JSON form: `AZX1` for an envelope.
    #[must_use]
    pub fn magic_text(self) -> String {
        format!("AZX{}", self as u8)
    }
}

/// Why a header is refused. The numbers are the data the app words its message from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderError {
    /// Fewer than [`HEADER_BYTES`] bytes.
    Short,
    /// The magic is not `AZX`.
    BadMagic,
    /// The kind byte (or the digit of the text magic) is not a known kind.
    BadKind(u8),
    /// A record of another kind than the reader wants.
    WrongKind { found: u8, wanted: u8 },
    /// A suite this reader does not accept. Carries the number; never skipped.
    UnknownSuite(u16),
    /// A layout newer than the reader knows (or version 0).
    TooNew { found: u8, newest: u8 },
    /// The key id is not 32 hexadecimal digits.
    BadKeyId,
    /// A flag is set. No flag is defined.
    Flags(u8),
}

impl HeaderError {
    /// A stable code for logs and word tables.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            HeaderError::Short => "header-short",
            HeaderError::BadMagic => "header-magic",
            HeaderError::BadKind(_) => "header-kind",
            HeaderError::WrongKind { .. } => "header-wrong-kind",
            HeaderError::UnknownSuite(_) => "header-unknown-suite",
            HeaderError::TooNew { .. } => "header-too-new",
            HeaderError::BadKeyId => "header-key-id",
            HeaderError::Flags(_) => "header-flags",
        }
    }
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code())?;
        match self {
            HeaderError::BadKind(n) => write!(f, " kind={n}"),
            HeaderError::WrongKind { found, wanted } => write!(f, " found={found} wanted={wanted}"),
            HeaderError::UnknownSuite(n) => write!(f, " suite={n}"),
            HeaderError::TooNew { found, newest } => write!(f, " found={found} newest={newest}"),
            HeaderError::Flags(n) => write!(f, " flags={n}"),
            _ => Ok(()),
        }
    }
}

impl std::error::Error for HeaderError {}

/// The header of a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Header {
    pub kind: Kind,
    /// The format version of this header and of the layout of the kind. Each kind counts its own.
    pub fmt_ver: u8,
    /// The suite the record is under ([`SUITE_PLAIN`] or a suite of the registry).
    pub suite: SuiteId,
    /// The key the record is under ([`KeyId::NONE`] when under none).
    pub key_id: KeyId,
    /// Always zero today.
    pub flags: u8,
}

impl Header {
    /// A header with no flags.
    #[must_use]
    pub const fn new(kind: Kind, fmt_ver: u8, suite: SuiteId, key_id: KeyId) -> Header {
        Header { kind, fmt_ver, suite, key_id, flags: 0 }
    }

    /// A header for a plain record (suite 0, no key).
    #[must_use]
    pub const fn plain(kind: Kind, fmt_ver: u8) -> Header {
        Header::new(kind, fmt_ver, SUITE_PLAIN, KeyId::NONE)
    }

    /// The 24 bytes.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; HEADER_BYTES] {
        let mut out = [0u8; HEADER_BYTES];
        out[..3].copy_from_slice(&MAGIC);
        out[3] = self.kind as u8;
        out[4] = self.fmt_ver;
        out[5..7].copy_from_slice(&self.suite.0.to_be_bytes());
        out[7..7 + KEY_ID_BYTES].copy_from_slice(&self.key_id.0);
        out[23] = self.flags;
        out
    }

    /// Reads the first 24 bytes of `bytes`.
    ///
    /// # Errors
    ///
    /// `Short`, `BadMagic`, `BadKind`, or `Flags` when a flag is set.
    pub fn from_bytes(bytes: &[u8]) -> Result<Header, HeaderError> {
        let head = bytes.get(..HEADER_BYTES).ok_or(HeaderError::Short)?;
        if head[..3] != MAGIC {
            return Err(HeaderError::BadMagic);
        }
        let kind = Kind::from_number(head[3]).ok_or(HeaderError::BadKind(head[3]))?;
        if head[23] != 0 {
            return Err(HeaderError::Flags(head[23]));
        }
        let mut key_id = [0u8; KEY_ID_BYTES];
        key_id.copy_from_slice(&head[7..7 + KEY_ID_BYTES]);
        Ok(Header { kind, fmt_ver: head[4], suite: SuiteId(u16::from_be_bytes([head[5], head[6]])), key_id: KeyId(key_id), flags: 0 })
    }

    /// Checks the header against what the reader expects: the kind, the suites it accepts, and
    /// the newest layout it can read. The order is the audit's: kind, suite, layout. (The magic is
    /// checked by [`Header::from_bytes`]; the key id is checked by the caller against its key.)
    ///
    /// # Errors
    ///
    /// `WrongKind`, `UnknownSuite(n)`, `TooNew`.
    pub fn accepted(&self, kind: Kind, newest_fmt_ver: u8, suites: &[SuiteId]) -> Result<(), HeaderError> {
        if self.kind != kind {
            return Err(HeaderError::WrongKind { found: self.kind as u8, wanted: kind as u8 });
        }
        if !suites.contains(&self.suite) {
            return Err(HeaderError::UnknownSuite(self.suite.0));
        }
        if self.fmt_ver == 0 || self.fmt_ver > newest_fmt_ver {
            return Err(HeaderError::TooNew { found: self.fmt_ver, newest: newest_fmt_ver });
        }
        Ok(())
    }

    /// Builds a header from the four JSON members.
    ///
    /// # Errors
    ///
    /// `BadMagic` / `BadKind` for a magic that is not `AZX` and a kind digit, `BadKeyId` for a key
    /// id that is not 32 hexadecimal digits.
    pub fn from_json_parts(magic: &str, fmt_ver: u8, suite: u16, key_id_hex: &str) -> Result<Header, HeaderError> {
        let digits = magic.strip_prefix("AZX").ok_or(HeaderError::BadMagic)?;
        let number: u8 = digits.parse().map_err(|_| HeaderError::BadMagic)?;
        let kind = Kind::from_number(number).ok_or(HeaderError::BadKind(number))?;
        let key_id = KeyId::from_hex(key_id_hex).ok_or(HeaderError::BadKeyId)?;
        Ok(Header { kind, fmt_ver, suite: SuiteId(suite), key_id, flags: 0 })
    }

    /// The four JSON members: `(magic, fmt_ver, suite, key_id_hex)`.
    #[must_use]
    pub fn json_parts(&self) -> (String, u8, u16, String) {
        (self.kind.magic_text(), self.fmt_ver, self.suite.0, self.key_id.to_hex())
    }
}

#[cfg(test)]
#[path = "header_test.rs"]
mod header_test;
