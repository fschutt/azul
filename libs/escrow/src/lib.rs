//! owned by lane W1-S17f
//!
//! Azlin escrow: escrow of the member keys of managed members (CRYPTO-36 of the crypto audit of
//! 2026-12-09). The design is `DESIGN.md` in this directory: Shamir shares of a 64-byte seed, a
//! suite 4 key pair, `seal_to` and `sign` of `azlin-crypto`, and an attested key agent.
//! (planning/architecture.md 7.6, 5.5; build unit S17, lane W1-S17f).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file. The build waits
//! for the owner's answer to question Q4 of the audit.

#![forbid(unsafe_code)]
