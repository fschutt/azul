//! Azlin escrow: the escrow of the member keys of managed members (CRYPTO-36 of the crypto audit of
//! 2026-12-09). The design is `DESIGN.md` in this directory.
//!
//! | piece | what | module |
//! |---|---|---|
//! | custody | `k` of `n`, the suites of the share seals and the signatures; the owner's root is 2 of 3 and stays so | [`custody`] |
//! | the escrow key | a 64-byte master seed, the suite 4 KEM pair derived from it, the public record (AZX kind 7) | [`key`] |
//! | shares | Shamir shares of the seed, the officers' bundles, the share seals (strongest suite of the bundle) | [`shares`] |
//! | wraps | a member key sealed to the escrow public key (suite 4), the re-wrap to the member's new key | [`wrap`] |
//! | attestation | the signed list of agent images, the report of an agent, the double of the platform | [`attest`] |
//! | requests | a recovery request (escrow key, generation, ticket, task) and its id | [`request`] |
//! | releases | the officer's side: check the report, seal the share to the session key, sign | [`release`] |
//! | audit | the signed record of a recovery and the log it goes to before the key leaves | [`audit`] |
//! | wipe | what the agent wiped: each buffer, its length, whether every byte is zero | [`wipe`] |
//! | reshare, rotation | the same seed split again; a new seed and key with every wrap moved | [`rotate`] |
//! | the agent | the trait [`agent::KeyAgent`] and the software double [`agent::SoftAgent`] | [`agent`] |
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

pub mod agent;
pub mod attest;
pub mod audit;
pub mod custody;
pub mod error;
pub mod key;
pub mod release;
pub mod request;
pub mod rotate;
pub mod shares;
pub mod wipe;
pub mod wrap;

#[cfg(test)]
mod limits_test;
#[cfg(test)]
mod owner_root_test;
#[cfg(test)]
mod tasks_test;
#[cfg(test)]
mod testkit;

pub use agent::{AgentConfig, KeyAgent, Outcome, RosterEntry, SoftAgent, TaskResult};
pub use attest::{Attestation, AttestationPolicy, Measurement, MeasurementList, SoftPlatform};
pub use audit::{AuditRecord, LogSink, MemorySink, SinkError};
pub use custody::{owner_root_custody, Custody};
pub use error::EscrowError;
pub use key::{derive_escrow_key, EscrowKey, MasterSeed};
pub use release::{release_seed_share, release_share, ReportCheck, ShareRelease};
pub use request::{RecoveryRequest, Task};
pub use rotate::{reshare, rotate, Handover, MemberWrap, Reshared, RetiringKey, Rotated, INITIAL_GENERATION};
pub use shares::{join_and_check, join_seed, open_share, seal_share, split_seed, OfficerBundle, OfficerSecrets, SealedShare, SeedShare};
pub use wipe::{WipeReport, WipedBuffer};
pub use wrap::{open_wrap, wrap_member_key};
