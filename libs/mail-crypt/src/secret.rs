//! Bytes that must not be seen: wiped when dropped, nothing in `Debug`, no `Display`, no `Clone`, no serde. What is inside is reached
//! through `expose` only. A passphrase and a recovery code are the [`SecretText`] of the whole code base.

use core::fmt;

pub use azul_crypto::SecretText;
use zeroize::Zeroizing;

/// Secret bytes: a secret key, the text of a decrypted message.
pub struct SecretBytes(Zeroizing<Vec<u8>>);

impl SecretBytes {
    /// Takes ownership of `bytes`.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> SecretBytes {
        SecretBytes(Zeroizing::new(bytes))
    }

    /// The bytes. The caller keeps no copy longer than needed.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// A copy made on purpose, also wiped.
    #[must_use]
    pub fn duplicate(&self) -> SecretBytes {
        SecretBytes(self.0.clone())
    }

    /// How many bytes it is.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there is nothing in it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Zeroizing<Vec<u8>>> for SecretBytes {
    fn from(bytes: Zeroizing<Vec<u8>>) -> SecretBytes {
        SecretBytes(bytes)
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBytes(..)")
    }
}

#[cfg(test)]
#[path = "secret_test.rs"]
mod secret_test;
