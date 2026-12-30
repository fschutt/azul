//! Azlin keys: the typed ids, the secret type, the entropy and clock seams, the registry of key derivation contexts, the
//! signatures with a domain, the device directory, and the keys of persons, groups and spaces with the envelopes in which
//! they travel (planning/architecture.md section 5.5 "Keys", section 5.3, section 1.4 rule 1).
//!
//! | module | what |
//! |---|---|
//! | [`ids`] | `AccountId`, `MemberId`, `DeviceId`, `SpaceId`, `GroupId`, `RequestId`, `KeyId`, `Epoch`, `ChainSeq` |
//! | [`secret`] | `Secret<N>`: no copy, no print, wiped on drop |
//! | [`seam`] | `Entropy`, `Clock`, `UnixTime`, `Span`, `SpaceChainView`, `Commitment`; the test doubles |
//! | [`mod@derive`] | the registry of every BLAKE3 `derive_key` context, `derive`, `derive_public` |
//! | [`sign`] | `signing_input`, `sign`, `verify`, `Domain`, `DeviceDirectory`, `VerifyAt`, `MapDirectory` |
//! | [`error`] | the typed errors of the modules above |
//! | [`strong`] | the envelope and the signature set of suite 3, the keys of persons, groups, spaces and names, and the ways back (the paper code, the contacts) on the roles of `azlin-crypto` |
//!
//! Features: `os-rng` (default: `OsEntropy` over `getrandom`) and `test-support` (`SeededEntropy`, `FailingEntropy`,
//! `ManualClock`, `MapDirectory`, `MapChainView`: test doubles, never in a production build). Every dependent uses this
//! crate with `default-features = false`.
//!
//! No unsafe code, no clock, file, network or thread, no `serde`: a pure library whose I/O is a parameter. It builds for
//! `wasm32-unknown-unknown` without default features.
//!
//! ```
//! use azlin_keys::sign::{self, POINTER_V2};
//! use azlin_keys::{Secret, SignKeypair};
//!
//! let key = SignKeypair::from_seed(&Secret::from_bytes([7u8; 32]));
//! let sig = sign::sign(&POINTER_V2, b"message", &key);
//! assert!(sign::verify(&POINTER_V2, b"message", &key.verify_key(), &sig).is_ok());
//! assert!(sign::verify(&sign::ENVELOPE_V2, b"message", &key.verify_key(), &sig).is_err());
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]
#![warn(missing_docs)]

pub mod derive;
pub mod error;
pub mod ids;
pub mod seam;
pub mod secret;
pub mod sign;
pub mod strong;

pub use error::{
    ChainError, ClockError, DirectoryError, EntropyError, IdError, KeysError, SignError,
};
pub use ids::{AccountId, ChainSeq, DeviceId, Epoch, GroupId, KeyId, MemberId, RequestId, SpaceId};
pub use seam::{
    Clock, CommitKind, Commitment, Entropy, SpaceChainView, Span, SystemClockSeam, UnixTime,
};
pub use secret::Secret;
pub use strong::recovery::Way;
pub use sign::{
    DeviceDirectory, Domain, SignKeypair, Signature, StrongKey, VerifyAt, VerifyKey,
};

#[cfg(feature = "os-rng")]
pub use seam::OsEntropy;

#[cfg(any(test, feature = "test-support"))]
pub use seam::{FailingEntropy, ManualClock, MapChainView, SeededEntropy};
#[cfg(any(test, feature = "test-support"))]
pub use sign::{DeviceState, DirectoryEntry, MapDirectory};
