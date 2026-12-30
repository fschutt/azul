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
//! The domains of the proofs of [`crate::proof`] are registered here for uniqueness; they join
//! azlin-contract's `signed.rs` as `Proposed` rows through S5b (conflict C-12).

pub use azlin_keys::sign::{signing_input, Domain};

/// The domain of a device's key proof for a refresh (planning/architecture.md section 2.4
/// "refresh: device key or token"). Version 2 signs the connection and not a challenge.
///
/// Caller: `ProofPurpose::Refresh`.
pub const REFRESH_V2: Domain = Domain::new("azlin-refresh-v2");

/// The domain of a NEW device's key proof when it asks for its first credential
/// (`device_enroll_finish`). Version 2 signs the connection and not a challenge.
///
/// Caller: `ProofPurpose::EnrollFinish`.
pub const ENROLL_FINISH_V2: Domain = Domain::new("azlin-enroll-finish-v2");

/// The domain of an app principal's key proof for a refresh (app principals never rotate a token:
/// planning/architecture.md section 5.3). Version 2 signs the connection and not a challenge.
///
/// Caller: `ProofPurpose::AppRefresh`.
pub const APP_REFRESH_V2: Domain = Domain::new("azlin-app-refresh-v2");

/// The domain of the proof with a recovery way, the code on the paper or two contacts: for the
/// credential with which somebody without a working device lets his next one in, and for the `hello`
/// with that credential.
///
/// Caller: `ProofPurpose::Recovery`, `HelloFrom::Recovery`.
pub const RECOVERY_V1: Domain = Domain::new("azlin-recovery-v1");

/// The domain of a device's proof on a new connection (`hello`): the holder of the credential is the
/// device the credential names.
///
/// Caller: `HelloFrom::Device`.
pub const HELLO_V1: Domain = Domain::new("azlin-hello-v1");

/// The domain of an app principal's proof on a new connection (`hello`).
///
/// Caller: `HelloFrom::App`.
pub const APP_HELLO_V1: Domain = Domain::new("azlin-app-hello-v1");

/// The domain of the address under which a device can be reached directly.
///
/// Caller: `crate::peer`.
pub const PEER_V1: Domain = Domain::new("azlin-peer-v1");

/// The domain of a file that somebody puts into a file request that takes files from him only.
///
/// Caller: `crate::sender`.
pub const DROP_V1: Domain = Domain::new("azlin-drop-v1");

/// The signature domains this crate defines: the proofs of a key, the address of a device and the
/// sender of a file. It defines no other.
///
/// Caller: the tests, INT-WIRE (the comparison with azlin-contract's `SIGNED_DOMAINS`).
pub const PROOF_DOMAINS: &[Domain] = &[
    REFRESH_V2,
    ENROLL_FINISH_V2,
    APP_REFRESH_V2,
    RECOVERY_V1,
    HELLO_V1,
    APP_HELLO_V1,
    PEER_V1,
    DROP_V1,
];
