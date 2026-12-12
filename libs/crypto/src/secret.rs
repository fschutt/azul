//! Secrets: no copy, no print, wiped on drop. The same shape as `azlin-keys` `Secret`, so that
//! crate can move onto this one unchanged.

use core::fmt;

use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// `N` secret bytes. `Debug` shows nothing. Comparing two secrets takes constant time. The bytes
/// are zeroed when the value is dropped. There is no `Clone`: a copy is made on purpose with
/// [`Secret::duplicate`].
pub struct Secret<const N: usize>([u8; N]);

impl<const N: usize> Secret<N> {
    /// Takes ownership of `bytes`.
    #[must_use]
    pub fn new(bytes: [u8; N]) -> Self {
        Secret(bytes)
    }

    /// Reads `bytes` when it has exactly `N` bytes.
    #[must_use]
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        let array: [u8; N] = bytes.try_into().ok()?;
        Some(Secret(array))
    }

    /// The bytes. The caller must not keep them longer than needed.
    #[must_use]
    pub fn expose(&self) -> &[u8; N] {
        &self.0
    }

    /// An explicit copy (also wiped on drop).
    #[must_use]
    pub fn duplicate(&self) -> Self {
        Secret(self.0)
    }
}

impl<const N: usize> fmt::Debug for Secret<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secret<{N}>(..)")
    }
}

impl<const N: usize> PartialEq for Secret<N> {
    fn eq(&self, other: &Self) -> bool {
        bool::from(self.0.ct_eq(&other.0))
    }
}

impl<const N: usize> Eq for Secret<N> {}

impl<const N: usize> Drop for Secret<N> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<const N: usize> ZeroizeOnDrop for Secret<N> {}

#[cfg(test)]
#[path = "secret_test.rs"]
mod secret_test;
