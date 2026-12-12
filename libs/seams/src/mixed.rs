//! The verifier of a production composition that reads the keys of today and the keys of suite 3
//! (planning/architecture.md section 5.9: every entry is signed by a device, with the strongest suite
//! its key has).
//!
//! A device whose directory row holds an Ed25519 key signs with Ed25519, and a device whose row holds
//! a signing bundle signs with a signature set. The caller names which by the algorithm
//! ([`SigAlg::Ed25519`] or [`SigAlg::Set`]) and [`MixedVerifier`] sends it to the verifier that
//! checks it. The choice is never made from the signature: a classic signature of a device with a
//! bundle is a `Malformed` set, so a signature cannot be downgraded.

use crate::verify::{Ed25519Verifier, SetVerifier, SigAlg, SignatureVerifier, VerifyError};
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;

/// Checks `SigAlg::Ed25519` with [`Ed25519Verifier`] and `SigAlg::Set(suite)` with [`SetVerifier`]
/// under a policy. Every other algorithm is `Unsupported`, as for both of them.
///
/// Implements planning/architecture.md section 5.9 (every entry is signed by a device whose role
/// allows it) and section 2.5 (signed structures, each with its own domain string).
///
/// Caller: the production compositions of S17c, S16a and S16b (`verify_signatures`, `verify_entry`,
/// the sync log); the tests of the teamlog that sign with a bundle.
#[derive(Clone, Debug)]
pub struct MixedVerifier {
    sets: SetVerifier,
}

impl MixedVerifier {
    /// A verifier that judges sets under `policy` (see [`SetVerifier::new`]).
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the production compositions and the tests that sign with a bundle.
    pub fn new(policy: Policy) -> MixedVerifier {
        MixedVerifier {
            sets: SetVerifier::new(policy),
        }
    }
}

impl SignatureVerifier for MixedVerifier {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        match alg {
            SigAlg::Set(_) => self.sets.verify(alg, public_key, preimage, sig),
            _ => Ed25519Verifier.verify(alg, public_key, preimage, sig),
        }
    }
}

/// A signing key as a verifier needs it: the algorithm that checks it and its bytes. A device whose
/// directory row holds only an Ed25519 key has the key of 32 bytes. A device whose row holds a signing
/// bundle of suite 3 (the Ed25519 key and the ML-DSA-87 key, 2,624 bytes) has the bundle, and every
/// signature of it is a signature set: the key decides, so a signature cannot be downgraded.
///
/// Implements planning/architecture.md section 5.9 (every entry is signed by a device, with the
/// strongest suite its key has) and section 1.4 rule 4 (the sizes come from the suite).
///
/// Caller: `azlin-teamlog` (`PublicKeys::signer_key`), `azlin-spaces` (`verify_entry`), `azlin-sync`
/// (`Log::append`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignerKey {
    alg: SigAlg,
    bytes: Vec<u8>,
}

impl SignerKey {
    /// An Ed25519 key.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `PublicKeys::signer_key`, `verify_entry`, `Log::append`.
    pub fn ed25519(key: [u8; 32]) -> SignerKey {
        SignerKey {
            alg: SigAlg::Ed25519,
            bytes: key.to_vec(),
        }
    }

    /// A signing bundle of suite 3 (`VerifyKeys::to_bytes`).
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `PublicKeys::signer_key`, `verify_entry`, `Log::append`.
    pub fn strong(bundle: Vec<u8>) -> SignerKey {
        SignerKey {
            alg: SigAlg::Set(SUITE_STRONG_1024),
            bytes: bundle,
        }
    }

    /// The algorithm that checks a signature of this key.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the tests.
    pub fn alg(&self) -> SigAlg {
        self.alg
    }

    /// The key bytes.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the tests.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Checks `sig` over the framed `preimage` with `v`, under the algorithm of this key.
    ///
    /// Implements planning/architecture.md section 5.9 and section 2.5.
    ///
    /// Caller: `verify_signatures`, `verify_entry`, `Log::append`.
    pub fn verify(
        &self,
        v: &dyn SignatureVerifier,
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        v.verify(self.alg, &self.bytes, preimage, sig)
    }
}
