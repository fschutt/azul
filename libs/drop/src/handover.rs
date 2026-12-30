//! The files two programs pass to each other, and the record that names a drive's public drop key.
//!
//! The deliver side (`azdrive deliver`) writes `<name>.ask`, the question to the storage, and `<name>.azx`, the sealed bytes,
//! into the spool. The sync side (`azdrive sync`) sends both to the storage and writes `<name>.ack` with what the servers of
//! the storage have signed (or `<name>.err`). The deliver side checks the signatures for its own hash of the bytes and only
//! then removes the files.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    entropy::Entropy,
    error::DropError,
    keys::DropPublic,
    suite::{key_id, sha256},
};

/// The folder of the drops in the drive.
pub static DROP_PREFIX: &str = ".azlin/drop/";
/// The drive's sealed key that opens the drops: every drive with a drop key has this object.
pub const DROP_KEY_OBJECT: &str = ".azlin/keys/_drop-hybrid.key";
/// Digits of a name: 128 random bits.
pub const NAME_LEN: usize = 32;
/// The extension of a sealed file in the spool.
pub static SEALED_EXT: &str = "azx";
/// The extension of the question to the storage that goes with a sealed file.
pub static ASK_EXT: &str = "ask";
/// The extension of an ack.
pub static ACK_EXT: &str = "ack";
/// The extension of a note that says why a file is not done.
pub static ERR_EXT: &str = "err";
/// The most bytes a note is read with.
pub const MAX_RECORD_BYTES: usize = 4096;

/// `bytes` as lowercase hexadecimal.
#[must_use]
pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(b"0123456789abcdef"[usize::from(b >> 4)]));
        out.push(char::from(b"0123456789abcdef"[usize::from(b & 15)]));
    }
    out
}

/// SHA-256 of `bytes` as 64 lowercase hexadecimal digits.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    to_hex(&sha256(bytes))
}

/// Whether `name` is 32 lowercase hexadecimal digits and nothing else (it becomes a file name and
/// an object name, so nothing else may pass).
#[must_use]
pub fn valid_name(name: &str) -> bool {
    name.len() == NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A fresh name.
///
/// # Errors
///
/// [`DropError::Entropy`].
pub fn new_name(ent: &mut dyn Entropy) -> Result<String, DropError> {
    let mut bytes = [0u8; NAME_LEN / 2];
    ent.fill(&mut bytes).map_err(|_| DropError::Entropy)?;
    Ok(to_hex(&bytes))
}

/// The spool file of a sealed message.
#[must_use]
pub fn sealed_file(name: &str) -> String {
    format!("{name}.{SEALED_EXT}")
}

/// The spool file of the question that goes with it.
#[must_use]
pub fn ask_file(name: &str) -> String {
    format!("{name}.{ASK_EXT}")
}

/// The spool file of its ack.
#[must_use]
pub fn ack_file(name: &str) -> String {
    format!("{name}.{ACK_EXT}")
}

/// The spool file of its note.
#[must_use]
pub fn err_file(name: &str) -> String {
    format!("{name}.{ERR_EXT}")
}

/// The object a message is uploaded to.
///
/// # Errors
///
/// [`DropError::BadName`].
pub fn object_key(name: &str) -> Result<String, DropError> {
    if valid_name(name) {
        Ok(format!("{DROP_PREFIX}{name}"))
    } else {
        Err(DropError::BadName)
    }
}

/// The name in a spool file name: `<name>.azx` gives `<name>`; anything else gives `None`.
#[must_use]
pub fn name_of_sealed(file_name: &str) -> Option<&str> {
    let stem = file_name.strip_suffix(&format!(".{SEALED_EXT}"))?;
    valid_name(stem).then_some(stem)
}

/// What the sync side writes when a file is not done: a stable code, when, how many tries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrNote {
    pub code: String,
    pub at: u64,
    pub tries: u32,
}

/// The code of a note that says: there is another object of this name, or one that cannot be compared. The
/// deliver side seals the message again under a new name then.
pub static OBJECT_TAKEN: &str = "object-taken";
/// The code of a note that says: the sealed file is not the one that the question speaks of, or the question cannot be read. The
/// deliver side seals the message again under a new name then.
pub static FILE_CHANGED: &str = "file-changed";

impl ErrNote {
    /// The JSON text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// A note from the bytes of its file.
    ///
    /// # Errors
    ///
    /// [`DropError::BadRecord`].
    pub fn parse(bytes: &[u8]) -> Result<ErrNote, DropError> {
        if bytes.len() > MAX_RECORD_BYTES {
            return Err(DropError::BadRecord("err-size"));
        }
        serde_json::from_slice(bytes).map_err(|_| DropError::BadRecord("err-json"))
    }
}

/// The `drop` member of the drop file: the drive's public drop key as it is written in
/// `/etc/azlin/drop.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropPublicRecord {
    pub suite: u16,
    /// 32 hexadecimal digits: the first 16 bytes of SHA-384 over the suite id and the bundle.
    pub key_id: String,
    /// Standard base64 of the public bundle.
    pub public: String,
}

impl DropPublicRecord {
    /// The record of `public`.
    #[must_use]
    pub fn of(public: &DropPublic) -> DropPublicRecord {
        DropPublicRecord {
            suite: public.suite(),
            key_id: public.key_id_hex(),
            public: STANDARD.encode(public.bundle()),
        }
    }

    /// The key the record names.
    ///
    /// # Errors
    ///
    /// [`DropError::UnknownSuite`] for a suite this crate does not know (the caller seals nothing
    /// and deletes nothing), [`DropError::BadRecord`] for text that is not base64 or a key id that
    /// is not the bundle's, [`DropError::BadPublicKey`] for a bundle that is not valid.
    pub fn to_public(&self) -> Result<DropPublic, DropError> {
        crate::suite::suite(self.suite)?;
        let bundle = STANDARD
            .decode(self.public.trim())
            .map_err(|_| DropError::BadRecord("drop.public"))?;
        let public = DropPublic::from_bundle(self.suite, &bundle)?;
        if to_hex(&key_id(self.suite, &bundle)) != self.key_id.to_ascii_lowercase() {
            return Err(DropError::BadRecord("drop.key_id"));
        }
        Ok(public)
    }
}
