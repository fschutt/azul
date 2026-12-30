//! How the Azlin apps get their updates: what is signed, what a client believes, and how a new version takes the place of the old
//! one. No window, no libazul, no address of ours: azlin-appkit brings those.
//!
//! ```text
//! root key ──signs──> release key statement ──names──> release key ──signs──> list of releases ──names──> files
//!    └────signs──> next root key
//! ```
//!
//! - Every signature is a set under suite 3 (Ed25519 and ML-DSA-87) or stronger, and every part of a set has to verify. One broken
//!   algorithm does not open the chain.
//! - A build holds no key, only the SHA-384 of the root key ([`pins`]). Which release key counts is a statement of the root
//!   ([`keys`]); a new root is named by the old one and signs for itself.
//! - One list for each channel ([`list`]) says for every app which versions there are, for which systems, how large each file is and
//!   what its SHA-384 is, who gets it when, and until when the list counts. One signature covers a whole release.
//! - A source only carries ([`source`], [`fetch`]). Nothing that it says is believed.
//! - What a client has seen is kept in [`marks`]; they only go up, and only with a chain that verified.
//! - A package ([`package`]) is unpacked beside the installed version and changes places with it ([`swap`]). Wherever the process
//!   stops, one whole version is in place, and [`swap::settle`] tidies up.
//!
//! Every refusal is a [`Why`] with a sentence of its own, in English and German in azlin-appkit's catalog.

pub mod bundle;
pub mod fetch;
pub mod files;
pub mod keys;
pub mod list;
pub mod marks;
pub mod package;
pub mod pins;
pub mod refusal;
pub mod safe_from;
#[cfg(feature = "sign")]
pub mod sign;
pub mod source;
pub mod swap;
pub mod text;
pub mod version;

pub use refusal::{Refusal, Why};

/// The platform this build runs on, as a list names one: `<os>-<arch>` in Rust's words (`macos-aarch64`, `linux-x86_64`,
/// `windows-x86_64`).
#[must_use]
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

#[cfg(test)]
mod testkit;

#[cfg(all(test, feature = "sign"))]
#[path = "whole_test.rs"]
mod whole_test;
