//! owned by lane W1-S17g
//!
//! Azlin idtoken: strict checking of an identity provider's ID token for the key agent
//! (planning/architecture.md 7.3, 7.6; build unit S17, lane W1-S17g).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file.
//!
//! What the lane builds on (CRYPTO-41 of the crypto audit of 2026-12-09):
//!
//! * An ID token is not ours. The identity provider defines it and signs it with RS256, ES256 or
//!   EdDSA, and the provider's key is what this crate checks it with. We cannot choose a suite for
//!   it, so these checks are class D, and the reason is this one.
//! * The checks come from `azul_crypto::compat`. This crate names no primitive crate, and the source
//!   gate enforces it.
//! * What we sign after a good token is ours and uses the signature sets of `azlin-crypto`.

#![forbid(unsafe_code)]
