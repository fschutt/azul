//! The drop key pair. The drive makes it; its devices hold the secret half. The mail server is
//! given the public half only and can seal to it but never open.

use std::fmt;

use zeroize::Zeroizing;

use crate::{
    entropy::Entropy,
    error::DropError,
    suite::{self, SECRET_LEN},
};

/// A drive's public drop key: a suite and its public bundle.
#[derive(Clone, PartialEq, Eq)]
pub struct DropPublic {
    suite: u16,
    bundle: Vec<u8>,
}

impl fmt::Debug for DropPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "DropPublic(suite {}, key id {})",
            self.suite,
            self.key_id_hex()
        )
    }
}

impl DropPublic {
    /// The key of `bundle` under `suite`.
    ///
    /// # Errors
    ///
    /// [`DropError::UnknownSuite`] for a suite this crate does not know, [`DropError::BadPublicKey`]
    /// for a bundle that is not valid in it.
    pub fn from_bundle(suite_id: u16, bundle: &[u8]) -> Result<DropPublic, DropError> {
        suite::suite(suite_id)?;
        suite::check_bundle(bundle)?;
        Ok(DropPublic {
            suite: suite_id,
            bundle: bundle.to_vec(),
        })
    }

    #[must_use]
    pub fn suite(&self) -> u16 {
        self.suite
    }

    /// The public bundle.
    #[must_use]
    pub fn bundle(&self) -> &[u8] {
        &self.bundle
    }

    /// The key id: the first 16 bytes of SHA-384 over the suite id and the bundle.
    #[must_use]
    pub fn key_id(&self) -> [u8; 16] {
        suite::key_id(self.suite, &self.bundle)
    }

    /// The key id as 32 lowercase hexadecimal digits.
    #[must_use]
    pub fn key_id_hex(&self) -> String {
        crate::handover::to_hex(&self.key_id())
    }
}

/// A drive's secret drop key. Wiped when dropped, never printed.
pub struct DropSecret {
    suite: u16,
    bytes: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for DropSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DropSecret(***)")
    }
}

impl DropSecret {
    /// A new key pair of the suite of this crate, and its public half.
    ///
    /// # Errors
    ///
    /// [`DropError::Entropy`].
    pub fn generate(ent: &mut dyn Entropy) -> Result<(DropSecret, DropPublic), DropError> {
        let (bytes, bundle) = suite::keygen(ent)?;
        let secret = DropSecret {
            suite: suite::SUITE_HYBRID_1024,
            bytes,
        };
        let public = DropPublic::from_bundle(suite::SUITE_HYBRID_1024, &bundle)?;
        Ok((secret, public))
    }

    /// The secret of these bytes (96 for suite 5).
    ///
    /// # Errors
    ///
    /// [`DropError::UnknownSuite`], [`DropError::BadSecretKey`].
    pub fn from_bytes(suite_id: u16, bytes: &[u8]) -> Result<DropSecret, DropError> {
        suite::suite(suite_id)?;
        if bytes.len() != SECRET_LEN {
            return Err(DropError::BadSecretKey);
        }
        Ok(DropSecret {
            suite: suite_id,
            bytes: Zeroizing::new(bytes.to_vec()),
        })
    }

    #[must_use]
    pub fn suite(&self) -> u16 {
        self.suite
    }

    /// The bytes, for the one place that stores them (sealed under the drive key).
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.bytes
    }

    /// The public half.
    ///
    /// # Errors
    ///
    /// [`DropError::BadSecretKey`].
    pub fn public(&self) -> Result<DropPublic, DropError> {
        let bundle = suite::public_of(&self.bytes)?;
        DropPublic::from_bundle(self.suite, &bundle)
    }
}
