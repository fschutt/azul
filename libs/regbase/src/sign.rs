//! The signing rule and the key types of the registry (planning/architecture.md section 2.5
//! "Signed structures, each with its own domain string"; COMMON-W1R R3c and R4; build unit S9,
//! lane W1-S9a).
//!
//! THE ONE SIGNING RULE: the preimage of every signature is `domain || 0x00 || bytes`, built once
//! by `azlin_keys::sign::signing_input` and re-exported here as [`signing_input`]. The draft of
//! this crate (`azlin-sig-v1 || len(domain) || domain || canonical`) is VOID (conflict C-01); this
//! module holds no framing of its own.
//!
//! The keys and the signatures themselves are in [`crate::document`]: a key is a public key of every
//! algorithm of a suite, and a signature is a set with one signature of each.
//!
//! The five domains of the proofs of [`crate::proof`] are registered here for uniqueness; they join
//! azlin-contract's `signed.rs` as `Proposed` rows through S5b (conflict C-12).

pub use azlin_keys::sign::{signing_input, Domain};

/// The domain of a device's key proof for a refresh (planning/architecture.md section 2.4
/// "refresh: device key or token"; X-D-07).
///
/// Caller: `ProofPurpose::Refresh`.
pub const REFRESH_V1: Domain = Domain::new("azlin-refresh-v1");

/// The domain of a NEW device's key proof when it claims its first token
/// (`device_enroll_finish`).
///
/// Caller: `ProofPurpose::EnrollFinish`.
pub const ENROLL_FINISH_V1: Domain = Domain::new("azlin-enroll-finish-v1");

/// The domain of an app principal's key proof for a refresh (app principals never rotate a token:
/// planning/architecture.md section 5.3).
///
/// Caller: `ProofPurpose::AppRefresh`.
pub const APP_REFRESH_V1: Domain = Domain::new("azlin-app-refresh-v1");

/// The domain of a device's proof on a new connection (`hello`): the holder of the credential is the
/// device the credential names.
///
/// Caller: `HelloFrom::Device`.
pub const HELLO_V1: Domain = Domain::new("azlin-hello-v1");

/// The domain of an app principal's proof on a new connection (`hello`).
///
/// Caller: `HelloFrom::App`.
pub const APP_HELLO_V1: Domain = Domain::new("azlin-app-hello-v1");

/// The signature domains this crate defines: the proofs of a key. It defines no other.
///
/// Caller: the tests, INT-WIRE (the comparison with azlin-contract's `SIGNED_DOMAINS`).
pub const PROOF_DOMAINS: &[Domain] = &[
    REFRESH_V1,
    ENROLL_FINISH_V1,
    APP_REFRESH_V1,
    HELLO_V1,
    APP_HELLO_V1,
];
