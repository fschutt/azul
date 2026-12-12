//! Input limits: every input kind has a realistic minimum and maximum. Above the maximum the call
//! returns [`CryptoError::TooLarge`] with the number that was too big; nothing panics and nothing
//! is truncated. The defaults are generous; a caller that really needs more passes its own
//! [`Limits`] (a settings override), and the error says which field to raise.

use crate::error::CryptoError;

/// The caps. All sizes are in bytes unless the name says otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Limits {
    /// The largest plaintext `seal_to` / `aead_seal` takes in one call (the data is in memory).
    pub max_plaintext: usize,
    /// The largest envelope or sealed blob `open` reads.
    pub max_envelope: usize,
    /// The largest context / associated-data string.
    pub max_context: usize,
    /// The largest public key bundle (a root suite with a third KEM is about 24 KB).
    pub max_key_bundle: usize,
    /// The largest single signature record (SLH-DSA-SHAKE-256s is 29,792 bytes).
    pub max_signature: usize,
    /// The most records one signature set may carry.
    pub max_sig_records: usize,
    /// The longest message `sign` / `verify` take.
    pub max_message: usize,
    /// The longest domain string of a signature preimage.
    pub max_domain: usize,
    /// The largest Argon2id memory in KiB a call may ask for (1 GiB).
    pub max_kdf_memory_kib: u32,
    /// The smallest Argon2id memory in KiB a NEW password slot may use (512 MiB, the memory of
    /// [`crate::pwhash::COST_PHONE`]). Old slots with less (a 64 MiB vault, a 256 MiB wrap) still
    /// open; they are flagged for rotation. A device that cannot give this memory holds no
    /// password slot. It can still hold a device slot.
    pub min_new_kdf_memory_kib: u32,
    /// The largest Argon2id pass count.
    pub max_kdf_passes: u32,
    /// The largest Argon2id lane count.
    pub max_kdf_lanes: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_plaintext: 256 * 1024 * 1024,
            max_envelope: 257 * 1024 * 1024,
            max_context: 4096,
            max_key_bundle: 64 * 1024,
            max_signature: 64 * 1024,
            max_sig_records: 16,
            max_message: 256 * 1024 * 1024,
            max_domain: 256,
            max_kdf_memory_kib: 1024 * 1024,
            min_new_kdf_memory_kib: 512 * 1024,
            max_kdf_passes: 64,
            max_kdf_lanes: 16,
        }
    }
}

/// `Ok` when `len <= max`, else [`CryptoError::TooLarge`] naming `what`.
///
/// # Errors
///
/// `TooLarge` when the input is over its cap.
pub fn cap(what: &'static str, len: usize, max: usize) -> Result<(), CryptoError> {
    if len > max {
        Err(CryptoError::TooLarge { what, len, max })
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
