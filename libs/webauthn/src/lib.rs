//! owned by lane W1-S17d
//!
//! Azlin WebAuthn: passkey assertion verification (authenticator data, client data, COSE keys)
//! (planning/architecture.md 7.5, 5.9; build unit S17, lane W1-S17d).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file.
//!
//! What the lane builds on (CRYPTO-39 of the crypto audit of 2026-12-09):
//!
//! * The hardware key of a passkey is P-256 (ES256), and the authenticator fixes it. A hardware
//!   key cannot sign anything else, so the assertion check stays ES256, EdDSA or RS256. These are
//!   class D (the WebAuthn standard names them).
//! * A device approval that this crate checks carries a second signature beside the passkey
//!   assertion: the software ML-DSA-87 signature of the `sig` role of `azlin-crypto`, in the signature
//!   set of suite 3. The approval holds when the passkey assertion and the set both verify. A
//!   quantum computer that breaks P-256 then still does not forge an approval.
//! * The SHA-256 of the client data is fixed by the standard and comes from `azul_crypto::compat`.
//!   This crate names no primitive crate, and the source gate enforces it.

#![forbid(unsafe_code)]
