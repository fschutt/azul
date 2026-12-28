//! `azlin-crypto`: the one crypto crate of the Azul and Azlin code base.
//!
//! Callers name a ROLE and pass a POLICY. They never name a primitive and never import a
//! primitive crate (a source gate fails the build if they do):
//!
//! | role | call |
//! |---|---|
//! | seal to a recipient | [`seal::seal_to`], [`seal::open`], [`seal::rewrap`] |
//! | sign / verify | [`sig::sign`], [`sig::verify`], [`sig::verify_any`], [`sig::countersign`] |
//! | symmetric | [`aead::aead_seal`], [`aead::aead_open`] |
//! | derive / MAC | [`kdf::kdf`], [`kdf::mac`] |
//! | hash | [`hash::hash_role`], [`hash::hash`] |
//! | password | [`pwhash::password_hash`], [`pwhash::password_cost_for`] |
//! | keys | [`kem::kem_keygen`], [`sig::sig_keygen`] |
//! | TLS groups of a peer | [`tls::tls_groups`] |
//! | compare | [`ct::ct_eq`] |
//! | split a secret | [`shamir::split`], [`shamir::combine`] |
//!
//! Every stored or sent blob starts with the 24-byte [`header::Header`] (magic `AZX`, kind, format
//! version, suite id, key id). A suite ([`registry::Suite`]) is a numbered bundle of algorithm
//! ids. The default is always the strongest suite. A weaker one is allowed only for
//! compatibility with a named peer, through a [`policy::PeerRule`] that is per peer, visible,
//! logged and expiring. An unknown suite is the error [`CryptoError::UnknownSuite`]; it is never
//! guessed and never skipped.
//!
//! No global state, no I/O, no clock, no threads: randomness comes through [`rng::Rng`] and time
//! through [`policy::Policy::now`]. `#![forbid(unsafe_code)]`.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod aead;
pub mod compat;
pub mod compat_password;
mod compat_openpgp;
pub mod ct;
pub mod error;
mod es256;
mod frodo;
pub mod hash;
pub mod header;
pub mod ids;
pub mod kdf;
pub mod kem;
pub mod limits;
pub mod policy;
pub mod pwhash;
pub mod recovery_code;
pub mod registry;
pub mod rng;
mod rs256;
pub mod scoped;
pub mod seal;
pub mod secret;
pub mod secret_text;
pub mod shamir;
pub mod sig;
pub mod tls;
pub mod vectors;

pub use error::{CryptoError, RngError};
pub use ids::{AlgId, Component, KeyId, SuiteId};
pub use policy::{Diagnostic, PeerRule, Policy};
pub use rng::Rng;
pub use scoped::Scoped;
pub use secret::Secret;
pub use secret_text::SecretText;
