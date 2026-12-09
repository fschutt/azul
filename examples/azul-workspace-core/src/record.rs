//! The header every record of the Workspace starts with.
//!
//! The rule (the crypto audit of 2026-12-09, section 0.4): everything stored or sent starts with
//! the same four fields, so that a later suite, a bigger key or a changed layout is told apart
//! from today's by reading the first 24 bytes, never by guessing. The binary form is fixed: the
//! magic `AZX` and the kind, the format version, the suite, the id of the key the record is under,
//! one byte of flags. The JSON files of the Workspace carry the same fields as the first members
//! of the object ([`Header`] serialised).
//!
//! The suite `0` ([`SUITE_PLAIN`]) is the one suite this crate writes: the record is plain text
//! and no secret is in it. A record under any other suite is read only when the caller lists the
//! suite in its accepted list ([`Header::accepted`]); an unknown suite is an error with its
//! number, never skipped and never taken for another one. When `azul-crypto` has its registry the
//! list comes from there.

use serde::{Deserialize, Serialize};

use crate::words::{Outcome, Words};

/// The first three bytes of every record.
pub const MAGIC: [u8; 3] = *b"AZX";
/// The size of the binary header in bytes.
pub const HEADER_BYTES: usize = 24;
/// A record with no cryptographic protection: nothing in it is secret.
pub const SUITE_PLAIN: u16 = 0;
/// The id of a record that is under no key: 16 zero bytes, as 32 hexadecimal digits.
pub static NO_KEY: &str = "00000000000000000000000000000000";

/// What a record is. The numbers are the audit's; a number this crate does not know is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
}

/// The header of a record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// `AZX` and the kind byte, as text (`AZX3`) in the JSON form.
    pub magic: String,
    /// The format version of this header and of the layout of the record. Each kind counts its own.
    pub fmt_ver: u8,
    /// The suite the record is under ([`SUITE_PLAIN`] or a suite of the registry).
    pub suite: u16,
    /// The first 16 bytes of the SHA-384 of the public key the record is under, in hexadecimal;
    /// [`NO_KEY`] when it is under none.
    pub key_id: String,
}

impl Header {
    /// A header for a plain record of `kind`.
    #[must_use]
    pub fn plain(kind: Kind, fmt_ver: u8) -> Header {
        Header { magic: format!("AZX{}", kind as u8), fmt_ver, suite: SUITE_PLAIN, key_id: NO_KEY.to_string() }
    }

    /// The kind the magic names.
    ///
    /// # Errors
    ///
    /// `azworkspace-record-magic` when the magic is not `AZX` and a digit.
    pub fn kind(&self) -> Outcome<Kind> {
        let number = self.magic.strip_prefix("AZX").and_then(|rest| rest.parse::<u8>().ok());
        number.and_then(Kind::from_number).ok_or_else(|| Words::new("azworkspace-record-magic").arg("magic", &self.magic))
    }

    /// Checks the header against what the reader expects: the kind, the layout it can read, and the
    /// suites it accepts. The order of the checks is the order of the audit: magic, then suite,
    /// then layout.
    ///
    /// # Errors
    ///
    /// `azworkspace-record-magic`, `azworkspace-record-kind` (a record of another kind),
    /// `azworkspace-record-unknown-suite` (with the number), `azworkspace-record-too-new` (a
    /// layout this version does not know), `azworkspace-record-key-id` (not 32 hexadecimal digits).
    pub fn accepted(&self, kind: Kind, newest_fmt_ver: u8, suites: &[u16]) -> Outcome<()> {
        let found = self.kind()?;
        if found != kind {
            return Err(Words::new("azworkspace-record-kind").arg("found", found as u8).arg("wanted", kind as u8));
        }
        if !suites.contains(&self.suite) {
            return Err(Words::new("azworkspace-record-unknown-suite").arg("suite", self.suite));
        }
        if self.fmt_ver == 0 || self.fmt_ver > newest_fmt_ver {
            return Err(Words::new("azworkspace-record-too-new").arg("version", self.fmt_ver).arg("newest", newest_fmt_ver));
        }
        if self.key_id.len() != 32 || !self.key_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Words::new("azworkspace-record-key-id"));
        }
        Ok(())
    }

    /// The binary form: the first 24 bytes of a binary record. `flags` is zero: no extension is
    /// defined yet, and a reader refuses a record with a flag it does not know.
    ///
    /// # Errors
    ///
    /// The magic or the key id is not valid.
    pub fn to_bytes(&self) -> Outcome<[u8; HEADER_BYTES]> {
        let kind = self.kind()?;
        let mut out = [0u8; HEADER_BYTES];
        out[..3].copy_from_slice(&MAGIC);
        out[3] = kind as u8;
        out[4] = self.fmt_ver;
        out[5..7].copy_from_slice(&self.suite.to_be_bytes());
        for (index, pair) in self.key_id.as_bytes().chunks(2).enumerate() {
            let text = std::str::from_utf8(pair).map_err(|_| Words::new("azworkspace-record-key-id"))?;
            let byte = u8::from_str_radix(text, 16).map_err(|_| Words::new("azworkspace-record-key-id"))?;
            *out.get_mut(7 + index).ok_or_else(|| Words::new("azworkspace-record-key-id"))? = byte;
        }
        Ok(out)
    }

    /// Reads the binary form.
    ///
    /// # Errors
    ///
    /// Too short, a wrong magic, an unknown kind, or a flag that is set (no flag is defined, and a
    /// reader does not guess what one would mean).
    pub fn from_bytes(bytes: &[u8]) -> Outcome<Header> {
        let head = bytes.get(..HEADER_BYTES).ok_or_else(|| Words::new("azworkspace-record-short"))?;
        if head[..3] != MAGIC {
            return Err(Words::new("azworkspace-record-magic").arg("magic", String::from_utf8_lossy(&head[..3])));
        }
        let kind = Kind::from_number(head[3]).ok_or_else(|| Words::new("azworkspace-record-magic").arg("magic", format!("AZX{}", head[3])))?;
        if head[23] != 0 {
            return Err(Words::new("azworkspace-record-flags").arg("flags", head[23]));
        }
        let suite = u16::from_be_bytes([head[5], head[6]]);
        let key_id: String = head[7..23].iter().map(|b| format!("{b:02x}")).collect();
        Ok(Header { magic: format!("AZX{}", kind as u8), fmt_ver: head[4], suite, key_id })
    }
}
