//! The header every record of the Workspace starts with.
//!
//! The rule (the crypto audit of 2026-12-09, section 0.4): everything stored or sent starts with
//! the same four fields, so that a later suite, a bigger key or a changed layout is told apart
//! from today's by reading the first 24 bytes, never by guessing. The binary form is fixed: the
//! magic `AZX` and the kind, the format version, the suite, the id of the key the record is under,
//! one byte of flags. The JSON files of the Workspace carry the same fields as the first members
//! of the object ([`Header`] serialised).
//!
//! The suite `0` ([`SUITE_PLAIN`]) is the one suite this crate writes: the record is plain text.
//! It is either a file with no secret in it, or a text that the key store of the operating system
//! holds (a saved key, a refresh token). The store protects that text, not a suite.
//!
//! A record under any other suite is read only when the caller lists the suite in its accepted
//! list ([`Header::accepted`]). An unknown suite is an error with its number, never skipped and
//! never taken for another one.
//!
//! The binary layout, the kinds and the order of the checks are `azul_crypto::header`. This module
//! keeps the form of the JSON files and says the refusals in the words of the app.

use azul_crypto::{
    header::{Header as CryptoHeader, HeaderError},
    ids::{KeyId, SuiteId},
};
use serde::{Deserialize, Serialize};

use crate::words::{Outcome, Words};

pub use azul_crypto::header::{Kind, HEADER_BYTES, MAGIC, NO_KEY_HEX as NO_KEY};

/// A record that this crate does not seal: a file with no secret, or a text of the key store.
pub const SUITE_PLAIN: u16 = azul_crypto::header::SUITE_PLAIN.0;

/// The words of the app for a refusal of `azlin-crypto`. `magic` is what the record said.
fn words_of(error: &HeaderError, magic: &str) -> Words {
    match error {
        HeaderError::Short => Words::new("azworkspace-record-short"),
        HeaderError::BadMagic | HeaderError::BadKind(_) => Words::new("azworkspace-record-magic").arg("magic", magic),
        HeaderError::WrongKind { found, wanted } => Words::new("azworkspace-record-kind").arg("found", found).arg("wanted", wanted),
        HeaderError::UnknownSuite(suite) => Words::new("azworkspace-record-unknown-suite").arg("suite", suite),
        HeaderError::TooNew { found, newest } => Words::new("azworkspace-record-too-new").arg("version", found).arg("newest", newest),
        HeaderError::BadKeyId => Words::new("azworkspace-record-key-id"),
        HeaderError::Flags(flags) => Words::new("azworkspace-record-flags").arg("flags", flags),
    }
}

/// The header of a record, in the form of the JSON files: the four members. The layout, the order
/// of the checks and the binary form are those of `azul_crypto::header`; this type only carries
/// the members as the files of the Workspace write them.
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
        let (magic, fmt_ver, suite, key_id) = CryptoHeader::plain(kind, fmt_ver).json_parts();
        Header { magic, fmt_ver, suite, key_id }
    }

    /// The same header as `azlin-crypto` reads it.
    fn crypto(&self) -> Outcome<CryptoHeader> {
        CryptoHeader::from_json_parts(&self.magic, self.fmt_ver, self.suite, &self.key_id).map_err(|e| words_of(&e, &self.magic))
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
    /// suites it accepts. The order of the checks is the order of the audit: magic, then kind,
    /// then suite, then layout, then the key id.
    ///
    /// # Errors
    ///
    /// `azworkspace-record-magic`, `azworkspace-record-kind` (a record of another kind),
    /// `azworkspace-record-unknown-suite` (with the number), `azworkspace-record-too-new` (a
    /// layout this version does not know), `azworkspace-record-key-id` (not 32 hexadecimal digits).
    pub fn accepted(&self, kind: Kind, newest_fmt_ver: u8, suites: &[u16]) -> Outcome<()> {
        let found = self.kind()?;
        let suite_ids: Vec<SuiteId> = suites.iter().map(|s| SuiteId(*s)).collect();
        CryptoHeader::new(found, self.fmt_ver, SuiteId(self.suite), KeyId::NONE).accepted(kind, newest_fmt_ver, &suite_ids).map_err(|e| words_of(&e, &self.magic))?;
        KeyId::from_hex(&self.key_id).map(|_| ()).ok_or_else(|| words_of(&HeaderError::BadKeyId, &self.magic))
    }

    /// The binary form: the first 24 bytes of a binary record. `flags` is zero: no extension is
    /// defined yet, and a reader refuses a record with a flag it does not know.
    ///
    /// # Errors
    ///
    /// The magic or the key id is not valid.
    pub fn to_bytes(&self) -> Outcome<[u8; HEADER_BYTES]> {
        Ok(self.crypto()?.to_bytes())
    }

    /// Reads the binary form.
    ///
    /// # Errors
    ///
    /// Too short, a wrong magic, an unknown kind, or a flag that is set (no flag is defined, and a
    /// reader does not guess what one would mean).
    pub fn from_bytes(bytes: &[u8]) -> Outcome<Header> {
        let said = || match bytes.get(..4) {
            Some([a, b, c, kind]) if [*a, *b, *c] == MAGIC => format!("AZX{kind}"),
            Some(head) => String::from_utf8_lossy(&head[..3]).into_owned(),
            None => String::new(),
        };
        let header = CryptoHeader::from_bytes(bytes).map_err(|e| words_of(&e, &said()))?;
        let (magic, fmt_ver, suite, key_id) = header.json_parts();
        Ok(Header { magic, fmt_ver, suite, key_id })
    }
}
