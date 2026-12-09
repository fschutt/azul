//! FrodoKEM-1344-SHAKE (alg 20): the third KEM of the root suite (4).
//!
//! RESERVED in this build: the id exists in the registry and no code runs it yet, so suite 4 can
//! neither seal nor open and every call says `Unsupported`. The backend decision (the pure-Rust
//! `frodo-kem-rs`, KAT-tested against the reference implementation, never audited) is written in
//! the README.

use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::ids::{AlgId, SuiteId, FRODO_KEM_1344_SHAKE};
use crate::kem::CompInfo;
use crate::rng::Rng;

pub(crate) fn comp_info(_alg: AlgId) -> Option<CompInfo> {
    None
}

fn unsupported(alg: AlgId) -> CryptoError {
    if alg == FRODO_KEM_1344_SHAKE {
        CryptoError::Unsupported { suite: SuiteId(4), what: "frodokem" }
    } else {
        CryptoError::UnknownAlg(alg.0)
    }
}

pub(crate) fn keygen(alg: AlgId, _rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
    Err(unsupported(alg))
}

pub(crate) fn public(alg: AlgId, _secret: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(unsupported(alg))
}

pub(crate) fn check_public(alg: AlgId, _public: &[u8]) -> Result<(), CryptoError> {
    Err(unsupported(alg))
}

pub(crate) fn encaps(alg: AlgId, _public: &[u8], _rng: &mut dyn Rng) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), CryptoError> {
    Err(unsupported(alg))
}

pub(crate) fn decaps(alg: AlgId, _secret: &[u8], _ct: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    Err(unsupported(alg))
}
