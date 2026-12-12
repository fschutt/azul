//! A drive's recovery key at the token server (§18.7): an Ed25519 key derived from the drive's
//! recovery code - the one the user wrote down - so it exists wherever the code is typed and
//! nowhere else. Its public half is registered with the drive token
//! ([`crate::TokenServer::set_recovery_key`]); it signs a lockdown request that needs no drive
//! token ([`crate::TokenServer::recovery_lockdown`]): from a computer whose devices were taken
//! over, the drive is frozen for 48 hours, the recovery code may cancel it
//! ([`crate::TokenServer::lockdown_cancel_signed`]; F12: "the recovery code always wins", a
//! device's token alone cancels nothing), and then it is this computer's alone.
//!
//! The derivation: HKDF-SHA256 over the recovery code's bytes, salt
//! `azlin-recovery-lockdown-v1`, info the drive id - 32 bytes, the Ed25519 seed.

use std::fmt;

use azul_crypto::compat::{ed25519_from_seed, hkdf_sha256, Ed25519Pair};
use base64::{engine::general_purpose::STANDARD, Engine};
use zeroize::Zeroizing;

/// The HKDF salt of the derivation.
const SALT: &[u8] = b"azlin-recovery-lockdown-v1";
/// The HKDF info of a code's FINDABLE key ([`RecoveryKey::derive_findable`]): no drive id has
/// this form, so the key is the code's alone.
pub const FINDABLE_INFO: &str = "azlin-recovery-findable-v1";

/// A drive's recovery key. `Debug` shows none of it.
///
/// The contract with the token server fixes an Ed25519 key, its raw signature and HKDF-SHA-256
/// from the code. So the key is the Ed25519 pair of `azul_crypto::compat`, the module that names
/// such keys. A suite 3 signature set needs a token server that keeps a signature bundle for the
/// drive.
pub struct RecoveryKey {
    pair: Ed25519Pair,
}

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryKey")
            .field("key", &"<hidden>")
            .finish()
    }
}

impl RecoveryKey {
    /// The recovery key of `drive_id` from the bytes of its recovery code.
    #[must_use]
    pub fn derive(code: &[u8], drive_id: &str) -> RecoveryKey {
        let mut seed = Zeroizing::new([0_u8; 32]);
        hkdf_sha256(SALT, code, drive_id.as_bytes(), &mut seed[..])
            .expect("32 bytes are a valid HKDF-SHA256 length");
        RecoveryKey {
            pair: ed25519_from_seed(&seed),
        }
    }

    /// The FINDABLE recovery key of a recovery code: [`RecoveryKey::derive`] with
    /// [`FINDABLE_INFO`] instead of a drive id. Registered as one more recovery key of the
    /// drive, it names the drive to a computer that never had it - the kit leaves the drive id
    /// out - through [`crate::TokenServer::recovery_lookup`]; it signs a lockdown too.
    #[must_use]
    pub fn derive_findable(code: &[u8]) -> RecoveryKey {
        RecoveryKey::derive(code, FINDABLE_INFO)
    }

    /// The public key as the token server takes it: 32 bytes, standard base64.
    #[must_use]
    pub fn public_base64(&self) -> String {
        STANDARD.encode(self.pair.public())
    }

    /// The Ed25519 signature of `message`, standard base64 (what
    /// [`crate::TokenServer::recovery_lockdown`]'s signer answers).
    #[must_use]
    pub fn sign_base64(&self, message: &[u8]) -> String {
        STANDARD.encode(self.pair.sign(message))
    }
}
