//! `azlin-mail-crypt`: the end-to-end encryption of AzMail, without azul types.
//!
//! | what | where |
//! |---|---|
//! | the OpenPGP work itself | behind [`engine::Engine`]: plain bytes in, plain bytes out |
//! | ASCII armor and cleartext signatures, strict and bounded | [`armor`], [`inline`] |
//! | MIME: the exact bytes a signature covers | [`mime`] |
//! | reading a message: its sections and what holds for each | [`read`] |
//! | what the window may do with a message (EFAIL) | [`display`] |
//! | the real subject inside the encrypted part (RFC 9788) | [`protect`] |
//! | who gets which copy, Bcc apart from the others | [`plan`] |
//! | writing signed and encrypted messages | [`write`] |
//! | keys that come with mail, keys of a domain | [`autocrypt`], [`wkd`] |
//! | the contacts' keys: first use, changed, verified | [`keybook`] |
//! | the own secret keys | [`custody`], [`recovery`] |
//!
//! Everything from outside is untrusted: every reader has caps ([`limits::Limits`]) and answers with
//! an error, never with a panic. Nothing here reads a clock, a random source or the network by
//! itself; the caller passes them in.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

pub mod address;
pub mod armor;
pub mod autocrypt;
pub mod custody;
pub mod display;
pub mod engine;
pub mod error;
#[cfg(test)]
mod fake;
pub mod inline;
pub mod keybook;
pub mod limits;
pub mod mime;
mod packets;
pub mod plan;
pub mod protect;
pub mod read;
pub mod recovery;
pub mod rpgp;
pub mod secret;
pub mod text;
pub mod wkd;
pub mod write;

pub use azul_crypto::rng::OsRng;
pub use engine::{Cert, Engine, Fingerprint, SecretKey};
pub use error::Error;
pub use limits::Limits;
pub use secret::{SecretBytes, SecretText};
