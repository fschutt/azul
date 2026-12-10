//! Azlin escrow: the escrow of the member keys of managed members (CRYPTO-36 of the crypto audit of
//! 2026-12-09). The design is `DESIGN.md` in this directory.
//!
//! | piece | what | module |
//! |---|---|---|
//! | custody | `k` of `n`, the suites of the share seals and the signatures; the owner's root is 2 of 3 and stays so | [`custody`] |
//! | the escrow key | a 64-byte master seed, the suite 4 KEM pair derived from it, the public record (AZX kind 7) | [`key`] |
//! | shares | Shamir shares of the seed, the officers' bundles, the share seals (strongest suite of the bundle) | [`shares`] |
//! | wraps | a member key sealed to the escrow public key (suite 4), the re-wrap to the member's new key | [`wrap`] |
//!
//! Everything cryptographic goes through `azlin-crypto`: key pairs by `kem_keygen_from_seed`, seals by
//! `seal_to` and `open`, signatures by `sign` and `verify`, the split by `azul_crypto::shamir`. No
//! primitive crate is named here. No I/O, no clock, no global state. Every input is capped and a bad
//! input is an error ([`error::EscrowError`]), never a panic.
//!
//! The honest trade: true threshold decryption never assembles the secret, this design does. For
//! the length of one recovery the seed exists in one attested key agent, and nowhere else.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod custody;
pub mod error;
pub mod key;
pub mod shares;
pub mod wrap;

#[cfg(test)]
mod limits_test;
#[cfg(test)]
mod owner_root_test;
#[cfg(test)]
mod testkit;

pub use custody::{owner_root_custody, Custody};
pub use error::EscrowError;
pub use key::{derive_escrow_key, EscrowKey, MasterSeed};
pub use shares::{join_and_check, join_seed, open_share, seal_share, split_seed, OfficerBundle, OfficerSecrets, SealedShare, SeedShare};
pub use wrap::{open_wrap, wrap_member_key};
