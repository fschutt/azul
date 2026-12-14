//! The contact key as a file (crypto audit 2026-12-09, row CRYPTO-D1-12).
//!
//! A suite 4 contact key is about 23 KB. As a text of hex digits it would be about 46 KB, too much
//! to read out, to type or to paste into a message. It travels as a file: the owner of the drive
//! gets the file from the contact (any channel, the key is public) and reads it in.
//!
//! This is the first cut of the module: the signatures are final, the bodies come with the next commit.

use std::path::Path;

use super::ContactPublic;

/// The file name ends with this.
pub const KEY_FILE_EXTENSION: &str = "azlin-contact-key";

/// Why a contact key file was refused. Every case says what is wrong in words of its own, and has a
/// stable code for the log and for the app's word table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFileError {
    /// More bytes than a key file of suite 4 has, by more than the allowed slack.
    TooLarge { len: u64, cap: usize },
    /// Fewer bytes than the header or the key it names.
    Truncated { have: usize, want: usize },
    /// Not a contact key file: another magic, another kind, another tag.
    NotAKeyFile,
    /// A file layout newer than this build reads.
    NewerVersion { found: u8, newest: u8 },
    /// A key of another suite than suite 4.
    OtherSuite { found: u16 },
    /// A file that is the right size but whose key is not the key it names.
    Damaged(&'static str),
    /// Reading or writing the file failed.
    Io(String),
    /// The body of this function is not written yet.
    NotBuilt,
}

impl KeyFileError {
    /// A stable code for logs and word tables.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            KeyFileError::NotBuilt => "contact-file-not-built",
            _ => "contact-file",
        }
    }
}

impl std::fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for KeyFileError {}

/// The most bytes a contact key file may have.
#[must_use]
pub fn max_key_file_bytes() -> usize {
    0
}

/// The file of a contact key.
///
/// # Errors
///
/// As [`KeyFileError`].
pub fn contact_key_file(_key: &ContactPublic) -> Result<Vec<u8>, KeyFileError> {
    Err(KeyFileError::NotBuilt)
}

/// The contact key in a file.
///
/// # Errors
///
/// As [`KeyFileError`].
pub fn contact_key_from_file(_bytes: &[u8]) -> Result<ContactPublic, KeyFileError> {
    Err(KeyFileError::NotBuilt)
}

/// Writes the file of a contact key to `path`.
///
/// # Errors
///
/// As [`KeyFileError`].
pub fn write_contact_key_file(_path: &Path, _key: &ContactPublic) -> Result<(), KeyFileError> {
    Err(KeyFileError::NotBuilt)
}

/// Reads a contact key from the file at `path`.
///
/// # Errors
///
/// As [`KeyFileError`].
pub fn read_contact_key_file(_path: &Path) -> Result<ContactPublic, KeyFileError> {
    Err(KeyFileError::NotBuilt)
}
