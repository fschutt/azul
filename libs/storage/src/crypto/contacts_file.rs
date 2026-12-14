//! The contact key as a file (crypto audit 2026-12-09, row CRYPTO-D1-12).
//!
//! A suite 4 contact key is about 23 KB. As a text of hex digits it would be about 46 KB, too much
//! to read out, to type or to paste into a message. It travels as a file: the owner of the drive
//! gets the file from the contact (any channel, the key is public) and reads it in.
//!
//! ```text
//!   bytes  0  24  the AZX header: kind 7 (a key record), layout 1, suite 4, the key's id
//!         24   4  the tag "AZCK" (a contact key; another key record is no contact key)
//!         28   *  the public key of suite 4, as many bytes as the suite's table gives
//! ```
//!
//! A reader checks, in this order: the size against the cap, the header (magic, kind, suite, layout),
//! the length, the tag, and then that the key is a valid key and has the id the header names. A file
//! is refused with a [`KeyFileError`] that says which of these failed.

use std::{io::Read, path::Path};

use azul_crypto::{
    header::{Header, HeaderError, Kind, HEADER_BYTES},
    kem::{kem_public_len, KemPublic},
    registry::SUITE_ROOT_1024,
};

use super::ContactPublic;

/// The file name ends with this.
pub const KEY_FILE_EXTENSION: &str = "azlin-contact-key";

/// The layout of the file this build writes and the newest it reads.
const FILE_VERSION: u8 = 1;
/// What the payload starts with.
const TAG: &[u8; 4] = b"AZCK";
/// The bytes a file may have beyond a file of suite 4: room for a small change of the suite's key.
const SLACK: usize = 1024;
/// The size of a suite 4 key if the table does not know it (it does).
const FALLBACK_KEY_BYTES: usize = 24 * 1024;

/// Why a contact key file was refused. Every case says what is wrong in words of its own, and has a
/// stable code for the log and for the app's word table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFileError {
    /// More bytes than a key file of suite 4 has, by more than the slack.
    TooLarge { len: u64, cap: usize },
    /// Fewer bytes than the header or the key it names.
    Truncated { have: usize, want: usize },
    /// Not a contact key file: another magic, another kind, another tag.
    NotAKeyFile,
    /// A file layout newer than this build reads.
    NewerVersion { found: u8, newest: u8 },
    /// A key of another suite than suite 4.
    OtherSuite { found: u16 },
    /// A file of the right size whose key is not the key it names, or that holds more bytes.
    Damaged(&'static str),
    /// Reading or writing the file failed.
    Io(String),
}

impl KeyFileError {
    /// A stable code for logs and word tables.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            KeyFileError::TooLarge { .. } => "contact-file-too-large",
            KeyFileError::Truncated { .. } => "contact-file-truncated",
            KeyFileError::NotAKeyFile => "contact-file-not-a-key-file",
            KeyFileError::NewerVersion { .. } => "contact-file-newer-version",
            KeyFileError::OtherSuite { .. } => "contact-file-other-suite",
            KeyFileError::Damaged(_) => "contact-file-damaged",
            KeyFileError::Io(_) => "contact-file-io",
        }
    }
}

impl std::fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyFileError::TooLarge { len, cap } => write!(
                f,
                "the file has {len} bytes and a contact key file has {cap} at most: it is no contact key file"
            ),
            KeyFileError::Truncated { have, want } => write!(
                f,
                "the file has {have} bytes and is cut short, a contact key file has {want}: copy the whole file again"
            ),
            KeyFileError::NotAKeyFile => f.write_str("this is not a contact key file"),
            KeyFileError::NewerVersion { found, newest } => write!(
                f,
                "the file is of version {found} and this program reads up to version {newest}: update the program"
            ),
            KeyFileError::OtherSuite { found } => write!(
                f,
                "the key is of suite {found}, and the shares of a recovery code are sealed to a key of suite 4: \
                 ask the contact for a new key file"
            ),
            KeyFileError::Damaged(why) => write!(f, "the contact key file is damaged ({why})"),
            KeyFileError::Io(why) => write!(f, "the file could not be read or written ({why})"),
        }
    }
}

impl std::error::Error for KeyFileError {}

/// The bytes of a file of a suite 4 key.
fn exact_len() -> usize {
    HEADER_BYTES + TAG.len() + kem_public_len(SUITE_ROOT_1024).unwrap_or(FALLBACK_KEY_BYTES)
}

/// The most bytes a contact key file may have: a file of suite 4 and a small slack.
#[must_use]
pub fn max_key_file_bytes() -> usize {
    exact_len().saturating_add(SLACK)
}

/// The file of a contact key: the header, the tag, the key.
///
/// # Errors
///
/// `OtherSuite` for a key of another suite than suite 4, `Damaged` for one that is no valid key.
pub fn contact_key_file(key: &ContactPublic) -> Result<Vec<u8>, KeyFileError> {
    if key.0.suite != SUITE_ROOT_1024 {
        return Err(KeyFileError::OtherSuite { found: key.0.suite.0 });
    }
    if key.0.validate().is_err() {
        return Err(KeyFileError::Damaged("the key is not a valid key of suite 4"));
    }
    let header = Header::new(Kind::KeyRecord, FILE_VERSION, key.0.suite, key.0.key_id());
    let mut out = Vec::with_capacity(HEADER_BYTES + TAG.len() + key.0.bytes.len());
    out.extend_from_slice(&header.to_bytes());
    out.extend_from_slice(TAG);
    out.extend_from_slice(&key.0.bytes);
    Ok(out)
}

/// The contact key in a file ([`contact_key_file`]).
///
/// # Errors
///
/// `TooLarge` over the cap ([`max_key_file_bytes`]), `Truncated` for a file cut short, `NotAKeyFile`,
/// `NewerVersion`, `OtherSuite` and `Damaged`.
pub fn contact_key_from_file(bytes: &[u8]) -> Result<ContactPublic, KeyFileError> {
    let cap = max_key_file_bytes();
    if bytes.len() > cap {
        return Err(KeyFileError::TooLarge { len: bytes.len() as u64, cap });
    }
    let want = exact_len();
    let truncated = KeyFileError::Truncated { have: bytes.len(), want };
    let header = Header::from_bytes(bytes).map_err(|e| match e {
        HeaderError::Short => truncated.clone(),
        _ => KeyFileError::NotAKeyFile,
    })?;
    header.accepted(Kind::KeyRecord, FILE_VERSION, &[SUITE_ROOT_1024]).map_err(|e| match e {
        HeaderError::UnknownSuite(found) => KeyFileError::OtherSuite { found },
        HeaderError::TooNew { found, newest } => KeyFileError::NewerVersion { found, newest },
        _ => KeyFileError::NotAKeyFile,
    })?;
    let payload = bytes.get(HEADER_BYTES..).ok_or_else(|| truncated.clone())?;
    let (tag, key) = payload.split_at_checked(TAG.len()).ok_or_else(|| truncated.clone())?;
    if tag != TAG {
        return Err(KeyFileError::NotAKeyFile);
    }
    if bytes.len() < want {
        return Err(truncated);
    }
    if bytes.len() > want {
        return Err(KeyFileError::Damaged("the file has bytes after the key"));
    }
    let public = KemPublic { suite: SUITE_ROOT_1024, bytes: key.to_vec() };
    if public.key_id() != header.key_id {
        return Err(KeyFileError::Damaged("the key is not the key the header names"));
    }
    if public.validate().is_err() {
        return Err(KeyFileError::Damaged("the key is not a valid key of suite 4"));
    }
    Ok(ContactPublic(public))
}

/// Writes the file of a contact key to `path`.
///
/// # Errors
///
/// As [`contact_key_file`], and `Io` when the file cannot be written.
pub fn write_contact_key_file(path: &Path, key: &ContactPublic) -> Result<(), KeyFileError> {
    let bytes = contact_key_file(key)?;
    // A public key: the shared mode. The file is put in place whole, or not at all.
    crate::durable::replace(path, &bytes, crate::durable::Mode::Shared)
        .map_err(|e| KeyFileError::Io(format!("{}: {e}", path.display())))
}

/// Reads a contact key from the file at `path`. A file over the cap is refused from its length, and
/// never read.
///
/// # Errors
///
/// As [`contact_key_from_file`], and `Io` when the file cannot be read.
pub fn read_contact_key_file(path: &Path) -> Result<ContactPublic, KeyFileError> {
    let io = |e: std::io::Error| KeyFileError::Io(format!("{}: {e}", path.display()));
    let cap = max_key_file_bytes();
    let file = std::fs::File::open(path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len > cap as u64 {
        return Err(KeyFileError::TooLarge { len, cap });
    }
    // One byte more than the cap, so a file that grew since the length was read is still caught.
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(cap));
    file.take(cap as u64 + 1).read_to_end(&mut bytes).map_err(io)?;
    contact_key_from_file(&bytes)
}
