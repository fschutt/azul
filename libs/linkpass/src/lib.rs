//! owned by lane W1-S16e
//!
//! Azlin linkpass: link_login with OPAQUE and the guess ledger
//! (planning/architecture.md 5.12; build unit S16, lane W1-S16e).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file.
//!
//! What the lane builds on (CRYPTO-26 of the crypto audit of 2026-12-09):
//!
//! * OPAQUE is not post-quantum. No standard post-quantum PAKE exists. A quantum computer plus a
//!   stolen server record gives an offline guess against the link password. So the password is
//!   not what keeps the content secret.
//! * The link key is derived from the 256-bit key in the URL fragment and the OPAQUE export key.
//!   The server never sees the fragment. A guess against a stolen record gives the password and
//!   the export key. It never gives the URL key. So the 256-bit URL key carries the
//!   confidentiality.
//! * The password hash of the server record is the `pwhash` role of `azlin-crypto`, with its cost
//!   stored in the record. Every key derivation is the `kdf` role. This crate names no primitive
//!   crate, and the source gate enforces it.
//! * `opaque-ke` is the one protocol crate that stays. It is fixed by the OPAQUE standard
//!   (RFC 9807), so it is class D.

#![forbid(unsafe_code)]
