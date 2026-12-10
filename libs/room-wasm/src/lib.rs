//! The signature half of the AzMeet room Worker.
//!
//! The room Worker checks every signed request and record with Web Crypto. Web Crypto has Ed25519
//! and no ML-DSA, so the Worker checked the Ed25519 part of a signature set and left the other part
//! to the apps. This module checks the whole set. It is built for `wasm32-unknown-unknown` and the
//! Worker calls [`verify_set`] through the C function of [`abi`].
//!
//! - The keys are the bundle of the signer (Ed25519 public key, then ML-DSA-87 public key: 2,624
//!   bytes for suite 3). The set is the binary form of `azul_crypto::sig::SigSet`.
//! - The policy is the strongest one: the set must be of suite 3, and both components must verify.
//! - The module holds no state, draws no random bytes and imports nothing.

pub mod abi;

use azul_crypto::limits::Limits;
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::{self, SigSet, Verdict, VerifyKeys};

/// The set verified: both components of suite 3.
pub const VERIFIED: i32 = 1;
/// The set is well formed and does not verify.
pub const REJECTED: i32 = 0;
/// The key bundle is not a bundle of suite 3.
pub const ERR_KEYS: i32 = -1;
/// The set is not the binary form of a signature set.
pub const ERR_SET: i32 = -2;
/// A length or a pointer the caller gave is not usable, or the domain is not text.
pub const ERR_ARGUMENT: i32 = -3;

/// Whether `set` is a signature set of suite 3 over `message` under `domain` that verifies with the
/// key bundle `keys`. Returns [`VERIFIED`], [`REJECTED`] or a negative code.
#[must_use]
pub fn verify_set(keys: &[u8], domain: &[u8], message: &[u8], set: &[u8]) -> i32 {
    let Ok(domain) = std::str::from_utf8(domain) else {
        return ERR_ARGUMENT;
    };
    let Ok(keys) = VerifyKeys::from_bytes(SUITE_STRONG_1024, keys) else {
        return ERR_KEYS;
    };
    let Ok(set) = SigSet::from_bytes(set, &Limits::default()) else {
        return ERR_SET;
    };
    if set.suite != SUITE_STRONG_1024 {
        return REJECTED;
    }
    match sig::verify(&Policy::strongest(), &keys, domain, message, &set) {
        Verdict::Verified(verified) if verified.post_quantum => VERIFIED,
        _ => REJECTED,
    }
}

#[cfg(test)]
mod abi_test;
#[cfg(test)]
mod verify_test;
