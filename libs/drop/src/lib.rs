//! The sealed drop: one message sealed to a team drive's PUBLIC drop key by a program that never
//! holds the secret half (the mail server's `azdrive deliver`), and opened by a device of the drive.
//!
//! | module | what it holds |
//! |---|---|
//! | [`header`] | the 24 bytes every sealed file starts with: magic and kind, format version, suite id, key id |
//! | [`suite`] | the suite table and the ONE file that calls `azlin-crypto` (no primitive crate is named in this crate) |
//! | [`keys`] | the drop key pair, and the public half a server is given |
//! | [`keyfile`] | the secret half sealed under a key the caller names, as the drive keeps it |
//! | [`seal`] | [`seal::seal`] and [`seal::open`]: the two calls of the role `drop.seal` |
//! | [`secretfile`] | the file of a SECRET drop key (`azdrive keygen`), mode 0600, on the owner's computer only |
//! | [`stream`] | a big file or a pipe sealed to the public key a chunk at a time (`AZBK`), for backups |
//! | [`plain`] | what is inside a drop: one JSON line (when, which folder, flags), then the message |
//! | [`frame`] | a message on its way back from a device to the mail server |
//! | [`handover`] | the files two programs pass to each other: spool names, the ack, the drive's key record |
//! | [`entropy`] | the random source as a seam, with a seeded stand-in for tests |
//!
//! The format follows the crypto audit of 2026-12-09, section 0.4: magic `AZX` and a kind byte, a
//! format version, a suite id, a key id, a flags byte. An opener takes a LIST of suites it accepts. A
//! suite it does not know is [`DropError::UnknownSuite`], never skipped and never taken for
//! another. A caller names the role, never an algorithm. The sealing is `azlin-crypto`'s `seal_to` and
//! `open`, with the bytes this crate wrote first (`vectors/suite5.kat` pins them).
//!
//! No libazul, no files, no clock, no threads, no global state.

pub mod entropy;
pub mod error;
pub mod frame;
pub mod handover;
pub mod header;
pub mod keyfile;
pub mod keys;
pub mod plain;
pub mod seal;
pub mod secretfile;
pub mod stream;
pub mod suite;

pub use entropy::{Entropy, EntropyError, Seeded};
#[cfg(feature = "os-rng")]
pub use entropy::OsEntropy;
pub use error::DropError;
pub use handover::{Ack, DropPublicRecord, ErrNote};
pub use header::Header;
pub use keyfile::KeyFile;
pub use keys::{DropPublic, DropSecret};
pub use plain::{DropMeta, Folder};
pub use seal::{open, peek_header, seal};
pub use suite::SUITE_HYBRID_1024;

#[cfg(test)]
mod handover_tests;
#[cfg(test)]
mod header_tests;
#[cfg(test)]
mod keyfile_tests;
#[cfg(test)]
mod keys_tests;
#[cfg(test)]
mod plain_tests;
#[cfg(test)]
mod seal_tests;
#[cfg(test)]
mod secretfile_tests;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod vector_tests;
